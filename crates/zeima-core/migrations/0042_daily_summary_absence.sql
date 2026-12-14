-- Cached work days lack the scheduled and absence time: compute them again.
DELETE FROM daily_summary;
