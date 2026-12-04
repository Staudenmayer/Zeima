-- Manual override of the automatic archive rule (done for more than 7 days): NULL = automatic, 1 = archived,
-- 0 = kept visible. Reset to NULL whenever the status changes.
ALTER TABLE task ADD COLUMN archived INTEGER;
