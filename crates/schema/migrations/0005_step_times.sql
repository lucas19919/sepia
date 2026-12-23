-- When each step of an agent's session happened, so a person can open a record as it stood when the agent read it.
-- Steps from before this have no time, and only say what was read.
ALTER TABLE sepia.session_steps ADD COLUMN IF NOT EXISTS at timestamptz;
