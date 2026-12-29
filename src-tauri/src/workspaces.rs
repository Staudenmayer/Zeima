//! Which workspace the person is working in: their personal one or an
//! organization's shared one (SPEC §5.9). The data commands follow
//! `AppState::data()`; settings, backups, sync and addons stay personal.
//! Only one timer runs at a time, across workspaces.

use std::sync::Arc;

use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, Manager, State};
use zeima_core::Core;

use crate::commands::{changed, CmdError, CmdResult};
use crate::events::DataKind;
use crate::state::AppState;

/// `local_meta`: the Keycloak account the shared workspaces are used as.
pub const ACCOUNT_USER_KEY: &str = "account_user_id";
/// `local_meta`: the workspace the person last worked in.
const ACTIVE_KEY: &str = "active_workspace";

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceView {
    pub id: String,
    /// `personal` or `org`.
    pub kind: String,
    pub name: String,
    pub org_id: Option<String>,
    pub active: bool,
}

/// A handle on `workspace_id`: the personal core itself, or a scoped one for
/// an organization's workspace.
async fn open(core: &Arc<Core>, workspace_id: &str) -> Result<Option<Arc<Core>>, CmdError> {
    if workspace_id == core.ctx().workspace_id {
        return Ok(Some(core.clone()));
    }
    let known = core
        .workspaces()
        .await?
        .into_iter()
        .any(|w| w.id == workspace_id && w.kind == "org");
    if !known {
        return Ok(None);
    }
    let Some(user) = core.get_meta(ACCOUNT_USER_KEY).await? else {
        return Err(CmdError::other(
            "signed_out",
            "sign in and sync once to work in an organization",
        ));
    };
    Ok(Some(Arc::new(core.scoped(workspace_id, &user))))
}

#[tauri::command]
#[specta::specta]
pub async fn workspace_list(state: State<'_, AppState>) -> CmdResult<Vec<WorkspaceView>> {
    let active = state.data().ctx().workspace_id.clone();
    Ok(state
        .core
        .workspaces()
        .await?
        .into_iter()
        .map(|w| WorkspaceView {
            active: w.id == active,
            id: w.id,
            kind: w.kind,
            name: w.name,
            org_id: w.org_id,
        })
        .collect())
}

/// Every workspace the person can track time in, each as a handle.
async fn all(state: &AppState) -> Vec<Arc<Core>> {
    cores_of(&state.core).await
}

/// [`all_cores`] starting from the personal core (the add-on host has no app state in tests).
pub async fn cores_of(personal: &Arc<Core>) -> Vec<Arc<Core>> {
    try_cores_of(personal)
        .await
        .unwrap_or_else(|_| vec![personal.clone()])
}

/// [`cores_of`] that says so when the workspaces cannot be read.
async fn try_cores_of(personal: &Arc<Core>) -> zeima_core::Result<Vec<Arc<Core>>> {
    let mut cores = vec![personal.clone()];
    if let Some(user) = personal.get_meta(ACCOUNT_USER_KEY).await? {
        cores.extend(
            personal
                .workspaces()
                .await?
                .into_iter()
                .filter(|w| w.kind == "org")
                .map(|w| Arc::new(personal.scoped(&w.id, &user))),
        );
    }
    Ok(cores)
}

/// The stored active workspace id, or "" for the personal one.
pub async fn stored_active(personal: &Core) -> zeima_core::Result<String> {
    Ok(personal.get_meta(ACTIVE_KEY).await?.unwrap_or_default())
}

/// [`cores_of`], with `active` first (the order [`running_core`] looks in). A read error is passed on: a
/// workspace that is missing from the list would look like one without a timer.
pub async fn cores_active_first(personal: &Arc<Core>, active: &str) -> zeima_core::Result<Vec<Arc<Core>>> {
    let mut cores = try_cores_of(personal).await?;
    if let Some(i) = cores.iter().position(|c| c.ctx().workspace_id == active) {
        cores[..=i].rotate_right(1);
    }
    Ok(cores)
}

/// The organizations' workspaces whose data belongs to the signed-in account `identity`
/// (`<issuer origin>|<user id>`): the app acts in them as that user and they were listed for that very sign-in.
/// What add-ons may be given; [`cores_of`] is the app's own view, which outlives a sign-out.
#[cfg_attr(mobile, allow(dead_code))]
pub async fn identity_cores(personal: &Arc<Core>, identity: &str) -> Vec<Arc<Core>> {
    let Some((_, user)) = identity.split_once('|') else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for core in cores_of(personal).await {
        let ctx = core.ctx();
        if ctx.shared
            && ctx.user_id == user
            && matches!(personal.org_identity(&ctx.workspace_id).await, Ok(Some(i)) if i == identity)
        {
            out.push(core);
        }
    }
    out
}

/// Where the running timer is: the active workspace if it runs there, else
/// whichever workspace has one, else the active workspace. Tray, auto-pause
/// and the daily limit follow this, so they work for organization timers too.
pub async fn running_core(state: &AppState) -> Arc<Core> {
    let active = state.data();
    if !matches!(
        active.timer_state().await,
        Ok(zeima_core::model::TimerState::Idle) | Err(_)
    ) {
        return active;
    }
    for core in all(state).await {
        if !matches!(
            core.timer_state().await,
            Ok(zeima_core::model::TimerState::Idle) | Err(_)
        ) {
            return core;
        }
    }
    active
}

/// Every workspace the person can track time in (for work that looks at all of them).
pub async fn all_cores(state: &AppState) -> Vec<Arc<Core>> {
    all(state).await
}

/// Stops the timer of every workspace but the active one: one timer at a time.
pub async fn stop_other_timers(state: &AppState) -> zeima_core::Result<bool> {
    stop_timers_but(state, &state.data().ctx().workspace_id).await
}

/// Like [`stop_other_timers`] for a timer started in `keep`, which need not be the active workspace.
#[cfg_attr(mobile, allow(dead_code))]
pub async fn stop_other_timers_of(state: &AppState, keep: &Core) -> zeima_core::Result<bool> {
    stop_timers_but(state, &keep.ctx().workspace_id).await
}

async fn stop_timers_but(state: &AppState, current: &str) -> zeima_core::Result<bool> {
    let mut stopped = false;
    for core in all(state).await {
        if core.ctx().workspace_id == current {
            continue;
        }
        if !matches!(core.timer_state().await?, zeima_core::model::TimerState::Idle) {
            core.stop_timer().await?;
            stopped = true;
        }
    }
    Ok(stopped)
}

#[tauri::command]
#[specta::specta]
pub async fn workspace_switch(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<()> {
    let Some(core) = open(&state.core, &id).await? else {
        return Err(CmdError::other(
            "not_found",
            "this workspace is not on this device",
        ));
    };
    let personal = core.ctx().workspace_id == state.core.ctx().workspace_id;
    state.set_active(if personal { None } else { Some(core) });
    state
        .core
        .set_meta(ACTIVE_KEY, if personal { "" } else { &id })
        .await?;
    workspace_changed(&app).await;
    Ok(())
}

/// Everything on screen belongs to another workspace now.
pub async fn workspace_changed(app: &AppHandle) {
    changed(
        app,
        &[
            DataKind::Activity,
            DataKind::Project,
            DataKind::Tag,
            DataKind::Entry,
            DataKind::CostCenter,
            DataKind::Work,
        ],
    )
    .await;
}

/// Back to the personal workspace, for when the account is gone: signing out
/// (or choosing another server) must not leave the person in an organization's
/// workspace they can no longer open. Does nothing if they are in their own.
pub async fn go_personal(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.data().ctx().workspace_id == state.core.ctx().workspace_id {
        return;
    }
    state.set_active(None);
    let _ = state.core.set_meta(ACTIVE_KEY, "").await;
    workspace_changed(app).await;
}

/// Goes back to the workspace the person last worked in.
pub fn restore(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let Ok(Some(id)) = state.core.get_meta(ACTIVE_KEY).await else {
            return;
        };
        if id.is_empty() {
            return;
        }
        if let Ok(Some(core)) = open(&state.core, &id).await {
            state.set_active(Some(core));
        }
    });
}
