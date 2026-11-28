//! The sync against a pretend Outlook and Zeima.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use microsoft_calendar::graph::{self, parse_event};
use microsoft_calendar::sync::{self, merge, Clock, Env, Merge, Settings};
use serde_json::{json, Value};
use zeima_addon_sdk::{Absence, DateRange, Meeting, MeetingAnswer, MeetingOccurrence, Person, Range};

/// Monday 2026-10-05 08:00 UTC.
const NOW: i64 = 1_791_187_200_000;
const HOUR: i64 = 3_600_000;

#[derive(Default)]
struct Fake {
    /// Items of the calendar view.
    events: Vec<Value>,
    /// Events Graph still knows by id although the view does not list them.
    hidden: Vec<String>,
    /// Every request but reading: (method, url, body).
    sent: Vec<(String, String, Value)>,
    meetings: Vec<MeetingOccurrence>,
    people: Vec<Person>,
    answers: Vec<MeetingAnswer>,
    absences: Vec<Absence>,
    kv: BTreeMap<String, String>,
    notes: Vec<String>,
    account: &'static str,
    refuse_writes: bool,
}

impl Env for Fake {
    fn http(&mut self, method: &str, url: &str, body: Option<&str>) -> Result<(u16, String), String> {
        assert!(url.starts_with(graph::ROOT), "{url}");
        let ok = |v: Value| Ok((200, v.to_string()));
        if method == "GET" {
            if url.ends_with("/me?$select=id") {
                return ok(json!({ "id": if self.account.is_empty() { "acc-1" } else { self.account } }));
            }
            if url.contains("/calendarView?") {
                return ok(json!({ "value": self.events }));
            }
            if url.contains("/me/events?$filter=") {
                return ok(json!({ "value": [] }));
            }
            let id = url
                .split("/me/events/")
                .nth(1)
                .unwrap()
                .split('?')
                .next()
                .unwrap();
            let listed = self
                .events
                .iter()
                .find(|e| e["id"] == id || e["seriesMasterId"] == id);
            return match listed {
                Some(e) => ok(e.clone()),
                None if self.hidden.iter().any(|h| h == id) => ok(json!({ "id": id })),
                None => Ok((404, "{}".into())),
            };
        }
        let body = body.map_or(Value::Null, |b| serde_json::from_str(b).unwrap());
        self.sent.push((method.into(), url.into(), body));
        if self.refuse_writes {
            return Ok((400, r#"{"error":{"message":"bad zone"}}"#.into()));
        }
        Ok(match method {
            "POST" if url.ends_with("/me/events") => (201, json!({ "id": "new-1" }).to_string()),
            "POST" => (202, String::new()),
            "DELETE" => (204, String::new()),
            _ => (200, "{}".into()),
        })
    }
    fn meetings(&mut self, _: Range) -> Result<Vec<MeetingOccurrence>, String> {
        Ok(self.meetings.clone())
    }
    fn people(&mut self, _: &str) -> Result<Vec<Person>, String> {
        Ok(self.people.clone())
    }
    fn respond(&mut self, answer: MeetingAnswer) -> Result<(), String> {
        for m in &mut self.meetings {
            if m.meeting.id == answer.meeting_id {
                if answer.occurrence_at.is_none() {
                    m.series_status = Some(answer.status.clone());
                }
                m.my_status = Some(answer.status.clone());
            }
        }
        self.answers.push(answer);
        Ok(())
    }
    fn absences(&mut self, _: DateRange) -> Result<Vec<Absence>, String> {
        Ok(self.absences.clone())
    }
    fn workspaces(&mut self) -> Result<Vec<String>, String> {
        Ok(vec!["ws".into()])
    }
    fn get(&mut self, key: &str) -> Result<Option<String>, String> {
        Ok(self.kv.get(key).cloned())
    }
    fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        self.kv.insert(key.into(), value.into());
        Ok(())
    }
    fn delete(&mut self, key: &str) -> Result<(), String> {
        self.kv.remove(key);
        Ok(())
    }
    fn keys(&mut self, prefix: &str) -> Result<Vec<String>, String> {
        Ok(self
            .kv
            .keys()
            .filter(|k| k.starts_with(prefix))
            .cloned()
            .collect())
    }
    fn notify(&mut self, title: &str, _: &str) -> Result<(), String> {
        self.notes.push(title.into());
        Ok(())
    }
}

fn clock() -> Clock {
    Clock {
        now: NOW,
        timezone: "Europe/Vienna".into(),
        today: "2026-10-05".into(),
    }
}

fn settings() -> Settings {
    Settings {
        sync_answers: true,
        push_meetings: true,
        out_of_office: true,
        out_of_office_title: "Out of office".into(),
    }
}

fn run(f: &mut Fake) {
    sync::run(f, clock(), &settings()).unwrap();
}

fn person(id: &str, organizer: bool) -> Person {
    Person {
        user_id: id.into(),
        name: Some(id.to_uppercase()),
        email: Some(format!("{}@Example.com", id)),
        is_me: false,
        is_organizer: organizer,
    }
}

fn meeting(organizer: bool) -> MeetingOccurrence {
    let start = NOW + 2 * HOUR;
    MeetingOccurrence {
        meeting: Meeting {
            id: "m1".into(),
            user_id: if organizer { "me" } else { "alice" }.into(),
            title: "Planning".into(),
            start_at: start,
            end_at: start + HOUR,
            tz: "Europe/Vienna".into(),
            attendee_ids: vec![if organizer { "bob" } else { "me" }.into()],
            ..Default::default()
        },
        start_at: start,
        end_at: start + HOUR,
        is_organizer: organizer,
        ..Default::default()
    }
}

fn graph_time(ms: i64) -> Value {
    let t = chrono::DateTime::from_timestamp_millis(ms).unwrap();
    json!({ "dateTime": t.format("%Y-%m-%dT%H:%M:%S.0000000").to_string(), "timeZone": "UTC" })
}

/// The invitation to [`meeting`] in the attendee's calendar.
fn invitation(response: &str) -> Value {
    json!({
        "id": "ev-1",
        "subject": "Planning",
        "start": graph_time(NOW + 2 * HOUR),
        "end": graph_time(NOW + 3 * HOUR),
        "organizer": { "emailAddress": { "address": "alice@example.com" } },
        "responseStatus": { "response": response },
    })
}

fn attendee(response: &str) -> Fake {
    Fake {
        events: vec![invitation(response)],
        meetings: vec![meeting(false)],
        people: vec![person("alice", true), person("me", false)],
        ..Default::default()
    }
}

#[test]
fn merging_answers() {
    let (a, d) = (Some("accepted"), Some("declined"));
    assert_eq!(merge(None, None, None), Merge::Agree(None));
    assert_eq!(merge(None, None, a), Merge::ToZeima("accepted".into()));
    assert_eq!(merge(None, a, None), Merge::ToOutlook("accepted".into()));
    assert_eq!(merge(a, a, d), Merge::ToZeima("declined".into()));
    assert_eq!(merge(a, d, a), Merge::ToOutlook("declined".into()));
    // Both changed: Zeima's counts.
    assert_eq!(merge(None, a, d), Merge::ToOutlook("accepted".into()));
    // Outlook forgot the answer (the meeting moved): nothing is sent by itself.
    assert_eq!(merge(a, a, None), Merge::Nothing);
}

#[test]
fn an_answer_in_outlook_reaches_zeima() {
    let mut f = attendee("accepted");
    run(&mut f);
    assert_eq!(f.answers.len(), 1);
    assert_eq!(f.answers[0].status, "accepted");
    assert_eq!(f.answers[0].occurrence_at, None);
    assert!(f.sent.is_empty());
    run(&mut f);
    assert_eq!(f.answers.len(), 1);
}

#[test]
fn an_answer_in_zeima_reaches_outlook_once() {
    let mut f = attendee("notResponded");
    f.meetings[0].series_status = Some("tentative".into());
    run(&mut f);
    assert_eq!(f.sent.len(), 1);
    assert!(
        f.sent[0].1.ends_with("/me/events/ev-1/tentativelyAccept"),
        "{}",
        f.sent[0].1
    );
    assert_eq!(f.sent[0].2, json!({ "sendResponse": true }));
    // Outlook still reports the old answer for a moment: nothing goes back.
    run(&mut f);
    assert_eq!((f.sent.len(), f.answers.len()), (1, 0));
    f.events = vec![invitation("tentativelyAccepted")];
    run(&mut f);
    assert_eq!((f.sent.len(), f.answers.len()), (1, 0));
    // A later change in Outlook counts again.
    f.events = vec![invitation("accepted")];
    run(&mut f);
    assert_eq!(f.answers[0].status, "accepted");
}

#[test]
fn an_invitation_removed_from_outlook_counts_as_declined() {
    let mut f = attendee("accepted");
    run(&mut f);
    f.events.clear();
    run(&mut f);
    assert_eq!(f.answers.last().unwrap().status, "declined");
    assert_eq!(f.notes, ["Recorded as declined"]);
    run(&mut f);
    assert_eq!((f.answers.len(), f.notes.len()), (2, 1));
    // Accepting afterwards cannot be sent: the person is told.
    f.meetings[0].series_status = Some("accepted".into());
    run(&mut f);
    assert_eq!(f.notes.last().unwrap(), "Answer not sent to Outlook");
}

#[test]
fn a_moved_event_is_not_taken_for_declined() {
    let mut f = attendee("accepted");
    run(&mut f);
    f.events.clear();
    f.hidden = vec!["ev-1".into()];
    run(&mut f);
    assert_eq!(f.answers.len(), 1);
}

#[test]
fn another_account_forgets_what_the_first_one_knew() {
    let mut f = attendee("accepted");
    run(&mut f);
    f.events.clear();
    f.account = "acc-2";
    run(&mut f);
    assert_eq!(f.answers.len(), 1);
}

#[test]
fn an_invitation_from_someone_else_is_not_the_meeting() {
    let mut f = attendee("declined");
    f.events[0]["organizer"]["emailAddress"]["address"] = json!("mallory@example.com");
    run(&mut f);
    assert!(f.answers.is_empty());
    let stored = &f.kv[sync::KEY_EVENTS];
    let day = Range {
        from: NOW,
        to: NOW + 24 * HOUR,
    };
    // Declined events are not shown.
    assert!(sync::timeline(stored, &day, "UTC", false).is_empty());
}

#[test]
fn meetings_are_written_changed_and_cancelled() {
    let mut f = Fake {
        meetings: vec![meeting(true)],
        people: vec![person("me", true), person("bob", false)],
        ..Default::default()
    };
    run(&mut f);
    let (method, url, body) = f.sent[0].clone();
    assert_eq!((method.as_str(), url.ends_with("/me/events")), ("POST", true));
    assert_eq!(body["subject"], "Planning");
    assert_eq!(
        body["start"],
        json!({ "dateTime": "2026-10-05T10:00:00", "timeZone": "UTC" })
    );
    assert_eq!(body["attendees"].as_array().unwrap().len(), 1);
    assert_eq!(body["attendees"][0]["emailAddress"]["address"], "bob@Example.com");
    assert_eq!(body["transactionId"], "zeima-meeting:m1");
    assert_eq!(body["singleValueExtendedProperties"][0]["value"], "meeting:m1");
    run(&mut f);
    assert_eq!(f.sent.len(), 1);

    f.meetings[0].meeting.title = "Planning 2".into();
    run(&mut f);
    assert_eq!(f.sent[1].0, "PATCH");
    assert!(f.sent[1].1.ends_with("/me/events/new-1"));
    assert!(f.sent[1].2.get("transactionId").is_none());

    f.meetings[0].meeting.cancelled = true;
    run(&mut f);
    assert!(f.sent[2].1.ends_with("/me/events/new-1/cancel"));
    run(&mut f);
    assert_eq!(f.sent.len(), 3);
}

#[test]
fn nothing_is_written_unless_switched_on() {
    let mut f = Fake {
        meetings: vec![meeting(true)],
        people: vec![person("me", true), person("bob", false)],
        absences: vec![absence("approved", None)],
        ..Default::default()
    };
    let off = Settings::default();
    sync::run(&mut f, clock(), &off).unwrap();
    assert!(f.sent.is_empty());
}

#[test]
fn a_refused_meeting_is_reported_and_not_sent_again() {
    let mut f = Fake {
        meetings: vec![meeting(true)],
        people: vec![person("me", true), person("bob", false)],
        refuse_writes: true,
        ..Default::default()
    };
    let error = sync::run(&mut f, clock(), &settings()).unwrap_err();
    assert!(error.contains("bad zone"), "{error}");
    run(&mut f);
    assert_eq!(f.sent.len(), 1);
}

#[test]
fn nobody_is_invited_without_addresses() {
    let mut nobody = person("bob", false);
    nobody.email = None;
    let mut f = Fake {
        meetings: vec![meeting(true)],
        people: vec![person("me", true), nobody],
        ..Default::default()
    };
    assert!(sync::run(&mut f, clock(), &settings()).is_err());
    assert!(f.sent.is_empty());
}

#[test]
fn the_organizer_sees_what_was_answered_in_outlook() {
    let mut f = Fake {
        meetings: vec![meeting(true)],
        people: vec![person("me", true), person("bob", false)],
        ..Default::default()
    };
    run(&mut f);
    f.events = vec![json!({
        "id": "new-1",
        "subject": "Planning",
        "start": graph_time(NOW + 2 * HOUR),
        "end": graph_time(NOW + 3 * HOUR),
        "responseStatus": { "response": "organizer" },
        "attendees": [{ "emailAddress": { "address": "bob@example.com", "name": "Bob" }, "status": { "response": "declined" } }],
    })];
    run(&mut f);
    let list = sync::responses(&f.kv[sync::KEY_ANSWERS_ELSEWHERE], "m1", NOW + 2 * HOUR);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].user_id.as_deref(), Some("bob"));
    assert_eq!(list[0].status, "declined");
    // Zeima shows the meeting itself.
    let day = Range {
        from: NOW,
        to: NOW + 24 * HOUR,
    };
    assert!(sync::timeline(&f.kv[sync::KEY_EVENTS], &day, "UTC", false).is_empty());
    assert!(f.answers.is_empty());
}

fn absence(status: &str, half: Option<&str>) -> Absence {
    Absence {
        id: "a1".into(),
        start_date: "2026-10-12".into(),
        end_date: "2026-10-13".into(),
        half_day: half.map(str::to_string),
        status: status.into(),
        type_name: "Sick leave".into(),
        workspace_id: "ws".into(),
        ..Default::default()
    }
}

#[test]
fn approved_absences_become_out_of_office_and_go_away_again() {
    let mut f = Fake {
        absences: vec![absence("requested", None)],
        ..Default::default()
    };
    run(&mut f);
    assert!(f.sent.is_empty());
    f.absences = vec![absence("approved", None)];
    run(&mut f);
    let body = f.sent[0].2.clone();
    assert_eq!(body["showAs"], "oof");
    assert_eq!(body["isAllDay"], true);
    assert_eq!(body["end"]["dateTime"], "2026-10-14T00:00:00");
    assert_eq!(body["start"]["timeZone"], "Europe/Vienna");
    assert!(!body.to_string().contains("Sick"));
    f.absences.clear();
    run(&mut f);
    assert_eq!(f.sent[1].0, "DELETE");
    assert!(!f.kv.keys().any(|k| k.starts_with("o:")));
}

#[test]
fn half_a_day_off_is_not_all_day() {
    let body = graph::absence_body(&absence("approved", Some("pm")), "Away", "UTC", "h").unwrap();
    assert_eq!(body["isAllDay"], false);
    assert_eq!(body["start"]["dateTime"], "2026-10-12T12:00:00");
}

#[test]
fn repeat_rules() {
    let monday = NaiveDate::from_ymd_opt(2026, 10, 5).unwrap();
    let (value, first) = graph::recurrence(
        "FREQ=WEEKLY;INTERVAL=2;BYDAY=WE,FR;COUNT=4",
        monday,
        "Europe/Vienna",
    )
    .unwrap();
    assert_eq!(first, monday.succ_opt().unwrap().succ_opt().unwrap());
    assert_eq!(value["pattern"]["daysOfWeek"], json!(["wednesday", "friday"]));
    assert_eq!(value["range"]["numberOfOccurrences"], 4);
    // The start's week has no such day left: the next week of the rule.
    let friday = NaiveDate::from_ymd_opt(2026, 10, 9).unwrap();
    let (_, first) = graph::recurrence("FREQ=WEEKLY;INTERVAL=2;BYDAY=MO", friday, "UTC").unwrap();
    assert_eq!(first, NaiveDate::from_ymd_opt(2026, 10, 19).unwrap());
    let (value, _) = graph::recurrence("FREQ=MONTHLY;UNTIL=20261231", monday, "UTC").unwrap();
    assert_eq!(value["pattern"]["dayOfMonth"], 5);
    assert_eq!(value["range"]["endDate"], "2026-12-31");
    assert!(graph::recurrence("FREQ=HOURLY", monday, "UTC").is_none());
}

#[test]
fn a_series_keeps_its_local_time() {
    let mut m = meeting(true).meeting;
    m.rrule = Some("FREQ=DAILY".into());
    let body = graph::meeting_body(&m, &[person("me", true)], "h").unwrap();
    assert_eq!(
        body["start"],
        json!({ "dateTime": "2026-10-05T12:00:00", "timeZone": "Europe/Vienna" })
    );
    assert_eq!(body["recurrence"]["range"]["startDate"], "2026-10-05");
}

#[test]
fn all_day_events_keep_their_date() {
    // Midnight in Vienna, given in UTC.
    let e = parse_event(&json!({
        "id": "d", "subject": "Fair", "isAllDay": true,
        "start": { "dateTime": "2026-10-04T22:00:00.0000000" },
        "end": { "dateTime": "2026-10-05T22:00:00.0000000" },
    }))
    .unwrap();
    let stored = serde_json::to_string(&[e]).unwrap();
    let range = Range {
        from: NOW - 24 * HOUR,
        to: NOW + 24 * HOUR,
    };
    let items = sync::timeline(&stored, &range, "Europe/Vienna", false);
    // 2026-10-05 00:00 in Vienna.
    assert_eq!(items[0].start_at, NOW - 10 * HOUR);
    assert!(items[0].all_day);
}

#[test]
fn every_second_week_counts_from_the_start_across_new_year() {
    // Friday of the last week of 2026; Monday of the next week is not in the rule.
    let friday = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
    let (_, first) = graph::recurrence("FREQ=WEEKLY;INTERVAL=2;BYDAY=MO", friday, "UTC").unwrap();
    assert_eq!(first, NaiveDate::from_ymd_opt(2027, 1, 11).unwrap());
}

/// A daily series with two dates, the person asked; `responses` are Outlook's per date.
fn series(responses: [&str; 2]) -> Fake {
    let day = 24 * HOUR;
    let mut f = attendee("notResponded");
    f.meetings = (0..2)
        .map(|n| {
            let mut o = meeting(false);
            o.meeting.rrule = Some("FREQ=DAILY;COUNT=2".into());
            o.start_at += n * day;
            o.end_at += n * day;
            o
        })
        .collect();
    f.events = responses
        .iter()
        .enumerate()
        .map(|(n, response)| {
            let mut e = invitation(response);
            let at = NOW + 2 * HOUR + n as i64 * day;
            e["id"] = json!(format!("occ-{n}"));
            e["seriesMasterId"] = json!("master");
            e["start"] = graph_time(at);
            e["end"] = graph_time(at + HOUR);
            e
        })
        .collect();
    f
}

#[test]
fn a_series_answer_is_sent_once_to_the_series() {
    let mut f = series(["notResponded", "notResponded"]);
    for o in &mut f.meetings {
        o.series_status = Some("accepted".into());
        o.my_status = Some("accepted".into());
    }
    run(&mut f);
    assert_eq!(f.sent.len(), 1);
    assert!(
        f.sent[0].1.ends_with("/me/events/master/accept"),
        "{}",
        f.sent[0].1
    );
}

#[test]
fn one_declined_date_in_outlook_declines_only_that_date() {
    // The master answers like the first instance the pretend Graph finds.
    let mut f = series(["accepted", "accepted"]);
    run(&mut f);
    assert_eq!(f.answers.len(), 1);
    assert_eq!(f.answers[0].occurrence_at, None);
    run(&mut f);
    f.events[1]["responseStatus"]["response"] = json!("declined");
    run(&mut f);
    let last = f.answers.last().unwrap();
    assert_eq!(
        (last.status.as_str(), last.occurrence_at),
        ("declined", Some(NOW + 26 * HOUR))
    );
    assert!(f.sent.is_empty());
}

#[test]
fn a_removed_date_of_a_series_counts_as_declined_for_that_date() {
    let mut f = series(["accepted", "accepted"]);
    run(&mut f);
    run(&mut f);
    f.events.pop();
    run(&mut f);
    let last = f.answers.last().unwrap();
    assert_eq!(
        (last.status.as_str(), last.occurrence_at),
        ("declined", Some(NOW + 26 * HOUR))
    );
}
