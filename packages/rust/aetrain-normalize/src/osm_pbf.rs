//! Minimal OpenStreetMap PBF reader for railway tracks that are temporarily
//! out of service.
//!
//! Geofabrik's free GeoPackages only carry operating railways
//! (`railway=rail`, `narrow_gauge`, ...). A line closed for works is retagged
//! `railway=construction` (or `railway=disused`) and disappears from them,
//! although its track is still in place and trains return to it, sometimes
//! before OpenStreetMap is updated: the Sonceboz-Moutier line (SBB 226) is
//! tagged `railway=construction` in December 2026 while the 2027 timetable
//! runs R42 trains over it. The full `.osm.pbf` extract keeps those ways; this
//! module reads just them.
//!
//! The reader decodes the documented PBF container (`BlobHeader`/`Blob`,
//! zlib-compressed `PrimitiveBlock`s) with a tiny protobuf wire decoder and
//! makes two passes: ways first (to learn which node ids are needed), then
//! nodes (plain and dense) for their coordinates.

use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{BufReader, Read},
    path::Path,
};

use anyhow::{Context, Result, bail};
use flate2::read::ZlibDecoder;

/// Largest blob the PBF specification allows (32 MiB uncompressed).
const MAX_BLOB_SIZE: usize = 32 * 1024 * 1024;
const MAX_BLOB_HEADER_SIZE: usize = 64 * 1024;

/// Track kinds that count as heavy-rail track in lifecycle tags.
const LIFECYCLE_TRACK_KINDS: &[&str] = &["rail", "narrow_gauge", "rack"];

/// Whether a way's tags describe railway track that is physically present
/// but not in service: under construction or works (`railway=construction`
/// with `construction=rail|narrow_gauge|rack`), or disused
/// (`railway=disused`, optionally qualified by `disused:railway`). The
/// lifecycle-prefix form without a `railway` key (`construction:railway=rail`,
/// `disused:railway=rail`) counts too. Abandoned or razed lines (track
/// removed), trams, subways and light rail never do.
pub fn is_out_of_service_railway_track(tags: &HashMap<&str, &str>) -> bool {
    let is_track_kind =
        |value: Option<&&str>| value.is_some_and(|value| LIFECYCLE_TRACK_KINDS.contains(value));
    match tags.get("railway").copied() {
        Some("construction") => is_track_kind(tags.get("construction")),
        Some("disused") => tags
            .get("disused:railway")
            .is_none_or(|value| LIFECYCLE_TRACK_KINDS.contains(value)),
        Some(_) => false,
        None => {
            is_track_kind(tags.get("construction:railway"))
                || is_track_kind(tags.get("disused:railway"))
        }
    }
}

/// Polylines (`(lat, lon)` per point) of every out-of-service railway way in
/// the PBF file, see [`is_out_of_service_railway_track`].
pub fn read_out_of_service_railway_lines(path: &Path) -> Result<Vec<Vec<(f64, f64)>>> {
    let mut ways = Vec::<Vec<i64>>::new();
    for_each_primitive_block(path, |block| {
        for group in block.groups() {
            let group = group?;
            let mut reader = WireReader::new(group);
            while let Some((field, wire_type)) = reader.key()? {
                if field == 3 && wire_type == WIRE_LEN {
                    let way = reader.bytes()?;
                    if let Some(refs) = selected_way_refs(way, &block.strings)? {
                        ways.push(refs);
                    }
                } else {
                    reader.skip(wire_type)?;
                }
            }
        }
        Ok(())
    })
    .with_context(|| format!("failed to read ways from {}", path.display()))?;

    let needed = ways.iter().flatten().copied().collect::<HashSet<_>>();
    let mut coordinates = HashMap::<i64, (f64, f64)>::with_capacity(needed.len());
    if !needed.is_empty() {
        for_each_primitive_block(path, |block| {
            for group in block.groups() {
                let group = group?;
                let mut reader = WireReader::new(group);
                while let Some((field, wire_type)) = reader.key()? {
                    match (field, wire_type) {
                        (1, WIRE_LEN) => {
                            let node = reader.bytes()?;
                            if let Some((id, lat, lon)) = decode_node(node)?
                                && needed.contains(&id)
                            {
                                coordinates.insert(id, block.coordinate(lat, lon));
                            }
                        }
                        (2, WIRE_LEN) => {
                            let dense = reader.bytes()?;
                            decode_dense_nodes(dense, |id, lat, lon| {
                                if needed.contains(&id) {
                                    coordinates.insert(id, block.coordinate(lat, lon));
                                }
                            })?;
                        }
                        _ => reader.skip(wire_type)?,
                    }
                }
            }
            Ok(())
        })
        .with_context(|| format!("failed to read nodes from {}", path.display()))?;
    }

    Ok(ways
        .into_iter()
        .map(|refs| {
            refs.iter()
                .filter_map(|id| coordinates.get(id).copied())
                .collect::<Vec<_>>()
        })
        .filter(|line| line.len() >= 2)
        .collect())
}

fn selected_way_refs(way: &[u8], strings: &[&[u8]]) -> Result<Option<Vec<i64>>> {
    let mut keys = Vec::new();
    let mut values = Vec::new();
    let mut refs = Vec::new();
    let mut reader = WireReader::new(way);
    while let Some((field, wire_type)) = reader.key()? {
        match (field, wire_type) {
            (2, WIRE_LEN) => keys = packed_varints(reader.bytes()?)?,
            (3, WIRE_LEN) => values = packed_varints(reader.bytes()?)?,
            (8, WIRE_LEN) => {
                let mut id = 0i64;
                for delta in packed_varints(reader.bytes()?)? {
                    id += zigzag(delta);
                    refs.push(id);
                }
            }
            _ => reader.skip(wire_type)?,
        }
    }
    let lookup = |index: u64| {
        strings
            .get(usize::try_from(index).ok()?)
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
    };
    let mut tags = HashMap::new();
    for (key, value) in keys.iter().zip(&values) {
        if let (Some(key), Some(value)) = (lookup(*key), lookup(*value)) {
            tags.insert(key, value);
        }
    }
    Ok(is_out_of_service_railway_track(&tags).then_some(refs))
}

fn decode_node(node: &[u8]) -> Result<Option<(i64, i64, i64)>> {
    let (mut id, mut lat, mut lon) = (None, None, None);
    let mut reader = WireReader::new(node);
    while let Some((field, wire_type)) = reader.key()? {
        match (field, wire_type) {
            (1, WIRE_VARINT) => id = Some(zigzag(reader.varint()?)),
            (8, WIRE_VARINT) => lat = Some(zigzag(reader.varint()?)),
            (9, WIRE_VARINT) => lon = Some(zigzag(reader.varint()?)),
            _ => reader.skip(wire_type)?,
        }
    }
    Ok(id.zip(lat).zip(lon).map(|((id, lat), lon)| (id, lat, lon)))
}

fn decode_dense_nodes(dense: &[u8], mut visit: impl FnMut(i64, i64, i64)) -> Result<()> {
    let (mut ids, mut lats, mut lons) = (Vec::new(), Vec::new(), Vec::new());
    let mut reader = WireReader::new(dense);
    while let Some((field, wire_type)) = reader.key()? {
        match (field, wire_type) {
            (1, WIRE_LEN) => ids = packed_varints(reader.bytes()?)?,
            (8, WIRE_LEN) => lats = packed_varints(reader.bytes()?)?,
            (9, WIRE_LEN) => lons = packed_varints(reader.bytes()?)?,
            _ => reader.skip(wire_type)?,
        }
    }
    if ids.len() != lats.len() || ids.len() != lons.len() {
        bail!("dense nodes with mismatched id/lat/lon counts");
    }
    let (mut id, mut lat, mut lon) = (0i64, 0i64, 0i64);
    for index in 0..ids.len() {
        id += zigzag(ids[index]);
        lat += zigzag(lats[index]);
        lon += zigzag(lons[index]);
        visit(id, lat, lon);
    }
    Ok(())
}

struct PrimitiveBlock<'a> {
    strings: Vec<&'a [u8]>,
    group_fields: Vec<&'a [u8]>,
    granularity: i64,
    lat_offset: i64,
    lon_offset: i64,
}

impl<'a> PrimitiveBlock<'a> {
    fn parse(bytes: &'a [u8]) -> Result<Self> {
        let mut block = Self {
            strings: Vec::new(),
            group_fields: Vec::new(),
            granularity: 100,
            lat_offset: 0,
            lon_offset: 0,
        };
        let mut reader = WireReader::new(bytes);
        while let Some((field, wire_type)) = reader.key()? {
            match (field, wire_type) {
                (1, WIRE_LEN) => {
                    let mut table = WireReader::new(reader.bytes()?);
                    while let Some((field, wire_type)) = table.key()? {
                        if field == 1 && wire_type == WIRE_LEN {
                            block.strings.push(table.bytes()?);
                        } else {
                            table.skip(wire_type)?;
                        }
                    }
                }
                (2, WIRE_LEN) => block.group_fields.push(reader.bytes()?),
                (17, WIRE_VARINT) => block.granularity = reader.varint()? as i64,
                (19, WIRE_VARINT) => block.lat_offset = reader.varint()? as i64,
                (20, WIRE_VARINT) => block.lon_offset = reader.varint()? as i64,
                _ => reader.skip(wire_type)?,
            }
        }
        Ok(block)
    }

    fn groups(&self) -> impl Iterator<Item = Result<&'a [u8]>> + '_ {
        self.group_fields.iter().map(|group| Ok(*group))
    }

    /// `(lat, lon)` in degrees for raw block coordinates.
    fn coordinate(&self, lat: i64, lon: i64) -> (f64, f64) {
        (
            1e-9 * (self.lat_offset + self.granularity * lat) as f64,
            1e-9 * (self.lon_offset + self.granularity * lon) as f64,
        )
    }
}

/// Calls `visit` for every `OSMData` primitive block of the file.
fn for_each_primitive_block(
    path: &Path,
    mut visit: impl FnMut(&PrimitiveBlock<'_>) -> Result<()>,
) -> Result<()> {
    let file = File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
    let mut input = BufReader::with_capacity(1 << 20, file);
    let mut header_bytes = Vec::new();
    let mut blob_bytes = Vec::new();
    let mut data = Vec::new();
    loop {
        let mut length = [0u8; 4];
        match input.read_exact(&mut length) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(error) => return Err(error.into()),
        }
        let header_size = u32::from_be_bytes(length) as usize;
        if header_size > MAX_BLOB_HEADER_SIZE {
            bail!("PBF blob header of {header_size} bytes is too large");
        }
        header_bytes.resize(header_size, 0);
        input.read_exact(&mut header_bytes)?;
        let (blob_type, blob_size) = parse_blob_header(&header_bytes)?;
        if blob_size > MAX_BLOB_SIZE {
            bail!("PBF blob of {blob_size} bytes is too large");
        }
        blob_bytes.resize(blob_size, 0);
        input.read_exact(&mut blob_bytes)?;
        if blob_type != "OSMData" {
            continue;
        }
        decode_blob(&blob_bytes, &mut data)?;
        let block = PrimitiveBlock::parse(&data)?;
        visit(&block)?;
    }
}

fn parse_blob_header(bytes: &[u8]) -> Result<(String, usize)> {
    let mut blob_type = String::new();
    let mut size = None;
    let mut reader = WireReader::new(bytes);
    while let Some((field, wire_type)) = reader.key()? {
        match (field, wire_type) {
            (1, WIRE_LEN) => {
                blob_type = String::from_utf8_lossy(reader.bytes()?).into_owned();
            }
            (3, WIRE_VARINT) => size = Some(reader.varint()? as usize),
            _ => reader.skip(wire_type)?,
        }
    }
    Ok((blob_type, size.context("PBF blob header without datasize")?))
}

fn decode_blob(bytes: &[u8], out: &mut Vec<u8>) -> Result<()> {
    let mut reader = WireReader::new(bytes);
    let mut raw_size = None;
    let mut payload = None;
    while let Some((field, wire_type)) = reader.key()? {
        match (field, wire_type) {
            (1, WIRE_LEN) => payload = Some((false, reader.bytes()?)),
            (2, WIRE_VARINT) => raw_size = Some(reader.varint()? as usize),
            (3, WIRE_LEN) => payload = Some((true, reader.bytes()?)),
            (4..=7, WIRE_LEN) => bail!("unsupported PBF blob compression"),
            _ => reader.skip(wire_type)?,
        }
    }
    let (compressed, payload) = payload.context("PBF blob without data")?;
    out.clear();
    if !compressed {
        out.extend_from_slice(payload);
        return Ok(());
    }
    let expected = raw_size.unwrap_or(0).min(MAX_BLOB_SIZE);
    out.reserve(expected);
    ZlibDecoder::new(payload)
        .take(MAX_BLOB_SIZE as u64 + 1)
        .read_to_end(out)
        .context("failed to inflate PBF blob")?;
    if out.len() > MAX_BLOB_SIZE {
        bail!("PBF blob inflates beyond {MAX_BLOB_SIZE} bytes");
    }
    Ok(())
}

const WIRE_VARINT: u8 = 0;
const WIRE_I64: u8 = 1;
const WIRE_LEN: u8 = 2;
const WIRE_I32: u8 = 5;

/// Protobuf wire-format reader over a byte slice.
struct WireReader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> WireReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    fn key(&mut self) -> Result<Option<(u32, u8)>> {
        if self.position >= self.bytes.len() {
            return Ok(None);
        }
        let key = self.varint()?;
        Ok(Some(((key >> 3) as u32, (key & 7) as u8)))
    }

    fn varint(&mut self) -> Result<u64> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = *self
                .bytes
                .get(self.position)
                .context("truncated protobuf varint")?;
            self.position += 1;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        bail!("protobuf varint longer than 64 bits")
    }

    fn bytes(&mut self) -> Result<&'a [u8]> {
        let length = usize::try_from(self.varint()?).context("protobuf length overflow")?;
        let end = self
            .position
            .checked_add(length)
            .filter(|end| *end <= self.bytes.len())
            .context("truncated protobuf field")?;
        let slice = &self.bytes[self.position..end];
        self.position = end;
        Ok(slice)
    }

    fn skip(&mut self, wire_type: u8) -> Result<()> {
        let advance = match wire_type {
            WIRE_VARINT => {
                self.varint()?;
                return Ok(());
            }
            WIRE_LEN => {
                self.bytes()?;
                return Ok(());
            }
            WIRE_I64 => 8,
            WIRE_I32 => 4,
            other => bail!("unsupported protobuf wire type {other}"),
        };
        if self.position + advance > self.bytes.len() {
            bail!("truncated protobuf field");
        }
        self.position += advance;
        Ok(())
    }
}

fn packed_varints(bytes: &[u8]) -> Result<Vec<u64>> {
    let mut reader = WireReader::new(bytes);
    let mut values = Vec::new();
    while reader.position < bytes.len() {
        values.push(reader.varint()?);
    }
    Ok(values)
}

fn zigzag(value: u64) -> i64 {
    ((value >> 1) as i64) ^ -((value & 1) as i64)
}

#[cfg(test)]
pub(crate) mod test_pbf {
    //! Encoder for tiny synthetic PBF files used by unit tests.

    use std::io::Write;

    use flate2::{Compression, write::ZlibEncoder};

    fn varint(mut value: u64, out: &mut Vec<u8>) {
        loop {
            let byte = (value & 0x7f) as u8;
            value >>= 7;
            if value == 0 {
                out.push(byte);
                return;
            }
            out.push(byte | 0x80);
        }
    }

    fn zigzag(value: i64) -> u64 {
        ((value << 1) ^ (value >> 63)) as u64
    }

    fn key(field: u32, wire_type: u8, out: &mut Vec<u8>) {
        varint((u64::from(field) << 3) | u64::from(wire_type), out);
    }

    fn len_field(field: u32, bytes: &[u8], out: &mut Vec<u8>) {
        key(field, 2, out);
        varint(bytes.len() as u64, out);
        out.extend_from_slice(bytes);
    }

    fn packed(values: impl IntoIterator<Item = u64>) -> Vec<u8> {
        let mut out = Vec::new();
        for value in values {
            varint(value, &mut out);
        }
        out
    }

    /// One way: id, tags and node refs.
    pub(crate) struct TestWay<'a> {
        pub(crate) id: i64,
        pub(crate) tags: &'a [(&'a str, &'a str)],
        pub(crate) refs: &'a [i64],
    }

    /// Writes a PBF file with a header blob, one dense-node block (nodes as
    /// `(id, lat, lon)`) and one way block.
    pub(crate) fn write_test_pbf(
        path: &std::path::Path,
        nodes: &[(i64, f64, f64)],
        ways: &[TestWay<'_>],
    ) {
        let mut strings = vec![String::new()];
        let string_index = |value: &str, strings: &mut Vec<String>| {
            if let Some(index) = strings.iter().position(|entry| entry == value) {
                return index as u64;
            }
            strings.push(value.to_string());
            (strings.len() - 1) as u64
        };

        // Dense nodes block (granularity 100, no offsets).
        let mut dense = Vec::new();
        let (mut last_id, mut last_lat, mut last_lon) = (0i64, 0i64, 0i64);
        let (mut ids, mut lats, mut lons) = (Vec::new(), Vec::new(), Vec::new());
        for (id, lat, lon) in nodes {
            let lat = (lat * 1e7).round() as i64;
            let lon = (lon * 1e7).round() as i64;
            ids.push(zigzag(id - last_id));
            lats.push(zigzag(lat - last_lat));
            lons.push(zigzag(lon - last_lon));
            (last_id, last_lat, last_lon) = (*id, lat, lon);
        }
        len_field(1, &packed(ids), &mut dense);
        len_field(8, &packed(lats), &mut dense);
        len_field(9, &packed(lons), &mut dense);
        let mut node_group = Vec::new();
        len_field(2, &dense, &mut node_group);

        let mut way_group = Vec::new();
        for way in ways {
            let mut encoded = Vec::new();
            key(1, 0, &mut encoded);
            varint(way.id as u64, &mut encoded);
            let keys = way
                .tags
                .iter()
                .map(|(key, _)| string_index(key, &mut strings))
                .collect::<Vec<_>>();
            let values = way
                .tags
                .iter()
                .map(|(_, value)| string_index(value, &mut strings))
                .collect::<Vec<_>>();
            len_field(2, &packed(keys), &mut encoded);
            len_field(3, &packed(values), &mut encoded);
            let mut last = 0i64;
            let refs = way
                .refs
                .iter()
                .map(|id| {
                    let delta = zigzag(id - last);
                    last = *id;
                    delta
                })
                .collect::<Vec<_>>();
            len_field(8, &packed(refs), &mut encoded);
            len_field(3, &encoded, &mut way_group);
        }

        let block = |group: &[u8], strings: &[String]| {
            let mut table = Vec::new();
            for value in strings {
                len_field(1, value.as_bytes(), &mut table);
            }
            let mut block = Vec::new();
            len_field(1, &table, &mut block);
            len_field(2, group, &mut block);
            block
        };
        let node_block = block(&node_group, &strings);
        let way_block = block(&way_group, &strings);

        let mut file = Vec::new();
        let mut write_blob = |blob_type: &str, payload: &[u8], compress: bool| {
            let mut blob = Vec::new();
            if compress {
                let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
                encoder.write_all(payload).expect("zlib");
                let compressed = encoder.finish().expect("zlib");
                key(2, 0, &mut blob);
                varint(payload.len() as u64, &mut blob);
                len_field(3, &compressed, &mut blob);
            } else {
                len_field(1, payload, &mut blob);
            }
            let mut header = Vec::new();
            len_field(1, blob_type.as_bytes(), &mut header);
            key(3, 0, &mut header);
            varint(blob.len() as u64, &mut header);
            file.extend_from_slice(&(header.len() as u32).to_be_bytes());
            file.extend_from_slice(&header);
            file.extend_from_slice(&blob);
        };
        write_blob("OSMHeader", b"", false);
        write_blob("OSMData", &node_block, true);
        write_blob("OSMData", &way_block, false);
        std::fs::write(path, file).expect("test pbf written");
    }
}

#[cfg(test)]
mod tests {
    use super::test_pbf::{TestWay, write_test_pbf};
    use super::*;

    fn tags<'a>(pairs: &[(&'a str, &'a str)]) -> HashMap<&'a str, &'a str> {
        pairs.iter().copied().collect()
    }

    #[test]
    fn out_of_service_track_tags() {
        assert!(is_out_of_service_railway_track(&tags(&[
            ("railway", "construction"),
            ("construction", "rail"),
        ])));
        assert!(is_out_of_service_railway_track(&tags(&[(
            "railway", "disused"
        )])));
        assert!(is_out_of_service_railway_track(&tags(&[(
            "disused:railway",
            "narrow_gauge"
        )])));
        // Operating, removed or non-heavy-rail track is not.
        for pairs in [
            &[("railway", "rail")][..],
            &[("railway", "abandoned")],
            &[("railway", "razed")],
            &[("railway", "construction"), ("construction", "tram")],
            &[("railway", "construction"), ("construction", "subway")],
            &[("railway", "disused"), ("disused:railway", "tram")],
            &[("abandoned:railway", "rail")],
            &[("highway", "construction"), ("construction", "rail")],
        ] {
            assert!(!is_out_of_service_railway_track(&tags(pairs)), "{pairs:?}");
        }
    }

    #[test]
    fn reads_out_of_service_railway_ways_with_their_coordinates() {
        let path = crate::test_util::unique_temp_path("aetrain-osm-pbf").with_extension("pbf");
        write_test_pbf(
            &path,
            &[
                (10, 47.2198, 7.2018),
                (11, 47.2351, 7.2267),
                (12, 47.2387, 7.2759),
                (20, 47.0, 7.0),
                (21, 47.1, 7.1),
            ],
            &[
                TestWay {
                    id: 1,
                    tags: &[("railway", "construction"), ("construction", "rail")],
                    refs: &[10, 11, 12],
                },
                TestWay {
                    id: 2,
                    tags: &[("railway", "rail")],
                    refs: &[20, 21],
                },
            ],
        );
        let lines = read_out_of_service_railway_lines(&path).expect("pbf reads");
        let _ = std::fs::remove_file(&path);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].len(), 3);
        assert!((lines[0][0].0 - 47.2198).abs() < 1e-6);
        assert!((lines[0][2].1 - 7.2759).abs() < 1e-6);
    }

    #[test]
    fn rejects_truncated_files() {
        let path = crate::test_util::unique_temp_path("aetrain-osm-pbf-bad").with_extension("pbf");
        std::fs::write(&path, [0, 0, 0, 9, 1, 2]).expect("write");
        assert!(read_out_of_service_railway_lines(&path).is_err());
        let _ = std::fs::remove_file(&path);
    }
}
