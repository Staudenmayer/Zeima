mod account;
mod activity;
mod addon_secrets;
mod addons;
mod approvals;
mod background;
mod backup;
mod billing;
mod budget;
mod commands;
mod commands_addons;
mod commands_import;
mod commands_report;
mod commands_work;
mod db_key;
mod events;
mod extras;
mod instance;
mod license;
mod meeting_follow;
mod meeting_prompt;
mod oauth;
mod org;
mod os;
mod presence;
mod registry;
mod secrets;
mod settings;
mod shortcuts;
mod state;
mod sync;
mod tray;
mod trust;
mod updates;
mod windows;
mod workspaces;

use std::sync::{Arc, RwLock};

use tauri::Manager;
use tauri_plugin_autostart::MacosLauncher;
use tauri_plugin_window_state::StateFlags;

use crate::state::AppState;

/// Passed by autostart so the app starts in the tray without a window.
const MINIMIZED_ARG: &str = "--minimized";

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
        ])
        .events(tauri_specta::collect_events![
            events::TimerChanged,
            events::DataChanged,
            events::QuickSwitchOpened,
            events::Navigate,
            events::PromptsChanged,
            events::SyncChanged,
            events::PresenceChanged,
        ])
}

const BINDINGS_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../src/bindings.ts");

fn export_bindings(builder: &tauri_specta::Builder<tauri::Wry>) {
    builder
        .export(
            specta_typescript::Typescript::default().header("// @ts-nocheck\n/* eslint-disable */"),
            BINDINGS_PATH,
        )
        .expect("failed to export typescript bindings");
}

/// Opens the personal database (encrypted, see `db_key`); may show a dialog and end the process.
///
/// Takes the data folder's lock first, before anything else touches the folder. `None`: another copy of the app owns
/// the folder, so this one must not open, convert, back up or ask anything; Tauri still starts so that the
/// single-instance plugin hands over to the running copy and ends this one.
fn open_database_early(identifier: &str) -> Result<Option<zeima_core::Core>, Box<dyn std::error::Error>> {
    let data_dir = instance::early_data_dir(identifier)?;
    zeima_core::fsperm::private_dir(&data_dir)?;
    match db_key::lock_data_dir(&data_dir) {
        // Held until the process ends (leaked on purpose: the OS releases it at exit).
        db_key::DataDirLock::Held(file) => std::mem::forget(file),
        db_key::DataDirLock::Unavailable => {}
        db_key::DataDirLock::Busy if instance::is_secondary() => db_key::already_running(),
        db_key::DataDirLock::Busy => return Ok(None),
    }
    Ok(Some(db_key::open_database(
        &data_dir.join("zeima.db"),
        &secrets::Keychain,
    )?))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = specta_builder();
    #[cfg(debug_assertions)]
    export_bindings(&builder);

    let context = tauri::generate_context!();
    // `early_data_dir` mirrors tauri's `app_data_dir`; a config override would make them differ.
    if context.config().app.app_directories_override.is_some() {
        eprintln!(
            "appDirectoriesOverride is not supported: the database folder is resolved before Tauri starts"
        );
        std::process::exit(1);
    }
    // The database is opened here, before the event loop: a native dialog (key lost, keychain locked) would deadlock
    // inside the setup hook on Linux, where the main thread owns the default GLib context.
    let core = match open_database_early(&context.config().identifier) {
        Ok(core) => core,
        Err(err) => {
            eprintln!("cannot open the database: {err}");
            db_key::report_failure(&err.to_string());
            std::process::exit(1);
        }
    };

    let mut app_builder = tauri::Builder::default();
    // A test instance (ZEIMA_DATA_DIR) neither stops others nor is stopped.
    if !instance::is_secondary() {
        app_builder = app_builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            let app = app.clone();
            tauri::async_runtime::spawn(async move { windows::show_main(&app, None).await });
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
                .with_denylist(&[windows::QUICKSWITCH, windows::PROMPT])
                .build(),
        )
        .plugin(shortcuts::plugin())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(builder.invoke_handler())
        .setup(move |app| {
            builder.mount_events(app);
            // No database: another copy owns the data folder and the single-instance plugin did not end us.
            let Some(core) = core else {
                std::process::exit(0);
            };

            let settings = tauri::async_runtime::block_on(settings::load(&core));
            // Before anything computes days: zone and week start from the settings.
            tauri::async_runtime::block_on(settings::apply_regional(&core, &settings));
            let work_settings = tauri::async_runtime::block_on(core.work_settings())?;
            if let Err(err) = shortcuts::apply(app.handle(), &settings) {
                eprintln!("shortcuts not registered: {err}");
            }
            app.manage(AppState {
                core: Arc::new(core),
                active: RwLock::new(None),
                settings: RwLock::new(settings),
                work_settings: RwLock::new(work_settings),
            });
            app.manage(activity::Activity::default());
            app.manage(addons::Addons::default());
            addons::start(app.handle());
            workspaces::restore(app.handle());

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
            extras::spawn(app.handle().clone());
            background::spawn(app.handle().clone());
            sync::spawn_listener(app.handle().clone());
            sync::spawn_push_watcher(app.handle().clone());
            presence::spawn(app.handle().clone());
            meeting_follow::spawn(app.handle().clone());
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move { activity::on_startup(&handle).await });
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move { backup::on_startup(&handle).await });
            activity::spawn(app.handle().clone());
            Ok(())
        })
        .build(context)
        .expect("error while building tauri application")
        .run(|app, event| {
            // Quitting (the tray's Quit) first sends what is still unsent.
            if let tauri::RunEvent::ExitRequested { api, code, .. } = event {
                if sync::before_exit(app, code.unwrap_or(0)) {
                    api.prevent_exit();
                }
            }
        });
}

#[cfg(test)]
mod tests {
    /// `cargo test` keeps `src/bindings.ts` up to date without starting the
    /// app; CI fails if the committed file differs.
    #[test]
    fn export_bindings() {
        super::export_bindings(&super::specta_builder());
    }
}
