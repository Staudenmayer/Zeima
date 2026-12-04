-- The global activity log filters by client and/or outcome and pages by (ts, id). 0038 has (ts) and
-- (integration_id, ts); these cover the full sort key.
CREATE INDEX ai_audit_integration_page ON ai_audit (integration_id, ts DESC, id DESC);
CREATE INDEX ai_audit_outcome_page ON ai_audit (outcome, ts DESC, id DESC);
CREATE INDEX ai_audit_page ON ai_audit (ts DESC, id DESC);
