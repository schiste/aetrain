//! Fixed-width record parsing for the GB timetable CIF format (RSPS5046).
//!
//! Only the records the converter needs are decoded: `HD`, `BS`, `BX`, `LO`,
//! `LI`, `LT`. Everything else (`TI`, `TA`, `TD`, `AA`, `CR`, `ZZ`, ...) is
//! skipped; associations are intentionally ignored for now.

use std::io::BufRead;

use anyhow::{Context, Result, bail};
use time::{Date, Month};

/// Short-term-plan indicator. Higher [`Stp::priority`] wins on a given date.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stp {
    /// `P`: permanent (base) schedule.
    Permanent,
    /// `N`: new short-term schedule (no permanent schedule to overlay).
    New,
    /// `O`: overlay of a permanent/new schedule.
    Overlay,
    /// `C`: cancellation of the schedule underneath for the given dates.
    Cancel,
}

impl Stp {
    pub fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            b'P' => Some(Self::Permanent),
            b'N' => Some(Self::New),
            b'O' => Some(Self::Overlay),
            b'C' => Some(Self::Cancel),
            _ => None,
        }
    }

    pub fn as_char(self) -> char {
        match self {
            Self::Permanent => 'P',
            Self::New => 'N',
            Self::Overlay => 'O',
            Self::Cancel => 'C',
        }
    }

    /// Precedence on a running date: C > O > N > P.
    pub fn priority(self) -> u8 {
        match self {
            Self::Permanent => 0,
            Self::New => 1,
            Self::Overlay => 2,
            Self::Cancel => 3,
        }
    }
}

/// Bank-holiday running code (`BS` byte 29).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BankHolidayRule {
    /// Blank: runs regardless.
    Normal,
    /// `X`: does not run on the specified bank-holiday Mondays.
    NotOnBankHoliday,
    /// `G`: does not run on Glasgow holidays.
    NotOnGlasgowHoliday,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocationKind {
    Origin,
    Intermediate,
    Terminus,
}

/// One timing location of a schedule. Times are seconds after midnight of the
/// local time of day written in the file (day rollover is applied later).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub tiploc: String,
    pub kind: LocationKind,
    pub working_arrival: Option<u32>,
    pub working_departure: Option<u32>,
    pub working_pass: Option<u32>,
    pub public_arrival: Option<u32>,
    pub public_departure: Option<u32>,
}

impl Location {
    /// A calling point has at least one public time; passing points and
    /// operational-only stops do not.
    pub fn is_public_stop(&self) -> bool {
        self.public_arrival.is_some() || self.public_departure.is_some()
    }
}

/// A basic schedule (`BS` + `BX` + locations).
#[derive(Clone, Debug)]
pub struct Schedule {
    pub uid: String,
    pub stp: Stp,
    pub date_from: Date,
    pub date_to: Date,
    /// Monday = bit 0 ... Sunday = bit 6.
    pub days: u8,
    pub bank_holiday: BankHolidayRule,
    pub status: u8,
    pub category: String,
    pub identity: String,
    pub atoc: String,
    pub locations: Vec<Location>,
    /// Whether location records were retained (passenger services only).
    pub has_locations: bool,
    /// Order in which the schedule appeared; later wins between equals.
    pub seq: usize,
}

impl Schedule {
    pub fn key(&self) -> (String, Date, Stp) {
        (self.uid.clone(), self.date_from, self.stp)
    }
}

/// Header facts the converter uses.
#[derive(Clone, Debug, Default)]
pub struct CifHeader {
    pub extract_date: Option<Date>,
}

/// Transaction type of a `BS` record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Transaction {
    New,
    Delete,
    Revise,
}

/// Rules deciding which `BS` records keep their location records.
#[derive(Clone, Debug)]
pub struct PassengerFilter {
    pub include_bus_and_ship: bool,
}

impl PassengerFilter {
    /// Passenger rail: status `P`/`1`, excluding empty-coaching-stock and
    /// staff trains. Cancellations are always retained by the caller.
    pub fn keeps(&self, status: u8, category: &str) -> bool {
        let status_ok = match status {
            b'P' | b'1' => true,
            b'B' | b'5' | b'S' | b'4' => self.include_bus_and_ship,
            _ => false,
        };
        status_ok && !matches!(category, "EE" | "EL" | "ES" | "OS")
    }
}

/// Parses a `yymmdd` date. Years 00..=99 map to 2000..=2099.
pub fn parse_yymmdd(text: &str) -> Option<Date> {
    if text.len() != 6 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let yy: i32 = text[0..2].parse().ok()?;
    let mm: u8 = text[2..4].parse().ok()?;
    let dd: u8 = text[4..6].parse().ok()?;
    Date::from_calendar_date(2000 + yy, Month::try_from(mm).ok()?, dd).ok()
}

/// Parses `ddmmyy` (header extract date).
fn parse_ddmmyy(text: &str) -> Option<Date> {
    if text.len() != 6 {
        return None;
    }
    parse_yymmdd(&format!("{}{}{}", &text[4..6], &text[2..4], &text[0..2]))
}

/// Parses `hhmm` with an optional trailing `H` (half minute) into seconds.
/// `0000` in a public-time field means "no public time" and is handled by
/// the caller via [`parse_public_time`].
fn parse_working_time(field: &str) -> Option<u32> {
    let field = field.trim_end();
    let (digits, half) = match field.strip_suffix('H') {
        Some(rest) => (rest, 30),
        None => (field, 0),
    };
    if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hh: u32 = digits[0..2].parse().ok()?;
    let mm: u32 = digits[2..4].parse().ok()?;
    if hh > 23 || mm > 59 {
        return None;
    }
    Some(hh * 3600 + mm * 60 + half)
}

/// Public times are `hhmm`; `0000` (or blank) means not advertised.
fn parse_public_time(field: &str) -> Option<u32> {
    if field.trim().is_empty() || field == "0000" {
        return None;
    }
    parse_working_time(field)
}

fn slice(line: &str, from: usize, to: usize) -> &str {
    let end = to.min(line.len());
    if from >= end { "" } else { &line[from..end] }
}

fn parse_days(field: &str) -> Option<u8> {
    if field.len() != 7 {
        return None;
    }
    let mut mask = 0u8;
    for (index, byte) in field.bytes().enumerate() {
        match byte {
            b'1' => mask |= 1 << index,
            b'0' => {}
            _ => return None,
        }
    }
    Some(mask)
}

/// Streaming CIF reader producing the schedule store contents.
pub struct ParsedCif {
    pub header: CifHeader,
    /// Surviving schedules in file order, after applying `D`/`R` transactions.
    pub schedules: Vec<Schedule>,
}

type ScheduleIndex = std::collections::HashMap<(String, Date, Stp), usize>;

fn push_schedule(
    schedule: Option<Schedule>,
    schedules: &mut Vec<Schedule>,
    index: &mut ScheduleIndex,
    tombstones: &mut std::collections::HashSet<usize>,
) {
    if let Some(schedule) = schedule {
        if let Some(previous) = index.insert(schedule.key(), schedules.len()) {
            tombstones.insert(previous);
        }
        schedules.push(schedule);
    }
}

/// Parses one MCA stream. `seq_start` keeps ordering stable across several
/// files (e.g. a full refresh followed by update files).
pub fn parse_schedules(
    reader: impl BufRead,
    filter: &PassengerFilter,
    seq_start: usize,
) -> Result<ParsedCif> {
    let mut header = CifHeader::default();
    let mut schedules: Vec<Schedule> = Vec::new();
    let mut current: Option<Schedule> = None;
    let mut keep_locations = false;
    let mut seq = seq_start;
    let mut index = ScheduleIndex::new();
    let mut tombstones = std::collections::HashSet::new();

    for (line_number, line) in reader.lines().enumerate() {
        let line = line.with_context(|| format!("failed to read CIF line {}", line_number + 1))?;
        if line.len() < 2 || !line.is_ascii() {
            continue;
        }
        match &line[0..2] {
            "HD" => {
                header.extract_date = parse_ddmmyy(slice(&line, 22, 28));
            }
            "BS" => {
                push_schedule(current.take(), &mut schedules, &mut index, &mut tombstones);
                let transaction = match line.as_bytes().get(2) {
                    Some(b'N') => Transaction::New,
                    Some(b'D') => Transaction::Delete,
                    Some(b'R') => Transaction::Revise,
                    other => bail!("CIF line {}: bad BS transaction {other:?}", line_number + 1),
                };
                let line = format!("{line:<80}");
                let uid = slice(&line, 3, 9).trim().to_string();
                let date_from = parse_yymmdd(slice(&line, 9, 15)).with_context(|| {
                    format!("CIF line {}: bad schedule start date", line_number + 1)
                })?;
                let stp = Stp::from_byte(line.as_bytes()[79])
                    .with_context(|| format!("CIF line {}: bad STP indicator", line_number + 1))?;
                if transaction == Transaction::Delete {
                    // Delete identifies the schedule by UID + start date + STP.
                    if let Some(position) = index.remove(&(uid.clone(), date_from, stp)) {
                        tombstones.insert(position);
                    }
                    keep_locations = false;
                    continue;
                }
                let date_to = match slice(&line, 15, 21).trim() {
                    "" => date_from,
                    // 999999 marks "no end"; clamp to a far-future date.
                    "999999" => Date::from_calendar_date(2099, Month::December, 31)
                        .expect("valid constant date"),
                    text => parse_yymmdd(text).with_context(|| {
                        format!("CIF line {}: bad schedule end date", line_number + 1)
                    })?,
                };
                let days = parse_days(slice(&line, 21, 28)).unwrap_or(0);
                let bank_holiday = match line.as_bytes()[28] {
                    b'X' => BankHolidayRule::NotOnBankHoliday,
                    b'G' => BankHolidayRule::NotOnGlasgowHoliday,
                    _ => BankHolidayRule::Normal,
                };
                let status = line.as_bytes()[29];
                let category = slice(&line, 30, 32).trim().to_string();
                keep_locations = stp != Stp::Cancel && filter.keeps(status, &category);
                current = Some(Schedule {
                    uid,
                    stp,
                    date_from,
                    date_to,
                    days,
                    bank_holiday,
                    status,
                    category,
                    identity: slice(&line, 32, 36).trim().to_string(),
                    atoc: String::new(),
                    locations: Vec::new(),
                    has_locations: keep_locations,
                    seq,
                });
                seq += 1;
            }
            "BX" => {
                if let Some(schedule) = current.as_mut() {
                    schedule.atoc = slice(&line, 11, 13).trim().to_string();
                }
            }
            "LO" | "LI" | "LT" if keep_locations => {
                let Some(schedule) = current.as_mut() else {
                    continue;
                };
                let line = format!("{line:<80}");
                let tiploc = slice(&line, 2, 9).trim().to_string();
                let location = match &line[0..2] {
                    "LO" => Location {
                        tiploc,
                        kind: LocationKind::Origin,
                        working_arrival: None,
                        working_departure: parse_working_time(slice(&line, 10, 15)),
                        working_pass: None,
                        public_arrival: None,
                        public_departure: parse_public_time(slice(&line, 15, 19)),
                    },
                    "LI" => Location {
                        tiploc,
                        kind: LocationKind::Intermediate,
                        working_arrival: parse_working_time(slice(&line, 10, 15)),
                        working_departure: parse_working_time(slice(&line, 15, 20)),
                        working_pass: parse_working_time(slice(&line, 20, 25)),
                        public_arrival: parse_public_time(slice(&line, 25, 29)),
                        public_departure: parse_public_time(slice(&line, 29, 33)),
                    },
                    _ => Location {
                        tiploc,
                        kind: LocationKind::Terminus,
                        working_arrival: parse_working_time(slice(&line, 10, 15)),
                        working_departure: None,
                        working_pass: None,
                        public_arrival: parse_public_time(slice(&line, 15, 19)),
                        public_departure: None,
                    },
                };
                schedule.locations.push(location);
            }
            _ => {}
        }
    }
    push_schedule(current.take(), &mut schedules, &mut index, &mut tombstones);

    let schedules = schedules
        .into_iter()
        .enumerate()
        .filter(|(position, _)| !tombstones.contains(position))
        .map(|(_, schedule)| schedule)
        .collect();
    Ok(ParsedCif { header, schedules })
}

/// A station row from the master station names file (`MSN`, `A` records).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MsnStation {
    pub tiploc: String,
    pub crs: String,
    pub name: String,
}

/// Parses the `A` records of an MSN stream.
pub fn parse_msn(reader: impl BufRead) -> Result<Vec<MsnStation>> {
    let mut stations = Vec::new();
    for (line_number, line) in reader.lines().enumerate() {
        let line = line.with_context(|| format!("failed to read MSN line {}", line_number + 1))?;
        if !line.is_ascii() || !line.starts_with('A') || line.contains("FILE-SPEC") {
            continue;
        }
        let line = format!("{line:<66}");
        let tiploc = slice(&line, 36, 43).trim().to_string();
        let crs = slice(&line, 49, 52).trim().to_string();
        let name = slice(&line, 5, 35).trim().to_string();
        if tiploc.is_empty() || crs.len() != 3 {
            continue;
        }
        stations.push(MsnStation { tiploc, crs, name });
    }
    Ok(stations)
}
