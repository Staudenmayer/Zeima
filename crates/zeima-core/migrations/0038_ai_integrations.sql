-- AI clients (Claude Code, ...) that may use the local MCP server, and what they did. Device-local like
-- `local_meta`: no hlc / change_log rows, not in the synced table list, and no `workspace_id` column (that name
-- makes the "drop an organization's rows" cleanup treat a table as workspace data).
CREATE TABLE ai_integration (
    id                 TEXT PRIMARY KEY NOT NULL,
    name               TEXT NOT NULL,
    client             TEXT NOT NULL,
    -- SHA-256 of the token; the token itself is shown once and never stored.
    token_hash         BLOB NOT NULL UNIQUE,
    policy_read        TEXT NOT NULL DEFAULT 'allow' CHECK (policy_read IN ('allow', 'ask', 'deny')),
    policy_write       TEXT NOT NULL DEFAULT 'ask' CHECK (policy_write IN ('allow', 'ask', 'deny')),
    policy_delete      TEXT NOT NULL DEFAULT 'ask' CHECK (policy_delete IN ('allow', 'ask', 'deny')),
    -- Set by "always allow" in an approval prompt: an `ask` for writes then counts as `allow`.
    always_allow_write INTEGER NOT NULL DEFAULT 0,
    created_at         INTEGER NOT NULL,
    last_used_at       INTEGER,
    revoked_at         INTEGER
);

CREATE TABLE ai_audit (
    id             TEXT PRIMARY KEY NOT NULL,
    ts             INTEGER NOT NULL,
    integration_id TEXT NOT NULL,
    tool           TEXT NOT NULL,
    category       TEXT NOT NULL,
    outcome        TEXT NOT NULL,
    summary        TEXT NOT NULL,
    ws_id          TEXT,
    ws_name        TEXT,
    affected_ids   TEXT NOT NULL DEFAULT '[]',
    -- Reads of one tool within one minute are one row.
    count          INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX ai_audit_ts ON ai_audit (ts DESC);
CREATE INDEX ai_audit_integration ON ai_audit (integration_id, ts DESC);
