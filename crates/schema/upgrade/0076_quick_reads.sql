-- Indexes for a record's history and for what is new on Home, so both stay quick as the log of work grows. Only added.
--
-- A record's own history: every run, signal and agent's note on it, also the closed ones.
CREATE INDEX IF NOT EXISTS runs_on_a_record ON sepia.runs (object_type, object_id, id);
CREATE INDEX IF NOT EXISTS flags_on_a_record ON sepia.flags (object_type, object_id);
CREATE INDEX IF NOT EXISTS agent_notes_on_a_record ON sepia.agent_notes (object, id);
-- What happened since someone was last here, for Home.
CREATE INDEX IF NOT EXISTS runs_by_time ON sepia.runs (created_at);
CREATE INDEX IF NOT EXISTS approvals_by_time ON sepia.approvals (at);
CREATE INDEX IF NOT EXISTS work_events_by_time ON sepia.work_events (at);
CREATE INDEX IF NOT EXISTS flags_by_time ON sepia.flags (opened_at);
