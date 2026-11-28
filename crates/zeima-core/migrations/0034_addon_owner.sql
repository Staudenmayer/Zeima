-- The Zeima account an add-on's connection belongs to (`<issuer origin>|<user id>`, as in `local_meta`
-- `addon_identity`). NULL: the device's own, not bound to an account. An owned add-on runs only while its owner is
-- signed in.
ALTER TABLE addon ADD COLUMN owner TEXT;

-- Consents (and what was handed over under them) belong to the account that gave them. Those given before this was
-- recorded cannot be attributed to anyone and are dropped: the person allows the organization again.
DROP TABLE addon_org_consent;
CREATE TABLE addon_org_consent (
    addon_id     TEXT NOT NULL REFERENCES addon (id) ON DELETE CASCADE,
    owner        TEXT NOT NULL,
    workspace_id TEXT NOT NULL,
    origin       TEXT NOT NULL,
    notes        INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (addon_id, owner, workspace_id)
);

DROP TABLE addon_org_linked;
CREATE TABLE addon_org_linked (
    addon_id     TEXT NOT NULL REFERENCES addon (id) ON DELETE CASCADE,
    owner        TEXT NOT NULL,
    workspace_id TEXT NOT NULL,
    entry_id     TEXT NOT NULL,
    removed      INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (addon_id, owner, workspace_id, entry_id)
);
