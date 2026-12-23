-- Near matches reviewed in Decisions, and undoing a merge (product.md, Decisions; plan Track 4).
--
-- A possible duplicate: two records of one type that Sepia thinks may be one, found by the worker after a sync and
-- without a model. `a_id` is the lower of the two ids. `reasons` says why, as what matched, never a value: each is
-- `{kind, property, how, weight}`, where kind is name, identifier or address, as the model declares them, and the score
-- is worked out from the weights, so a reader is only given the part of it they may read. `state` is open, confirmed,
-- rejected, undone once a confirmed merge is undone, or gone once the two no longer look alike or one is gone. A
-- rejected pair is remembered here and never suggested again.
CREATE TABLE IF NOT EXISTS sepia.duplicates (
    id bigserial PRIMARY KEY,
    object_type text NOT NULL,
    a_id text NOT NULL,
    b_id text NOT NULL,
    score real NOT NULL,
    reasons jsonb NOT NULL DEFAULT '[]',
    state text NOT NULL DEFAULT 'open',
    found_at timestamptz NOT NULL DEFAULT now(),
    found_sync bigint,
    seen_sync bigint,
    decided_by text,
    decided_at timestamptz,
    note text,
    UNIQUE (object_type, a_id, b_id)
);
CREATE INDEX IF NOT EXISTS duplicates_state ON sepia.duplicates (state, object_type);

-- Each time one record was folded into another, by the sync from an exact identity or by a person confirming a possible
-- duplicate: what's needed to undo it. `record` is the folded record's row as it was, `rows` its source rows, and
-- `links` its links, each saying whether the record it was folded into already had the same one. `from_level` is the
-- folded record's level, which the record it went into never drops below while they're one. An undone fold keeps its
-- row with who undid it, and the two records are then kept apart: neither the sync nor the suggestions join them again.
CREATE TABLE IF NOT EXISTS sepia.folds (
    id bigserial PRIMARY KEY,
    object_type text NOT NULL,
    from_id text NOT NULL,
    into_id text NOT NULL,
    sync_id bigint,
    folded_by text,
    folded_at timestamptz NOT NULL DEFAULT now(),
    duplicate bigint,
    from_level integer NOT NULL DEFAULT 0,
    into_level integer NOT NULL DEFAULT 0,
    record jsonb,
    rows text[] NOT NULL DEFAULT '{}',
    links jsonb NOT NULL DEFAULT '[]',
    undone_by text,
    undone_at timestamptz
);
CREATE INDEX IF NOT EXISTS folds_from ON sepia.folds (object_type, from_id);
CREATE INDEX IF NOT EXISTS folds_into ON sepia.folds (object_type, into_id);

-- A merge's level is the folded record's, which the record it's part of never drops below. A merge a person confirmed
-- says who and when. A sync's merge leaves both empty, and its time is its sync's.
ALTER TABLE sepia.merges ADD COLUMN IF NOT EXISTS level integer;
ALTER TABLE sepia.merges ADD COLUMN IF NOT EXISTS merged_by text;
ALTER TABLE sepia.merges ADD COLUMN IF NOT EXISTS merged_at timestamptz;

-- Who made a change that a person made in Sepia itself, such as merging two records or undoing a merge.
ALTER TABLE sepia.history ADD COLUMN IF NOT EXISTS actor text;
