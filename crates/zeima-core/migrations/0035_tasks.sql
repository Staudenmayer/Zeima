-- Tasks (phase 1: local only; not synced yet). A task may name a project and an activity (no foreign keys: both
-- are optional hints validated by the app) and collects the time entries tracked against it.
CREATE TABLE task (
    id               TEXT PRIMARY KEY NOT NULL,
    workspace_id     TEXT NOT NULL REFERENCES workspace (id),
    user_id          TEXT NOT NULL REFERENCES app_user (id),
    title            TEXT NOT NULL,
    project_id       TEXT,
    activity_id      TEXT,
    status           TEXT NOT NULL DEFAULT 'todo' CHECK (status IN ('todo', 'progress', 'done')),
    due_date         TEXT,
    estimate_minutes INTEGER CHECK (estimate_minutes IS NULL OR estimate_minutes > 0),
    assignee_ids_json TEXT NOT NULL DEFAULT '[]',
    tag_ids_json     TEXT NOT NULL DEFAULT '[]',
    note             TEXT NOT NULL DEFAULT '',
    completed_at     INTEGER,
    created_at       INTEGER NOT NULL,
    updated_at       INTEGER NOT NULL,
    deleted_at       INTEGER,
    hlc              TEXT NOT NULL,
    origin_device    TEXT NOT NULL
);

CREATE INDEX task_status ON task (workspace_id, status) WHERE deleted_at IS NULL;

-- Deliberately without a foreign key: a pulled entry may name a task this device does not know (yet).
ALTER TABLE time_entry ADD COLUMN task_id TEXT;
CREATE INDEX time_entry_task ON time_entry (task_id) WHERE task_id IS NOT NULL AND deleted_at IS NULL;
