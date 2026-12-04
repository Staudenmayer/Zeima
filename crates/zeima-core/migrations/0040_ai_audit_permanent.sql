-- The activity log is permanent and global: it survives deleting an integration, so each row carries the client's
-- name and kind as they were when the call was recorded (renaming later does not rewrite history).
ALTER TABLE ai_audit ADD COLUMN integration_name TEXT NOT NULL DEFAULT '';
ALTER TABLE ai_audit ADD COLUMN client_kind TEXT NOT NULL DEFAULT '';

UPDATE ai_audit
SET integration_name = COALESCE((SELECT name FROM ai_integration WHERE id = ai_audit.integration_id), ''),
    client_kind      = COALESCE((SELECT client FROM ai_integration WHERE id = ai_audit.integration_id), '');
