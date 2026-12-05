//! Record-level parsing edge cases built from inline, column-exact lines.

use std::io::{BufReader, Cursor};

use aetrain_cif::{
    PassengerFilter, parse_naptan_rail, parse_schedules,
    records::{Stp, parse_yymmdd},
};

/// Builds a column-exact 80 character `BS` record.
fn bs(transaction: char, uid: &str, from: &str, to: &str, days: &str, stp: char) -> String {
    let line = format!(
        "BS{transaction}{uid:<6}{from}{to}{days} PXX{ident:<4}{headcode:<4}{course:<1}{service:<8}{portion:<1}{power:<3}{load:<4}125{opchar:<6}S   {catering:<4}{brand:<4} {stp}",
        ident = "1A01",
        headcode = "1A01",
        course = "",
        service = "",
        portion = "",
        power = "EMU",
        load = "",
        opchar = "",
        catering = "",
        brand = "",
    );
    assert_eq!(line.len(), 80, "{line:?}");
    line
}

fn parse(text: &str) -> Vec<aetrain_cif::records::Schedule> {
    parse_schedules(
        BufReader::new(Cursor::new(text.as_bytes().to_vec())),
        &PassengerFilter {
            include_bus_and_ship: false,
        },
        0,
    )
    .unwrap()
    .schedules
}

#[test]
fn open_ended_end_date_is_clamped_to_far_future() {
    let schedules = parse(&bs('N', "X00001", "260105", "999999", "1111111", 'P'));
    assert_eq!(schedules.len(), 1);
    assert_eq!(schedules[0].date_to.year(), 2099);
}

#[test]
fn blank_end_date_defaults_to_start_date() {
    let schedules = parse(&bs('N', "X00001", "260105", "      ", "1111111", 'N'));
    assert_eq!(schedules[0].date_to, schedules[0].date_from);
    assert_eq!(schedules[0].stp, Stp::New);
}

#[test]
fn days_mask_maps_monday_to_bit_zero() {
    let schedules = parse(&bs('N', "X00001", "260105", "260105", "1000001", 'P'));
    assert_eq!(schedules[0].days, 0b100_0001);
}

#[test]
fn later_record_with_same_identity_replaces_earlier_one() {
    let text = format!(
        "{}\n{}\n",
        bs('N', "X00001", "260105", "260110", "1111111", 'P'),
        bs('R', "X00001", "260105", "260112", "1111111", 'P'),
    );
    let schedules = parse(&text);
    assert_eq!(schedules.len(), 1);
    assert_eq!(schedules[0].date_to.day(), 12);
}

#[test]
fn delete_removes_the_identified_schedule_only() {
    let text = format!(
        "{}\n{}\n{}\n",
        bs('N', "X00001", "260105", "260110", "1111111", 'P'),
        bs('N', "X00001", "260105", "260110", "1111111", 'O'),
        bs('D', "X00001", "260105", "260110", "1111111", 'P'),
    );
    let schedules = parse(&text);
    assert_eq!(schedules.len(), 1);
    assert_eq!(schedules[0].stp, Stp::Overlay);
}

#[test]
fn malformed_dates_are_reported_with_line_numbers() {
    let error = parse_schedules(
        BufReader::new(Cursor::new(
            bs('N', "X00001", "26AB05", "260110", "1111111", 'P').into_bytes(),
        )),
        &PassengerFilter {
            include_bus_and_ship: false,
        },
        0,
    )
    .err()
    .unwrap();
    assert!(error.to_string().contains("line 1"));
    assert_eq!(parse_yymmdd("260230"), None);
}

#[test]
fn unknown_records_and_non_ascii_lines_are_skipped() {
    let text = format!(
        "TI......\nAA.....\nZZ\nbad line é\n{}\n",
        bs('N', "X00001", "260105", "260110", "1111111", 'P')
    );
    assert_eq!(parse(&text).len(), 1);
}

#[test]
fn naptan_parser_keeps_only_active_rail_access_areas() {
    let csv = "ATCOCode,CommonName,Longitude,Latitude,StopType,Status\n\
9100ABDARE,Aberdare Rail Station,-3.44,51.71,RLY,active\n\
9100PLAT,Some Platform,-3.4,51.7,RPL,active\n\
9100GONE,Gone Rail Station,-3.4,51.7,RLY,inactive\n\
9100BADLAT,Bad Rail Station,-3.4,999,RLY,active\n\
490000123,Bus stop,-3.4,51.7,BCT,active\n";
    let rows = parse_naptan_rail(csv.as_bytes()).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].tiploc, "ABDARE");
    assert_eq!(rows[0].name, "Aberdare");
}

#[test]
fn naptan_parser_rejects_files_without_required_columns() {
    assert!(parse_naptan_rail("a,b\n1,2\n".as_bytes()).is_err());
}
