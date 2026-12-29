//! Periodic work while the app runs: timer heartbeat, the elapsed time
//! shown in the tray, budget warnings, the daily backup, and the addon
//! hooks `schedule.tick` and `day.closed`.

use std::time::Duration;

use chrono::{Duration as Days, NaiveDate};
use tauri::{AppHandle, Manager};
use tauri_specta::Event;
use zeima_core::events::DomainEvent;
use zeima_core::model::TimerState;

use crate::events::{DataChanged, DataKind};
use crate::state::AppState;
use crate::{addons, backup, budget, tray};

const INTERVAL: Duration = Duration::from_secs(30);
/// Ticks between sync runs (one minute).
const SYNC_EVERY: u32 = 2;
/// Ticks between backup checks (one hour).
const BACKUP_EVERY: u32 = 120;

pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut ticker = tokio::time::interval(INTERVAL);
        // A suspended app must not replay every tick it missed.
        #[cfg(mobile)]
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut ticks: u32 = 0;
        loop {
            ticker.tick().await;
            ticks = ticks.wrapping_add(1);
            // The first backup runs after the start-up integrity check.
            if ticks.is_multiple_of(BACKUP_EVERY) {
                if let Err(err) = backup::run(&app, false).await {
                    eprintln!("backup failed: {err}");
                }
            }
            if ticks.is_multiple_of(SYNC_EVERY) {
                if let Err(err) = crate::sync::run(&app).await {
                    eprintln!("sync failed: {err}");
                }
            }
            let state = app.state::<AppState>();
            close_days(&app).await;
            crate::meeting_prompt::check(&app).await;
            if app
                .state::<addons::Addons>()
                .tick(state.core.now_ms(), state.core.tz().unwrap_or(chrono_tz::UTC))
                .await
            {
                timeline_changed(&app);
            }
            // Every workspace with a running timer keeps its heartbeat (crash recovery).
            let mut running = false;
            let last_active = app.state::<crate::activity::Activity>().last_active();
            for core in crate::workspaces::all_cores(&state).await {
                if let Ok(TimerState::Running { .. }) = core.timer_state().await {
                    running = true;
                    let beat = match last_active {
                        Some(at) => core.heartbeat_at(at).await,
                        None => core.heartbeat().await,
                    };
                    if let Err(err) = beat {
                        eprintln!("heartbeat failed: {err}");
                    }
                }
            }
            if running {
                tray::refresh(&app).await;
                budget::check(&app).await;
            }
        }
    });
}

/// The app is in the foreground again after being suspended: days may have ended, the zone may have
/// changed and other devices may have written. Elapsed time comes from the stored start, so reloading
/// is all the timer needs.
#[cfg(mobile)]
pub fn resume(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // Too early right after start, before setup has finished.
        let Some(state) = app.try_state::<AppState>() else {
            return;
        };
        crate::settings::apply_regional(&state.core, &state.settings()).await;
        close_days(&app).await;
        // Opening the app is the answer to "could not save" and the like.
        crate::timer_notice::clear_problem();
        let kinds = [DataKind::Entry, DataKind::Work, DataKind::Away];
        crate::commands::changed(&app, &kinds).await;
        if let Err(err) = crate::sync::run(&app).await {
            eprintln!("sync failed: {err}");
        }
    });
}

/// The main window got the focus: addons that ask for it sync now.
#[cfg(desktop)]
pub fn focus_sync(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let addons = app.state::<addons::Addons>();
        let now = state.core.now_ms();
        if addons.focused(now) && addons.tick(now, state.core.tz().unwrap_or(chrono_tz::UTC)).await {
            timeline_changed(&app);
        }
    });
}

/// Addon timeline items may have changed; the timesheet reloads them.
pub fn timeline_changed(app: &AppHandle) {
    let _ = DataChanged {
        kinds: vec![DataKind::Timeline],
    }
    .emit(app);
}

/// `local_meta` key: the last date `day.closed` was published for.
const DAY_CLOSED_KEY: &str = "day_closed_until";
/// Missed days published at most (e.g. after a long time switched off).
const MAX_CATCH_UP_DAYS: i64 = 7;

/// Publishes `day.closed` once for each day that has ended since the last
/// run. The first run only records yesterday, so installing the app does
/// not replay history.
async fn close_days(app: &AppHandle) {
    let core = &app.state::<AppState>().core;
    let Ok(today) = core.today() else { return };
    let yesterday = today - Days::days(1);
    let last = core
        .get_meta(DAY_CLOSED_KEY)
        .await
        .ok()
        .flatten()
        .and_then(|d| d.parse::<NaiveDate>().ok());
    let Some(last) = last else {
        let _ = core.set_meta(DAY_CLOSED_KEY, &yesterday.to_string()).await;
        return;
    };
    if last >= yesterday {
        return;
    }
    let from = (last + Days::days(1)).max(yesterday - Days::days(MAX_CATCH_UP_DAYS - 1));
    match core.work_days(from, yesterday).await {
        Ok(days) => {
            for day in days {
                core.publish(DomainEvent::DayClosed { date: day.date, day });
            }
        }
        Err(err) => eprintln!("day.closed: {err}"),
    }
    let _ = core.set_meta(DAY_CLOSED_KEY, &yesterday.to_string()).await;
}
