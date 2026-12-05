//! `netex-to-gtfs <input> <output.zip> [--timezone TZ] [--ferry] [--from YYYY-MM-DD] [--to YYYY-MM-DD]`

use std::{env, path::PathBuf, process::ExitCode};

use aetrain_netex::{ConvertOptions, convert_to_gtfs_zip, parse_cli_date};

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
            _ => positional.push(PathBuf::from(arg)),
        }
    }
    let [input, output] = positional.as_slice() else {
        anyhow::bail!(
            "usage: netex-to-gtfs <input> <output.zip> [--timezone TZ] [--ferry] [--from DATE] [--to DATE]"
        );
    };
    let report = convert_to_gtfs_zip(input, output, &options)?;
    println!("{report:#?}");
    Ok(())
}
