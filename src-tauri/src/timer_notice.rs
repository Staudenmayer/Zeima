//! The running timer on a system surface (on Android: an ongoing notification with Pause, Resume and Stop). What it
//! shows and what its buttons do is decided here, platform-neutral; the platform only draws it and reports taps,
//! with or without the app running.

use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use tauri::{AppHandle, Manager};
use zeima_core::clock::{Clock, SystemClock};
use zeima_core::model::TimerState;
use zeima_core::{Core, Error};

use crate::events::DataKind;
use crate::settings::AppSettings;
use crate::state::AppState;
use crate::workspaces::{cores_active_first, stored_active};

/// A button's action is answered "not saved" after this long; the system gives a broadcast about ten seconds.
const ACT_LIMIT: Duration = Duration::from_secs(6);
/// The sync after an action.
const SYNC_LIMIT: Duration = Duration::from_secs(8);
/// A tap saved this long after it was made is pointed out to the person.
const LATE_MS: i64 = 60_000;
/// Longest task title or note shown, in characters.
const TEXT_LIMIT: usize = 100;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Pause,
    Resume,
    Stop,
}

impl Op {
    pub fn parse(op: &str) -> Option<Op> {
        match op {
            "pause" => Some(Op::Pause),
            "resume" => Some(Op::Resume),
            "stop" => Some(Op::Stop),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Done,
    /// The timer is no longer where the button was drawn for.
    Unchanged,
    /// A rule does not allow it.
    Refused,
    /// It could not be saved.
    Retry,
}

/// What a system surface shows. Platform-neutral: also the content of a later iOS Live Activity.
#[derive(Clone, PartialEq, Eq, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimerNotice {
    /// "" for a pause that remembers no entry.
    pub entry_id: String,
    pub paused: bool,
    /// Unix ms, the base of the running time.
    pub started_at: i64,
    /// "Activity · Project".
    pub title: String,
    /// Task or note; when paused "Paused · 0:42:10 · task or note".
    pub text: String,
    /// Without names, for a locked screen.
    pub public_title: String,
    pub public_text: String,
    pub toggle_label: String,
    pub stop_label: String,
    pub channel_name: String,
    /// Language and zone, kept by the platform for `lost`.
    pub de: bool,
    pub tz: String,
}

/// One button action, app start-up or app exit at a time.
pub static ACTION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// Reading the state and showing it is one step, so an older state never overwrites a newer one.
static RENDER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static LIVE: OnceLock<AppHandle> = OnceLock::new();
/// Why the last button did not do its job: (entry id, button, `Refused` or `Retry`).
static PROBLEM: Mutex<Option<(String, Op, Outcome)>> = Mutex::new(None);

fn problem() -> std::sync::MutexGuard<'static, Option<(String, Op, Outcome)>> {
    PROBLEM.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn clear_problem() {
    *problem() = None;
}

fn remember(entry_id: &str, op: Op, outcome: Outcome) {
    if matches!(outcome, Outcome::Refused | Outcome::Retry) {
        *problem() = Some((entry_id.to_string(), op, outcome));
    }
}

/// Why `op` did not happen, as a sentence without names.
fn sentence(op: Op, outcome: Outcome, de: bool) -> &'static str {
    let (en, german) = match (outcome, op) {
        (Outcome::Refused, Op::Stop) => (
            "Open Zeima: this entry needs a project or tag before you can stop.",
            "Öffne Zeima: Vor dem Stoppen braucht dieser Eintrag ein Projekt oder einen Tag.",
        ),
        (Outcome::Refused, Op::Resume) => (
            "Could not resume. Open Zeima and start the timer there.",
            "Fortsetzen nicht möglich. Öffne Zeima und starte den Timer dort.",
        ),
        (Outcome::Refused, Op::Pause) => (
            "Could not pause. Open Zeima.",
            "Pausieren nicht möglich. Öffne Zeima.",
        ),
        (_, Op::Pause) => (
            "Could not save your pause. Open Zeima to try again.",
            "Pausieren nicht gespeichert. Öffne Zeima, um es erneut zu versuchen.",
        ),
        (_, Op::Resume) => (
            "Could not save your resume. Open Zeima to try again.",
            "Fortsetzen nicht gespeichert. Öffne Zeima, um es erneut zu versuchen.",
        ),
        (_, Op::Stop) => (
            "Could not save your stop. Open Zeima to try again.",
            "Stoppen nicht gespeichert. Öffne Zeima, um es erneut zu versuchen.",
        ),
    };
    if de {
        german
    } else {
        en
    }
}

/// The app is running: button actions go through it from now on.
#[cfg_attr(desktop, allow(dead_code))]
pub fn set_live(app: &AppHandle) {
    let _ = LIVE.set(app.clone());
}

/// `h:mm:ss`, like the app's running timer.
fn clock(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
}

/// One line of at most [`TEXT_LIMIT`] characters.
fn one_line(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ").chars().take(TEXT_LIMIT).collect()
}

/// What to show for the first of `cores` whose timer is not idle. An error is not "idle": the caller leaves what is
/// shown alone.
pub async fn notice(cores: &[Arc<Core>], de: bool) -> zeima_core::Result<Option<TimerNotice>> {
    let t = |en: &'static str, german: &'static str| if de { german } else { en };
    for core in cores {
        let (entry, entry_id, paused, elapsed) = match core.timer_state().await? {
            TimerState::Idle => continue,
            TimerState::Running { entry } => {
                let id = entry.id.clone();
                (Some(entry), id, false, None)
            }
            TimerState::Paused { pause, resume_entry } => {
                let elapsed = resume_entry
                    .as_ref()
                    .and_then(|e| e.end_at.map(|end| clock(end - e.start_at)));
                (
                    resume_entry,
                    pause.resume_entry_id.unwrap_or_default(),
                    true,
                    elapsed,
                )
            }
        };

        let mut names = Vec::new();
        let mut detail = String::new();
        if let Some(entry) = &entry {
            if let Some(id) = &entry.activity_id {
                names.extend(present(core.get_activity(id).await)?.map(|a| a.name));
            }
            if let Some(id) = &entry.project_id {
                names.extend(present(core.get_project(id).await)?.map(|p| p.name));
            }
            if let Some(id) = &entry.task_id {
                detail =
                    present(core.get_task(id).await)?.map_or_else(String::new, |task| one_line(&task.title));
            }
            if detail.is_empty() {
                detail = one_line(&entry.note);
            }
        }
        let title = if names.is_empty() {
            "Timer".to_string()
        } else {
            one_line(&names.join(" · "))
        };
        let frozen = match &elapsed {
            Some(elapsed) => format!("{} · {elapsed}", t("Paused", "Pausiert")),
            None if paused => t("Paused", "Pausiert").to_string(),
            None => String::new(),
        };
        let mut text = [frozen.as_str(), detail.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let problem = problem()
            .as_ref()
            .filter(|(id, ..)| *id == entry_id)
            .map(|(_, op, outcome)| sentence(*op, *outcome, de));
        if let Some(sentence) = problem {
            text = sentence.to_string();
        }
        let started_at = entry.as_ref().map_or(0, |e| e.start_at);
        return Ok(Some(TimerNotice {
            entry_id,
            paused,
            started_at,
            title,
            text,
            public_title: match problem {
                Some(_) => t("Open Zeima", "Öffne Zeima"),
                None if paused => t("Timer paused", "Timer pausiert"),
                None => t("Timer running", "Timer läuft"),
            }
            .to_string(),
            public_text: match problem {
                Some(sentence) => sentence.to_string(),
                None if elapsed.is_some() => frozen,
                None => String::new(),
            },
            toggle_label: if paused {
                t("Resume", "Fortsetzen")
            } else {
                t("Pause", "Pausieren")
            }
            .to_string(),
            stop_label: t("Stop", "Stoppen").to_string(),
            channel_name: t("Running timer", "Laufender Timer").to_string(),
            de,
            tz: core.default_tz(),
        }));
    }
    Ok(None)
}

/// A missing name is left out; any other error is passed on.
fn present<T>(found: zeima_core::Result<T>) -> zeima_core::Result<Option<T>> {
    match found {
        Ok(value) => Ok(Some(value)),
        Err(Error::NotFound { .. }) => Ok(None),
        Err(err) => Err(err),
    }
}

/// Does what a button asks, at the time it was tapped, if the timer is still on the entry the button was drawn for.
/// Doing it a second time changes nothing.
///
/// Stop also counts for the entry that resuming that one created, if it was tapped after that: the notification
/// still showed the paused entry. Pause does not: a repeated tap would pause the new entry.
pub async fn apply(cores: &[Arc<Core>], op: Op, entry_id: &str, at: i64) -> Outcome {
    let (core, target) = match find(cores, op, entry_id, at).await {
        Ok(Some(found)) => found,
        Ok(None) => return Outcome::Unchanged,
        Err(err) => {
            let outcome = failed(op, &err);
            remember(entry_id, op, outcome);
            return outcome;
        }
    };
    let core = core.at(at);
    let expect = Some((!target.is_empty()).then_some(target.as_str()));
    let done = match op {
        Op::Pause => core.pause_timer_expecting(expect).await.map(drop),
        Op::Resume => core.resume_timer_expecting(expect).await.map(drop),
        Op::Stop => core.stop_timer_expecting(expect, true).await.map(drop),
    };
    match done {
        Ok(()) => Outcome::Done,
        Err(err) => {
            let outcome = failed(op, &err);
            remember(&target, op, outcome);
            outcome
        }
    }
}

/// The workspace and timer entry the tap is for.
async fn find<'a>(
    cores: &'a [Arc<Core>],
    op: Op,
    entry_id: &str,
    at: i64,
) -> zeima_core::Result<Option<(&'a Arc<Core>, String)>> {
    let mut resumed = None;
    for core in cores {
        match core.timer_state().await? {
            TimerState::Idle => {}
            TimerState::Running { entry } => {
                if entry.id == entry_id {
                    return Ok(Some((core, entry.id)));
                }
                if op == Op::Stop
                    && !entry_id.is_empty()
                    && at >= entry.start_at
                    && resumed.is_none()
                    && core.resumed_from(&entry, entry_id).await?
                {
                    resumed = Some((core, entry.id));
                }
            }
            TimerState::Paused { pause, .. } => {
                if pause.resume_entry_id.as_deref().unwrap_or_default() == entry_id {
                    return Ok(Some((core, entry_id.to_string())));
                }
            }
        }
    }
    Ok(resumed)
}

/// Logs the error's code only: its message can name things.
fn failed(op: Op, err: &Error) -> Outcome {
    match err {
        // What the paused entry was on is gone.
        Error::NotFound { .. } if op == Op::Resume => Outcome::Refused,
        Error::Conflict(_) | Error::NotFound { .. } => Outcome::Unchanged,
        Error::Validation { .. } => Outcome::Refused,
        _ => {
            eprintln!("timer action failed: {}", err.code());
            Outcome::Retry
        }
    }
}

/// [`apply`] over the workspaces of `personal`: the same for the running app and without it.
async fn apply_in(personal: &Arc<Core>, active: &str, op: Op, entry_id: &str, at: i64) -> Outcome {
    match cores_active_first(personal, active).await {
        Ok(cores) => apply(&cores, op, entry_id, at).await,
        Err(err) => {
            eprintln!("timer action failed: {}", err.code());
            remember(entry_id, op, Outcome::Retry);
            Outcome::Retry
        }
    }
}

/// Reads and shows. What cannot be read is left as it is shown.
async fn show(personal: &Arc<Core>, active: &str, de: bool) {
    let _render = RENDER.lock().await;
    let read = async { notice(&cores_active_first(personal, active).await?, de).await };
    match read.await {
        Ok(notice) => platform::show(notice.as_ref()),
        Err(err) => eprintln!("timer notification not updated: {}", err.code()),
    }
}

/// Shows the current state (the app is running).
#[cfg_attr(desktop, allow(dead_code))]
pub async fn refresh(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let active = state.data().ctx().workspace_id.clone();
    show(&state.core, &active, state.settings().language() == "de").await;
}

/// A button tap.
#[derive(Clone, Debug)]
pub struct Tap {
    pub op: Op,
    /// The entry the button was drawn for.
    pub entry_id: String,
    /// Unix ms.
    pub at: i64,
    /// Not saved this time either, it is given up.
    pub last_try: bool,
}

/// How an action went, and what a message about it is written in.
struct Report {
    outcome: Outcome,
    de: bool,
    tz: String,
}

impl Report {
    /// Before the settings could be read: the system's language and zone.
    fn unread(outcome: Outcome) -> Report {
        let settings = AppSettings::default();
        Report {
            outcome,
            de: settings.language() == "de",
            tz: settings.effective_timezone(),
        }
    }
}

/// What to tell about a tap beside the timer notification, which may be gone or out of reach: it was not saved, or
/// only long after it was made. `None`: nothing to tell.
fn message(tap: &Tap, report: &Report, now: i64) -> Option<String> {
    let late = now - tap.at > LATE_MS;
    let de = report.de;
    let time = report
        .tz
        .parse::<chrono_tz::Tz>()
        .ok()
        .and_then(|tz| chrono::DateTime::from_timestamp_millis(tap.at).map(|at| at.with_timezone(&tz)))
        .map_or_else(String::new, |at| at.format("%H:%M").to_string());
    let name = match (tap.op, de) {
        (Op::Pause, false) => "pause",
        (Op::Resume, false) => "resume",
        (Op::Stop, false) => "stop",
        (Op::Pause, true) => "Pausieren",
        (Op::Resume, true) => "Fortsetzen",
        (Op::Stop, true) => "Stoppen",
    };
    match report.outcome {
        Outcome::Retry if tap.last_try => Some(if de {
            format!("Dein {name} von {time} konnte nicht gespeichert werden. Öffne Zeima und prüfe deine Einträge.")
        } else {
            format!("Your {name} from {time} could not be saved. Open Zeima and check your entries.")
        }),
        Outcome::Retry => Some(sentence(tap.op, Outcome::Retry, de).to_string()),
        Outcome::Done if late => Some(if de {
            format!("Dein {name} von {time} wurde erst jetzt gespeichert. Prüfe deine Einträge in Zeima.")
        } else {
            format!("Your {name} from {time} was only saved now. Check your entries in Zeima.")
        }),
        Outcome::Done | Outcome::Unchanged | Outcome::Refused => None,
    }
}

/// What a tap changes about the messages: (`None`: the one "not saved yet" message, `Some(at)`: the tap's own, which
/// stays until dismissed; the text, `None` removes it).
fn alerts(tap: &Tap, report: &Report, now: i64) -> Vec<(Option<i64>, Option<String>)> {
    let text = message(tap, report, now);
    if report.outcome == Outcome::Retry && !tap.last_try {
        return vec![(None, text)];
    }
    let mut alerts = vec![(None, None)];
    if let Some(text) = text {
        alerts.push((Some(tap.at), Some(text)));
    }
    alerts
}

fn tell(tap: &Tap, report: &Report) {
    for (own, text) in alerts(tap, report, SystemClock.now_ms()) {
        platform::alert(own, text.as_deref().map(|text| (text, report.de)));
    }
}

/// A tap that is dropped without having been run (superseded, or it ran out of tries): says so. Needs no database.
pub fn lost(op: Op, at: i64, de: bool, tz: String) {
    let tap = Tap {
        op,
        entry_id: String::new(),
        at,
        last_try: true,
    };
    let report = Report {
        outcome: Outcome::Retry,
        de,
        tz,
    };
    tell(&tap, &report);
}

/// Entry point of the platform side. `tap` None: only show the current state (boot, update). `data_dir` is where the
/// database is, for when the app is not running.
///
/// Answers once the tap is saved or not. What follows (windows, notification, sync) does not keep the caller: the
/// next tap may be waiting behind it.
pub async fn act(data_dir: &Path, tap: Option<Tap>) -> Outcome {
    let started = tokio::time::Instant::now();
    clear_problem();
    let report = match tokio::time::timeout(ACT_LIMIT, ACTION.lock()).await {
        Err(_) => Report::unread(Outcome::Retry),
        Ok(guard) => {
            let (answer, answered) = tokio::sync::oneshot::channel();
            let data_dir = data_dir.to_path_buf();
            let tap = tap.clone();
            // A task of its own holds the lock: giving up waiting for it must not let the app open the database
            // while this is still at it (a migration after an update).
            tauri::async_runtime::spawn(async move {
                let _guard = guard;
                match LIVE.get() {
                    Some(app) => act_live(app, tap, answer).await,
                    None => act_headless(&data_dir, tap, answer).await,
                }
            });
            match tokio::time::timeout(ACT_LIMIT.saturating_sub(started.elapsed()), answered).await {
                Ok(Ok(report)) => report,
                _ => {
                    eprintln!("timer action took too long");
                    Report::unread(Outcome::Retry)
                }
            }
        }
    };
    let Some(tap) = tap else {
        return report.outcome;
    };
    tell(&tap, &report);
    if let (Some(app), Outcome::Done) = (LIVE.get(), report.outcome) {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let _ = tokio::time::timeout(SYNC_LIMIT, crate::sync::run(&app)).await;
        });
    }
    report.outcome
}

async fn act_live(app: &AppHandle, tap: Option<Tap>, answer: tokio::sync::oneshot::Sender<Report>) {
    let Some(state) = app.try_state::<AppState>() else {
        let _ = answer.send(Report::unread(Outcome::Retry));
        return;
    };
    let Some(tap) = tap else {
        refresh(app).await;
        let _ = answer.send(Report::unread(Outcome::Unchanged));
        return;
    };
    let active = state.data().ctx().workspace_id.clone();
    let outcome = apply_in(&state.core, &active, tap.op, &tap.entry_id, tap.at).await;
    let _ = answer.send(Report {
        outcome,
        de: state.settings().language() == "de",
        tz: state.core.default_tz(),
    });
    // Updates the windows and, through `tray::refresh`, the notification.
    crate::commands::changed(app, &[DataKind::Entry, DataKind::Task]).await;
}

async fn act_headless(data_dir: &Path, tap: Option<Tap>, answer: tokio::sync::oneshot::Sender<Report>) {
    let path = data_dir.join("zeima.db");
    // Never create a database from here.
    if !path.exists() {
        platform::show(None);
        let _ = answer.send(Report::unread(Outcome::Unchanged));
        return;
    }
    let core = match Core::open(&path, Arc::new(SystemClock)).await {
        Ok(core) => Arc::new(core),
        Err(err) => {
            eprintln!("timer action failed: {}", err.code());
            let _ = answer.send(Report::unread(Outcome::Retry));
            return;
        }
    };
    let settings = crate::settings::load(&core).await;
    // The zone is stamped on the entry that Resume creates.
    crate::settings::apply_regional(&core, &settings).await;
    let de = settings.language() == "de";
    let ready = async {
        core.observe_stored_hlc().await?;
        stored_active(&core).await
    };
    let outcome = match ready.await {
        Ok(active) => {
            let outcome = match &tap {
                Some(tap) => apply_in(&core, &active, tap.op, &tap.entry_id, tap.at).await,
                None => Outcome::Unchanged,
            };
            show(&core, &active, de).await;
            outcome
        }
        Err(err) => {
            eprintln!("timer action failed: {}", err.code());
            Outcome::Retry
        }
    };
    let tz = core.default_tz();
    core.pool().close().await;
    let _ = answer.send(Report { outcome, de, tz });
}

#[cfg(target_os = "android")]
use crate::timer_android as platform;

#[cfg(not(target_os = "android"))]
mod platform {
    pub fn show(_notice: Option<&super::TimerNotice>) {}
    pub fn alert(_own: Option<i64>, _message: Option<(&str, bool)>) {}
}

#[cfg(test)]
mod tests;
