//! Time entries as Jira worklogs.
//!
//! A stopped entry with an issue becomes one worklog, marked `[zeima:<entry id>]` in its comment. What was sent is
//! remembered in storage (`log/<entry id>`) and, as `<worklog id>@<origin>`, in the entry field's reference. Events
//! only put work into `queue/<entry id>`; the tick, which the app runs soon after them, does it and keeps it there
//! until it succeeds. The tick also asks the app which of the entries it has records of were deleted, so a lost event
//! does not leave a worklog behind. A delete looks the entry up first: one that is live again (revived by sync) keeps
//! its worklog, and one that cannot be told about waits. `gone/<entry id>` remembers what deleted entries had, for
//! revivals and for the entry a merge folds them into.
//!
//! Two rules keep other people's data safe: a worklog is only changed or deleted after Jira showed that the signed-in
//! user wrote it and that it carries the entry's marker, and a reference to another Jira is never touched. A worklog
//! is only created after looking for a marked one, so a lost reference or a second device does not double it.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use zeima_addon_sdk::{DeletedEntry, Entry, FieldValue, Range};

use crate::search::{self, Account, Deployment, FIELD};

/// Shorter entries are not sent.
pub const MIN_ENTRY_MS: i64 = 30_000;
/// Requests of one call, and how long it may keep starting new ones (the app stops a call after 10 s).
pub const MAX_REQUESTS: u32 = 10;
const BUDGET_MS: i64 = 6_000;
/// Attempts before a change is given up.
pub const MAX_ATTEMPTS: u32 = 20;
/// Waiting changes and remembered worklogs kept (the app limits the storage to 5 MB).
pub const MAX_QUEUE: usize = 500;
pub const MAX_RECORDS: usize = 5_000;
/// A worklog is remembered this long after its entry's start (and at most [`MAX_RECORDS`], the newest); deleting an
/// older entry leaves its worklog in Jira.
pub const KEEP_RECORD_DAYS: i64 = 365;
/// Ids asked about at once.
const DELETED_STEP: usize = 1_000;
/// Keys removed per call while pruning.
const PRUNE_STEP: usize = 200;
const MINUTE: i64 = 60_000;
const DAY: i64 = 86_400_000;
/// A tick looks this far back for references other devices set.
const IMPORT_DAYS: i64 = 30;
/// A new worklog is checked for twins after this long.
const CHECK_AFTER_MS: i64 = MINUTE;
const PAGE: usize = 1_000;
const MAX_NOTE_CHARS: usize = 20_000;

const SINCE: &str = "wl/since";
const PAUSED: &str = "wl/paused";
const HOLD: &str = "wl/hold";
const ME: &str = "wl/me";
const QUEUE: &str = "queue/";
const LOG: &str = "log/";
const CHECK: &str = "check/";
/// How far a long worklog list was read (`scan/<entry id>/<issue>`).
const SCAN: &str = "scan/";
const PRUNED: &str = "wl/pruned";
const GONE: &str = "gone/";
/// Where the comparison after lost events goes on: the last record key looked at (empty: from the newest).
const RECHECK: &str = "wl/recheck";
/// Records compared per tick.
pub const RECHECK_STEP: usize = 100;
/// How long a change waits whose entry cannot be told about.
const UNKNOWN_WAIT: i64 = 30 * MINUTE;

/// The answer to a request.
#[derive(Debug, Clone, Default)]
pub struct Response {
    pub status: u16,
    pub body: String,
    /// `Retry-After` in seconds.
    pub retry_after: Option<u64>,
}

/// What sending worklogs needs from the app, besides the search's.
pub trait WorklogEnv: search::Env {
    fn send(
        &mut self,
        method: &str,
        url: &str,
        authorization: &str,
        body: Option<&str>,
    ) -> Result<Response, String>;
    /// Unix ms.
    fn now(&mut self) -> Result<i64, String>;
    fn kv_get(&mut self, key: &str) -> Result<Option<String>, String>;
    /// `None` deletes.
    fn kv_set(&mut self, key: &str, value: Option<&str>) -> Result<(), String>;
    /// Sorted.
    fn kv_keys(&mut self, prefix: &str) -> Result<Vec<String>, String>;
    /// The entries the app gives: the person's own, an organization's only with their consent.
    fn entries(&mut self, range: Range) -> Result<Vec<Entry>, String>;
    /// Those of these entries that exist and can be read now, wherever in time they are.
    fn entries_by_id(&mut self, ids: &[String]) -> Result<Vec<Entry>, String>;
    /// Of these entries, those the app knows to be deleted.
    fn deleted_entries(&mut self, ids: &[String]) -> Result<Vec<DeletedEntry>, String>;
    /// Writes the `issue` field of an entry. Fails on locked entries.
    fn set_field(&mut self, entry_id: &str, value: FieldValue) -> Result<(), String>;
    fn notify(&mut self, body: &str);
}

/// The settings that matter here.
#[derive(Debug, Clone, Default)]
pub struct Settings {
    pub account: search::Settings,
    pub on: bool,
    /// Entries of organizations too (the app still decides which it hands over).
    pub organizations: bool,
    pub send_note: bool,
    /// Changes with the settings, the token and the consents.
    pub revision: String,
    /// When the add-on or the worklogs were last switched on (unix ms; 0: not known).
    pub activated: i64,
}

/// A worklog this add-on made (or found) for an entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub issue: String,
    pub id: String,
    pub origin: String,
    /// Of what was last sent.
    #[serde(default)]
    pub hash: Option<u64>,
    /// The worklog lost its marker or is someone else's: left alone.
    #[serde(default)]
    pub detached: bool,
    /// The entry's start: how old the record is.
    #[serde(default)]
    pub start: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Upsert,
    Delete,
}

/// A change waiting to reach Jira.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Item {
    pub op: Op,
    pub attempts: u32,
    pub next_at: i64,
    /// Where to find the entry again.
    #[serde(default)]
    pub start: i64,
    #[serde(default)]
    pub end: i64,
    /// The issue a worklog may already be in.
    #[serde(default)]
    pub issue: Option<String>,
    /// Of the change, so that the same event twice is one change.
    #[serde(default)]
    pub hash: u64,
    /// Requests may have reached Jira, even if nothing was recorded (a call can be cut off).
    #[serde(default)]
    pub tried: bool,
    /// Issues (with the entry's start then) that earlier, replaced changes may have left an unrecorded worklog in.
    #[serde(default)]
    pub maybe: Vec<(String, i64)>,
    /// A worklog is owed whatever the entry's age: it was deleted to move it to another issue, or stands for time
    /// that had one.
    #[serde(default)]
    pub repost: bool,
    /// A delete because the entry was deleted (not because its link went).
    #[serde(default)]
    pub gone: bool,
}

/// What a deleted entry had in Jira, or waiting to get there.
#[derive(Debug, Serialize, Deserialize)]
struct Gone {
    issue: String,
    start: i64,
}

/// A partly (or completely, `done`) read worklog list.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Scan {
    origin: String,
    after: i64,
    since: i64,
    at: usize,
    found: Vec<String>,
    done: bool,
}

/// Why a change did not get through.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Fail {
    /// 401 or 403.
    Auth(u16),
    /// 429: not before this many seconds.
    Throttled(u64),
    /// Try again later.
    Retry(String),
    /// No requests left in this call.
    Budget,
    /// The entry cannot be told about now: nothing is done and no attempt counted.
    Later,
}

/// One call's requests.
struct Session {
    account: Account,
    origin: String,
    started: i64,
    requests: u32,
}

impl Session {
    /// Whether this call may start another request.
    fn has_budget(&self, now: i64) -> bool {
        self.requests < MAX_REQUESTS && now - self.started < BUDGET_MS
    }

    fn request(
        &mut self,
        env: &mut impl WorklogEnv,
        method: &str,
        path: &str,
        body: Option<&str>,
    ) -> Result<Response, Fail> {
        let now = env.now().map_err(Fail::Retry)?;
        if !self.has_budget(now) {
            return Err(Fail::Budget);
        }
        self.requests += 1;
        let url = format!("{}{path}", self.account.api());
        let response = env
            .send(method, &url, &self.account.authorization, body)
            .map_err(Fail::Retry)?;
        match response.status {
            401 | 403 => Err(Fail::Auth(response.status)),
            429 => Err(Fail::Throttled(response.retry_after.unwrap_or(60))),
            _ => Ok(response),
        }
    }

    /// A 2xx answer as JSON.
    fn json(&mut self, env: &mut impl WorklogEnv, path: &str) -> Result<Option<Value>, Fail> {
        let response = self.request(env, "GET", path, None)?;
        match response.status {
            200..=299 => serde_json::from_str(&response.body)
                .map(Some)
                .map_err(|_| Fail::Retry("unexpected answer".into())),
            404 => Ok(None),
            status => Err(Fail::Retry(format!("status {status}"))),
        }
    }

    /// The signed-in user as worklog authors name them: `accountId` on Cloud, `key` or `name` on Data Center.
    fn me(&mut self, env: &mut impl WorklogEnv, revision: &str) -> Result<Vec<(String, String)>, Fail> {
        let scope = format!("{revision} {}", self.account.scope);
        let cached = load::<(String, Vec<(String, String)>)>(env, ME).filter(|(s, _)| *s == scope);
        if let Some((_, who)) = cached {
            return Ok(who);
        }
        let body = self
            .json(env, "/myself")?
            .ok_or_else(|| Fail::Retry("no /myself".into()))?;
        let names: &[&str] = match self.account.kind {
            Deployment::Cloud => &["accountId"],
            Deployment::DataCenter => &["key", "name"],
        };
        let who: Vec<(String, String)> = names
            .iter()
            .filter_map(|n| Some((n.to_string(), body.get(*n)?.as_str()?.to_string())))
            .filter(|(_, v)| !v.is_empty())
            .collect();
        if who.is_empty() {
            return Err(Fail::Retry("unexpected answer".into()));
        }
        save(env, ME, &(scope, who.clone()));
        Ok(who)
    }

    /// Whether the signed-in user wrote the worklog and it carries the entry's marker.
    fn is_ours(&self, worklog: &Value, me: &[(String, String)], entry_id: &str) -> bool {
        let author = worklog.get("author");
        // The first of my names the author is given with decides.
        let mine = me
            .iter()
            .find_map(|(name, mine)| {
                let theirs = author?.get(name)?.as_str()?;
                Some(theirs == mine)
            })
            .unwrap_or(false);
        mine && comment_text(worklog.get("comment"))
            .trim_start()
            .starts_with(&marker(entry_id))
    }

    /// Ids of the user's worklogs on `issue` that carry the entry's marker, lowest first. `start`: the entry's.
    fn marked(
        &mut self,
        env: &mut impl WorklogEnv,
        revision: &str,
        issue: &str,
        entry_id: &str,
        start: i64,
    ) -> Result<Vec<String>, Fail> {
        let me = self.me(env, revision)?;
        let after = (start - DAY).max(0);
        let key = format!("{SCAN}{entry_id}/{issue}");
        let now = env.now().map_err(Fail::Retry)?;
        // A list longer than one call's requests is read on by the next call.
        let mut scan = load::<Scan>(env, &key)
            .filter(|s| s.origin == self.origin && s.after == after && now - s.since < DAY)
            .unwrap_or_else(|| Scan {
                origin: self.origin.clone(),
                after,
                since: now,
                ..Scan::default()
            });
        while !scan.done {
            let path = format!(
                "/issue/{}/worklog?startAt={}&maxResults={PAGE}&startedAfter={after}",
                search::encode(issue),
                scan.at
            );
            let body = self
                .json(env, &path)?
                .ok_or_else(|| Fail::Retry(format!("issue {issue} not found")))?;
            let list = body
                .get("worklogs")
                .and_then(Value::as_array)
                .ok_or_else(|| Fail::Retry("unexpected answer".into()))?;
            scan.found.extend(
                list.iter()
                    .filter(|w| self.is_ours(w, &me, entry_id))
                    .filter_map(|w| Some(w.get("id")?.as_str()?.to_string()))
                    .filter(|id| is_worklog_id(id)),
            );
            scan.at += list.len();
            let total = body.get("total").and_then(Value::as_u64).unwrap_or(0);
            scan.done = list.is_empty() || scan.at as u64 >= total;
            save(env, &key, &scan);
        }
        let mut found = scan.found;
        found.sort_by_key(|id| (id.len(), id.clone()));
        found.dedup();
        Ok(found)
    }

    /// Deletes marked worklogs, taking each off the remembered list so that a later call goes on with the rest.
    fn delete_marked(
        &mut self,
        env: &mut impl WorklogEnv,
        issue: &str,
        entry_id: &str,
        ids: &[String],
    ) -> Result<(), Fail> {
        let key = format!("{SCAN}{entry_id}/{issue}");
        for id in ids {
            self.delete(env, issue, id)?;
            if let Some(mut scan) = load::<Scan>(env, &key) {
                scan.found.retain(|f| f != id);
                save(env, &key, &scan);
            }
        }
        Ok(())
    }

    /// What Jira holds under the record: ours, gone, or not ours to touch.
    fn state(
        &mut self,
        env: &mut impl WorklogEnv,
        revision: &str,
        record: &Record,
        entry_id: &str,
    ) -> Result<Remote, Fail> {
        let me = self.me(env, revision)?;
        Ok(match self.json(env, &worklog_path(&record.issue, &record.id))? {
            None => Remote::Gone,
            Some(w) if self.is_ours(&w, &me, entry_id) => Remote::Ours,
            Some(_) => Remote::Foreign,
        })
    }

    fn delete(&mut self, env: &mut impl WorklogEnv, issue: &str, id: &str) -> Result<(), Fail> {
        let path = format!("{}?adjustEstimate=auto", worklog_path(issue, id));
        match self.request(env, "DELETE", &path, None)?.status {
            200..=299 | 404 => Ok(()),
            status => Err(Fail::Retry(format!("status {status}"))),
        }
    }

    /// Deletes the record's worklog if it is the user's and marked. `false`: it is left alone.
    fn remove(
        &mut self,
        env: &mut impl WorklogEnv,
        revision: &str,
        record: &Record,
        entry_id: &str,
    ) -> Result<bool, Fail> {
        if record.detached {
            return Ok(false);
        }
        Ok(match self.state(env, revision, record, entry_id)? {
            Remote::Ours => {
                self.delete(env, &record.issue, &record.id)?;
                true
            }
            Remote::Gone => true,
            Remote::Foreign => false,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Remote {
    Ours,
    Gone,
    Foreign,
}

fn worklog_path(issue: &str, id: &str) -> String {
    format!("/issue/{}/worklog/{}", search::encode(issue), search::encode(id))
}

fn is_worklog_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.bytes().all(|b| b.is_ascii_digit())
}

pub fn marker(entry_id: &str) -> String {
    format!("[zeima:{entry_id}]")
}

/// The text of a comment: a string (Data Center) or an Atlassian Document (Cloud).
fn comment_text(comment: Option<&Value>) -> String {
    fn walk(node: &Value, out: &mut String) {
        if let Some(text) = node.get("text").and_then(Value::as_str) {
            out.push_str(text);
        }
        for child in node
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            walk(child, out);
        }
    }
    match comment {
        Some(Value::String(text)) => text.clone(),
        Some(document) => {
            let mut out = String::new();
            walk(document, &mut out);
            out
        }
        None => String::new(),
    }
}

/// Seconds to book: to the nearest minute, at least one.
pub fn seconds(duration_ms: i64) -> i64 {
    let secs = duration_ms / 1000;
    ((secs + 30) / 60 * 60).max(60)
}

/// `2021-01-17T12:34:00.000+0000`.
pub fn started(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|d| d.format("%Y-%m-%dT%H:%M:%S%.3f+0000").to_string())
        .unwrap_or_default()
}

/// The request body of an entry's worklog.
fn payload(settings: &Settings, kind: Deployment, entry: &Entry, end: i64) -> String {
    let mut lines = vec![marker(&entry.id)];
    let note = entry.note.trim();
    if settings.send_note && !note.is_empty() {
        let note: String = note.chars().take(MAX_NOTE_CHARS).collect();
        lines.extend(note.lines().map(str::to_string));
    }
    let comment = match kind {
        Deployment::DataCenter => Value::String(lines.join("\n")),
        Deployment::Cloud => {
            let paragraphs: Vec<Value> = lines
                .iter()
                .map(|line| match line.as_str() {
                    "" => json!({ "type": "paragraph" }),
                    line => json!({ "type": "paragraph", "content": [{ "type": "text", "text": line }] }),
                })
                .collect();
            json!({ "type": "doc", "version": 1, "content": paragraphs })
        }
    };
    json!({
        "started": started(entry.start_at),
        "timeSpentSeconds": seconds(end - entry.start_at),
        "comment": comment,
    })
    .to_string()
}

/// FNV-1a: tells changes apart without keeping the text.
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// `scheme://host[:port]` of the address, lower case, default port left out.
pub fn origin(base: &str) -> Option<String> {
    let (scheme, rest) = base.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let host = rest.split('/').next()?.to_ascii_lowercase();
    let default = if scheme == "https" { ":443" } else { ":80" };
    let host = host.strip_suffix(default).unwrap_or(&host);
    (!host.is_empty()).then(|| format!("{scheme}://{host}"))
}

/// A reference `<worklog id>@<origin>`.
fn parse_reference(reference: &str) -> Option<(&str, &str)> {
    reference.split_once('@')
}

fn load<T: serde::de::DeserializeOwned>(env: &mut impl WorklogEnv, key: &str) -> Option<T> {
    serde_json::from_str(&env.kv_get(key).ok().flatten()?).ok()
}

fn save<T: Serialize>(env: &mut impl WorklogEnv, key: &str, value: &T) {
    if let Ok(text) = serde_json::to_string(value) {
        // A full storage must not stop the work: the marker in Jira is found again.
        let _ = env.kv_set(key, Some(&text));
    }
}

fn forget(env: &mut impl WorklogEnv, key: &str) {
    let _ = env.kv_set(key, None);
}

/// Forgets how far the lists of an entry's issues were read: what was read may no longer hold.
fn forget_scans(env: &mut impl WorklogEnv, entry_id: &str) {
    for key in env.kv_keys(&format!("{SCAN}{entry_id}/")).unwrap_or_default() {
        forget(env, &key);
    }
}

/// Worklogs were switched off: nothing waits any more, and a later switch-on starts afresh.
fn switch_off(env: &mut impl WorklogEnv) -> Result<(), String> {
    if env.kv_get(SINCE)?.is_none() {
        return Ok(());
    }
    for prefix in [QUEUE, CHECK, SCAN, GONE] {
        for key in env.kv_keys(prefix)? {
            env.kv_set(&key, None)?;
        }
    }
    for key in [PAUSED, HOLD, ME, RECHECK, SINCE] {
        env.kv_set(key, None)?;
    }
    Ok(())
}

/// When worklogs were switched on, as the app says; without that, the revision (the time of that change) first seen
/// with them on. Switched on again since (even if nothing ran in between): everything starts afresh.
fn since(env: &mut impl WorklogEnv, settings: &Settings) -> Result<i64, String> {
    if let Some(since) = env.kv_get(SINCE)?.and_then(|t| t.parse::<i64>().ok()) {
        if since >= settings.activated {
            return Ok(since);
        }
        switch_off(env)?;
    }
    let since = match settings.revision.parse() {
        _ if settings.activated > 0 => settings.activated,
        Ok(revision) => revision,
        Err(_) => env.now()?,
    };
    env.kv_set(SINCE, Some(&since.to_string()))?;
    Ok(since)
}

fn issue_of(entry: &Entry) -> Option<String> {
    search::issue_key(&entry.fields.get(FIELD)?.value)
}

/// What an entry as it is now asks for; `None`: nothing.
fn wanted(env: &mut impl WorklogEnv, settings: &Settings, entry: &Entry) -> Result<Option<Item>, String> {
    if entry.workspace_kind == "organization" && !settings.organizations {
        return Ok(None);
    }
    let since = since(env, settings)?;
    let record: Option<Record> = load(env, &format!("{LOG}{}", entry.id));
    let queued: Option<Item> = load(env, &format!("{QUEUE}{}", entry.id));
    let known = record.is_some() || queued.as_ref().is_some_and(may_be_in_jira);
    let delete = |issue: Option<String>| Item {
        op: Op::Delete,
        attempts: 0,
        next_at: 0,
        start: entry.start_at,
        end: entry.end_at.unwrap_or(entry.start_at),
        issue,
        hash: 0,
        tried: false,
        maybe: Vec::new(),
        repost: false,
        gone: false,
    };
    let earlier = queued.and_then(|q| q.issue);
    let Some(issue) = issue_of(entry) else {
        // The link was removed.
        if !known {
            forget(env, &format!("{QUEUE}{}", entry.id));
        }
        return Ok(known.then(|| delete(earlier)));
    };
    // Running: sent when it stops.
    let Some(end) = entry.end_at else {
        return Ok(None);
    };
    if end - entry.start_at < MIN_ENTRY_MS {
        return Ok(known.then(|| delete(earlier)));
    }
    let reference = entry.fields.get(FIELD).and_then(|f| f.reference.as_deref());
    let mut repost = false;
    if record.is_none() && reference.is_none() && entry.created_at < since {
        // Time of an entry that had (or was getting) a worklog, folded into this one by a merge.
        if !took_over(env, &issue, entry.start_at, end)? {
            return Ok(None);
        }
        repost = true;
    }
    let change = format!(
        "{issue}|{}|{end}|{}|{}",
        entry.start_at,
        if settings.send_note {
            entry.note.as_str()
        } else {
            ""
        },
        reference.unwrap_or_default(),
    );
    Ok(Some(Item {
        op: Op::Upsert,
        attempts: 0,
        next_at: 0,
        start: entry.start_at,
        end,
        issue: Some(issue),
        hash: hash(&change),
        tried: false,
        maybe: Vec::new(),
        repost,
        gone: false,
    }))
}

/// Whether a deleted entry that had `issue` (or was getting it) started within `start..end`.
fn took_over(env: &mut impl WorklogEnv, issue: &str, start: i64, end: i64) -> Result<bool, String> {
    let covers = |other: &str, at: i64| other == issue && at >= start && at < end;
    for key in env.kv_keys(GONE)? {
        if load::<Gone>(env, &key).is_some_and(|g| covers(&g.issue, g.start)) {
            return Ok(true);
        }
    }
    // Deletes still waiting.
    for key in env.kv_keys(QUEUE)? {
        if !load::<Item>(env, &key).is_some_and(|i| i.gone) {
            continue;
        }
        let record = load::<Record>(env, &format!("{LOG}{}", &key[QUEUE.len()..]));
        if record.is_some_and(|r| covers(&r.issue, r.start)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a waiting change stands for something that may exist in Jira.
fn may_be_in_jira(item: &Item) -> bool {
    item.tried || item.op == Op::Delete || !item.maybe.is_empty()
}

/// `entry.created`, `entry.stopped` and `entry.updated`: only notes what is to do.
pub fn changed(env: &mut impl WorklogEnv, settings: &Settings, entry: &Entry) -> Result<(), String> {
    if !settings.on {
        return switch_off(env);
    }
    since(env, settings)?;
    // A reference made elsewhere is remembered at once: the entry may be gone before the next tick.
    if let Some(origin) = search::base_url(&settings.account.base_url).and_then(|b| origin(&b)) {
        if entry.workspace_kind != "organization" || settings.organizations {
            learn(env, entry, &origin);
        }
    }
    let Some(item) = wanted(env, settings, entry)? else {
        return Ok(());
    };
    enqueue(env, &entry.id, item)
}

/// `entry.deleted`, and a deletion found by a tick.
pub fn deleted(env: &mut impl WorklogEnv, settings: &Settings, entry_id: &str) -> Result<(), String> {
    if !settings.on {
        return switch_off(env);
    }
    since(env, settings)?;
    let queued: Option<Item> = load(env, &format!("{QUEUE}{entry_id}"));
    let record: Option<Record> = load(env, &format!("{LOG}{entry_id}"));
    // Something may be in Jira if it was sent, or tried.
    if record.is_none() && !queued.as_ref().is_some_and(may_be_in_jira) {
        // Never sent: remembered all the same, its time may live on in another entry.
        if let Some((issue, start)) = queued.and_then(|q| Some((q.issue?, q.start))) {
            save(env, &format!("{GONE}{entry_id}"), &Gone { issue, start });
        }
        forget(env, &format!("{QUEUE}{entry_id}"));
        return Ok(());
    }
    let item = Item {
        op: Op::Delete,
        attempts: 0,
        next_at: 0,
        start: queued.as_ref().map_or(0, |q| q.start),
        end: 0,
        issue: queued.and_then(|q| q.issue),
        hash: 0,
        tried: false,
        maybe: Vec::new(),
        repost: false,
        gone: true,
    };
    enqueue(env, entry_id, item)
}

fn enqueue(env: &mut impl WorklogEnv, entry_id: &str, mut item: Item) -> Result<(), String> {
    let key = format!("{QUEUE}{entry_id}");
    if let Some(old) = load::<Item>(env, &key) {
        // The same change again: it keeps its schedule.
        if old.op == item.op && old.hash == item.hash && old.gone == item.gone {
            return Ok(());
        }
        // What the replaced change may have left in Jira is not forgotten.
        item.maybe = old.maybe;
        item.repost = old.repost;
        if old.tried {
            item.tried = true;
            if let Some(issue) = old.issue {
                match item.maybe.iter_mut().find(|(i, _)| *i == issue) {
                    Some((_, start)) => *start = (*start).min(old.start),
                    None => item.maybe.push((issue, old.start)),
                }
            }
        }
    }
    let text = serde_json::to_string(&item).map_err(|e| e.to_string())?;
    env.kv_set(&key, Some(&text))
}

/// A session, unless the add-on is not set up, paused after a refused sign-in or told to wait.
fn open(env: &mut impl WorklogEnv, settings: &Settings, now: i64) -> Result<Option<Session>, String> {
    if env.kv_get(PAUSED)?.is_some_and(|r| r == settings.revision) {
        return Ok(None);
    }
    if env
        .kv_get(HOLD)?
        .and_then(|t| t.parse::<i64>().ok())
        .is_some_and(|until| until > now)
    {
        return Ok(None);
    }
    let account = search::account(env, &settings.account).map_err(|e| e.to_string())?;
    Ok(account.and_then(|account| {
        Some(Session {
            origin: origin(&account.base)?,
            account,
            started: now,
            requests: 0,
        })
    }))
}

/// Does one waiting change. `false`: nothing more can be done in this call.
fn run(
    env: &mut impl WorklogEnv,
    settings: &Settings,
    session: &mut Session,
    entry_id: &str,
    mut item: Item,
) -> Result<bool, String> {
    let key = format!("{QUEUE}{entry_id}");
    if item.attempts >= MAX_ATTEMPTS {
        // Cut off every time.
        give_up(env, entry_id, &item, "the app stopped it");
        return Ok(true);
    }
    // Counted and put off before anything is sent: a call that is cut off must not run into the same change at once.
    let before = item.attempts;
    item.tried = true;
    item.attempts += 1;
    item.next_at = env.now()? + backoff(item.attempts);
    save(env, &key, &item);
    let found = env.entries_by_id(&[entry_id.to_string()])?.pop();
    let result = match (item.op, found) {
        (Op::Delete, Some(entry)) => match (issue_of(&entry), entry.end_at) {
            // Live again (or after all) and asking for a worklog: send instead.
            (Some(issue), Some(end)) if end - entry.start_at >= MIN_ENTRY_MS => {
                item.op = Op::Upsert;
                item.repost |= load::<Record>(env, &format!("{LOG}{entry_id}")).is_some();
                item.gone = false;
                item.issue.get_or_insert(issue);
                (item.start, item.end) = (entry.start_at, end);
                save(env, &key, &item);
                upsert(env, settings, session, &entry, &mut item)
            }
            // Running again: decided when it stops.
            (Some(_), None) => Err(Fail::Later),
            // Its link went, or it is too short.
            _ => delete_for(env, settings, session, entry_id, &item, false),
        },
        (Op::Delete, None) => {
            if env.deleted_entries(&[entry_id.to_string()])?.is_empty() {
                Err(Fail::Later)
            } else {
                delete_for(env, settings, session, entry_id, &item, true)
            }
        }
        // Read now: what the app no longer hands over is not sent.
        (Op::Upsert, Some(entry)) => upsert(env, settings, session, &entry, &mut item),
        (Op::Upsert, None) => Err(Fail::Retry("the entry cannot be read".into())),
    };
    if !matches!(result, Err(Fail::Budget)) {
        forget_scans(env, entry_id);
    }
    let now = env.now()?;
    match result {
        Ok(()) => {
            forget(env, &key);
            Ok(true)
        }
        // Not its fault: it goes on later, after what has waited longer.
        Err(Fail::Budget) => {
            item.attempts = before;
            item.next_at = now;
            save(env, &key, &item);
            Ok(false)
        }
        Err(Fail::Later) => {
            item.attempts = before;
            item.next_at = now + UNKNOWN_WAIT;
            save(env, &key, &item);
            Ok(true)
        }
        Err(Fail::Auth(status)) => {
            item.attempts = before;
            item.next_at = now;
            save(env, &key, &item);
            pause(env, settings, status)?;
            Ok(false)
        }
        Err(Fail::Throttled(seconds)) => {
            item.attempts = before;
            item.next_at = hold(env, now, seconds)?;
            save(env, &key, &item);
            Ok(false)
        }
        Err(Fail::Retry(why)) => {
            if item.attempts >= MAX_ATTEMPTS {
                give_up(env, entry_id, &item, &why);
            } else {
                item.next_at = now + backoff(item.attempts);
                save(env, &key, &item);
            }
            Ok(true)
        }
    }
}

fn give_up(env: &mut impl WorklogEnv, entry_id: &str, item: &Item, why: &str) {
    forget(env, &format!("{QUEUE}{entry_id}"));
    forget_scans(env, entry_id);
    env.notify(&format!(
        "A worklog{} could not be sent after {MAX_ATTEMPTS} attempts and was given up: {why}",
        item.issue
            .as_ref()
            .map(|i| format!(" for {i}"))
            .unwrap_or_default()
    ));
}

/// A refused sign-in stops the worklogs until the settings or the token change; said once.
fn pause(env: &mut impl WorklogEnv, settings: &Settings, status: u16) -> Result<(), String> {
    if env.kv_get(PAUSED)?.is_none_or(|r| r != settings.revision) {
        env.kv_set(PAUSED, Some(&settings.revision))?;
        env.notify(&format!(
            "Jira refused the sign-in ({status}). Worklogs are paused until you change the add-on settings or the token."
        ));
    }
    Ok(())
}

/// Waits as long as Jira asked (at most a day); returns until when.
fn hold(env: &mut impl WorklogEnv, now: i64, seconds: u64) -> Result<i64, String> {
    let until = now.saturating_add(i64::try_from(seconds.min(86_400)).unwrap_or(60) * 1000);
    env.kv_set(HOLD, Some(&until.to_string()))?;
    Ok(until)
}

/// How long to wait after the nth failed attempt.
pub fn backoff(attempts: u32) -> i64 {
    match attempts {
        0 | 1 => MINUTE,
        2 => 5 * MINUTE,
        3 => 30 * MINUTE,
        _ => 360 * MINUTE,
    }
}

fn delete_for(
    env: &mut impl WorklogEnv,
    settings: &Settings,
    session: &mut Session,
    entry_id: &str,
    item: &Item,
    entry_gone: bool,
) -> Result<(), Fail> {
    let log = format!("{LOG}{entry_id}");
    let mut search_in = item.maybe.clone();
    match load::<Record>(env, &log) {
        Some(record) if record.origin == session.origin => {
            if session.remove(env, &settings.revision, &record, entry_id)? && entry_gone {
                remember(env, entry_id, &record.issue, record.start);
            }
        }
        // Another Jira's: not ours to touch from here.
        Some(_) => return Ok(()),
        // Tried but not recorded: look for it.
        None => {
            if let Some(issue) = &item.issue {
                search_in.push((issue.clone(), item.start));
            }
        }
    }
    forget(env, &log);
    forget(env, &format!("{CHECK}{entry_id}"));
    // Each issue once, from its earliest start: a list read on later keeps one position per issue.
    search_in.sort();
    search_in.dedup_by(|later, first| later.0 == first.0);
    for (issue, start) in search_in {
        let found = session.marked(env, &settings.revision, &issue, entry_id, start)?;
        session.delete_marked(env, &issue, entry_id, &found)?;
        if !found.is_empty() && entry_gone {
            remember(env, entry_id, &issue, start);
        }
    }
    Ok(())
}

fn remember(env: &mut impl WorklogEnv, entry_id: &str, issue: &str, start: i64) {
    let gone = Gone {
        issue: issue.into(),
        start,
    };
    save(env, &format!("{GONE}{entry_id}"), &gone);
}

fn upsert(
    env: &mut impl WorklogEnv,
    settings: &Settings,
    session: &mut Session,
    entry: &Entry,
    item: &mut Item,
) -> Result<(), Fail> {
    // The entry may have changed since it was queued.
    if entry.workspace_kind == "organization" && !settings.organizations {
        return Ok(());
    }
    let (Some(issue), Some(end), Some(field)) = (issue_of(entry), entry.end_at, entry.fields.get(FIELD))
    else {
        return Ok(());
    };
    if end - entry.start_at < MIN_ENTRY_MS {
        return Ok(());
    }
    let log = format!("{LOG}{}", entry.id);
    let reference = field.reference.as_deref().and_then(parse_reference);
    // A reference to another Jira is never touched, nor is the entry sent a second time.
    if reference.is_some_and(|(_, origin)| origin != session.origin) {
        return Ok(());
    }
    let mut record = load::<Record>(env, &log).or_else(|| record_of(entry, &session.origin));
    if record.as_ref().is_some_and(|r| r.origin != session.origin) {
        return Ok(());
    }
    // What changes queued before this one may have left under other issues.
    for (other, start) in item.maybe.clone() {
        if other != issue {
            let found = session.marked(env, &settings.revision, &other, &entry.id, start)?;
            session.delete_marked(env, &other, &entry.id, &found)?;
        }
    }
    let body = payload(settings, session.account.kind, entry, end);
    let sent = hash(&body);
    if let Some(old) = &record {
        if old.issue != issue {
            if !old.detached && session.state(env, &settings.revision, old, &entry.id)? == Remote::Ours {
                // Noted first: the call may be cut off between the two.
                item.repost = true;
                save(env, &format!("{QUEUE}{}", entry.id), item);
                session.delete(env, &old.issue, &old.id)?;
            }
            forget(env, &log);
            record = None;
        } else if old.detached {
            return Ok(());
        } else if old.hash == Some(sent) {
            write_reference(env, entry, field, old);
            return Ok(());
        }
    }
    if let Some(mut old) = record {
        match session.state(env, &settings.revision, &old, &entry.id)? {
            Remote::Ours => {
                if put(env, session, &issue, &old.id, &body)? {
                    old.hash = Some(sent);
                    old.start = entry.start_at;
                    save(env, &log, &old);
                    write_reference(env, entry, field, &old);
                    return Ok(());
                }
            }
            Remote::Foreign => {
                old.detached = true;
                save(env, &log, &old);
                return Ok(());
            }
            Remote::Gone => {}
        }
        forget(env, &log);
    }
    let start = item
        .maybe
        .iter()
        .filter(|(i, _)| *i == issue)
        .map(|(_, s)| *s)
        .fold(entry.start_at, i64::min);
    let marked = session.marked(env, &settings.revision, &issue, &entry.id, start)?;
    let id = match marked.first() {
        Some(id) => {
            if !put(env, session, &issue, id, &body)? {
                return Err(Fail::Retry("the worklog disappeared".into()));
            }
            id.clone()
        }
        None => {
            // An entry from before the switch-on whose worklog is gone (someone deleted it) is not sent again.
            let activated = since(env, settings).map_err(Fail::Retry)?;
            if entry.created_at < activated && !item.repost {
                return Ok(());
            }
            let now = env.now().map_err(Fail::Retry)?;
            if !session.has_budget(now) {
                return Err(Fail::Budget);
            }
            // If this call is cut off, the next one looks again.
            forget_scans(env, &entry.id);
            let path = format!("/issue/{}/worklog?adjustEstimate=auto", search::encode(&issue));
            let response = session.request(env, "POST", &path, Some(&body))?;
            if !(200..=299).contains(&response.status) {
                return Err(Fail::Retry(format!("status {}", response.status)));
            }
            serde_json::from_str::<Value>(&response.body)
                .ok()
                .and_then(|v| Some(v.get("id")?.as_str()?.to_string()))
                .filter(|id| is_worklog_id(id))
                .ok_or_else(|| Fail::Retry("unexpected answer".into()))?
        }
    };
    let record = Record {
        issue,
        id,
        origin: session.origin.clone(),
        hash: Some(sent),
        detached: false,
        start: entry.start_at,
    };
    // Recorded before the entry is written: a locked entry takes no reference.
    save(env, &log, &record);
    let now = env.now().map_err(Fail::Retry)?;
    save(env, &format!("{CHECK}{}", entry.id), &(now, entry.start_at));
    write_reference(env, entry, field, &record);
    Ok(())
}

/// The record an entry's reference to this Jira stands for.
fn record_of(entry: &Entry, origin: &str) -> Option<Record> {
    let reference = entry.fields.get(FIELD)?.reference.as_deref();
    let (id, _) = reference
        .and_then(parse_reference)
        .filter(|(id, o)| is_worklog_id(id) && *o == origin)?;
    Some(Record {
        issue: issue_of(entry)?,
        id: id.into(),
        origin: origin.into(),
        hash: None,
        detached: false,
        start: entry.start_at,
    })
}

/// Remembers the worklog an entry refers to, unless there is a record already.
fn learn(env: &mut impl WorklogEnv, entry: &Entry, origin: &str) {
    let key = format!("{LOG}{}", entry.id);
    if load::<Record>(env, &key).is_none() {
        if let Some(record) = record_of(entry, origin) {
            save(env, &key, &record);
        }
    }
}

/// `false`: the worklog is gone.
fn put(
    env: &mut impl WorklogEnv,
    session: &mut Session,
    issue: &str,
    id: &str,
    body: &str,
) -> Result<bool, Fail> {
    let path = format!("{}?adjustEstimate=auto", worklog_path(issue, id));
    match session.request(env, "PUT", &path, Some(body))?.status {
        200..=299 => Ok(true),
        404 => Ok(false),
        status => Err(Fail::Retry(format!("status {status}"))),
    }
}

fn write_reference(env: &mut impl WorklogEnv, entry: &Entry, field: &FieldValue, record: &Record) {
    let reference = format!("{}@{}", record.id, record.origin);
    if entry.locked || field.reference.as_deref() == Some(reference.as_str()) {
        return;
    }
    // The storage keeps it if the entry cannot.
    let _ = env.set_field(
        &entry.id,
        FieldValue {
            reference: Some(reference),
            ..field.clone()
        },
    );
}

/// `schedule.tick`: finds deletions it was not told about, learns about worklogs other devices made, sends what
/// waits, removes twins and keeps the storage small.
pub fn tick(env: &mut impl WorklogEnv, settings: &Settings) -> Result<(), String> {
    if !settings.on {
        return switch_off(env);
    }
    since(env, settings)?;
    reconcile(env, settings)?;
    let now = env.now()?;
    prune(env, now)?;
    let Some(mut session) = open(env, settings, now)? else {
        return Ok(());
    };
    import(env, settings, &session.origin, now)?;
    let mut due: Vec<(i64, String, Item)> = Vec::new();
    for key in env.kv_keys(QUEUE)? {
        if let Some(item) = load::<Item>(env, &key).filter(|i| i.next_at <= now) {
            due.push((item.next_at, key[QUEUE.len()..].to_string(), item));
        }
    }
    due.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    for (_, entry_id, item) in due {
        if session.requests >= MAX_REQUESTS || !run(env, settings, &mut session, &entry_id, item)? {
            return Ok(());
        }
    }
    remove_twins(env, settings, &mut session, now)
}

/// Entries with a worklog (or one on its way) that were deleted without the add-on hearing of it. Only what the app
/// reports as deleted since the switch-on counts: an entry that cannot be read right now is left alone.
fn reconcile(env: &mut impl WorklogEnv, settings: &Settings) -> Result<(), String> {
    let since = since(env, settings)?;
    let origin = search::base_url(&settings.account.base_url).and_then(|b| origin(&b));
    let mut ids = std::collections::BTreeSet::new();
    for key in env.kv_keys(LOG)? {
        ids.insert(key[LOG.len()..].to_string());
    }
    for key in env.kv_keys(QUEUE)? {
        if load::<Item>(env, &key).is_some_and(|i| i.op == Op::Upsert) {
            ids.insert(key[QUEUE.len()..].to_string());
        }
    }
    let ids: Vec<String> = ids.into_iter().collect();
    for step in ids.chunks(DELETED_STEP) {
        for gone in env.deleted_entries(step)? {
            if gone.deleted_at < since {
                continue;
            }
            let record: Option<Record> = load(env, &format!("{LOG}{}", gone.id));
            // Another Jira's record stays.
            if record.is_some_and(|r| Some(&r.origin) != origin.as_ref()) {
                continue;
            }
            deleted(env, settings, &gone.id)?;
        }
    }
    revive(env, settings)?;
    recheck(env, settings, origin.as_deref())
}

/// Deleted entries that are live again (an edit made elsewhere before it knew of the deletion): their worklog is
/// owed again.
fn revive(env: &mut impl WorklogEnv, settings: &Settings) -> Result<(), String> {
    let ids: Vec<String> = env
        .kv_keys(GONE)?
        .iter()
        .map(|key| key[GONE.len()..].to_string())
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    for entry in env.entries_by_id(&ids)? {
        // Running: looked at again when it has stopped.
        if issue_of(&entry).is_some() && entry.end_at.is_none() {
            continue;
        }
        let allowed = entry.workspace_kind != "organization" || settings.organizations;
        let queued = env.kv_get(&format!("{QUEUE}{}", entry.id))?.is_some();
        if let (Some(_), Some(end)) = (issue_of(&entry), entry.end_at) {
            if allowed && !queued && end - entry.start_at >= MIN_ENTRY_MS {
                enqueue(env, &entry.id, owed(&entry, end))?;
            }
        }
        forget(env, &format!("{GONE}{}", entry.id));
    }
    Ok(())
}

/// An upsert for an entry whose worklog is owed.
fn owed(entry: &Entry, end: i64) -> Item {
    Item {
        op: Op::Upsert,
        attempts: 0,
        next_at: 0,
        start: entry.start_at,
        end,
        issue: issue_of(entry),
        hash: 0,
        tried: false,
        maybe: Vec::new(),
        repost: true,
        gone: false,
    }
}

/// Events were lost: the records are compared with their entries from the next tick on.
pub fn events_lost(env: &mut impl WorklogEnv) -> Result<(), String> {
    env.kv_set(RECHECK, Some(""))
}

/// After lost events: records of recent entries, newest first and [`RECHECK_STEP`] per tick, are compared with what
/// their entries ask for now; a difference is queued as its event would have.
fn recheck(env: &mut impl WorklogEnv, settings: &Settings, origin: Option<&str>) -> Result<(), String> {
    let Some(after) = env.kv_get(RECHECK)? else {
        return Ok(());
    };
    let Some(base) = search::base_url(&settings.account.base_url) else {
        return Ok(());
    };
    let kind = search::deployment(&settings.account.deployment, &base);
    let recent = env.now()? - IMPORT_DAYS * DAY;
    let mut keys = env.kv_keys(LOG)?;
    keys.reverse();
    keys.retain(|key| after.is_empty() || *key < after);
    let step = &keys[..keys.len().min(RECHECK_STEP)];
    let mut records = std::collections::BTreeMap::new();
    for key in step {
        let id = &key[LOG.len()..];
        let record = load::<Record>(env, key)
            .filter(|r| r.start >= recent && !r.detached && Some(r.origin.as_str()) == origin);
        if let Some(record) = record {
            if env.kv_get(&format!("{QUEUE}{id}"))?.is_none() {
                records.insert(id.to_string(), record);
            }
        }
    }
    let ids: Vec<String> = records.keys().cloned().collect();
    // Only what the app hands over now: consent and readability as ever.
    for entry in env.entries_by_id(&ids)? {
        let Some(record) = records.get(&entry.id) else {
            continue;
        };
        let same = match (issue_of(&entry), entry.end_at) {
            (Some(issue), Some(end)) if end - entry.start_at >= MIN_ENTRY_MS => {
                // Without a hash (learned from another device) there is nothing to compare.
                record.issue == issue
                    && record
                        .hash
                        .is_none_or(|sent| sent == hash(&payload(settings, kind, &entry, end)))
            }
            _ => false,
        };
        if !same {
            if let Some(item) = wanted(env, settings, &entry)? {
                enqueue(env, &entry.id, item)?;
            }
        }
    }
    match step.last() {
        Some(last) if step.len() < keys.len() => env.kv_set(RECHECK, Some(last)),
        _ => env.kv_set(RECHECK, None),
    }
}

/// References on recent entries that this device has no record of (made elsewhere): remembered, so that deleting the
/// entry or its link here reaches the worklog.
fn import(env: &mut impl WorklogEnv, settings: &Settings, origin: &str, now: i64) -> Result<(), String> {
    let range = Range {
        from: now - IMPORT_DAYS * DAY,
        to: now + DAY,
    };
    let known: std::collections::BTreeSet<String> = env.kv_keys(LOG)?.into_iter().collect();
    for entry in env.entries(range)? {
        let key = format!("{LOG}{}", entry.id);
        if known.contains(&key) || (entry.workspace_kind == "organization" && !settings.organizations) {
            continue;
        }
        learn(env, &entry, origin);
    }
    Ok(())
}

/// Two devices may have created a worklog for the same entry: all but the lowest id are deleted.
fn remove_twins(
    env: &mut impl WorklogEnv,
    settings: &Settings,
    session: &mut Session,
    now: i64,
) -> Result<(), String> {
    for key in env.kv_keys(CHECK)? {
        let entry_id = key[CHECK.len()..].to_string();
        let log = format!("{LOG}{entry_id}");
        let (Some((posted, start)), Some(mut record)) =
            (load::<(i64, i64)>(env, &key), load::<Record>(env, &log))
        else {
            forget(env, &key);
            continue;
        };
        if now - posted < CHECK_AFTER_MS || record.origin != session.origin {
            continue;
        }
        let result = (|| -> Result<(), Fail> {
            let marked = session.marked(env, &settings.revision, &record.issue, &entry_id, start)?;
            let Some((first, twins)) = marked.split_first() else {
                return Ok(());
            };
            session.delete_marked(env, &record.issue, &entry_id, twins)?;
            if record.id != *first {
                record.id = first.clone();
                // Sent again with the next change.
                record.hash = None;
                save(env, &log, &record);
            }
            Ok(())
        })();
        if !matches!(result, Err(Fail::Budget)) {
            forget_scans(env, &entry_id);
        }
        match result {
            Ok(()) => forget(env, &key),
            Err(Fail::Auth(status)) => return pause(env, settings, status),
            Err(Fail::Throttled(seconds)) => return hold(env, now, seconds).map(drop),
            // No requests left: next tick.
            Err(Fail::Budget) => return Ok(()),
            // An issue that stays unreachable is not checked for ever.
            Err(Fail::Retry(_)) if now - posted > DAY => forget(env, &key),
            Err(Fail::Retry(_) | Fail::Later) => {}
        }
    }
    Ok(())
}

/// Keeps the storage small. Waiting changes, checks and list positions: the first keys go (entry ids grow with time).
/// Records: those whose entry started more than [`KEEP_RECORD_DAYS`] ago, and beyond [`MAX_RECORDS`] the oldest; the
/// ages are looked at once a day.
fn prune(env: &mut impl WorklogEnv, now: i64) -> Result<(), String> {
    for (prefix, keep) in [
        (QUEUE, MAX_QUEUE),
        (CHECK, MAX_QUEUE),
        (SCAN, MAX_QUEUE),
        (GONE, MAX_QUEUE),
    ] {
        let keys = env.kv_keys(prefix)?;
        let extra = keys.len().saturating_sub(keep).min(PRUNE_STEP);
        for key in &keys[..extra] {
            env.kv_set(key, None)?;
        }
    }
    let keys = env.kv_keys(LOG)?;
    let over = keys.len().saturating_sub(MAX_RECORDS);
    let looked: Option<i64> = env.kv_get(PRUNED)?.and_then(|t| t.parse().ok());
    if over == 0 && looked.is_some_and(|at| now - at < DAY) {
        return Ok(());
    }
    let mut records: Vec<(i64, String)> = keys
        .into_iter()
        .map(|key| (load::<Record>(env, &key).map_or(0, |r| r.start), key))
        .collect();
    records.sort();
    let horizon = now - KEEP_RECORD_DAYS * DAY;
    let mut drop = 0;
    for (i, (start, key)) in records.iter().enumerate() {
        // A record without a start is of unknown age: only the count removes it.
        let old = *start > 0 && *start < horizon;
        if drop < PRUNE_STEP && (i < over || old) {
            env.kv_set(key, None)?;
            drop += 1;
        }
    }
    if drop < PRUNE_STEP {
        env.kv_set(PRUNED, Some(&now.to_string()))?;
    }
    Ok(())
}
