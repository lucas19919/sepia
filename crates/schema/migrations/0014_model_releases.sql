-- Each version of the model as it was published, numbered from 1, so a published change can be rolled back to the
-- version before it. A row keeps the model's own files whole: its ontology, bindings, the profiles of the systems it
-- calls, and its review. A version Sepia was running before this table existed gets its row the first time a change
-- is published over it. A rollback publishes an earlier version's files again under the next number, with
-- `rolls_back_to` naming the version it brings back, so every version stays on the record.
CREATE TABLE IF NOT EXISTS sepia.model_releases (
    number integer PRIMARY KEY,
    version text NOT NULL,
    change text,
    kind text NOT NULL,
    published_by text,
    published_at timestamptz NOT NULL DEFAULT now(),
    ontology text NOT NULL,
    bindings text NOT NULL,
    connectors jsonb NOT NULL DEFAULT '[]',
    review jsonb NOT NULL DEFAULT '{}',
    rolls_back_to integer,
    reason text
);
CREATE INDEX IF NOT EXISTS model_releases_version ON sepia.model_releases (version);
-- Who started a change, and at what clearance, so the words they described it in are read at their clearance, as a
-- note tied to no record is. A change Sepia starts on its own, or one from the command line, has none.
ALTER TABLE sepia.onboardings ADD COLUMN IF NOT EXISTS started_by text;
ALTER TABLE sepia.onboardings ADD COLUMN IF NOT EXISTS started_level integer;
ALTER TABLE sepia.onboardings ADD COLUMN IF NOT EXISTS started_compartments text[];
