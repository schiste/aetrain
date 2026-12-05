//! `netex-to-gtfs <input> <output.zip> [--timezone TZ] [--ferry] [--from YYYY-MM-DD] [--to YYYY-MM-DD] [--gazetteer FILE.csv] [--id-scope auto|global|document]`

use std::{env, path::PathBuf, process::ExitCode};

use aetrain_netex::{ConvertOptions, IdScope, convert_to_gtfs_zip, parse_cli_date};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> anyhow::Result<()> {
    let mut args = env::args().skip(1);
    let mut positional = Vec::new();
    let mut options = ConvertOptions::default();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--timezone" => options.agency_timezone = args.next().unwrap_or_default(),
            "--ferry" => options.include_ferry = true,
            "--from" => options.service_start = args.next().as_deref().and_then(parse_cli_date),
            "--to" => options.service_end = args.next().as_deref().and_then(parse_cli_date),
            "--gazetteer" => options.gazetteer = args.next().map(PathBuf::from),
            "--id-scope" => {
                options.id_scope = match args.next().as_deref() {
                    Some("auto") => IdScope::Auto,
                    Some("global") => IdScope::Global,
                    Some("document") => IdScope::PerDocument,
                    other => anyhow::bail!("unknown --id-scope {other:?}"),
                }
            }
            _ => positional.push(PathBuf::from(arg)),
        }
    }
    let [input, output] = positional.as_slice() else {
        anyhow::bail!(
            "usage: netex-to-gtfs <input> <output.zip> [--timezone TZ] [--ferry] [--from DATE] [--to DATE] [--gazetteer FILE.csv] [--id-scope auto|global|document]"
        );
    };
    let report = convert_to_gtfs_zip(input, output, &options)?;
    println!("{report:#?}");
    Ok(())
}
