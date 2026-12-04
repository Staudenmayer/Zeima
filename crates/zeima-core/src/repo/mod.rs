//! Repositories. Each is an `impl Core` block; writes go through
//! [`crate::db::WriteTx`] so they are stamped and change-logged.

mod activities;
mod addons;
mod ai;
mod budget;
mod catalogue;
mod cost_centers;
mod data;
mod display;
mod entries;
mod import;
mod locations;
mod meetings;
mod policies;
mod projects;
mod rooms;
mod sync_apply;
mod sync_feed;
mod sync_groups;
mod sync_ids;
mod sync_outbox;
mod sync_rekey;
mod tags;
mod tasks;
mod team;
mod work;

pub(crate) use addons::org_identity_key;
pub use addons::{AddonOrgConsent, AddonRecord};
pub use ai::{AiAuditClient, AiAuditFilter, AiAuditInput, AiAuditRow, AiIntegration, AiPolicyCell};
pub use budget::BudgetStatus;
pub use catalogue::{CatalogueKind, CatalogueUsage};
pub use entries::DeletedEntry;
pub use import::{ImportPreview, ImportReport};
pub use locations::{LocationKind, LocationPattern, Office, PatternDay, WorkLocation};
pub use meetings::{Meeting, MeetingInput, MeetingOccurrence, MeetingResponse, RsvpStatus};
pub use policies::ACCOUNT_GROUPS_KEY;
pub use rooms::Room;
pub use sync_apply::{ApplyReport, FieldView, RemoteRow, SyncConflict};
pub(crate) use sync_feed::forget_epoch;
pub use sync_feed::{Feed, FeedWorkspaces, PullPage, SyncAccount, SYNC_WORKSPACE_KEY};
pub(crate) use sync_outbox::unsent_changes;
pub use sync_outbox::{Outbox, BATCH as SYNC_BATCH, SYNCED_TABLES};
pub(crate) use sync_rekey::rekey_org_rows;
pub use team::{IdTotal, TeamMember};
pub(crate) use work::invalidate_entry_days;
pub use work::{default_schedule, Balance, HolidayView, ProfileSummary, VacationSummary, WorkScheduleInput};

pub(crate) use activities::check_entry_activity;
pub(crate) use cost_centers::{check_cost_center_ref, resolve_cost_center};
pub(crate) use entries::{fetch_entry, fetch_running, insert_entry, new_entry, update_entry_row};
pub(crate) use projects::{ensure_trackable, fetch_project, soft_delete};
pub(crate) use tags::{fetch_tag, validate_entry_tags};
pub(crate) use tasks::{check_entry_task, complete_task, live_task_id, mark_started, pause_if_progress};

use crate::Error;

/// Turns a unique-index violation into a validation error on `field`.
pub(crate) fn unique_violation(err: sqlx::Error, field: &str, message: &str) -> Error {
    match &err {
        sqlx::Error::Database(db) if db.is_unique_violation() => Error::validation(field, message),
        _ => Error::Db(err),
    }
}

pub(crate) fn not_found(entity: &'static str, id: &str) -> Error {
    Error::NotFound {
        entity,
        id: id.to_string(),
    }
}
