//! Domain models shared by the desktop app (and later the server).
//!
//! Serialized as camelCase. The same JSON is written to the change log, so it
//! is also the sync payload format.
//!
//! `i64` fields (unix ms, minutes) are exported to TypeScript as `number`:
//! JS numbers hold integers up to 2^53 exactly, far beyond these values.

use serde::{Deserialize, Serialize};

use crate::entry_fields::EntryFields;
use crate::worktime::parse_hhmm;
use crate::{Error, Result};

/// Declares a string-backed enum with stable storage values.
macro_rules! string_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $value:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[cfg_attr(feature = "specta", derive(specta::Type))]
        pub enum $name {
            $(#[serde(rename = $value)] $variant),+
        }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $value),+ }
            }
        }

        impl std::str::FromStr for $name {
            type Err = Error;
            fn from_str(s: &str) -> Result<Self> {
                match s {
                    $($value => Ok(Self::$variant),)+
                    _ => Err(Error::validation(stringify!($name), format!("unknown value '{s}'"))),
                }
            }
        }
    };
}

pub(crate) use string_enum;

string_enum!(BudgetPeriod { Total => "total", Monthly => "monthly", Weekly => "weekly" });
string_enum!(
    /// Who sees a shared project: everyone in the organization, or only the
    /// project's manager, its members and people who manage all projects.
    ProjectVisibility { Org => "org", Members => "members" }
);
string_enum!(ProjectStatus { Active => "active", Paused => "paused", Archived => "archived" });
string_enum!(EntrySource {
    Timer => "timer",
    Manual => "manual",
    Calendar => "calendar",
    Meeting => "meeting",
    Import => "import",
    Addon => "addon",
});
string_enum!(TaskStatus { Todo => "todo", Progress => "progress", Paused => "paused", Done => "done" });
string_enum!(PauseKind {
    Manual => "manual",
    AutoLunch => "auto_lunch",
    AutoIdle => "auto_idle",
    AutoNight => "auto_night",
    AutoLock => "auto_lock",
});

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub workspace_id: String,
    pub name: String,
    /// Short code / project number, unique per workspace (e.g. `P-2024-017`).
    pub alias: Option<String>,
    pub color: String,
    pub parent_id: Option<String>,
    pub client: Option<String>,
    /// Allotted time per `budget_period`.
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub budget_minutes: Option<i64>,
    pub budget_period: BudgetPeriod,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub budget_warn_pct: i64,
    pub billable_default: bool,
    pub status: ProjectStatus,
    /// Default cost center for entries on this project.
    pub cost_center_id: Option<String>,
    /// Shared workspaces: who sees the project.
    pub visibility: ProjectVisibility,
    /// Account id of the person who runs the project (may edit it and its members).
    pub manager_id: Option<String>,
    /// Account ids of the people on a members-only project.
    pub member_ids: Vec<String>,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub created_at: i64,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ProjectInput {
    pub name: String,
    pub alias: Option<String>,
    pub color: String,
    pub parent_id: Option<String>,
    pub client: Option<String>,
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub budget_minutes: Option<i64>,
    pub budget_period: BudgetPeriod,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub budget_warn_pct: i64,
    pub billable_default: bool,
    pub status: ProjectStatus,
    #[serde(default)]
    pub cost_center_id: Option<String>,
    #[serde(default = "default_visibility")]
    pub visibility: ProjectVisibility,
    #[serde(default)]
    pub manager_id: Option<String>,
    #[serde(default)]
    pub member_ids: Vec<String>,
}

#[allow(clippy::derivable_impls)] // the enum comes from `string_enum!`
impl Default for ProjectVisibility {
    fn default() -> Self {
        Self::Org
    }
}

fn default_visibility() -> ProjectVisibility {
    ProjectVisibility::Org
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Tag {
    pub id: String,
    pub workspace_id: String,
    pub name: String,
    pub color: String,
    /// `None` = global tag, otherwise only usable on this project.
    pub project_id: Option<String>,
    /// Tags in the same group are mutually exclusive on an entry.
    pub group_name: Option<String>,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub created_at: i64,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TagInput {
    pub name: String,
    pub color: String,
    pub project_id: Option<String>,
    pub group_name: Option<String>,
}

/// What kind of work an entry is (e.g. Meeting, Development). Required on
/// new entries; project and tags are optional.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    pub id: String,
    pub workspace_id: String,
    pub name: String,
    pub color: String,
    /// Hidden from pickers; entries keep it.
    pub archived: bool,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub created_at: i64,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ActivityInput {
    pub name: String,
    pub color: String,
    #[serde(default)]
    pub archived: bool,
}

/// A recently tracked combination, offered for one-step restarts in the
/// quick switch, the tray and the morning check-in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct RecentActivity {
    pub activity_id: String,
    pub project_id: Option<String>,
    pub tag_ids: Vec<String>,
}

/// What to do with the timer that is already on something else when a task is put in progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum ConflictChoice {
    /// Stop it (its task, if any, is paused) and start the new task.
    SwitchPausePrevious,
    /// Like [`ConflictChoice::SwitchPausePrevious`], and its task is done. Only for an entry with a task.
    SwitchCompletePrevious,
    /// Only set the task's status: the timer, its entry and every other task stay as they are (so two tasks can
    /// be in progress, one of them not tracked).
    StatusOnly,
}

/// The timer entry in the way of a task being put in progress.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimerConflict {
    pub entry_id: String,
    pub activity_name: Option<String>,
    pub project_name: Option<String>,
    pub task_id: Option<String>,
    pub task_title: Option<String>,
    /// The timer is paused, not running.
    pub paused: bool,
}

/// Something to do, optionally tied to a project and an activity; time is tracked against it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub workspace_id: String,
    pub user_id: String,
    pub title: String,
    pub project_id: Option<String>,
    pub activity_id: Option<String>,
    pub status: TaskStatus,
    pub due_date: Option<chrono::NaiveDate>,
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub estimate_minutes: Option<i64>,
    /// People of a shared workspace the task is assigned to (always empty in the personal one).
    pub assignee_ids: Vec<String>,
    pub tag_ids: Vec<String>,
    pub note: String,
    /// Unix ms; set while the status is `done`.
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub completed_at: Option<i64>,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub created_at: i64,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub updated_at: i64,
    /// Manual archive state: `None` follows the automatic rule ([`ARCHIVE_AFTER_DAYS`]), `Some(true)` archives at
    /// any status, `Some(false)` keeps the task visible. Reset to `None` by any status change.
    #[serde(default)]
    pub archived_override: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TaskInput {
    pub title: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub activity_id: Option<String>,
    pub status: TaskStatus,
    #[serde(default)]
    pub due_date: Option<chrono::NaiveDate>,
    #[serde(default)]
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub estimate_minutes: Option<i64>,
    #[serde(default)]
    pub assignee_ids: Vec<String>,
    #[serde(default)]
    pub tag_ids: Vec<String>,
    #[serde(default)]
    pub note: String,
    /// The archive state the user wants (what the task should show as); `None` leaves it as it is. Stored as an
    /// override only when it differs from the automatic rule, otherwise the override is cleared.
    #[serde(default)]
    pub archived_override: Option<bool>,
}

/// Which tasks to list; unset = all.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase", default)]
pub struct TaskFilter {
    pub project_ids: Option<Vec<String>>,
    pub statuses: Option<Vec<TaskStatus>>,
    pub assigned_to_me: bool,
    /// Also list archived tasks (done for more than [`ARCHIVE_AFTER_DAYS`] days). Off by default.
    pub include_archived: bool,
}

/// A done task is archived once it was completed more than this many days ago.
pub const ARCHIVE_AFTER_DAYS: i64 = 7;

/// A task with the time tracked on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TaskItem {
    #[serde(flatten)]
    pub task: Task,
    /// Seconds of live linked entries; a running entry counts up to now.
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub tracked_secs: i64,
    /// Done for more than [`ARCHIVE_AFTER_DAYS`] days. Derived when listing, never stored: reopening the task
    /// (which clears `completed_at`) brings it back.
    pub archived: bool,
}

/// Kostenstelle: accounting unit time is allocated to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct CostCenter {
    pub id: String,
    pub workspace_id: String,
    /// Accounting code, unique per workspace (e.g. `4711`).
    pub code: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub active: bool,
    /// Inclusive validity; `None` = open-ended.
    pub valid_from: Option<chrono::NaiveDate>,
    pub valid_to: Option<chrono::NaiveDate>,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub created_at: i64,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub updated_at: i64,
}

impl CostCenter {
    /// Active and valid on `date`.
    pub fn usable_on(&self, date: chrono::NaiveDate) -> bool {
        self.active
            && self.valid_from.is_none_or(|from| from <= date)
            && self.valid_to.is_none_or(|to| date <= to)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct CostCenterInput {
    pub code: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub active: bool,
    pub valid_from: Option<chrono::NaiveDate>,
    pub valid_to: Option<chrono::NaiveDate>,
}

/// Default cost center of the user from `valid_from` on (inclusive range).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct CostCenterAssignment {
    pub id: String,
    pub cost_center_id: String,
    pub valid_from: chrono::NaiveDate,
    pub valid_to: Option<chrono::NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct CostCenterAssignmentInput {
    pub cost_center_id: String,
    pub valid_from: chrono::NaiveDate,
    pub valid_to: Option<chrono::NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TimeEntry {
    pub id: String,
    pub workspace_id: String,
    pub user_id: String,
    /// `None` only on entries recorded before activities existed (and
    /// possibly on entries created by addons).
    pub activity_id: Option<String>,
    pub project_id: Option<String>,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub start_at: i64,
    /// `None` while the timer is running.
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub end_at: Option<i64>,
    /// IANA time zone at start.
    pub tz: String,
    pub note: String,
    pub billable: bool,
    pub source: EntrySource,
    pub source_ref: Option<String>,
    pub locked: bool,
    pub tag_ids: Vec<String>,
    /// Resolved when the entry is written (see `Core::resolve_cost_center`).
    pub cost_center_id: Option<String>,
    /// The task this time was tracked for. May name a task this device does not know (or one that was deleted):
    /// readers treat that as no task.
    #[serde(default)]
    pub task_id: Option<String>,
    /// Values of add-ons' entry fields, by `<addon id>/<field key>`.
    #[serde(default)]
    pub addon_fields: EntryFields,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub created_at: i64,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub updated_at: i64,
}

impl TimeEntry {
    pub fn is_running(&self) -> bool {
        self.end_at.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct EntryInput {
    /// Required for manual entries and edits.
    #[serde(default)]
    pub activity_id: Option<String>,
    pub project_id: Option<String>,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub start_at: i64,
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub end_at: Option<i64>,
    pub tz: Option<String>,
    pub note: String,
    /// `None` = take the project's default.
    pub billable: Option<bool>,
    pub tag_ids: Vec<String>,
    /// `None` = resolve from the project, then the user's default.
    #[serde(default)]
    pub cost_center_id: Option<String>,
    /// The task the time is for (must be a live task of the workspace).
    #[serde(default)]
    pub task_id: Option<String>,
    /// `None` = keep the entry's fields (none on a new entry).
    #[serde(default)]
    pub addon_fields: Option<EntryFields>,
}

/// Changes applied to several entries at once (timesheet bulk actions).
/// Unset fields keep each entry's value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase", default)]
pub struct EntryPatch {
    pub activity_id: Option<String>,
    /// Replace the project with `project_id` (`None` = no project).
    pub set_project: bool,
    pub project_id: Option<String>,
    /// Added tags replace tags of the same group.
    pub add_tag_ids: Vec<String>,
    pub remove_tag_ids: Vec<String>,
    pub billable: Option<bool>,
}

/// Outcome of a bulk action. Locked entries are skipped, not errors.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct BulkResult {
    pub changed: u32,
    pub skipped_locked: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Pause {
    pub id: String,
    pub workspace_id: String,
    pub user_id: String,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub start_at: i64,
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub end_at: Option<i64>,
    pub kind: PauseKind,
    /// Entry that was running when the pause started; resume continues it.
    pub resume_entry_id: Option<String>,
    /// Auto-pause: entry that continues after the pause.
    pub followup_entry_id: Option<String>,
    /// Auto-pause: the pause has been cut out of the entries.
    pub applied: bool,
    /// Auto-pause: `None` while waiting for the user's decision.
    pub accepted: Option<bool>,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub created_at: i64,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct StartTimer {
    /// Required.
    #[serde(default)]
    pub activity_id: Option<String>,
    pub project_id: Option<String>,
    pub tag_ids: Vec<String>,
    pub note: String,
    pub billable: Option<bool>,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub addon_fields: Option<EntryFields>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum TimerState {
    Idle,
    Running {
        entry: TimeEntry,
    },
    Paused {
        pause: Pause,
        #[serde(rename = "resumeEntry")]
        resume_entry: Option<TimeEntry>,
    },
}

string_enum!(HalfDay { Am => "am", Pm => "pm" });
string_enum!(AbsenceStatus { Requested => "requested", Approved => "approved", Rejected => "rejected" });

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AbsenceType {
    pub id: String,
    /// Built-in types: `vacation`, `sick`, `comp_time`, `training`, `other`.
    pub key: Option<String>,
    pub name: String,
    pub color: String,
    /// Vacation, sickness etc. reduce the day's target. Comp time does not:
    /// it is taken from the balance.
    pub reduces_target: bool,
    /// Counts against the yearly vacation entitlement.
    pub affects_vacation: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AbsenceTypeInput {
    pub name: String,
    pub color: String,
    pub reduces_target: bool,
    pub affects_vacation: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Absence {
    pub id: String,
    pub user_id: String,
    pub type_id: String,
    pub start_date: chrono::NaiveDate,
    /// Inclusive.
    pub end_date: chrono::NaiveDate,
    pub half_day: Option<HalfDay>,
    /// Local wall-clock `HH:MM` the absence starts on the first day; `None`
    /// for full and half days.
    #[serde(default)]
    pub start_time: Option<String>,
    /// Local `HH:MM` it ends on the last day.
    #[serde(default)]
    pub end_time: Option<String>,
    /// `requested` until someone with the right decides, in a shared workspace.
    pub status: AbsenceStatus,
    pub note: String,
    /// Account id of whoever approved or rejected the request.
    pub decided_by: Option<String>,
    pub decision_note: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AbsenceInput {
    pub type_id: String,
    pub start_date: chrono::NaiveDate,
    pub end_date: chrono::NaiveDate,
    pub half_day: Option<HalfDay>,
    /// With `end_time`: a timed absence (local `HH:MM`).
    #[serde(default)]
    pub start_time: Option<String>,
    #[serde(default)]
    pub end_time: Option<String>,
    pub note: String,
}

impl Absence {
    /// Start and end time of a timed absence. Anything else (also a mix that
    /// sync merged from two devices, such as times with a half day) counts as
    /// full or half days. TypeScript twin: `absenceTimes` in `absenceItems.ts`.
    pub fn times(&self) -> Option<(chrono::NaiveTime, chrono::NaiveTime)> {
        if self.half_day.is_some() {
            return None;
        }
        let start = parse_hhmm(self.start_time.as_deref()?).ok()?;
        let end = parse_hhmm(self.end_time.as_deref()?).ok()?;
        (self.start_date < self.end_date || start < end).then_some((start, end))
    }
}

impl AbsenceInput {
    pub fn normalized(mut self) -> Result<Self> {
        if self.end_date < self.start_date {
            return Err(Error::validation("endDate", "must not be before the start"));
        }
        if self.half_day.is_some() && self.start_date != self.end_date {
            return Err(Error::validation("halfDay", "only possible for a single day"));
        }
        match (&self.start_time, &self.end_time) {
            (None, None) => {}
            (Some(start), Some(end)) => {
                if self.half_day.is_some() {
                    return Err(Error::validation("halfDay", "not possible together with times"));
                }
                let (start, end) = (parse_hhmm(start)?, parse_hhmm(end)?);
                if self.start_date == self.end_date && end <= start {
                    return Err(Error::validation("endTime", "must be after the start"));
                }
                if self.start_date != self.end_date && end == chrono::NaiveTime::MIN {
                    return Err(Error::validation(
                        "endTime",
                        "must not be midnight; end on the day before",
                    ));
                }
                self.start_time = Some(start.format("%H:%M").to_string());
                self.end_time = Some(end.format("%H:%M").to_string());
            }
            _ => return Err(Error::validation("endTime", "start and end time go together")),
        }
        self.note = self.note.trim().to_string();
        validate_note(&self.note)?;
        Ok(self)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct CustomHoliday {
    pub id: String,
    pub date: chrono::NaiveDate,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct BalanceAdjustment {
    pub id: String,
    pub date: chrono::NaiveDate,
    /// Positive adds to the balance, negative removes.
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub minutes: i64,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct BalanceAdjustmentInput {
    pub date: chrono::NaiveDate,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub minutes: i64,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct JurisdictionSelection {
    pub profile_id: String,
    pub region: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase", default)]
pub struct WorkSettings {
    /// `None` = the country profile's statutory minimum.
    pub vacation_days_per_year: Option<f64>,
    /// Deduct missing legal breaks from worked time (otherwise only warn).
    pub deduct_breaks: bool,
    pub auto_pause: crate::autopause::AutoPauseConfig,
}

impl Default for WorkSettings {
    fn default() -> Self {
        Self {
            vacation_days_per_year: None,
            deduct_breaks: true,
            auto_pause: crate::autopause::AutoPauseConfig::default(),
        }
    }
}

impl WorkSettings {
    pub fn validate(&self) -> Result<()> {
        if self
            .vacation_days_per_year
            .is_some_and(|d| !(0.0..=366.0).contains(&d))
        {
            return Err(Error::validation(
                "vacationDaysPerYear",
                "must be between 0 and 366",
            ));
        }
        self.auto_pause.validate()
    }
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

pub const MAX_NAME_LEN: usize = 120;
pub const MAX_ALIAS_LEN: usize = 32;
pub const MAX_NOTE_LEN: usize = 2000;

fn trimmed_opt(v: &Option<String>) -> Option<String> {
    v.as_ref().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn validate_name(field: &str, name: &str) -> Result<()> {
    let len = name.trim().chars().count();
    if len == 0 {
        return Err(Error::validation(field, "must not be empty"));
    }
    if len > MAX_NAME_LEN {
        return Err(Error::validation(
            field,
            format!("must be at most {MAX_NAME_LEN} characters"),
        ));
    }
    Ok(())
}

pub fn validate_color(color: &str) -> Result<()> {
    let ok = color.len() == 7 && color.starts_with('#') && color[1..].chars().all(|c| c.is_ascii_hexdigit());
    if ok {
        Ok(())
    } else {
        Err(Error::validation("color", "must be a hex color like #3b82f6"))
    }
}

/// Aliases are used in the quick switch (`#ALIAS`) and in exports, so they
/// are limited to characters that survive both.
pub fn validate_alias(alias: &str) -> Result<()> {
    let mut chars = alias.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_alphanumeric());
    let rest_ok = chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if !first_ok || !rest_ok || alias.len() > MAX_ALIAS_LEN {
        return Err(Error::validation(
            "alias",
            format!("1–{MAX_ALIAS_LEN} characters: letters, digits, '.', '_' or '-', starting with a letter or digit"),
        ));
    }
    Ok(())
}

pub fn validate_tz(tz: &str) -> Result<()> {
    tz.parse::<chrono_tz::Tz>()
        .map(|_| ())
        .map_err(|_| Error::validation("tz", format!("unknown time zone '{tz}'")))
}

impl ProjectInput {
    /// Validates and normalizes (trims, empty → `None`).
    pub fn normalized(mut self) -> Result<Self> {
        self.name = self.name.trim().to_string();
        validate_name("name", &self.name)?;
        self.alias = trimmed_opt(&self.alias);
        if let Some(alias) = &self.alias {
            validate_alias(alias)?;
        }
        validate_color(&self.color)?;
        self.client = trimmed_opt(&self.client);
        if self.budget_minutes.is_some_and(|m| m < 0) {
            return Err(Error::validation("budgetMinutes", "must not be negative"));
        }
        if !(1..=100).contains(&self.budget_warn_pct) {
            return Err(Error::validation("budgetWarnPct", "must be between 1 and 100"));
        }
        self.manager_id = trimmed_opt(&self.manager_id);
        self.member_ids.retain(|id| !id.trim().is_empty());
        self.member_ids.sort();
        self.member_ids.dedup();
        Ok(self)
    }
}

impl TagInput {
    pub fn normalized(mut self) -> Result<Self> {
        self.name = self.name.trim().to_string();
        validate_name("name", &self.name)?;
        validate_color(&self.color)?;
        self.group_name = trimmed_opt(&self.group_name);
        Ok(self)
    }
}

impl TaskInput {
    pub fn normalized(mut self) -> Result<Self> {
        self.title = self.title.trim().to_string();
        validate_name("title", &self.title)?;
        self.project_id = trimmed_opt(&self.project_id);
        self.activity_id = trimmed_opt(&self.activity_id);
        if matches!(self.estimate_minutes, Some(m) if m <= 0) {
            return Err(Error::validation("estimateMinutes", "must be greater than zero"));
        }
        validate_note(&self.note)?;
        self.assignee_ids.sort();
        self.assignee_ids.dedup();
        self.tag_ids.sort();
        self.tag_ids.dedup();
        Ok(self)
    }
}

impl ActivityInput {
    pub fn normalized(mut self) -> Result<Self> {
        self.name = self.name.trim().to_string();
        validate_name("name", &self.name)?;
        validate_color(&self.color)?;
        Ok(self)
    }
}

pub const MAX_CODE_LEN: usize = 32;

impl CostCenterInput {
    pub fn normalized(mut self) -> Result<Self> {
        self.code = self.code.trim().to_string();
        if self.code.is_empty() || self.code.chars().count() > MAX_CODE_LEN {
            return Err(Error::validation("code", format!("1–{MAX_CODE_LEN} characters")));
        }
        self.name = self.name.trim().to_string();
        validate_name("name", &self.name)?;
        if let (Some(from), Some(to)) = (self.valid_from, self.valid_to) {
            if to < from {
                return Err(Error::validation("validTo", "must not be before the start"));
            }
        }
        Ok(self)
    }
}

impl CostCenterAssignmentInput {
    pub fn validate(&self) -> Result<()> {
        if self.valid_to.is_some_and(|to| to < self.valid_from) {
            return Err(Error::validation("validTo", "must not be before the start"));
        }
        Ok(())
    }
}

pub fn validate_note(note: &str) -> Result<()> {
    if note.chars().count() > MAX_NOTE_LEN {
        return Err(Error::validation(
            "note",
            format!("must be at most {MAX_NOTE_LEN} characters"),
        ));
    }
    Ok(())
}

impl EntryInput {
    pub fn normalized(mut self) -> Result<Self> {
        if let Some(end) = self.end_at {
            if end < self.start_at {
                return Err(Error::validation("endAt", "must not be before the start"));
            }
        }
        if let Some(tz) = &self.tz {
            validate_tz(tz)?;
        }
        self.note = self.note.trim().to_string();
        validate_note(&self.note)?;
        self.activity_id = trimmed_opt(&self.activity_id);
        self.tag_ids.sort();
        self.tag_ids.dedup();
        self.addon_fields = self.addon_fields.map(crate::entry_fields::check).transpose()?;
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> ProjectInput {
        ProjectInput {
            name: "  Website  ".into(),
            alias: Some(" WEB-1 ".into()),
            color: "#3b82f6".into(),
            parent_id: None,
            client: Some("".into()),
            budget_minutes: Some(600),
            budget_period: BudgetPeriod::Total,
            budget_warn_pct: 80,
            billable_default: true,
            status: ProjectStatus::Active,
            cost_center_id: None,
            visibility: Default::default(),
            manager_id: None,
            member_ids: Vec::new(),
        }
    }

    #[test]
    fn absence_times_are_validated() {
        let input = |from: &str, to: &str, start: Option<&str>, end: Option<&str>| AbsenceInput {
            type_id: "t".into(),
            start_date: from.parse().unwrap(),
            end_date: to.parse().unwrap(),
            half_day: None,
            start_time: start.map(Into::into),
            end_time: end.map(Into::into),
            note: String::new(),
        };
        let day = "2026-06-01";
        let ok = input(day, day, Some("9:00"), Some("10:30")).normalized().unwrap();
        assert_eq!(
            (ok.start_time.as_deref(), ok.end_time.as_deref()),
            (Some("09:00"), Some("10:30"))
        );
        // Over several days the clock times need no order.
        assert!(input(day, "2026-06-02", Some("17:00"), Some("08:00"))
            .normalized()
            .is_ok());
        for bad in [
            input(day, day, Some("09:00"), None),
            input(day, day, None, Some("09:00")),
            input(day, day, Some("10:00"), Some("10:00")),
            input(day, day, Some("10:00"), Some("09:00")),
            input(day, day, Some("25:00"), Some("26:00")),
            input(day, "2026-06-02", Some("09:00"), Some("00:00")),
            AbsenceInput {
                half_day: Some(HalfDay::Am),
                ..input(day, day, Some("09:00"), Some("10:00"))
            },
        ] {
            assert!(bad.clone().normalized().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn project_input_is_normalized() {
        let p = project().normalized().unwrap();
        assert_eq!(p.name, "Website");
        assert_eq!(p.alias.as_deref(), Some("WEB-1"));
        assert_eq!(p.client, None);
    }

    #[test]
    fn project_input_rejects_bad_values() {
        let bad_alias = ProjectInput {
            alias: Some("#web".into()),
            ..project()
        };
        assert!(bad_alias.normalized().is_err());
        let bad_color = ProjectInput {
            color: "blue".into(),
            ..project()
        };
        assert!(bad_color.normalized().is_err());
        let bad_name = ProjectInput {
            name: "   ".into(),
            ..project()
        };
        assert!(bad_name.normalized().is_err());
        let bad_warn = ProjectInput {
            budget_warn_pct: 0,
            ..project()
        };
        assert!(bad_warn.normalized().is_err());
    }

    #[test]
    fn entry_input_checks_range_and_tz() {
        let e = EntryInput {
            task_id: None,
            activity_id: None,
            project_id: None,
            start_at: 100,
            end_at: Some(50),
            tz: None,
            note: String::new(),
            billable: None,
            tag_ids: vec![],
            cost_center_id: None,
            addon_fields: None,
        };
        assert!(e.clone().normalized().is_err());
        let bad_tz = EntryInput {
            end_at: Some(200),
            tz: Some("Mars/Base".into()),
            ..e.clone()
        };
        assert!(bad_tz.normalized().is_err());
        let ok = EntryInput {
            end_at: Some(200),
            tz: Some("Europe/Vienna".into()),
            tag_ids: vec!["b".into(), "a".into(), "b".into()],
            ..e
        };
        assert_eq!(ok.normalized().unwrap().tag_ids, vec!["a", "b"]);
    }

    #[test]
    fn enums_roundtrip_storage_values() {
        assert_eq!("auto_lunch".parse::<PauseKind>().unwrap(), PauseKind::AutoLunch);
        assert_eq!(PauseKind::AutoLunch.as_str(), "auto_lunch");
        assert!("nope".parse::<EntrySource>().is_err());
    }
}
