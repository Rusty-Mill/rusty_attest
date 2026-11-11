//! RFC 3339 timestamps, stored in one canonical UTC form (D35).
//!
//! Accepts `Z` or a numeric offset and up to nine fraction digits; prints
//! `YYYY-MM-DDTHH:MM:SS[.f]Z` with trailing fraction zeros dropped, so each
//! instant has exactly one spelling.

use std::fmt;

/// An instant: seconds since the Unix epoch plus nanoseconds, UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp {
    secs: i64,
    nanos: u32,
}

/// An example accepted by [`Timestamp::parse`], used in refusals.
pub const EXAMPLE: &str = "2026-11-11T22:00:00Z";

const MIN_SECS: i64 = -62_167_219_200; // 0000-01-01T00:00:00Z
const MAX_SECS: i64 = 253_402_300_799; // 9999-12-31T23:59:59Z

impl Timestamp {
    /// 1970-01-01T00:00:00Z.
    pub const EPOCH: Timestamp = Timestamp { secs: 0, nanos: 0 };

    /// From seconds and nanoseconds since the epoch; `None` outside years 0000-9999.
    pub fn from_unix(secs: i64, nanos: u32) -> Option<Timestamp> {
        ((MIN_SECS..=MAX_SECS).contains(&secs) && nanos < 1_000_000_000)
            .then_some(Timestamp { secs, nanos })
    }

    /// Parses `YYYY-MM-DDTHH:MM:SS[.f{1,9}](Z|±HH:MM)`.
    pub fn parse(text: &str) -> Option<Timestamp> {
        let b = text.as_bytes();
        if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't') {
            return None;
        }
        if b[13] != b':' || b[16] != b':' {
            return None;
        }
        let (year, month, day) = (digits(&b[0..4])?, digits(&b[5..7])?, digits(&b[8..10])?);
        let (hour, minute, second) = (
            digits(&b[11..13])?,
            digits(&b[14..16])?,
            digits(&b[17..19])?,
        );
        let (nanos, rest) = fraction(&b[19..])?;
        let offset = offset(rest)?;
        let valid = (1..=12).contains(&month)
            && (1..=days_in_month(year, month)).contains(&day)
            && hour < 24
            && minute < 60
            && second < 60;
        if !valid {
            return None;
        }
        let days = days_from_civil(year, month, day);
        let secs = days * 86_400 + hour * 3_600 + minute * 60 + second - offset;
        Timestamp::from_unix(secs, nanos)
    }

    /// The canonical text form.
    pub fn format(self) -> String {
        self.to_string()
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (days, rem) = (self.secs.div_euclid(86_400), self.secs.rem_euclid(86_400));
        let (y, m, d) = civil_from_days(days);
        write!(
            f,
            "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}",
            rem / 3_600,
            rem % 3_600 / 60,
            rem % 60
        )?;
        if self.nanos > 0 {
            let frac = format!("{:09}", self.nanos);
            write!(f, ".{}", frac.trim_end_matches('0'))?;
        }
        f.write_str("Z")
    }
}

fn digits(b: &[u8]) -> Option<i64> {
    if b.is_empty() {
        return None;
    }
    b.iter().try_fold(0i64, |acc, &c| {
        c.is_ascii_digit().then(|| acc * 10 + i64::from(c - b'0'))
    })
}

/// An optional `.d{1,9}` fraction; returns nanoseconds and the rest.
fn fraction(b: &[u8]) -> Option<(u32, &[u8])> {
    if b.first() != Some(&b'.') {
        return Some((0, b));
    }
    let len = b[1..].iter().take_while(|c| c.is_ascii_digit()).count();
    if len == 0 || len > 9 {
        return None;
    }
    let value = digits(&b[1..=len])?;
    let nanos = u32::try_from(value * 10i64.pow(9 - len as u32)).ok()?;
    Some((nanos, &b[1 + len..]))
}

/// `Z` or `±HH:MM`, as seconds east of UTC.
fn offset(b: &[u8]) -> Option<i64> {
    match b {
        [b'Z' | b'z'] => Some(0),
        [sign @ (b'+' | b'-'), h1, h2, b':', m1, m2] => {
            let (h, m) = (digits(&[*h1, *h2])?, digits(&[*m1, *m2])?);
            if h > 23 || m > 59 {
                return None;
            }
            let secs = h * 3_600 + m * 60;
            Some(if *sign == b'-' { -secs } else { secs })
        }
        _ => None,
    }
}

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        2 if is_leap(y) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

// Howard Hinnant's civil-date algorithms.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canon(text: &str) -> String {
        Timestamp::parse(text)
            .map(Timestamp::format)
            .unwrap_or_else(|| format!("refused {text}"))
    }

    #[test]
    fn normalises_to_one_spelling() {
        assert_eq!(canon("2026-11-11T22:00:00Z"), "2026-11-11T22:00:00Z");
        assert_eq!(canon("2026-11-11T22:00:00.500Z"), "2026-11-11T22:00:00.5Z");
        assert_eq!(
            canon("2026-11-11T22:00:00.000000000Z"),
            "2026-11-11T22:00:00Z"
        );
        assert_eq!(
            canon("2026-11-11T22:00:00.123456789Z"),
            "2026-11-11T22:00:00.123456789Z"
        );
        assert_eq!(canon("2026-11-12t00:30:00+02:30"), "2026-11-11T22:00:00Z");
        assert_eq!(canon("2026-11-11T21:00:00-01:00"), "2026-11-11T22:00:00Z");
        assert_eq!(canon("2024-02-29T23:59:59z"), "2024-02-29T23:59:59Z");
    }

    #[test]
    fn spans_years_0000_to_9999() {
        assert_eq!(canon("0000-01-01T00:00:00Z"), "0000-01-01T00:00:00Z");
        assert_eq!(
            canon("9999-12-31T23:59:59.999999999Z"),
            "9999-12-31T23:59:59.999999999Z"
        );
        assert_eq!(canon("1969-12-31T23:59:59.25Z"), "1969-12-31T23:59:59.25Z");
        assert!(Timestamp::parse("0000-01-01T00:30:00+01:00").is_none());
        assert!(
            Timestamp::parse("1969-12-31T23:59:59Z") < Timestamp::parse("1970-01-01T00:00:00Z")
        );
    }

    #[test]
    fn refuses_bad_forms() {
        for bad in [
            "2026-11-11",
            "2026-11-11T22:00:00",
            "2026-11-11T22:00:00+0100",
            "2026-02-30T00:00:00Z",
            "2023-02-29T00:00:00Z",
            "2026-13-01T00:00:00Z",
            "2026-11-11T24:00:00Z",
            "2026-11-11T22:00:60Z",
            "2026-11-11T22:00:00.1234567891Z",
            "2026-11-11T22:00:00.Z",
            "2026-11-11 22:00:00Z",
            "2026-11-11T22:00:00+24:00",
        ] {
            assert_eq!(Timestamp::parse(bad), None, "{bad}");
        }
    }
}
