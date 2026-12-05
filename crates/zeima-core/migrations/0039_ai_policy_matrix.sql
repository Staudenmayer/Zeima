-- Per-resource AI permissions (docs/mcp-design.md section 13). Device-local like 0038: no workspace_id, no hlc /
-- change_log rows, not in the synced table list.
CREATE TABLE ai_policy (
    integration_id     TEXT NOT NULL REFERENCES ai_integration (id) ON DELETE CASCADE,
    resource           TEXT NOT NULL,   -- Resource::as_str; unknown values are ignored by the app
    can_read           TEXT NOT NULL CHECK (can_read   IN ('allow', 'ask', 'deny')),
    can_write          TEXT NOT NULL CHECK (can_write  IN ('allow', 'ask', 'deny')),
    can_delete         TEXT NOT NULL CHECK (can_delete IN ('allow', 'ask', 'deny')),
    always_allow_write INTEGER NOT NULL DEFAULT 0 CHECK (always_allow_write IN (0, 1)),
    PRIMARY KEY (integration_id, resource)
) WITHOUT ROWID;

-- Which resource set the rows were written for. 2 = the 9 resources of section 13.1. A later version that adds a
-- resource inserts its rows in its own migration and bumps this; the app treats a missing row as deny.
ALTER TABLE ai_integration ADD COLUMN policy_version INTEGER NOT NULL DEFAULT 2;

-- Lossless: every tool that existed keeps its old decision. Capabilities that did not exist (catalogue writes and
-- deletes) get at most `ask`; "always allow" carries over only to the resources it covered (entries, timer, tasks).
WITH r(resource, kind) AS (VALUES
    ('context', 'readonly'), ('reports', 'readonly'), ('time_entries', 'data'), ('tasks', 'data'),
    ('timer', 'timer'), ('projects', 'catalogue'), ('activities', 'catalogue'), ('tags', 'catalogue'),
    ('cost_centers', 'catalogue'))
INSERT INTO ai_policy (integration_id, resource, can_read, can_write, can_delete, always_allow_write)
SELECT i.id, r.resource, i.policy_read,
       CASE r.kind WHEN 'readonly' THEN 'deny'
                   WHEN 'catalogue' THEN CASE i.policy_write WHEN 'allow' THEN 'ask' ELSE i.policy_write END
                   ELSE i.policy_write END,
       CASE r.kind WHEN 'readonly' THEN 'deny' WHEN 'timer' THEN 'deny'
                   WHEN 'catalogue' THEN CASE i.policy_delete WHEN 'allow' THEN 'ask' ELSE i.policy_delete END
                   ELSE i.policy_delete END,
       CASE WHEN r.kind IN ('data', 'timer') THEN i.always_allow_write ELSE 0 END
FROM ai_integration i CROSS JOIN r;

-- The old columns stay (a downgraded app reads them); the app keeps them at the strictest value per action.
ALTER TABLE ai_audit ADD COLUMN resource TEXT;
ALTER TABLE ai_audit ADD COLUMN action TEXT;
UPDATE ai_audit SET action = category, resource = CASE
    WHEN tool = 'get_context' THEN 'context'
    WHEN tool = 'summarize_time' THEN 'reports'
    WHEN tool IN ('get_timer', 'start_timer', 'stop_timer', 'pause_timer', 'resume_timer') THEN 'timer'
    WHEN tool IN ('list_tasks', 'get_task', 'create_task', 'update_task', 'delete_task') THEN 'tasks'
    WHEN tool = 'list_projects' THEN 'projects'
    WHEN tool = 'list_activities' THEN 'activities'
    WHEN tool = 'list_tags' THEN 'tags'
    ELSE 'time_entries' END;
