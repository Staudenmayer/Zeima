-- Organizations whose time entries a person allowed an add-on to receive: the address (scheme://host:port) that
-- consent was given for and whether it includes the notes. Device-local like `addon`.

CREATE TABLE addon_org_consent (
    addon_id     TEXT NOT NULL REFERENCES addon (id) ON DELETE CASCADE,
    workspace_id TEXT NOT NULL,
    origin       TEXT NOT NULL,
    notes        INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (addon_id, workspace_id)
);

-- Organization entries an add-on was given with one of its fields on them: only about these (and about entries that
-- carry a field now) does it hear that a link was removed or the entry deleted, and may it look one up by id.
-- `removed`: it was told that the link is gone.
CREATE TABLE addon_org_linked (
    addon_id     TEXT NOT NULL REFERENCES addon (id) ON DELETE CASCADE,
    workspace_id TEXT NOT NULL,
    entry_id     TEXT NOT NULL,
    removed      INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (addon_id, workspace_id, entry_id)
);

-- When the add-on, or a yes/no setting of it, was last switched on (JSON object: `enabled` or `setting:<key>` to
-- unix ms). An add-on is not run while off, so it cannot notice this itself.
ALTER TABLE addon ADD COLUMN switched_on_json TEXT NOT NULL DEFAULT '{}';
