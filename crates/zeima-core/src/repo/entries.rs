use std::collections::HashMap;

use sqlx::sqlite::SqliteRow;
use sqlx::{Row, Sqlite, SqliteConnection};

use super::activities::fetch_activity;
use super::{
    check_entry_activity, check_entry_task, ensure_trackable, fetch_project, fetch_tag,
    invalidate_entry_days, not_found, resolve_cost_center, soft_delete, validate_entry_tags,
};
use crate::db::{Core, WriteTx};
use crate::entry_fields::{self, EntryFieldValue, EntryFields, MAX_FIELDS};
use crate::events::DomainEvent;
use crate::model::{BulkResult, EntryInput, EntryPatch, EntrySource, Tag, TimeEntry};
use crate::report::{build_report, Report, ReportQuery};
use crate::summary::{summarize, Range, Summary};
use crate::{Error, Result};

/// Live tag ids are aggregated into a comma-separated column.
/// A tombstone of a time entry ([`Core::deleted_entries`]).
#[derive(Debug, Clone, PartialEq)]
pub struct DeletedEntry {
    pub id: String,
    /// Unix ms.
    pub deleted_at: i64,
    /// The add-on fields it had.
    pub addon_fields: EntryFields,
}

macro_rules! select {
    () => {
        "SELECT e.id, e.workspace_id, e.user_id, e.activity_id, e.project_id, e.start_at, e.end_at,
    e.tz, e.note, e.billable, e.source, e.source_ref, e.locked, e.cost_center_id, e.task_id,
    e.addon_fields, e.created_at, e.updated_at,
    (SELECT group_concat(et.tag_id) FROM time_entry_tag et
       JOIN tag t ON t.id = et.tag_id AND t.deleted_at IS NULL
      WHERE et.entry_id = e.id) AS tag_ids
    FROM time_entry e"
    };
}

fn from_row(r: &SqliteRow) -> Result<TimeEntry> {
    let tag_ids: Option<String> = r.try_get("tag_ids")?;
    let mut tag_ids: Vec<String> = tag_ids
        .map(|s| s.split(',').map(str::to_string).collect())
        .unwrap_or_default();
    tag_ids.sort();
    Ok(TimeEntry {
        id: r.try_get("id")?,
        workspace_id: r.try_get("workspace_id")?,
        user_id: r.try_get("user_id")?,
        activity_id: r.try_get("activity_id")?,
        project_id: r.try_get("project_id")?,
        start_at: r.try_get("start_at")?,
        end_at: r.try_get("end_at")?,
        tz: r.try_get("tz")?,
        note: r.try_get("note")?,
        billable: r.try_get("billable")?,
        source: r.try_get::<String, _>("source")?.parse()?,
        source_ref: r.try_get("source_ref")?,
        locked: r.try_get("locked")?,
        tag_ids,
        cost_center_id: r.try_get("cost_center_id")?,
        task_id: r.try_get("task_id")?,
        addon_fields: r
            .try_get::<Option<String>, _>("addon_fields")?
            .map(|t| entry_fields::from_text(&t))
            .unwrap_or_default(),
        created_at: r.try_get("created_at")?,
        updated_at: r.try_get("updated_at")?,
    })
}

pub(crate) async fn fetch_entry<'e, E>(
    executor: E,
    workspace_id: &str,
    user_id: &str,
    id: &str,
) -> Result<TimeEntry>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    let row = sqlx::query(concat!(
        select!(),
        " WHERE e.id = ? AND e.workspace_id = ? AND e.user_id = ? AND e.deleted_at IS NULL"
    ))
    .bind(id)
    .bind(workspace_id)
    .bind(user_id)
    .fetch_optional(executor)
    .await?
    .ok_or_else(|| not_found("entry", id))?;
    from_row(&row)
}

pub(crate) async fn fetch_running<'e, E>(
    executor: E,
    workspace_id: &str,
    user_id: &str,
) -> Result<Option<TimeEntry>>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    let row = sqlx::query(concat!(
        select!(),
        " WHERE e.workspace_id = ? AND e.user_id = ? AND e.end_at IS NULL AND e.deleted_at IS NULL"
    ))
    .bind(workspace_id)
    .bind(user_id)
    .fetch_optional(executor)
    .await?;
    row.as_ref().map(from_row).transpose()
}

impl Core {
    /// Entries of the current user that overlap the range, by start time.
    pub async fn list_entries(&self, range: Range) -> Result<Vec<TimeEntry>> {
        let rows = sqlx::query(concat!(
            select!(),
            " WHERE e.workspace_id = ? AND e.user_id = ? AND e.deleted_at IS NULL
               AND e.start_at < ? AND (e.end_at IS NULL OR e.end_at > ?)
             ORDER BY e.start_at"
        ))
        .bind(&self.ctx().workspace_id)
        .bind(&self.ctx().user_id)
        .bind(range.to)
        .bind(range.from)
        .fetch_all(self.pool())
        .await?;
        rows.iter().map(from_row).collect()
    }

    pub async fn get_entry(&self, id: &str) -> Result<TimeEntry> {
        fetch_entry(self.pool(), &self.ctx().workspace_id, &self.ctx().user_id, id).await
    }

    /// Summaries for several ranges (e.g. each day of a week) in one call.
    pub async fn summaries(&self, ranges: Vec<Range>) -> Result<Vec<Summary>> {
        let (Some(from), Some(to)) = (
            ranges.iter().map(|r| r.from).min(),
            ranges.iter().map(|r| r.to).max(),
        ) else {
            return Ok(vec![]);
        };
        let entries = self.list_entries(Range { from, to }).await?;
        let now = self.now_ms();
        Ok(ranges.into_iter().map(|r| summarize(&entries, r, now)).collect())
    }

    pub async fn report(&self, query: &ReportQuery) -> Result<Report> {
        let entries = self.list_entries(query.range).await?;
        Ok(build_report(
            &entries,
            query,
            self.now_ms(),
            self.tz()?,
            self.week_start(),
        ))
    }

    /// Manual entry. Use the timer to create a running entry.
    pub async fn create_entry(&self, input: EntryInput) -> Result<TimeEntry> {
        self.create_entry_from(input, EntrySource::Manual, None).await
    }

    /// Like [`Core::create_entry`], recording where the entry came from
    /// (e.g. an addon and its id).
    pub async fn create_entry_from(
        &self,
        input: EntryInput,
        source: EntrySource,
        source_ref: Option<String>,
    ) -> Result<TimeEntry> {
        let input = input.normalized()?;
        if input.end_at.is_none() {
            return Err(Error::validation(
                "endAt",
                "is required; use the timer for running entries",
            ));
        }
        self.check_entry_policy(input.project_id.as_deref(), input.tag_ids.len())
            .await?;
        let mut tx = self.begin().await?;
        let mut entry = new_entry(&mut tx, input, source).await?;
        entry.source_ref = source_ref;
        insert_entry(&mut tx, &entry).await?;
        tx.commit().await?;
        Ok(entry)
    }

    pub async fn update_entry(&self, id: &str, input: EntryInput) -> Result<TimeEntry> {
        let input = input.normalized()?;
        if input.end_at.is_some() {
            self.check_entry_policy(input.project_id.as_deref(), input.tag_ids.len())
                .await?;
        }
        let mut tx = self.begin().await?;
        let user = tx.ctx().user_id.clone();
        let ws = tx.ctx().workspace_id.clone();
        let existing = fetch_entry(tx.conn(), &ws, &user, id).await?;
        ensure_unlocked(&existing)?;
        let entry = update_in(&mut tx, existing, input, true).await?;
        tx.commit().await?;
        Ok(entry)
    }

    /// [`Core::update_entry`] for a caller that showed the entry to somebody first: fails with a conflict if
    /// the entry's `updated_at` is not `expect_updated_at` and with a validation error (field `locked`) if
    /// it is locked. Both checks run in the transaction of the write.
    pub async fn update_entry_checked(
        &self,
        id: &str,
        input: EntryInput,
        expect_updated_at: i64,
    ) -> Result<TimeEntry> {
        let input = input.normalized()?;
        if input.end_at.is_some() {
            self.check_entry_policy(input.project_id.as_deref(), input.tag_ids.len())
                .await?;
        }
        let mut tx = self.begin().await?;
        let user = tx.ctx().user_id.clone();
        let ws = tx.ctx().workspace_id.clone();
        let existing = fetch_entry(tx.conn(), &ws, &user, id).await?;
        if existing.locked {
            return Err(Error::validation("locked", "This entry is locked."));
        }
        if existing.updated_at != expect_updated_at {
            return Err(Error::Conflict("The entry changed in the meantime.".into()));
        }
        let entry = update_in(&mut tx, existing, input, true).await?;
        tx.commit().await?;
        Ok(entry)
    }

    /// Deletes entries the caller showed somebody first, all or nothing: each `(id, updated_at)` must still be
    /// there with that `updated_at`, else a conflict and nothing is deleted. Locked entries are never deleted;
    /// they are counted in `skipped_locked`.
    pub async fn delete_entries_checked(&self, entries: &[(String, i64)]) -> Result<BulkResult> {
        let mut tx = self.begin().await?;
        let user = tx.ctx().user_id.clone();
        let ws = tx.ctx().workspace_id.clone();
        let mut result = BulkResult::default();
        for (id, expect) in entries {
            let e = match fetch_entry(tx.conn(), &ws, &user, id).await {
                Ok(e) => e,
                Err(Error::NotFound { .. }) => {
                    return Err(Error::Conflict("An entry changed in the meantime.".into()));
                }
                Err(err) => return Err(err),
            };
            if e.locked {
                result.skipped_locked += 1;
                continue;
            }
            if e.updated_at != *expect {
                return Err(Error::Conflict("An entry changed in the meantime.".into()));
            }
            soft_delete(&mut tx, "time_entry", id).await?;
            invalidate_entry_days(&mut tx, e.start_at, e.end_at).await?;
            result.changed += 1;
        }
        tx.commit().await?;
        Ok(result)
    }

    /// Of `ids`, the person's entries of this workspace that were deleted: those with a tombstone. An id that is
    /// merely not here (another workspace, not synced, removed with its workspace, or only marked deleted because
    /// the account could no longer see it: `sync_pruned`) is never listed.
    pub async fn deleted_entries(&self, ids: &[String]) -> Result<Vec<DeletedEntry>> {
        let rows = sqlx::query(
            "SELECT id, deleted_at, addon_fields FROM time_entry
             WHERE workspace_id = ? AND user_id = ? AND deleted_at IS NOT NULL
               AND id IN (SELECT value FROM json_each(?))
               AND id NOT IN (SELECT row_id FROM sync_pruned WHERE table_name = 'time_entry')
             ORDER BY id",
        )
        .bind(&self.ctx().workspace_id)
        .bind(&self.ctx().user_id)
        .bind(serde_json::to_string(ids)?)
        .fetch_all(self.pool())
        .await?;
        rows.iter()
            .map(|r| {
                Ok(DeletedEntry {
                    id: r.try_get("id")?,
                    deleted_at: r.try_get("deleted_at")?,
                    addon_fields: r
                        .try_get::<Option<String>, _>("addon_fields")?
                        .map(|t| entry_fields::from_text(&t))
                        .unwrap_or_default(),
                })
            })
            .collect()
    }

    /// Sets (or removes) one add-on's field on an entry, as that add-on: only `<addon_id>/<field>` changes, the
    /// reference is taken as given, and the add-on gets no event about it. Locked entries are refused.
    pub async fn set_addon_field(
        &self,
        id: &str,
        addon_id: &str,
        field: &str,
        value: Option<EntryFieldValue>,
    ) -> Result<TimeEntry> {
        let key = format!("{addon_id}/{field}");
        if !entry_fields::is_entry_key(&key) {
            return Err(Error::validation("field", "is not an add-on field"));
        }
        let mut tx = self.begin().await?;
        let user = tx.ctx().user_id.clone();
        let ws = tx.ctx().workspace_id.clone();
        let existing = fetch_entry(tx.conn(), &ws, &user, id).await?;
        ensure_unlocked(&existing)?;
        let mut fields = existing.addon_fields.clone();
        match value {
            Some(value) => fields.insert(key, value),
            None => fields.remove(&key),
        };
        let fields = entry_fields::check(fields)?;
        if fields == existing.addon_fields {
            return Ok(existing);
        }
        let entry = write_entry_row(
            &mut tx,
            TimeEntry {
                addon_fields: fields,
                ..existing
            },
            Some(addon_id.to_string()),
        )
        .await?;
        tx.commit().await?;
        Ok(entry)
    }

    /// Applies `patch` to the given entries in one transaction. Locked
    /// entries are skipped; any other problem rolls everything back.
    pub async fn bulk_update_entries(&self, ids: &[String], patch: EntryPatch) -> Result<BulkResult> {
        let mut tx = self.begin().await?;
        let user = tx.ctx().user_id.clone();
        let ws = tx.ctx().workspace_id.clone();
        let mut tags: HashMap<String, Tag> = HashMap::new();
        for id in patch.add_tag_ids.iter() {
            let tag = fetch_tag(tx.conn(), &ws, id)
                .await
                .map_err(|_| Error::validation("addTagIds", format!("unknown tag {id}")))?;
            tags.insert(id.clone(), tag);
        }
        let mut result = BulkResult::default();
        for id in ids {
            let e = fetch_entry(tx.conn(), &ws, &user, id).await?;
            if e.locked {
                result.skipped_locked += 1;
                continue;
            }
            for tag_id in &e.tag_ids {
                if !tags.contains_key(tag_id) {
                    if let Ok(tag) = fetch_tag(tx.conn(), &ws, tag_id).await {
                        tags.insert(tag_id.clone(), tag);
                    }
                }
            }
            let project_id = if patch.set_project {
                patch.project_id.clone()
            } else {
                e.project_id.clone()
            };
            let mut tag_ids: Vec<String> = e
                .tag_ids
                .iter()
                .filter(|id| !patch.remove_tag_ids.contains(id))
                .cloned()
                .collect();
            for added in &patch.add_tag_ids {
                if !tag_ids.contains(added) {
                    tag_ids.push(added.clone());
                }
            }
            // Tags scoped to another project do not apply (also added ones).
            tag_ids.retain(|id| {
                tags.get(id)
                    .is_none_or(|t| t.project_id.is_none() || t.project_id == project_id)
            });
            let input = EntryInput {
                activity_id: patch.activity_id.clone().or_else(|| e.activity_id.clone()),
                cost_center_id: if project_id == e.project_id {
                    e.cost_center_id.clone()
                } else {
                    None
                },
                project_id,
                start_at: e.start_at,
                end_at: e.end_at,
                tz: Some(e.tz.clone()),
                note: e.note.clone(),
                billable: Some(patch.billable.unwrap_or(e.billable)),
                tag_ids,
                task_id: e.task_id.clone(),
                addon_fields: None,
            }
            .normalized()?;
            update_in(&mut tx, e, input, false).await?;
            result.changed += 1;
        }
        tx.commit().await?;
        Ok(result)
    }

    /// Deletes the given entries in one transaction; locked ones are skipped.
    pub async fn bulk_delete_entries(&self, ids: &[String]) -> Result<BulkResult> {
        let mut tx = self.begin().await?;
        let user = tx.ctx().user_id.clone();
        let ws = tx.ctx().workspace_id.clone();
        let mut result = BulkResult::default();
        for id in ids {
            let e = fetch_entry(tx.conn(), &ws, &user, id).await?;
            if e.locked {
                result.skipped_locked += 1;
                continue;
            }
            soft_delete(&mut tx, "time_entry", id).await?;
            invalidate_entry_days(&mut tx, e.start_at, e.end_at).await?;
            result.changed += 1;
        }
        tx.commit().await?;
        Ok(result)
    }

    pub async fn delete_entry(&self, id: &str) -> Result<()> {
        let mut tx = self.begin().await?;
        let user = tx.ctx().user_id.clone();
        let ws = tx.ctx().workspace_id.clone();
        let existing = fetch_entry(tx.conn(), &ws, &user, id).await?;
        ensure_unlocked(&existing)?;
        soft_delete(&mut tx, "time_entry", id).await?;
        invalidate_entry_days(&mut tx, existing.start_at, existing.end_at).await?;
        tx.commit().await
    }

    /// Combines finished entries into the earliest one, which takes all its
    /// values (times, activity, project, cost center, billable, tags, note)
    /// from `input`. The other entries are deleted. Locked or running entries
    /// make it fail.
    pub async fn merge_entries(&self, ids: &[String], input: EntryInput) -> Result<TimeEntry> {
        let mut ids: Vec<String> = ids.to_vec();
        ids.sort();
        ids.dedup();
        if ids.len() < 2 {
            return Err(Error::validation("ids", "select at least two entries"));
        }
        self.check_entry_policy(input.project_id.as_deref(), input.tag_ids.len())
            .await?;
        let mut tx = self.begin().await?;
        let user = tx.ctx().user_id.clone();
        let ws = tx.ctx().workspace_id.clone();
        let mut entries = Vec::new();
        for id in &ids {
            let e = fetch_entry(tx.conn(), &ws, &user, id).await?;
            ensure_unlocked(&e)?;
            if e.end_at.is_none() {
                return Err(Error::validation("ids", "a running entry cannot be combined"));
            }
            entries.push(e);
        }
        entries.sort_by_key(|e| (e.start_at, e.id.clone()));
        let mut rest = entries.into_iter();
        let mut first = rest.next().expect("at least two entries");
        // Without fields in the input, the combined entry keeps the earliest entry's and takes what the others add.
        let mut combined: EntryFields = first.addon_fields.clone();
        for e in rest {
            soft_delete(&mut tx, "time_entry", &e.id).await?;
            invalidate_entry_days(&mut tx, e.start_at, e.end_at).await?;
            // References name something made for the deleted entry: not carried over.
            for (key, value) in entry_fields::copied(&e.addon_fields) {
                if combined.len() < MAX_FIELDS {
                    combined.entry(key).or_insert(value);
                }
            }
        }
        // References of fields the input keeps come from whichever entry had them.
        let input_fields = input
            .addon_fields
            .clone()
            .map(|f| entry_fields::keep_references(f, &combined));
        first.addon_fields = combined;
        let input = EntryInput {
            addon_fields: input_fields,
            ..input
        };
        if input.end_at.is_none() {
            return Err(Error::validation("endAt", "a combined entry needs an end"));
        }
        let input = input.normalized()?;
        let merged = update_in(&mut tx, first, input, true).await?;
        tx.commit().await?;
        Ok(merged)
    }

    /// Splits an entry at `at` into two entries. A running entry keeps
    /// running in the second part.
    pub async fn split_entry(&self, id: &str, at: i64) -> Result<(TimeEntry, TimeEntry)> {
        let mut tx = self.begin().await?;
        let user = tx.ctx().user_id.clone();
        let ws = tx.ctx().workspace_id.clone();
        let existing = fetch_entry(tx.conn(), &ws, &user, id).await?;
        ensure_unlocked(&existing)?;
        let end = existing.end_at.unwrap_or(tx.now());
        if at <= existing.start_at || at >= end {
            return Err(Error::validation("at", "must be inside the entry"));
        }
        let second_template = existing.clone();
        let first = update_entry_row(
            &mut tx,
            TimeEntry {
                end_at: Some(at),
                ..existing
            },
        )
        .await?;
        let s = tx.stamp();
        let second = TimeEntry {
            id: crate::ids::new_id(),
            addon_fields: entry_fields::copied(&second_template.addon_fields),
            start_at: at,
            created_at: s.now,
            updated_at: s.now,
            ..second_template
        };
        insert_entry(&mut tx, &second).await?;
        tx.commit().await?;
        Ok((first, second))
    }

    /// Copies a finished entry to start right where it ended.
    pub async fn duplicate_entry(&self, id: &str) -> Result<TimeEntry> {
        let mut tx = self.begin().await?;
        let user = tx.ctx().user_id.clone();
        let ws = tx.ctx().workspace_id.clone();
        let existing = fetch_entry(tx.conn(), &ws, &user, id).await?;
        let Some(end) = existing.end_at else {
            return Err(Error::validation("id", "a running entry cannot be duplicated"));
        };
        let s = tx.stamp();
        let copy = TimeEntry {
            id: crate::ids::new_id(),
            addon_fields: entry_fields::copied(&existing.addon_fields),
            start_at: end,
            end_at: Some(end + (end - existing.start_at)),
            source: EntrySource::Manual,
            source_ref: None,
            locked: false,
            created_at: s.now,
            updated_at: s.now,
            ..existing
        };
        insert_entry(&mut tx, &copy).await?;
        tx.commit().await?;
        Ok(copy)
    }
}

/// Validates `input` against the unlocked entry `existing` and writes it.
/// `require_activity = false` lets entries recorded before activities keep
/// having none (bulk changes of other fields).
async fn update_in(
    tx: &mut WriteTx<'_>,
    existing: TimeEntry,
    input: EntryInput,
    require_activity: bool,
) -> Result<TimeEntry> {
    if require_activity || input.activity_id.is_some() || existing.activity_id.is_some() {
        check_entry_activity(tx, input.activity_id.as_deref(), existing.activity_id.as_deref()).await?;
    }
    if !existing.is_running() && input.end_at.is_none() {
        return Err(Error::validation("endAt", "a finished entry needs an end"));
    }
    let billable = match input.billable {
        Some(b) => b,
        None => existing.billable,
    };
    let ws = tx.ctx().workspace_id.clone();
    if existing.project_id != input.project_id {
        if let Some(pid) = &input.project_id {
            ensure_trackable(&fetch_project(tx.conn(), &ws, pid).await?)?;
        }
    }
    validate_entry_tags(tx.conn(), &ws, input.project_id.as_deref(), &input.tag_ids).await?;
    // An entry keeps a task it already had, even one that has been deleted since.
    if existing.task_id != input.task_id {
        check_entry_task(tx, input.task_id.as_deref()).await?;
    }
    let cost_center_id = resolve_cost_center(
        tx,
        input.cost_center_id.as_deref(),
        input.project_id.as_deref(),
        input.start_at,
    )
    .await?;
    let addon_fields = match input.addon_fields {
        Some(new) => entry_fields::keep_references(new, &existing.addon_fields),
        None => existing.addon_fields.clone(),
    };
    let entry = TimeEntry {
        addon_fields,
        activity_id: input.activity_id,
        project_id: input.project_id,
        start_at: input.start_at,
        end_at: input.end_at,
        tz: input.tz.unwrap_or(existing.tz.clone()),
        note: input.note,
        billable,
        tag_ids: input.tag_ids,
        cost_center_id,
        task_id: input.task_id,
        ..existing
    };
    update_entry_row(tx, entry).await
}

fn ensure_unlocked(entry: &TimeEntry) -> Result<()> {
    if entry.locked {
        return Err(Error::Conflict("This entry is locked.".into()));
    }
    Ok(())
}

/// Builds a new entry from validated input (activity, project and tags
/// checked, billable defaulted from the project). Manual entries need an
/// activity; the timer checks it in [`Core::start_timer`].
pub(crate) async fn new_entry(
    tx: &mut WriteTx<'_>,
    input: EntryInput,
    source: EntrySource,
) -> Result<TimeEntry> {
    let ws = tx.ctx().workspace_id.clone();
    if source == EntrySource::Manual {
        check_entry_activity(tx, input.activity_id.as_deref(), None).await?;
    } else if let Some(id) = &input.activity_id {
        fetch_activity(tx.conn(), &ws, id)
            .await
            .map_err(|_| Error::validation("activityId", "activity not found"))?;
    }
    let mut billable_default = false;
    if let Some(pid) = &input.project_id {
        let project = fetch_project(tx.conn(), &ws, pid).await?;
        ensure_trackable(&project)?;
        billable_default = project.billable_default;
    }
    validate_entry_tags(tx.conn(), &ws, input.project_id.as_deref(), &input.tag_ids).await?;
    check_entry_task(tx, input.task_id.as_deref()).await?;
    let cost_center_id = resolve_cost_center(
        tx,
        input.cost_center_id.as_deref(),
        input.project_id.as_deref(),
        input.start_at,
    )
    .await?;
    let now = tx.now();
    Ok(TimeEntry {
        id: crate::ids::new_id(),
        workspace_id: ws,
        user_id: tx.ctx().user_id.clone(),
        activity_id: input.activity_id,
        project_id: input.project_id,
        start_at: input.start_at,
        end_at: input.end_at,
        tz: input.tz.unwrap_or_else(|| tx.default_tz()),
        note: input.note,
        billable: input.billable.unwrap_or(billable_default),
        source,
        source_ref: None,
        locked: false,
        tag_ids: input.tag_ids,
        cost_center_id,
        task_id: input.task_id,
        addon_fields: input.addon_fields.unwrap_or_default(),
        created_at: now,
        updated_at: now,
    })
}

pub(crate) async fn insert_entry(tx: &mut WriteTx<'_>, e: &TimeEntry) -> Result<()> {
    let s = tx.stamp();
    let inserted = sqlx::query(
        "INSERT INTO time_entry (id, workspace_id, user_id, activity_id, project_id, start_at, end_at, tz,
            note, billable, source, source_ref, locked, cost_center_id, task_id, addon_fields, created_at, updated_at,
            hlc, origin_device)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&e.id)
    .bind(&e.workspace_id)
    .bind(&e.user_id)
    .bind(&e.activity_id)
    .bind(&e.project_id)
    .bind(e.start_at)
    .bind(e.end_at)
    .bind(&e.tz)
    .bind(&e.note)
    .bind(e.billable)
    .bind(e.source.as_str())
    .bind(&e.source_ref)
    .bind(e.locked)
    .bind(&e.cost_center_id)
    .bind(&e.task_id)
    .bind(entry_fields::to_text(&e.addon_fields))
    .bind(e.created_at)
    .bind(e.updated_at)
    .bind(&s.hlc)
    .bind(&s.device)
    .execute(tx.conn())
    .await;
    if let Err(err) = inserted {
        return Err(running_conflict(tx, err).await);
    }
    write_tags(tx.conn(), &e.id, &e.tag_ids).await?;
    invalidate_entry_days(tx, e.start_at, e.end_at).await?;
    tx.emit(DomainEvent::EntryCreated { entry: e.clone() });
    tx.log_upsert("time_entry", &e.id, &s, e).await
}

/// Writes all mutable fields of an existing entry and returns it with the
/// new `updated_at`.
pub(crate) async fn update_entry_row(tx: &mut WriteTx<'_>, e: TimeEntry) -> Result<TimeEntry> {
    write_entry_row(tx, e, None).await
}

async fn write_entry_row(
    tx: &mut WriteTx<'_>,
    mut e: TimeEntry,
    by_addon: Option<String>,
) -> Result<TimeEntry> {
    let ws = tx.ctx().workspace_id.clone();
    let old: Option<(i64, Option<i64>)> = sqlx::query_as(
        "SELECT start_at, end_at FROM time_entry WHERE id = ? AND user_id = ? AND workspace_id = ?",
    )
    .bind(&e.id)
    .bind(&e.user_id)
    .bind(&ws)
    .fetch_optional(tx.conn())
    .await?;
    if let Some((start, end)) = old {
        invalidate_entry_days(tx, start, end).await?;
    }
    invalidate_entry_days(tx, e.start_at, e.end_at).await?;
    let s = tx.stamp();
    e.updated_at = s.now;
    let updated = sqlx::query(
        "UPDATE time_entry SET activity_id = ?, project_id = ?, start_at = ?, end_at = ?, tz = ?, note = ?,
            billable = ?, locked = ?, cost_center_id = ?, task_id = ?, addon_fields = ?, updated_at = ?, hlc = ?, origin_device = ?
         WHERE id = ? AND user_id = ? AND workspace_id = ?",
    )
    .bind(&e.activity_id)
    .bind(&e.project_id)
    .bind(e.start_at)
    .bind(e.end_at)
    .bind(&e.tz)
    .bind(&e.note)
    .bind(e.billable)
    .bind(e.locked)
    .bind(&e.cost_center_id)
    .bind(&e.task_id)
    .bind(entry_fields::to_text(&e.addon_fields))
    .bind(e.updated_at)
    .bind(&s.hlc)
    .bind(&s.device)
    .bind(&e.id)
    .bind(&e.user_id)
    .bind(&ws)
    .execute(tx.conn())
    .await;
    let done = match updated {
        Ok(done) => done,
        Err(err) => return Err(running_conflict(tx, err).await),
    };
    if done.rows_affected() == 0 {
        return Err(not_found("entry", &e.id));
    }
    sqlx::query("DELETE FROM time_entry_tag WHERE entry_id = ?")
        .bind(&e.id)
        .execute(tx.conn())
        .await?;
    write_tags(tx.conn(), &e.id, &e.tag_ids).await?;
    tx.log_upsert("time_entry", &e.id, &s, &e).await?;
    tx.emit(DomainEvent::EntryUpdated {
        entry: e.clone(),
        by_addon,
    });
    Ok(e)
}

async fn write_tags(conn: &mut SqliteConnection, entry_id: &str, tag_ids: &[String]) -> Result<()> {
    for tag_id in tag_ids {
        sqlx::query("INSERT INTO time_entry_tag (entry_id, tag_id) VALUES (?, ?)")
            .bind(entry_id)
            .bind(tag_id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// A unique-index violation on the running entry. The index is per user, so the running entry may belong
/// to another workspace of the same account; say so when this workspace has none.
async fn running_conflict(tx: &mut WriteTx<'_>, err: sqlx::Error) -> Error {
    match &err {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            let ws = tx.ctx().workspace_id.clone();
            let user = tx.ctx().user_id.clone();
            let here: std::result::Result<Option<i64>, sqlx::Error> = sqlx::query_scalar(
                "SELECT 1 FROM time_entry
                 WHERE workspace_id = ? AND user_id = ? AND end_at IS NULL AND deleted_at IS NULL",
            )
            .bind(ws)
            .bind(user)
            .fetch_optional(tx.conn())
            .await;
            match here {
                Ok(None) => Error::Conflict(
                    "A timer is already running in another workspace. Stop it there, then try again.".into(),
                ),
                _ => Error::Conflict("Another entry is already running.".into()),
            }
        }
        _ => Error::Db(err),
    }
}
