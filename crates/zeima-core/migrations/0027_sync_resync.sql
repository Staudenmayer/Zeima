-- The rows of organization workspaces a full pull has delivered so far. When the server says that what the account may
-- see has changed, the device pulls everything again; once the last page is in, the organization's rows that did not
-- come are removed. Kept on disk, so a pass can be interrupted (and the app restarted) without losing track.
CREATE TABLE sync_seen (
    workspace_id TEXT NOT NULL,
    table_name   TEXT NOT NULL,
    row_id       TEXT NOT NULL,
    PRIMARY KEY (workspace_id, table_name, row_id)
);
