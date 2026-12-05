//! NeTEx service calendar: `DayType` + `DayTypeAssignment` + `OperatingPeriod` /
//! `UicOperatingPeriod` / `OperatingDay` -> concrete service dates.
//!
//! Semantics (EPIP and Nordic profiles): the dates of a day type are the union of
//! its *available* assignments minus the union of its *unavailable*
//! (`isAvailable="false"`) assignments. An assignment is a single `Date`, an
//! `OperatingDayRef`, or a period (`OperatingPeriodRef` / `UicOperatingPeriodRef`);
//! periods are filtered by the day type's `DaysOfWeek` property when it has one.

use std::collections::{BTreeSet, HashMap};

use time::{Date, Duration, Weekday, format_description::FormatItem, macros::format_description};

use crate::xml::Node;

const DATE_FORMAT: &[FormatItem<'static>] = format_description!("[year]-[month]-[day]");

/// Parses `YYYY-MM-DD` or an ISO date-time (the time part is ignored).
pub fn parse_date(text: &str) -> Option<Date> {
    let text = text.trim();
    let date_part = text.get(..10)?;
    Date::parse(date_part, DATE_FORMAT).ok()
}

/// `YYYYMMDD`, the GTFS date format.
pub fn gtfs_date(date: Date) -> String {
    format!(
        "{:04}{:02}{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

fn weekday_bit(day: Weekday) -> u8 {
    1 << day.number_days_from_monday()
}

fn parse_days_of_week(text: &str) -> u8 {
    let mut mask = 0u8;
    for token in text.split_whitespace() {
        mask |= match token.to_ascii_lowercase().as_str() {
            "monday" => 0b0000001,
            "tuesday" => 0b0000010,
            "wednesday" => 0b0000100,
            "thursday" => 0b0001000,
            "friday" => 0b0010000,
            "saturday" => 0b0100000,
            "sunday" => 0b1000000,
            "weekdays" => 0b0011111,
            "weekend" => 0b1100000,
            "everyday" => 0b1111111,
            _ => 0,
        };
    }
    mask
}

#[derive(Debug, Clone)]
enum Bound {
    Date(Date),
    OperatingDay(String),
}

#[derive(Debug, Clone)]
struct Period {
    from: Option<Bound>,
    to: Option<Bound>,
    /// `UicOperatingPeriod` bit string; `None` for a plain `OperatingPeriod`.
    day_bits: Option<String>,
}

#[derive(Debug, Clone)]
enum Target {
    Date(Date),
    OperatingDay(String),
    Period(String),
}

#[derive(Debug, Clone)]
struct Assignment {
    target: Target,
    available: bool,
}

#[derive(Debug, Default)]
pub struct Calendar {
    /// Day type id -> weekday mask (`None` = no restriction).
    day_types: HashMap<String, Option<u8>>,
    assignments: HashMap<String, Vec<Assignment>>,
    operating_days: HashMap<String, Date>,
    periods: HashMap<String, Period>,
    cache: HashMap<String, BTreeSet<Date>>,
    /// `ServiceJourney` id -> operating-day indices of its `DatedServiceJourney`
    /// entries (Nordic / Entur style, where journeys carry no day types).
    dated: HashMap<String, Vec<u32>>,
    operating_day_index: HashMap<String, u32>,
    operating_day_names: Vec<String>,
    /// Longest period (in days) that will be expanded; longer ones are clamped.
    pub max_period_days: i64,
}

impl Calendar {
    pub fn new(max_period_days: i64) -> Self {
        Self {
            max_period_days,
            ..Self::default()
        }
    }

    pub fn ingest(&mut self, node: &Node) {
        let Some(id) = node.id() else { return };
        match node.name.as_str() {
            "DayType" => {
                let mut mask = 0u8;
                let mut any = false;
                for property in node.children_named("properties") {
                    for prop in property.children_named("PropertyOfDay") {
                        if let Some(days) = prop.text_of("DaysOfWeek") {
                            mask |= parse_days_of_week(days);
                            any = true;
                        }
                    }
                }
                self.day_types.insert(id.to_string(), any.then_some(mask));
            }
            "OperatingDay" => {
                if let Some(date) = node.text_of("CalendarDate").and_then(parse_date) {
                    self.operating_days.insert(id.to_string(), date);
                }
            }
            "OperatingPeriod" | "UicOperatingPeriod" => {
                let bound = |date: &str, reference: &str| -> Option<Bound> {
                    node.text_of(date)
                        .and_then(parse_date)
                        .map(Bound::Date)
                        .or_else(|| {
                            node.ref_of(reference)
                                .map(|value| Bound::OperatingDay(value.to_string()))
                        })
                };
                self.periods.insert(
                    id.to_string(),
                    Period {
                        from: bound("FromDate", "FromOperatingDayRef"),
                        to: bound("ToDate", "ToOperatingDayRef"),
                        day_bits: node.text_of("ValidDayBits").map(str::to_string),
                    },
                );
            }
            "DatedServiceJourney" => {
                let alteration = node.text_of("ServiceAlteration").unwrap_or("planned");
                if matches!(
                    alteration.to_ascii_lowercase().as_str(),
                    "cancellation" | "replaced"
                ) {
                    return;
                }
                let (Some(journey), Some(day)) = (
                    node.ref_of("ServiceJourneyRef"),
                    node.ref_of("OperatingDayRef"),
                ) else {
                    return;
                };
                let index = match self.operating_day_index.get(day) {
                    Some(index) => *index,
                    None => {
                        let index = self.operating_day_names.len() as u32;
                        self.operating_day_names.push(day.to_string());
                        self.operating_day_index.insert(day.to_string(), index);
                        index
                    }
                };
                self.dated
                    .entry(journey.to_string())
                    .or_default()
                    .push(index);
            }
            "DayTypeAssignment" => {
                let Some(day_type) = node.ref_of("DayTypeRef") else {
                    return;
                };
                let target = if let Some(date) = node.text_of("Date").and_then(parse_date) {
                    Target::Date(date)
                } else if let Some(reference) = node.ref_of("OperatingDayRef") {
                    Target::OperatingDay(reference.to_string())
                } else if let Some(reference) = node
                    .ref_of("OperatingPeriodRef")
                    .or_else(|| node.ref_of("UicOperatingPeriodRef"))
                {
                    Target::Period(reference.to_string())
                } else {
                    return;
                };
                let available = node
                    .text_of("isAvailable")
                    .or_else(|| node.attr("isAvailable"))
                    .is_none_or(|value| !value.eq_ignore_ascii_case("false"));
                self.assignments
                    .entry(day_type.to_string())
                    .or_default()
                    .push(Assignment { target, available });
            }
            _ => {}
        }
    }

    fn bound_date(&self, bound: &Option<Bound>) -> Option<Date> {
        match bound.as_ref()? {
            Bound::Date(date) => Some(*date),
            Bound::OperatingDay(id) => self.operating_days.get(id).copied(),
        }
    }

    fn period_dates(&self, id: &str, weekdays: Option<u8>) -> Vec<Date> {
        let Some(period) = self.periods.get(id) else {
            return Vec::new();
        };
        let (Some(from), Some(to)) = (self.bound_date(&period.from), self.bound_date(&period.to))
        else {
            return Vec::new();
        };
        let mut dates = Vec::new();
        let mut current = from;
        let mut offset = 0usize;
        while current <= to && (offset as i64) < self.max_period_days {
            let keep = match &period.day_bits {
                Some(bits) => bits.as_bytes().get(offset) == Some(&b'1'),
                None => weekdays.is_none_or(|mask| mask & weekday_bit(current.weekday()) != 0),
            };
            if keep {
                dates.push(current);
            }
            let Some(next) = current.checked_add(Duration::days(1)) else {
                break;
            };
            current = next;
            offset += 1;
        }
        dates
    }

    /// Dates on which `journey` runs through `DatedServiceJourney` entries.
    pub fn dated_dates(&self, journey: &str) -> BTreeSet<Date> {
        self.dated
            .get(journey)
            .into_iter()
            .flatten()
            .filter_map(|index| {
                self.operating_days
                    .get(&self.operating_day_names[*index as usize])
                    .copied()
            })
            .collect()
    }

    /// Service dates of one day type (memoised).
    pub fn dates_for_day_type(&mut self, day_type: &str) -> BTreeSet<Date> {
        if let Some(cached) = self.cache.get(day_type) {
            return cached.clone();
        }
        let weekdays = self.day_types.get(day_type).copied().flatten();
        let mut included = BTreeSet::new();
        let mut excluded = BTreeSet::new();
        if let Some(assignments) = self.assignments.get(day_type) {
            for assignment in assignments {
                let dates: Vec<Date> = match &assignment.target {
                    Target::Date(date) => vec![*date],
                    Target::OperatingDay(id) => {
                        self.operating_days.get(id).copied().into_iter().collect()
                    }
                    Target::Period(id) => self.period_dates(id, weekdays),
                };
                let sink = if assignment.available {
                    &mut included
                } else {
                    &mut excluded
                };
                sink.extend(dates);
            }
        }
        let result: BTreeSet<Date> = included.difference(&excluded).copied().collect();
        self.cache.insert(day_type.to_string(), result.clone());
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::{NodeLimits, stream_entities};

    fn calendar_from(xml: &str) -> Calendar {
        let mut calendar = Calendar::new(800);
        stream_entities(
            xml.as_bytes(),
            &NodeLimits::default(),
            &|name| {
                matches!(
                    name,
                    "DayType"
                        | "DayTypeAssignment"
                        | "OperatingDay"
                        | "OperatingPeriod"
                        | "UicOperatingPeriod"
                )
            },
            &mut |node| {
                calendar.ingest(&node);
                Ok(())
            },
        )
        .unwrap();
        calendar
    }

    fn d(text: &str) -> Date {
        parse_date(text).unwrap()
    }

    #[test]
    fn period_filtered_by_weekday_minus_exceptions() {
        let mut calendar = calendar_from(
            r#"<R>
            <DayType id="weekdays"><properties><PropertyOfDay><DaysOfWeek>Monday Tuesday Wednesday Thursday Friday</DaysOfWeek></PropertyOfDay></properties></DayType>
            <OperatingPeriod id="p"><FromDate>2026-03-02T00:00:00</FromDate><ToDate>2026-03-08T00:00:00</ToDate></OperatingPeriod>
            <DayTypeAssignment id="a1"><DayTypeRef ref="weekdays"/><OperatingPeriodRef ref="p"/></DayTypeAssignment>
            <DayTypeAssignment id="a2"><DayTypeRef ref="weekdays"/><Date>2026-03-04</Date><isAvailable>false</isAvailable></DayTypeAssignment>
            </R>"#,
        );
        let dates = calendar.dates_for_day_type("weekdays");
        let expected: BTreeSet<Date> = ["2026-03-02", "2026-03-03", "2026-03-05", "2026-03-06"]
            .iter()
            .map(|d| parse_date(d).unwrap())
            .collect();
        assert_eq!(dates, expected);
    }

    #[test]
    fn operating_day_refs_and_uic_bits() {
        let mut calendar = calendar_from(
            r#"<R>
            <OperatingDay id="od1"><CalendarDate>2026-06-01</CalendarDate></OperatingDay>
            <OperatingDay id="od2"><CalendarDate>2026-06-04</CalendarDate></OperatingDay>
            <DayType id="dt"/>
            <DayTypeAssignment id="a"><DayTypeRef ref="dt"/><OperatingDayRef ref="od1"/></DayTypeAssignment>
            <UicOperatingPeriod id="u"><FromDate>2026-06-10</FromDate><ToDate>2026-06-14</ToDate><ValidDayBits>10101</ValidDayBits></UicOperatingPeriod>
            <DayType id="uic"/>
            <DayTypeAssignment id="b"><DayTypeRef ref="uic"/><UicOperatingPeriodRef ref="u"/></DayTypeAssignment>
            <OperatingPeriod id="p"><FromOperatingDayRef ref="od1"/><ToOperatingDayRef ref="od2"/></OperatingPeriod>
            <DayType id="ref"/>
            <DayTypeAssignment id="c"><DayTypeRef ref="ref"/><OperatingPeriodRef ref="p"/></DayTypeAssignment>
            </R>"#,
        );
        assert_eq!(calendar.dates_for_day_type("dt"), [d("2026-06-01")].into());
        assert_eq!(
            calendar.dates_for_day_type("uic"),
            [d("2026-06-10"), d("2026-06-12"), d("2026-06-14")].into()
        );
        assert_eq!(calendar.dates_for_day_type("ref").len(), 4);
        assert!(calendar.dates_for_day_type("missing").is_empty());
    }

    #[test]
    fn gtfs_date_format() {
        assert_eq!(gtfs_date(d("2026-01-05")), "20260105");
    }
}
