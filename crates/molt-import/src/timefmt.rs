//! A small RFC 3339 reader for git-updater's `installedAt` (`new Date().toISOString()`,
//! always `YYYY-MM-DDTHH:MM:SS.sssZ`). Molt stores Unix milliseconds (ARCHITECTURE, open
//! question 3), and a date library for one field isn't worth a dependency.

use molt_core::Timestamp;

/// Parses `YYYY-MM-DDTHH:MM:SS[.fraction](Z|+HH:MM|-HH:MM)`. Anything else, an impossible
/// date, or a time without an offset is `None`: the record is kept without a time rather
/// than with a guess.
pub fn parse_rfc3339(s: &str) -> Option<Timestamp> {
    let b = s.as_bytes();
    let digits = |from: usize, len: usize| -> Option<i64> {
        let part = b.get(from..from + len)?;
        if !part.iter().all(u8::is_ascii_digit) {
            return None;
        }
        part.iter()
            .try_fold(0i64, |n, d| Some(n * 10 + i64::from(d - b'0')))
    };
    let at = |i: usize, want: &[u8]| b.get(i).is_some_and(|c| want.contains(c));

    let (year, month, day) = (digits(0, 4)?, digits(5, 2)?, digits(8, 2)?);
    if !at(4, b"-") || !at(7, b"-") || !at(10, b"Tt ") {
        return None;
    }
    let (hour, minute, second) = (digits(11, 2)?, digits(14, 2)?, digits(17, 2)?);
    if !at(13, b":") || !at(16, b":") {
        return None;
    }
    if !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }

    let mut i = 19;
    let mut millis = 0i64;
    if at(i, b".") {
        i += 1;
        let start = i;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if i == start {
            return None;
        }
        // Milliseconds only: keep three digits, pad short fractions.
        for k in 0..3 {
            millis = millis * 10
                + b.get(start + k)
                    .filter(|_| start + k < i)
                    .map_or(0, |d| i64::from(d - b'0'));
        }
    }

    let offset_secs = match b.get(i) {
        Some(b'Z' | b'z') if i + 1 == b.len() => 0,
        Some(sign @ (b'+' | b'-')) if i + 6 == b.len() && b[i + 3] == b':' => {
            let (h, m) = (digits(i + 1, 2)?, digits(i + 4, 2)?);
            if h > 23 || m > 59 {
                return None;
            }
            let secs = h * 3600 + m * 60;
            if *sign == b'+' { secs } else { -secs }
        }
        _ => return None,
    };

    let days = days_from_civil(year, month, day);
    let secs = days * 86_400 + hour * 3600 + minute * 60 + second - offset_secs;
    Some(Timestamp(secs * 1000 + millis))
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        _ => 28,
    }
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(s: &str) -> Option<i64> {
        parse_rfc3339(s).map(Timestamp::unix_millis)
    }

    #[test]
    fn reads_what_to_iso_string_writes() {
        assert_eq!(ms("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(ms("2026-12-06T10:20:30.123Z"), Some(1_796_552_430_123));
        assert_eq!(ms("2024-02-29T23:59:59.999Z"), Some(1_709_251_199_999));
        assert_eq!(ms("1969-12-31T23:59:59.000Z"), Some(-1000));
    }

    #[test]
    fn offsets_fractions_and_separators() {
        assert_eq!(ms("2026-12-06T10:20:30Z"), Some(1_796_552_430_000));
        assert_eq!(ms("2026-12-06T10:20:30.5Z"), Some(1_796_552_430_500));
        assert_eq!(ms("2026-12-06T10:20:30.123456Z"), Some(1_796_552_430_123));
        assert_eq!(ms("2026-12-06T12:20:30.123+02:00"), Some(1_796_552_430_123));
        assert_eq!(ms("2026-12-06T08:50:30.123-01:30"), Some(1_796_552_430_123));
        assert_eq!(ms("2026-12-06 10:20:30Z"), Some(1_796_552_430_000));
    }

    #[test]
    fn rejects_everything_else() {
        for bad in [
            "",
            "yesterday",
            "2026-12-06",
            "2026-12-06T10:20:30",
            "2026-13-01T00:00:00Z",
            "2026-02-29T00:00:00Z",
            "2026-12-06T24:00:00Z",
            "2026-12-06T10:61:00Z",
            "2026-12-06T10:20:30.Z",
            "2026-12-06T10:20:30Zjunk",
            "2026-12-06T10:20:30+0200",
            "20261206T102030Z",
        ] {
            assert_eq!(parse_rfc3339(bad), None, "{bad:?}");
        }
    }
}
