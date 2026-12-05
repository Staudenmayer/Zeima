//! How much a catalogue item (project, activity, tag, cost center) is used, so a caller can tell what a delete
//! would affect before it asks.

use super::activities::fetch_activity;
use super::cost_centers::fetch_cost_center;
use super::{fetch_project, fetch_tag};
use crate::db::Core;
use crate::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogueKind {
    Project,
    Activity,
    Tag,
    CostCenter,
}

/// Counts of live rows that reference an item. A field that does not apply to the kind stays 0.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CatalogueUsage {
    /// Time entries.
    pub entries: u32,
    pub tasks: u32,
    /// Sub-projects, or sub-cost centers.
    pub children: u32,
    /// Project-scoped tags of a project (deleted with it).
    pub project_tags: u32,
    /// Projects using a cost center as their default.
    pub projects: u32,
    /// Default-cost-center assignments of people.
    pub assignments: u32,
}

impl Core {
    /// What references the item (live rows only). `NotFound` when the item does not exist in this workspace.
    pub async fn catalogue_usage(&self, kind: CatalogueKind, id: &str) -> Result<CatalogueUsage> {
        let ws = self.ctx().workspace_id.clone();
        let pool = self.pool();
        let count = |sql: &'static str| {
            let ws = ws.clone();
            async move {
                let n: i64 = sqlx::query_scalar(sql).bind(id).bind(ws).fetch_one(pool).await?;
                Ok::<u32, crate::Error>(u32::try_from(n).unwrap_or(u32::MAX))
            }
        };
        match kind {
            CatalogueKind::Project => {
                fetch_project(pool, &ws, id).await?;
                Ok(CatalogueUsage {
                    entries: count(
                        "SELECT COUNT(*) FROM time_entry WHERE project_id = ? AND workspace_id = ? AND deleted_at IS NULL",
                    )
                    .await?,
                    tasks: count(
                        "SELECT COUNT(*) FROM task WHERE project_id = ? AND workspace_id = ? AND deleted_at IS NULL",
                    )
                    .await?,
                    children: count(
                        "SELECT COUNT(*) FROM project WHERE parent_id = ? AND workspace_id = ? AND deleted_at IS NULL",
                    )
                    .await?,
                    project_tags: count(
                        "SELECT COUNT(*) FROM tag WHERE project_id = ? AND workspace_id = ? AND deleted_at IS NULL",
                    )
                    .await?,
                    ..Default::default()
                })
            }
            CatalogueKind::Activity => {
                fetch_activity(pool, &ws, id).await?;
                Ok(CatalogueUsage {
                    entries: count(
                        "SELECT COUNT(*) FROM time_entry WHERE activity_id = ? AND workspace_id = ? AND deleted_at IS NULL",
                    )
                    .await?,
                    tasks: count(
                        "SELECT COUNT(*) FROM task WHERE activity_id = ? AND workspace_id = ? AND deleted_at IS NULL",
                    )
                    .await?,
                    ..Default::default()
                })
            }
            CatalogueKind::Tag => {
                {
                    let mut conn = pool.acquire().await?;
                    fetch_tag(&mut conn, &ws, id).await?;
                }
                Ok(CatalogueUsage {
                    entries: count(
                        "SELECT COUNT(*) FROM time_entry_tag et JOIN time_entry e ON e.id = et.entry_id
                          WHERE et.tag_id = ? AND e.workspace_id = ? AND e.deleted_at IS NULL",
                    )
                    .await?,
                    ..Default::default()
                })
            }
            CatalogueKind::CostCenter => {
                fetch_cost_center(pool, &ws, id).await?;
                Ok(CatalogueUsage {
                    entries: count(
                        "SELECT COUNT(*) FROM time_entry WHERE cost_center_id = ? AND workspace_id = ? AND deleted_at IS NULL",
                    )
                    .await?,
                    projects: count(
                        "SELECT COUNT(*) FROM project WHERE cost_center_id = ? AND workspace_id = ? AND deleted_at IS NULL",
                    )
                    .await?,
                    assignments: count(
                        "SELECT COUNT(*) FROM cost_center_assignment WHERE cost_center_id = ? AND workspace_id = ? AND deleted_at IS NULL",
                    )
                    .await?,
                    children: count(
                        "SELECT COUNT(*) FROM cost_center WHERE parent_id = ? AND workspace_id = ? AND deleted_at IS NULL",
                    )
                    .await?,
                    ..Default::default()
                })
            }
        }
    }
}
