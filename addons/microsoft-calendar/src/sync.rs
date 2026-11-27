//! One sync run: read the Outlook calendar, then bring out-of-office events,
//! meeting answers and the person's own meetings in line.
//!
//! A call has ten seconds and may end at any request, so every step stores what
//! it did at once and a run makes only a limited number of changes; the next
//! run carries on.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{Duration, NaiveDate};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use zeima_addon_sdk::{
    Absence, DateRange, ExternalResponse, MeetingAnswer, MeetingOccurrence, Person, Range, TimelineEvent,
};

use crate::graph::{self, Event};

/// What a run needs from the app and the network.
pub trait Env {
    /// A request to Graph with the account's token; returns status and body.
    fn http(&mut self, method: &str, url: &str, body: Option<&str>) -> Result<(u16, String), String>;
    fn meetings(&mut self, range: Range) -> Result<Vec<MeetingOccurrence>, String>;
    fn people(&mut self, meeting_id: &str) -> Result<Vec<Person>, String>;
    fn respond(&mut self, answer: MeetingAnswer) -> Result<(), String>;
    fn absences(&mut self, range: DateRange) -> Result<Vec<Absence>, String>;
    fn workspaces(&mut self) -> Result<Vec<String>, String>;
    fn get(&mut self, key: &str) -> Result<Option<String>, String>;
    fn set(&mut self, key: &str, value: &str) -> Result<(), String>;
    fn delete(&mut self, key: &str) -> Result<(), String>;
    fn keys(&mut self, prefix: &str) -> Result<Vec<String>, String>;
    fn notify(&mut self, title: &str, body: &str) -> Result<(), String>;
}

#[derive(Debug, Clone, Default)]
pub struct Settings {
    pub sync_answers: bool,
    pub push_meetings: bool,
    pub out_of_office: bool,
    pub out_of_office_title: String,
}

/// The time of a run, from the last tick.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Clock {
    pub now: i64,
    /// IANA zone of the person's days.
    pub timezone: String,
    pub today: String,
}

pub const KEY_EVENTS: &str = "events";
pub const KEY_ANSWERS_ELSEWHERE: &str = "rsvp";
pub const KEY_ACCOUNT: &str = "account";
pub const KEY_CLOCK: &str = "clock";

const DAY_MS: i64 = 86_400_000;
const PAST_DAYS: i64 = 30;
const AHEAD_DAYS: i64 = 60;
/// How far ahead meetings and absences are written to Outlook.
const WRITE_AHEAD_DAYS: i64 = 365;
const MAX_PAGES: usize = 5;
/// Requests a run makes besides reading the calendar.
const MAX_CHANGES: u32 = 12;
/// The host allows five notifications a minute and fails the call beyond.
const MAX_NOTES: u32 = 2;
/// Values may be 1 MB; stay well below.
const MAX_STORED: usize = 900_000;
/// Runs for which Outlook may still report the answer from before ours.
const STALE_RUNS: u8 = 2;

/// What was written to Outlook for a meeting or an absence.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Written {
    event: Option<String>,
    hash: String,
    cancelled: bool,
    /// A fingerprint Outlook refused: not tried again until something changes.
    refused: Option<String>,
    /// Absences only.
    workspace: String,
    end_date: String,
}

/// The answer both sides last agreed on, for a meeting (and one of its dates).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Agreed {
    answer: Option<String>,
    /// The Outlook event the answer belongs to, and when the meeting was then.
    event: String,
    start: i64,
    /// The answer Outlook had before ours, and how often it may still be reported.
    before: Option<String>,
    stale: u8,
}

/// What to do about one answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Merge {
    /// Both say the same; remember it.
    Agree(Option<String>),
    ToZeima(String),
    ToOutlook(String),
    Nothing,
}

/// Three-way merge of the answer in Zeima and in Outlook against the last agreed one.
/// If both changed, Zeima's counts.
pub fn merge(agreed: Option<&str>, zeima: Option<&str>, outlook: Option<&str>) -> Merge {
    if zeima == outlook {
        return Merge::Agree(zeima.map(str::to_string));
    }
    match (zeima, outlook) {
        (_, Some(o)) if outlook != agreed && (zeima == agreed || zeima.is_none()) => Merge::ToZeima(o.into()),
        (Some(z), _) if zeima != agreed => Merge::ToOutlook(z.into()),
        _ => Merge::Nothing,
    }
}

struct Run<'a, E: Env> {
    env: &'a mut E,
    clock: Clock,
    changes: u32,
    notes: u32,
    problems: Vec<String>,
}

/// Ends the run: the server is busy or the sign-in no longer works.
fn fatal(status: u16) -> bool {
    status == 401 || status == 429 || status >= 500
}

fn graph_error(status: u16, body: &str) -> String {
    let message = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            v.pointer("/error/message")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default();
    let message: String = message.chars().take(200).collect();
    format!("Microsoft answered {status}. {message}")
        .trim()
        .to_string()
}

impl<E: Env> Run<'_, E> {
    fn load<T: DeserializeOwned + Default>(&mut self, key: &str) -> Result<T, String> {
        Ok(self
            .env
            .get(key)?
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default())
    }

    fn save(&mut self, key: &str, value: &impl Serialize) -> Result<(), String> {
        let json = serde_json::to_string(value).map_err(|e| e.to_string())?;
        self.env.set(key, &json)
    }

    fn note(&mut self, title: &str, body: &str) -> Result<(), String> {
        if self.notes < MAX_NOTES {
            self.notes += 1;
            self.env.notify(title, body)?;
        }
        Ok(())
    }

    fn may_change(&self) -> bool {
        self.changes < MAX_CHANGES
    }

    /// A request that counts against the run's limit.
    fn request(&mut self, method: &str, url: &str, body: Option<&Value>) -> Result<(u16, String), String> {
        self.changes += 1;
        let body = body.map(Value::to_string);
        let (status, text) = self.env.http(method, url, body.as_deref())?;
        if fatal(status) {
            return Err(graph_error(status, &text));
        }
        Ok((status, text))
    }

    /// Forgets what was written if another account is connected now: its ids mean nothing there.
    fn check_account(&mut self) -> Result<(), String> {
        let (status, text) = self
            .env
            .http("GET", &format!("{}/me?$select=id", graph::ROOT), None)?;
        if status != 200 {
            return Err(graph_error(status, &text));
        }
        let id = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v.get("id")?.as_str().map(str::to_string))
            .ok_or("Microsoft did not say which account is connected")?;
        let known = self.env.get(KEY_ACCOUNT)?;
        if known.as_deref() != Some(id.as_str()) {
            if known.is_some() {
                for prefix in ["m:", "o:", "r:", "p:"] {
                    for key in self.env.keys(prefix)? {
                        self.env.delete(&key)?;
                    }
                }
                self.env.delete(KEY_EVENTS)?;
                self.env.delete(KEY_ANSWERS_ELSEWHERE)?;
            }
            self.env.set(KEY_ACCOUNT, &id)?;
        }
        Ok(())
    }

    /// The events around today, and whether that is all of them.
    fn read_calendar(&mut self) -> Result<(Vec<Event>, bool), String> {
        let now = self.clock.now;
        let mut url = graph::calendar_view_url(now - PAST_DAYS * DAY_MS, now + AHEAD_DAYS * DAY_MS);
        let mut events = Vec::new();
        for _ in 0..MAX_PAGES {
            let (status, text) = self.env.http("GET", &url, None)?;
            if status != 200 {
                return Err(graph_error(status, &text));
            }
            let page: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            let items = page
                .get("value")
                .and_then(Value::as_array)
                .ok_or("Microsoft sent no list of events")?;
            events.extend(items.iter().filter_map(graph::parse_event));
            match page.get("@odata.nextLink").and_then(Value::as_str) {
                // The token only ever goes to Graph.
                Some(next) if next.starts_with("https://graph.microsoft.com/") => url = next.to_string(),
                Some(_) => return Err("Microsoft pointed to another server".into()),
                None => return Ok((events, true)),
            }
        }
        Ok((events, false))
    }

    fn store_events(&mut self, events: &[Event]) -> Result<(), String> {
        let mut kept: Vec<Event> = events.to_vec();
        for e in &mut kept {
            if !e.zeima.as_deref().is_some_and(|z| z.starts_with("meeting:")) {
                e.attendees.clear();
            }
        }
        kept.sort_by_key(|e| e.start);
        loop {
            let json = serde_json::to_string(&kept).map_err(|e| e.to_string())?;
            if json.len() <= MAX_STORED || kept.is_empty() {
                return self.env.set(KEY_EVENTS, &json);
            }
            // Drop the oldest until it fits.
            let drop = (kept.len() / 10).max(1);
            kept.drain(..drop);
        }
    }

    /// The people of a meeting, asked for once and again when the participants change.
    fn people_of(&mut self, o: &MeetingOccurrence) -> Result<Vec<Person>, String> {
        let m = &o.meeting;
        let key = format!("p:{}", m.id);
        let (stamp, people): (String, Vec<Person>) = self.load(&key)?;
        let now = graph::fingerprint(&(&m.user_id, &m.attendee_ids));
        if stamp == now && people.iter().all(|p| p.email.is_some()) {
            return Ok(people);
        }
        let people = self.env.people(&m.id)?;
        self.save(&key, &(now, &people))?;
        Ok(people)
    }

    /// Marks the events that are Zeima meetings.
    fn match_meetings(&mut self, events: &mut [Event], meetings: &[MeetingOccurrence]) -> Result<(), String> {
        // Meetings the person organizes: the events written for them (instances know their series).
        let mut written: HashMap<String, String> = HashMap::new();
        for key in self.env.keys("m:")? {
            let w: Written = self.load(&key)?;
            if let Some(event) = w.event {
                written.insert(event, format!("meeting:{}", &key[2..]));
            }
        }
        for e in events.iter_mut() {
            if e.zeima.is_none() {
                e.zeima = written
                    .get(&e.id)
                    .or_else(|| e.series.as_ref().and_then(|s| written.get(s)))
                    .cloned();
            }
        }
        // Meetings the person is asked to: same time and title, invited by the organizer.
        for o in meetings
            .iter()
            .filter(|o| !o.is_organizer && !o.meeting.cancelled)
        {
            let candidates: Vec<usize> = (0..events.len())
                .filter(|i| {
                    let e = &events[*i];
                    e.zeima.is_none()
                        && !e.all_day
                        && !e.organized_by_me
                        && e.start == o.start_at
                        && e.end == o.end_at
                        && e.title.trim() == o.meeting.title.trim()
                })
                .collect();
            if candidates.is_empty() {
                continue;
            }
            let people = self.people_of(o)?;
            let Some(organizer) = people
                .iter()
                .find(|p| p.is_organizer)
                .and_then(|p| p.email.as_ref())
            else {
                continue;
            };
            if let Some(i) = candidates
                .into_iter()
                .find(|i| events[*i].organizer.as_deref() == Some(&organizer.to_lowercase()))
            {
                events[i].zeima = Some(format!("meeting:{}", o.meeting.id));
            }
        }
        Ok(())
    }

    /// What the participants answered in Outlook, per meeting and date.
    fn store_answers_elsewhere(
        &mut self,
        events: &[Event],
        meetings: &[MeetingOccurrence],
    ) -> Result<(), String> {
        let mut all: BTreeMap<String, Vec<ExternalResponse>> = BTreeMap::new();
        for o in meetings {
            let marker = format!("meeting:{}", o.meeting.id);
            let Some(e) = events.iter().find(|e| {
                e.zeima.as_deref() == Some(&marker) && e.start == o.start_at && !e.attendees.is_empty()
            }) else {
                continue;
            };
            let people = self.people_of(o)?;
            let list: Vec<_> = e
                .attendees
                .iter()
                .filter_map(|a| {
                    let person = people
                        .iter()
                        .find(|p| p.email.as_ref().is_some_and(|m| m.to_lowercase() == a.email));
                    if person.is_some_and(|p| p.is_organizer) {
                        return None;
                    }
                    // Outlook tells only the organizer what everyone answered.
                    if !e.organized_by_me && a.status == "none" {
                        return None;
                    }
                    Some(ExternalResponse {
                        user_id: person.map(|p| p.user_id.clone()),
                        name: person.and_then(|p| p.name.clone()).or_else(|| a.name.clone()),
                        email: Some(a.email.clone()),
                        status: a.status.clone(),
                    })
                })
                .collect();
            if !list.is_empty() {
                all.insert(format!("{}@{}", o.meeting.id, o.start_at), list);
            }
        }
        while serde_json::to_string(&all).map_or(0, |j| j.len()) > MAX_STORED {
            all.pop_first();
        }
        self.save(KEY_ANSWERS_ELSEWHERE, &all)
    }

    /// Brings one answer in line. `outlook` is what the event `event` says now.
    #[allow(clippy::too_many_arguments)]
    fn sync_answer(
        &mut self,
        key: &str,
        o: &MeetingOccurrence,
        occurrence_at: Option<i64>,
        zeima: Option<&str>,
        outlook: Option<&str>,
        event: &str,
        fallback: Option<&str>,
    ) -> Result<Merge, String> {
        let known: Option<Agreed> = self.env.get(key)?.and_then(|v| serde_json::from_str(&v).ok());
        let mut agreed = known.clone().unwrap_or_default();
        if known.is_none() {
            agreed.answer = fallback.map(str::to_string);
        }
        // Outlook may report the answer from before ours for a moment.
        if agreed.stale > 0 && zeima == agreed.answer.as_deref() && outlook == agreed.before.as_deref() {
            agreed.stale -= 1;
            self.save(key, &agreed)?;
            return Ok(Merge::Nothing);
        }
        agreed.stale = 0;
        agreed.event = event.to_string();
        agreed.start = o.start_at;
        let result = merge(agreed.answer.as_deref(), zeima, outlook);
        match &result {
            Merge::Agree(answer) => agreed.answer = answer.clone(),
            Merge::ToZeima(answer) => {
                self.env.respond(MeetingAnswer {
                    meeting_id: o.meeting.id.clone(),
                    status: answer.clone(),
                    occurrence_at,
                })?;
                agreed.answer = Some(answer.clone());
            }
            Merge::ToOutlook(answer) => {
                if !self.may_change() {
                    return Ok(Merge::Nothing);
                }
                let Some(action) = graph::action_of(answer) else {
                    return Ok(Merge::Nothing);
                };
                let url = graph::event_url(event, &format!("/{action}"));
                let (status, text) = self.request("POST", &url, Some(&json!({ "sendResponse": true })))?;
                if !(200..300).contains(&status) {
                    self.problems
                        .push(format!("{}: {}", o.meeting.title, graph_error(status, &text)));
                }
                // Refused answers are remembered too, so they are not sent again and again.
                agreed.answer = Some(answer.clone());
                agreed.before = outlook.map(str::to_string);
                agreed.stale = STALE_RUNS;
            }
            Merge::Nothing => {}
        }
        self.save(key, &agreed)?;
        Ok(result)
    }

    fn answers(
        &mut self,
        events: &[Event],
        meetings: &[MeetingOccurrence],
        complete: bool,
    ) -> Result<(), String> {
        let now = self.clock.now;
        let mut by_meeting: BTreeMap<&str, Vec<&MeetingOccurrence>> = BTreeMap::new();
        for o in meetings
            .iter()
            .filter(|o| !o.is_organizer && !o.meeting.cancelled)
        {
            by_meeting.entry(&o.meeting.id).or_default().push(o);
        }
        for (id, dates) in by_meeting {
            let marker = format!("meeting:{id}");
            let matched: Vec<(&MeetingOccurrence, &Event)> = dates
                .iter()
                .filter(|o| o.end_at > now - DAY_MS)
                .filter_map(|o| {
                    events
                        .iter()
                        .find(|e| {
                            e.zeima.as_deref() == Some(&marker) && e.start == o.start_at && !e.cancelled
                        })
                        .map(|e| (*o, e))
                })
                .collect();
            let key = format!("r:{id}");
            if matched.is_empty() {
                if complete {
                    self.gone_from_outlook(&key, &dates, None)?;
                }
                continue;
            }
            let (first, event) = matched[0];
            let series = if first.meeting.rrule.is_some() {
                event.series.clone()
            } else {
                None
            };
            let Some(series) = series else {
                for (o, e) in &matched {
                    self.sync_answer(
                        &key,
                        o,
                        None,
                        o.series_status.as_deref(),
                        e.response.as_deref(),
                        &e.id,
                        None,
                    )?;
                }
                continue;
            };
            if !self.may_change() {
                continue;
            }
            let url = format!("{}?$select=responseStatus", graph::event_url(&series, ""));
            let (status, text) = self.request("GET", &url, None)?;
            if status != 200 {
                continue;
            }
            let master = serde_json::from_str::<Value>(&text).ok().and_then(|v| {
                graph::answer_of(v.pointer("/responseStatus/response").and_then(Value::as_str))
            });
            let before: Option<Agreed> = self.env.get(&key)?.and_then(|v| serde_json::from_str(&v).ok());
            let done = self.sync_answer(
                &key,
                first,
                None,
                first.series_status.as_deref(),
                master.as_deref(),
                &series,
                None,
            )?;
            // After a change to the series the dates read above are outdated.
            if !matches!(done, Merge::Agree(_) | Merge::Nothing) {
                continue;
            }
            if complete {
                for o in dates
                    .iter()
                    .filter(|o| !matched.iter().any(|(m, _)| m.start_at == o.start_at))
                {
                    let date_key = format!("r:{id}@{}", o.start_at);
                    self.gone_from_outlook(&date_key, &[o], Some(o.start_at))?;
                }
            }
            let series_answer = before.and_then(|a| a.answer).or_else(|| master.clone());
            for (o, e) in &matched {
                let date_key = format!("r:{id}@{}", o.start_at);
                if !o.my_date_answer && e.response == master {
                    // Remembered so that its removal (declining this date) is noticed.
                    self.save(
                        &date_key,
                        &Agreed {
                            answer: o.my_status.clone(),
                            event: e.id.clone(),
                            start: o.start_at,
                            ..Default::default()
                        },
                    )?;
                    continue;
                }
                let zeima = if o.my_date_answer {
                    o.my_status.clone()
                } else {
                    o.series_status.clone()
                };
                self.sync_answer(
                    &date_key,
                    o,
                    Some(o.start_at),
                    zeima.as_deref(),
                    e.response.as_deref(),
                    &e.id,
                    series_answer.as_deref(),
                )?;
            }
        }
        Ok(())
    }

    /// Declining in Outlook usually removes the event. A meeting that had an Outlook event,
    /// is unchanged in Zeima and whose event no longer exists is recorded as declined.
    fn gone_from_outlook(
        &mut self,
        key: &str,
        dates: &[&MeetingOccurrence],
        occurrence_at: Option<i64>,
    ) -> Result<(), String> {
        let Some(mut agreed) = self
            .env
            .get(key)?
            .and_then(|v| serde_json::from_str::<Agreed>(&v).ok())
        else {
            return Ok(());
        };
        // The meeting still happens when it did, and not only in the past.
        let Some(o) = dates.iter().find(|o| o.start_at == agreed.start) else {
            return Ok(());
        };
        if !dates.iter().any(|o| o.end_at > self.clock.now) {
            return Ok(());
        }
        let zeima = match occurrence_at {
            Some(_) => o.my_status.clone(),
            None => o.series_status.clone(),
        };
        if agreed.event.is_empty() {
            // Gone already; a later change in Zeima cannot be sent any more.
            if zeima == agreed.answer {
                return Ok(());
            }
            agreed.answer = zeima;
            self.not_sent(o)?;
            return self.save(key, &agreed);
        }
        if !self.may_change() {
            return Ok(());
        }
        let url = format!("{}?$select=id", graph::event_url(&agreed.event, ""));
        let (status, _) = self.request("GET", &url, None)?;
        if status != 404 {
            return Ok(());
        }
        agreed.event.clear();
        if zeima == agreed.answer {
            if zeima.as_deref() != Some("declined") {
                self.env.respond(MeetingAnswer {
                    meeting_id: o.meeting.id.clone(),
                    status: "declined".into(),
                    occurrence_at,
                })?;
                agreed.answer = Some("declined".into());
                self.note(
                    "Recorded as declined",
                    &format!("\"{}\" is no longer in your Outlook calendar.", o.meeting.title),
                )?;
            }
        } else {
            agreed.answer = zeima;
            self.not_sent(o)?;
        }
        self.save(key, &agreed)
    }

    fn not_sent(&mut self, o: &MeetingOccurrence) -> Result<(), String> {
        self.note(
            "Answer not sent to Outlook",
            &format!(
                "\"{}\" is no longer in your Outlook calendar. Tell the organizer yourself.",
                o.meeting.title
            ),
        )
    }

    /// The event written for `marker` on any device: its id and fingerprint.
    fn find_written(&mut self, marker: &str) -> Result<Option<Option<(String, String)>>, String> {
        let (status, text) = self.request("GET", &graph::lookup_url(marker), None)?;
        if status != 200 {
            self.problems.push(graph_error(status, &text));
            return Ok(None);
        }
        let found = serde_json::from_str::<Value>(&text).ok().and_then(|v| {
            let first = v.get("value")?.as_array()?.first()?;
            let id = first.get("id")?.as_str()?.to_string();
            Some((id, graph::property(first, graph::PROP_HASH).unwrap_or_default()))
        });
        Ok(Some(found))
    }

    /// Creates or changes the event for `marker` so it matches `body`.
    fn write(
        &mut self,
        key: &str,
        marker: &str,
        title: &str,
        mut state: Written,
        hash: &str,
        mut body: Value,
    ) -> Result<(), String> {
        if state.event.is_none() {
            match self.find_written(marker)? {
                None => return Ok(()),
                Some(Some((event, remote))) => {
                    state.event = Some(event);
                    if remote == hash {
                        state.hash = hash.into();
                        return self.save(key, &state);
                    }
                }
                Some(None) => {}
            }
        }
        let (status, text) = match &state.event {
            Some(event) => {
                let url = graph::event_url(event, "");
                self.request("PATCH", &url, Some(&body))?
            }
            None => {
                // Outlook drops a second creation with the same transaction id.
                body["transactionId"] = json!(format!("zeima-{marker}"));
                self.request("POST", &format!("{}/me/events", graph::ROOT), Some(&body))?
            }
        };
        if (200..300).contains(&status) {
            if state.event.is_none() {
                state.event = serde_json::from_str::<Value>(&text)
                    .ok()
                    .and_then(|v| v.get("id")?.as_str().map(str::to_string));
            }
            state.hash = hash.into();
            state.refused = None;
        } else if status == 404 && state.event.is_some() {
            // The person deleted it in Outlook: it stays deleted.
            state.hash = hash.into();
        } else {
            state.refused = Some(hash.into());
            self.problems
                .push(format!("{title}: {}", graph_error(status, &text)));
        }
        self.save(key, &state)
    }

    fn push_meetings(&mut self, meetings: &[MeetingOccurrence]) -> Result<(), String> {
        let mut seen = HashSet::new();
        for o in meetings.iter().filter(|o| o.is_organizer) {
            let m = &o.meeting;
            if !seen.insert(m.id.clone()) || !self.may_change() {
                continue;
            }
            let key = format!("m:{}", m.id);
            let marker = format!("meeting:{}", m.id);
            let mut state: Written = self.load(&key)?;
            if m.cancelled {
                if state.cancelled {
                    continue;
                }
                if state.event.is_none() {
                    match self.find_written(&marker)? {
                        None => continue,
                        Some(found) => state.event = found.map(|f| f.0),
                    }
                }
                if let Some(event) = state.event.clone() {
                    // Cancelling tells the people asked; without any, the event is just removed.
                    let (status, text) = if m.attendee_ids.is_empty() {
                        self.request("DELETE", &graph::event_url(&event, ""), None)?
                    } else {
                        self.request("POST", &graph::event_url(&event, "/cancel"), Some(&json!({})))?
                    };
                    if !(200..300).contains(&status) && status != 404 {
                        self.problems
                            .push(format!("{}: {}", m.title, graph_error(status, &text)));
                    }
                }
                state.cancelled = true;
                self.save(&key, &state)?;
                continue;
            }
            let hash = graph::meeting_fingerprint(m);
            if state.hash == hash || state.refused.as_deref() == Some(&hash) {
                continue;
            }
            let people = self.people_of(o)?;
            let missing = people
                .iter()
                .filter(|p| !p.is_organizer && p.email.is_none())
                .count();
            if missing > 0 && missing == m.attendee_ids.len() {
                self.problems.push(format!(
                    "{}: the server gave no email addresses, so nobody could be invited",
                    m.title
                ));
                continue;
            }
            if missing > 0 {
                self.note(
                    "Not everyone invited",
                    &format!("\"{}\": {missing} people have no email address.", m.title),
                )?;
            }
            match graph::meeting_body(m, &people, &hash) {
                Ok(body) => self.write(&key, &marker, &m.title, state, &hash, body)?,
                Err(e) => self.problems.push(format!("{}: {e}", m.title)),
            }
        }
        Ok(())
    }

    fn out_of_office(&mut self, title: &str) -> Result<(), String> {
        let today = NaiveDate::parse_from_str(&self.clock.today, "%Y-%m-%d").map_err(|e| e.to_string())?;
        let to = today + Duration::days(WRITE_AHEAD_DAYS);
        let absences = self.env.absences(DateRange {
            from: self.clock.today.clone(),
            to: to.format("%Y-%m-%d").to_string(),
        })?;
        for a in absences.iter().filter(|a| a.status == "approved") {
            if !self.may_change() {
                return Ok(());
            }
            let key = format!("o:{}", a.id);
            let state: Written = self.load(&key)?;
            let tz = self.clock.timezone.clone();
            let hash = graph::fingerprint(&(&a.start_date, &a.end_date, &a.half_day, title, &tz));
            if state.hash == hash || state.refused.as_deref() == Some(&hash) {
                continue;
            }
            let state = Written {
                workspace: a.workspace_id.clone(),
                end_date: a.end_date.clone(),
                ..state
            };
            match graph::absence_body(a, title, &tz, &hash) {
                Ok(body) => self.write(&key, &format!("absence:{}", a.id), title, state, &hash, body)?,
                Err(e) => self.problems.push(e),
            }
        }
        // Absences that were rejected or deleted since.
        let readable = self.env.workspaces()?;
        for key in self.env.keys("o:")? {
            let state: Written = self.load(&key)?;
            if state.end_date < self.clock.today {
                self.env.delete(&key)?;
                continue;
            }
            let listed = absences.iter().find(|a| a.id == key[2..]);
            let gone = match listed {
                Some(a) => a.status != "approved",
                // A workspace that cannot be read now (signed out) says nothing.
                None => readable.contains(&state.workspace),
            };
            if !gone || !self.may_change() {
                continue;
            }
            if let Some(event) = &state.event {
                let (status, text) = self.request("DELETE", &graph::event_url(event, ""), None)?;
                if !(200..300).contains(&status) && status != 404 {
                    self.problems.push(graph_error(status, &text));
                    continue;
                }
            }
            self.env.delete(&key)?;
        }
        Ok(())
    }
}

/// One sync run.
pub fn run<E: Env>(env: &mut E, clock: Clock, settings: &Settings) -> Result<(), String> {
    let mut run = Run {
        env,
        clock,
        changes: 0,
        notes: 0,
        problems: Vec::new(),
    };
    run.check_account()?;
    let (mut events, complete) = run.read_calendar()?;
    let now = run.clock.now;
    let meetings = run.env.meetings(Range {
        from: now - PAST_DAYS * DAY_MS,
        to: now + WRITE_AHEAD_DAYS * DAY_MS,
    })?;
    // Stored before anything asks the Zeima server, so the timesheet works offline too.
    run.store_events(&events)?;
    if settings.out_of_office {
        run.out_of_office(&settings.out_of_office_title)?;
    }
    run.match_meetings(&mut events, &meetings)?;
    run.store_events(&events)?;
    run.store_answers_elsewhere(&events, &meetings)?;
    if settings.sync_answers {
        run.answers(&events, &meetings, complete)?;
    }
    if settings.push_meetings {
        // From yesterday on: past meetings are not sent out.
        let upcoming: Vec<_> = meetings
            .iter()
            .filter(|o| o.end_at > now - DAY_MS)
            .cloned()
            .collect();
        run.push_meetings(&upcoming)?;
    }
    if !complete {
        run.problems
            .push("The calendar has more events than are read; some are missing.".into());
    }
    match run.problems.first() {
        Some(first) => Err(first.clone()),
        None => Ok(()),
    }
}

/// The stored events as timesheet items in `range`.
pub fn timeline(stored: &str, range: &Range, user_tz: &str, hide_free: bool) -> Vec<TimelineEvent> {
    let events: Vec<Event> = serde_json::from_str(stored).unwrap_or_default();
    let tz: chrono_tz::Tz = user_tz.parse().unwrap_or(chrono_tz::UTC);
    // All-day events are kept as UTC dates: show them on those dates of the person.
    let local = |ms: i64| {
        use chrono::TimeZone;
        chrono::DateTime::from_timestamp_millis(ms)
            .and_then(|d| tz.from_local_datetime(&d.naive_utc()).earliest())
            .map_or(ms, |d| d.timestamp_millis())
    };
    events
        .into_iter()
        .filter(|e| e.zeima.is_none() && !e.cancelled && !(hide_free && e.free))
        .filter(|e| e.response.as_deref() != Some("declined"))
        .map(|e| {
            let (start_at, end_at) = if e.all_day {
                (local(e.start), local(e.end))
            } else {
                (e.start, e.end)
            };
            TimelineEvent {
                id: e.id,
                title: e.title,
                start_at,
                end_at,
                all_day: e.all_day,
                detail: e.location,
                ..Default::default()
            }
        })
        .filter(|e| e.start_at < range.to && e.end_at > range.from)
        .collect()
}

/// The stored answers for one date of a meeting.
pub fn responses(stored: &str, meeting_id: &str, occurrence_at: i64) -> Vec<ExternalResponse> {
    let mut all: BTreeMap<String, Vec<ExternalResponse>> = serde_json::from_str(stored).unwrap_or_default();
    all.remove(&format!("{meeting_id}@{occurrence_at}"))
        .unwrap_or_default()
}
