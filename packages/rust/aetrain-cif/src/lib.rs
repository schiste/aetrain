//! Converts the Great Britain rail timetable (CIF, RSPS5046) into GTFS.
//!
//! * `MCA` schedule records (`BS`/`BX`/`LO`/`LI`/`LT`) are parsed and short-term
//!   plan (STP) overlays applied per running date ([`schedule`]).
//! * The `MSN` file maps TIPLOCs to CRS codes; stations are keyed by CRS.
//! * CIF carries no coordinates, so they come from NaPTAN rail access areas
//!   (`9100<TIPLOC>`, published by the Department for Transport under the
//!   Open Government Licence v3.0).
//! * Associations are ignored for now.

pub mod gtfs;
pub mod records;
pub mod schedule;

use std::{
    collections::BTreeSet,
    fs::File,
    io::{BufReader, Cursor, Read, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use time::Date;
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

pub use gtfs::{ConvertSummary, GtfsFeed, NaptanRail, StationIndex, StationInfo, build_gtfs};
pub use records::{PassengerFilter, parse_msn, parse_schedules};

/// Conversion settings. `Default` is what the pipeline uses.
#[derive(Clone, Debug)]
pub struct ConvertOptions {
    /// Explicit date window; otherwise derived from the CIF header/data.
    pub window: Option<(Date, Date)>,
    /// Cap on the derived window length.
    pub max_window_days: i64,
    /// Dates on which `X` schedules do not run. `None` = built-in England &
    /// Wales bank holiday Mondays.
    pub bank_holidays: Option<BTreeSet<Date>>,
    /// Dates on which `G` schedules do not run. Empty by default (no open
    /// authoritative Glasgow list is bundled).
    pub glasgow_holidays: BTreeSet<Date>,
    /// Keep bus (`B`/`5`) and ship (`S`/`4`) services. Off by default: they are
    /// not rail and the pipeline would drop them anyway.
    pub include_bus_and_ship: bool,
    /// Optional MSN path when the CIF input is a plain MCA file.
    pub msn_path: Option<PathBuf>,
}

impl Default for ConvertOptions {
    fn default() -> Self {
        Self {
            window: None,
            max_window_days: 400,
            bank_holidays: None,
            glasgow_holidays: BTreeSet::new(),
            include_bus_and_ship: false,
            msn_path: None,
        }
    }
}

/// Parses a NaPTAN access-node CSV, keeping rail access areas (`9100<TIPLOC>`).
pub fn parse_naptan_rail(reader: impl Read) -> Result<Vec<NaptanRail>> {
    let mut csv_reader = csv::ReaderBuilder::new()
        .flexible(true)
        .trim(csv::Trim::All)
        .from_reader(reader);
    let headers = csv_reader
        .headers()
        .context("NaPTAN CSV has no header")?
        .clone();
    let column = |name: &str| {
        headers
            .iter()
            .position(|header| header.trim_start_matches('\u{feff}') == name)
    };
    let (Some(atco), Some(lat), Some(lon)) =
        (column("ATCOCode"), column("Latitude"), column("Longitude"))
    else {
        bail!("NaPTAN CSV must have ATCOCode, Latitude and Longitude columns");
    };
    let name = column("CommonName");
    let stop_type = column("StopType");
    let status = column("Status");

    let mut rows = Vec::new();
    for record in csv_reader.records() {
        let record = record.context("failed to read NaPTAN row")?;
        let atco_code = record.get(atco).unwrap_or("");
        let Some(tiploc) = atco_code.strip_prefix("9100") else {
            continue;
        };
        if stop_type.is_some_and(|i| record.get(i).is_some_and(|t| t != "RLY")) {
            continue;
        }
        if status.is_some_and(|i| {
            record
                .get(i)
                .is_some_and(|s| !s.is_empty() && s != "active")
        }) {
            continue;
        }
        let (Ok(lat), Ok(lon)) = (
            record.get(lat).unwrap_or("").parse::<f64>(),
            record.get(lon).unwrap_or("").parse::<f64>(),
        ) else {
            continue;
        };
        if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
            continue;
        }
        let display = name
            .and_then(|i| record.get(i))
            .unwrap_or("")
            .trim_end_matches(" Rail Station")
            .trim()
            .to_string();
        rows.push(NaptanRail {
            tiploc: tiploc.to_string(),
            name: display,
            lat,
            lon,
        });
    }
    Ok(rows)
}

fn is_mca_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    let stem = upper.strip_suffix(".TXT").unwrap_or(&upper);
    stem.ends_with("MCA") || stem.ends_with(".CIF")
}

fn is_msn_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper
        .strip_suffix(".TXT")
        .unwrap_or(&upper)
        .ends_with("MSN")
}

/// Raw CIF inputs read from disk.
struct CifInputs {
    mca: Vec<Vec<u8>>,
    msn: Vec<u8>,
}

fn read_cif_inputs(path: &Path, options: &ConvertOptions) -> Result<CifInputs> {
    let mut file =
        File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
    let mut magic = [0u8; 2];
    let is_zip = file.read(&mut magic)? == 2 && &magic == b"PK";
    drop(file);
    if is_zip {
        let file = File::open(path)?;
        let mut archive = ZipArchive::new(file).context("failed to open CIF zip")?;
        let mut mca_names = Vec::new();
        let mut msn_name = None;
        for index in 0..archive.len() {
            let name = String::from_utf8_lossy(archive.by_index(index)?.name_raw()).into_owned();
            if is_msn_name(&name) {
                msn_name = Some(name);
            } else if is_mca_name(&name) {
                mca_names.push(name);
            }
        }
        mca_names.sort();
        if mca_names.is_empty() {
            bail!("CIF zip contains no MCA (schedule) file");
        }
        let msn_name = msn_name.context("CIF zip contains no MSN (station names) file")?;
        let mut mca = Vec::new();
        for name in mca_names {
            let mut bytes = Vec::new();
            archive.by_name(&name)?.read_to_end(&mut bytes)?;
            mca.push(bytes);
        }
        let mut msn = Vec::new();
        archive.by_name(&msn_name)?.read_to_end(&mut msn)?;
        return Ok(CifInputs { mca, msn });
    }

    let mca = std::fs::read(path)?;
    let msn_path = match &options.msn_path {
        Some(path) => path.clone(),
        None => find_sibling_msn(path)
            .context("plain MCA input needs an MSN file (pass msn_path or place it alongside)")?,
    };
    Ok(CifInputs {
        mca: vec![mca],
        msn: std::fs::read(msn_path)?,
    })
}

fn find_sibling_msn(mca: &Path) -> Option<PathBuf> {
    let dir = mca.parent()?;
    let mut candidates = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(is_msn_name)
        })
        .collect::<Vec<_>>();
    candidates.sort();
    candidates.into_iter().next()
}

/// Converts in-memory inputs to a GTFS feed. Exposed for tests and tooling.
pub fn convert_bytes(
    mca_files: &[&[u8]],
    msn: &[u8],
    naptan_csv: &[u8],
    options: &ConvertOptions,
) -> Result<(GtfsFeed, ConvertSummary)> {
    let filter = PassengerFilter {
        include_bus_and_ship: options.include_bus_and_ship,
    };
    let mut header = records::CifHeader::default();
    let mut schedules = Vec::new();
    for bytes in mca_files {
        let parsed = parse_schedules(
            BufReader::new(Cursor::new(*bytes)),
            &filter,
            schedules.len(),
        )?;
        if parsed.header.extract_date.is_some() {
            header = parsed.header;
        }
        schedules.extend(parsed.schedules);
    }
    // Later files may delete/replace schedules from earlier ones: re-run the
    // identity de-duplication across files, keeping the later copy.
    let mut seen = std::collections::HashMap::new();
    for (position, schedule) in schedules.iter().enumerate() {
        seen.insert(schedule.key(), position);
    }
    let schedules = schedules
        .into_iter()
        .enumerate()
        .filter(|(position, schedule)| seen.get(&schedule.key()) == Some(position))
        .map(|(_, schedule)| schedule)
        .collect::<Vec<_>>();

    let msn_rows = parse_msn(BufReader::new(Cursor::new(msn)))?;
    let naptan = parse_naptan_rail(Cursor::new(naptan_csv))?;
    let index = StationIndex::new(&msn_rows, &naptan);
    Ok(build_gtfs(&header, &schedules, &index, options))
}

/// Writes a feed as a deterministic zip (fixed timestamps, sorted entries).
pub fn write_gtfs_zip(feed: &GtfsFeed, output: &Path) -> Result<()> {
    let tmp = output.with_extension("zip.tmp");
    {
        let file =
            File::create(&tmp).with_context(|| format!("failed to create {}", tmp.display()))?;
        let mut writer = ZipWriter::new(file);
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default());
        for (name, body) in &feed.files {
            writer.start_file(*name, options)?;
            writer.write_all(body.as_bytes())?;
        }
        writer.finish()?;
    }
    std::fs::rename(&tmp, output).with_context(|| format!("failed to write {}", output.display()))
}

/// Converts a CIF file/zip plus a NaPTAN CSV into a GTFS zip.
pub fn convert_cif_to_gtfs(
    cif: &Path,
    naptan_csv: &Path,
    output: &Path,
    options: &ConvertOptions,
) -> Result<ConvertSummary> {
    let inputs = read_cif_inputs(cif, options)?;
    let naptan = std::fs::read(naptan_csv)
        .with_context(|| format!("failed to read {}", naptan_csv.display()))?;
    let mca_refs = inputs.mca.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let (feed, summary) = convert_bytes(&mca_refs, &inputs.msn, &naptan, options)?;
    if summary.trips == 0 {
        bail!("CIF conversion produced no trips ({summary})");
    }
    write_gtfs_zip(&feed, output)?;
    Ok(summary)
}
