//! Wall-clock time in the user's time zone (via `jiff`, which reads `TZ` and
//! `/etc/localtime` without unsafe code).

#[cfg(test)]
use jiff::tz::TimeZone;

/// `(year, month, day, hour, minute, second)`.
pub type Civil = (i32, u32, u32, u32, u32, u32);

fn civil_of(z: &jiff::ZonedDateTime) -> Civil {
    let u = |v: i8| u32::try_from(v).unwrap_or(0);
    (
        i32::from(z.year()),
        u(z.month()),
        u(z.day()),
        u(z.hour()),
        u(z.minute()),
        u(z.second()),
    )
}

/// Converts seconds since the Unix epoch to a civil date and time in `tz`.
#[cfg(test)]
pub fn civil_at(secs: i64, tz: &TimeZone) -> Civil {
    let ts = jiff::Timestamp::from_second(secs).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
    civil_of(&ts.to_zoned_datetime(tz.clone()))
}

/// Current local time (UTC if the system zone cannot be determined).
pub fn now_local() -> Civil {
    civil_of(&jiff::ZonedDateTime::now())
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::tz::Offset;

    #[test]
    fn known_dates() {
        let utc = TimeZone::UTC;
        assert_eq!(civil_at(0, &utc), (1970, 1, 1, 0, 0, 0));
        assert_eq!(civil_at(1_709_210_096, &utc), (2024, 2, 29, 12, 34, 56));
        assert_eq!(civil_at(-1, &utc), (1969, 12, 31, 23, 59, 59));
    }

    #[test]
    fn fixed_offset_changes_the_date() {
        let tz = TimeZone::fixed(Offset::from_seconds(2 * 3600).unwrap());
        assert_eq!(civil_at(1_709_249_400, &tz), (2024, 3, 1, 1, 30, 0));
    }
}
