//! Enumerates the XML documents of a NeTEx delivery: a single `.xml` file, a
//! `.zip` of XML files (possibly with nested `.zip` members, as some national
//! access points publish one archive per operator), or a directory of either.

use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use zip::ZipArchive;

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

/// Resolves `input` into concrete roots, extracting nested archives into
/// `scratch` so every later pass can stream them from disk.
pub fn discover_roots(input: &Path, scratch: &Path) -> Result<Vec<Root>> {
    let mut roots = Vec::new();
    collect(input, scratch, &mut roots, 0)?;
    if roots.is_empty() {
        bail!("no NeTEx XML documents found in {}", input.display());
    }
    Ok(roots)
}

fn collect(path: &Path, scratch: &Path, roots: &mut Vec<Root>, depth: u8) -> Result<()> {
    if depth > 3 {
        bail!("nested archives deeper than 3 levels in {}", path.display());
    }
    if path.is_dir() {
        let mut entries = fs::read_dir(path)
            .with_context(|| format!("failed to read {}", path.display()))?
            .collect::<io::Result<Vec<_>>>()?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            let entry_path = entry.path();
            if entry_path.is_dir() || is_xml_name(&name) || is_zip_name(&name) {
                collect(&entry_path, scratch, roots, depth + 1)?;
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
            let mut entry = archive.by_index(index)?;
            // Entry names are untrusted: only a sanitised counter-based name touches disk.
            let target = scratch.join(format!("nested-{depth}-{}-{index}.zip", roots.len()));
            fs::create_dir_all(scratch)?;
            let mut out = File::create(&target)?;
            io::copy(&mut entry, &mut out)?;
            drop(out);
            collect(&target, scratch, roots, depth + 1)?;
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
/// stable order (roots in discovery order, archive entries in archive order).
pub fn for_each_document(
    roots: &[Root],
    visit: &mut dyn FnMut(&str, &mut dyn BufRead) -> Result<()>,
) -> Result<()> {
    for root in roots {
        match root {
            Root::Xml(path) => {
                let file = File::open(path)
                    .with_context(|| format!("failed to open {}", path.display()))?;
                let label = path.display().to_string();
                visit(&label, &mut BufReader::with_capacity(1 << 16, file))
                    .with_context(|| format!("while reading {label}"))?;
            }
            Root::Zip(path) => {
                let file = File::open(path)
                    .with_context(|| format!("failed to open {}", path.display()))?;
                let mut archive = ZipArchive::new(file)?;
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
                    visit(&label, &mut BufReader::with_capacity(1 << 16, entry))
                        .with_context(|| format!("while reading {label}"))?;
                }
            }
        }
    }
    Ok(())
}
