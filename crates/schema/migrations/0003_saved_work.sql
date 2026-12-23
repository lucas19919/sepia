-- Saved work: who a list is shared with, what each person pinned to their Home, and the sets they carried into
-- Explore. A list is still a row of `sepia.views`, kept as its question. A share or a pin points at saved work by its
-- kind and id, so boards and investigations can use the same tables later. A set seen keeps only its definition, never
-- its records or how many it held, so it's read again at whoever's clearance it is when it's shown.
CREATE TABLE IF NOT EXISTS sepia.shares (
    id bigserial PRIMARY KEY,
    kind text NOT NULL,
    item bigint NOT NULL,
    person text REFERENCES sepia.actors (id),
    team_id text REFERENCES sepia.teams (id) ON DELETE CASCADE,
    shared_by text NOT NULL,
    shared_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS shares_item ON sepia.shares (kind, item);
CREATE INDEX IF NOT EXISTS shares_person ON sepia.shares (person);
CREATE TABLE IF NOT EXISTS sepia.pins (
    id bigserial PRIMARY KEY,
    actor text NOT NULL,
    kind text NOT NULL,
    item bigint NOT NULL,
    pinned_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS pins_actor ON sepia.pins (actor, kind, item);
CREATE TABLE IF NOT EXISTS sepia.sets_seen (
    id bigserial PRIMARY KEY,
    actor text NOT NULL,
    definition jsonb NOT NULL,
    came_from jsonb,
    at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS sets_seen_actor ON sepia.sets_seen (actor, at);
