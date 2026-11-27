-- A change not sent yet belongs to the account (`<api>|<user id>|<token issuer>`) that made it. When another account takes over the
-- device, its predecessor's unsent changes are held: never sent for anyone else, sent once their account is back.
-- NULL: the change belongs to the account syncing now.
ALTER TABLE change_log ADD COLUMN held_for TEXT;
-- A change the server asked to send later (unix ms). Until then it and later changes of the same row wait.
ALTER TABLE change_log ADD COLUMN retry_at INTEGER;

-- Rows a full pull removed or hid because the account may no longer see them. Nothing done to such a row here is sent;
-- the entry goes when the server delivers the row again.
CREATE TABLE sync_pruned (
    workspace_id TEXT NOT NULL,
    table_name   TEXT NOT NULL,
    row_id       TEXT NOT NULL,
    PRIMARY KEY (workspace_id, table_name, row_id)
);
