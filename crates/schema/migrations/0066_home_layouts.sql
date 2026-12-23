-- How each person has arranged Home: its tiles in order, each with its size, as they left it, so it follows them to any
-- device. With no row it's Sepia's own arrangement. Only added.
CREATE TABLE IF NOT EXISTS sepia.home_layouts (
    person text PRIMARY KEY REFERENCES sepia.actors (id) ON DELETE CASCADE,
    tiles jsonb NOT NULL,
    set_at timestamptz NOT NULL DEFAULT now()
);

-- The files brought in lately, newest first, are read from their runs, on Home and in Build's Sources.
CREATE INDEX IF NOT EXISTS runs_imported ON sepia.runs (imported, object_type, created_at) WHERE imported IS NOT NULL;
