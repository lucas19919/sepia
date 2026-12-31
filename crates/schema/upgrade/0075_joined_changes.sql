-- What joined a change after it was started. Only added.
--
-- One change is open at a time for what people ask of the model, so a source connected or a change described while one
-- waits joins it. Each entry says what was asked, by whom and at what clearance, and whether it's waiting, in the change
-- or drafted. The first of a round keeps the draft as it was before, so what joined can be left out again.
ALTER TABLE sepia.onboardings ADD COLUMN IF NOT EXISTS joined jsonb NOT NULL DEFAULT '[]';
