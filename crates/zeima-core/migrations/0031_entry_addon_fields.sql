-- What add-ons' entry fields put on a time entry, as JSON: {"<addon id>/<field>": {"value": "...", "label": "..."}}.
-- Synced as the string field `addonFields`.

ALTER TABLE time_entry ADD COLUMN addon_fields TEXT NULL;

-- An older app version kept the server's `addonFields` in `sync_state` without a column for it. Without this, the
-- next edit here would push "no fields" and remove them on every device.
UPDATE time_entry SET addon_fields = (
    SELECT json_extract(s.state, '$.fields.addonFields.v') FROM sync_state s
    WHERE s.table_name = 'time_entry' AND s.row_id = time_entry.id
);
