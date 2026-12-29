mod account;
// The activity watcher does not run on mobile (see `run`).
#[cfg_attr(mobile, allow(dead_code))]
mod activity;
#[cfg(desktop)]
mod addon_secrets;
#[cfg(desktop)]
mod addons;
#[cfg(mobile)]
#[path = "mobile/addons.rs"]
mod addons;
mod approvals;
mod background;
mod backup;
mod billing;
mod budget;
mod commands;
#[cfg(desktop)]
mod commands_addons;
#[cfg(mobile)]
#[path = "mobile/commands_addons.rs"]
mod commands_addons;
mod commands_import;
#[cfg(desktop)]
mod commands_mcp;
#[cfg(mobile)]
#[path = "mobile/commands_mcp.rs"]
mod commands_mcp;
mod commands_report;
mod commands_work;
mod events;
mod extras;
mod http;
#[cfg_attr(mobile, allow(dead_code))]
mod instance;
mod license;
#[cfg(desktop)]
mod mcp;
#[cfg(mobile)]
#[path = "mobile/mcp.rs"]
mod mcp;
mod meeting_follow;
mod meeting_prompt;
// Without the add-on host only the account uses it.
#[cfg_attr(mobile, allow(dead_code))]
mod oauth;
mod org;
#[cfg_attr(mobile, allow(dead_code))]
mod os;
mod presence;
#[cfg(desktop)]
mod registry;
#[cfg(mobile)]
#[path = "mobile/registry.rs"]
mod registry;
mod secrets;
mod settings;
#[cfg(desktop)]
mod shortcuts;
#[cfg(mobile)]
#[path = "mobile/sign_in.rs"]
mod sign_in;
mod state;
mod sync;
// Only a phone drives it; the desktop compiles and tests it.
#[cfg(target_os = "android")]
#[path = "mobile/timer_android.rs"]
mod timer_android;
#[cfg_attr(desktop, allow(dead_code))]
mod timer_notice;
#[cfg(desktop)]
mod tray;
#[cfg(mobile)]
#[path = "mobile/tray.rs"]
mod tray;
mod trust;
#[cfg(desktop)]
mod updates;
#[cfg(mobile)]
#[path = "mobile/updates.rs"]
mod updates;
#[cfg(desktop)]
mod windows;
#[cfg(mobile)]
#[path = "mobile/windows.rs"]
mod windows;
mod workspaces;

use std::sync::{Arc, RwLock};

use tauri::Manager;
#[cfg(desktop)]
use tauri_plugin_autostart::MacosLauncher;
#[cfg(desktop)]
use tauri_plugin_window_state::StateFlags;
use zeima_core::clock::SystemClock;
use zeima_core::Core;

use crate::state::AppState;

#[cfg(desktop)]
pub use mcp::bridge::mcp_bridge_main;

#[cfg(desktop)]
/// Passed by autostart so the app starts in the tray without a window.
const MINIMIZED_ARG: &str = "--minimized";

#[cfg(desktop)]
/// The arguments of a second start (first is the executable) ask for no window.
fn second_start_is_minimized(args: &[String]) -> bool {
    args.iter().skip(1).any(|a| a == MINIMIZED_ARG)
}

#[cfg(all(test, desktop))]
mod second_start_tests {
    use super::second_start_is_minimized;

    #[test]
    fn a_minimized_second_start_does_not_raise_the_window() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(second_start_is_minimized(&args(&["zeima", "--minimized"])));
        assert!(!second_start_is_minimized(&args(&["zeima"])));
        assert!(!second_start_is_minimized(&args(&["zeima", "--mcp-stdio"])));
    }
}

fn specta_builder() -> tauri_specta::Builder<tauri::Wry> {
    tauri_specta::Builder::<tauri::Wry>::new()
        .commands(tauri_specta::collect_commands![
            commands::app_info,
            commands::project_list,
            commands::project_create,
            commands::project_update,
            commands::project_delete,
            commands::project_recent,
            commands::activity_list,
            commands::activity_create,
            commands::activity_update,
            commands::activity_delete,
            commands::activity_recent,
            commands::task_list,
            commands::task_get,
            commands::task_create,
            commands::task_update,
            commands::task_set_status,
            commands::task_delete,
            commands::tag_list,
            commands::tag_create,
            commands::tag_update,
            commands::tag_delete,
            commands::entry_list,
            commands::entry_create,
            commands::entry_update,
            commands::entry_delete,
            commands::entry_bulk_update,
            commands::entry_bulk_delete,
            commands::entry_split,
            commands::entry_merge,
            commands::entry_duplicate,
            commands::summaries,
            commands::timer_state,
            commands::timer_start,
            commands::timer_stop,
            commands::timer_pause,
            commands::timer_resume,
            commands::settings_get,
            commands::settings_set,
            commands::window_show_main,
            commands::quickswitch_show,
            commands::quickswitch_hide,
            commands::window_print,
            commands::timezone_list,
            commands_work::profile_list,
            commands_work::profile_suggest,
            commands_work::profile_summary,
            commands_work::jurisdiction_get,
            commands_work::jurisdiction_set,
            commands_work::work_settings_get,
            commands_work::work_settings_set,
            commands_work::schedule_list,
            commands_work::schedule_save,
            commands_work::managed_settings_get,
            commands_work::managed_settings_set,
            commands_work::managed_schedule_list,
            commands_work::managed_schedule_save,
            commands_work::managed_schedule_delete,
            commands_work::managed_adjustment_list,
            commands_work::managed_adjustment_create,
            commands_work::managed_adjustment_delete,
            commands_work::schedule_delete,
            commands_work::absence_type_list,
            commands_work::absence_type_save,
            commands_work::absence_type_delete,
            commands_work::absence_list,
            commands_work::absence_list_others,
            commands_work::absence_list_rejected_others,
            commands_work::absence_save,
            commands_work::absence_delete,
            commands_work::vacation_summary,
            commands_work::holiday_list,
            commands_work::holiday_create,
            commands_work::holiday_delete,
            commands_work::adjustment_list,
            commands_work::adjustment_create,
            commands_work::adjustment_delete,
            commands_work::work_days,
            commands_work::balance,
            commands_work::prompt_state,
            commands_work::away_resolve,
            commands_work::morning_dismiss,
            commands_work::prompt_hide,
            commands_work::activity_source,
            commands_report::cost_center_list,
            commands_report::cost_center_save,
            commands_report::cost_center_delete,
            commands_report::cost_center_assignment_list,
            commands_report::cost_center_assignment_save,
            commands_report::cost_center_assignment_delete,
            commands_report::report,
            commands_report::budget_list,
            commands_report::report_export,
            commands_report::data_export_json,
            commands_report::backup_info,
            commands_report::backup_now,
            commands_report::backup_open_dir,
            commands_addons::addon_list,
            commands_addons::addon_pick,
            registry::addon_registry,
            registry::addon_registry_install,
            registry::addon_rules,
            commands_addons::addon_install,
            commands_addons::addon_set_enabled,
            commands_addons::addon_save_settings,
            commands_addons::addon_uninstall,
            commands_addons::addon_export_formats,
            commands_addons::report_export_addon,
            commands_addons::addon_suggest,
            commands_addons::addon_oauth_connect,
            commands_addons::addon_oauth_cancel,
            commands_addons::addon_oauth_disconnect,
            commands_addons::addon_oauth_config,
            commands_addons::addon_oauth_configure,
            commands_addons::addon_oauth_reset,
            commands_addons::addon_secret_set,
            commands_addons::addon_secret_clear,
            commands_addons::addon_entry_fields,
            commands_addons::addon_field_search,
            commands_addons::addon_org_access,
            commands_addons::addon_org_allow,
            commands_addons::addon_org_revoke,
            commands_addons::addon_timeline,
            commands_addons::addon_meeting_responses,
            account::account_status,
            account::account_set_server,
            account::account_sign_in,
            account::account_cancel,
            account::account_sign_out,
            sync::sync_status,
            updates::update_check,
            updates::update_install,
            license::plan_status,
            org::org_request,
            commands_work::policies_list,
            commands_work::policy_effective,
            commands_work::policy_save,
            commands_work::policy_delete,
            commands_import::import_pick,
            commands_import::import_preview,
            commands_import::import_run,
            commands_work::locations_list,
            commands_work::location_set,
            commands_work::offices_list,
            commands_work::office_save,
            commands_work::office_delete,
            commands_work::rooms_list,
            commands_work::room_save,
            commands_work::room_delete,
            commands_work::location_pattern_get,
            commands_work::location_pattern_set,
            commands_work::location_pattern_apply,
            commands_work::meetings_list,
            commands_work::meeting_create,
            commands_work::meeting_update,
            commands_work::meeting_cancel,
            commands_work::meeting_respond,
            commands_work::meeting_respond_clear,
            commands_work::meeting_export_ics,
            commands_work::team_summary,
            commands_work::team_entries,
            commands_work::absence_requests,
            commands_work::absence_decide,
            workspaces::workspace_list,
            workspaces::workspace_switch,
            billing::billing_plans,
            billing::billing_checkout,
            billing::billing_subscription,
            billing::billing_open_portal,
            sync::sync_now,
            sync::sync_join,
            sync::sync_conflicts,
            sync::sync_conflict_details,
            sync::sync_retry_conflict,
            sync::sync_dismiss_conflict,
            commands_mcp::mcp_status,
            commands_mcp::mcp_integration_list,
            commands_mcp::mcp_integration_create,
            commands_mcp::mcp_integration_rename,
            commands_mcp::mcp_integration_set_policy,
            commands_mcp::mcp_integration_apply_preset,
            commands_mcp::mcp_integration_reset_always_allow,
            commands_mcp::mcp_integration_regenerate,
            commands_mcp::mcp_integration_delete,
            commands_mcp::mcp_audit_list,
            commands_mcp::mcp_audit_count,
            commands_mcp::mcp_audit_clients,
            commands_mcp::mcp_approval_pending,
            commands_mcp::mcp_approval_answer,
            commands_mcp::mcp_client_config_preview,
            commands_mcp::mcp_client_config_write,
        ])
        .events(tauri_specta::collect_events![
            events::TimerChanged,
            events::DataChanged,
            events::QuickSwitchOpened,
            events::Navigate,
            events::PromptsChanged,
            events::SyncChanged,
            events::PresenceChanged,
            events::McpApprovalRequested,
            events::McpApprovalResolved,
            events::McpActivity,
        ])
}

#[cfg(desktop)]
const BINDINGS_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../src/bindings.ts");

#[cfg(desktop)]
fn export_bindings(builder: &tauri_specta::Builder<tauri::Wry>) {
    builder
        .export(
            specta_typescript::Typescript::default().header("// @ts-nocheck\n/* eslint-disable */"),
            BINDINGS_PATH,
        )
        .expect("failed to export typescript bindings");
}

/// The builder with the plugins only this kind of device has.
#[cfg(desktop)]
fn platform_builder() -> tauri::Builder<tauri::Wry> {
    let mut app_builder = tauri::Builder::default();
    // A test instance (ZEIMA_DATA_DIR) neither stops others nor is stopped.
    if !instance::is_secondary() {
        app_builder = app_builder.plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            // A second copy started with `--minimized` (autostart, or the MCP bridge starting the app) is not the
            // person asking for the window.
            if !second_start_is_minimized(&args) {
                let app = app.clone();
                tauri::async_runtime::spawn(async move { windows::show_main(&app, None).await });
            }
        }));
    }
    app_builder
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec![MINIMIZED_ARG]),
        ))
        .plugin(
            tauri_plugin_window_state::Builder::new()
                // Visibility is decided at startup (autostart starts hidden).
                .with_state_flags(StateFlags::all() & !StateFlags::VISIBLE)
                .with_filename(instance::window_state_file())
                .with_denylist(&[windows::QUICKSWITCH, windows::PROMPT, windows::AI_APPROVAL])
                .build(),
        )
        .plugin(shortcuts::plugin())
        .plugin(tauri_plugin_updater::Builder::new().build())
}

#[cfg(mobile)]
fn platform_builder() -> tauri::Builder<tauri::Wry> {
    tauri::Builder::default()
        .plugin(tauri_plugin_fs::init())
        // Rust deals with the addresses. The page has no `deep-link:*` permission, but the plugin also sends each
        // one as an event, which the page may listen to (`core:event:allow-listen`), so it does see the
        // sign-in's answer; the code in it is useless without the verifier, which only Rust has.
        .plugin(tauri_plugin_deep_link::init())
        .plugin(own_pages_only())
        .manage(sign_in::SignIn::default())
}

/// The webview shows the app's own pages only: nothing else takes its place.
#[cfg(mobile)]
fn own_pages_only() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    use tauri::Manager;

    tauri::plugin::Builder::new("own-pages-only")
        .on_navigation(|webview, url| {
            let config = webview.app_handle().config();
            let https = config.app.windows.iter().any(|w| w.use_https_scheme);
            let dev = config.build.dev_url.as_ref().filter(|_| cfg!(debug_assertions));
            trust::is_own_page(url, cfg!(target_os = "android"), https, dev)
        })
        .build()
}

/// Tray, window behaviour and the add-on registry.
#[cfg(desktop)]
fn desktop_setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    tray::create(app.handle())?;
    if let (Some(label), Some(window)) = (instance::label(), app.get_webview_window("main")) {
        let _ = window.set_title(&format!("Zeima ({label})"));
    }
    windows::hide_main_on_close(app.handle());
    if !std::env::args().any(|a| a == MINIMIZED_ARG) {
        let handle = app.handle().clone();
        tauri::async_runtime::spawn(async move { windows::show_main(&handle, None).await });
    }
    registry::spawn(app.handle().clone());
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = specta_builder();
    #[cfg(all(debug_assertions, desktop))]
    export_bindings(&builder);

    platform_builder()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(builder.invoke_handler())
        .setup(move |app| {
            // Before anything makes a request.
            #[cfg(target_os = "android")]
            http::init_platform_verifier()?;
            builder.mount_events(app);

            let data_dir = instance::data_dir(app.handle())?;
            zeima_core::fsperm::private_dir(&data_dir)?;
            // Keychain items outlive an uninstall on iOS: a new install does not take over the old session.
            #[cfg(target_os = "ios")]
            if !data_dir.join("zeima.db").exists() {
                sign_in::forget_leftover_session();
            }
            // A button of the timer notification may be at work in this process, or about to: it finishes
            // before the database is opened, or it waits and finds the app running.
            #[cfg(mobile)]
            let starting = tauri::async_runtime::block_on(timer_notice::ACTION.lock());
            let core = tauri::async_runtime::block_on(Core::open(
                &data_dir.join("zeima.db"),
                Arc::new(SystemClock),
            ))?;
            let settings = tauri::async_runtime::block_on(settings::load(&core));
            // Before anything computes days: zone and week start from the settings.
            tauri::async_runtime::block_on(settings::apply_regional(&core, &settings));
            let work_settings = tauri::async_runtime::block_on(core.work_settings())?;
            #[cfg(desktop)]
            if let Err(err) = shortcuts::apply(app.handle(), &settings) {
                eprintln!("shortcuts not registered: {err}");
            }
            app.manage(AppState {
                core: Arc::new(core),
                active: RwLock::new(None),
                settings: RwLock::new(settings),
                work_settings: RwLock::new(work_settings),
            });
            #[cfg(mobile)]
            timer_notice::set_live(app.handle());
            app.manage(activity::Activity::default());
            app.manage(addons::Addons::default());
            #[cfg(mobile)]
            sign_in::setup(app.handle());
            #[cfg(desktop)]
            {
                addons::start(app.handle());
                mcp::start(app.handle())?;
            }
            workspaces::restore(app.handle());
            #[cfg(desktop)]
            desktop_setup(app)?;
            extras::spawn(app.handle().clone());
            background::spawn(app.handle().clone());
            sync::spawn_listener(app.handle().clone());
            sync::spawn_push_watcher(app.handle().clone());
            presence::spawn(app.handle().clone());
            meeting_follow::spawn(app.handle().clone());
            // On mobile the system suspends and ends the app at will: a timer just keeps running from
            // its stored start, so neither the "forgotten timer" check nor the idle watcher may pause it.
            #[cfg(desktop)]
            {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move { activity::on_startup(&handle).await });
            }
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move { backup::on_startup(&handle).await });
            #[cfg(desktop)]
            activity::spawn(app.handle().clone());
            // Actions may run from here on. The notification may be out of date: show what is true now.
            #[cfg(mobile)]
            {
                drop(starting);
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move { timer_notice::refresh(&handle).await });
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            #[cfg(mobile)]
            if let tauri::RunEvent::Opened { urls } = &event {
                sign_in::opened(app, urls.iter().map(ToString::to_string));
            }
            // Back in the foreground: the app was suspended, so show and sync what is true now.
            #[cfg(mobile)]
            if let tauri::RunEvent::WindowEvent {
                event: tauri::WindowEvent::Resumed,
                ..
            } = &event
            {
                background::resume(app);
            }
            // Quitting (the tray's Quit) first sends what is still unsent.
            if let tauri::RunEvent::ExitRequested { api, code, .. } = event {
                if sync::before_exit(app, code.unwrap_or(0)) {
                    api.prevent_exit();
                }
            }
        });
}

#[cfg(all(test, desktop))]
mod tests {
    /// `cargo test` keeps `src/bindings.ts` up to date without starting the
    /// app; CI fails if the committed file differs.
    #[test]
    fn export_bindings() {
        super::export_bindings(&super::specta_builder());
    }
}
