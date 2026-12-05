use std::{env, path::PathBuf};

use aetrain_cif::{ConvertOptions, convert_cif_to_gtfs};
use anyhow::{Context, Result, bail};

const USAGE: &str = "Usage: aetrain-cif convert --cif PATH --stations NAPTAN.csv --out GTFS.zip [--msn PATH]
  --cif       RDG timetable zip (MCA + MSN) or a plain MCA file
  --stations  NaPTAN access-node CSV (rail area 910): https://naptan.api.dft.gov.uk/v1/access-nodes?dataFormat=csv&atcoAreaCodes=910
  --out       Output GTFS zip
  --msn       MSN file when --cif is a plain MCA file";

fn main() -> Result<()> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    if args.first().map(String::as_str) != Some("convert") {
        println!("{USAGE}");
        return Ok(());
    }
    let (mut cif, mut stations, mut out, mut msn) = (None, None, None, None);
    let mut index = 1;
    while index < args.len() {
        let value = args
            .get(index + 1)
            .map(PathBuf::from)
            .with_context(|| format!("missing value for {}", args[index]))?;
        match args[index].as_str() {
            "--cif" => cif = Some(value),
            "--stations" => stations = Some(value),
            "--out" => out = Some(value),
            "--msn" => msn = Some(value),
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
        index += 2;
    }
    let options = ConvertOptions {
        msn_path: msn,
        ..ConvertOptions::default()
    };
    let summary = convert_cif_to_gtfs(
        &cif.context("--cif is required")?,
        &stations.context("--stations is required")?,
        &out.context("--out is required")?,
        &options,
    )?;
    println!("{summary}");
    Ok(())
}
