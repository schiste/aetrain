//! Enumerates the XML documents of a NeTEx delivery: a single `.xml` file, a
//! `.zip` of XML files (possibly with nested `.zip` members, as some national
//! access points publish one archive per operator), or a directory of either.
//!
//! Archives are untrusted: entry counts, nesting depth, decompressed bytes and
//! compression ratios are all bounded by [`ExtractionLimits`].

use std::{
    cell::Cell,
    fs::{self, File},
    io::{self, BufRead, BufReader, Read},
    path::{Path, PathBuf},
    rc::Rc,
};

use anyhow::{Context, Result, bail};
use zip::ZipArchive;

/// Bounds applied while reading archives (decompression-bomb protection).
#[derive(Debug, Clone, Copy)]
pub struct ExtractionLimits {
    /// Total decompressed bytes per pass over the delivery (extraction of nested
    /// archives counts as its own pass).
    pub max_total_bytes: u64,
    /// Decompressed bytes of a single archive entry.
    pub max_entry_bytes: u64,
    /// Entries per archive.
    pub max_entries: usize,
    /// Nesting depth of archives and directories.
    pub max_depth: u8,
    /// Largest accepted decompressed/compressed ratio of one entry.
    pub max_ratio: u64,
}

impl Default for ExtractionLimits {
    fn default() -> Self {
        Self {
            max_total_bytes: 64 << 30,
            max_entry_bytes: 16 << 30,
            max_entries: 500_000,
            max_depth: 3,
            max_ratio: 500,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Root {
    Xml(PathBuf),
    Zip(PathBuf),
}

fn is_xml_name(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".xml")
}

fn is_zip_name(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".zip")
}

/// Reader that enforces the entry size, ratio and shared total budgets.
struct GuardedReader<R> {
    inner: R,
    read: u64,
    compressed: u64,
    limits: ExtractionLimits,
    total: Rc<Cell<u64>>,
}

impl<R: Read> Read for GuardedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let count = self.inner.read(buf)?;
        self.read += count as u64;
        self.total.set(self.total.get() + count as u64);
        let over = |message: &str| {
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                message.to_string(),
            ))
        };
        if self.read > self.limits.max_entry_bytes {
            return over("archive entry exceeds the decompressed size limit");
        }
        if self.total.get() > self.limits.max_total_bytes {
            return over("archive delivery exceeds the total decompressed size limit");
        }
        // 1 MiB of slack so tiny entries are not rejected on ratio alone.
        if self.read > (1 << 20) + self.compressed.max(1).saturating_mul(self.limits.max_ratio) {
            return over("archive entry exceeds the compression ratio limit");
        }
        Ok(count)
    }
}

/// Resolves `input` into concrete roots, extracting nested archives into
/// `scratch` so every later pass can stream them from disk.
pub fn discover_roots(
    input: &Path,
    scratch: &Path,
    limits: &ExtractionLimits,
) -> Result<Vec<Root>> {
    let mut roots = Vec::new();
    let total = Rc::new(Cell::new(0u64));
    collect(input, scratch, &mut roots, 0, limits, &total)?;
    if roots.is_empty() {
        bail!("no NeTEx XML documents found in {}", input.display());
    }
    Ok(roots)
}

fn collect(
    path: &Path,
    scratch: &Path,
    roots: &mut Vec<Root>,
    depth: u8,
    limits: &ExtractionLimits,
    total: &Rc<Cell<u64>>,
) -> Result<()> {
    if depth > limits.max_depth {
        bail!(
            "nested archives deeper than {} levels in {}",
            limits.max_depth,
            path.display()
        );
    }
    if path.is_dir() {
        let mut entries = fs::read_dir(path)
            .with_context(|| format!("failed to read {}", path.display()))?
            .collect::<io::Result<Vec<_>>>()?;
        if entries.len() > limits.max_entries {
            bail!(
                "{} has more than {} entries",
                path.display(),
                limits.max_entries
            );
        }
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            let entry_path = entry.path();
            if entry_path.is_dir() || is_xml_name(&name) || is_zip_name(&name) {
                collect(&entry_path, scratch, roots, depth + 1, limits, total)?;
            }
        }
        return Ok(());
    }
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    if is_zip_name(&name) {
        let file =
            File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
        let mut archive = ZipArchive::new(file)
            .with_context(|| format!("{} is not a valid ZIP archive", path.display()))?;
        if archive.len() > limits.max_entries {
            bail!(
                "{} has {} entries (limit {})",
                path.display(),
                archive.len(),
                limits.max_entries
            );
        }
        let mut has_xml = false;
        let mut nested = Vec::new();
        for index in 0..archive.len() {
            let entry = archive.by_index(index)?;
            if entry.is_dir() {
                continue;
            }
            let entry_name = String::from_utf8_lossy(entry.name_raw()).into_owned();
            if is_xml_name(&entry_name) {
                has_xml = true;
            } else if is_zip_name(&entry_name) {
                nested.push(index);
            }
        }
        if has_xml {
            roots.push(Root::Zip(path.to_path_buf()));
        }
        for index in nested {
            let entry = archive.by_index(index)?;
            let compressed = entry.compressed_size();
            // Entry names are untrusted: only a sanitised counter-based name touches disk.
            let target = scratch.join(format!("nested-{depth}-{}-{index}.zip", roots.len()));
            fs::create_dir_all(scratch)?;
            let mut guarded = GuardedReader {
                inner: entry,
                read: 0,
                compressed,
                limits: *limits,
                total: Rc::clone(total),
            };
            let mut out = File::create(&target)?;
            io::copy(&mut guarded, &mut out).with_context(|| {
                format!("while extracting nested archive from {}", path.display())
            })?;
            drop(out);
            collect(&target, scratch, roots, depth + 1, limits, total)?;
        }
    } else if is_xml_name(&name) {
        roots.push(Root::Xml(path.to_path_buf()));
    } else {
        bail!(
            "unsupported NeTEx input {} (expected .xml, .zip or a directory)",
            path.display()
        );
    }
    Ok(())
}

/// Calls `visit(document_name, reader)` for every XML document in `roots`, in a
/// stable order (roots in discovery order, archive entries in archive order). The
/// reader is bounded by `limits`; the total budget restarts for each call.
pub fn for_each_document(
    roots: &[Root],
    limits: &ExtractionLimits,
    visit: &mut dyn FnMut(&str, &mut dyn BufRead) -> Result<()>,
) -> Result<()> {
    let total = Rc::new(Cell::new(0u64));
    for root in roots {
        match root {
            Root::Xml(path) => {
                let file = File::open(path)
                    .with_context(|| format!("failed to open {}", path.display()))?;
                let size = file.metadata().map(|m| m.len()).unwrap_or(0);
                let label = path.display().to_string();
                let guarded = GuardedReader {
                    inner: file,
                    read: 0,
                    // Plain files are not compressed: ratio check is moot.
                    compressed: size.max(1 << 30),
                    limits: *limits,
                    total: Rc::clone(&total),
                };
                visit(&label, &mut BufReader::with_capacity(1 << 16, guarded))
                    .with_context(|| format!("while reading {label}"))?;
            }
            Root::Zip(path) => {
                let file = File::open(path)
                    .with_context(|| format!("failed to open {}", path.display()))?;
                let mut archive = ZipArchive::new(file)?;
                if archive.len() > limits.max_entries {
                    bail!(
                        "{} has more than {} entries",
                        path.display(),
                        limits.max_entries
                    );
                }
                for index in 0..archive.len() {
                    let entry = archive.by_index(index)?;
                    if entry.is_dir() {
                        continue;
                    }
                    let name = String::from_utf8_lossy(entry.name_raw()).into_owned();
                    if !is_xml_name(&name) {
                        continue;
                    }
                    let label = format!("{}!{name}", path.display());
                    let compressed = entry.compressed_size();
                    let guarded = GuardedReader {
                        inner: entry,
                        read: 0,
                        compressed,
                        limits: *limits,
                        total: Rc::clone(&total),
                    };
                    visit(&label, &mut BufReader::with_capacity(1 << 16, guarded))
                        .with_context(|| format!("while reading {label}"))?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};

    fn temp(stem: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("aetrain-netex-input-{stem}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn zip_with(path: &Path, entries: &[(&str, Vec<u8>)]) {
        let mut zip = ZipWriter::new(File::create(path).unwrap());
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in entries {
            zip.start_file(*name, options).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }

    fn drain(roots: &[Root], limits: &ExtractionLimits) -> Result<u64> {
        let mut bytes = 0u64;
        for_each_document(roots, limits, &mut |_, reader| {
            bytes += io::copy(reader, &mut io::sink())?;
            Ok(())
        })?;
        Ok(bytes)
    }

    #[test]
    fn compression_bomb_entries_are_rejected_by_ratio() {
        let dir = temp("ratio");
        let zip = dir.join("bomb.zip");
        zip_with(&zip, &[("a.xml", vec![b'a'; 8 << 20])]);
        let limits = ExtractionLimits::default();
        let roots = discover_roots(&zip, &dir.join("s"), &limits).unwrap();
        assert!(drain(&roots, &limits).is_err());
        let relaxed = ExtractionLimits {
            max_ratio: 100_000,
            ..limits
        };
        assert_eq!(drain(&roots, &relaxed).unwrap(), 8 << 20);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn total_and_entry_budgets_are_enforced() {
        let dir = temp("budget");
        let zip = dir.join("big.zip");
        let noisy: Vec<u8> = (0..(1u32 << 20))
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        zip_with(&zip, &[("a.xml", noisy.clone()), ("b.xml", noisy)]);
        let base = ExtractionLimits::default();
        let roots = discover_roots(&zip, &dir.join("s"), &base).unwrap();
        let total_cap = ExtractionLimits {
            max_total_bytes: (1 << 20) + (1 << 19),
            ..base
        };
        assert!(drain(&roots, &total_cap).is_err());
        let entry_cap = ExtractionLimits {
            max_entry_bytes: 1 << 19,
            ..base
        };
        assert!(drain(&roots, &entry_cap).is_err());
        assert_eq!(drain(&roots, &base).unwrap(), 2 << 20);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn nesting_depth_and_entry_count_are_capped() {
        let dir = temp("depth");
        let mut data = b"<a/>".to_vec();
        let mut current = dir.join("level0.zip");
        zip_with(&current, &[("x.xml", data.clone())]);
        for level in 1..=5 {
            data = fs::read(&current).unwrap();
            current = dir.join(format!("level{level}.zip"));
            zip_with(&current, &[("inner.zip", data.clone())]);
        }
        let limits = ExtractionLimits::default();
        assert!(discover_roots(&current, &dir.join("s"), &limits).is_err());
        let deep = ExtractionLimits {
            max_depth: 10,
            ..limits
        };
        assert!(discover_roots(&current, &dir.join("s2"), &deep).is_ok());

        let many = dir.join("many.zip");
        zip_with(
            &many,
            &[
                ("1.xml", b"<a/>".to_vec()),
                ("2.xml", b"<a/>".to_vec()),
                ("3.xml", b"<a/>".to_vec()),
            ],
        );
        let few = ExtractionLimits {
            max_entries: 2,
            ..limits
        };
        assert!(discover_roots(&many, &dir.join("s3"), &few).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn nested_extraction_counts_against_the_budget() {
        let dir = temp("nested");
        let inner = dir.join("inner.zip");
        zip_with(&inner, &[("x.xml", vec![b'<'; 1024])]);
        let outer = dir.join("outer.zip");
        zip_with(&outer, &[("inner.zip", fs::read(&inner).unwrap())]);
        let tiny = ExtractionLimits {
            max_total_bytes: 16,
            ..ExtractionLimits::default()
        };
        assert!(discover_roots(&outer, &dir.join("s"), &tiny).is_err());
        let _ = fs::remove_dir_all(dir);
    }
}
