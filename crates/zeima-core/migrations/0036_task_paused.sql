-- Tasks get a "paused" status (0035 only knew todo, progress and done). SQLite cannot change a CHECK in place, so the
-- table is rebuilt. Nothing refers to `task` by a foreign key (`time_entry.task_id` has none), so the rebuild is safe.
CREATE TABLE task_new (
    id               TEXT PRIMARY KEY NOT NULL,
    workspace_id     TEXT NOT NULL REFERENCES workspace (id),
    user_id          TEXT NOT NULL REFERENCES app_user (id),
    title            TEXT NOT NULL,
    project_id       TEXT,
    activity_id      TEXT,
    status           TEXT NOT NULL DEFAULT 'todo' CHECK (status IN ('todo', 'progress', 'paused', 'done')),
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

INSERT INTO task_new SELECT id, workspace_id, user_id, title, project_id, activity_id, status, due_date,
    estimate_minutes, assignee_ids_json, tag_ids_json, note, completed_at, created_at, updated_at, deleted_at,
    hlc, origin_device FROM task;

DROP TABLE task;
ALTER TABLE task_new RENAME TO task;
CREATE INDEX task_status ON task (workspace_id, status) WHERE deleted_at IS NULL;
