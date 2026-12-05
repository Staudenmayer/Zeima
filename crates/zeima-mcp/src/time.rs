//! Time parsing and formatting for tool inputs/outputs.
//!
//! Accepted input forms: RFC 3339 with offset, or a naive local
//! `YYYY-MM-DDTHH:MM[:SS]` in the user's IANA zone. Range fields also accept a
//! plain date. DST gaps and overlaps are errors, never guessed.

use std::str::FromStr;

use chrono::{
    DateTime, Duration, LocalResult, NaiveDate, NaiveDateTime, Offset, SecondsFormat, TimeZone, Utc,
};
use chrono_tz::Tz;

use crate::error::ToolError;

pub const MAX_RANGE_DAYS: i64 = 366;
pub const MAX_ENTRY_HOURS: i64 = 24;
const DAY_MS: i64 = 86_400_000;

fn fmt_offset(secs: i32) -> String {
    let sign = if secs < 0 { '-' } else { '+' };
    let a = secs.abs();
    format!("{sign}{:02}:{:02}", a / 3600, (a % 3600) / 60)
}

fn offset_secs_at(tz: Tz, naive: NaiveDateTime) -> Option<i32> {
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(dt) => Some(dt.offset().fix().local_minus_utc()),
        LocalResult::Ambiguous(a, _) => Some(a.offset().fix().local_minus_utc()),
        LocalResult::None => None,
    }
}

fn parse_naive(s: &str) -> Option<NaiveDateTime> {
    ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(s, f).ok())
}

fn resolve_local(tz: Tz, naive: NaiveDateTime, original: &str) -> Result<i64, ToolError> {
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(dt) => Ok(dt.timestamp_millis()),
        LocalResult::Ambiguous(a, b) => Err(ToolError::invalid(format!(
            "The local time {original} is ambiguous in {tz} (daylight saving time ends): it \
             occurs twice, at offsets {} and {}. Resend it with an explicit offset, for example \
             {}.",
            fmt_offset(a.offset().fix().local_minus_utc()),
            fmt_offset(b.offset().fix().local_minus_utc()),
            a.to_rfc3339_opts(SecondsFormat::Secs, false),
        ))),
        LocalResult::None => {
            let before = offset_secs_at(tz, naive - Duration::hours(3));
            let after = offset_secs_at(tz, naive + Duration::hours(3));
            let offsets = match (before, after) {
                (Some(b), Some(a)) => format!(" (offset {} jumps to {})", fmt_offset(b), fmt_offset(a)),
                _ => String::new(),
            };
            Err(ToolError::invalid(format!(
                "The local time {original} does not exist in {tz} (daylight saving time \
                 starts){offsets}. Use a time outside the skipped hour or give an explicit \
                 offset."
            )))
        }
    }
}

/// Parse a single instant to epoch milliseconds.
pub fn parse_instant(s: &str, tz: Tz) -> Result<i64, ToolError> {
    let s = s.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Ok(dt.timestamp_millis());
    }
    if let Some(naive) = parse_naive(s) {
        return resolve_local(tz, naive, s);
    }
    Err(ToolError::invalid(format!(
        "Could not read the time \"{s}\". Use RFC 3339 with an offset (2026-12-03T09:00:00+01:00) \
         or a local time without offset (2026-12-03T09:00) in {tz}."
    )))
}

fn parse_date(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok()
}

/// Start of a local day. If midnight does not exist (zones that skip it), the
/// first instant of that day.
fn start_of_day(tz: Tz, date: NaiveDate, original: &str) -> Result<i64, ToolError> {
    let midnight = date.and_hms_opt(0, 0, 0).expect("midnight is valid");
    match tz.from_local_datetime(&midnight) {
        LocalResult::Single(dt) => Ok(dt.timestamp_millis()),
        LocalResult::Ambiguous(a, _) => Ok(a.timestamp_millis()),
        LocalResult::None => (1..=3)
            .find_map(|h| {
                tz.from_local_datetime(&(midnight + Duration::hours(h)))
                    .earliest()
            })
            .map(|dt| dt.timestamp_millis())
            .ok_or_else(|| ToolError::invalid(format!("Could not resolve the date {original} in {tz}."))),
    }
}

/// Parse `[from, to)` for a range query. Each bound may be an instant or a
/// date; a `to` date is inclusive (start of the following day).
pub fn parse_range(from: &str, to: &str, tz: Tz) -> Result<(i64, i64), ToolError> {
    let from_ms = match parse_date(from) {
        Some(d) => start_of_day(tz, d, from)?,
        None => parse_instant(from, tz)?,
    };
    let to_ms = match parse_date(to) {
        Some(d) => start_of_day(tz, d + Duration::days(1), to)?,
        None => parse_instant(to, tz)?,
    };
    if to_ms <= from_ms {
        return Err(ToolError::invalid(
            "The end of the range must be after its start.",
        ));
    }
    if to_ms - from_ms > MAX_RANGE_DAYS * DAY_MS {
        return Err(ToolError::invalid(format!(
            "The range is longer than {MAX_RANGE_DAYS} days. Query a shorter range."
        )));
    }
    Ok((from_ms, to_ms))
}

pub const MAX_YEARS_FROM_NOW: i64 = 5;

/// Reject instants more than 5 years from `now_ms` (typos, 1970/9999 values).
pub fn check_bounds(ms: i64, now_ms: i64) -> Result<(), ToolError> {
    let limit = MAX_YEARS_FROM_NOW * 366 * DAY_MS;
    if (ms - now_ms).abs() > limit {
        return Err(ToolError::invalid(format!(
            "The time is more than {MAX_YEARS_FROM_NOW} years from now. Check the date."
        )));
    }
    Ok(())
}

/// Validate an entry span: `end > start`, duration at most 24 h.
pub fn check_span(start_ms: i64, end_ms: i64) -> Result<(), ToolError> {
    if end_ms <= start_ms {
        return Err(ToolError::invalid("The end must be after the start."));
    }
    if end_ms - start_ms > MAX_ENTRY_HOURS * 3_600_000 {
        return Err(ToolError::invalid(format!(
            "An entry can be at most {MAX_ENTRY_HOURS} hours long."
        )));
    }
    Ok(())
}

pub fn parse_tz(name: &str) -> Tz {
    Tz::from_str(name).unwrap_or(Tz::UTC)
}

/// RFC 3339 in the named zone (UTC if the name is unknown).
pub fn format_in_zone(ms: i64, tz_name: &str) -> String {
    let tz = parse_tz(tz_name);
    let utc = DateTime::<Utc>::from_timestamp_millis(ms).unwrap_or_default();
    utc.with_timezone(&tz).to_rfc3339_opts(SecondsFormat::Secs, false)
}

pub fn duration_minutes(start_ms: i64, end_ms: Option<i64>, now_ms: i64) -> i64 {
    (end_ms.unwrap_or(now_ms) - start_ms).max(0) / 60_000
}

#[cfg(test)]
mod tests {
    use super::*;

    const BERLIN: Tz = chrono_tz::Europe::Berlin;

    fn ms(s: &str) -> i64 {
        DateTime::parse_from_rfc3339(s).unwrap().timestamp_millis()
    }

    #[test]
    fn rfc3339_with_offset() {
        assert_eq!(
            parse_instant("2026-12-03T09:00:00+01:00", Tz::UTC).unwrap(),
            ms("2026-12-03T08:00:00Z")
        );
        assert_eq!(
            parse_instant("2026-12-03T08:00:00Z", BERLIN).unwrap(),
            ms("2026-12-03T08:00:00Z")
        );
    }

    #[test]
    fn naive_local_in_zone() {
        assert_eq!(
            parse_instant("2026-12-03T09:00", BERLIN).unwrap(),
            ms("2026-12-03T08:00:00Z")
        );
        // Summer time.
        assert_eq!(
            parse_instant("2026-07-01T09:00:30", BERLIN).unwrap(),
            ms("2026-07-01T07:00:30Z")
        );
    }

    #[test]
    fn garbage_is_rejected() {
        assert!(parse_instant("tomorrow", BERLIN).is_err());
        assert!(
            parse_instant("2026-12-03", BERLIN).is_err(),
            "dates only in ranges"
        );
    }

    #[test]
    fn dst_gap_is_an_error_naming_offsets() {
        // 2026-03-29 02:30 does not exist in Berlin.
        let e = parse_instant("2026-03-29T02:30", BERLIN).unwrap_err();
        assert!(e.message.contains("does not exist"), "{e}");
        assert!(
            e.message.contains("+01:00") && e.message.contains("+02:00"),
            "{e}"
        );
        // Explicit offsets still work.
        assert!(parse_instant("2026-03-29T02:30:00+01:00", BERLIN).is_ok());
    }

    #[test]
    fn dst_overlap_is_an_error_naming_both_offsets() {
        // 2026-10-25 02:30 occurs twice in Berlin.
        let e = parse_instant("2026-10-25T02:30", BERLIN).unwrap_err();
        assert!(e.message.contains("ambiguous"), "{e}");
        assert!(
            e.message.contains("+02:00") && e.message.contains("+01:00"),
            "{e}"
        );
        assert!(parse_instant("2026-10-25T02:30:00+02:00", BERLIN).is_ok());
        assert!(parse_instant("2026-10-25T02:30:00+01:00", BERLIN).is_ok());
    }

    #[test]
    fn range_dates_are_inclusive_of_to() {
        let (from, to) = parse_range("2026-12-01", "2026-12-03", BERLIN).unwrap();
        assert_eq!(from, ms("2026-11-30T23:00:00Z"));
        assert_eq!(to, ms("2026-12-03T23:00:00Z"));
        // A single day.
        let (from, to) = parse_range("2026-12-03", "2026-12-03", BERLIN).unwrap();
        assert_eq!(to - from, DAY_MS);
    }

    #[test]
    fn range_day_across_dst_is_23_hours() {
        let (from, to) = parse_range("2026-03-29", "2026-03-29", BERLIN).unwrap();
        assert_eq!(to - from, 23 * 3_600_000);
        let (from, to) = parse_range("2026-10-25", "2026-10-25", BERLIN).unwrap();
        assert_eq!(to - from, 25 * 3_600_000);
    }

    #[test]
    fn range_mixed_forms_and_instant_to_is_exclusive() {
        let (from, to) = parse_range("2026-12-03", "2026-12-03T12:00", BERLIN).unwrap();
        assert_eq!(from, ms("2026-12-02T23:00:00Z"));
        assert_eq!(to, ms("2026-12-03T11:00:00Z"));
    }

    #[test]
    fn range_errors() {
        assert!(parse_range("2026-12-03T10:00", "2026-12-03T10:00", BERLIN).is_err());
        assert!(parse_range("2026-12-04", "2026-12-01", BERLIN).is_err());
        assert!(parse_range("2025-01-01", "2026-01-02", BERLIN).is_err()); // 367 days
        assert!(parse_range("2025-01-01", "2026-01-01", BERLIN).is_ok()); // 365 days
        assert!(parse_range("2024-01-01", "2024-12-31", BERLIN).is_ok()); // 366 days
    }

    #[test]
    fn span_checks() {
        assert!(check_span(0, 1).is_ok());
        assert!(check_span(5, 5).is_err());
        assert!(check_span(5, 4).is_err());
        assert!(check_span(0, 24 * 3_600_000).is_ok());
        assert!(check_span(0, 24 * 3_600_000 + 1).is_err());
    }

    #[test]
    fn bounds() {
        let now = ms("2026-12-03T08:00:00Z");
        assert!(check_bounds(now, now).is_ok());
        assert!(check_bounds(ms("2022-01-01T00:00:00Z"), now).is_ok());
        assert!(check_bounds(ms("2030-12-01T00:00:00Z"), now).is_ok());
        assert!(check_bounds(ms("1970-01-01T00:00:00Z"), now).is_err());
        assert!(check_bounds(ms("2040-01-01T00:00:00Z"), now).is_err());
    }

    #[test]
    fn formatting() {
        assert_eq!(
            format_in_zone(ms("2026-12-03T08:00:00Z"), "Europe/Berlin"),
            "2026-12-03T09:00:00+01:00"
        );
        assert_eq!(format_in_zone(0, "Not/AZone"), "1970-01-01T00:00:00+00:00");
        assert_eq!(duration_minutes(0, Some(150_000), 0), 2);
        assert_eq!(duration_minutes(0, None, 600_000), 10);
    }
}
