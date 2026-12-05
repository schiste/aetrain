//! GTFS service calendars reduced to one question: which `service_id`s run on
//! the feed's *representative weekday*.
//!
//! Representative-week rule (used for per-edge frequency, see
//! `edge_enrichment`): take the feed's service window (min start / max end
//! over `calendar.txt` and `calendar_dates.txt`), find its midpoint and use the
//! Wednesday closest to it. The midpoint keeps the sample away from the
//! half-empty first and last weeks of a timetable period and from holiday
//! blocks that cluster at the ends; Wednesday avoids Monday/Friday commuter
//! and weekend leisure skews. A service runs on that date if `calendar.txt`
//! says so (weekday flag, inside `start_date..=end_date`), after applying
//! `calendar_dates.txt` exceptions (`1` adds, `2` removes).

use std::{collections::HashSet, fs::File, path::Path};

use anyhow::{Context, Result};
use csv::{ReaderBuilder, Trim};
use serde::Deserialize;
use time::{Date, Month, Weekday};
use zip::ZipArchive;

use crate::sncf::resolve_gtfs_archive_member_name;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServiceCalendars {
    /// `YYYYMMDD` of the representative Wednesday, `None` when the feed has no
    /// calendar data at all.
    pub representative_weekday: Option<String>,
    /// `service_id`s that run on `representative_weekday`.
    pub active_service_ids: HashSet<String>,
}

#[derive(Deserialize)]
struct CalendarRow {
    service_id: String,
    #[serde(default)]
    wednesday: Option<String>,
    start_date: String,
    end_date: String,
}

#[derive(Deserialize)]
struct CalendarDateRow {
    service_id: String,
    date: String,
    exception_type: String,
}

pub fn parse_gtfs_date(input: &str) -> Option<Date> {
    let input = input.trim();
    if input.len() != 8 || !input.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let year: i32 = input[0..4].parse().ok()?;
    let month: u8 = input[4..6].parse().ok()?;
    let day: u8 = input[6..8].parse().ok()?;
    Date::from_calendar_date(year, Month::try_from(month).ok()?, day).ok()
}

pub fn format_gtfs_date(date: Date) -> String {
    format!(
        "{:04}{:02}{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

/// The Wednesday closest to the midpoint of `start..=end` (see module docs).
pub fn representative_wednesday(start: Date, end: Date) -> Date {
    let (start, end) = if end < start {
        (end, start)
    } else {
        (start, end)
    };
    let midpoint =
        Date::from_julian_day((start.to_julian_day() + end.to_julian_day()) / 2).unwrap_or(start);
    let weekday_index = i32::from(midpoint.weekday().number_days_from_monday());
    let wednesday_index = i32::from(Weekday::Wednesday.number_days_from_monday());
    // Offset in -3..=3 to the nearest Wednesday.
    let mut offset = wednesday_index - weekday_index;
    if offset > 3 {
        offset -= 7;
    } else if offset < -3 {
        offset += 7;
    }
    Date::from_julian_day(midpoint.to_julian_day() + offset).unwrap_or(midpoint)
}

type WeeklyService = (String, bool, Date, Date);

/// Service window: widest `calendar.txt` range, or the exception-date range
/// for feeds that only ship `calendar_dates.txt`.
fn service_window(
    weekly: &[WeeklyService],
    exception_window: Option<(Date, Date)>,
) -> Option<(Date, Date)> {
    let mut window: Option<(Date, Date)> = None;
    let mut widen = |date: Date| {
        window = Some(match window {
            Some((low, high)) => (low.min(date), high.max(date)),
            None => (date, date),
        });
    };
    for (_, _, start, end) in weekly {
        widen(*start);
        widen(*end);
    }
    if weekly.is_empty()
        && let Some((low, high)) = exception_window
    {
        widen(low);
        widen(high);
    }
    window
}

/// Services active on `date`: weekly flag inside range, then `exceptions`
/// (only the ones dated `date` matter).
fn active_on(
    weekly: &[WeeklyService],
    date: Date,
    exceptions: &[(String, Date, bool)],
) -> HashSet<String> {
    let mut active = HashSet::<String>::new();
    for (service_id, wednesday, start, end) in weekly {
        if *wednesday && *start <= date && date <= *end {
            active.insert(service_id.clone());
        }
    }
    for (service_id, exception_date, added) in exceptions {
        if *exception_date != date {
            continue;
        }
        if *added {
            active.insert(service_id.clone());
        } else {
            active.remove(service_id);
        }
    }
    active
}

/// Pure core (all exceptions in memory); the loader below streams instead.
#[cfg(test)]
fn resolve_service_calendars(
    weekly: &[WeeklyService],
    exceptions: &[(String, Date, bool)],
) -> ServiceCalendars {
    let exception_window = exceptions.iter().map(|(_, date, _)| *date).fold(
        None,
        |acc: Option<(Date, Date)>, date| {
            Some(acc.map_or((date, date), |(low, high)| (low.min(date), high.max(date))))
        },
    );
    let Some((low, high)) = service_window(weekly, exception_window) else {
        return ServiceCalendars::default();
    };
    let date = representative_wednesday(low, high);
    ServiceCalendars {
        representative_weekday: Some(format_gtfs_date(date)),
        active_service_ids: active_on(weekly, date, exceptions),
    }
}

fn open_member<'a>(
    archive: &'a mut ZipArchive<File>,
    name: &str,
) -> Result<Option<csv::Reader<zip::read::ZipFile<'a, File>>>> {
    let Some(entry) = resolve_gtfs_archive_member_name(archive, name) else {
        return Ok(None);
    };
    let member = archive
        .by_name(&entry)
        .with_context(|| format!("missing {name}"))?;
    Ok(Some(
        ReaderBuilder::new().trim(Trim::All).from_reader(member),
    ))
}

pub fn load_service_calendars(gtfs_path: &Path) -> Result<ServiceCalendars> {
    let file =
        File::open(gtfs_path).with_context(|| format!("failed to open {}", gtfs_path.display()))?;
    let mut archive = ZipArchive::new(file).context("failed to open GTFS archive")?;

    let mut weekly = Vec::<WeeklyService>::new();
    if let Some(mut reader) = open_member(&mut archive, "calendar.txt")? {
        for row in reader.deserialize::<CalendarRow>() {
            let row = row.context("failed to parse GTFS calendar row")?;
            let (Some(start), Some(end)) = (
                parse_gtfs_date(&row.start_date),
                parse_gtfs_date(&row.end_date),
            ) else {
                continue;
            };
            weekly.push((
                row.service_id,
                row.wednesday.as_deref() == Some("1"),
                start,
                end,
            ));
        }
    }

    // Pass 1: exception-date window only (feeds can have millions of rows, so
    // nothing is stored). Pass 2 keeps just the rows on the chosen date.
    let mut exception_window: Option<(Date, Date)> = None;
    if let Some(mut reader) = open_member(&mut archive, "calendar_dates.txt")? {
        for row in reader.deserialize::<CalendarDateRow>() {
            let row = row.context("failed to parse GTFS calendar_dates row")?;
            if let Some(date) = parse_gtfs_date(&row.date) {
                exception_window = Some(
                    exception_window
                        .map_or((date, date), |(low, high)| (low.min(date), high.max(date))),
                );
            }
        }
    }
    let Some((low, high)) = service_window(&weekly, exception_window) else {
        return Ok(ServiceCalendars::default());
    };
    let date = representative_wednesday(low, high);
    let mut exceptions = Vec::<(String, Date, bool)>::new();
    if let Some(mut reader) = open_member(&mut archive, "calendar_dates.txt")? {
        for row in reader.deserialize::<CalendarDateRow>() {
            let row = row.context("failed to parse GTFS calendar_dates row")?;
            if parse_gtfs_date(&row.date) != Some(date) {
                continue;
            }
            match row.exception_type.as_str() {
                "1" => exceptions.push((row.service_id, date, true)),
                "2" => exceptions.push((row.service_id, date, false)),
                _ => {}
            }
        }
    }
    Ok(ServiceCalendars {
        representative_weekday: Some(format_gtfs_date(date)),
        active_service_ids: active_on(&weekly, date, &exceptions),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(value: &str) -> Date {
        parse_gtfs_date(value).expect("valid date")
    }

    #[test]
    fn parses_and_formats_gtfs_dates() {
        assert_eq!(format_gtfs_date(date("20260610")), "20260610");
        assert!(parse_gtfs_date("2026-06-10").is_none());
        assert!(parse_gtfs_date("20261340").is_none());
    }

    #[test]
    fn representative_day_is_the_wednesday_nearest_the_midpoint() {
        // 2026-01-01 .. 2026-12-31 -> midpoint 2026-07-02 (Thursday) -> Wed 07-01.
        let day = representative_wednesday(date("20260101"), date("20261231"));
        assert_eq!(format_gtfs_date(day), "20260701");
        assert_eq!(day.weekday(), Weekday::Wednesday);
        // Reversed bounds are tolerated.
        assert_eq!(
            representative_wednesday(date("20261231"), date("20260101")),
            day
        );
        // A Sunday midpoint resolves to the preceding Wednesday (offset -4 wraps to +3).
        let day = representative_wednesday(date("20260607"), date("20260607"));
        assert_eq!(day.weekday(), Weekday::Wednesday);
    }

    #[test]
    fn exceptions_add_and_remove_services_on_the_representative_day() {
        let weekly = vec![
            ("wk".to_string(), true, date("20260101"), date("20261231")),
            ("sat".to_string(), false, date("20260101"), date("20261231")),
            ("old".to_string(), true, date("20250101"), date("20250630")),
        ];
        let rep = representative_wednesday(date("20250101"), date("20261231"));
        let exceptions = vec![
            ("wk".to_string(), rep, false),
            ("sat".to_string(), rep, true),
        ];
        let calendars = resolve_service_calendars(&weekly, &exceptions);
        assert_eq!(
            calendars.representative_weekday.as_deref(),
            Some(format_gtfs_date(rep).as_str())
        );
        assert!(calendars.active_service_ids.contains("sat"));
        assert!(!calendars.active_service_ids.contains("wk"));
        assert!(!calendars.active_service_ids.contains("old"));
    }

    #[test]
    fn calendar_dates_only_feeds_use_exception_window() {
        let exceptions = vec![
            ("a".to_string(), date("20260601"), true),
            ("a".to_string(), date("20260630"), true),
        ];
        let calendars = resolve_service_calendars(&[], &exceptions);
        let rep = calendars.representative_weekday.expect("window");
        assert!(rep.starts_with("202606"));
        assert!(calendars.active_service_ids.is_empty());
        assert_eq!(
            resolve_service_calendars(&[], &[]),
            ServiceCalendars::default()
        );
    }
}
