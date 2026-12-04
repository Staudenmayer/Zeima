//! The rmcp `ServerHandler`. `call_tool` is the security-critical pipeline:
//! every tool goes through validate -> resolve -> gate -> execute -> audit.

use std::future::Future;
use std::sync::Arc;
use std::task::Poll;

use chrono::{TimeZone, Utc};
use chrono_tz::Tz;
use rmcp::{
    handler::server::ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, JsonObject,
        ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
    },
    service::RequestContext,
    ErrorData as McpError, RoleServer,
};
use serde::de::DeserializeOwned;
use serde_json::Value;
use unicode_general_category::{get_general_category, GeneralCategory};

use crate::backend::Backend;
use crate::category::{Category, Perm, Resource, ResourceSet};
use crate::cursor;
use crate::error::ToolError;
use crate::gate::{AuditOutcome, DenyReason, Gate, GateOutcome, OpDetail, PendingOp};
use crate::time::{
    self, check_bounds, check_span, duration_minutes, format_in_zone, parse_instant, parse_range,
};
use crate::tools::{self, ToolSpec};
use crate::types::*;

mod catalogue;
pub use catalogue::ORG_REFUSED;

pub const MAX_DELETE_IDS: usize = 50;
pub const DEFAULT_LIMIT: u32 = 100;
pub const MAX_LIMIT: u32 = 500;
/// Truncation of existing (stored) notes in listings; new notes are shown whole.
const NOTE_MAX_CHARS: usize = 200;

const INSTRUCTIONS: &str = "Zeima time tracking. Call get_context first. Times are in the \
user's time zone unless you give an explicit offset. Write and delete calls may require the \
user's approval in the Zeima app and can be denied; do not retry a denied call.";

/// Per-connection context (who is calling). Set by the app after the preamble.
#[derive(Clone, Debug)]
pub struct ConnCtx {
    pub integration_id: String,
    /// Name and kind of the client at connection time (recorded with every audit row).
    pub integration_name: String,
    pub client_kind: String,
}

pub struct ZeimaServer<B: Backend, G: Gate> {
    backend: Arc<B>,
    gate: Arc<G>,
    ctx: ConnCtx,
}

impl<B: Backend, G: Gate> Clone for ZeimaServer<B, G> {
    fn clone(&self) -> Self {
        Self {
            backend: self.backend.clone(),
            gate: self.gate.clone(),
            ctx: self.ctx.clone(),
        }
    }
}

/// What a prepared call will run. Built before the gate; executed unchanged
/// after it (arguments are never re-parsed).
enum Action {
    GetContext,
    ListProjects(ListProjects),
    ListActivities(ListActivities),
    ListTags,
    ListCostCenters {
        include_inactive: bool,
    },
    /// A catalogue create, update or delete (see `catalogue.rs`).
    Catalogue(catalogue::CatalogueOp),
    ListEntries {
        q: EntryQuery,
        limit: usize,
        after: Option<cursor::Cursor>,
        query_hash: String,
    },
    GetEntry(String),
    ListTasks {
        q: ListTasks,
        limit: usize,
        after: Option<cursor::Cursor>,
        query_hash: String,
    },
    GetTask(String),
    Summarize(SummaryQuery),
    GetTimer,
    StartTimer {
        args: StartTimerArgs,
        expect_running: Option<String>,
    },
    StopTimer {
        expect: Option<String>,
    },
    PauseTimer {
        expect: Option<String>,
    },
    ResumeTimer {
        expect: Option<String>,
    },
    CreateEntry(NewEntry),
    UpdateEntry {
        id: String,
        change: EntryChange,
        expect_updated_at: i64,
    },
    /// Fails after the gate with this error (nothing runs).
    Fail(ToolError),
    CreateTask(NewTask),
    UpdateTask {
        id: String,
        change: TaskChange,
        expect_updated_at: i64,
    },
    DeleteTask {
        id: String,
        expect_updated_at: i64,
        /// Why nothing can be deleted (unknown id, task has entries). The call passes the gate as a read, so a
        /// denied integration learns nothing, and then fails with this error.
        blocked: Option<ToolError>,
    },
    DeleteEntries {
        /// Deletable entries found at preparation time with the `updated_at`
        /// shown to the user. Empty: nothing to delete, backend not called.
        found: Vec<(String, i64)>,
        locked: u32,
        not_found: Vec<String>,
    },
}

struct Prepared {
    op: PendingOp,
    ws: WorkspaceRef,
    action: Action,
}

/// Names resolved for the approval summary.
#[derive(Default)]
struct Refs {
    activity: Option<String>,
    project: Option<String>,
    tags: Vec<String>,
    task: Option<String>,
}

impl<B: Backend, G: Gate> ZeimaServer<B, G> {
    pub fn new(backend: Arc<B>, gate: Arc<G>, ctx: ConnCtx) -> Self {
        Self { backend, gate, ctx }
    }

    /// The full pipeline. Tool failures are `Ok(isError result)`; only an
    /// unknown tool is a protocol error.
    pub async fn handle_call(
        &self,
        name: &str,
        args: Option<JsonObject>,
    ) -> Result<CallToolResult, McpError> {
        self.handle_call_until(name, args, std::future::pending()).await
    }

    /// [`Self::handle_call`] that gives up while it waits for the gate once `cancelled` completes (the client
    /// cancelled the request or went away): the pending approval is withdrawn, the backend is never called and
    /// the call is audited as `cancelled`.
    pub async fn handle_call_until(
        &self,
        name: &str,
        args: Option<JsonObject>,
        cancelled: impl Future<Output = ()>,
    ) -> Result<CallToolResult, McpError> {
        // 1. Registry lookup.
        let spec = tools::spec(name)
            .ok_or_else(|| McpError::invalid_params(format!("Unknown tool: {name}"), None))?;
        // 2-3. Validate, resolve, load, build the PendingOp.
        let prepared = match self.prepare(spec, args).await {
            Ok(p) => p,
            Err(PrepareEnd::Error(e)) => return Ok(error_result(&e)),
            // `prepare` turns neutral failures into a prepared `Fail`.
            Err(PrepareEnd::Neutral(e, _)) => return Ok(error_result(&e)),
        };
        let Prepared { op, ws, action } = prepared;

        // 4. Gate.
        let (asked, redact) = match first(self.gate.check(&op), cancelled).await {
            None => {
                self.gate.record(&op, AuditOutcome::Cancelled, &[]).await;
                return Ok(error_result(&ToolError::internal(
                    "The request was cancelled. Nothing was changed.",
                )));
            }
            Some(GateOutcome::Proceed { asked, visible }) => (asked, Redact(visible)),
            Some(GateOutcome::Denied { reason }) => {
                // 5. Denied: tool-level error, no args echoed, backend untouched.
                self.gate
                    .record(&op, AuditOutcome::from_denied(reason), &[])
                    .await;
                return Ok(CallToolResult::error(vec![ContentBlock::text(deny_message(
                    reason,
                ))]));
            }
        };

        // 6-7. Execute exactly the prepared op, then audit.
        match self.execute(&ws, action, redact).await {
            Ok((value, affected)) => {
                let outcome = if asked {
                    AuditOutcome::Approved
                } else {
                    AuditOutcome::Allowed
                };
                self.gate.record(&op, outcome, &affected).await;
                Ok(CallToolResult::structured(value))
            }
            Err(e) => {
                self.gate.record(&op, AuditOutcome::Error, &[]).await;
                Ok(error_result(&e))
            }
        }
    }

    fn zone(&self) -> Tz {
        self.backend.zone()
    }

    /// The operation with its primary permission from the tool's registry entry. A write or delete also needs the
    /// read of its own resource (its result returns that resource's data); anything else the call needs is added
    /// with [`with_needs`].
    fn pending(
        &self,
        spec: &ToolSpec,
        ws: &WorkspaceRef,
        summary: String,
        details: Vec<OpDetail>,
    ) -> PendingOp {
        let summary = if spec.category == Category::Read {
            summary
        } else {
            format!("{summary} in workspace \"{}\"", clean(&ws.name, 80))
        };
        let primary = Perm::new(spec.resource, spec.category);
        let also = if spec.category == Category::Read {
            vec![]
        } else {
            vec![Perm::read(spec.resource)]
        };
        PendingOp {
            integration_id: self.ctx.integration_id.clone(),
            integration_name: self.ctx.integration_name.clone(),
            client_kind: self.ctx.client_kind.clone(),
            tool: spec.name,
            primary,
            also,
            workspace: ws.clone(),
            summary,
            details,
        }
    }

    async fn resolve_refs(
        &self,
        ws: &WorkspaceRef,
        activity_id: Option<&str>,
        project_id: Option<&str>,
        tag_ids: &[String],
        task_id: Option<&str>,
    ) -> Result<Refs, PrepareEnd> {
        let mut refs = Refs::default();
        if let Some(id) = activity_id {
            let all = self
                .backend
                .list_activities(
                    ws,
                    ListActivities {
                        include_archived: true,
                    },
                )
                .await?;
            let a = all.iter().find(|a| a.id == id).ok_or_else(|| {
                PrepareEnd::Neutral(
                    ToolError::invalid(format!("Unknown activityId \"{id}\". Use list_activities.")),
                    ws.clone(),
                )
            })?;
            refs.activity = Some(a.name.clone());
        }
        if let Some(id) = project_id {
            let all = self
                .backend
                .list_projects(
                    ws,
                    ListProjects {
                        query: None,
                        include_archived: true,
                    },
                )
                .await?;
            let p = all.iter().find(|p| p.id == id).ok_or_else(|| {
                PrepareEnd::Neutral(
                    ToolError::invalid(format!("Unknown projectId \"{id}\". Use list_projects.")),
                    ws.clone(),
                )
            })?;
            refs.project = Some(p.name.clone());
        }
        if let Some(id) = task_id {
            let t = self.backend.get_task(ws, id).await.map_err(|e| {
                if e.kind == crate::error::ToolErrorKind::NotFound {
                    PrepareEnd::Neutral(
                        ToolError::invalid(format!("Unknown taskId \"{id}\". Use list_tasks.")),
                        ws.clone(),
                    )
                } else {
                    PrepareEnd::Error(e)
                }
            })?;
            if t.archived {
                // No title: the error is only shown to an integration that passed the read gate, and carries
                // nothing it could not have read; a fixed text keeps it that way.
                return Err(PrepareEnd::Neutral(
                    ToolError::invalid("This task is archived. Unarchive it with update_task first."),
                    ws.clone(),
                ));
            }
            refs.task = Some(t.title);
        }
        if !tag_ids.is_empty() {
            let all = self.backend.list_tags(ws).await?;
            for id in tag_ids {
                let t = all.iter().find(|t| &t.id == id).ok_or_else(|| {
                    PrepareEnd::Neutral(
                        ToolError::invalid(format!("Unknown tagId \"{id}\". Use list_tags.")),
                        ws.clone(),
                    )
                })?;
                refs.tags.push(t.name.clone());
            }
        }
        Ok(refs)
    }

    async fn prepare(
        &self,
        spec: &'static ToolSpec,
        args: Option<JsonObject>,
    ) -> Result<Prepared, PrepareEnd> {
        // The reads the input names, filled in by `prepare_inner` before it looks anything up.
        let mut reads: Vec<Perm> = Vec::new();
        match self.prepare_inner(spec, args, &mut reads).await {
            Err(PrepareEnd::Neutral(e, ws)) => {
                // Gated as a read whatever the tool: unknown and existing ids look alike to a denied client.
                let op = self.pending(spec, &ws, "Check a reference (not available)".into(), vec![]);
                let op = probe(op, &reads);
                Ok(Prepared {
                    op,
                    ws,
                    action: Action::Fail(e),
                })
            }
            other => other,
        }
    }

    async fn prepare_inner(
        &self,
        spec: &'static ToolSpec,
        args: Option<JsonObject>,
        reads: &mut Vec<Perm>,
    ) -> Result<Prepared, PrepareEnd> {
        let tz = self.zone();
        let read_summary = |ws: &WorkspaceRef| format!("{} ({})", spec.title, clean(&ws.name, 80));
        match spec.name {
            "get_context" => {
                let _: NoArgs = parse_args(args)?;
                let ws = self.backend.resolve_workspace(None).await?;
                Ok(Prepared {
                    op: self.pending(spec, &ws, read_summary(&ws), vec![]),
                    ws,
                    action: Action::GetContext,
                })
            }
            "get_timer" => {
                let _: NoArgs = parse_args(args)?;
                let ws = self.backend.resolve_workspace(None).await?;
                Ok(Prepared {
                    op: self.pending(spec, &ws, read_summary(&ws), vec![]),
                    ws,
                    action: Action::GetTimer,
                })
            }
            "list_projects" => {
                let a: ListProjectsIn = parse_args(args)?;
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                Ok(Prepared {
                    op: self.pending(spec, &ws, read_summary(&ws), vec![]),
                    ws,
                    action: Action::ListProjects(ListProjects {
                        query: a.query,
                        include_archived: a.include_archived.unwrap_or(false),
                    }),
                })
            }
            "list_activities" => {
                let a: ListActivitiesIn = parse_args(args)?;
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                Ok(Prepared {
                    op: self.pending(spec, &ws, read_summary(&ws), vec![]),
                    ws,
                    action: Action::ListActivities(ListActivities {
                        include_archived: a.include_archived.unwrap_or(false),
                    }),
                })
            }
            "list_tags" => {
                let a: ListTagsIn = parse_args(args)?;
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                Ok(Prepared {
                    op: self.pending(spec, &ws, read_summary(&ws), vec![]),
                    ws,
                    action: Action::ListTags,
                })
            }
            "list_cost_centers" => {
                let a: ListCostCentersIn = parse_args(args)?;
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                Ok(Prepared {
                    op: self.pending(spec, &ws, read_summary(&ws), vec![]),
                    ws,
                    action: Action::ListCostCenters {
                        include_inactive: a.include_inactive.unwrap_or(false),
                    },
                })
            }
            name if catalogue::is_catalogue_tool(name) => self.prepare_catalogue(spec, args, reads).await,
            "list_entries" => {
                let a: ListEntriesIn = parse_args(args)?;
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                let (from_ms, to_ms) = parse_range(&a.from, &a.to, tz)?;
                let mut tag_ids = a.tag_ids.unwrap_or_default();
                tag_ids.sort();
                tag_ids.dedup();
                let q = EntryQuery {
                    from_ms,
                    to_ms,
                    project_id: a.project_id,
                    activity_id: a.activity_id,
                    tag_ids,
                    query: a.query.filter(|s| !s.is_empty()),
                };
                let canonical = serde_json::json!([
                    ws.id,
                    q.from_ms,
                    q.to_ms,
                    q.project_id,
                    q.activity_id,
                    q.tag_ids,
                    q.query
                ])
                .to_string();
                let query_hash = cursor::query_hash(&canonical);
                let after = a
                    .cursor
                    .as_deref()
                    .map(|c| cursor::decode(c, &query_hash))
                    .transpose()?;
                let limit = a.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT) as usize;
                Ok(Prepared {
                    op: self.pending(spec, &ws, read_summary(&ws), vec![]),
                    ws,
                    action: Action::ListEntries {
                        q,
                        limit,
                        after,
                        query_hash,
                    },
                })
            }
            "get_entry" => {
                let a: GetEntryIn = parse_args(args)?;
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                Ok(Prepared {
                    op: self.pending(spec, &ws, read_summary(&ws), vec![]),
                    ws,
                    action: Action::GetEntry(a.id),
                })
            }
            "list_tasks" => {
                let a: ListTasksIn = parse_args(args)?;
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                let q = ListTasks {
                    status: a.status,
                    project_id: a.project_id,
                    include_archived: a.include_archived.unwrap_or(false),
                };
                let canonical = serde_json::json!([
                    ws.id,
                    q.status.map(TaskState::as_str),
                    q.project_id,
                    q.include_archived
                ])
                .to_string();
                let query_hash = cursor::query_hash(&canonical);
                let after = a
                    .cursor
                    .as_deref()
                    .map(|c| cursor::decode(c, &query_hash))
                    .transpose()?;
                let limit = a.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT) as usize;
                Ok(Prepared {
                    op: self.pending(spec, &ws, read_summary(&ws), vec![]),
                    ws,
                    action: Action::ListTasks {
                        q,
                        limit,
                        after,
                        query_hash,
                    },
                })
            }
            "get_task" => {
                let a: GetTaskIn = parse_args(args)?;
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                Ok(Prepared {
                    op: self.pending(spec, &ws, read_summary(&ws), vec![]),
                    ws,
                    action: Action::GetTask(a.id),
                })
            }
            "create_task" => {
                let a: CreateTaskIn = parse_args(args)?;
                *reads = lookup_reads(false, a.project_id.is_some(), false, false);
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                let refs = self
                    .resolve_refs(&ws, None, a.project_id.as_deref(), &[], None)
                    .await?;
                let title = a.title.trim().to_string();
                let notes = a.notes.unwrap_or_default();
                let status = a.status.unwrap_or(TaskTarget::Todo);
                let summary = format!("Create the task \"{}\"", clean(&title, 80));
                let mut details = vec![OpDetail {
                    label: "Title".into(),
                    value: clean(&title, MAX_TITLE_CHARS),
                }];
                if let Some(p) = &refs.project {
                    details.push(OpDetail {
                        label: "Project".into(),
                        value: clean(p, 80),
                    });
                }
                if status == TaskTarget::Done {
                    details.push(OpDetail {
                        label: "Status".into(),
                        value: "done".into(),
                    });
                }
                if !notes.is_empty() {
                    details.push(OpDetail {
                        label: "Notes".into(),
                        value: clean(&notes, MAX_NOTE_CHARS),
                    });
                }
                Ok(Prepared {
                    op: with_needs(self.pending(spec, &ws, summary, details), reads.iter().copied()),
                    ws,
                    action: Action::CreateTask(NewTask {
                        title,
                        notes,
                        project_id: a.project_id,
                        status,
                    }),
                })
            }
            "update_task" => {
                let a: UpdateTaskIn = parse_args(args)?;
                let project_given = matches!(&a.project_id, Some(Some(_)));
                *reads = lookup_reads(false, project_given, false, false);
                if a.status.is_some() {
                    // Whether the timer runs on the task decides the side effect below: a client that may not
                    // read the timer must not learn it from the decision.
                    reads.push(Perm::read(Resource::Timer));
                }
                let mut side: Vec<Perm> = Vec::new();
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                let current = self
                    .backend
                    .get_task(&ws, &a.id)
                    .await
                    .map_err(|e| neutral_if_missing(e, &ws))?;
                let refs = self
                    .resolve_refs(
                        &ws,
                        None,
                        a.project_id.as_ref().and_then(|p| p.as_deref()),
                        &[],
                        None,
                    )
                    .await?;
                let title = a.title.as_ref().map(|t| t.trim().to_string());
                let mut details = Vec::new();
                if let Some(t) = &title {
                    details.push(change_detail("Title", Some(&current.title), Some(t)));
                }
                if let Some(n) = &a.notes {
                    details.push(change_detail("Notes", Some(&current.notes), Some(n)));
                }
                if let Some(p) = &a.project_id {
                    details.push(change_detail(
                        "Project",
                        current.project_name.as_deref(),
                        p.as_ref().and(refs.project.as_deref()),
                    ));
                }
                if let Some(st) = a.status {
                    details.push(change_detail(
                        "Status",
                        Some(current.status.as_str()),
                        Some(st.as_str()),
                    ));
                    // Completing or reopening stops the timer that runs on the task.
                    let timer = self.backend.timer().await?;
                    if timer
                        .entry
                        .as_ref()
                        .is_some_and(|e| e.task_id.as_deref() == Some(current.id.as_str()))
                        && current.status.as_str() != st.as_str()
                    {
                        details.push(OpDetail {
                            label: "Timer".into(),
                            value: "The timer on this task is stopped".into(),
                        });
                        side.push(Perm::write(Resource::Timer));
                    }
                }
                if let Some(ar) = a.archived {
                    details.push(change_detail(
                        "Archived",
                        Some(yes_no(current.archived)),
                        Some(yes_no(ar)),
                    ));
                }
                let summary = format!("Edit the task \"{}\"", clean(&current.title, 80));
                let change = TaskChange {
                    title,
                    notes: a.notes,
                    project_id: a.project_id,
                    status: a.status,
                    archived: a.archived,
                };
                Ok(Prepared {
                    op: with_needs(
                        self.pending(spec, &ws, summary, details),
                        reads.iter().copied().chain(side),
                    ),
                    ws,
                    action: Action::UpdateTask {
                        id: a.id,
                        change,
                        expect_updated_at: current.updated_at,
                    },
                })
            }
            "delete_task" => {
                let a: DeleteTaskIn = parse_args(args)?;
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                let (current, blocked) = match self.backend.get_task(&ws, &a.id).await {
                    Ok(t) if t.entry_count > 0 => {
                        let e = ToolError::invalid(
                            "This task has time entries and cannot be deleted. Complete or archive it instead.",
                        );
                        (Some(t), Some(e))
                    }
                    Ok(t) => (Some(t), None),
                    Err(e) if e.kind == crate::error::ToolErrorKind::NotFound => (None, Some(e)),
                    Err(e) => return Err(e.into()),
                };
                let op = match (&current, &blocked) {
                    (Some(t), None) => {
                        let details = vec![OpDetail {
                            label: "Task".into(),
                            value: describe_task(t),
                        }];
                        self.pending(
                            spec,
                            &ws,
                            format!("Delete the task \"{}\"", clean(&t.title, 80)),
                            details,
                        )
                    }
                    _ => {
                        // Nothing can be deleted: see `Action::DeleteTask::blocked`.
                        probe(
                            self.pending(
                                spec,
                                &ws,
                                "Check a task for deletion (not deletable)".into(),
                                vec![],
                            ),
                            &[],
                        )
                    }
                };
                Ok(Prepared {
                    op,
                    ws,
                    action: Action::DeleteTask {
                        id: a.id,
                        expect_updated_at: current.map_or(0, |t| t.updated_at),
                        blocked,
                    },
                })
            }
            "summarize_time" => {
                let a: SummarizeIn = parse_args(args)?;
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                let (from_ms, to_ms) = parse_range(&a.from, &a.to, tz)?;
                Ok(Prepared {
                    op: self.pending(spec, &ws, read_summary(&ws), vec![]),
                    ws,
                    action: Action::Summarize(SummaryQuery {
                        from_ms,
                        to_ms,
                        group_by: a.group_by,
                        project_id: a.project_id,
                    }),
                })
            }
            "start_timer" => {
                let a: StartTimerIn = parse_args(args)?;
                *reads = lookup_reads(
                    true,
                    a.project_id.is_some(),
                    a.tag_ids.as_ref().is_some_and(|t| !t.is_empty()),
                    a.task_id.is_some(),
                );
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                let tag_ids = a.tag_ids.unwrap_or_default();
                let refs = self
                    .resolve_refs(
                        &ws,
                        Some(&a.activity_id),
                        a.project_id.as_deref(),
                        &tag_ids,
                        a.task_id.as_deref(),
                    )
                    .await?;
                let note = a.note.unwrap_or_default();
                let activity = refs.activity.clone().unwrap_or_default();
                let summary = format!(
                    "Start the timer on \"{}\"{}",
                    clean(&activity, 80),
                    refs.project
                        .as_ref()
                        .map(|p| format!(" in project \"{}\"", clean(p, 80)))
                        .unwrap_or_default()
                );
                let mut details = ref_details(&refs, &note);
                let running = self.backend.timer().await?;
                if let Some(e) = &running.entry {
                    details.insert(
                        0,
                        OpDetail {
                            label: "Stops running".into(),
                            value: describe_entry(e),
                        },
                    );
                }
                let expect_running = running.entry.as_ref().map(|e| e.id.clone());
                // The task of the timer is put in progress, and the task of a timer it stops is completed.
                let mut side = Vec::new();
                if a.task_id.is_some() || running.entry.as_ref().is_some_and(|e| e.task_id.is_some()) {
                    side.push(Perm::write(Resource::Tasks));
                }
                Ok(Prepared {
                    op: with_needs(
                        self.pending(spec, &ws, summary, details),
                        reads.iter().copied().chain(side),
                    ),
                    ws,
                    action: Action::StartTimer {
                        args: StartTimerArgs {
                            activity_id: a.activity_id,
                            project_id: a.project_id,
                            tag_ids,
                            note,
                            billable: a.billable,
                            task_id: a.task_id,
                        },
                        expect_running,
                    },
                })
            }
            "stop_timer" | "pause_timer" | "resume_timer" => {
                let _: NoArgs = parse_args(args)?;
                let timer = self.backend.timer().await?;
                let ws = match &timer.entry {
                    Some(e) => e.workspace.clone(),
                    None => self.backend.resolve_workspace(None).await?,
                };
                let verb = match spec.name {
                    "stop_timer" => "Stop",
                    "pause_timer" => "Pause",
                    _ => "Resume",
                };
                let (summary, details) = match &timer.entry {
                    Some(e) => {
                        let mut details = vec![OpDetail {
                            label: "Entry".into(),
                            value: describe_entry(e),
                        }];
                        // An MCP stop is the user's explicit stop: it completes the task of the timer.
                        if spec.name == "stop_timer" && e.task_id.is_some() {
                            details.push(OpDetail {
                                label: "Task".into(),
                                value: format!(
                                    "\"{}\" -> done",
                                    clean(e.task_title.as_deref().unwrap_or("(task)"), 80)
                                ),
                            });
                        }
                        (format!("{verb} the timer"), details)
                    }
                    None => (format!("{verb} the timer (no timer is active)"), vec![]),
                };
                let expect = timer.entry.as_ref().map(|e| e.id.clone());
                // Stopping completes the task of the timer.
                let side = (spec.name == "stop_timer"
                    && timer.entry.as_ref().is_some_and(|e| e.task_id.is_some()))
                .then(|| Perm::write(Resource::Tasks));
                let action = match spec.name {
                    "stop_timer" => Action::StopTimer { expect },
                    "pause_timer" => Action::PauseTimer { expect },
                    _ => Action::ResumeTimer { expect },
                };
                Ok(Prepared {
                    op: with_needs(self.pending(spec, &ws, summary, details), side),
                    ws,
                    action,
                })
            }
            "create_entry" => {
                let a: CreateEntryIn = parse_args(args)?;
                *reads = lookup_reads(
                    true,
                    a.project_id.is_some(),
                    a.tag_ids.as_ref().is_some_and(|t| !t.is_empty()),
                    a.task_id.is_some(),
                );
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                let start_ms = parse_instant(&a.start, tz)?;
                let end_ms = parse_instant(&a.end, tz)?;
                let now = self.backend.now_ms();
                check_bounds(start_ms, now)?;
                check_bounds(end_ms, now)?;
                check_span(start_ms, end_ms)?;
                let tag_ids = a.tag_ids.unwrap_or_default();
                let refs = self
                    .resolve_refs(
                        &ws,
                        Some(&a.activity_id),
                        a.project_id.as_deref(),
                        &tag_ids,
                        a.task_id.as_deref(),
                    )
                    .await?;
                let note = a.note.unwrap_or_default();
                let zone_name = tz.name();
                let summary = format!("Create an entry {}", span_text(start_ms, Some(end_ms), zone_name));
                let mut details = vec![OpDetail {
                    label: "Time".into(),
                    value: span_text(start_ms, Some(end_ms), zone_name),
                }];
                details.extend(ref_details(&refs, &note));
                Ok(Prepared {
                    op: with_needs(self.pending(spec, &ws, summary, details), reads.iter().copied()),
                    ws,
                    action: Action::CreateEntry(NewEntry {
                        activity_id: a.activity_id,
                        project_id: a.project_id,
                        start_ms,
                        end_ms,
                        note,
                        tag_ids,
                        billable: a.billable,
                        task_id: a.task_id,
                    }),
                })
            }
            "update_entry" => {
                let a: UpdateEntryIn = parse_args(args)?;
                *reads = lookup_reads(
                    a.activity_id.is_some(),
                    matches!(&a.project_id, Some(Some(_))),
                    a.tag_ids.as_ref().is_some_and(|t| !t.is_empty()),
                    matches!(&a.task_id, Some(Some(_))),
                );
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                // What the input alone decides is checked before anything is looked up, so the answer cannot
                // depend on the stored entry: an unknown id and an existing one look alike to a client that may
                // not read entries.
                let start_ms = a.start.as_deref().map(|s| parse_instant(s, tz)).transpose()?;
                let end_ms = a.end.as_deref().map(|s| parse_instant(s, tz)).transpose()?;
                let now = self.backend.now_ms();
                for ms in start_ms.iter().chain(end_ms.iter()) {
                    check_bounds(*ms, now)?;
                }
                if let (Some(start), Some(end)) = (start_ms, end_ms) {
                    check_span(start, end)?;
                }
                let current = self
                    .backend
                    .get_entry(&ws, &a.id)
                    .await
                    .map_err(|e| neutral_if_missing(e, &ws))?;
                if current.locked {
                    return Err(PrepareEnd::Neutral(
                        ToolError::invalid("This entry is locked and cannot be changed."),
                        ws.clone(),
                    ));
                }
                let merged_start = start_ms.unwrap_or(current.start_ms);
                let merged_end = end_ms.or(current.end_ms);
                if let Some(end) = merged_end {
                    // Depends on the stored times (one of start and end was not given): gated like a read.
                    check_span(merged_start, end).map_err(|e| PrepareEnd::Neutral(e, ws.clone()))?;
                }
                let tag_ids = a.tag_ids.clone();
                // An entry keeps a task it already has, even an archived one; a new one is validated.
                let new_task = a
                    .task_id
                    .as_ref()
                    .and_then(|t| t.as_deref())
                    .filter(|t| current.task_id.as_deref() != Some(*t));
                let refs = self
                    .resolve_refs(
                        &ws,
                        a.activity_id.as_deref(),
                        a.project_id.as_ref().and_then(|p| p.as_deref()),
                        tag_ids.as_deref().unwrap_or(&[]),
                        new_task,
                    )
                    .await?;
                let mut details = Vec::new();
                let zone_name = current.tz.as_str();
                if start_ms.is_some() || end_ms.is_some() {
                    details.push(OpDetail {
                        label: "Time".into(),
                        value: format!(
                            "{} -> {}",
                            span_text(current.start_ms, current.end_ms, zone_name),
                            span_text(merged_start, merged_end, zone_name)
                        ),
                    });
                }
                if a.activity_id.is_some() {
                    details.push(change_detail(
                        "Activity",
                        current.activity_name.as_deref(),
                        refs.activity.as_deref(),
                    ));
                }
                if let Some(p) = &a.project_id {
                    details.push(change_detail(
                        "Project",
                        current.project_name.as_deref(),
                        p.as_ref().and(refs.project.as_deref()),
                    ));
                }
                if tag_ids.is_some() {
                    details.push(change_detail(
                        "Tags",
                        Some(&current.tag_names.join(", ")),
                        Some(&refs.tags.join(", ")),
                    ));
                }
                if let Some(t) = &a.task_id {
                    let new = match t {
                        Some(id) if current.task_id.as_deref() == Some(id.as_str()) => {
                            current.task_title.as_deref()
                        }
                        Some(_) => refs.task.as_deref(),
                        None => None,
                    };
                    details.push(change_detail("Task", current.task_title.as_deref(), new));
                }
                if let Some(n) = &a.note {
                    details.push(change_detail("Note", Some(&current.note), Some(n)));
                }
                if let Some(b) = a.billable {
                    details.push(change_detail(
                        "Billable",
                        Some(yes_no(current.billable)),
                        Some(yes_no(b)),
                    ));
                }
                let summary = format!("Edit the entry {}", describe_entry(&current));
                let change = EntryChange {
                    activity_id: a.activity_id,
                    project_id: a.project_id,
                    start_ms,
                    end_ms,
                    note: a.note,
                    tag_ids: a.tag_ids,
                    billable: a.billable,
                    task_id: a.task_id,
                };
                Ok(Prepared {
                    op: with_needs(self.pending(spec, &ws, summary, details), reads.iter().copied()),
                    ws,
                    action: Action::UpdateEntry {
                        id: a.id,
                        change,
                        expect_updated_at: current.updated_at,
                    },
                })
            }
            "delete_entries" => {
                let a: DeleteEntriesIn = parse_args(args)?;
                if a.ids.is_empty() || a.ids.len() > MAX_DELETE_IDS {
                    return Err(ToolError::invalid(format!(
                        "Give between 1 and {MAX_DELETE_IDS} entry ids per call."
                    ))
                    .into());
                }
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                let mut ids = a.ids;
                let mut seen = std::collections::HashSet::new();
                ids.retain(|i| seen.insert(i.clone()));
                let mut found = Vec::new();
                let mut not_found = Vec::new();
                let mut locked = 0u32;
                let mut details = Vec::new();
                for id in ids {
                    match self.backend.get_entry(&ws, &id).await {
                        Ok(e) if e.locked => {
                            locked += 1;
                            details.push(OpDetail {
                                label: "Locked (skipped)".into(),
                                value: describe_entry(&e),
                            });
                        }
                        Ok(e) => {
                            details.push(OpDetail {
                                label: "Entry".into(),
                                value: describe_entry(&e),
                            });
                            found.push((e.id.clone(), e.updated_at));
                        }
                        Err(e) if e.kind == crate::error::ToolErrorKind::NotFound => {
                            not_found.push(id);
                        }
                        Err(e) => return Err(e.into()),
                    }
                }
                let op = if found.is_empty() {
                    // Nothing can be deleted. The call still passes the gate,
                    // as a read: a denied or revoked integration must not
                    // learn which ids exist.
                    probe(
                        self.pending(
                            spec,
                            &ws,
                            "Check entries for deletion (none deletable)".into(),
                            vec![],
                        ),
                        &[],
                    )
                } else {
                    let summary = format!(
                        "Delete {} {}",
                        found.len(),
                        if found.len() == 1 { "entry" } else { "entries" }
                    );
                    self.pending(spec, &ws, summary, details)
                };
                Ok(Prepared {
                    op,
                    ws,
                    action: Action::DeleteEntries {
                        found,
                        locked,
                        not_found,
                    },
                })
            }
            other => Err(ToolError::internal(format!("Tool {other} is not implemented.")).into()),
        }
    }

    /// Runs the prepared action. Returns the structured result and the ids of
    /// affected entries (for the audit log).
    async fn execute(
        &self,
        ws: &WorkspaceRef,
        action: Action,
        redact: Redact,
    ) -> Result<(Value, Vec<String>), ToolError> {
        let now = self.backend.now_ms();
        match action {
            Action::Fail(e) => Err(e),
            Action::GetContext => {
                let c = self.backend.context().await?;
                let tz = time::parse_tz(&c.time_zone);
                let out = ContextOut {
                    now: format_in_zone(now, tz.name()),
                    time_zone: c.time_zone,
                    week_start: c.week_start,
                    locale: c.locale,
                    active_workspace: c.active_workspace,
                    workspaces: c.workspaces,
                    timer: redact
                        .shows(Resource::Timer)
                        .then(|| redact.timer(&c.timer, None, now)),
                };
                Ok((to_value(&out), vec![]))
            }
            Action::ListProjects(q) => {
                self.require_org_read(ws, CatalogueRes::Project).await?;
                let projects = self.backend.list_projects(ws, q).await?;
                Ok((
                    to_value(&ProjectsOut {
                        projects,
                        workspace: ws.clone(),
                    }),
                    vec![],
                ))
            }
            Action::ListActivities(q) => {
                let activities = self.backend.list_activities(ws, q).await?;
                Ok((
                    to_value(&ActivitiesOut {
                        activities,
                        workspace: ws.clone(),
                    }),
                    vec![],
                ))
            }
            Action::ListTags => {
                let tags = self.backend.list_tags(ws).await?;
                Ok((
                    to_value(&TagsOut {
                        tags,
                        workspace: ws.clone(),
                    }),
                    vec![],
                ))
            }
            Action::ListCostCenters { include_inactive } => {
                self.require_org_read(ws, CatalogueRes::CostCenter).await?;
                let cost_centers = self.backend.list_cost_centers(ws, include_inactive).await?;
                Ok((
                    to_value(&CostCentersOut {
                        cost_centers,
                        workspace: ws.clone(),
                    }),
                    vec![],
                ))
            }
            Action::Catalogue(op) => self.execute_catalogue(ws, op).await,
            Action::ListEntries {
                q,
                limit,
                after,
                query_hash,
            } => {
                let mut all = self.backend.list_entries(ws, q).await?;
                all.sort_by(|a, b| (b.start_ms, &b.id).cmp(&(a.start_ms, &a.id)));
                if let Some(c) = &after {
                    all.retain(|e| (e.start_ms, e.id.as_str()) < (c.s, c.i.as_str()));
                }
                let more = all.len() > limit;
                all.truncate(limit);
                let next_cursor = if more {
                    all.last().map(|e| cursor::encode(e.start_ms, &e.id, &query_hash))
                } else {
                    None
                };
                let entries = all.iter().map(|e| redact.entry(e, now)).collect();
                let out = EntriesOut {
                    entries,
                    next_cursor,
                    workspace: ws.clone(),
                };
                Ok((to_value(&out), vec![]))
            }
            Action::GetEntry(id) => {
                let e = self.backend.get_entry(ws, &id).await?;
                Ok((to_value(&redact.entry(&e, now)), vec![]))
            }
            Action::ListTasks {
                q,
                limit,
                after,
                query_hash,
            } => {
                let mut all = self.backend.list_tasks(ws, q).await?;
                all.sort_by(|a, b| (b.created_ms, &b.id).cmp(&(a.created_ms, &a.id)));
                if let Some(c) = &after {
                    all.retain(|t| (t.created_ms, t.id.as_str()) < (c.s, c.i.as_str()));
                }
                let more = all.len() > limit;
                all.truncate(limit);
                let next_cursor = if more {
                    all.last()
                        .map(|t| cursor::encode(t.created_ms, &t.id, &query_hash))
                } else {
                    None
                };
                let tz = self.zone();
                let out = TasksOut {
                    tasks: all.iter().map(|t| redact.task(t, tz.name())).collect(),
                    next_cursor,
                    workspace: ws.clone(),
                };
                Ok((to_value(&out), vec![]))
            }
            Action::GetTask(id) => {
                let t = self.backend.get_task(ws, &id).await?;
                Ok((to_value(&redact.task(&t, self.zone().name())), vec![]))
            }
            Action::CreateTask(t) => {
                let created = self.backend.create_task(ws, t).await?;
                let ids = vec![created.id.clone()];
                Ok((to_value(&redact.task(&created, self.zone().name())), ids))
            }
            Action::UpdateTask {
                id,
                change,
                expect_updated_at,
            } => {
                // Re-check right before writing; the backend checks again, atomically.
                let current = self.backend.get_task(ws, &id).await?;
                if current.updated_at != expect_updated_at {
                    return Err(task_changed_error());
                }
                let updated = self
                    .backend
                    .update_task(ws, &id, change, expect_updated_at)
                    .await?;
                Ok((to_value(&redact.task(&updated, self.zone().name())), vec![id]))
            }
            Action::DeleteTask {
                id,
                expect_updated_at,
                blocked,
            } => {
                if let Some(e) = blocked {
                    return Err(e);
                }
                self.backend.delete_task(ws, &id, expect_updated_at).await?;
                let out = DeleteTaskOut {
                    deleted: true,
                    id: id.clone(),
                    workspace: ws.clone(),
                };
                Ok((to_value(&out), vec![id]))
            }
            Action::Summarize(q) => {
                let q_group = q.group_by;
                let d = self.backend.summarize(ws, q).await?;
                let out = SummaryOut {
                    total_minutes: d.total_minutes,
                    billable_minutes: d.billable_minutes,
                    groups: d
                        .groups
                        .into_iter()
                        .map(|g| SummaryGroup {
                            label: redact.summary_label(q_group, &g.key, g.label),
                            key: g.key,
                            minutes: g.minutes,
                            billable_minutes: g.billable_minutes,
                        })
                        .collect(),
                    workspace: ws.clone(),
                };
                Ok((to_value(&out), vec![]))
            }
            Action::GetTimer => {
                let t = self.backend.timer().await?;
                Ok((to_value(&redact.timer(&t, None, now)), vec![]))
            }
            Action::StartTimer { args, expect_running } => {
                let t = self
                    .backend
                    .start_timer(ws, args, expect_running.as_deref())
                    .await?;
                let ids = t.entry.iter().map(|e| e.id.clone()).collect();
                Ok((to_value(&redact.timer(&t, None, now)), ids))
            }
            Action::StopTimer { expect } => {
                let stopped = self.backend.stop_timer(ws, expect.as_deref()).await?;
                let idle = TimerView {
                    status: TimerStatus::Idle,
                    entry: None,
                    paused_since_ms: None,
                };
                let ids = stopped.iter().map(|e| e.id.clone()).collect();
                Ok((to_value(&redact.timer(&idle, stopped.as_ref(), now)), ids))
            }
            Action::PauseTimer { expect } => {
                let t = self.backend.pause_timer(ws, expect.as_deref()).await?;
                let ids = t.entry.iter().map(|e| e.id.clone()).collect();
                Ok((to_value(&redact.timer(&t, None, now)), ids))
            }
            Action::ResumeTimer { expect } => {
                let t = self.backend.resume_timer(ws, expect.as_deref()).await?;
                let ids = t.entry.iter().map(|e| e.id.clone()).collect();
                Ok((to_value(&redact.timer(&t, None, now)), ids))
            }
            Action::CreateEntry(e) => {
                let created = self.backend.create_entry(ws, e).await?;
                let ids = vec![created.id.clone()];
                Ok((to_value(&redact.entry(&created, now)), ids))
            }
            Action::UpdateEntry {
                id,
                change,
                expect_updated_at,
            } => {
                // Re-check right before writing; the backend checks again.
                let current = self.backend.get_entry(ws, &id).await?;
                if current.updated_at != expect_updated_at {
                    return Err(changed_error());
                }
                let updated = self
                    .backend
                    .update_entry(ws, &id, change, expect_updated_at)
                    .await?;
                Ok((to_value(&redact.entry(&updated, now)), vec![id]))
            }
            Action::DeleteEntries {
                found,
                locked,
                not_found,
            } => {
                let (deleted, skipped_backend) = if found.is_empty() {
                    (0, 0)
                } else {
                    // Atomic check + delete in the backend.
                    let r = self.backend.delete_entries(ws, &found).await?;
                    (r.deleted, r.skipped_locked)
                };
                let out = DeleteEntriesOut {
                    deleted,
                    skipped_locked: locked + skipped_backend,
                    not_found,
                    workspace: ws.clone(),
                };
                Ok((to_value(&out), found.into_iter().map(|(id, _)| id).collect()))
            }
        }
    }
}

enum PrepareEnd {
    Error(ToolError),
    /// A reference (id) the call names is unknown, archived or locked. It must not be answered before the gate:
    /// the call passes it as a neutral read (see `Action::Fail`), so an integration that may not read learns
    /// nothing about which ids exist, and the attempt is audited.
    Neutral(ToolError, WorkspaceRef),
}

impl From<ToolError> for PrepareEnd {
    fn from(e: ToolError) -> Self {
        PrepareEnd::Error(e)
    }
}

/// `NotFound` of a lookup by id becomes a neutral (gated) failure, other errors stay as they are.
fn neutral_if_missing(e: ToolError, ws: &WorkspaceRef) -> PrepareEnd {
    if e.kind == crate::error::ToolErrorKind::NotFound {
        PrepareEnd::Neutral(e, ws.clone())
    } else {
        PrepareEnd::Error(e)
    }
}

fn changed_error() -> ToolError {
    ToolError::conflict("The entry changed since it was shown for approval; nothing was changed.")
}

fn task_changed_error() -> ToolError {
    ToolError::conflict("The task changed since it was shown for approval; nothing was changed.")
}

fn parse_args<T: DeserializeOwned + Validate>(args: Option<JsonObject>) -> Result<T, ToolError> {
    let v: T = serde_json::from_value(Value::Object(args.unwrap_or_default()))
        .map_err(|e| ToolError::invalid(format!("Invalid arguments: {e}")))?;
    v.validate()?;
    Ok(v)
}

fn to_value<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).expect("tool output serializes")
}

fn error_result(e: &ToolError) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(e.message.clone())])
}

/// The output of `work`, or `None` if `cancelled` completes first (`work` is dropped then). `work` wins a tie.
async fn first<T>(work: impl Future<Output = T>, cancelled: impl Future<Output = ()>) -> Option<T> {
    let mut work = std::pin::pin!(work);
    let mut cancelled = std::pin::pin!(cancelled);
    std::future::poll_fn(|cx| {
        if let Poll::Ready(v) = work.as_mut().poll(cx) {
            return Poll::Ready(Some(v));
        }
        if cancelled.as_mut().poll(cx).is_ready() {
            return Poll::Ready(None);
        }
        Poll::Pending
    })
    .await
}

pub fn deny_message(reason: DenyReason) -> String {
    match reason {
        // The same text for every resource and action: a call that fails an existence check is gated as a read,
        // and a denied client must not tell it from one that got as far as its write or delete, nor learn which
        // of the things the call needs was refused.
        DenyReason::Policy => "Zeima's settings do not allow this integration to do this.".into(),
        DenyReason::User => "The user declined this action in Zeima.".into(),
        DenyReason::Timeout => {
            "The user did not answer the approval request in Zeima within 2 minutes.".into()
        }
        DenyReason::TooManyPending => {
            "Too many approval requests are already waiting in Zeima. Nothing was changed.".into()
        }
        DenyReason::IntegrationRevoked => {
            "This integration was removed in Zeima. Nothing was changed.".into()
        }
    }
}

/// Plain text for prompts and logs. Newlines/tabs become spaces; control
/// (Cc), format (Cf: bidi, zero-width, TAG block, BOM), line/paragraph
/// separator, private-use, surrogate and unassigned code points are removed.
/// Only kept characters count toward `max_chars`; truncation appends `…`.
pub fn clean(s: &str, max_chars: usize) -> String {
    let kept: Vec<char> = s
        .chars()
        .map(|c| if c == '\n' || c == '\t' { ' ' } else { c })
        .filter(|&c| {
            !matches!(
                get_general_category(c),
                GeneralCategory::Control
                    | GeneralCategory::Format
                    | GeneralCategory::LineSeparator
                    | GeneralCategory::ParagraphSeparator
                    | GeneralCategory::PrivateUse
                    | GeneralCategory::Surrogate
                    | GeneralCategory::Unassigned
            )
        })
        .collect();
    if kept.len() > max_chars {
        let mut out: String = kept[..max_chars].iter().collect();
        out.push('…');
        out
    } else {
        kept.into_iter().collect()
    }
}

fn yes_no(b: bool) -> &'static str {
    if b {
        "yes"
    } else {
        "no"
    }
}

fn local_text(ms: i64, tz_name: &str) -> String {
    let tz = time::parse_tz(tz_name);
    Utc.timestamp_millis_opt(ms)
        .single()
        .map(|d| d.with_timezone(&tz).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

fn span_text(start_ms: i64, end_ms: Option<i64>, tz_name: &str) -> String {
    let start = local_text(start_ms, tz_name);
    match end_ms {
        Some(end) => {
            let end_t = local_text(end, tz_name);
            let end_part = match (end_t.get(..10), start.get(..10), end_t.get(11..)) {
                (Some(a), Some(b), Some(rest)) if a == b => rest.to_string(),
                _ => end_t,
            };
            format!("{start}-{end_part} ({} min)", (end - start_ms) / 60_000)
        }
        None => format!("{start}-running"),
    }
}

fn describe_entry(e: &EntryView) -> String {
    let mut s = span_text(e.start_ms, e.end_ms, &e.tz);
    if let Some(p) = &e.project_name {
        s.push_str(&format!(", {}", clean(p, 80)));
    }
    if let Some(a) = &e.activity_name {
        s.push_str(&format!(", {}", clean(a, 80)));
    }
    if !e.note.is_empty() {
        s.push_str(&format!(": {}", clean(&e.note, NOTE_MAX_CHARS)));
    }
    s
}

fn describe_task(t: &TaskView) -> String {
    let mut s = format!("{} ({})", clean(&t.title, 80), t.status.as_str());
    if let Some(p) = &t.project_name {
        s.push_str(&format!(", {}", clean(p, 80)));
    }
    s
}

fn ref_details(refs: &Refs, note: &str) -> Vec<OpDetail> {
    let mut d = Vec::new();
    if let Some(t) = &refs.task {
        d.push(OpDetail {
            label: "Task".into(),
            value: clean(t, 80),
        });
    }
    if let Some(a) = &refs.activity {
        d.push(OpDetail {
            label: "Activity".into(),
            value: clean(a, 80),
        });
    }
    if let Some(p) = &refs.project {
        d.push(OpDetail {
            label: "Project".into(),
            value: clean(p, 80),
        });
    }
    if !refs.tags.is_empty() {
        d.push(OpDetail {
            label: "Tags".into(),
            value: clean(&refs.tags.join(", "), 200),
        });
    }
    if !note.is_empty() {
        d.push(OpDetail {
            label: "Note".into(),
            value: clean(note, MAX_NOTE_CHARS),
        });
    }
    d
}

fn change_detail(label: &str, old: Option<&str>, new: Option<&str>) -> OpDetail {
    let show = |v: Option<&str>| match v {
        Some(s) if !s.is_empty() => clean(s, MAX_NOTE_CHARS),
        _ => "(none)".to_string(),
    };
    OpDetail {
        label: label.into(),
        value: format!("{} -> {}", show(old), show(new)),
    }
}

/// Which resources' names may appear in a result: what the gate returned in `GateOutcome::Proceed::visible`.
/// Names of the others are dropped and only ids stay (they are opaque and let the client round-trip an update).
/// The timer's entry is shown only with time entries visible.
#[derive(Clone, Copy, Debug)]
pub struct Redact(pub ResourceSet);

impl Redact {
    /// Everything shown (tests, and callers that already know the person may see it).
    pub const ALL: Redact = Redact(ResourceSet::ALL);

    pub fn shows(self, r: Resource) -> bool {
        self.0.contains(r)
    }

    pub fn entry(self, e: &EntryView, now_ms: i64) -> EntryOut {
        EntryOut {
            id: e.id.clone(),
            start: format_in_zone(e.start_ms, &e.tz),
            end: e.end_ms.map(|ms| format_in_zone(ms, &e.tz)),
            duration_minutes: duration_minutes(e.start_ms, e.end_ms, now_ms),
            running: e.end_ms.is_none(),
            activity_id: e.activity_id.clone(),
            activity_name: e
                .activity_name
                .clone()
                .filter(|_| self.shows(Resource::Activities)),
            project_id: e.project_id.clone(),
            project_name: e.project_name.clone().filter(|_| self.shows(Resource::Projects)),
            tag_ids: e.tag_ids.clone(),
            tag_names: if self.shows(Resource::Tags) {
                e.tag_names.clone()
            } else {
                vec![]
            },
            task_id: e.task_id.clone(),
            task_title: e.task_title.clone().filter(|_| self.shows(Resource::Tasks)),
            note: e.note.clone(),
            billable: e.billable,
            locked: e.locked,
            source: e.source.clone(),
            workspace: e.workspace.clone(),
        }
    }

    pub fn task(self, t: &TaskView, tz_name: &str) -> TaskOut {
        TaskOut {
            id: t.id.clone(),
            title: t.title.clone(),
            notes: t.notes.clone(),
            project_id: t.project_id.clone(),
            project_name: t.project_name.clone().filter(|_| self.shows(Resource::Projects)),
            status: t.status,
            archived: t.archived,
            created: format_in_zone(t.created_ms, tz_name),
            completed: t.completed_ms.map(|ms| format_in_zone(ms, tz_name)),
            tracked_minutes: t.tracked_minutes,
            entry_count: t.entry_count,
            workspace: t.workspace.clone(),
        }
    }

    pub fn timer(self, t: &TimerView, stopped: Option<&EntryView>, now_ms: i64) -> TimerOut {
        let entries = self.shows(Resource::TimeEntries);
        TimerOut {
            status: t.status,
            entry: t
                .entry
                .as_ref()
                .filter(|_| entries)
                .map(|e| self.entry(e, now_ms)),
            paused_since: t.paused_since_ms.map(|ms| {
                let tz = t.entry.as_ref().map(|e| e.tz.as_str()).unwrap_or("UTC");
                format_in_zone(ms, tz)
            }),
            stopped_entry: stopped.filter(|_| entries).map(|e| self.entry(e, now_ms)),
            workspace: t.entry.as_ref().or(stopped).map(|e| e.workspace.clone()),
        }
    }

    /// The label of a summary group: the name, or the id (`key`) when the grouped resource may not be shown.
    pub fn summary_label(self, group_by: GroupBy, key: &str, label: String) -> String {
        let resource = match group_by {
            GroupBy::Project => Resource::Projects,
            GroupBy::Activity => Resource::Activities,
            GroupBy::Tag => Resource::Tags,
            GroupBy::Day => return label,
        };
        if key == "none" || self.shows(resource) {
            label
        } else {
            key.to_string()
        }
    }
}

/// The reads of the resources whose ids a call names (looked up by `prepare`). Computed from the input alone,
/// before anything is looked up, so a neutral probe carries them whatever happens next.
fn lookup_reads(activity: bool, project: bool, tags: bool, task: bool) -> Vec<Perm> {
    [
        (activity, Resource::Activities),
        (project, Resource::Projects),
        (tags, Resource::Tags),
        (task, Resource::Tasks),
    ]
    .into_iter()
    .filter(|(named, _)| *named)
    .map(|(_, r)| Perm::read(r))
    .collect()
}

/// Adds needs (reads of named ids, writes of side effects); duplicates and the primary are not repeated.
fn with_needs(mut op: PendingOp, extra: impl IntoIterator<Item = Perm>) -> PendingOp {
    for p in extra {
        if p != op.primary && !op.also.contains(&p) {
            op.also.push(p);
        }
    }
    op
}

/// A neutral probe: the call fails (unknown, locked, archived or blocked), so it is gated as a read of the tool's
/// resource and of the resources its input names, nothing more. A client that may read all of those learns only
/// what it could list anyway; one that may not is denied the same way whether or not the id exists.
fn probe(mut op: PendingOp, reads: &[Perm]) -> PendingOp {
    op.primary = Perm::read(op.primary.resource);
    op.also.clear();
    with_needs(op, reads.iter().copied())
}

fn to_rmcp_tool(spec: &ToolSpec) -> Tool {
    let a = spec.annotations;
    let mut annotations = ToolAnnotations::with_title(spec.title)
        .read_only(a.read_only)
        .open_world(false);
    if !a.read_only {
        annotations = annotations.destructive(a.destructive).idempotent(a.idempotent);
    } else {
        annotations = annotations.idempotent(true);
    }
    Tool::new(spec.name, spec.description, (spec.input_schema)())
        .with_title(spec.title)
        .with_raw_output_schema(Arc::new((spec.output_schema)()))
        .annotate(annotations)
}

impl<B: Backend, G: Gate> ServerHandler for ZeimaServer<B, G> {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("zeima", env!("CARGO_PKG_VERSION")).with_title("Zeima"))
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        Ok(ListToolsResult::with_all_items(
            tools::registry().iter().map(to_rmcp_tool).collect(),
        ))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        self.handle_call(&request.name, request.arguments)
            .await
            .map(Into::into)
    }
}
