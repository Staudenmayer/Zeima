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
use crate::category::Category;
use crate::cursor;
use crate::error::ToolError;
use crate::gate::{AuditOutcome, DenyReason, Gate, GateOutcome, OpDetail, PendingOp};
use crate::time::{
    self, check_bounds, check_span, duration_minutes, format_in_zone, parse_instant, parse_range,
};
use crate::tools::{self, ToolSpec};
use crate::types::*;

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
    ListEntries {
        q: EntryQuery,
        limit: usize,
        after: Option<cursor::Cursor>,
        query_hash: String,
    },
    GetEntry(String),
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
        };
        let Prepared { op, ws, action } = prepared;

        // 4. Gate.
        let asked = match first(self.gate.check(&op), cancelled).await {
            None => {
                self.gate.record(&op, AuditOutcome::Cancelled, &[]).await;
                return Ok(error_result(&ToolError::internal(
                    "The request was cancelled. Nothing was changed.",
                )));
            }
            Some(GateOutcome::Proceed { asked }) => asked,
            Some(GateOutcome::Denied { reason }) => {
                // 5. Denied: tool-level error, no args echoed, backend untouched.
                self.gate
                    .record(&op, AuditOutcome::from_denied(reason), &[])
                    .await;
                return Ok(CallToolResult::error(vec![ContentBlock::text(deny_message(
                    reason,
                    op.category,
                ))]));
            }
        };

        // 6-7. Execute exactly the prepared op, then audit.
        match self.execute(&ws, action).await {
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
        PendingOp {
            integration_id: self.ctx.integration_id.clone(),
            tool: spec.name,
            category: spec.category,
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
    ) -> Result<Refs, ToolError> {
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
                ToolError::invalid(format!("Unknown activityId \"{id}\". Use list_activities."))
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
                ToolError::invalid(format!("Unknown projectId \"{id}\". Use list_projects."))
            })?;
            refs.project = Some(p.name.clone());
        }
        if !tag_ids.is_empty() {
            let all = self.backend.list_tags(ws).await?;
            for id in tag_ids {
                let t = all
                    .iter()
                    .find(|t| &t.id == id)
                    .ok_or_else(|| ToolError::invalid(format!("Unknown tagId \"{id}\". Use list_tags.")))?;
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
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                let tag_ids = a.tag_ids.unwrap_or_default();
                let refs = self
                    .resolve_refs(&ws, Some(&a.activity_id), a.project_id.as_deref(), &tag_ids)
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
                Ok(Prepared {
                    op: self.pending(spec, &ws, summary, details),
                    ws,
                    action: Action::StartTimer {
                        args: StartTimerArgs {
                            activity_id: a.activity_id,
                            project_id: a.project_id,
                            tag_ids,
                            note,
                            billable: a.billable,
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
                    Some(e) => (
                        format!("{verb} the timer"),
                        vec![OpDetail {
                            label: "Entry".into(),
                            value: describe_entry(e),
                        }],
                    ),
                    None => (format!("{verb} the timer (no timer is active)"), vec![]),
                };
                let expect = timer.entry.as_ref().map(|e| e.id.clone());
                let action = match spec.name {
                    "stop_timer" => Action::StopTimer { expect },
                    "pause_timer" => Action::PauseTimer { expect },
                    _ => Action::ResumeTimer { expect },
                };
                Ok(Prepared {
                    op: self.pending(spec, &ws, summary, details),
                    ws,
                    action,
                })
            }
            "create_entry" => {
                let a: CreateEntryIn = parse_args(args)?;
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                let start_ms = parse_instant(&a.start, tz)?;
                let end_ms = parse_instant(&a.end, tz)?;
                let now = self.backend.now_ms();
                check_bounds(start_ms, now)?;
                check_bounds(end_ms, now)?;
                check_span(start_ms, end_ms)?;
                let tag_ids = a.tag_ids.unwrap_or_default();
                let refs = self
                    .resolve_refs(&ws, Some(&a.activity_id), a.project_id.as_deref(), &tag_ids)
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
                    op: self.pending(spec, &ws, summary, details),
                    ws,
                    action: Action::CreateEntry(NewEntry {
                        activity_id: a.activity_id,
                        project_id: a.project_id,
                        start_ms,
                        end_ms,
                        note,
                        tag_ids,
                        billable: a.billable,
                    }),
                })
            }
            "update_entry" => {
                let a: UpdateEntryIn = parse_args(args)?;
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                let current = self.backend.get_entry(&ws, &a.id).await?;
                if current.locked {
                    return Err(ToolError::invalid("This entry is locked and cannot be changed.").into());
                }
                let start_ms = a.start.as_deref().map(|s| parse_instant(s, tz)).transpose()?;
                let end_ms = a.end.as_deref().map(|s| parse_instant(s, tz)).transpose()?;
                let now = self.backend.now_ms();
                for ms in start_ms.iter().chain(end_ms.iter()) {
                    check_bounds(*ms, now)?;
                }
                let merged_start = start_ms.unwrap_or(current.start_ms);
                let merged_end = end_ms.or(current.end_ms);
                if let Some(end) = merged_end {
                    check_span(merged_start, end)?;
                }
                let tag_ids = a.tag_ids.clone();
                let refs = self
                    .resolve_refs(
                        &ws,
                        a.activity_id.as_deref(),
                        a.project_id.as_ref().and_then(|p| p.as_deref()),
                        tag_ids.as_deref().unwrap_or(&[]),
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
                };
                Ok(Prepared {
                    op: self.pending(spec, &ws, summary, details),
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
                let mut op;
                if found.is_empty() {
                    // Nothing can be deleted. The call still passes the gate,
                    // as a read: a denied or revoked integration must not
                    // learn which ids exist.
                    op = self.pending(
                        spec,
                        &ws,
                        "Check entries for deletion (none deletable)".into(),
                        vec![],
                    );
                    op.category = Category::Read;
                } else {
                    let summary = format!(
                        "Delete {} {}",
                        found.len(),
                        if found.len() == 1 { "entry" } else { "entries" }
                    );
                    op = self.pending(spec, &ws, summary, details);
                }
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
    async fn execute(&self, ws: &WorkspaceRef, action: Action) -> Result<(Value, Vec<String>), ToolError> {
        let now = self.backend.now_ms();
        match action {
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
                    timer: timer_out(&c.timer, None, now),
                };
                Ok((to_value(&out), vec![]))
            }
            Action::ListProjects(q) => {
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
                let entries = all.iter().map(|e| entry_out(e, now)).collect();
                let out = EntriesOut {
                    entries,
                    next_cursor,
                    workspace: ws.clone(),
                };
                Ok((to_value(&out), vec![]))
            }
            Action::GetEntry(id) => {
                let e = self.backend.get_entry(ws, &id).await?;
                Ok((to_value(&entry_out(&e, now)), vec![]))
            }
            Action::Summarize(q) => {
                let d = self.backend.summarize(ws, q).await?;
                let out = SummaryOut {
                    total_minutes: d.total_minutes,
                    billable_minutes: d.billable_minutes,
                    groups: d
                        .groups
                        .into_iter()
                        .map(|g| SummaryGroup {
                            key: g.key,
                            label: g.label,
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
                Ok((to_value(&timer_out(&t, None, now)), vec![]))
            }
            Action::StartTimer { args, expect_running } => {
                let t = self
                    .backend
                    .start_timer(ws, args, expect_running.as_deref())
                    .await?;
                let ids = t.entry.iter().map(|e| e.id.clone()).collect();
                Ok((to_value(&timer_out(&t, None, now)), ids))
            }
            Action::StopTimer { expect } => {
                let stopped = self.backend.stop_timer(ws, expect.as_deref()).await?;
                let idle = TimerView {
                    status: TimerStatus::Idle,
                    entry: None,
                    paused_since_ms: None,
                };
                let ids = stopped.iter().map(|e| e.id.clone()).collect();
                Ok((to_value(&timer_out(&idle, stopped.as_ref(), now)), ids))
            }
            Action::PauseTimer { expect } => {
                let t = self.backend.pause_timer(ws, expect.as_deref()).await?;
                let ids = t.entry.iter().map(|e| e.id.clone()).collect();
                Ok((to_value(&timer_out(&t, None, now)), ids))
            }
            Action::ResumeTimer { expect } => {
                let t = self.backend.resume_timer(ws, expect.as_deref()).await?;
                let ids = t.entry.iter().map(|e| e.id.clone()).collect();
                Ok((to_value(&timer_out(&t, None, now)), ids))
            }
            Action::CreateEntry(e) => {
                let created = self.backend.create_entry(ws, e).await?;
                let ids = vec![created.id.clone()];
                Ok((to_value(&entry_out(&created, now)), ids))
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
                Ok((to_value(&entry_out(&updated, now)), vec![id]))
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
}

impl From<ToolError> for PrepareEnd {
    fn from(e: ToolError) -> Self {
        PrepareEnd::Error(e)
    }
}

fn changed_error() -> ToolError {
    ToolError::conflict("The entry changed since it was shown for approval; nothing was changed.")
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

pub fn deny_message(reason: DenyReason, category: Category) -> String {
    match reason {
        DenyReason::Policy => format!(
            "Zeima's settings do not allow this integration to {} data.",
            category.as_str()
        ),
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

fn ref_details(refs: &Refs, note: &str) -> Vec<OpDetail> {
    let mut d = Vec::new();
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

pub fn entry_out(e: &EntryView, now_ms: i64) -> EntryOut {
    EntryOut {
        id: e.id.clone(),
        start: format_in_zone(e.start_ms, &e.tz),
        end: e.end_ms.map(|ms| format_in_zone(ms, &e.tz)),
        duration_minutes: duration_minutes(e.start_ms, e.end_ms, now_ms),
        running: e.end_ms.is_none(),
        activity_id: e.activity_id.clone(),
        activity_name: e.activity_name.clone(),
        project_id: e.project_id.clone(),
        project_name: e.project_name.clone(),
        tag_ids: e.tag_ids.clone(),
        tag_names: e.tag_names.clone(),
        note: e.note.clone(),
        billable: e.billable,
        locked: e.locked,
        source: e.source.clone(),
        workspace: e.workspace.clone(),
    }
}

fn timer_out(t: &TimerView, stopped: Option<&EntryView>, now_ms: i64) -> TimerOut {
    TimerOut {
        status: t.status,
        entry: t.entry.as_ref().map(|e| entry_out(e, now_ms)),
        paused_since: t.paused_since_ms.map(|ms| {
            let tz = t.entry.as_ref().map(|e| e.tz.as_str()).unwrap_or("UTC");
            format_in_zone(ms, tz)
        }),
        stopped_entry: stopped.map(|e| entry_out(e, now_ms)),
        workspace: t.entry.as_ref().or(stopped).map(|e| e.workspace.clone()),
    }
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
