//! Pushing local changes to the Zeima server (SPEC §6).
//!
//! While signed in, every minute and on demand: the outbox
//! (`Core::sync_outbox`) goes to `POST /v1/sync/push`, then
//! `GET /v1/sync/pull` brings the server's changes (`Core::sync_apply`).
//! The device syncs into the user's personal workspace on the server: the
//! first device creates it under its local id, later devices find it with
//! `GET /v1/workspaces` and use that id.

use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;
use tauri_specta::Event;
use zeima_core::sync::{Outcome, Reason};
// `local_meta` key: `<server>|<server workspace id>` once known, for the account noted with `sync_use_account`.
use zeima_core::SYNC_WORKSPACE_KEY as WORKSPACE_KEY;
use zeima_core::{Feed, FeedWorkspaces, PullPage, RemoteRow, SyncAccount, SYNC_BATCH};

use crate::account::{self, discover};
use crate::commands::{CmdError, CmdResult};
use crate::events::{DataChanged, DataKind, SyncChanged};
use crate::state::AppState;

const HTTP_TIMEOUT: Duration = Duration::from_secs(30);
/// `local_meta` key: the `WORKSPACE_KEY` value this device has joined, i.e.
/// decided how its data and the server's data go together.
const JOINED_KEY: &str = "sync_joined";
/// `local_meta` key: `1` while the user has to choose (see [`JoinStrategy`]).
const JOIN_PENDING_KEY: &str = "sync_join_pending";
/// Error text of a run that waits for the user's choice.
const JOIN_NEEDED: &str = "choose how to join your account's data";
/// Batches per run, so one run cannot go on forever.
const MAX_BATCHES: usize = 20;

#[derive(Default)]
struct Last {
    at: Option<i64>,
    error: Option<String>,
    /// A run is in progress.
    syncing: bool,
}

/// What a failed sync means for the user, so the UI can say it in words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum SyncErrorKind {
    /// The plan does not include syncing.
    Plan,
    /// The server could not be reached.
    Offline,
    /// The app is too old for this server.
    UpdateNeeded,
    /// The server answered with an error.
    Server,
}

fn classify(error: &str) -> SyncErrorKind {
    let e = error.to_lowercase();
    if e.contains("not part of your plan") {
        SyncErrorKind::Plan
    } else if e.contains("newer version") || e.contains("please update") || e.contains("or newer") {
        SyncErrorKind::UpdateNeeded
    } else if e.contains("could not reach")
        || e.contains("connection")
        || e.contains("timed out")
        || e.contains("dns")
        || e.contains("error sending")
    {
        SyncErrorKind::Offline
    } else {
        SyncErrorKind::Server
    }
}

fn last() -> &'static Mutex<Last> {
    static LAST: OnceLock<Mutex<Last>> = OnceLock::new();
    LAST.get_or_init(Default::default)
}

fn lock_async() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(Default::default)
}

fn get_json(url: &str, token: &str) -> Result<serde_json::Value, String> {
    let agent = crate::http::bearer_agent(HTTP_TIMEOUT);
    let mut response = agent
        .get(url)
        .header("Authorization", &format!("Bearer {token}"))
        .header("Accept", "application/json")
        .call()
        .map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string().map_err(|e| e.to_string())?;
    if !(200..300).contains(&status) {
        return Err(format!("the server answered {status}: {text}"));
    }
    serde_json::from_str(&text).map_err(|e| format!("the server's answer: {e}"))
}

/// A failed request: the HTTP status when the server answered, and the message shown to the person.
#[derive(Debug, Clone, PartialEq)]
struct HttpFailure {
    status: Option<u16>,
    message: String,
}

impl From<String> for HttpFailure {
    fn from(message: String) -> Self {
        Self {
            status: None,
            message,
        }
    }
}

impl From<HttpFailure> for String {
    fn from(f: HttpFailure) -> Self {
        f.message
    }
}

fn post_json(url: &str, token: &str, body: &serde_json::Value) -> Result<serde_json::Value, HttpFailure> {
    let agent = crate::http::bearer_agent(HTTP_TIMEOUT);
    let mut response = agent
        .post(url)
        .header("Authorization", &format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .send(body.to_string())
        .map_err(|e| HttpFailure::from(e.to_string()))?;
    let status = response.status().as_u16();
    let text = response
        .body_mut()
        .read_to_string()
        .map_err(|e| HttpFailure::from(e.to_string()))?;
    if !(200..300).contains(&status) {
        return Err(HttpFailure {
            status: Some(status),
            message: format!("the server answered {status}: {text}"),
        });
    }
    serde_json::from_str(&text).map_err(|e| format!("the server's answer: {e}").into())
}

#[derive(Deserialize)]
struct PushAnswer {
    results: Vec<Outcome>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServerWorkspace {
    id: String,
    kind: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    org_id: Option<String>,
}

/// The server's id of this user's personal workspace, creating it (under the
/// local id) if the user has none yet. Remembered per server.
async fn server_workspace(
    app: &AppHandle,
    api: &str,
    server: &str,
    token: &str,
) -> Result<(String, bool), String> {
    let core = &app.state::<AppState>().core;
    if let Some(stored) = core.get_meta(WORKSPACE_KEY).await.map_err(|e| e.to_string())? {
        if let Some((s, id)) = stored.split_once('|') {
            if s == server {
                return Ok((id.to_string(), false));
            }
        }
    }
    let (url, tok) = (format!("{api}/v1/workspaces"), token.to_string());
    let list = tauri::async_runtime::spawn_blocking(move || get_json(&url, &tok))
        .await
        .map_err(|e| e.to_string())??;
    let existing = serde_json::from_value::<Vec<ServerWorkspace>>(list)
        .map_err(|e| format!("the server's answer: {e}"))?
        .into_iter()
        .find(|w| w.kind == "personal");
    let created = existing.is_none();
    let id = match existing {
        Some(w) => w.id,
        None => {
            let id = core.ctx().workspace_id.clone();
            let (url, tok, body) = (
                format!("{api}/v1/workspaces"),
                token.to_string(),
                serde_json::json!({ "id": id, "name": "Personal" }),
            );
            let (u, t) = (url.clone(), tok.clone());
            let answer = tauri::async_runtime::spawn_blocking(move || post_json(&u, &t, &body))
                .await
                .map_err(|e| e.to_string())?;
            match answer {
                Ok(_) => id,
                // The local id already names the workspace of another account that synced from this device.
                Err(refused) if refused.status == Some(409) => {
                    let id = zeima_core::ids::new_id();
                    let body = serde_json::json!({ "id": id, "name": "Personal" });
                    tauri::async_runtime::spawn_blocking(move || post_json(&url, &tok, &body))
                        .await
                        .map_err(|e| e.to_string())??;
                    id
                }
                Err(refused) => return Err(refused.into()),
            }
        }
    };
    // A different server has its own change feed.
    core.sync_reset_feed().await.map_err(|e| e.to_string())?;
    core.set_meta(WORKSPACE_KEY, &format!("{server}|{id}"))
        .await
        .map_err(|e| e.to_string())?;
    Ok((id, created))
}

/// Sends everything pending. Returns how many changes were sent; `refused` counts those the server did not take.
async fn push_all(
    core: &zeima_core::Core,
    api: &str,
    token: &str,
    workspace_id: &str,
    refused: &mut usize,
) -> Result<usize, HttpFailure> {
    let device_id = core.ctx().device_id.clone();
    let mut sent = 0;
    for _ in 0..MAX_BATCHES {
        let outbox = core
            .sync_outbox(SYNC_BATCH)
            .await
            .map_err(|e| HttpFailure::from(e.to_string()))?;
        if outbox.is_empty() {
            break;
        }
        let results = if outbox.changes.is_empty() {
            Vec::new()
        } else {
            let body = serde_json::json!({
                "workspaceId": workspace_id,
                "deviceId": device_id,
                "changes": outbox.changes,
            });
            let (url, tok) = (format!("{api}/v1/sync/push"), token.to_string());
            let answer = tauri::async_runtime::spawn_blocking(move || post_json(&url, &tok, &body))
                .await
                .map_err(|e| HttpFailure::from(e.to_string()))??;
            serde_json::from_value::<PushAnswer>(answer)
                .map_err(|e| HttpFailure::from(format!("the server's answer: {e}")))?
                .results
        };
        sent += outbox.changes.len();
        // (A rate-limited one stays in the outbox.)
        *refused += results
            .iter()
            .filter(|r| matches!(r, Outcome::Rejected { reason } if *reason != Reason::RateLimited))
            .count();
        core.sync_mark_pushed(&outbox, &results)
            .await
            .map_err(|e| HttpFailure::from(e.to_string()))?;
    }
    Ok(sent)
}

/// The server, as `Core::sync_pull` asks it.
struct ServerFeed<'a> {
    app: &'a AppHandle,
    api: &'a str,
    token: &'a str,
    /// The sign-in service the server's discovery named.
    issuer: &'a str,
    personal: &'a str,
}

impl Feed for ServerFeed<'_> {
    type Error = SyncFailure;

    async fn page(&mut self, cursor: i64, epoch: Option<&str>) -> Result<PullPage, SyncFailure> {
        // The epoch is the server's own word, in characters that need no escaping.
        let epoch = epoch.map(|e| format!("&epoch={e}")).unwrap_or_default();
        let (url, tok) = (
            format!("{}/v1/sync/pull?cursor={cursor}&limit=500{epoch}", self.api),
            self.token.to_string(),
        );
        let answer = tauri::async_runtime::spawn_blocking(move || get_json(&url, &tok))
            .await
            .map_err(|e| e.to_string())??;
        Ok(serde_json::from_value(answer).map_err(|e| format!("the server's answer: {e}"))?)
    }

    async fn workspaces(&mut self) -> Result<FeedWorkspaces, SyncFailure> {
        Ok(adopt_shared_workspaces(self.app, self.api, self.token, self.issuer, self.personal).await?)
    }

    fn news(&mut self, workspace: &zeima_core::Core, rows: &[RemoteRow]) {
        crate::approvals::show(
            self.app,
            &crate::approvals::notices(rows, &workspace.ctx().user_id),
        );
    }
}

/// A failed pull, as the message shown to the person.
struct SyncFailure(String);

impl From<String> for SyncFailure {
    fn from(message: String) -> Self {
        Self(message)
    }
}

impl From<zeima_core::Error> for SyncFailure {
    fn from(err: zeima_core::Error) -> Self {
        Self(err.to_string())
    }
}

/// Takes the language, formats and time zone another device saved. Only a
/// difference is applied, and nothing is sent back (`set_display_settings`
/// skips equal values). Returns whether the settings changed.
async fn adopt_synced_settings(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    let Ok(Some(synced)) = state.core.display_settings().await else {
        return false;
    };
    let current = state.settings();
    let merged = crate::settings::with_portable(&current, &synced);
    if merged == current {
        return false;
    }
    if crate::settings::save(&state.core, &merged).await.is_err() {
        return false;
    }
    *state.settings.write().unwrap_or_else(|e| e.into_inner()) = merged.clone();
    // A new zone or week start moves day boundaries.
    crate::settings::apply_regional(&state.core, &merged).await;
    let _ = DataChanged {
        kinds: vec![DataKind::Settings, DataKind::Entry, DataKind::Work],
    }
    .emit(app);
    // The language may have changed: the timer notification is written in it.
    #[cfg(mobile)]
    crate::tray::refresh(app).await;
    true
}

/// Rows changed under the windows: have them reload.
async fn reload_windows(app: &AppHandle) {
    // The auto-pause rules are read from this copy of the work settings.
    let state = app.state::<AppState>();
    if let Ok(settings) = state.core.work_settings().await {
        state.set_work_settings(settings);
    }
    let _ = DataChanged {
        kinds: vec![
            DataKind::Activity,
            DataKind::Project,
            DataKind::Tag,
            DataKind::Entry,
            DataKind::Task,
            DataKind::CostCenter,
            // Schedules, absences and their types, holidays, corrections, work settings.
            DataKind::Work,
        ],
    }
    .emit(app);
    // A synced location or meeting may change the status colleagues see.
    crate::presence::report_now(app);
    crate::tray::refresh(app).await;
}

/// Forgets a pending join choice (signing out, or another server).
pub async fn reset_join(app: &AppHandle) {
    let _ = app.state::<AppState>().core.set_meta(JOIN_PENDING_KEY, "").await;
}

/// Fetches the latest entitlement token. Offline or on a server error the
/// stored one keeps counting (its grace period applies).
async fn refresh_entitlement(app: &AppHandle, api: &str, token: &str) {
    let (url, tok) = (format!("{api}/v1/entitlement"), token.to_string());
    let Ok(Ok(answer)) = tauri::async_runtime::spawn_blocking(move || get_json(&url, &tok)).await else {
        return;
    };
    match answer.get("token").and_then(|t| t.as_str()) {
        Some(token) => {
            if let Err(err) = crate::license::store(app, token).await {
                eprintln!("{err}");
            }
        }
        // The server says Free.
        None => crate::license::clear(app).await,
    }
}

/// Whether the server's refusal of a push means the membership is really gone (forbidden / not found), as opposed
/// to a passing failure (server error, offline) after which the data must be kept.
fn membership_gone(error: &HttpFailure) -> bool {
    matches!(error.status, Some(403 | 404))
}

/// `local_meta` key recording which server and account an organization's workspace was synced with.
fn org_owner_key(workspace_id: &str) -> String {
    format!("org_owner:{workspace_id}")
}

/// The value recorded for a workspace synced against this server (API origin) as this account.
fn org_owner_value(api: &str, user_id: &str) -> String {
    format!("{api}|{user_id}")
}

/// Whether a workspace's unsent changes may be pushed to this server with this account's token: only when it was
/// recorded as belonging to exactly this server and account. A workspace without a record (adopted before records
/// existed) counts as this account's when the account this device last synced as is the same one; the server it
/// belongs to was not recorded then. Anything else (other server, other account, nobody known) must never be
/// sent anywhere.
fn may_push_pending(recorded: Option<&str>, previous_user: Option<&str>, api: &str, user_id: &str) -> bool {
    match recorded {
        Some(r) => r == org_owner_value(api, user_id),
        None => previous_user == Some(user_id),
    }
}

/// Whether a workspace missing from the server's list may be dropped: nothing waits to be pushed, or the push
/// worked, or the server says the membership is gone. Otherwise its unsent changes are kept for the next sync.
fn may_drop(had_pending: bool, push: &Result<usize, HttpFailure>) -> bool {
    !had_pending || push.as_ref().is_ok() || push.as_ref().is_err_and(membership_gone)
}

/// Removes the organizations' workspaces on this device that the server no longer lists for this account,
/// with their data. Changes not yet sent are pushed first; a workspace whose push fails for another reason than
/// a lost membership stays until the next sync. The person is told how many changes could not be sent and are gone. If the person was working in one, they are taken back to their
/// personal workspace first.
async fn drop_gone_workspaces(
    app: &AppHandle,
    api: &str,
    token: &str,
    user_id: &str,
    previous_user: Option<&str>,
    listed: &[ServerWorkspace],
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let local = state.core.workspaces().await.map_err(|e| e.to_string())?;
    let mut removed = false;
    for w in local.iter().filter(|w| w.kind == "org") {
        if listed.iter().any(|s| s.id == w.id) {
            continue;
        }
        let scope = state.core.scoped(&w.id, user_id);
        let had_pending = !scope.sync_outbox(1).await.map_err(|e| e.to_string())?.is_empty();
        let recorded = state
            .core
            .get_meta(&org_owner_key(&w.id))
            .await
            .map_err(|e| e.to_string())?;
        let mut refused = 0;
        // Unsent changes of a workspace that belongs to another server or account are dropped, never sent here.
        if had_pending && may_push_pending(recorded.as_deref(), previous_user, api, user_id) {
            if recorded.is_none() {
                state
                    .core
                    .set_meta(&org_owner_key(&w.id), &org_owner_value(api, user_id))
                    .await
                    .map_err(|e| e.to_string())?;
            }
            let push = push_all(&scope, api, token, &w.id, &mut refused).await;
            if !may_drop(true, &push) {
                continue;
            }
        }
        if state.data().ctx().workspace_id == w.id {
            crate::workspaces::go_personal(app).await;
        }
        if let Some(unsent) = state
            .core
            .drop_org_workspace(&w.id)
            .await
            .map_err(|e| e.to_string())?
        {
            removed = true;
            tell_discarded(app, Some(&w.name), usize::try_from(unsent).unwrap_or(0) + refused);
        }
    }
    if removed {
        // A workspace is gone: so are the rights that were cached for its organization.
        crate::mcp::orgrights::forget(app);
        crate::workspaces::workspace_changed(app).await;
    }
    Ok(())
}

/// What to say when changes were lost with an organization's workspace: title and text, or nothing if none were.
fn discarded_notice(german: bool, workspace: Option<&str>, count: usize) -> Option<(String, String)> {
    if count == 0 {
        return None;
    }
    let workspace = workspace.unwrap_or(if german {
        "einer Organisation"
    } else {
        "an organization"
    });
    Some(if german {
        (
            "Organisation entfernt".into(),
            format!(
                "{count} nicht gesendete Änderung(en) in „{workspace}“ wurden verworfen: Du hast keinen Zugriff mehr."
            ),
        )
    } else {
        (
            "Organization removed".into(),
            format!("{count} unsent change(s) in \"{workspace}\" were discarded: you no longer have access."),
        )
    })
}

fn tell_discarded(app: &AppHandle, workspace: Option<&str>, count: usize) {
    let german = app.state::<AppState>().settings().language() == "de";
    if let Some((title, body)) = discarded_notice(german, workspace, count) {
        let _ = app.notification().builder().title(title).body(body).show();
    }
}

/// Who the sign-in token is for.
fn syncing_user(token: &str) -> Result<account::AccountUser, String> {
    account::user_from_token(token)
        .ok_or_else(|| "the sign-in could not be read; sign out and sign in again".into())
}

/// The organizations' shared workspaces the server lists for this account,
/// recorded on this device, each with a handle that acts in it as the
/// account (whose id is the token's subject).
async fn adopt_shared_workspaces(
    app: &AppHandle,
    api: &str,
    token: &str,
    issuer: &str,
    personal: &str,
) -> Result<FeedWorkspaces, String> {
    let mut found = FeedWorkspaces {
        personal: personal.to_string(),
        shared: Vec::new(),
        others: Vec::new(),
    };
    let user = syncing_user(token)?;
    let (url, tok) = (format!("{api}/v1/workspaces"), token.to_string());
    let list = tauri::async_runtime::spawn_blocking(move || get_json(&url, &tok))
        .await
        .map_err(|e| e.to_string())??;
    let core = &app.state::<AppState>().core;
    // Which account the shared workspaces belonged to until now: read before it is overwritten below.
    let previous_user = core
        .get_meta(crate::workspaces::ACCOUNT_USER_KEY)
        .await
        .map_err(|e| e.to_string())?;
    // Another account than before: the rights cached for the old one must not outlive it.
    if previous_user.as_deref() != Some(user.id.as_str()) {
        crate::mcp::orgrights::forget(app);
    }
    // Which account the shared workspaces belong to, for switching offline.
    core.set_meta(crate::workspaces::ACCOUNT_USER_KEY, &user.id)
        .await
        .map_err(|e| e.to_string())?;
    // The departments, for the policies that apply to this person.
    let groups = serde_json::to_string(&account::groups_from_token(token)).map_err(|e| e.to_string())?;
    core.set_meta(zeima_core::ACCOUNT_GROUPS_KEY, &groups)
        .await
        .map_err(|e| e.to_string())?;
    let listed = serde_json::from_value::<Vec<ServerWorkspace>>(list)
        .map_err(|e| format!("the server's answer: {e}"))?;
    // Only after a good answer: organizations the person left, or was removed from, vanish with their data.
    drop_gone_workspaces(app, api, token, &user.id, previous_user.as_deref(), &listed).await?;
    // Changes that waited for this account's return, of an organization it has since lost.
    let ids: Vec<&str> = listed.iter().map(|w| w.id.as_str()).collect();
    let orphaned = core.sync_discard_orphans(&ids).await.map_err(|e| e.to_string())?;
    tell_discarded(app, None, orphaned);
    for w in listed {
        let Some(org_id) = w.org_id.as_deref().filter(|_| w.kind == "org") else {
            if w.id != personal {
                found.others.push(w.id);
            }
            continue;
        };
        let name = user
            .name
            .clone()
            .or(user.email.clone())
            .unwrap_or_else(|| "Me".into());
        core.adopt_org_workspace(&w.id, org_id, &w.name, &user.id, &name)
            .await
            .map_err(|e| e.to_string())?;
        core.set_meta(&org_owner_key(&w.id), &org_owner_value(api, &user.id))
            .await
            .map_err(|e| e.to_string())?;
        core.set_org_identity(&w.id, account::identity_from_token(token, issuer).as_deref())
            .await
            .map_err(|e| e.to_string())?;
        found.shared.push((w.id.clone(), core.scoped(&w.id, &user.id)));
    }
    Ok(found)
}

/// One sync: push, then pull. Returns the number of changes sent.
async fn sync_once(app: &AppHandle) -> Result<Option<usize>, String> {
    let Some((server, token)) = account::current_token(app).await? else {
        return Ok(None);
    };
    let probe = server.clone();
    let (discovery, _) = tauri::async_runtime::spawn_blocking(move || discover(&probe))
        .await
        .map_err(|e| e.to_string())??;
    let api = discovery.api_url.trim_end_matches('/').to_string();
    let core = &app.state::<AppState>().core;
    // First of all, before anything is sent or overwrites what says who was here: unsent changes of another account
    // are held back, and after a change of account (or server) the feed starts from the beginning and the personal
    // workspace is looked up again.
    // Without knowing who is signed in nothing is sent (it might be somebody else's) and nothing pulled (the
    // organizations' rows could not be placed).
    let user = syncing_user(&token)?;
    let previous = core
        .get_meta(crate::workspaces::ACCOUNT_USER_KEY)
        .await
        .map_err(|e| e.to_string())?;
    let issuer = account::issuer_from_token(&token).unwrap_or_default();
    let account = SyncAccount {
        api: &api,
        user: &user.id,
        issuer: &issuer,
    };
    core.sync_use_account(account, previous.as_deref())
        .await
        .map_err(|e| e.to_string())?;
    if core.get_meta(JOIN_PENDING_KEY).await.ok().flatten().as_deref() == Some("1") {
        return Err(JOIN_NEEDED.into());
    }
    refresh_entitlement(app, &api, &token).await;
    if !crate::license::has_feature(app, "sync").await {
        return Err("syncing is not part of your plan".into());
    }
    let (workspace_id, created) = server_workspace(app, &api, &server, &token).await?;

    // The first time this device meets this server: a device that already has
    // data and finds data on the server must not guess how to put them together.
    let marker = format!("{server}|{workspace_id}");
    if core
        .get_meta(JOINED_KEY)
        .await
        .map_err(|e| e.to_string())?
        .as_deref()
        != Some(marker.as_str())
    {
        let has_local_data = !core.sync_outbox(1).await.map_err(|e| e.to_string())?.is_empty();
        if created || !has_local_data {
            core.set_meta(JOINED_KEY, &marker)
                .await
                .map_err(|e| e.to_string())?;
        } else {
            core.set_meta(JOIN_PENDING_KEY, "1")
                .await
                .map_err(|e| e.to_string())?;
            return Err(JOIN_NEEDED.into());
        }
    }

    // Organizations' shared workspaces: one handle on each, acting as the account.
    let found = adopt_shared_workspaces(app, &api, &token, &discovery.issuer, &workspace_id).await?;
    let shared = &found.shared;
    // The usual week sets the coming days that have no location yet.
    for (_, scope) in shared {
        if let Ok(today) = scope.today() {
            let _ = scope
                .apply_location_pattern(today, today + chrono::Duration::days(7))
                .await;
        }
    }
    // Refusals are listed with the sync conflicts.
    let mut refused = 0;
    let mut sent = push_all(core, &api, &token, &workspace_id, &mut refused).await?;
    for (id, scope) in shared {
        sent += push_all(scope, &api, &token, id, &mut refused).await?;
    }
    let mut feed = ServerFeed {
        app,
        api: &api,
        token: &token,
        issuer: &discovery.issuer,
        personal: &workspace_id,
    };
    let pulled = core.sync_pull(&mut feed, found).await.map_err(|e| e.0)?;
    if pulled > 0 {
        adopt_synced_settings(app).await;
        reload_windows(app).await;
    }
    Ok(Some(sent))
}

/// Runs a sync if signed in, remembering the outcome for `sync_status`.
pub async fn run(app: &AppHandle) -> Result<usize, String> {
    let _guard = lock_async().lock().await;
    last().lock().unwrap_or_else(|e| e.into_inner()).syncing = true;
    let _ = SyncChanged.emit(app);
    let result = sync_once(app).await;
    let now = app.state::<AppState>().core.now_ms();
    {
        let mut last = last().lock().unwrap_or_else(|e| e.into_inner());
        last.syncing = false;
        match &result {
            // Not signed in: nothing was synced, and nothing went wrong.
            Ok(None) => last.error = None,
            Ok(Some(_)) => {
                last.at = Some(now);
                last.error = None;
            }
            Err(e) => last.error = Some(e.clone()),
        }
    }
    let _ = SyncChanged.emit(app);
    result.map(|sent| sent.unwrap_or(0))
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    /// Changes not yet sent.
    #[specta(type = specta_typescript::Number)]
    pub pending: i64,
    #[specta(type = Option<specta_typescript::Number>)]
    pub last_synced_at: Option<i64>,
    pub last_error: Option<String>,
    /// What the error means, for a message in words.
    pub last_error_kind: Option<SyncErrorKind>,
    /// A sync is running right now.
    pub syncing: bool,
    /// Server changes that could not be applied here.
    #[specta(type = specta_typescript::Number)]
    pub conflicts: i64,
    /// This device and the account both have data: the user has to choose
    /// (`sync_join`) before syncing starts.
    pub join_choice: bool,
}

#[tauri::command]
#[specta::specta]
pub async fn sync_status(app: AppHandle) -> CmdResult<SyncStatus> {
    let core = &app.state::<AppState>().core;
    let pending = core.sync_pending().await?;
    let conflicts = core.sync_conflict_count().await?;
    let join_choice = core.get_meta(JOIN_PENDING_KEY).await?.as_deref() == Some("1");
    let last = last().lock().unwrap_or_else(|e| e.into_inner());
    Ok(SyncStatus {
        pending,
        last_synced_at: last.at,
        last_error: if join_choice { None } else { last.error.clone() },
        last_error_kind: if join_choice {
            None
        } else {
            last.error.as_deref().map(classify)
        },
        syncing: last.syncing,
        conflicts,
        join_choice,
    })
}

/// A server change that could not be written on this device.
#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConflictView {
    /// `project`, `tag`, `time_entry`, …
    pub table: String,
    pub row_id: String,
    /// The server's name for the row, if it has one.
    pub name: Option<String>,
    pub message: String,
    #[specta(type = specta_typescript::Number)]
    pub at: i64,
}

#[tauri::command]
#[specta::specta]
pub async fn sync_conflicts(app: AppHandle) -> CmdResult<Vec<ConflictView>> {
    let conflicts = app.state::<AppState>().core.sync_conflicts().await?;
    Ok(conflicts
        .into_iter()
        .map(|c| ConflictView {
            table: c.table,
            row_id: c.row_id,
            name: c.name,
            message: c.message,
            at: c.at,
        })
        .collect())
}

/// One field of a conflicting row, ready to show.
#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConflictField {
    pub field: String,
    /// The account's value.
    pub server: String,
    /// This device's value; `None` when the row does not exist here.
    pub local: Option<String>,
    /// The two differ (or there is no local row).
    pub differs: bool,
}

/// A value as text: strings plain, empty as a dash, structures as compact JSON.
fn show(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => "—".into(),
        serde_json::Value::String(s) if s.is_empty() => "—".into(),
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// The account's version of a conflicting row next to this device's.
#[tauri::command]
#[specta::specta]
pub async fn sync_conflict_details(
    app: AppHandle,
    table: String,
    row_id: String,
) -> CmdResult<Vec<ConflictField>> {
    let fields = app
        .state::<AppState>()
        .core
        .sync_conflict_compare(&table, &row_id)
        .await?;
    Ok(fields
        .into_iter()
        .map(|f| {
            // SQLite keeps booleans as 0/1.
            let local = f.local.map(|l| match (&f.server, &l) {
                (serde_json::Value::Bool(_), serde_json::Value::Number(n)) => {
                    serde_json::Value::Bool(n.as_i64() == Some(1))
                }
                _ => l,
            });
            let differs = local.as_ref().is_none_or(|l| *l != f.server);
            ConflictField {
                field: f.field,
                server: show(&f.server),
                local: local.as_ref().map(show),
                differs,
            }
        })
        .collect())
}

/// Tries the server's version again; true if it was written.
#[tauri::command]
#[specta::specta]
pub async fn sync_retry_conflict(app: AppHandle, table: String, row_id: String) -> CmdResult<bool> {
    let written = app
        .state::<AppState>()
        .core
        .sync_retry_conflict(&table, &row_id)
        .await?;
    if written {
        reload_windows(&app).await;
    }
    Ok(written)
}

/// Gives up on a conflict; the local row stays as it is.
#[tauri::command]
#[specta::specta]
pub async fn sync_dismiss_conflict(app: AppHandle, table: String, row_id: String) -> CmdResult<()> {
    app.state::<AppState>()
        .core
        .sync_dismiss_conflict(&table, &row_id)
        .await?;
    Ok(())
}

/// How a device that already has data joins an account that has data too.
#[derive(Debug, Clone, Copy, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum JoinStrategy {
    /// Replace this device's data with the account's. Anything only here is lost.
    ReplaceLocal,
    /// Keep both. Items that exist on both sides (the same alias or name) are
    /// reported as conflicts to sort out.
    Merge,
}

/// Settles the choice and syncs.
#[tauri::command]
#[specta::specta]
pub async fn sync_join(app: AppHandle, strategy: JoinStrategy) -> CmdResult<SyncStatus> {
    let core = &app.state::<AppState>().core;
    if core.get_meta(JOIN_PENDING_KEY).await?.as_deref() != Some("1") {
        return sync_status(app).await;
    }
    if matches!(strategy, JoinStrategy::ReplaceLocal) {
        core.sync_wipe_local().await?;
    }
    let marker = core.get_meta(WORKSPACE_KEY).await?.unwrap_or_default();
    core.set_meta(JOINED_KEY, &marker).await?;
    core.set_meta(JOIN_PENDING_KEY, "").await?;
    if matches!(strategy, JoinStrategy::ReplaceLocal) {
        reload_windows(&app).await;
    }
    sync_now(app).await
}

/// Syncs now. Returns the status afterwards.
#[tauri::command]
#[specta::specta]
pub async fn sync_now(app: AppHandle) -> CmdResult<SyncStatus> {
    run(&app).await.map_err(|e| CmdError::other("sync", e))?;
    sync_status(app).await
}

// --------------------------------------------------------------------------
// "Changes available" channel
// --------------------------------------------------------------------------

/// `https://host` → `wss://host`.
fn websocket_url(api: &str, device_id: &str) -> String {
    let base = api.trim_end_matches('/');
    let base = if let Some(rest) = base.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = base.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        base.to_string()
    };
    format!("{base}/v1/sync/events?deviceId={device_id}")
}

/// Holds one connection open until it drops. Each "changes" message syncs
/// at once. Returns when the server closes the connection (for example when
/// the token expired) or it fails.
async fn listen_once(app: &AppHandle) -> Result<(), String> {
    use futures_util::StreamExt;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::Message;

    let Some((server, token)) = account::current_token(app).await? else {
        return Err("not signed in".into());
    };
    let probe = server.clone();
    let (discovery, _) = tauri::async_runtime::spawn_blocking(move || discover(&probe))
        .await
        .map_err(|e| e.to_string())??;
    let device_id = app.state::<AppState>().core.ctx().device_id.clone();
    let mut request = websocket_url(&discovery.api_url, &device_id)
        .into_client_request()
        .map_err(|e| e.to_string())?;
    request.headers_mut().insert(
        "Authorization",
        format!("Bearer {token}")
            .parse()
            .map_err(|_| "invalid token".to_string())?,
    );
    let (mut socket, _) = crate::http::connect_websocket(request).await?;
    // Connected, with a fresh token: catch up on whatever happened while this
    // device was not listening (the start, a restored or refreshed sign-in, a
    // dropped connection). A failed run shows in the sync status.
    if let Err(err) = run(app).await {
        eprintln!("sync failed: {err}");
    }
    while let Some(message) = socket.next().await {
        match message.map_err(|e| e.to_string())? {
            Message::Text(text) if text.as_str().contains("\"changes\"") => {
                if let Err(err) = run(app).await {
                    eprintln!("sync failed: {err}");
                }
            }
            Message::Text(text) if text.as_str().contains("\"presence\"") => {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(text.as_str()) {
                    if let Some(org_id) = value.get("orgId").and_then(|v| v.as_str()) {
                        let _ = crate::events::PresenceChanged {
                            org_id: org_id.into(),
                        }
                        .emit(app);
                    }
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
    Ok(())
}

/// Keeps the "changes available" connection up while signed in, reconnecting
/// with a fresh token and a growing pause after failures. The minute timer in
/// `background.rs` still syncs if this channel is down.
pub fn spawn_listener(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut pause = Duration::from_secs(5);
        loop {
            // How long to wait before the next try. Random, so that many devices
            // cut off at once (a server restart) do not all come back together.
            let delay = match listen_once(&app).await {
                // Closed normally (the server asked us to go): back soon, after 0-3 s.
                Ok(()) => {
                    pause = Duration::from_secs(5);
                    jitter(RECONNECT_SPREAD)
                }
                // Failed: full jitter, a random time up to the growing pause.
                Err(_) => {
                    pause = (pause * 2).min(Duration::from_secs(120));
                    jitter(pause)
                }
            };
            // A sign-in ends the wait: no minutes of silence after logging in.
            tokio::select! {
                () = tokio::time::sleep(delay) => {}
                () = LISTENER_WAKE.notified() => pause = Duration::from_secs(5),
            }
        }
    });
}

/// The spread of the first reconnect after the server closed the connection.
const RECONNECT_SPREAD: Duration = Duration::from_secs(3);

/// A random duration from zero up to and including `max`.
fn jitter(max: Duration) -> Duration {
    let mut buf = [0u8; 8];
    if getrandom::fill(&mut buf).is_err() {
        return max;
    }
    let millis = max.as_millis() as u64;
    Duration::from_millis(u64::from_le_bytes(buf) % (millis + 1))
}

/// The longest the app waits for the last sync before it quits.
const EXIT_SYNC_LIMIT: Duration = Duration::from_secs(8);

/// Called when the app is asked to quit: syncs one last time (at most
/// `EXIT_SYNC_LIMIT`, so an unreachable server cannot keep it open), then quits
/// with `code`. Returns true when the quit has to wait for that; false when
/// this is the quit that follows it.
pub fn before_exit(app: &AppHandle, code: i32) -> bool {
    static EXITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if EXITING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return false;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match tokio::time::timeout(EXIT_SYNC_LIMIT, run(&app)).await {
            Ok(Err(err)) => eprintln!("sync on quit failed: {err}"),
            Err(_) => eprintln!("sync on quit took too long, quitting"),
            Ok(Ok(_)) => {}
        }
        // The process does not end in the middle of a notification button's action. Never released.
        #[cfg(mobile)]
        std::mem::forget(crate::timer_notice::ACTION.lock().await);
        app.exit(code);
    });
    true
}

static LISTENER_WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Right after a sign-in: syncs now and lets the "changes available" channel
/// connect without waiting out its pause.
#[cfg_attr(mobile, allow(dead_code))]
pub fn after_sign_in(app: &AppHandle) {
    LISTENER_WAKE.notify_one();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(err) = run(&app).await {
            eprintln!("sync failed: {err}");
        }
    });
}

// --------------------------------------------------------------------------
// Sending soon after a change
// --------------------------------------------------------------------------

/// How often to look for unsent changes.
const WATCH_EVERY: Duration = Duration::from_secs(3);
/// After a failed run, wait this long before trying again from here (the
/// minute timer in `background.rs` keeps trying anyway).
const RETRY_AFTER_ERROR: Duration = Duration::from_secs(30);

/// Sends changes a few seconds after they are made instead of at the next
/// minute tick. It waits until the number of unsent changes has stopped
/// growing, so a burst of edits goes out as one batch. Does nothing while
/// signed out.
pub fn spawn_push_watcher(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut seen: i64 = 0;
        let mut hold_until = tokio::time::Instant::now();
        loop {
            tokio::time::sleep(WATCH_EVERY).await;
            if tokio::time::Instant::now() < hold_until {
                continue;
            }
            let core = &app.state::<AppState>().core;
            let pending = core.sync_pending().await.unwrap_or(0);
            if pending == 0 {
                seen = 0;
                continue;
            }
            // Wait for a quiet moment: the same count twice in a row.
            if pending != seen {
                seen = pending;
                continue;
            }
            seen = 0;
            if run(&app).await.is_err() {
                hold_until = tokio::time::Instant::now() + RETRY_AFTER_ERROR;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_phone_keeps_the_token_off_plain_http_and_redirects() {
        let body = serde_json::json!({});
        crate::http::tests::check_bearer_call(|url| super::get_json(url, "t").is_ok());
        crate::http::tests::check_bearer_call(|url| super::post_json(url, "t", &body).is_ok());
    }

    use super::*;

    #[test]
    fn jitter_stays_within_its_bound() {
        assert_eq!(jitter(Duration::ZERO), Duration::ZERO);
        for _ in 0..200 {
            assert!(jitter(Duration::from_secs(3)) <= Duration::from_secs(3));
        }
    }

    #[test]
    fn errors_are_sorted_into_what_the_user_can_do_about_them() {
        assert_eq!(classify("syncing is not part of your plan"), SyncErrorKind::Plan);
        assert_eq!(
            classify("could not reach the server: Connection Failed: tcp connect error"),
            SyncErrorKind::Offline
        );
        assert_eq!(classify("io: timed out reading response"), SyncErrorKind::Offline);
        assert_eq!(
            classify("this server needs Zeima 1.2.0 or newer; please update the app"),
            SyncErrorKind::UpdateNeeded
        );
        assert_eq!(classify("the server answered 500: oops"), SyncErrorKind::Server);
    }

    #[test]
    fn a_gone_workspace_with_unsent_changes_is_dropped_only_when_the_membership_is_gone() {
        let failed = |status: Option<u16>, m: &str| {
            Err::<usize, HttpFailure>(HttpFailure {
                status,
                message: m.to_string(),
            })
        };
        // Nothing to push: dropped as before.
        assert!(may_drop(false, &Ok(0)));
        // Pushed: dropped.
        assert!(may_drop(true, &Ok(3)));
        // Membership really gone, decided by the status and not by the text.
        assert!(may_drop(true, &failed(Some(403), "forbidden")));
        assert!(may_drop(true, &failed(Some(404), "not found")));
        assert!(!may_drop(
            true,
            &failed(None, "the server answered 403: forged text")
        ));
        // Passing failures keep the data.
        assert!(!may_drop(true, &failed(Some(500), "oops")));
        assert!(!may_drop(true, &failed(None, "could not reach the server")));
        assert!(!may_drop(true, &failed(Some(401), "expired")));
    }

    #[test]
    fn unsent_changes_are_pushed_only_to_the_server_and_account_they_belong_to() {
        let owner = org_owner_value("https://a.example/api", "user-1");
        let a = "https://a.example/api";
        assert!(may_push_pending(Some(&owner), None, a, "user-1"));
        // Another server or another account: never pushed, whatever the last account was.
        assert!(!may_push_pending(
            Some(&owner),
            Some("user-1"),
            "https://b.example/api",
            "user-1"
        ));
        assert!(!may_push_pending(Some(&owner), Some("user-1"), a, "user-2"));
        // No record and no known previous account: never pushed.
        assert!(!may_push_pending(None, None, a, "user-1"));
    }

    #[test]
    fn a_workspace_adopted_before_records_existed_is_pushed_for_the_same_account_only() {
        let a = "https://a.example/api";
        assert!(may_push_pending(None, Some("user-1"), a, "user-1"));
        assert!(!may_push_pending(None, Some("user-2"), a, "user-1"));
        assert!(!may_push_pending(None, None, a, "user-1"));
    }

    #[test]
    fn a_token_that_names_nobody_is_an_error_not_an_empty_sync() {
        for token in ["", "garbage", "a.b.c", "a.eyJpc3MiOiJ4In0.c"] {
            assert!(
                syncing_user(token).is_err_and(|e| e.contains("sign in again")),
                "{token}"
            );
        }
        // {"sub":"u1","iss":"https://id.example/realms/zeima"}
        let token = "a.eyJzdWIiOiJ1MSIsImlzcyI6Imh0dHBzOi8vaWQuZXhhbXBsZS9yZWFsbXMvemVpbWEifQ.c";
        assert_eq!(syncing_user(token).unwrap().id, "u1");
        assert_eq!(
            account::issuer_from_token(token).as_deref(),
            Some("https://id.example/realms/zeima")
        );
    }

    #[test]
    fn discarded_changes_are_told_only_when_there_are_some() {
        assert_eq!(discarded_notice(false, Some("Acme"), 0), None);
        assert_eq!(discarded_notice(true, Some("Acme"), 0), None);
        let (_, en) = discarded_notice(false, Some("Acme"), 3).unwrap();
        assert!(en.starts_with("3 unsent change(s) in \"Acme\""));
        let (_, de) = discarded_notice(true, Some("Acme"), 1).unwrap();
        assert!(de.starts_with("1 nicht gesendete") && de.contains("Acme"));
    }

    #[test]
    fn the_channel_url_follows_the_api_scheme() {
        assert_eq!(
            websocket_url("https://zeima.example.com/", "dev-1"),
            "wss://zeima.example.com/v1/sync/events?deviceId=dev-1"
        );
        assert_eq!(
            websocket_url("http://localhost:3000", "dev-1"),
            "ws://localhost:3000/v1/sync/events?deviceId=dev-1"
        );
    }
}
