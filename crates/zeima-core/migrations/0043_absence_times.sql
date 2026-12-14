-- Timed absences: local wall-clock start and end ("HH:MM") of the first and last day. No checks across columns:
-- sync merges field groups from different devices and must never fail on the combination.
ALTER TABLE absence ADD COLUMN start_time TEXT
    CHECK (start_time IS NULL OR start_time GLOB '[01][0-9]:[0-5][0-9]' OR start_time GLOB '2[0-3]:[0-5][0-9]');
ALTER TABLE absence ADD COLUMN end_time TEXT
    CHECK (end_time IS NULL OR end_time GLOB '[01][0-9]:[0-5][0-9]' OR end_time GLOB '2[0-3]:[0-5][0-9]');
-- Times pulled before this version had no column: take them from what the server holds, or the next local change
-- would send empty ones over them. A state that is not JSON must not stop the app (CASE: checked before reading).
UPDATE OR IGNORE absence SET
    start_time = (SELECT json_extract(CASE WHEN json_valid(s.state) THEN s.state END, '$.fields.clock.v.startTime') FROM sync_state s
                  WHERE s.table_name = 'absence' AND s.row_id = absence.id),
    end_time = (SELECT json_extract(CASE WHEN json_valid(s.state) THEN s.state END, '$.fields.clock.v.endTime') FROM sync_state s
                WHERE s.table_name = 'absence' AND s.row_id = absence.id);
