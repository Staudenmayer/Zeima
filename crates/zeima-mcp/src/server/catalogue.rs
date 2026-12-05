//! The catalogue tools (projects, activities, tags, cost centers): preparation, the approval text and the
//! execution. docs/mcp-design.md §13.5.
//!
//! Everything that depends on stored data (unknown ids, blocked deletes, the organization role) ends in
//! `PrepareEnd::Neutral`, so the call is gated as a read and a client that may not read learns nothing.

use serde_json::Value;

use super::{change_detail, clean, parse_args, to_value, yes_no, Action, PrepareEnd, Prepared, ZeimaServer};
use crate::backend::Backend;
use crate::category::{Perm, Resource};
use crate::error::{ToolError, ToolErrorKind};
use crate::gate::{Gate, OpDetail};
use crate::tools::ToolSpec;
use crate::types::*;
use serde_json::Map;

/// The text of a refusal by the organization's roles, the same whatever was attempted.
pub const ORG_REFUSED: &str = "Your role in this organization does not allow this change.";
const ORG_READ_REFUSED: &str = "Your role in this organization does not allow this.";

pub(super) fn is_catalogue_tool(name: &str) -> bool {
    matches!(
        name,
        "create_project"
            | "update_project"
            | "delete_project"
            | "create_activity"
            | "update_activity"
            | "delete_activity"
            | "create_tag"
            | "update_tag"
            | "delete_tag"
            | "create_cost_center"
            | "update_cost_center"
            | "delete_cost_center"
    )
}

/// What a prepared catalogue call runs. Update and delete carry the `updated_at` the user approved.
pub(super) enum CatalogueOp {
    CreateProject(NewProject),
    UpdateProject {
        id: String,
        change: ProjectChange,
        expect: i64,
    },
    DeleteProject {
        id: String,
        expect: i64,
        /// The number of project tags the person was shown; the write fails if it differs.
        tags: u32,
    },
    CreateActivity(NewActivity),
    UpdateActivity {
        id: String,
        change: ActivityChange,
        expect: i64,
    },
    DeleteActivity {
        id: String,
        expect: i64,
    },
    CreateTag(NewTag),
    UpdateTag {
        id: String,
        change: TagChange,
        expect: i64,
    },
    DeleteTag {
        id: String,
        expect: i64,
    },
    CreateCostCenter(NewCostCenter),
    UpdateCostCenter {
        id: String,
        change: CostCenterChange,
        expect: i64,
    },
    DeleteCostCenter {
        id: String,
        expect: i64,
    },
}

fn reads_of(named: &[(bool, Resource)]) -> Vec<Perm> {
    named
        .iter()
        .filter(|(n, _)| *n)
        .map(|(_, r)| Perm::read(*r))
        .collect()
}

fn unknown(what: &str, id: &str, ws: &WorkspaceRef) -> PrepareEnd {
    PrepareEnd::Neutral(
        ToolError::invalid(format!("Unknown {what} \"{id}\".")),
        ws.clone(),
    )
}

fn detail(label: &str, value: impl AsRef<str>) -> OpDetail {
    OpDetail {
        label: label.into(),
        value: clean(value.as_ref(), 200),
    }
}

fn date_text(d: Option<chrono::NaiveDate>) -> Option<String> {
    d.map(|d| d.format("%Y-%m-%d").to_string())
}

impl<B: Backend, G: Gate> ZeimaServer<B, G> {
    /// The organization role must allow `need`; otherwise a neutral failure with a fixed text.
    async fn org_gate(&self, ws: &WorkspaceRef, need: OrgNeed) -> Result<(), PrepareEnd> {
        match self.backend.org_allows(ws, need).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(PrepareEnd::Neutral(ToolError::invalid(ORG_REFUSED), ws.clone())),
            Err(e) => Err(PrepareEnd::Neutral(e, ws.clone())),
        }
    }

    /// Reading the catalogue of an organization's workspace needs the matching right (after the gate).
    pub(super) async fn require_org_read(
        &self,
        ws: &WorkspaceRef,
        what: CatalogueRes,
    ) -> Result<(), ToolError> {
        match self.backend.org_allows(ws, OrgNeed::Read(what)).await? {
            true => Ok(()),
            false => Err(ToolError::invalid(ORG_READ_REFUSED)),
        }
    }

    async fn project_name(&self, ws: &WorkspaceRef, id: &str) -> Result<String, PrepareEnd> {
        match self.backend.get_project(ws, id).await {
            Ok(p) => Ok(p.name),
            Err(e) if e.kind == ToolErrorKind::NotFound => Err(unknown("project id", id, ws)),
            Err(e) => Err(e.into()),
        }
    }

    async fn cost_center_name(&self, ws: &WorkspaceRef, id: &str) -> Result<String, PrepareEnd> {
        match self.backend.get_cost_center(ws, id).await {
            Ok(c) => Ok(format!("{} {}", c.code, c.name)),
            Err(e) if e.kind == ToolErrorKind::NotFound => Err(unknown("cost center id", id, ws)),
            Err(e) => Err(e.into()),
        }
    }

    pub(super) async fn prepare_catalogue(
        &self,
        spec: &'static ToolSpec,
        args: Option<Map<String, Value>>,
        reads: &mut Vec<Perm>,
    ) -> Result<Prepared, PrepareEnd> {
        let shared_detail = |ws: &WorkspaceRef, details: &mut Vec<OpDetail>| {
            if ws.shared {
                details.push(detail(
                    "Shared",
                    format!(
                        "Changes the organization's catalogue for everyone in {}",
                        clean(&ws.name, 80)
                    ),
                ));
            }
        };
        match spec.name {
            "create_project" => {
                let a: CreateProjectIn = parse_args(args)?;
                *reads = reads_of(&[
                    (a.parent_id.is_some(), Resource::Projects),
                    (a.cost_center_id.is_some(), Resource::CostCenters),
                ]);
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                let parent = match &a.parent_id {
                    Some(id) => Some(self.project_name(&ws, id).await?),
                    None => None,
                };
                let cc = match &a.cost_center_id {
                    Some(id) => Some(self.cost_center_name(&ws, id).await?),
                    None => None,
                };
                self.org_gate(
                    &ws,
                    OrgNeed::Write {
                        what: CatalogueRes::Project,
                        id: None,
                    },
                )
                .await?;
                let name = a.name.trim().to_string();
                let new = NewProject {
                    name: name.clone(),
                    alias: a.alias.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
                    client: a.client.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
                    color: a.color,
                    billable_default: a.billable_default.unwrap_or(false),
                    status: a.status.unwrap_or(ProjectStart::Active),
                    parent_id: a.parent_id,
                    cost_center_id: a.cost_center_id,
                };
                let mut details = vec![detail("Name", &name)];
                if let Some(v) = &new.alias {
                    details.push(detail("Alias", v));
                }
                if let Some(v) = &new.client {
                    details.push(detail("Client", v));
                }
                details.push(detail(
                    "Color",
                    new.color.as_deref().unwrap_or("(next free color)"),
                ));
                details.push(detail("Billable by default", yes_no(new.billable_default)));
                if new.status == ProjectStart::Paused {
                    details.push(detail("Status", "paused"));
                }
                if let Some(v) = &parent {
                    details.push(detail("Parent project", v));
                }
                if let Some(v) = &cc {
                    details.push(detail("Cost center", v));
                }
                shared_detail(&ws, &mut details);
                let summary = format!("Create the project \"{}\"", clean(&name, 80));
                Ok(Prepared {
                    op: super::with_needs(self.pending(spec, &ws, summary, details), reads.iter().copied()),
                    ws,
                    action: Action::Catalogue(CatalogueOp::CreateProject(new)),
                })
            }
            "update_project" => {
                let a: UpdateProjectIn = parse_args(args)?;
                *reads = reads_of(&[
                    (matches!(&a.parent_id, Some(Some(_))), Resource::Projects),
                    (matches!(&a.cost_center_id, Some(Some(_))), Resource::CostCenters),
                ]);
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                let current = match self.backend.get_project(&ws, &a.id).await {
                    Ok(p) => p,
                    Err(e) => return Err(super::neutral_if_missing(e, &ws)),
                };
                let parent = match &a.parent_id {
                    Some(Some(id)) => Some(self.project_name(&ws, id).await?),
                    _ => None,
                };
                let cc = match &a.cost_center_id {
                    Some(Some(id)) => Some(self.cost_center_name(&ws, id).await?),
                    _ => None,
                };
                self.org_gate(
                    &ws,
                    OrgNeed::Write {
                        what: CatalogueRes::Project,
                        id: Some(a.id.clone()),
                    },
                )
                .await?;
                let mut details = Vec::new();
                let only_status = a.name.is_none()
                    && a.alias.is_none()
                    && a.client.is_none()
                    && a.color.is_none()
                    && a.billable_default.is_none()
                    && a.parent_id.is_none()
                    && a.cost_center_id.is_none();
                if let Some(n) = &a.name {
                    details.push(change_detail("Name", Some(&current.name), Some(n.trim())));
                }
                if let Some(v) = &a.alias {
                    let new = v.as_deref().map(str::trim).filter(|s| !s.is_empty());
                    details.push(change_detail("Alias", current.alias.as_deref(), new));
                }
                if let Some(v) = &a.client {
                    let new = v.as_deref().map(str::trim).filter(|s| !s.is_empty());
                    details.push(change_detail("Client", current.client.as_deref(), new));
                }
                if let Some(c) = &a.color {
                    details.push(change_detail("Color", Some(&current.color), Some(c)));
                }
                if let Some(b) = a.billable_default {
                    details.push(change_detail(
                        "Billable by default",
                        Some(yes_no(current.billable_default)),
                        Some(yes_no(b)),
                    ));
                }
                if let Some(st) = a.status {
                    details.push(change_detail(
                        "Status",
                        Some(current.status.as_str()),
                        Some(st.as_str()),
                    ));
                }
                if a.parent_id.is_some() {
                    let old = match &current.parent_id {
                        Some(pid) => self.backend.get_project(&ws, pid).await.ok().map(|p| p.name),
                        None => None,
                    };
                    details.push(change_detail("Parent project", old.as_deref(), parent.as_deref()));
                }
                if a.cost_center_id.is_some() {
                    let old = match &current.cost_center_id {
                        Some(cid) => self
                            .backend
                            .get_cost_center(&ws, cid)
                            .await
                            .ok()
                            .map(|c| format!("{} {}", c.code, c.name)),
                        None => None,
                    };
                    details.push(change_detail("Cost center", old.as_deref(), cc.as_deref()));
                }
                shared_detail(&ws, &mut details);
                let name = clean(&current.name, 80);
                let summary = match a.status {
                    Some(ProjectState::Archived) if only_status && !current.archived => {
                        format!("Archive the project \"{name}\"")
                    }
                    Some(st) if only_status && current.archived && st != ProjectState::Archived => {
                        format!("Unarchive the project \"{name}\"")
                    }
                    _ => format!("Edit the project \"{name}\""),
                };
                let change = ProjectChange {
                    name: a.name.map(|n| n.trim().to_string()),
                    alias: a
                        .alias
                        .map(|v| v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())),
                    client: a
                        .client
                        .map(|v| v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())),
                    color: a.color,
                    billable_default: a.billable_default,
                    status: a.status,
                    parent_id: a.parent_id,
                    cost_center_id: a.cost_center_id,
                };
                Ok(Prepared {
                    op: super::with_needs(self.pending(spec, &ws, summary, details), reads.iter().copied()),
                    ws,
                    action: Action::Catalogue(CatalogueOp::UpdateProject {
                        id: a.id,
                        change,
                        expect: current.updated_at,
                    }),
                })
            }
            "delete_project" => {
                let a: DeleteProjectIn = parse_args(args)?;
                // The tags of the project go with it: whether there are any decides on a tags permission, so
                // the tags' read is named up front (a probe carries it).
                *reads = reads_of(&[(true, Resource::Tags)]);
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                self.prepare_delete(spec, ws, CatalogueRes::Project, a.id, reads)
                    .await
            }
            "create_activity" => {
                let a: CreateActivityIn = parse_args(args)?;
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                self.org_gate(
                    &ws,
                    OrgNeed::Write {
                        what: CatalogueRes::Activity,
                        id: None,
                    },
                )
                .await?;
                let name = a.name.trim().to_string();
                let mut details = vec![
                    detail("Name", &name),
                    detail("Color", a.color.as_deref().unwrap_or("(next free color)")),
                ];
                shared_detail(&ws, &mut details);
                let summary = format!("Create the activity \"{}\"", clean(&name, 80));
                Ok(Prepared {
                    op: self.pending(spec, &ws, summary, details),
                    ws,
                    action: Action::Catalogue(CatalogueOp::CreateActivity(NewActivity {
                        name,
                        color: a.color,
                    })),
                })
            }
            "update_activity" => {
                let a: UpdateActivityIn = parse_args(args)?;
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                let current = self
                    .backend
                    .get_activity(&ws, &a.id)
                    .await
                    .map_err(|e| super::neutral_if_missing(e, &ws))?;
                self.org_gate(
                    &ws,
                    OrgNeed::Write {
                        what: CatalogueRes::Activity,
                        id: Some(a.id.clone()),
                    },
                )
                .await?;
                let mut details = Vec::new();
                if let Some(n) = &a.name {
                    details.push(change_detail("Name", Some(&current.name), Some(n.trim())));
                }
                if let Some(c) = &a.color {
                    details.push(change_detail("Color", Some(&current.color), Some(c)));
                }
                if let Some(ar) = a.archived {
                    details.push(change_detail(
                        "Archived",
                        Some(yes_no(current.archived)),
                        Some(yes_no(ar)),
                    ));
                }
                shared_detail(&ws, &mut details);
                let name = clean(&current.name, 80);
                let summary = match a.archived {
                    Some(true) if a.name.is_none() && a.color.is_none() && !current.archived => {
                        format!("Archive the activity \"{name}\"")
                    }
                    Some(false) if a.name.is_none() && a.color.is_none() && current.archived => {
                        format!("Unarchive the activity \"{name}\"")
                    }
                    _ => format!("Edit the activity \"{name}\""),
                };
                Ok(Prepared {
                    op: self.pending(spec, &ws, summary, details),
                    ws,
                    action: Action::Catalogue(CatalogueOp::UpdateActivity {
                        id: a.id,
                        change: ActivityChange {
                            name: a.name.map(|n| n.trim().to_string()),
                            color: a.color,
                            archived: a.archived,
                        },
                        expect: current.updated_at,
                    }),
                })
            }
            "delete_activity" => {
                let a: DeleteActivityIn = parse_args(args)?;
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                self.prepare_delete(spec, ws, CatalogueRes::Activity, a.id, reads)
                    .await
            }
            "create_tag" => {
                let a: CreateTagIn = parse_args(args)?;
                *reads = reads_of(&[(a.project_id.is_some(), Resource::Projects)]);
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                let project = match &a.project_id {
                    Some(id) => Some(self.project_name(&ws, id).await?),
                    None => None,
                };
                self.org_gate(
                    &ws,
                    OrgNeed::Write {
                        what: CatalogueRes::Tag,
                        id: None,
                    },
                )
                .await?;
                let name = a.name.trim().to_string();
                let group = a.group.map(|g| g.trim().to_string()).filter(|g| !g.is_empty());
                let mut details = vec![
                    detail("Name", &name),
                    detail("Color", a.color.as_deref().unwrap_or("(next free color)")),
                ];
                if let Some(g) = &group {
                    details.push(detail("Group", g));
                }
                if let Some(p) = &project {
                    details.push(detail("Only on project", p));
                }
                shared_detail(&ws, &mut details);
                let summary = format!("Create the tag \"{}\"", clean(&name, 80));
                Ok(Prepared {
                    op: super::with_needs(self.pending(spec, &ws, summary, details), reads.iter().copied()),
                    ws,
                    action: Action::Catalogue(CatalogueOp::CreateTag(NewTag {
                        name,
                        color: a.color,
                        group,
                        project_id: a.project_id,
                    })),
                })
            }
            "update_tag" => {
                let a: UpdateTagIn = parse_args(args)?;
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                let current = self
                    .backend
                    .get_tag(&ws, &a.id)
                    .await
                    .map_err(|e| super::neutral_if_missing(e, &ws))?;
                self.org_gate(
                    &ws,
                    OrgNeed::Write {
                        what: CatalogueRes::Tag,
                        id: Some(a.id.clone()),
                    },
                )
                .await?;
                let mut details = Vec::new();
                if let Some(n) = &a.name {
                    details.push(change_detail("Name", Some(&current.name), Some(n.trim())));
                }
                if let Some(c) = &a.color {
                    details.push(change_detail("Color", Some(&current.color), Some(c)));
                }
                if let Some(g) = &a.group {
                    let new = g.as_deref().map(str::trim).filter(|s| !s.is_empty());
                    details.push(change_detail("Group", current.group.as_deref(), new));
                }
                shared_detail(&ws, &mut details);
                let summary = format!("Edit the tag \"{}\"", clean(&current.name, 80));
                Ok(Prepared {
                    op: self.pending(spec, &ws, summary, details),
                    ws,
                    action: Action::Catalogue(CatalogueOp::UpdateTag {
                        id: a.id,
                        change: TagChange {
                            name: a.name.map(|n| n.trim().to_string()),
                            color: a.color,
                            group: a
                                .group
                                .map(|g| g.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())),
                        },
                        expect: current.updated_at,
                    }),
                })
            }
            "delete_tag" => {
                let a: DeleteTagIn = parse_args(args)?;
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                self.prepare_delete(spec, ws, CatalogueRes::Tag, a.id, reads)
                    .await
            }
            "create_cost_center" => {
                let a: CreateCostCenterIn = parse_args(args)?;
                *reads = reads_of(&[(a.parent_id.is_some(), Resource::CostCenters)]);
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                let parent = match &a.parent_id {
                    Some(id) => Some(self.cost_center_name(&ws, id).await?),
                    None => None,
                };
                self.org_gate(
                    &ws,
                    OrgNeed::Write {
                        what: CatalogueRes::CostCenter,
                        id: None,
                    },
                )
                .await?;
                let new = NewCostCenter {
                    code: a.code.trim().to_string(),
                    name: a.name.trim().to_string(),
                    parent_id: a.parent_id,
                    active: a.active.unwrap_or(true),
                    valid_from: a
                        .valid_from
                        .as_deref()
                        .map(|d| parse_date("validFrom", d))
                        .transpose()?,
                    valid_to: a
                        .valid_to
                        .as_deref()
                        .map(|d| parse_date("validTo", d))
                        .transpose()?,
                };
                let mut details = vec![detail("Code", &new.code), detail("Name", &new.name)];
                if let Some(p) = &parent {
                    details.push(detail("Parent", p));
                }
                if !new.active {
                    details.push(detail("Active", "no"));
                }
                if let Some(d) = date_text(new.valid_from) {
                    details.push(detail("Valid from", d));
                }
                if let Some(d) = date_text(new.valid_to) {
                    details.push(detail("Valid to", d));
                }
                shared_detail(&ws, &mut details);
                let summary = format!(
                    "Create the cost center \"{}\"",
                    clean(&format!("{} {}", new.code, new.name), 80)
                );
                Ok(Prepared {
                    op: super::with_needs(self.pending(spec, &ws, summary, details), reads.iter().copied()),
                    ws,
                    action: Action::Catalogue(CatalogueOp::CreateCostCenter(new)),
                })
            }
            "update_cost_center" => {
                let a: UpdateCostCenterIn = parse_args(args)?;
                *reads = reads_of(&[(matches!(&a.parent_id, Some(Some(_))), Resource::CostCenters)]);
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                let current = self
                    .backend
                    .get_cost_center(&ws, &a.id)
                    .await
                    .map_err(|e| super::neutral_if_missing(e, &ws))?;
                let parent = match &a.parent_id {
                    Some(Some(id)) => Some(self.cost_center_name(&ws, id).await?),
                    _ => None,
                };
                self.org_gate(
                    &ws,
                    OrgNeed::Write {
                        what: CatalogueRes::CostCenter,
                        id: Some(a.id.clone()),
                    },
                )
                .await?;
                let date = |what: &str,
                            v: &Option<Option<String>>|
                 -> Result<Option<Option<chrono::NaiveDate>>, ToolError> {
                    match v {
                        None => Ok(None),
                        Some(None) => Ok(Some(None)),
                        Some(Some(d)) => Ok(Some(Some(parse_date(what, d)?))),
                    }
                };
                let valid_from = date("validFrom", &a.valid_from)?;
                let valid_to = date("validTo", &a.valid_to)?;
                let mut details = Vec::new();
                let only_active = a.code.is_none()
                    && a.name.is_none()
                    && a.parent_id.is_none()
                    && a.valid_from.is_none()
                    && a.valid_to.is_none();
                if let Some(c) = &a.code {
                    details.push(change_detail("Code", Some(&current.code), Some(c.trim())));
                }
                if let Some(n) = &a.name {
                    details.push(change_detail("Name", Some(&current.name), Some(n.trim())));
                }
                if a.parent_id.is_some() {
                    let old = match &current.parent_id {
                        Some(pid) => self
                            .backend
                            .get_cost_center(&ws, pid)
                            .await
                            .ok()
                            .map(|c| format!("{} {}", c.code, c.name)),
                        None => None,
                    };
                    details.push(change_detail("Parent", old.as_deref(), parent.as_deref()));
                }
                if let Some(ac) = a.active {
                    details.push(change_detail(
                        "Active",
                        Some(yes_no(current.active)),
                        Some(yes_no(ac)),
                    ));
                }
                if let Some(v) = valid_from {
                    details.push(change_detail(
                        "Valid from",
                        current.valid_from.as_deref(),
                        date_text(v).as_deref(),
                    ));
                }
                if let Some(v) = valid_to {
                    details.push(change_detail(
                        "Valid to",
                        current.valid_to.as_deref(),
                        date_text(v).as_deref(),
                    ));
                }
                shared_detail(&ws, &mut details);
                let label = clean(&format!("{} {}", current.code, current.name), 80);
                let summary = match a.active {
                    Some(false) if only_active && current.active => {
                        format!("Deactivate the cost center \"{label}\"")
                    }
                    Some(true) if only_active && !current.active => {
                        format!("Reactivate the cost center \"{label}\"")
                    }
                    _ => format!("Edit the cost center \"{label}\""),
                };
                Ok(Prepared {
                    op: super::with_needs(self.pending(spec, &ws, summary, details), reads.iter().copied()),
                    ws,
                    action: Action::Catalogue(CatalogueOp::UpdateCostCenter {
                        id: a.id,
                        change: CostCenterChange {
                            code: a.code.map(|c| c.trim().to_string()),
                            name: a.name.map(|n| n.trim().to_string()),
                            parent_id: a.parent_id,
                            active: a.active,
                            valid_from,
                            valid_to,
                        },
                        expect: current.updated_at,
                    }),
                })
            }
            "delete_cost_center" => {
                let a: DeleteCostCenterIn = parse_args(args)?;
                let ws = self.backend.resolve_workspace(a.workspace.as_deref()).await?;
                self.prepare_delete(spec, ws, CatalogueRes::CostCenter, a.id, reads)
                    .await
            }
            other => Err(ToolError::internal(format!("Tool {other} is not implemented.")).into()),
        }
    }

    /// A delete: the item must exist, the role must allow it and nothing may block it; each of those is a
    /// neutral failure. The approval shows what else goes with it.
    async fn prepare_delete(
        &self,
        spec: &'static ToolSpec,
        ws: WorkspaceRef,
        what: CatalogueRes,
        id: String,
        reads: &[Perm],
    ) -> Result<Prepared, PrepareEnd> {
        let (label, updated_at) = match what {
            CatalogueRes::Project => {
                let p = self.backend.get_project(&ws, &id).await;
                p.map(|p| (p.name, p.updated_at))
            }
            CatalogueRes::Activity => self
                .backend
                .get_activity(&ws, &id)
                .await
                .map(|a| (a.name, a.updated_at)),
            CatalogueRes::Tag => self
                .backend
                .get_tag(&ws, &id)
                .await
                .map(|t| (t.name, t.updated_at)),
            CatalogueRes::CostCenter => self
                .backend
                .get_cost_center(&ws, &id)
                .await
                .map(|c| (format!("{} {}", c.code, c.name), c.updated_at)),
        }
        .map_err(|e| super::neutral_if_missing(e, &ws))?;
        let usage = self
            .backend
            .catalogue_usage(&ws, what, &id)
            .await
            .map_err(|e| super::neutral_if_missing(e, &ws))?;
        self.org_gate(&ws, OrgNeed::Delete(what)).await?;
        let blocked = match what {
            CatalogueRes::Project if usage.entries > 0 || usage.children > 0 => Some(
                "This project has time entries or sub-projects and cannot be deleted. Archive it instead.",
            ),
            CatalogueRes::Activity if usage.entries > 0 => {
                Some("This activity has time entries and cannot be deleted. Archive it instead.")
            }
            CatalogueRes::CostCenter
                if usage.entries > 0 || usage.projects > 0 || usage.assignments > 0 || usage.children > 0 =>
            {
                Some("This cost center is used or has sub-cost centers and cannot be deleted. Deactivate it instead.")
            }
            _ => None,
        };
        if let Some(text) = blocked {
            return Err(PrepareEnd::Neutral(ToolError::invalid(text), ws.clone()));
        }
        let mut side = Vec::new();
        let mut details = Vec::new();
        match what {
            CatalogueRes::Project => {
                if usage.project_tags > 0 {
                    // The tags of the project are deleted with it; the server checks the tag right separately.
                    self.org_gate(&ws, OrgNeed::Delete(CatalogueRes::Tag)).await?;
                    side.push(Perm::delete(Resource::Tags));
                    details.push(detail(
                        "Also deletes",
                        format!("{} project tags", usage.project_tags),
                    ));
                }
                details.push(detail(
                    "Tasks on it",
                    format!("{} (they keep the link)", usage.tasks),
                ));
            }
            CatalogueRes::Tag => details.push(detail(
                "Used on",
                format!(
                    "{} time entries (they keep it, reports stop showing it)",
                    usage.entries
                ),
            )),
            CatalogueRes::Activity => {
                // Entries block the delete, so none is left here; tasks keep the link to the deleted activity.
                details.push(detail("Used on", format!("{} time entries", usage.entries)));
                details.push(detail(
                    "Tasks on it",
                    format!("{} (they keep the link)", usage.tasks),
                ));
            }
            // Entries, projects, assignments and sub-cost centers all block the delete: nothing is left.
            CatalogueRes::CostCenter => details.push(detail("Usage", "Not used")),
        }
        if ws.shared {
            details.push(detail(
                "Shared",
                format!(
                    "Changes the organization's catalogue for everyone in {}",
                    clean(&ws.name, 80)
                ),
            ));
        }
        let noun = match what {
            CatalogueRes::Project => "project",
            CatalogueRes::Activity => "activity",
            CatalogueRes::Tag => "tag",
            CatalogueRes::CostCenter => "cost center",
        };
        let summary = format!("Delete the {noun} \"{}\"", clean(&label, 80));
        let op = super::with_needs(
            self.pending(spec, &ws, summary, details),
            reads.iter().copied().chain(side),
        );
        let expect = updated_at;
        let op_kind = match what {
            CatalogueRes::Project => CatalogueOp::DeleteProject {
                id,
                expect,
                tags: usage.project_tags,
            },
            CatalogueRes::Activity => CatalogueOp::DeleteActivity { id, expect },
            CatalogueRes::Tag => CatalogueOp::DeleteTag { id, expect },
            CatalogueRes::CostCenter => CatalogueOp::DeleteCostCenter { id, expect },
        };
        Ok(Prepared {
            op,
            ws,
            action: Action::Catalogue(op_kind),
        })
    }

    pub(super) async fn execute_catalogue(
        &self,
        ws: &WorkspaceRef,
        op: CatalogueOp,
    ) -> Result<(Value, Vec<String>), ToolError> {
        let b = &self.backend;
        let deleted = |id: String| {
            let out = DeleteItemOut {
                deleted: true,
                id: id.clone(),
                workspace: ws.clone(),
            };
            (to_value(&out), vec![id])
        };
        match op {
            CatalogueOp::CreateProject(p) => {
                let v = b.create_project(ws, p).await?;
                Ok((to_value(&v), vec![v.id.clone()]))
            }
            CatalogueOp::UpdateProject { id, change, expect } => {
                let v = b.update_project(ws, &id, change, expect).await?;
                Ok((to_value(&v), vec![id]))
            }
            CatalogueOp::DeleteProject { id, expect, tags } => {
                b.delete_project(ws, &id, expect, tags).await?;
                Ok(deleted(id))
            }
            CatalogueOp::CreateActivity(a) => {
                let v = b.create_activity(ws, a).await?;
                Ok((to_value(&v), vec![v.id.clone()]))
            }
            CatalogueOp::UpdateActivity { id, change, expect } => {
                let v = b.update_activity(ws, &id, change, expect).await?;
                Ok((to_value(&v), vec![id]))
            }
            CatalogueOp::DeleteActivity { id, expect } => {
                b.delete_activity(ws, &id, expect).await?;
                Ok(deleted(id))
            }
            CatalogueOp::CreateTag(t) => {
                let v = b.create_tag(ws, t).await?;
                Ok((to_value(&v), vec![v.id.clone()]))
            }
            CatalogueOp::UpdateTag { id, change, expect } => {
                let v = b.update_tag(ws, &id, change, expect).await?;
                Ok((to_value(&v), vec![id]))
            }
            CatalogueOp::DeleteTag { id, expect } => {
                b.delete_tag(ws, &id, expect).await?;
                Ok(deleted(id))
            }
            CatalogueOp::CreateCostCenter(c) => {
                let v = b.create_cost_center(ws, c).await?;
                Ok((to_value(&v), vec![v.id.clone()]))
            }
            CatalogueOp::UpdateCostCenter { id, change, expect } => {
                let v = b.update_cost_center(ws, &id, change, expect).await?;
                Ok((to_value(&v), vec![id]))
            }
            CatalogueOp::DeleteCostCenter { id, expect } => {
                b.delete_cost_center(ws, &id, expect).await?;
                Ok(deleted(id))
            }
        }
    }
}
