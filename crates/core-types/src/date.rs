//! Civil dates (`YYYY-MM-DD`) and the shared parser of the quick date syntax used by
//! tasks: `today tomorrow fri +3d +2w 2026-12-03 12-03 3.12.`. One implementation
//! for the CLI, the operations and (through the protocol) the UI.

use std::fmt;

/// A proleptic Gregorian calendar date.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CivilDate {
    /// Year.
    pub year: i32,
    /// Month 1-12.
    pub month: u32,
    /// Day 1-31.
    pub day: u32,
}

const fn leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn month_len(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if leap(y) => 29,
        _ => 28,
    }
}

impl CivilDate {
    /// A valid date, or `None`.
    #[must_use]
    pub fn new(year: i32, month: u32, day: u32) -> Option<Self> {
        ((1..=9999).contains(&year)
            && (1..=12).contains(&month)
            && day >= 1
            && day <= month_len(year, month))
        .then_some(Self { year, month, day })
    }

    /// Parses exactly `YYYY-MM-DD`.
    #[must_use]
    pub fn parse_iso(s: &str) -> Option<Self> {
        let b = s.as_bytes();
        if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
            return None;
        }
        let num = |r: std::ops::Range<usize>| -> Option<u32> {
            s.get(r)
                .filter(|t| t.bytes().all(|c| c.is_ascii_digit()))?
                .parse()
                .ok()
        };
        Self::new(i32::try_from(num(0..4)?).ok()?, num(5..7)?, num(8..10)?)
    }

    /// Days since 1970-01-01 (Howard Hinnant's `days_from_civil`).
    #[must_use]
    pub fn to_days(self) -> i64 {
        let y = i64::from(self.year) - i64::from(self.month <= 2);
        let era = y.div_euclid(400);
        let yoe = y.rem_euclid(400);
        let m = i64::from(self.month);
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(self.day) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// The date `days` after 1970-01-01.
    #[must_use]
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn from_days(days: i64) -> Self {
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
        Self { year, month, day }
    }

    /// Day of the week, 0 = Monday.
    #[must_use]
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn weekday(self) -> u32 {
        (self.to_days() + 3).rem_euclid(7) as u32
    }

    /// The date `n` days later (earlier if negative).
    #[must_use]
    pub fn add_days(self, n: i64) -> Self {
        Self::from_days(self.to_days() + n)
    }
}

impl fmt::Display for CivilDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

const WEEKDAYS: [(&str, &str); 7] = [
    ("mon", "monday"),
    ("tue", "tuesday"),
    ("wed", "wednesday"),
    ("thu", "thursday"),
    ("fri", "friday"),
    ("sat", "saturday"),
    ("sun", "sunday"),
];

/// Parses a date as people type it, relative to `today`.
///
/// - `today`, `tod`, `tomorrow`, `tom`
/// - `mon`..`sun` or full names: the next such day, `today` excluded
/// - `+3d`, `+2w`
/// - `2026-12-03`
/// - `12-03` and `3.12.`: the next occurrence (today included)
///
/// # Errors
/// A message for anything else (no guessing).
pub fn parse_when(input: &str, today: CivilDate) -> Result<CivilDate, String> {
    let s = input.trim().to_ascii_lowercase();
    let bad = || {
        format!(
            "cannot read {input:?} as a date (try today, tomorrow, fri, +3d, 12-03, 2026-12-03)"
        )
    };
    match s.as_str() {
        "today" | "tod" => return Ok(today),
        "tomorrow" | "tom" => return Ok(today.add_days(1)),
        _ => {}
    }
    if let Some(i) = WEEKDAYS.iter().position(|(a, b)| s == *a || s == *b) {
        let want = u32::try_from(i).unwrap_or(0);
        let delta = (want + 7 - today.weekday() - 1) % 7 + 1;
        return Ok(today.add_days(i64::from(delta)));
    }
    if let Some(rest) = s.strip_prefix('+') {
        let (n, unit) = rest.split_at(rest.len().saturating_sub(1));
        let n: i64 = n.parse().map_err(|_| bad())?;
        let mul = match unit {
            "d" => 1,
            "w" => 7,
            _ => return Err(bad()),
        };
        if n > 36_500 {
            return Err(bad());
        }
        return Ok(today.add_days(n * mul));
    }
    if let Some(d) = CivilDate::parse_iso(&s) {
        return Ok(d);
    }
    let md = if let Some((m, d)) = s.split_once('-') {
        Some((m, d))
    } else {
        s.strip_suffix('.')
            .and_then(|r| r.split_once('.'))
            .map(|(d, m)| (m, d))
    };
    if let Some((m, d)) = md {
        let (m, d): (u32, u32) = (m.parse().map_err(|_| bad())?, d.parse().map_err(|_| bad())?);
        for y in [today.year, today.year + 1] {
            if let Some(c) = CivilDate::new(y, m, d)
                && c >= today
            {
                return Ok(c);
            }
        }
    }
    Err(bad())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> CivilDate {
        CivilDate::parse_iso(s).unwrap()
    }

    #[test]
    fn days_round_trip_and_weekday() {
        assert_eq!(d("1970-01-01").to_days(), 0);
        assert_eq!(d("1970-01-01").weekday(), 3);
        assert_eq!(d("2026-11-29").weekday(), 6); // Sunday
        for n in [-800_000, -1, 0, 1, 59, 60, 19_000, 2_000_000] {
            assert_eq!(CivilDate::from_days(n).to_days(), n);
        }
        assert_eq!(d("2024-02-28").add_days(2).to_string(), "2024-03-01");
        assert_eq!(d("2026-12-31").add_days(1).to_string(), "2027-01-01");
    }

    #[test]
    fn iso_validation() {
        assert!(CivilDate::parse_iso("2026-02-29").is_none());
        assert!(CivilDate::parse_iso("2024-02-29").is_some());
        assert!(CivilDate::parse_iso("2026-1-01").is_none());
        assert!(CivilDate::parse_iso("2026-13-01").is_none());
        assert!(CivilDate::parse_iso("+026-11-01").is_none());
    }

    #[test]
    fn table() {
        let today = d("2026-11-29"); // Sunday
        let ok = |s: &str| parse_when(s, today).map(|x| x.to_string());
        assert_eq!(ok("today").unwrap(), "2026-11-29");
        assert_eq!(ok(" Tom ").unwrap(), "2026-11-30");
        assert_eq!(ok("mon").unwrap(), "2026-11-30");
        assert_eq!(ok("sun").unwrap(), "2026-12-06", "today is excluded");
        assert_eq!(ok("Friday").unwrap(), "2026-12-04");
        assert_eq!(ok("+3d").unwrap(), "2026-12-02");
        assert_eq!(ok("+2w").unwrap(), "2026-12-13");
        assert_eq!(ok("2027-01-05").unwrap(), "2027-01-05");
        assert_eq!(ok("12-03").unwrap(), "2026-12-03");
        assert_eq!(ok("3.12.").unwrap(), "2026-12-03");
        assert_eq!(ok("11-29").unwrap(), "2026-11-29");
        assert_eq!(ok("11-28").unwrap(), "2027-11-28", "next occurrence");
        assert!(ok("2-29").is_err());
        let ye = d("2026-12-31");
        assert_eq!(parse_when("1-5", ye).unwrap().to_string(), "2027-01-05");
        assert_eq!(parse_when("fri", ye).unwrap().to_string(), "2027-01-01");
    }

    #[test]
    fn rejects() {
        let today = d("2026-11-29");
        for s in [
            "",
            "soon",
            "+d",
            "+3x",
            "13-40",
            "2026-02-30",
            "fri2",
            "+99999d",
            "-3d",
        ] {
            assert!(parse_when(s, today).is_err(), "{s}");
        }
    }
}
