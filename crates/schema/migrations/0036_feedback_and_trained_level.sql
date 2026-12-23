-- Fine-Tune Studio Phase 0: endpoint training clearance, copilot answer feedback, and widget session provenance.

ALTER TABLE sepia.ai_endpoints ADD COLUMN IF NOT EXISTS trained_level text;
ALTER TABLE sepia.ai_endpoints ADD COLUMN IF NOT EXISTS trained_compartments text[] NOT NULL DEFAULT '{}';

ALTER TABLE sepia.widgets ADD COLUMN IF NOT EXISTS session_id bigint;
CREATE INDEX IF NOT EXISTS widgets_by_session ON sepia.widgets (session_id);

CREATE TABLE IF NOT EXISTS sepia.session_feedback (
    id bigserial PRIMARY KEY,
    session_id bigint NOT NULL REFERENCES sepia.sessions(id) ON DELETE CASCADE,
    turn_n integer NOT NULL DEFAULT 1,
    actor_id text NOT NULL,
    rating text NOT NULL CHECK (rating IN ('right', 'wrong')),
    note text NOT NULL DEFAULT '',
    writer_level integer NOT NULL DEFAULT 0,
    writer_compartments text[] NOT NULL DEFAULT '{}',
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS session_feedback_by_session ON sepia.session_feedback (session_id, turn_n);
CREATE INDEX IF NOT EXISTS session_feedback_by_rating ON sepia.session_feedback (rating, created_at);
