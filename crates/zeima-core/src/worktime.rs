//! Work-time calculation: worked time, breaks, targets, balance and legal
//! warnings per local day. Pure functions; the db layer feeds them.

use std::collections::HashMap;

use chrono::{Datelike, Duration, NaiveDate, NaiveTime, TimeZone};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use crate::jurisdiction::Profile;
use crate::model::Absence;
use crate::summary::union_ms;
use crate::{Error, Result};

pub(crate) const MINUTE_MS: i64 = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum ScheduleModel {
    /// Fixed hours; deviations count towards the balance.
    Fixed,
    /// Flexitime around core hours; deviations count towards the balance.
    Flextime,
    /// Trust-based: targets are shown, but no balance is kept.
    Trust,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct DayPlan {
    pub target_minutes: u32,
    /// Core hours `HH:MM` (flextime). Informational for now.
    pub core_start: Option<String>,
    pub core_end: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct WorkSchedule {
    pub id: String,
    /// Applies from this date until the next schedule's `valid_from`.
    pub valid_from: NaiveDate,
    pub model: ScheduleModel,
    /// Monday first.
    pub days: Vec<DayPlan>,
}

impl WorkSchedule {
    pub fn plan(&self, date: NaiveDate) -> Option<&DayPlan> {
        self.days.get(date.weekday().num_days_from_monday() as usize)
    }

    pub fn validate(&self) -> Result<()> {
        if self.days.len() != 7 {
            return Err(Error::validation("days", "a schedule needs 7 days"));
        }
        for day in &self.days {
            if day.target_minutes > 24 * 60 {
                return Err(Error::validation("days", "a day cannot have more than 24 h"));
            }
            for time in [&day.core_start, &day.core_end].into_iter().flatten() {
                parse_hhmm(time)?;
            }
        }
        Ok(())
    }
}

/// The schedule in effect on `date` (latest `valid_from` ≤ date).
pub fn schedule_on(schedules: &[WorkSchedule], date: NaiveDate) -> Option<&WorkSchedule> {
    schedules
        .iter()
        .filter(|s| s.valid_from <= date)
        .max_by_key(|s| s.valid_from)
}

pub fn parse_hhmm(value: &str) -> Result<NaiveTime> {
    NaiveTime::parse_from_str(value, "%H:%M")
        .map_err(|_| Error::validation("time", format!("'{value}' is not a time like 09:30")))
}

/// An absence covering (part of) a day.
#[derive(Debug, Clone, PartialEq)]
pub struct AbsenceOnDay {
    pub type_id: String,
    /// 1.0 for a full day, 0.5 for a half day. Not used with a time.
    pub fraction: f64,
    /// Local time a timed absence starts on this day. Alone: its first of
    /// several days.
    pub from: Option<NaiveTime>,
    /// Local time it ends on this day. Alone: its last of several days.
    pub to: Option<NaiveTime>,
    /// Vacation, sickness etc. reduce the target; comp time does not (it
    /// is taken from the balance).
    pub reduces_target: bool,
}

impl AbsenceOnDay {
    /// What `absence` takes of `date`, one of its days.
    pub fn of(absence: &Absence, date: NaiveDate, reduces_target: bool) -> Self {
        let (fraction, from, to) = match absence.times() {
            Some((start, end)) => {
                let from = (date == absence.start_date).then_some(start);
                let to = (date == absence.end_date).then_some(end);
                // The days in between are whole ones.
                (if from.or(to).is_some() { 0.0 } else { 1.0 }, from, to)
            }
            None => (if absence.half_day.is_some() { 0.5 } else { 1.0 }, None, None),
        };
        Self {
            type_id: absence.type_id.clone(),
            fraction,
            reduces_target,
            from,
            to,
        }
    }
}

/// When a working day is taken to start, to tell how much of the first and
/// last day a timed absence over several days covers.
pub const WORKDAY_START: (u32, u32) = (8, 0);

/// Instant of a local wall-clock time: in a DST gap an hour later, the earlier
/// one of an ambiguous time.
fn local_ms(date: NaiveDate, time: NaiveTime, tz: Tz) -> i64 {
    let local = date.and_time(time);
    tz.from_local_datetime(&local)
        .earliest()
        .or_else(|| tz.from_local_datetime(&(local + Duration::hours(1))).earliest())
        .map(|t| t.timestamp_millis())
        .expect("valid local time after DST gap")
}

/// The part of the `planned_ms` of `date` that `absences` take off: full and
/// half days add up, timed ones count once where they overlap.
pub fn absence_ms<'a>(
    date: NaiveDate,
    planned_ms: i64,
    absences: impl IntoIterator<Item = &'a AbsenceOnDay>,
    tz: Tz,
) -> i64 {
    let (day_from, day_to) = day_bounds(date, tz);
    let (hour, minute) = WORKDAY_START;
    let start = local_ms(
        date,
        NaiveTime::from_hms_opt(hour, minute, 0).expect("valid time"),
        tz,
    );
    let window = (start, start + planned_ms);
    let mut fraction = 0.0;
    let mut timed = Vec::new();
    for a in absences {
        let at = |time| local_ms(date, time, tz);
        match (a.from, a.to) {
            (Some(from), Some(to)) => timed.push((at(from), at(to))),
            (Some(from), None) => timed.push((at(from).max(window.0), window.1.min(day_to))),
            (None, Some(to)) => timed.push((window.0, at(to).min(window.1))),
            (None, None) => fraction += a.fraction,
        }
    }
    let part = (planned_ms as f64 * f64::min(fraction, 1.0)).round() as i64;
    (part + union_ms(clipped(&timed, day_from, day_to))).min(planned_ms)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum DayWarning {
    /// Worked more than the legal daily maximum.
    ExceedsDailyMax {
        #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
        max_minutes: i64,
    },
    /// Rest since the previous working day was shorter than required.
    RestTooShort {
        #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
        rest_minutes: i64,
        #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
        min_minutes: i64,
    },
    /// Required break not taken (only when breaks are not deducted).
    BreakTooShort {
        #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
        required_minutes: i64,
        #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
        taken_minutes: i64,
    },
}

/// Result for one local day. All durations in ms.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct WorkDay {
    pub date: NaiveDate,
    /// Time covered by entries (overlaps once).
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub worked_ms: i64,
    /// Gaps between entries that count as break.
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub break_taken_ms: i64,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub break_required_ms: i64,
    /// Missing break deducted from the worked time.
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub break_deducted_ms: i64,
    /// Worked time after deductions; what counts.
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub net_ms: i64,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub target_ms: i64,
    /// The schedule's target, before holidays and absences.
    #[serde(default)]
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub scheduled_ms: i64,
    /// Part of the target taken off by absences (0 on holidays and for
    /// types that do not reduce the target).
    #[serde(default)]
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub absence_ms: i64,
    /// `net - target` (0 for trust-based schedules).
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub delta_ms: i64,
    /// Manual balance corrections on this day.
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub adjustment_ms: i64,
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub first_start: Option<i64>,
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub last_end: Option<i64>,
    /// Name of the holiday if the day is a public holiday (day off).
    pub holiday: Option<String>,
    pub absence_type_ids: Vec<String>,
    pub warnings: Vec<DayWarning>,
}

/// Start and end (unix ms) of a local calendar day. Handles DST (23/25 h
/// days) and zones where midnight does not exist on some days.
pub fn day_bounds(date: NaiveDate, tz: Tz) -> (i64, i64) {
    let start_of = |d: NaiveDate| -> i64 {
        let midnight = d.and_hms_opt(0, 0, 0).expect("midnight");
        match tz.from_local_datetime(&midnight).earliest() {
            Some(t) => t.timestamp_millis(),
            // Midnight skipped by a DST jump: the day starts at the first valid instant.
            None => tz
                .from_local_datetime(&(midnight + Duration::hours(1)))
                .earliest()
                .map(|t| t.timestamp_millis())
                .expect("valid local time after DST gap"),
        }
    };
    (start_of(date), start_of(date + Duration::days(1)))
}

/// Local date of an instant.
pub fn local_date(ms: i64, tz: Tz) -> NaiveDate {
    tz.timestamp_millis_opt(ms)
        .single()
        .map(|t| t.date_naive())
        .expect("valid timestamp")
}

/// Everything needed to compute days. Entries are `(start, end)` with
/// running entries already closed at "now".
pub struct Inputs<'a> {
    pub tz: Tz,
    pub profile: &'a Profile,
    pub schedules: &'a [WorkSchedule],
    pub intervals: &'a [(i64, i64)],
    /// Day-off holidays by date (profile + custom), with display name.
    pub holidays: &'a HashMap<NaiveDate, String>,
    pub absences: &'a HashMap<NaiveDate, Vec<AbsenceOnDay>>,
    /// Balance corrections in minutes by date.
    pub adjustments: &'a HashMap<NaiveDate, i64>,
    /// Deduct missing legal breaks from the worked time.
    pub deduct_breaks: bool,
}

/// Merged, sorted intervals clipped to `[from, to)`.
fn clipped(intervals: &[(i64, i64)], from: i64, to: i64) -> Vec<(i64, i64)> {
    let mut parts: Vec<(i64, i64)> = intervals
        .iter()
        .map(|&(s, e)| (s.max(from), e.min(to)))
        .filter(|(s, e)| e > s)
        .collect();
    parts.sort_unstable();
    let mut merged: Vec<(i64, i64)> = Vec::with_capacity(parts.len());
    for (s, e) in parts {
        match merged.last_mut() {
            Some(last) if s <= last.1 => last.1 = last.1.max(e),
            _ => merged.push((s, e)),
        }
    }
    merged
}

pub fn compute_day(date: NaiveDate, inputs: &Inputs<'_>, prev_last_end: Option<i64>) -> WorkDay {
    let (from, to) = day_bounds(date, inputs.tz);
    let merged = clipped(inputs.intervals, from, to);
    let worked_ms = union_ms(merged.clone());
    let first_start = merged.first().map(|m| m.0);
    let last_end = merged.last().map(|m| m.1);

    // Breaks
    let worked_minutes = (worked_ms / MINUTE_MS) as u32;
    let rule = inputs.profile.required_break(worked_minutes);
    let break_required_ms = rule.map_or(0, |r| r.break_minutes as i64 * MINUTE_MS);
    let min_part_ms = rule.map_or(0, |r| r.min_part_minutes as i64 * MINUTE_MS);
    let break_taken_ms: i64 = merged
        .windows(2)
        .map(|w| w[1].0 - w[0].1)
        .filter(|gap| *gap >= min_part_ms)
        .sum();
    let missing = (break_required_ms - break_taken_ms).max(0);
    let break_deducted_ms = if inputs.deduct_breaks {
        missing.min(worked_ms)
    } else {
        0
    };
    let net_ms = worked_ms - break_deducted_ms;

    // Target
    let holiday = inputs.holidays.get(&date).cloned();
    let absences = inputs.absences.get(&date).cloned().unwrap_or_default();
    let schedule = schedule_on(inputs.schedules, date);
    let scheduled_ms = schedule
        .and_then(|s| s.plan(date))
        .map_or(0, |p| p.target_minutes as i64 * MINUTE_MS);
    let planned_ms = if holiday.is_some() { 0 } else { scheduled_ms };
    let absence_ms = absence_ms(
        date,
        planned_ms,
        absences.iter().filter(|a| a.reduces_target),
        inputs.tz,
    );
    let target_ms = planned_ms - absence_ms;
    let delta_ms = match schedule.map(|s| s.model) {
        Some(ScheduleModel::Trust) | None => 0,
        Some(_) => net_ms - target_ms,
    };
    let adjustment_ms = inputs.adjustments.get(&date).copied().unwrap_or(0) * MINUTE_MS;

    // Warnings
    let mut warnings = Vec::new();
    let wt = &inputs.profile.work_time;
    if let Some(max) = wt.max_daily_minutes {
        if net_ms > max as i64 * MINUTE_MS {
            warnings.push(DayWarning::ExceedsDailyMax {
                max_minutes: max as i64,
            });
        }
    }
    if let (Some(min), Some(prev), Some(start)) = (wt.min_daily_rest_minutes, prev_last_end, first_start) {
        let rest = start - prev;
        if rest < min as i64 * MINUTE_MS {
            warnings.push(DayWarning::RestTooShort {
                rest_minutes: rest / MINUTE_MS,
                min_minutes: min as i64,
            });
        }
    }
    if !inputs.deduct_breaks && missing > 0 {
        warnings.push(DayWarning::BreakTooShort {
            required_minutes: break_required_ms / MINUTE_MS,
            taken_minutes: break_taken_ms / MINUTE_MS,
        });
    }

    WorkDay {
        date,
        worked_ms,
        break_taken_ms,
        break_required_ms,
        break_deducted_ms,
        net_ms,
        target_ms,
        scheduled_ms,
        absence_ms,
        delta_ms,
        adjustment_ms,
        first_start,
        last_end,
        holiday,
        absence_type_ids: absences.into_iter().map(|a| a.type_id).collect(),
        warnings,
    }
}

/// Days `from..=to`. `prev_last_end` is the last work end before `from`
/// (for the rest-time check on the first day).
pub fn compute_days(
    from: NaiveDate,
    to: NaiveDate,
    inputs: &Inputs<'_>,
    prev_last_end: Option<i64>,
) -> Vec<WorkDay> {
    let mut days = Vec::new();
    let mut prev = prev_last_end;
    let mut date = from;
    while date <= to {
        let day = compute_day(date, inputs, prev);
        if day.last_end.is_some() {
            prev = day.last_end;
        }
        days.push(day);
        date += Duration::days(1);
    }
    days
}

/// Balance contribution of days: deltas plus adjustments.
pub fn balance_ms(days: &[WorkDay]) -> i64 {
    days.iter().map(|d| d.delta_ms + d.adjustment_ms).sum()
}

#[cfg(test)]
mod tests;
