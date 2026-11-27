//! What goes to and comes from Microsoft Graph: the calendar events kept
//! between syncs and the event bodies written to Outlook. No I/O.

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, TimeZone, Utc, Weekday};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use zeima_addon_sdk::{Absence, Meeting, Person};

pub const ROOT: &str = "https://graph.microsoft.com/v1.0";
/// Marks an event as written for something of Zeima's: `meeting:<id>`, `absence:<id>`.
pub const PROP_ID: &str = "String {a3f1c1d2-5b7e-4c8a-9e64-2f0d7b1a9c35} Name ZeimaId";
/// A fingerprint of what was written, so another device does not write it again.
pub const PROP_HASH: &str = "String {a3f1c1d2-5b7e-4c8a-9e64-2f0d7b1a9c35} Name ZeimaHash";

/// One event of the calendar view, as stored between syncs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Event {
    pub id: String,
    /// The series master of an instance of a repeating event.
    pub series: Option<String>,
    pub title: String,
    /// Unix ms; for all-day events midnight UTC of the first day and of the day after the last.
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub location: Option<String>,
    pub free: bool,
    pub cancelled: bool,
    /// Lower case.
    pub organizer: Option<String>,
    /// The person's own answer: `accepted`, `tentative`, `declined`.
    pub response: Option<String>,
    pub organized_by_me: bool,
    /// What of Zeima's this event stands for (`meeting:<id>`, `absence:<id>`); Zeima shows that itself.
    pub zeima: Option<String>,
    /// Kept only for events that stand for a meeting.
    pub attendees: Vec<Attendee>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Attendee {
    pub name: Option<String>,
    /// Lower case.
    pub email: String,
    /// `accepted`, `tentative`, `declined` or `none`.
    pub status: String,
}

/// Graph's word for an answer as Zeima's.
pub fn answer_of(response: Option<&str>) -> Option<String> {
    match response? {
        "accepted" => Some("accepted".into()),
        "tentativelyAccepted" => Some("tentative".into()),
        "declined" => Some("declined".into()),
        _ => None,
    }
}

/// The Graph action that gives an answer.
pub fn action_of(answer: &str) -> Option<&'static str> {
    match answer {
        "accepted" => Some("accept"),
        "tentative" => Some("tentativelyAccept"),
        "declined" => Some("decline"),
        _ => None,
    }
}

fn time_of(value: &Value) -> Option<i64> {
    // Asked for in UTC (the Prefer header): `2026-10-05T09:00:00.0000000`.
    let text = value.get("dateTime")?.as_str()?;
    let naive = NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f").ok()?;
    Some(naive.and_utc().timestamp_millis())
}

const DAY_MS: i64 = 86_400_000;

/// One item of a calendar view answer.
pub fn parse_event(v: &Value) -> Option<Event> {
    let text = |path: &str| v.pointer(path).and_then(Value::as_str).map(str::to_string);
    let flag = |key: &str| v.get(key).and_then(Value::as_bool).unwrap_or(false);
    let all_day = flag("isAllDay");
    let (mut start, mut end) = (time_of(v.get("start")?)?, time_of(v.get("end")?)?);
    if all_day {
        // Midnight of the date in some zone, possibly shifted to UTC: take the nearest date.
        let day = |ms: i64| (ms + DAY_MS / 2).div_euclid(DAY_MS) * DAY_MS;
        (start, end) = (day(start), day(end));
    }
    let attendees = v
        .get("attendees")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|a| {
                    Some(Attendee {
                        name: a
                            .pointer("/emailAddress/name")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        email: a.pointer("/emailAddress/address")?.as_str()?.to_lowercase(),
                        status: answer_of(a.pointer("/status/response").and_then(Value::as_str))
                            .unwrap_or_else(|| "none".into()),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Event {
        id: text("/id")?,
        series: text("/seriesMasterId"),
        title: text("/subject").unwrap_or_default(),
        start,
        end,
        all_day,
        location: text("/location/displayName").filter(|l| !l.is_empty()),
        free: text("/showAs").as_deref() == Some("free"),
        cancelled: flag("isCancelled"),
        organizer: text("/organizer/emailAddress/address").map(|a| a.to_lowercase()),
        response: answer_of(text("/responseStatus/response").as_deref()),
        organized_by_me: text("/responseStatus/response").as_deref() == Some("organizer"),
        zeima: property(v, PROP_ID),
        attendees,
    })
}

/// The value of an extended property of an event.
pub fn property(event: &Value, id: &str) -> Option<String> {
    event
        .get("singleValueExtendedProperties")?
        .as_array()?
        .iter()
        // Graph may return the property id with different letter case.
        .find(|p| {
            p.get("id")
                .and_then(Value::as_str)
                .is_some_and(|i| i.eq_ignore_ascii_case(id))
        })?
        .get("value")?
        .as_str()
        .map(str::to_string)
}

/// Percent-encodes a query value.
pub fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn utc_text(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .unwrap_or(DateTime::<Utc>::MIN_UTC)
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
}

/// The first page of the events in `[from, to)`.
pub fn calendar_view_url(from: i64, to: i64) -> String {
    let select = "id,subject,start,end,isAllDay,isCancelled,showAs,location,organizer,attendees,responseStatus,seriesMasterId";
    format!(
        "{ROOT}/me/calendarView?startDateTime={}&endDateTime={}&$top=100&$select={select}&$expand={}",
        encode(&utc_text(from)),
        encode(&utc_text(to)),
        encode(&format!(
            "singleValueExtendedProperties($filter=id eq '{PROP_ID}')"
        )),
    )
}

/// Finds the event written for `marker` (`meeting:<id>`), on any device.
pub fn lookup_url(marker: &str) -> String {
    let filter = format!(
        "singleValueExtendedProperties/Any(ep: ep/id eq '{PROP_ID}' and ep/value eq '{}')",
        marker.replace('\'', "''")
    );
    format!(
        "{ROOT}/me/events?$filter={}&$select=id&$expand={}",
        encode(&filter),
        encode(&format!(
            "singleValueExtendedProperties($filter=id eq '{PROP_HASH}')"
        )),
    )
}

/// The address of one event (and, with `rest`, of an action on it).
pub fn event_url(id: &str, rest: &str) -> String {
    format!("{ROOT}/me/events/{}{rest}", encode(id))
}

/// FNV-1a: tells whether something changed since it was written.
pub fn fingerprint(parts: &impl Serialize) -> String {
    let text = serde_json::to_string(parts).unwrap_or_default();
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    format!("{hash:016x}")
}

/// The fingerprint of what of a meeting is written to Outlook.
pub fn meeting_fingerprint(m: &Meeting) -> String {
    fingerprint(&(
        (&m.title, m.start_at, m.end_at, &m.tz, &m.rrule),
        (&m.location, &m.online_url, &m.note, &m.attendee_ids),
    ))
}

const WEEKDAYS: [(&str, Weekday, &str); 7] = [
    ("MO", Weekday::Mon, "monday"),
    ("TU", Weekday::Tue, "tuesday"),
    ("WE", Weekday::Wed, "wednesday"),
    ("TH", Weekday::Thu, "thursday"),
    ("FR", Weekday::Fri, "friday"),
    ("SA", Weekday::Sat, "saturday"),
    ("SU", Weekday::Sun, "sunday"),
];

/// Zeima's repeat rule (`FREQ=DAILY|WEEKLY|MONTHLY`, `INTERVAL`, `COUNT`, `UNTIL`, `BYDAY`)
/// as a Graph recurrence, and the date of the first time it happens.
pub fn recurrence(rule: &str, first: NaiveDate, tz: &str) -> Option<(Value, NaiveDate)> {
    let part = |key: &str| {
        rule.split(';')
            .filter_map(|p| p.split_once('='))
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.to_ascii_uppercase())
    };
    let interval: u32 = part("INTERVAL").and_then(|v| v.parse().ok()).unwrap_or(1).max(1);
    let mut start = first;
    let pattern = match part("FREQ")?.as_str() {
        "DAILY" => json!({ "type": "daily", "interval": interval }),
        "WEEKLY" => {
            let named = part("BYDAY").unwrap_or_default();
            let mut days: Vec<_> = WEEKDAYS
                .iter()
                .filter(|(code, _, _)| named.split(',').any(|d| d.trim() == *code))
                .collect();
            if days.is_empty() {
                days = WEEKDAYS
                    .iter()
                    .filter(|(_, d, _)| *d == first.weekday())
                    .collect();
            }
            // The first of these days from the start on.
            // Like Zeima: every `interval`th week, counted from the week of the start.
            let monday = i64::from(first.weekday().num_days_from_monday());
            start = (0..7 * i64::from(interval) + 7)
                .filter(|n| ((monday + n) / 7) % i64::from(interval) == 0)
                .filter_map(|n| first.checked_add_signed(Duration::days(n)))
                .find(|d| days.iter().any(|(_, w, _)| *w == d.weekday()))?;
            json!({
                "type": "weekly",
                "interval": interval,
                "daysOfWeek": days.iter().map(|(_, _, name)| *name).collect::<Vec<_>>(),
                "firstDayOfWeek": "monday",
            })
        }
        "MONTHLY" => json!({ "type": "absoluteMonthly", "interval": interval, "dayOfMonth": first.day() }),
        _ => return None,
    };
    let date = |d: NaiveDate| d.format("%Y-%m-%d").to_string();
    let mut range = json!({ "type": "noEnd", "startDate": date(start), "recurrenceTimeZone": tz });
    if let Some(count) = part("COUNT").and_then(|v| v.parse::<u32>().ok()) {
        range["type"] = json!("numbered");
        range["numberOfOccurrences"] = json!(count);
    } else if let Some(until) =
        part("UNTIL").and_then(|v| NaiveDate::parse_from_str(v.get(..8)?, "%Y%m%d").ok())
    {
        range["type"] = json!("endDate");
        range["endDate"] = json!(date(until));
    }
    Some((json!({ "pattern": pattern, "range": range }), start))
}

fn local_text(at: NaiveDateTime) -> String {
    at.format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// The Outlook event of a meeting; `people` are its participants with their addresses.
pub fn meeting_body(m: &Meeting, people: &[Person], hash: &str) -> Result<Value, String> {
    let utc = |ms: i64| {
        DateTime::from_timestamp_millis(ms)
            .map(|d| d.naive_utc())
            .ok_or_else(|| "the meeting has no valid time".to_string())
    };
    let (mut start, mut end, mut zone) = (utc(m.start_at)?, utc(m.end_at)?, "UTC".to_string());
    let mut repeat = Value::Null;
    if let Some(rule) = m.rrule.as_deref() {
        // A series keeps its local time across daylight saving changes.
        let tz: Tz = m.tz.parse().map_err(|_| format!("unknown time zone {}", m.tz))?;
        let local = tz.from_utc_datetime(&start).naive_local();
        let length = end - start;
        let (value, first) = recurrence(rule, local.date(), &m.tz)
            .ok_or_else(|| format!("the repeat rule {rule} is not supported"))?;
        start = first.and_time(local.time());
        end = start + length;
        zone = m.tz.clone();
        repeat = value;
    }
    let mut text = m.note.clone();
    if let Some(url) = &m.online_url {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(url);
    }
    let attendees: Vec<Value> = people
        .iter()
        .filter(|p| !p.is_organizer)
        .filter_map(|p| {
            let address = p.email.as_ref()?;
            Some(json!({
                "type": "required",
                "emailAddress": { "address": address, "name": p.name.clone().unwrap_or_else(|| address.clone()) },
            }))
        })
        .collect();
    let mut body = json!({
        "subject": m.title,
        "body": { "contentType": "text", "content": text },
        "start": { "dateTime": local_text(start), "timeZone": zone },
        "end": { "dateTime": local_text(end), "timeZone": zone },
        "location": { "displayName": m.location.clone().unwrap_or_default() },
        "attendees": attendees,
        "singleValueExtendedProperties": [
            { "id": PROP_ID, "value": format!("meeting:{}", m.id) },
            { "id": PROP_HASH, "value": hash },
        ],
    });
    if !repeat.is_null() {
        body["recurrence"] = repeat;
    }
    Ok(body)
}

/// The out-of-office event of an absence, in the person's zone.
pub fn absence_body(a: &Absence, title: &str, tz: &str, hash: &str) -> Result<Value, String> {
    let date = |t: &str| NaiveDate::parse_from_str(t, "%Y-%m-%d").map_err(|_| format!("'{t}' is not a date"));
    let (first, last) = (date(&a.start_date)?, date(&a.end_date)?);
    let day_after = last.succ_opt().ok_or("the absence ends too late")?;
    let midnight = |d: NaiveDate| d.and_hms_opt(0, 0, 0).unwrap_or_default();
    let noon = |d: NaiveDate| d.and_hms_opt(12, 0, 0).unwrap_or_default();
    let (start, end, all_day) = match a.half_day.as_deref() {
        Some("am") => (midnight(first), noon(first), false),
        Some("pm") => (noon(first), midnight(day_after), false),
        _ => (midnight(first), midnight(day_after), true),
    };
    Ok(json!({
        "subject": title,
        "isAllDay": all_day,
        "showAs": "oof",
        "isReminderOn": false,
        "start": { "dateTime": local_text(start), "timeZone": tz },
        "end": { "dateTime": local_text(end), "timeZone": tz },
        "singleValueExtendedProperties": [
            { "id": PROP_ID, "value": format!("absence:{}", a.id) },
            { "id": PROP_HASH, "value": hash },
        ],
    }))
}
