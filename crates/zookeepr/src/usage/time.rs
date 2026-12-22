//! Time helpers for provider payloads (M4.Q2): RFC 3339 / ISO 8601 timestamps and epoch numbers to unix ms, and
//! the reset countdown text. Pure.

/// Epoch numbers at or above this are milliseconds, below it seconds: 10^11 s is the year 5138, 10^11 ms is
/// March 1973, and no provider reports resets near either end.
const MS_THRESHOLD: i64 = 100_000_000_000;

/// An epoch number of unknown unit as unix ms (seconds are scaled, milliseconds kept).
pub fn epoch_to_ms(n: i64) -> i64 {
    if n.unsigned_abs() >= MS_THRESHOLD.unsigned_abs() {
        n
    } else {
        n.saturating_mul(1000)
    }
}

/// Days from 1970-01-01 to the proleptic Gregorian date (Hinnant's `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `ms` as `2025-01-31 12:00 UTC`.
pub fn fmt_utc(ms: u64) -> String {
    let minutes = i64::try_from(ms / 60_000).unwrap_or(i64::MAX);
    let (days, minute) = (minutes / 1440, minutes % 1440);
    // Hinnant's `civil_from_days`.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year}-{month:02}-{day:02} {:02}:{:02} UTC", minute / 60, minute % 60)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// A cursor over ASCII bytes.
struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn eat(&mut self, byte: u8) -> bool {
        let hit = self.peek() == Some(byte);
        self.at += usize::from(hit);
        hit
    }

    /// Exactly `n` digits.
    fn digits(&mut self, n: usize) -> Option<i64> {
        let run = self.bytes.get(self.at..self.at.checked_add(n)?)?;
        if !run.iter().all(u8::is_ascii_digit) {
            return None;
        }
        self.at += n;
        Some(run.iter().fold(0, |acc, d| acc * 10 + i64::from(d - b'0')))
    }

    fn done(&self) -> bool {
        self.at == self.bytes.len()
    }
}

/// An RFC 3339 / ISO 8601 timestamp as unix ms: `YYYY-MM-DD`, then optionally `T` or a space, `HH:MM`, `:SS`,
/// a `.`/`,` fraction (truncated to ms) and a zone (`Z`, `±HH:MM`, `±HHMM` or `±HH`; none means UTC). `None` for
/// anything else, including impossible dates and times.
pub fn parse_iso_ms(text: &str) -> Option<i64> {
    let mut c = Cursor {
        bytes: text.trim().as_bytes(),
        at: 0,
    };
    let year = c.digits(4)?;
    c.eat(b'-').then_some(())?;
    let month = c.digits(2)?;
    c.eat(b'-').then_some(())?;
    let day = c.digits(2)?;
    if !(1..=12).contains(&month) || !(1..=days_in_month(year, month)).contains(&day) {
        return None;
    }
    let (mut hour, mut minute, mut second, mut millis, mut offset_min) = (0, 0, 0, 0, 0);
    if c.eat(b'T') || c.eat(b't') || c.eat(b' ') {
        hour = c.digits(2)?;
        c.eat(b':').then_some(())?;
        minute = c.digits(2)?;
        if c.eat(b':') {
            second = c.digits(2)?;
            if c.eat(b'.') || c.eat(b',') {
                let mut scale = 100;
                let mut any = false;
                while let Some(d) = c.peek().filter(u8::is_ascii_digit) {
                    millis += i64::from(d - b'0') * scale;
                    scale /= 10;
                    any = true;
                    c.at += 1;
                }
                any.then_some(())?;
            }
        }
        if hour > 23 || minute > 59 || second > 60 {
            return None;
        }
        if !(c.eat(b'Z') || c.eat(b'z'))
            && let Some(sign) = c.peek().filter(|b| matches!(b, b'+' | b'-'))
        {
            c.at += 1;
            let oh = c.digits(2)?;
            c.eat(b':');
            let om = if c.done() { 0 } else { c.digits(2)? };
            if oh > 23 || om > 59 {
                return None;
            }
            let total = oh * 60 + om;
            offset_min = if sign == b'-' { -total } else { total };
        }
    }
    c.done().then_some(())?;
    let days = days_from_civil(year, month, day);
    let secs = days * 86_400 + hour * 3600 + minute * 60 + second - offset_min * 60;
    Some(secs * 1000 + millis)
}

/// [`parse_iso_ms`] in whole seconds (floored).
pub fn parse_iso_secs(text: &str) -> Option<i64> {
    parse_iso_ms(text).map(|ms| ms.div_euclid(1000))
}

/// The time left until a reset: `now` at or past it, `<1m`, `42m`, `2h 15m`, `3h`, `4d 6h`, `2d`. Whole units,
/// rounded down.
pub fn fmt_countdown(remaining_ms: i64) -> String {
    if remaining_ms <= 0 {
        return "now".to_owned();
    }
    let minutes = remaining_ms / 60_000;
    let (days, hours, mins) = (minutes / 1440, minutes % 1440 / 60, minutes % 60);
    match (days, hours, mins) {
        (0, 0, 0) => "<1m".to_owned(),
        (0, 0, m) => format!("{m}m"),
        (0, h, 0) => format!("{h}h"),
        (0, h, m) => format!("{h}h {m}m"),
        (d, 0, _) => format!("{d}d"),
        (d, h, _) => format!("{d}d {h}h"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_and_offsets_agree() {
        let utc = parse_iso_ms("2025-01-31T12:00:00Z");
        assert_eq!(utc, Some(1_738_324_800_000));
        assert_eq!(parse_iso_ms("2025-01-31T14:00:00+02:00"), utc);
        assert_eq!(parse_iso_ms("2025-01-31T07:00:00-0500"), utc);
        assert_eq!(parse_iso_ms("2025-01-31T14:30:00+0230"), utc);
        assert_eq!(parse_iso_ms("2025-01-31T14:00+02"), utc);
        assert_eq!(parse_iso_ms("2025-01-31 12:00:00z"), utc);
        assert_eq!(parse_iso_ms("2025-01-31t12:00:00"), utc, "no zone is UTC");
        assert_eq!(parse_iso_ms("  2025-01-31T12:00:00Z "), utc);
    }

    #[test]
    fn fractions_truncate_to_millis() {
        let base = parse_iso_ms("2025-01-31T12:00:00Z").unwrap();
        assert_eq!(parse_iso_ms("2025-01-31T12:00:00.5Z"), Some(base + 500));
        assert_eq!(parse_iso_ms("2025-01-31T12:00:00.123456Z"), Some(base + 123));
        assert_eq!(parse_iso_ms("2025-01-31T12:00:00,007+00:00"), Some(base + 7));
        assert_eq!(parse_iso_secs("2025-01-31T12:00:00.999Z"), Some(base / 1000));
        assert_eq!(parse_iso_ms("2025-01-31T12:00:00.Z"), None, "a dot needs digits");
    }

    #[test]
    fn dates_and_edges() {
        assert_eq!(parse_iso_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso_ms("1969-12-31T23:59:59Z"), Some(-1000));
        assert_eq!(
            parse_iso_secs("1969-12-31T23:59:59.5Z"),
            Some(-1),
            "floored, not truncated toward zero"
        );
        assert_eq!(parse_iso_ms("2024-02-29T00:00:00Z"), Some(1_709_164_800_000));
        assert_eq!(
            parse_iso_ms("2000-03-01"),
            Some(951_868_800_000),
            "date only is midnight UTC"
        );
        assert_eq!(
            parse_iso_ms("2024-12-31T23:59:60Z"),
            parse_iso_ms("2025-01-01T00:00:00Z")
        );
    }

    #[test]
    fn a_time_is_written_as_it_is_read() {
        for text in [
            "1970-01-01 00:00",
            "1999-12-31 23:59",
            "2000-02-29 07:05",
            "2000-03-01 00:00",
            "2025-01-31 12:00",
            "2026-12-22 14:03",
            "2100-02-28 23:59",
            "2100-03-01 00:00",
            "2400-12-31 01:00",
        ] {
            let ms = u64::try_from(parse_iso_ms(text).unwrap()).unwrap();
            assert_eq!(fmt_utc(ms), format!("{text} UTC"));
            assert_eq!(fmt_utc(ms + 59_999), format!("{text} UTC"));
        }
    }

    #[test]
    fn leap_years_and_field_limits() {
        assert!(parse_iso_ms("2000-02-29").is_some());
        assert!(parse_iso_ms("2100-02-29").is_none());
        assert!(parse_iso_ms("2024-02-29").is_some());
        assert!(parse_iso_ms("2023-02-29").is_none());
        assert!(parse_iso_ms("2025-01-01T23:59:59Z").is_some());
        assert!(parse_iso_ms("2025-01-01T12:00:00+23:59").is_some());
        assert!(parse_iso_ms("2025-01-01T12:00:00-23:00").is_some());
        assert!(parse_iso_ms("2025-06-30").is_some() && parse_iso_ms("2025-06-31").is_none());
    }

    #[test]
    fn rejects_malformed_and_impossible() {
        for bad in [
            "",
            "nonsense",
            "2025-02-29T00:00:00Z",
            "1900-02-29",
            "2025-13-01",
            "2025-00-10",
            "2025-04-31",
            "2025-01-01T24:00:00Z",
            "2025-01-01T12:60:00Z",
            "2025-01-01T12:00:61Z",
            "2025-01-01T12:00:00+24:00",
            "2025-01-01T12:00:00+01:60",
            "2025-01-01T12:00:00Zjunk",
            "2025-01-01T12",
            "2025-1-1",
            "25-01-01",
            "2025/01/01",
        ] {
            assert_eq!(parse_iso_ms(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn epoch_unit_heuristic() {
        assert_eq!(epoch_to_ms(1_738_425_600), 1_738_425_600_000);
        assert_eq!(epoch_to_ms(1_738_425_600_000), 1_738_425_600_000);
        assert_eq!(
            epoch_to_ms(99_999_999_999),
            99_999_999_999_000,
            "just under the threshold is seconds"
        );
        assert_eq!(
            epoch_to_ms(100_000_000_000),
            100_000_000_000,
            "the threshold is milliseconds"
        );
        assert_eq!(epoch_to_ms(0), 0);
        assert_eq!(epoch_to_ms(-5), -5000);
        assert_eq!(epoch_to_ms(i64::MIN), i64::MIN);
    }

    #[test]
    fn countdown_units() {
        let m = 60_000;
        assert_eq!(fmt_countdown(-1), "now");
        assert_eq!(fmt_countdown(0), "now");
        assert_eq!(fmt_countdown(1), "<1m");
        assert_eq!(fmt_countdown(m - 1), "<1m");
        assert_eq!(fmt_countdown(m), "1m");
        assert_eq!(fmt_countdown(59 * m + 59_999), "59m");
        assert_eq!(fmt_countdown(60 * m), "1h");
        assert_eq!(fmt_countdown(135 * m), "2h 15m");
        assert_eq!(fmt_countdown(24 * 60 * m - 1), "23h 59m");
        assert_eq!(fmt_countdown(24 * 60 * m), "1d");
        assert_eq!(
            fmt_countdown((24 * 60 + 59) * m),
            "1d",
            "minutes are dropped from a day count"
        );
        assert_eq!(fmt_countdown((4 * 24 * 60 + 6 * 60 + 5) * m), "4d 6h");
    }
}
