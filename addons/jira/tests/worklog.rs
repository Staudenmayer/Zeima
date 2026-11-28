//! Worklogs against a fake Jira.

use std::collections::BTreeMap;

use jira::search::{self, Env};
use jira::worklog::{self, marker, Record, Response, Settings, WorklogEnv, MAX_ATTEMPTS, MAX_REQUESTS};
use serde_json::{json, Value};
use zeima_addon_sdk::{DeletedEntry, Entry, FieldValue, Range};

const MIN: i64 = 60_000;
/// 2026-10-05 08:00 UTC: when worklogs were switched on.
const T0: i64 = 1_791_187_200_000;
const ORIGIN: &str = "https://acme.atlassian.net";

#[derive(Clone)]
struct Worklog {
    id: u64,
    issue: String,
    author: String,
    body: Value,
}

#[derive(Default)]
struct FakeJira {
    cloud: bool,
    worklogs: Vec<Worklog>,
    next_id: u64,
    /// Every request: method and path with query.
    requests: Vec<(String, String)>,
    /// Answers every request with this status instead.
    fail: Option<(u16, Option<u64>)>,
    /// Most worklogs per page of a list.
    page: usize,
    now: i64,
    kv: BTreeMap<String, String>,
    entries: Vec<Entry>,
    /// Entries that take no field (locked).
    locked: Vec<String>,
    notes: Vec<String>,
    /// Tombstones the app reports.
    deleted: Vec<DeletedEntry>,
    /// The next POST ends the call (as the app's time limit does).
    cut_off: bool,
}

impl FakeJira {
    fn new() -> Self {
        Self {
            cloud: true,
            next_id: 100,
            page: 1_000,
            now: T0 + 120 * MIN,
            ..Self::default()
        }
    }

    fn add(&mut self, issue: &str, author: &str, comment: &str) -> u64 {
        self.next_id += 1;
        let comment = if self.cloud {
            json!({ "type": "doc", "version": 1, "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": comment }] }] })
        } else {
            json!(comment)
        };
        self.worklogs.push(Worklog {
            id: self.next_id,
            issue: issue.into(),
            author: author.into(),
            body: json!({ "comment": comment }),
        });
        self.next_id
    }

    fn json_of(&self, w: &Worklog) -> Value {
        let mut out = w.body.clone();
        out["id"] = json!(w.id.to_string());
        out["author"] = if self.cloud {
            json!({ "accountId": w.author })
        } else {
            json!({ "name": w.author })
        };
        out
    }

    fn comment(&self, id: u64) -> String {
        self.worklogs.iter().find(|w| w.id == id).unwrap().body["comment"].to_string()
    }

    fn ids(&self) -> Vec<u64> {
        self.worklogs.iter().map(|w| w.id).collect()
    }

    fn methods(&self) -> Vec<&str> {
        self.requests.iter().map(|(m, _)| m.as_str()).collect()
    }

    fn record(&self, entry: &str) -> Option<Record> {
        serde_json::from_str(self.kv.get(&format!("log/{entry}"))?).ok()
    }

    fn queued(&self, entry: &str) -> Option<Value> {
        serde_json::from_str(self.kv.get(&format!("queue/{entry}"))?).ok()
    }

    fn reference(&self, entry: &str) -> Option<String> {
        self.entries.iter().find(|e| e.id == entry)?.fields["issue"]
            .reference
            .clone()
    }

    /// The app: stores the entry and tells the add-on.
    fn event(&mut self, settings: &Settings, entry: Entry) {
        self.entries.retain(|e| e.id != entry.id);
        self.entries.push(entry.clone());
        worklog::changed(self, settings, &entry).unwrap();
    }

    /// An event and the tick the app runs soon after it.
    fn change(&mut self, settings: &Settings, entry: Entry) {
        self.event(settings, entry);
        worklog::tick(self, settings).unwrap();
    }

    /// The app deletes the entry; its event and the tick after it.
    fn delete(&mut self, settings: &Settings, entry: &str) {
        self.lose_delete(entry);
        worklog::deleted(self, settings, entry).unwrap();
        worklog::tick(self, settings).unwrap();
    }

    /// An edit made elsewhere brings a deleted entry back (no event).
    fn revive(&mut self, entry: Entry) {
        self.deleted.retain(|d| d.id != entry.id);
        self.entries.push(entry);
    }

    /// The entry is gone with a tombstone, but no event arrives.
    fn lose_delete(&mut self, entry: &str) {
        self.entries.retain(|e| e.id != entry);
        self.deleted.push(DeletedEntry {
            id: entry.into(),
            deleted_at: self.now,
        });
    }

    fn stored(&self, entry: &str) -> Entry {
        self.entries.iter().find(|e| e.id == entry).unwrap().clone()
    }

    fn tick_after(&mut self, settings: &Settings, minutes: i64) {
        self.now += minutes * MIN;
        worklog::tick(self, settings).unwrap();
    }
}

impl Env for FakeJira {
    fn get(&mut self, _: &str, _: &str) -> Result<(u16, String), String> {
        unreachable!("worklogs do not search")
    }
    fn token(&mut self) -> Result<Option<String>, String> {
        Ok(Some("tok".into()))
    }
    fn cache_get(&mut self) -> Option<String> {
        None
    }
    fn cache_set(&mut self, _: &str) {}
}

fn param(query: &str, name: &str) -> Option<i64> {
    query
        .split('&')
        .find_map(|p| p.strip_prefix(name)?.strip_prefix('=')?.parse().ok())
}

impl WorklogEnv for FakeJira {
    fn send(
        &mut self,
        method: &str,
        url: &str,
        authorization: &str,
        body: Option<&str>,
    ) -> Result<Response, String> {
        let api = if self.cloud { "/rest/api/3" } else { "/rest/api/2" };
        let (_, path) = url.split_once(api).expect("api path");
        self.requests.push((method.into(), path.into()));
        assert!(authorization.starts_with(if self.cloud { "Basic " } else { "Bearer " }));
        if let Some((status, retry_after)) = self.fail {
            return Ok(Response {
                status,
                retry_after,
                ..Response::default()
            });
        }
        let answer = |status: u16, body: Value| {
            Ok(Response {
                status,
                body: body.to_string(),
                retry_after: None,
            })
        };
        if path == "/myself" {
            return answer(
                200,
                if self.cloud {
                    json!({ "accountId": "me" })
                } else {
                    json!({ "key": "JIRAUSER1", "name": "me" })
                },
            );
        }
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let issue = parts[1].to_string();
        match (method, parts.get(3)) {
            ("GET", None) => {
                let all: Vec<Value> = self
                    .worklogs
                    .iter()
                    .filter(|w| w.issue == issue)
                    .map(|w| self.json_of(w))
                    .collect();
                let at = param(query, "startAt").unwrap() as usize;
                assert!(param(query, "startedAfter").is_some());
                let page: Vec<&Value> = all.iter().skip(at).take(self.page).collect();
                answer(
                    200,
                    json!({ "startAt": at, "total": all.len(), "worklogs": page }),
                )
            }
            ("POST", None) => {
                assert!(!std::mem::take(&mut self.cut_off), "cut off");
                assert_eq!(query, "adjustEstimate=auto");
                self.next_id += 1;
                let w = Worklog {
                    id: self.next_id,
                    issue,
                    author: "me".into(),
                    body: serde_json::from_str(body.unwrap()).unwrap(),
                };
                let out = self.json_of(&w);
                self.worklogs.push(w);
                answer(201, out)
            }
            (_, Some(id)) => {
                let id: u64 = id.parse().unwrap();
                let Some(i) = self.worklogs.iter().position(|w| w.id == id && w.issue == issue) else {
                    return answer(404, json!({}));
                };
                match method {
                    "GET" => answer(200, self.json_of(&self.worklogs[i])),
                    "PUT" => {
                        assert_eq!(query, "adjustEstimate=auto");
                        self.worklogs[i].body = serde_json::from_str(body.unwrap()).unwrap();
                        answer(200, self.json_of(&self.worklogs[i]))
                    }
                    "DELETE" => {
                        assert_eq!(query, "adjustEstimate=auto");
                        self.worklogs.remove(i);
                        answer(204, json!(null))
                    }
                    _ => panic!("{method}"),
                }
            }
            _ => panic!("{method} {path}"),
        }
    }

    fn now(&mut self) -> Result<i64, String> {
        Ok(self.now)
    }
    fn kv_get(&mut self, key: &str) -> Result<Option<String>, String> {
        Ok(self.kv.get(key).cloned())
    }
    fn kv_set(&mut self, key: &str, value: Option<&str>) -> Result<(), String> {
        match value {
            Some(v) => self.kv.insert(key.into(), v.into()),
            None => self.kv.remove(key),
        };
        Ok(())
    }
    fn kv_keys(&mut self, prefix: &str) -> Result<Vec<String>, String> {
        Ok(self
            .kv
            .keys()
            .filter(|k| k.starts_with(prefix))
            .cloned()
            .collect())
    }
    fn entries(&mut self, range: Range) -> Result<Vec<Entry>, String> {
        Ok(self
            .entries
            .iter()
            .filter(|e| e.start_at < range.to && e.end_at.is_none_or(|end| end > range.from))
            .cloned()
            .collect())
    }
    fn entries_by_id(&mut self, ids: &[String]) -> Result<Vec<Entry>, String> {
        Ok(self
            .entries
            .iter()
            .filter(|e| ids.contains(&e.id))
            .cloned()
            .collect())
    }
    fn deleted_entries(&mut self, ids: &[String]) -> Result<Vec<DeletedEntry>, String> {
        Ok(self
            .deleted
            .iter()
            .filter(|d| ids.contains(&d.id))
            .cloned()
            .collect())
    }
    fn set_field(&mut self, entry_id: &str, value: FieldValue) -> Result<(), String> {
        if self.locked.iter().any(|l| l == entry_id) {
            return Err("locked".into());
        }
        let entry = self
            .entries
            .iter_mut()
            .find(|e| e.id == entry_id)
            .ok_or("no entry")?;
        entry.fields.insert("issue".into(), value);
        Ok(())
    }
    fn notify(&mut self, body: &str) {
        self.notes.push(body.into());
    }
}

fn settings() -> Settings {
    Settings {
        account: search::Settings {
            base_url: format!("{ORIGIN}/"),
            deployment: "auto".into(),
            email: "me@example.com".into(),
        },
        on: true,
        organizations: false,
        send_note: false,
        revision: T0.to_string(),
        activated: 0,
    }
}

/// A stopped entry of `minutes` on `issue`, made after the switch-on.
fn entry(id: &str, issue: &str, minutes: i64) -> Entry {
    let start = T0 + 10 * MIN;
    Entry {
        id: id.into(),
        start_at: start,
        end_at: Some(start + minutes * MIN),
        created_at: start,
        note: "secret note".into(),
        workspace_kind: "personal".into(),
        fields: [(
            "issue".to_string(),
            FieldValue {
                value: issue.into(),
                label: "Summary".into(),
                reference: None,
            },
        )]
        .into(),
        ..Entry::default()
    }
}

#[test]
fn seconds_and_start_times() {
    for (ms, expected) in [
        (30_000, 60),
        (89_000, 60),
        (90_000, 120),
        (3_600_000, 3_600),
        (3_629_999, 3_600),
    ] {
        assert_eq!(worklog::seconds(ms), expected, "{ms}");
    }
    assert_eq!(worklog::started(T0 + 1_234), "2026-10-05T08:00:01.234+0000");
    assert_eq!(
        worklog::origin("HTTPS://Tools.Example.com:443/jira").unwrap(),
        "https://tools.example.com"
    );
    assert_eq!(
        worklog::origin("http://10.0.0.1:8080").unwrap(),
        "http://10.0.0.1:8080"
    );
    assert_eq!(
        [1, 2, 3, 4, 19].map(worklog::backoff),
        [MIN, 5 * MIN, 30 * MIN, 360 * MIN, 360 * MIN]
    );
}

#[test]
fn a_stopped_entry_becomes_one_marked_worklog_with_a_reference() {
    let mut jira = FakeJira::new();
    let s = settings();
    jira.change(&s, entry("e1", "ABC-1", 25));
    assert_eq!(jira.methods(), ["GET", "GET", "POST"]);
    let w = jira.worklogs[0].clone();
    assert_eq!(w.issue, "ABC-1");
    assert_eq!(w.body["timeSpentSeconds"], 1_500);
    assert_eq!(w.body["started"], "2026-10-05T08:10:00.000+0000");
    assert_eq!(w.body["comment"]["type"], "doc");
    let comment = jira.comment(w.id);
    assert!(
        comment.contains(&marker("e1")) && !comment.contains("secret note"),
        "{comment}"
    );
    assert_eq!(jira.reference("e1").unwrap(), format!("{}@{ORIGIN}", w.id));
    assert!(jira.queued("e1").is_none());
    // The same entry again (stopped and updated both arrive): nothing is sent.
    let same = jira.stored("e1");
    jira.change(&s, same);
    assert_eq!(jira.requests.len(), 3);
}

#[test]
fn changes_update_the_worklog_and_another_issue_moves_it() {
    let mut jira = FakeJira::new();
    let s = Settings {
        send_note: true,
        ..settings()
    };
    jira.change(&s, entry("e1", "ABC-1", 25));
    let first = jira.ids()[0];
    assert!(jira.comment(first).contains("secret note"));
    let mut longer = jira.stored("e1");
    longer.end_at = Some(longer.start_at + 40 * MIN);
    jira.requests.clear();
    jira.change(&s, longer);
    assert_eq!(jira.methods(), ["GET", "PUT"]);
    assert_eq!(jira.worklogs[0].body["timeSpentSeconds"], 2_400);
    // Another issue (the app drops the reference with the value): the old one goes, a new one is made.
    let mut moved = jira.stored("e1");
    moved.fields.insert(
        "issue".into(),
        FieldValue {
            value: "XY-9".into(),
            label: "Other".into(),
            reference: None,
        },
    );
    jira.requests.clear();
    jira.change(&s, moved);
    assert_eq!(jira.methods(), ["GET", "DELETE", "GET", "POST"]);
    assert_eq!(jira.worklogs.len(), 1);
    assert_eq!(jira.worklogs[0].issue, "XY-9");
    assert_ne!(jira.worklogs[0].id, first);
}

#[test]
fn deleting_the_entry_or_the_link_deletes_the_worklog() {
    let mut jira = FakeJira::new();
    let s = settings();
    jira.change(&s, entry("e1", "ABC-1", 25));
    jira.change(&s, entry("e2", "ABC-2", 25));
    assert_eq!(jira.worklogs.len(), 2);
    let mut unlinked = jira.stored("e1");
    unlinked.fields.clear();
    jira.change(&s, unlinked);
    assert_eq!(jira.worklogs.len(), 1);
    assert!(jira.record("e1").is_none());
    jira.delete(&s, "e2");
    assert!(jira.worklogs.is_empty() && jira.record("e2").is_none());
    // An entry that was never sent: nothing happens.
    jira.requests.clear();
    jira.delete(&s, "e3");
    assert!(jira.requests.is_empty());
}

#[test]
fn only_stopped_long_enough_entries_made_after_switching_on_are_sent() {
    let mut jira = FakeJira::new();
    let s = settings();
    let mut running = entry("run", "ABC-1", 25);
    running.end_at = None;
    let mut short = entry("short", "ABC-1", 0);
    short.end_at = Some(short.start_at + 29_000);
    let mut old = entry("old", "ABC-1", 25);
    old.created_at = T0 - 1;
    let mut unlinked = entry("none", "ABC-1", 25);
    unlinked.fields.clear();
    let bad = entry("bad", "not an issue", 25);
    let mut org = entry("org", "ABC-1", 25);
    org.workspace_kind = "organization".into();
    for e in [running, short, old.clone(), unlinked, bad, org.clone()] {
        jira.change(&s, e);
    }
    jira.tick_after(&s, 10);
    assert!(jira.requests.is_empty(), "{:?}", jira.requests);
    // Editing an old entry does not send it either.
    old.end_at = Some(old.start_at + 50 * MIN);
    jira.change(&s, old);
    assert!(jira.worklogs.is_empty());
    // Organizations go with the wider scope.
    jira.change(
        &Settings {
            organizations: true,
            ..settings()
        },
        org,
    );
    assert_eq!(jira.worklogs.len(), 1);
}

#[test]
fn switching_off_stops_everything_and_switching_on_starts_afresh() {
    let mut jira = FakeJira::new();
    jira.fail = Some((500, None));
    jira.change(&settings(), entry("e1", "ABC-1", 25));
    assert!(jira.queued("e1").is_some());
    jira.fail = None;
    jira.requests.clear();
    let off = Settings {
        on: false,
        ..settings()
    };
    jira.tick_after(&off, 10);
    jira.change(&off, entry("e2", "ABC-1", 25));
    assert!(jira.requests.is_empty());
    assert!(jira.queued("e1").is_none() && !jira.kv.contains_key("wl/since"));
    // On again later: what existed by then stays.
    let again = Settings {
        revision: (jira.now + MIN).to_string(),
        ..settings()
    };
    jira.tick_after(&again, 10);
    jira.change(&again, jira.stored("e2"));
    assert!(jira.worklogs.is_empty());
}

#[test]
fn a_marked_worklog_is_adopted_instead_of_posting_again_also_over_pages() {
    for cloud in [true, false] {
        let mut jira = FakeJira::new();
        jira.cloud = cloud;
        jira.page = 1;
        let mut s = settings();
        s.account.deployment = if cloud { "cloud" } else { "datacenter" }.into();
        jira.add("ABC-1", "me", "something else");
        // Someone else typed the marker: not ours.
        let foreign = jira.add("ABC-1", "mallory", &marker("e1"));
        // Ours, but the marker only quoted further down.
        let quoted = jira.add("ABC-1", "me", &format!("see {}", marker("e1")));
        let mine = jira.add("ABC-1", "me", &marker("e1"));
        jira.change(&s, entry("e1", "ABC-1", 25));
        assert!(!jira.methods().contains(&"POST"), "{cloud}");
        assert_eq!(jira.record("e1").unwrap().id, mine.to_string());
        assert_eq!(
            jira.worklogs.iter().find(|w| w.id == mine).unwrap().body["timeSpentSeconds"],
            1_500
        );
        assert!(jira.comment(foreign).len() < 200 && jira.ids().contains(&quoted));
        // Deleting the entry touches only ours.
        jira.delete(&s, "e1");
        assert!(!jira.ids().contains(&mine));
        assert!(jira.ids().contains(&foreign) && jira.ids().contains(&quoted));
    }
}

#[test]
fn other_peoples_worklogs_and_other_jiras_references_are_left_alone() {
    let mut jira = FakeJira::new();
    let s = settings();
    let foreign = jira.add("ABC-1", "mallory", &marker("e1"));
    let unmarked = jira.add("ABC-1", "me", "by hand");
    // A reference (it is synced, so anyone who writes the entry could set it) to each of them.
    for id in [foreign, unmarked] {
        jira.kv.clear();
        let mut e = entry("e1", "ABC-1", 25);
        e.fields.get_mut("issue").unwrap().reference = Some(format!("{id}@{ORIGIN}"));
        jira.change(&s, e);
        jira.delete(&s, "e1");
        assert!(jira.ids().contains(&id));
    }
    assert!(!jira
        .methods()
        .iter()
        .any(|m| matches!(*m, "PUT" | "DELETE" | "POST")));
    jira.requests.clear();
    jira.kv.clear();
    let mut elsewhere = entry("e2", "ABC-1", 25);
    elsewhere.fields.get_mut("issue").unwrap().reference = Some("7@https://other.atlassian.net".into());
    jira.change(&s, elsewhere);
    jira.tick_after(&s, 10);
    assert!(jira.requests.is_empty(), "{:?}", jira.requests);
    assert_eq!(jira.reference("e2").unwrap(), "7@https://other.atlassian.net");
}

#[test]
fn a_locked_entry_is_not_sent_twice() {
    let mut jira = FakeJira::new();
    let s = settings();
    jira.locked.push("e1".into());
    let mut e = entry("e1", "ABC-1", 25);
    e.locked = true;
    jira.change(&s, e.clone());
    assert_eq!(jira.worklogs.len(), 1);
    assert!(jira.reference("e1").is_none());
    // The storage remembers it.
    jira.change(&s, e.clone());
    assert_eq!(jira.worklogs.len(), 1);
    // Even without the storage the marked worklog is found.
    jira.kv.retain(|k, _| k == "wl/since");
    jira.change(&s, e);
    assert_eq!(jira.worklogs.len(), 1);
}

#[test]
fn failures_back_off_and_are_given_up_after_twenty_attempts_with_one_notification() {
    let mut jira = FakeJira::new();
    let s = settings();
    jira.fail = Some((500, None));
    jira.change(&s, entry("e1", "ABC-1", 25));
    assert_eq!(jira.queued("e1").unwrap()["next_at"], jira.now + MIN);
    // The same event again does not use up an attempt.
    jira.change(&s, jira.stored("e1"));
    assert_eq!(jira.queued("e1").unwrap()["attempts"], 1);
    jira.requests.clear();
    jira.tick_after(&s, 0);
    assert!(jira.requests.is_empty(), "not due");
    for (attempt, wait) in [(2, 5), (3, 30), (4, 360)] {
        jira.tick_after(&s, 360);
        let item = jira.queued("e1").unwrap();
        assert_eq!(
            (
                item["attempts"].as_i64().unwrap(),
                item["next_at"].as_i64().unwrap()
            ),
            (attempt, jira.now + wait * MIN)
        );
    }
    for _ in 4..MAX_ATTEMPTS {
        jira.tick_after(&s, 360);
    }
    assert!(jira.queued("e1").is_none());
    assert_eq!(jira.notes.len(), 1, "{:?}", jira.notes);
}

#[test]
fn a_failed_change_is_sent_by_a_later_tick() {
    let mut jira = FakeJira::new();
    let s = settings();
    jira.fail = Some((502, None));
    jira.change(&s, entry("e1", "ABC-1", 25));
    jira.fail = None;
    jira.tick_after(&s, 2);
    assert_eq!(jira.worklogs.len(), 1);
    assert!(jira.queued("e1").is_none());
}

#[test]
fn too_many_requests_wait_as_asked() {
    let mut jira = FakeJira::new();
    let s = settings();
    jira.fail = Some((429, Some(600)));
    jira.change(&s, entry("e1", "ABC-1", 25));
    jira.fail = None;
    jira.requests.clear();
    jira.change(&s, entry("e2", "ABC-1", 25));
    jira.tick_after(&s, 9);
    assert!(jira.requests.is_empty());
    assert_eq!(jira.queued("e1").unwrap()["attempts"], 0);
    jira.tick_after(&s, 2);
    assert_eq!(jira.worklogs.len(), 2);
}

#[test]
fn a_refused_sign_in_pauses_until_the_settings_change() {
    for status in [401, 403] {
        let mut jira = FakeJira::new();
        let s = settings();
        jira.fail = Some((status, None));
        jira.change(&s, entry("e1", "ABC-1", 25));
        jira.requests.clear();
        jira.change(&s, entry("e2", "ABC-1", 25));
        jira.tick_after(&s, 600);
        assert!(jira.requests.is_empty());
        assert_eq!(jira.notes.len(), 1);
        jira.fail = None;
        let changed = Settings {
            revision: (jira.now).to_string(),
            ..settings()
        };
        jira.tick_after(&changed, 1);
        assert_eq!(jira.worklogs.len(), 2, "{status}");
    }
}

#[test]
fn one_call_makes_at_most_ten_requests() {
    let mut jira = FakeJira::new();
    let s = settings();
    jira.fail = Some((500, None));
    for i in 0..12 {
        jira.change(&s, entry(&format!("e{i:02}"), "ABC-1", 25));
    }
    jira.fail = None;
    jira.requests.clear();
    jira.tick_after(&s, 5);
    assert_eq!(jira.requests.len(), MAX_REQUESTS as usize);
    for _ in 0..5 {
        jira.tick_after(&s, 5);
    }
    assert_eq!(jira.worklogs.len(), 12);
}

#[test]
fn a_tick_removes_twins_but_the_lowest() {
    let mut jira = FakeJira::new();
    let s = settings();
    jira.change(&s, entry("e1", "ABC-1", 25));
    let first = jira.ids()[0];
    // Another device posted too; a stranger copied the marker.
    jira.add("ABC-1", "me", &marker("e1"));
    let foreign = jira.add("ABC-1", "mallory", &marker("e1"));
    jira.tick_after(&s, 5);
    assert_eq!(jira.ids(), [first, foreign]);
    assert!(!jira.kv.keys().any(|k| k.starts_with("check/")));
}

#[test]
fn references_from_other_devices_are_learned_and_the_storage_is_pruned() {
    let mut jira = FakeJira::new();
    let s = settings();
    let id = jira.add("ABC-1", "me", &marker("e1"));
    let mut synced = entry("e1", "ABC-1", 25);
    synced.fields.get_mut("issue").unwrap().reference = Some(format!("{id}@{ORIGIN}"));
    jira.entries.push(synced);
    jira.tick_after(&s, 5);
    assert_eq!(jira.record("e1").unwrap().id, id.to_string());
    assert!(jira.requests.is_empty());
    jira.delete(&s, "e1");
    assert!(jira.worklogs.is_empty());
    for i in 0..worklog::MAX_RECORDS + 50 {
        jira.kv.insert(format!("log/{i:06}"), "{}".into());
    }
    jira.tick_after(&s, 5);
    let left = jira.kv.keys().filter(|k| k.starts_with("log/")).count();
    assert_eq!(left, worklog::MAX_RECORDS);
    assert!(!jira.kv.contains_key("log/000000"));
}

#[test]
fn records_are_pruned_by_age_and_the_newest_stay() {
    let mut jira = FakeJira::new();
    let s = settings();
    let day = 1_440 * MIN;
    let record =
        |start: i64| json!({ "issue": "ABC-1", "id": "1", "origin": ORIGIN, "start": start }).to_string();
    // Key order (creation) says nothing about the entry's age.
    jira.kv.insert("log/a-new".into(), record(jira.now - day));
    jira.kv.insert(
        "log/z-old".into(),
        record(jira.now - (worklog::KEEP_RECORD_DAYS + 1) * day),
    );
    jira.tick_after(&s, 5);
    assert!(jira.record("a-new").is_some() && jira.record("z-old").is_none());
    // Over the cap the oldest starts go, whatever their keys are.
    for i in 0..worklog::MAX_RECORDS {
        let start = jira.now - 2 * day - i as i64;
        jira.kv.insert(format!("log/m{i:06}"), record(start));
    }
    jira.tick_after(&s, 5);
    assert!(jira.record("a-new").is_some());
    assert!(jira
        .record(&format!("m{:06}", worklog::MAX_RECORDS - 1))
        .is_none());
}

#[test]
fn events_only_queue_and_the_tick_sends() {
    let mut jira = FakeJira::new();
    let s = settings();
    jira.event(&s, entry("e1", "ABC-1", 25));
    assert!(jira.requests.is_empty() && jira.queued("e1").is_some());
    jira.tick_after(&s, 0);
    assert_eq!(jira.worklogs.len(), 1);
    jira.lose_delete("e1");
    jira.requests.clear();
    worklog::deleted(&mut jira, &s, "e1").unwrap();
    assert!(jira.requests.is_empty());
    jira.tick_after(&s, 0);
    assert!(jira.worklogs.is_empty());
}

#[test]
fn a_lost_deletion_is_found_but_an_unreadable_entry_is_not_taken_for_deleted() {
    let mut jira = FakeJira::new();
    let s = settings();
    for id in ["gone", "hidden", "before", "unmarked"] {
        jira.change(&s, entry(id, "ABC-1", 25));
    }
    let of = |jira: &FakeJira, e: &str| jira.record(e).unwrap().id.parse::<u64>().unwrap();
    let (gone, hidden, before, unmarked) = (
        of(&jira, "gone"),
        of(&jira, "hidden"),
        of(&jira, "before"),
        of(&jira, "unmarked"),
    );
    jira.lose_delete("gone");
    // Signed out, consent withdrawn, another range: not readable, no tombstone.
    jira.entries.retain(|e| e.id != "hidden");
    // Deleted before the worklogs were switched on again.
    jira.lose_delete("before");
    jira.deleted.last_mut().unwrap().deleted_at = T0 - 1;
    // The worklog is no longer the add-on's to remove.
    jira.worklogs.iter_mut().find(|w| w.id == unmarked).unwrap().body["comment"] = json!("edited by hand");
    jira.lose_delete("unmarked");
    jira.tick_after(&s, 5);
    jira.tick_after(&s, 5);
    assert_eq!(jira.ids(), [hidden, before, unmarked]);
    assert!(!jira.ids().contains(&gone));
    assert!(jira.record("hidden").is_some() && jira.record("gone").is_none());
}

#[test]
fn a_cut_off_call_has_already_counted_and_put_off_the_change() {
    let mut jira = FakeJira::new();
    let s = settings();
    jira.event(&s, entry("e1", "ABC-1", 25));
    jira.cut_off = true;
    let cut = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| worklog::tick(&mut jira, &s)));
    assert!(cut.is_err());
    let item = jira.queued("e1").unwrap();
    assert_eq!(item["attempts"], 1);
    assert!(item["next_at"].as_i64().unwrap() > jira.now);
}

#[test]
fn a_list_longer_than_one_call_is_read_on_and_does_not_hold_up_the_others() {
    let mut jira = FakeJira::new();
    let s = settings();
    jira.page = 1;
    for _ in 0..3 * MAX_REQUESTS {
        jira.add("BIG-1", "mallory", "x");
    }
    jira.event(&s, entry("e1", "BIG-1", 25));
    jira.event(&s, entry("e2", "ABC-1", 25));
    for _ in 0..12 {
        jira.requests.clear();
        jira.tick_after(&s, 5);
        assert!(jira.requests.len() <= MAX_REQUESTS as usize);
    }
    assert!(jira.record("e1").is_some() && jira.record("e2").is_some());
    assert!(jira.queued("e1").is_none());
    assert!(!jira.kv.keys().any(|k| k.starts_with("scan/")));
}

#[test]
fn a_replaced_change_remembers_where_the_cut_off_one_may_be() {
    let mut jira = FakeJira::new();
    let s = settings();
    jira.event(&s, entry("e1", "ABC-1", 25));
    jira.cut_off = true;
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| worklog::tick(&mut jira, &s)));
    // Jira took it although the add-on never heard.
    let orphan = jira.add("ABC-1", "me", &marker("e1"));
    jira.event(&s, entry("e1", "XY-2", 25));
    jira.tick_after(&s, 5);
    assert!(!jira.ids().contains(&orphan));
    assert_eq!(jira.worklogs.len(), 1);
    assert_eq!(jira.worklogs[0].issue, "XY-2");
}

#[test]
fn an_old_entry_whose_worklog_is_gone_is_not_sent_again_but_a_moved_one_is() {
    let mut jira = FakeJira::new();
    let s = settings();
    let mut old = entry("old", "ABC-1", 25);
    old.created_at = T0 - 1;
    old.fields.get_mut("issue").unwrap().reference = Some(format!("999@{ORIGIN}"));
    jira.change(&s, old.clone());
    jira.tick_after(&s, 400);
    assert!(jira.worklogs.is_empty() && jira.queued("old").is_none());
    // One that still exists and moves to another issue is made there, also after a failed first try.
    let there = jira.add("ABC-1", "me", &marker("old2"));
    let mut moving = old;
    moving.id = "old2".into();
    moving.fields.get_mut("issue").unwrap().reference = Some(format!("{there}@{ORIGIN}"));
    jira.change(&s, moving.clone());
    moving.fields.insert(
        "issue".into(),
        FieldValue {
            value: "XY-9".into(),
            label: "Other".into(),
            reference: None,
        },
    );
    jira.event(&s, moving);
    jira.cut_off = true;
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| worklog::tick(&mut jira, &s)));
    jira.tick_after(&s, 5);
    assert_eq!(jira.worklogs.len(), 1);
    assert_eq!(jira.worklogs[0].issue, "XY-9");
}

#[test]
fn switching_on_again_starts_afresh_although_nothing_ran_in_between() {
    let mut jira = FakeJira::new();
    let s = settings();
    jira.tick_after(&s, 5);
    // Off and on again with no event or tick; an entry was made in between.
    let between = entry("between", "ABC-1", 25);
    let again = Settings {
        activated: between.created_at + MIN,
        ..settings()
    };
    jira.change(&again, between);
    assert!(jira.worklogs.is_empty());
    let mut after = entry("after", "ABC-1", 25);
    after.created_at = again.activated + MIN;
    jira.change(&again, after);
    assert_eq!(jira.worklogs.len(), 1);
}

#[test]
fn deleting_an_entry_whose_post_was_cut_off_still_removes_the_worklog() {
    let mut jira = FakeJira::new();
    let s = settings();
    jira.fail = Some((500, None));
    jira.change(&s, entry("e1", "ABC-1", 25));
    // The worklog exists although nothing was recorded.
    jira.fail = None;
    jira.add("ABC-1", "me", &marker("e1"));
    jira.delete(&s, "e1");
    assert!(jira.worklogs.is_empty() && jira.queued("e1").is_none());
}

#[test]
fn a_waiting_delete_leaves_an_entry_that_came_back_alone() {
    // Once with the delete due, once while it backs off.
    for backing_off in [false, true] {
        let mut jira = FakeJira::new();
        let s = settings();
        jira.change(&s, entry("e1", "ABC-1", 25));
        let first = jira.ids()[0];
        // An old entry: only its record lets it be sent.
        jira.entries[0].created_at = T0 - 1;
        let e = jira.stored("e1");
        jira.lose_delete("e1");
        worklog::deleted(&mut jira, &s, "e1").unwrap();
        if backing_off {
            jira.fail = Some((500, None));
            jira.tick_after(&s, 0);
            jira.fail = None;
            assert_eq!(jira.queued("e1").unwrap()["attempts"], 1);
        }
        jira.revive(e);
        jira.tick_after(&s, 10);
        assert_eq!(jira.ids(), [first], "{backing_off}");
        assert!(jira.queued("e1").is_none() && jira.record("e1").is_some());
    }
}

#[test]
fn a_delete_waits_while_the_entry_cannot_be_told_about() {
    let mut jira = FakeJira::new();
    let s = settings();
    jira.change(&s, entry("e1", "ABC-1", 25));
    // No tombstone and not readable.
    jira.entries.clear();
    worklog::deleted(&mut jira, &s, "e1").unwrap();
    for _ in 0..MAX_ATTEMPTS + 5 {
        jira.tick_after(&s, 400);
    }
    assert_eq!(jira.worklogs.len(), 1);
    assert_eq!(jira.queued("e1").unwrap()["attempts"], 0);
    jira.lose_delete("e1");
    jira.tick_after(&s, 400);
    assert!(jira.worklogs.is_empty());
}

#[test]
fn an_entry_revived_after_its_worklog_was_deleted_is_sent_again() {
    let mut jira = FakeJira::new();
    let s = settings();
    jira.change(&s, entry("e1", "ABC-1", 25));
    jira.entries[0].created_at = T0 - 1;
    let e = jira.stored("e1");
    jira.delete(&s, "e1");
    assert!(jira.worklogs.is_empty());
    jira.revive(e);
    jira.tick_after(&s, 5);
    jira.tick_after(&s, 5);
    assert_eq!(jira.worklogs.len(), 1);
    assert!(!jira.kv.keys().any(|k| k.starts_with("gone/")));
}

#[test]
fn after_lost_events_recent_records_are_compared_with_their_entries() {
    let mut jira = FakeJira::new();
    let s = settings();
    for id in ["long", "unlinked", "same"] {
        jira.change(&s, entry(id, "ABC-1", 25));
    }
    for e in &mut jira.entries {
        match e.id.as_str() {
            "long" => e.end_at = Some(e.start_at + 40 * MIN),
            "unlinked" => e.fields.clear(),
            _ => {}
        }
    }
    jira.requests.clear();
    jira.tick_after(&s, 5);
    assert!(
        jira.methods().iter().all(|m| *m == "GET"),
        "nothing was reported lost"
    );
    worklog::events_lost(&mut jira).unwrap();
    jira.tick_after(&s, 5);
    assert_eq!(jira.worklogs.len(), 2);
    assert!(jira.worklogs.iter().any(|w| w.body["timeSpentSeconds"] == 2_400));
    assert!(jira.record("unlinked").is_none());
    assert!(!jira.kv.contains_key("wl/recheck"));
}

#[test]
fn the_comparison_after_lost_events_is_bounded_per_tick() {
    let mut jira = FakeJira::new();
    let s = settings();
    jira.tick_after(&s, 5);
    for i in 0..worklog::RECHECK_STEP + 1 {
        let record = json!({ "issue": "ABC-1", "id": "1", "origin": ORIGIN, "start": jira.now });
        jira.kv.insert(format!("log/e{i:04}"), record.to_string());
    }
    worklog::events_lost(&mut jira).unwrap();
    jira.tick_after(&s, 5);
    assert_eq!(jira.kv["wl/recheck"], "log/e0001");
    jira.tick_after(&s, 5);
    assert!(!jira.kv.contains_key("wl/recheck"));
}

#[test]
fn a_merge_keeps_the_time_in_a_worklog() {
    // The delete of the merged-in entry still waiting, done already, or its entry never sent.
    for (sent, ticked) in [(true, false), (true, true), (false, false)] {
        let mut jira = FakeJira::new();
        let s = settings();
        let mut first = entry("first", "ABC-1", 25);
        first.created_at = T0 - 1;
        first.fields.clear();
        jira.change(&s, first.clone());
        let mut second = entry("second", "ABC-1", 25);
        second.start_at += 30 * MIN;
        second.end_at = Some(second.start_at + 25 * MIN);
        jira.event(&s, second.clone());
        if sent {
            jira.tick_after(&s, 0);
        }
        // The app: the other entry goes, the earliest takes its issue and its time.
        jira.lose_delete("second");
        worklog::deleted(&mut jira, &s, "second").unwrap();
        if ticked {
            jira.tick_after(&s, 0);
        }
        first.fields = second.fields.clone();
        first.end_at = second.end_at;
        jira.change(&s, first);
        jira.tick_after(&s, 5);
        assert_eq!(jira.worklogs.len(), 1, "{sent} {ticked}");
        assert!(jira.comment(jira.ids()[0]).contains(&marker("first")));
        assert_eq!(jira.worklogs[0].body["timeSpentSeconds"], 3_300);
    }
}
