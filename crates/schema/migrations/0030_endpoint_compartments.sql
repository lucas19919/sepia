-- What reaches a model, and what an agent asks (the security review of 2026-12-05, findings 15 and 19).
--
-- A model endpoint has compartments as well as a highest level. A session on it reads with only the compartments both
-- its actor and the endpoint hold, so a compartment's values go only to an endpoint named for it. None by default.
ALTER TABLE sepia.ai_endpoints ADD COLUMN IF NOT EXISTS compartments text[] NOT NULL DEFAULT '{}';
-- A question an agent asks keeps the clearance it was written at, as a work item's title does, and its words are
-- withheld from anyone who doesn't hold that. A question from before this has none, and is withheld from everyone
-- below the top level.
ALTER TABLE sepia.questions ADD COLUMN IF NOT EXISTS writer_level integer;
ALTER TABLE sepia.questions ADD COLUMN IF NOT EXISTS writer_compartments text[];
