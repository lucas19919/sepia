-- Investigations: a case a person opens on the canvas, and what's kept with it. A case is kept as its question, the
-- records on its canvas with where each sits, and what it was opened from, never as what those records said, so
-- whoever opens it reads every record again at their own clearance. It's shared through `sepia.shares`, with kind
-- `investigation`, the way a list is.
CREATE TABLE IF NOT EXISTS sepia.investigations (
    id bigserial PRIMARY KEY,
    owner text NOT NULL,
    question text NOT NULL,
    started_from jsonb,
    canvas jsonb NOT NULL DEFAULT '{}',
    ended jsonb,
    opened_at timestamptz NOT NULL DEFAULT now(),
    saved_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS investigations_owner ON sepia.investigations (owner);
-- What's pinned to a case and what's written on it: a record, a group, a chain, a set, the copilot's answer, or a
-- note. Each is about the records in `about`, and is read at their level, as a comment is. A note about no record is
-- read at its writer's clearance when it was written, in `writer_level` and `writer_compartments`, and the copilot's
-- answer at what its reads needed. One taken off a case keeps its row, with `removed_at`, so the case's history still
-- says it was there.
CREATE TABLE IF NOT EXISTS sepia.case_items (
    id bigserial PRIMARY KEY,
    investigation bigint NOT NULL,
    kind text NOT NULL,
    about text[] NOT NULL DEFAULT '{}',
    body jsonb NOT NULL DEFAULT '{}',
    author text NOT NULL,
    writer_level integer,
    writer_compartments text[],
    created_at timestamptz NOT NULL DEFAULT now(),
    removed_at timestamptz
);
CREATE INDEX IF NOT EXISTS case_items_investigation ON sepia.case_items (investigation);
