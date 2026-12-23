-- Undo windows and agents in a record's notes (product.md, P22, PR 84).
--
-- An action a pack gives `delay_seconds` in app.yaml's `undo_windows` doesn't go ahead when it's cleared to: it waits
-- until `goes_at`, as a run still `pending` with no outgoing call yet, so it holds its action on its record as any
-- live run does. When the time is up it goes ahead as an approved run would, and `went_at` says when. Stopped before
-- then, it's `withdrawn`, nothing happens, and `stopped_by` and `stopped_at` say who stopped it and when. The run's
-- states are unchanged, so nothing that reads them has to learn new ones.
ALTER TABLE sepia.runs ADD COLUMN IF NOT EXISTS goes_at timestamptz;
ALTER TABLE sepia.runs ADD COLUMN IF NOT EXISTS went_at timestamptz;
ALTER TABLE sepia.runs ADD COLUMN IF NOT EXISTS stopped_by text;
ALTER TABLE sepia.runs ADD COLUMN IF NOT EXISTS stopped_at timestamptz;
CREATE INDEX IF NOT EXISTS runs_going_ahead ON sepia.runs (goes_at) WHERE state = 'pending' AND goes_at IS NOT NULL AND went_at IS NULL;

-- An agent mentioned in a record's notes answers there. Its answer is a comment by the agent: `text` is what it wrote,
-- with `[[n]]` where each number goes, `facts` says where each comes from, `answers` is the comment that asked, and
-- `session_id` the session that wrote it. `level` and `compartments` are what that session ran at: what both the agent
-- and the person who asked may read. A person's comment leaves them all empty.
ALTER TABLE sepia.comments ADD COLUMN IF NOT EXISTS answers bigint;
ALTER TABLE sepia.comments ADD COLUMN IF NOT EXISTS facts jsonb;
ALTER TABLE sepia.comments ADD COLUMN IF NOT EXISTS session_id bigint;
ALTER TABLE sepia.comments ADD COLUMN IF NOT EXISTS level integer;
ALTER TABLE sepia.comments ADD COLUMN IF NOT EXISTS compartments text[];

-- What wakes the agent: a piece of its work on the record, as a record that changed, for the comment that mentions
-- it (`comment_id`) and the person who wrote it (`asked_by`), whose clearance it answers within.
ALTER TABLE sepia.agent_work ADD COLUMN IF NOT EXISTS comment_id bigint;
ALTER TABLE sepia.agent_work ADD COLUMN IF NOT EXISTS asked_by text;
CREATE INDEX IF NOT EXISTS agent_work_comment ON sepia.agent_work (comment_id) WHERE comment_id IS NOT NULL;
