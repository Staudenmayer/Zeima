//! IPC commands for work time (country profile, schedules, absences,
//! holidays, balance) and auto-pause prompts.

use chrono::NaiveDate;
use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, Manager, State};
use zeima_core::jurisdiction::{self, ProfileInfo};
use zeima_core::model::{
    Absence, AbsenceInput, AbsenceType, AbsenceTypeInput, BalanceAdjustment, BalanceAdjustmentInput,
    CustomHoliday, JurisdictionSelection, WorkSettings,
};
use zeima_core::worktime::{WorkDay, WorkSchedule};
use zeima_core::{
    AwayItem, AwayResolution, Balance, HolidayView, ProfileSummary, VacationSummary, WorkScheduleInput,
};

use crate::activity::Activity;
use crate::commands::{changed, CmdError};
use crate::events::DataKind;
use crate::state::AppState;
use crate::windows;

type CmdResult<T> = Result<T, CmdError>;

async fn work_changed(app: &AppHandle) {
    changed(app, &[DataKind::Work]).await;
}

// --------------------------------------------------------------------------
// Country profile
// --------------------------------------------------------------------------

#[tauri::command]
#[specta::specta]
pub fn profile_list() -> Vec<ProfileInfo> {
    jurisdiction::list()
}

/// Profile suggested from the OS locale (e.g. `de-AT` → `AT`).
#[tauri::command]
#[specta::specta]
pub fn profile_suggest() -> Option<String> {
    sys_locale::get_locale().and_then(|l| jurisdiction::suggest_for_locale(&l))
}

#[tauri::command]
#[specta::specta]
pub async fn profile_summary(state: State<'_, AppState>, lang: String) -> CmdResult<ProfileSummary> {
    Ok(state.data().profile_summary(&lang).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn jurisdiction_get(state: State<'_, AppState>) -> CmdResult<Option<JurisdictionSelection>> {
    Ok(state.data().jurisdiction().await?)
}

#[tauri::command]
#[specta::specta]
pub async fn jurisdiction_set(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: String,
    region: Option<String>,
) -> CmdResult<()> {
    state
        .data()
        .set_jurisdiction(&profile_id, region.as_deref())
        .await?;
    work_changed(&app).await;
    Ok(())
}

// --------------------------------------------------------------------------
// Work settings and schedules
// --------------------------------------------------------------------------

#[tauri::command]
#[specta::specta]
pub async fn work_settings_get(state: State<'_, AppState>) -> CmdResult<WorkSettings> {
    Ok(state.data().work_settings().await?)
}

#[tauri::command]
#[specta::specta]
pub async fn work_settings_set(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: WorkSettings,
) -> CmdResult<WorkSettings> {
    let saved = state.data().set_work_settings(settings).await?;
    state.set_work_settings(saved.clone());
    work_changed(&app).await;
    Ok(saved)
}

// What an organization sets for a person: their schedule, vacation entitlement, break rules and overtime corrections
// (SPEC §5.9, PT3-02). In the personal workspace the person sets them (the commands above); in an organization only
// someone with the right to manage members does, for any member, through these. The server decides who may.

/// A handle that acts for `user_id` in the active organization workspace.
fn managed(state: &AppState, user_id: &str) -> CmdResult<std::sync::Arc<zeima_core::Core>> {
    let data = state.data();
    if !data.ctx().shared {
        return Err(CmdError::other(
            "not_in_organization",
            "this is only for an organization's workspace; in your own workspace you set it yourself",
        ));
    }
    Ok(std::sync::Arc::new(data.managing(user_id)))
}

#[tauri::command]
#[specta::specta]
pub async fn managed_settings_get(state: State<'_, AppState>, user_id: String) -> CmdResult<WorkSettings> {
    Ok(managed(&state, &user_id)?.work_settings().await?)
}

#[tauri::command]
#[specta::specta]
pub async fn managed_settings_set(
    app: AppHandle,
    state: State<'_, AppState>,
    user_id: String,
    settings: WorkSettings,
) -> CmdResult<WorkSettings> {
    let saved = managed(&state, &user_id)?.set_work_settings(settings).await?;
    work_changed(&app).await;
    Ok(saved)
}

#[tauri::command]
#[specta::specta]
pub async fn managed_schedule_list(
    state: State<'_, AppState>,
    user_id: String,
) -> CmdResult<Vec<WorkSchedule>> {
    Ok(managed(&state, &user_id)?.list_schedules().await?)
}

#[tauri::command]
#[specta::specta]
pub async fn managed_schedule_save(
    app: AppHandle,
    state: State<'_, AppState>,
    user_id: String,
    id: Option<String>,
    input: WorkScheduleInput,
) -> CmdResult<WorkSchedule> {
    let schedule = managed(&state, &user_id)?
        .save_schedule(id.as_deref(), input)
        .await?;
    work_changed(&app).await;
    Ok(schedule)
}

#[tauri::command]
#[specta::specta]
pub async fn managed_schedule_delete(
    app: AppHandle,
    state: State<'_, AppState>,
    user_id: String,
    id: String,
) -> CmdResult<()> {
    managed(&state, &user_id)?.delete_schedule(&id).await?;
    work_changed(&app).await;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn managed_adjustment_list(
    state: State<'_, AppState>,
    user_id: String,
) -> CmdResult<Vec<BalanceAdjustment>> {
    Ok(managed(&state, &user_id)?.list_adjustments().await?)
}

#[tauri::command]
#[specta::specta]
pub async fn managed_adjustment_create(
    app: AppHandle,
    state: State<'_, AppState>,
    user_id: String,
    input: BalanceAdjustmentInput,
) -> CmdResult<BalanceAdjustment> {
    let a = managed(&state, &user_id)?.create_adjustment(input).await?;
    work_changed(&app).await;
    Ok(a)
}

#[tauri::command]
#[specta::specta]
pub async fn managed_adjustment_delete(
    app: AppHandle,
    state: State<'_, AppState>,
    user_id: String,
    id: String,
) -> CmdResult<()> {
    managed(&state, &user_id)?.delete_adjustment(&id).await?;
    work_changed(&app).await;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn schedule_list(state: State<'_, AppState>) -> CmdResult<Vec<WorkSchedule>> {
    Ok(state.data().list_schedules().await?)
}

#[tauri::command]
#[specta::specta]
pub async fn schedule_save(
    app: AppHandle,
    state: State<'_, AppState>,
    id: Option<String>,
    input: WorkScheduleInput,
) -> CmdResult<WorkSchedule> {
    let schedule = state.data().save_schedule(id.as_deref(), input).await?;
    work_changed(&app).await;
    Ok(schedule)
}

#[tauri::command]
#[specta::specta]
pub async fn schedule_delete(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.data().delete_schedule(&id).await?;
    work_changed(&app).await;
    Ok(())
}

// --------------------------------------------------------------------------
// Absences
// --------------------------------------------------------------------------

/// Tells the addons that listen to `hook` (`meeting.changed`, `absence.changed`) what happened
/// on this device; it does not wait for them.
fn addon_event(app: &AppHandle, hook: &'static str, fields: serde_json::Value) {
    let app = app.clone();
    // The workspace it happened in, as it is now.
    let workspace = app.state::<AppState>().data().ctx().workspace_id.clone();
    tauri::async_runtime::spawn(async move {
        let core = app.state::<AppState>().core.clone();
        app.state::<crate::addons::Addons>()
            .dispatch_app_event(&core, &workspace, hook, fields)
            .await;
    });
}

#[tauri::command]
#[specta::specta]
pub async fn absence_type_list(state: State<'_, AppState>) -> CmdResult<Vec<AbsenceType>> {
    Ok(state.data().list_absence_types().await?)
}

#[tauri::command]
#[specta::specta]
pub async fn absence_type_save(
    app: AppHandle,
    state: State<'_, AppState>,
    id: Option<String>,
    input: AbsenceTypeInput,
) -> CmdResult<AbsenceType> {
    let t = state.data().save_absence_type(id.as_deref(), input).await?;
    work_changed(&app).await;
    Ok(t)
}

#[tauri::command]
#[specta::specta]
pub async fn absence_type_delete(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.data().delete_absence_type(&id).await?;
    work_changed(&app).await;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn absence_list(
    state: State<'_, AppState>,
    from: NaiveDate,
    to: NaiveDate,
) -> CmdResult<Vec<Absence>> {
    Ok(state.data().list_absences(from, to).await?)
}

/// Approved absences of the other people (what this device holds of them).
#[tauri::command]
#[specta::specta]
pub async fn absence_list_others(
    state: State<'_, AppState>,
    from: NaiveDate,
    to: NaiveDate,
) -> CmdResult<Vec<Absence>> {
    Ok(state.data().list_others_absences(from, to).await?)
}

/// Rejected absences of the other people (what this device holds of them).
#[tauri::command]
#[specta::specta]
pub async fn absence_list_rejected_others(
    state: State<'_, AppState>,
    from: NaiveDate,
    to: NaiveDate,
) -> CmdResult<Vec<Absence>> {
    Ok(state.data().list_others_rejected(from, to).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn absence_save(
    app: AppHandle,
    state: State<'_, AppState>,
    id: Option<String>,
    input: AbsenceInput,
) -> CmdResult<Absence> {
    let created = id.is_none();
    let absence = state.data().save_absence(id.as_deref(), input).await?;
    work_changed(&app).await;
    addon_event(
        &app,
        "absence.changed",
        serde_json::json!({ "change": if created { "created" } else { "updated" }, "absenceId": absence.id, "absence": absence }),
    );
    Ok(absence)
}

#[tauri::command]
#[specta::specta]
pub async fn absence_delete(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.data().delete_absence(&id).await?;
    work_changed(&app).await;
    addon_event(
        &app,
        "absence.changed",
        serde_json::json!({ "change": "deleted", "absenceId": id }),
    );
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn vacation_summary(state: State<'_, AppState>, year: i32) -> CmdResult<VacationSummary> {
    Ok(state.data().vacation_summary(year).await?)
}

// --------------------------------------------------------------------------
// Holidays and balance
// --------------------------------------------------------------------------

#[tauri::command]
#[specta::specta]
pub async fn holiday_list(
    state: State<'_, AppState>,
    year: i32,
    lang: String,
) -> CmdResult<Vec<HolidayView>> {
    Ok(state.data().holidays(year, &lang).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn holiday_create(
    app: AppHandle,
    state: State<'_, AppState>,
    date: NaiveDate,
    name: String,
) -> CmdResult<CustomHoliday> {
    let h = state.data().create_custom_holiday(date, &name).await?;
    work_changed(&app).await;
    Ok(h)
}

#[tauri::command]
#[specta::specta]
pub async fn holiday_delete(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.data().delete_custom_holiday(&id).await?;
    work_changed(&app).await;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn adjustment_list(state: State<'_, AppState>) -> CmdResult<Vec<BalanceAdjustment>> {
    Ok(state.data().list_adjustments().await?)
}

#[tauri::command]
#[specta::specta]
pub async fn adjustment_create(
    app: AppHandle,
    state: State<'_, AppState>,
    input: BalanceAdjustmentInput,
) -> CmdResult<BalanceAdjustment> {
    let a = state.data().create_adjustment(input).await?;
    work_changed(&app).await;
    Ok(a)
}

#[tauri::command]
#[specta::specta]
pub async fn adjustment_delete(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.data().delete_adjustment(&id).await?;
    work_changed(&app).await;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn work_days(
    state: State<'_, AppState>,
    from: NaiveDate,
    to: NaiveDate,
) -> CmdResult<Vec<WorkDay>> {
    Ok(state.data().work_days(from, to).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn balance(state: State<'_, AppState>) -> CmdResult<Balance> {
    Ok(state.data().balance().await?)
}

// --------------------------------------------------------------------------
// Auto-pause prompts
// --------------------------------------------------------------------------

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PromptState {
    pub away: Vec<AwayItem>,
    pub morning: bool,
}

#[tauri::command]
#[specta::specta]
pub async fn prompt_state(
    state: State<'_, AppState>,
    activity: State<'_, Activity>,
) -> CmdResult<PromptState> {
    Ok(PromptState {
        away: state.data().pending_away().await?,
        morning: activity.morning_pending(),
    })
}

#[tauri::command]
#[specta::specta]
pub async fn away_resolve(
    app: AppHandle,
    state: State<'_, AppState>,
    pause_id: String,
    resolution: AwayResolution,
) -> CmdResult<()> {
    state.data().resolve_away(&pause_id, resolution).await?;
    changed(&app, &[DataKind::Entry, DataKind::Away]).await;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn morning_dismiss(app: AppHandle, activity: State<'_, Activity>) -> CmdResult<()> {
    activity.dismiss_morning();
    changed(&app, &[DataKind::Away]).await;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn prompt_hide(app: AppHandle) {
    windows::hide_prompt(&app);
}

/// Which OS sources the activity watcher uses (e.g. "idle: gnome-mutter").
#[tauri::command]
#[specta::specta]
pub fn activity_source(activity: State<'_, Activity>) -> String {
    activity.source.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Absence requests of other people waiting for a decision.
#[tauri::command]
#[specta::specta]
pub async fn absence_requests(state: State<'_, AppState>) -> CmdResult<Vec<Absence>> {
    Ok(state.data().list_absence_requests().await?)
}

#[tauri::command]
#[specta::specta]
pub async fn absence_decide(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    approve: bool,
    note: String,
) -> CmdResult<Absence> {
    let absence = state.data().decide_absence(&id, approve, &note).await?;
    work_changed(&app).await;
    addon_event(
        &app,
        "absence.changed",
        serde_json::json!({ "change": if approve { "approved" } else { "rejected" }, "absenceId": absence.id, "absence": absence }),
    );
    Ok(absence)
}

/// Time tracked by everyone this device has entries of in the workspace
/// (what the person's role lets the server send).
#[tauri::command]
#[specta::specta]
pub async fn team_summary(
    state: State<'_, AppState>,
    range: zeima_core::summary::Range,
) -> CmdResult<Vec<zeima_core::TeamMember>> {
    Ok(state.data().team_summary(range).await?)
}

// --------------------------------------------------------------------------
// Where people work (shared workspaces)
// --------------------------------------------------------------------------

#[tauri::command]
#[specta::specta]
pub async fn locations_list(
    state: State<'_, AppState>,
    from: NaiveDate,
    to: NaiveDate,
) -> CmdResult<Vec<zeima_core::WorkLocation>> {
    Ok(state.data().list_locations(from, to).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn location_set(
    app: AppHandle,
    state: State<'_, AppState>,
    date: NaiveDate,
    kind: Option<zeima_core::LocationKind>,
    office_id: Option<String>,
) -> CmdResult<()> {
    state.data().set_location(date, kind, office_id).await?;
    work_changed(&app).await;
    // Colleagues see "traveling" (or not) right away.
    crate::presence::report_now(&app);
    Ok(())
}

// --------------------------------------------------------------------------
// Organization policies (shared workspaces)
// --------------------------------------------------------------------------

#[tauri::command]
#[specta::specta]
pub async fn policies_list(state: State<'_, AppState>) -> CmdResult<Vec<zeima_core::policy::OrgPolicy>> {
    Ok(state.data().list_policies().await?)
}

/// What applies to the person: the organization's policy and their departments'.
#[tauri::command]
#[specta::specta]
pub async fn policy_effective(state: State<'_, AppState>) -> CmdResult<zeima_core::policy::PolicySettings> {
    Ok(state.data().effective_policy().await?)
}

#[tauri::command]
#[specta::specta]
pub async fn policy_save(
    app: AppHandle,
    state: State<'_, AppState>,
    group_path: Option<String>,
    settings: zeima_core::policy::PolicySettings,
) -> CmdResult<zeima_core::policy::OrgPolicy> {
    let policy = state.data().save_policy(group_path, settings).await?;
    work_changed(&app).await;
    Ok(policy)
}

#[tauri::command]
#[specta::specta]
pub async fn policy_delete(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.data().delete_policy(&id).await?;
    work_changed(&app).await;
    Ok(())
}

/// The finished entries of one person in the workspace (what the server sent).
#[tauri::command]
#[specta::specta]
pub async fn team_entries(
    state: State<'_, AppState>,
    user_id: String,
    range: zeima_core::summary::Range,
) -> CmdResult<Vec<zeima_core::model::TimeEntry>> {
    Ok(state.data().team_entries(&user_id, range).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn offices_list(state: State<'_, AppState>) -> CmdResult<Vec<zeima_core::Office>> {
    Ok(state.data().list_offices().await?)
}

#[tauri::command]
#[specta::specta]
pub async fn office_save(
    app: AppHandle,
    state: State<'_, AppState>,
    id: Option<String>,
    name: String,
    capacity: Option<u32>,
) -> CmdResult<zeima_core::Office> {
    let office = state
        .data()
        .save_office(id.as_deref(), &name, capacity.map(i64::from))
        .await?;
    work_changed(&app).await;
    Ok(office)
}

#[tauri::command]
#[specta::specta]
pub async fn office_delete(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.data().delete_office(&id).await?;
    work_changed(&app).await;
    Ok(())
}

/// The organization's rooms for meetings.
#[tauri::command]
#[specta::specta]
pub async fn rooms_list(state: State<'_, AppState>) -> CmdResult<Vec<zeima_core::Room>> {
    Ok(state.data().list_rooms().await?)
}

#[tauri::command]
#[specta::specta]
pub async fn room_save(
    app: AppHandle,
    state: State<'_, AppState>,
    id: Option<String>,
    name: String,
    capacity: Option<u32>,
) -> CmdResult<zeima_core::Room> {
    let room = state
        .data()
        .save_room(id.as_deref(), &name, capacity.map(i64::from))
        .await?;
    work_changed(&app).await;
    Ok(room)
}

#[tauri::command]
#[specta::specta]
pub async fn room_delete(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.data().delete_room(&id).await?;
    work_changed(&app).await;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn location_pattern_get(state: State<'_, AppState>) -> CmdResult<zeima_core::LocationPattern> {
    Ok(state.data().location_pattern().await?)
}

#[tauri::command]
#[specta::specta]
pub async fn location_pattern_set(
    state: State<'_, AppState>,
    pattern: zeima_core::LocationPattern,
) -> CmdResult<()> {
    Ok(state.data().set_location_pattern(pattern).await?)
}

/// Sets the days without a location from the usual week; returns how many.
#[tauri::command]
#[specta::specta]
pub async fn location_pattern_apply(
    app: AppHandle,
    state: State<'_, AppState>,
    from: NaiveDate,
    to: NaiveDate,
) -> CmdResult<u32> {
    let n = state.data().apply_location_pattern(from, to).await?;
    work_changed(&app).await;
    crate::presence::report_now(&app);
    Ok(n)
}

// --------------------------------------------------------------------------
// Meetings (shared workspaces)
// --------------------------------------------------------------------------

#[tauri::command]
#[specta::specta]
pub async fn meetings_list(
    state: State<'_, AppState>,
    from: NaiveDate,
    to: NaiveDate,
) -> CmdResult<Vec<zeima_core::MeetingOccurrence>> {
    Ok(state.data().list_meetings(from, to).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn meeting_create(
    app: AppHandle,
    state: State<'_, AppState>,
    input: zeima_core::MeetingInput,
) -> CmdResult<zeima_core::Meeting> {
    let meeting = state.data().create_meeting(input).await?;
    changed(&app, &[DataKind::Timeline]).await;
    addon_event(
        &app,
        "meeting.changed",
        serde_json::json!({ "change": "created", "meetingId": meeting.id, "meeting": meeting }),
    );
    Ok(meeting)
}

#[tauri::command]
#[specta::specta]
pub async fn meeting_update(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    input: zeima_core::MeetingInput,
) -> CmdResult<zeima_core::Meeting> {
    let meeting = state.data().update_meeting(&id, input).await?;
    changed(&app, &[DataKind::Timeline]).await;
    addon_event(
        &app,
        "meeting.changed",
        serde_json::json!({ "change": "updated", "meetingId": meeting.id, "meeting": meeting }),
    );
    Ok(meeting)
}

#[tauri::command]
#[specta::specta]
pub async fn meeting_cancel(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> CmdResult<zeima_core::Meeting> {
    let meeting = state.data().cancel_meeting(&id).await?;
    changed(&app, &[DataKind::Timeline]).await;
    addon_event(
        &app,
        "meeting.changed",
        serde_json::json!({ "change": "cancelled", "meetingId": meeting.id, "meeting": meeting }),
    );
    Ok(meeting)
}

#[tauri::command]
#[specta::specta]
pub async fn meeting_respond(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    status: zeima_core::RsvpStatus,
    // The start of one date of a repeating meeting (unix ms): the answer is for that date only.
    occurrence_at: Option<f64>,
) -> CmdResult<zeima_core::MeetingResponse> {
    let response = state
        .data()
        .respond_to_meeting(&id, status, occurrence_at.map(|ms| ms as i64))
        .await?;
    changed(&app, &[DataKind::Timeline]).await;
    addon_event(
        &app,
        "meeting.changed",
        serde_json::json!({ "change": "answered", "meetingId": id, "status": response.status, "occurrenceAt": response.occurrence_at }),
    );
    Ok(response)
}

/// Takes back the answer for one date, so the answer to the series counts again.
#[tauri::command]
#[specta::specta]
pub async fn meeting_respond_clear(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    occurrence_at: f64,
) -> CmdResult<()> {
    state.data().clear_date_answer(&id, occurrence_at as i64).await?;
    changed(&app, &[DataKind::Timeline]).await;
    addon_event(
        &app,
        "meeting.changed",
        serde_json::json!({ "change": "answerCleared", "meetingId": id, "occurrenceAt": occurrence_at as i64 }),
    );
    Ok(())
}

/// Saves the meeting as an `.ics` file the person chooses (for any calendar program).
#[tauri::command]
#[specta::specta]
pub async fn meeting_export_ics(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> CmdResult<Option<String>> {
    #[cfg(desktop)]
    use tauri_plugin_dialog::DialogExt;
    let ics = state.data().meeting_ics(&id).await?;
    #[cfg(mobile)]
    return crate::commands_report::save_as(&app, "meeting.ics", ("iCalendar", "ics"), ics.as_bytes()).await;
    #[cfg(desktop)]
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.dialog()
            .file()
            .add_filter("iCalendar", &["ics"])
            .set_file_name("meeting.ics")
            .save_file(move |path| {
                let _ = tx.send(path);
            });
        let Some(path) = rx.await.ok().flatten().and_then(|p| p.into_path().ok()) else {
            return Ok(None);
        };
        std::fs::write(&path, ics).map_err(|e| CmdError::other("io", e))?;
        Ok(Some(path.display().to_string()))
    }
}
