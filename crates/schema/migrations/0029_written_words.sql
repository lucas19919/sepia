-- Words people write keep their writer's clearance (the security review of 2026-12-05, blockers 4 and 5 and a minor).
--
-- A case's question is read at its writer's clearance, in `question_level` and `question_compartments`. One still as
-- Sepia seeded it from a record's title is read at that record's level instead, and `question_about` names the record.
-- 1000 is unstamped: a case kept before this counts as written by its owner, at the owner's clearance now.
ALTER TABLE sepia.investigations ADD COLUMN IF NOT EXISTS question_level integer NOT NULL DEFAULT 1000;
ALTER TABLE sepia.investigations ADD COLUMN IF NOT EXISTS question_compartments text[] NOT NULL DEFAULT '{}';
ALTER TABLE sepia.investigations ADD COLUMN IF NOT EXISTS question_about text;
-- A closed piece of work's outcome, at the clearance of whoever closed it. Null for one closed before this, which is
-- read at the clearance of the note its closing wrote.
ALTER TABLE sepia.work_items ADD COLUMN IF NOT EXISTS outcome_level integer;
ALTER TABLE sepia.work_items ADD COLUMN IF NOT EXISTS outcome_compartments text[];
-- A list's title, at its writer's clearance, as a board's is. 1000 is unstamped, as for boards.
ALTER TABLE sepia.views ADD COLUMN IF NOT EXISTS writer_level integer NOT NULL DEFAULT 1000;
ALTER TABLE sepia.views ADD COLUMN IF NOT EXISTS writer_compartments text[] NOT NULL DEFAULT '{}';
