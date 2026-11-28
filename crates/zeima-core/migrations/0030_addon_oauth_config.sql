-- What the person entered for an add-on's accounts (their own app
-- registration): {"<provider id>": {"client_id": "...", "tenant": "..."}}.
-- Device-local like `addon`; the add-on does not see it.

ALTER TABLE addon ADD COLUMN oauth_config_json TEXT NOT NULL DEFAULT '{}';
