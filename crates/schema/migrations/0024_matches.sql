-- Possible matches across types, confirmed as links (plan Track 4, "Matching across types", Lucas 2026-11-30).
--
-- A possible match: a record of one type that may be about a record of another, such as a list entry and a company,
-- through a link the model matches on an identifier, where the identifiers didn't match exactly. The worker suggests it
-- after a sync, without a model. `link` is the link declared on `from_type`, and `reasons` says what matched, never a
-- value, each `{kind, side, property, how, weight}`, so a reader is only given the part they may read. `state` is
-- open, confirmed, rejected, or gone once the two no longer look alike or one is gone. A rejected pair is remembered and
-- never suggested again.
--
-- A confirmed match is a link: the row in `sepia.links` it made stays while the match is confirmed, whatever the sync
-- reads, and `decided_by` and `note` say who confirmed it and why.
CREATE TABLE IF NOT EXISTS sepia.matches (
    id bigserial PRIMARY KEY,
    from_type text NOT NULL,
    link text NOT NULL,
    from_id text NOT NULL,
    to_type text NOT NULL,
    to_id text NOT NULL,
    score real NOT NULL,
    reasons jsonb NOT NULL DEFAULT '[]',
    state text NOT NULL DEFAULT 'open',
    found_at timestamptz NOT NULL DEFAULT now(),
    found_sync bigint,
    seen_sync bigint,
    decided_by text,
    decided_at timestamptz,
    note text,
    UNIQUE (from_type, link, from_id, to_id)
);
CREATE INDEX IF NOT EXISTS matches_state ON sepia.matches (state, from_type);
CREATE INDEX IF NOT EXISTS matches_to ON sepia.matches (to_type, to_id);
