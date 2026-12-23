-- What an agent, the copilot or an outside client needed and couldn't find in the model: a link, a value, a measure,
-- an action or a type. Each is kept at the clearance of whoever reported it (`level`, `compartments`), since what it
-- says may come from what they read, and it's shown only to someone with Build whose clearance covers that. `key`
-- groups the gaps that say the same thing: their kind, the type they're about, and the name they gave. The same
-- reporter saying it again counts in `times`, rather than adding a gap. `change` is the change to the model drafted
-- from it, and `set_aside_at` says someone with Build chose not to act on it.
CREATE TABLE IF NOT EXISTS sepia.gaps (
    id bigserial PRIMARY KEY,
    key text NOT NULL,
    kind text NOT NULL,
    object_type text,
    name text,
    object text,
    what text NOT NULL,
    why text NOT NULL,
    reported_by text NOT NULL,
    reporter_kind text NOT NULL,
    via text,
    level integer NOT NULL,
    compartments text[] NOT NULL DEFAULT '{}',
    times integer NOT NULL DEFAULT 1,
    reported_at timestamptz NOT NULL DEFAULT now(),
    last_reported_at timestamptz NOT NULL DEFAULT now(),
    change text,
    set_aside_at timestamptz,
    set_aside_by text
);
CREATE INDEX IF NOT EXISTS gaps_key ON sepia.gaps (key);
CREATE INDEX IF NOT EXISTS gaps_reported_by ON sepia.gaps (reported_by, key);
CREATE INDEX IF NOT EXISTS gaps_change ON sepia.gaps (change);
