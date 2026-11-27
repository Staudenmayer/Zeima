-- In organization workspaces the rows every device names itself (work settings, schedules, the country selection,
-- built-in absence types) got ids that left out the workspace and the person (repo/sync_ids.rs). They now include
-- both, and the server moved its rows there. The ids are derived with SHA-1, which SQLite does not have: the rows
-- here are moved right after the migrations (repo/sync_rekey.rs), once, while this flag is set.
INSERT OR REPLACE INTO local_meta (key, value) VALUES ('sync_rekey', '1');

-- Everything is pulled again, from the start.
DELETE FROM local_meta WHERE key IN ('sync_cursor', 'sync_epoch', 'sync_resync', 'sync_overtaken', 'sync_upgrade_at');
DELETE FROM sync_seen;
-- Work-time results may rest on rows that were mixed up.
DELETE FROM daily_summary;
