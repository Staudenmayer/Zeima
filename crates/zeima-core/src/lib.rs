//! Domain core for Zeima.
//!
//! Pure modules (models, validation, clocks, summaries) compile without any
//! I/O so the crate can be built for WASM and reused by the server. SQLite
//! persistence and services live behind the `db` feature.

pub mod addon;
pub mod addon_sig;
pub mod autopause;
pub mod clock;
pub mod entitlement;
pub mod entry_fields;
pub mod error;
pub mod events;
pub mod export;
pub mod fsperm;
pub mod hlc;
pub mod ids;
pub mod import;
pub mod jurisdiction;
pub mod locale;
pub mod meeting;
pub mod model;
pub mod policy;
pub mod report;
pub mod summary;
pub mod sync;
pub mod worktime;

#[cfg(feature = "db")]
mod away;
#[cfg(feature = "db")]
pub mod db;
#[cfg(feature = "db")]
mod repo;
#[cfg(feature = "db")]
mod timer;

#[cfg(feature = "db")]
pub use away::{AwayItem, AwayResolution};

pub use error::{Error, Result};

#[cfg(feature = "db")]
pub use repo::ACCOUNT_GROUPS_KEY;
#[cfg(feature = "db")]
pub use repo::{
    default_schedule, AddonRecord, Balance, BudgetStatus, HolidayView, ProfileSummary, VacationSummary,
    WorkScheduleInput,
};
#[cfg(feature = "db")]
pub use repo::{AddonOrgConsent, DeletedEntry};
#[cfg(feature = "db")]
pub use repo::{AiAuditClient, AiAuditFilter, AiAuditInput, AiAuditRow, AiIntegration, AiPolicyCell};
#[cfg(feature = "db")]
pub use repo::{ApplyReport, FieldView, Outbox, RemoteRow, SyncConflict, SYNCED_TABLES, SYNC_BATCH};
#[cfg(feature = "db")]
pub use repo::{CatalogueKind, CatalogueUsage};
#[cfg(feature = "db")]
pub use repo::{Feed, FeedWorkspaces, PullPage, SyncAccount, SYNC_WORKSPACE_KEY};
#[cfg(feature = "db")]
pub use repo::{IdTotal, TeamMember};
#[cfg(feature = "db")]
pub use repo::{
    ImportPreview, ImportReport, LocationKind, LocationPattern, Office, PatternDay, WorkLocation,
};
#[cfg(feature = "db")]
pub use repo::{Meeting, MeetingInput, MeetingOccurrence, MeetingResponse, Room, RsvpStatus};

#[cfg(feature = "db")]
pub use db::{Core, WorkspaceInfo};
