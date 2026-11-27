//! Wall-clock time. [`now_local`] uses the system time zone through `jiff` (which
//! reads `TZ` and `/etc/localtime` without unsafe code or threading hazards);
//! [`now_utc`] and [`Civil::from_epoch`] are UTC, [`Civil::from_epoch_tz`] takes any zone.

use std::time::{SystemTime, UNIX_EPOCH};

/// A civil date and time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Civil {
    /// Year.
    pub year: i32,
    /// Month 1-12.
    pub month: u32,
    /// Day 1-31.
    pub day: u32,
    /// Hour 0-23.
    pub hour: u32,
    /// Minute 0-59.
    pub minute: u32,
    /// Day of the week, 0 = Monday.
    pub weekday: u32,
}

impl Civil {
    /// `YYYY-MM-DD`.
    pub fn date(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// `HH:MM`.
    pub fn time(&self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }

    /// English weekday name.
    pub fn weekday_name(&self) -> &'static str {
        const NAMES: [&str; 7] = [
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
            "Sunday",
        ];
        NAMES[(self.weekday % 7) as usize]
    }

    /// Converts seconds since the Unix epoch to a UTC civil time.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn from_epoch(secs: i64) -> Self {
        let days = secs.div_euclid(86_400);
        let rem = secs.rem_euclid(86_400) as u32;
        // Howard Hinnant's civil_from_days.
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
        // 1970-01-01 was a Thursday (3 with Monday = 0).
        let weekday = (days + 3).rem_euclid(7) as u32;
        Self {
            year,
            month,
            day,
            hour: rem / 3600,
            minute: rem % 3600 / 60,
            weekday,
        }
    }
}

impl Civil {
    /// Converts seconds since the Unix epoch to civil time in `tz`.
    pub fn from_epoch_tz(secs: i64, tz: &jiff::tz::TimeZone) -> Self {
        let ts = jiff::Timestamp::from_second(secs).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
        Self::from_zoned(&ts.to_zoned_datetime(tz.clone()))
    }

    fn from_zoned(z: &jiff::ZonedDateTime) -> Self {
        Self {
            year: i32::from(z.year()),
            month: u32::try_from(z.month()).unwrap_or(1),
            day: u32::try_from(z.day()).unwrap_or(1),
            hour: u32::try_from(z.hour()).unwrap_or(0),
            minute: u32::try_from(z.minute()).unwrap_or(0),
            weekday: u32::try_from(z.weekday().to_monday_zero_offset()).unwrap_or(0),
        }
    }
}

/// Current local time (system time zone; UTC if the zone cannot be determined).
pub fn now_local() -> Civil {
    Civil::from_zoned(&jiff::ZonedDateTime::now())
}

/// Current UTC time.
pub fn now_utc() -> Civil {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    Civil::from_epoch(secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_dates() {
        let c = Civil::from_epoch(1_709_210_096);
        assert_eq!(c.date(), "2024-02-29");
        assert_eq!(c.time(), "12:34");
        assert_eq!(c.weekday_name(), "Thursday");
        assert_eq!(Civil::from_epoch(0).weekday_name(), "Thursday");
        assert_eq!(Civil::from_epoch(-1).date(), "1969-12-31");
        assert_eq!(Civil::from_epoch(-1).weekday_name(), "Wednesday");
    }

    #[test]
    fn fixed_offsets() {
        use jiff::tz::{Offset, TimeZone};
        // 2024-02-29 23:30 UTC is already 2024-03-01 in +02:00 and still the 29th at -05:00.
        let secs = 1_709_249_400;
        assert_eq!(Civil::from_epoch(secs).date(), "2024-02-29");
        let plus2 = TimeZone::fixed(Offset::from_seconds(2 * 3600).unwrap());
        let c = Civil::from_epoch_tz(secs, &plus2);
        assert_eq!(
            (c.date().as_str(), c.time().as_str()),
            ("2024-03-01", "01:30")
        );
        assert_eq!(c.weekday_name(), "Friday");
        let minus5 = TimeZone::fixed(Offset::from_seconds(-5 * 3600).unwrap());
        let c = Civil::from_epoch_tz(secs, &minus5);
        assert_eq!(
            (c.date().as_str(), c.time().as_str()),
            ("2024-02-29", "18:30")
        );
        assert_eq!(c.weekday_name(), "Thursday");
    }
}
