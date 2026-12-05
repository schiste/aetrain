//! Running-date computation and STP overlay resolution.
//!
//! For every train UID, each calendar date is served by at most one schedule:
//! among all schedules of that UID that *run* on the date, the highest STP
//! priority wins (`C` > `O` > `N` > `P`), later file order breaking ties. A
//! winning cancellation produces no service on that date.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use time::{Date, Duration, Month, Weekday};

use crate::records::{BankHolidayRule, Schedule, Stp};

/// England & Wales bank holidays (gov.uk, OGL v3.0), 2025-2029.
const ENGLAND_WALES_BANK_HOLIDAYS: &[(i32, u8, u8)] = &[
    (2025, 1, 1),
    (2025, 4, 18),
    (2025, 4, 21),
    (2025, 5, 5),
    (2025, 5, 26),
    (2025, 8, 25),
    (2025, 12, 25),
    (2025, 12, 26),
    (2026, 1, 1),
    (2026, 4, 3),
    (2026, 4, 6),
    (2026, 5, 4),
    (2026, 5, 25),
    (2026, 8, 31),
    (2026, 12, 25),
    (2026, 12, 28),
    (2027, 1, 1),
    (2027, 3, 26),
    (2027, 3, 29),
    (2027, 5, 3),
    (2027, 5, 31),
    (2027, 8, 30),
    (2027, 12, 27),
    (2027, 12, 28),
    (2028, 1, 3),
    (2028, 4, 14),
    (2028, 4, 17),
    (2028, 5, 1),
    (2028, 5, 29),
    (2028, 8, 28),
    (2028, 12, 25),
    (2028, 12, 26),
    (2029, 1, 1),
    (2029, 3, 30),
    (2029, 4, 2),
    (2029, 5, 7),
    (2029, 5, 28),
    (2029, 8, 27),
    (2029, 12, 25),
    (2029, 12, 26),
];

/// Dates on which `X` ("not on bank holiday Mondays") schedules do not run.
///
/// The CIF specification names bank holiday *Mondays*, so only England &
/// Wales bank holidays that fall on a Monday are included by default. Other
/// bank holidays (Christmas, New Year, Good Friday) are handled by the
/// timetable planners with explicit STP schedules.
pub fn default_bank_holiday_mondays() -> BTreeSet<Date> {
    ENGLAND_WALES_BANK_HOLIDAYS
        .iter()
        .filter_map(|&(year, month, day)| {
            Date::from_calendar_date(year, Month::try_from(month).ok()?, day).ok()
        })
        .filter(|date| date.weekday() == Weekday::Monday)
        .collect()
}

/// Calendar inputs for running-date computation.
#[derive(Clone, Debug)]
pub struct RunningCalendar {
    pub bank_holidays: BTreeSet<Date>,
    pub glasgow_holidays: BTreeSet<Date>,
    pub window_start: Date,
    pub window_end: Date,
}

fn weekday_bit(date: Date) -> u8 {
    1 << date.weekday().number_days_from_monday()
}

/// Dates within the calendar window on which `schedule` runs on its own
/// terms (ignoring other schedules).
pub fn running_dates(schedule: &Schedule, calendar: &RunningCalendar) -> BTreeSet<Date> {
    let start = schedule.date_from.max(calendar.window_start);
    let end = schedule.date_to.min(calendar.window_end);
    let mut dates = BTreeSet::new();
    let mut date = start;
    while date <= end {
        let runs_on_weekday = schedule.days & weekday_bit(date) != 0;
        let excluded = match schedule.bank_holiday {
            BankHolidayRule::Normal => false,
            BankHolidayRule::NotOnBankHoliday => calendar.bank_holidays.contains(&date),
            BankHolidayRule::NotOnGlasgowHoliday => calendar.glasgow_holidays.contains(&date),
        };
        if runs_on_weekday && !excluded {
            dates.insert(date);
        }
        match date.checked_add(Duration::days(1)) {
            Some(next) => date = next,
            None => break,
        }
    }
    dates
}

/// A schedule together with the dates it actually serves after overlays.
#[derive(Debug)]
pub struct EffectiveSchedule<'a> {
    pub schedule: &'a Schedule,
    pub dates: BTreeSet<Date>,
}

/// Resolves STP overlays for every UID and returns, per winning non-cancel
/// schedule, the dates it serves. Output is sorted by (uid, stp priority,
/// date_from, seq) for determinism.
pub fn resolve_effective_schedules<'a>(
    schedules: &'a [Schedule],
    calendar: &RunningCalendar,
) -> Vec<EffectiveSchedule<'a>> {
    let mut by_uid: BTreeMap<&str, Vec<&Schedule>> = BTreeMap::new();
    for schedule in schedules {
        by_uid
            .entry(schedule.uid.as_str())
            .or_default()
            .push(schedule);
    }

    let mut output = Vec::new();
    for (_uid, group) in by_uid {
        // date -> (priority, seq, schedule index in `group`)
        let mut winners: HashMap<Date, (u8, usize, usize)> = HashMap::new();
        for (position, schedule) in group.iter().enumerate() {
            for date in running_dates(schedule, calendar) {
                let candidate = (schedule.stp.priority(), schedule.seq, position);
                winners
                    .entry(date)
                    .and_modify(|current| {
                        if (candidate.0, candidate.1) > (current.0, current.1) {
                            *current = candidate;
                        }
                    })
                    .or_insert(candidate);
            }
        }
        let mut served: BTreeMap<usize, BTreeSet<Date>> = BTreeMap::new();
        for (date, (_, _, position)) in winners {
            served.entry(position).or_default().insert(date);
        }
        for (position, dates) in served {
            let schedule = group[position];
            if schedule.stp == Stp::Cancel || !schedule.has_locations {
                continue;
            }
            output.push(EffectiveSchedule { schedule, dates });
        }
    }
    output.sort_by_key(|effective| {
        (
            effective.schedule.uid.clone(),
            effective.schedule.stp.priority(),
            effective.schedule.date_from,
            effective.schedule.seq,
        )
    });
    output
}
