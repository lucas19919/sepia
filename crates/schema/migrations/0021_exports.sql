-- Saved work for people who never open Sepia (product.md, A5 and O9): a dossier shared with a person or a team, a
-- board's weekly digest, and a board embedded in another page.
--
-- A dossier's share is a row of `sepia.shares` with kind `dossier`, like every other kind's, naming its record in
-- `object` as `Type/id`, since a record's id isn't a number. Its `item` is 0. What's shared is the record's address,
-- so whoever opens it reads it again at their own clearance.
ALTER TABLE sepia.shares ADD COLUMN IF NOT EXISTS object text;
CREATE INDEX IF NOT EXISTS shares_object ON sepia.shares (kind, object);

-- A board's weekly digest, one row for each person it goes to. It's read as that person each week, never as whoever
-- set it up, and queued in `sepia.mail_messages` with kind `board` for the outbox worker to send.
CREATE TABLE IF NOT EXISTS sepia.digests (
    id bigserial PRIMARY KEY,
    kind text NOT NULL DEFAULT 'board',
    item bigint NOT NULL,
    person text NOT NULL REFERENCES sepia.actors (id) ON DELETE CASCADE,
    set_by text NOT NULL,
    set_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS digests_item ON sepia.digests (kind, item);

-- A board embedded in another page, by a link holding a secret of which only the hash is kept. Whoever is signed in to
-- Sepia in that browser reads it as themselves. Anyone else reads it as the embed itself, an account of its own cleared
-- for `level` and no compartments, which only reads. Stopping it keeps the row, for the record.
CREATE TABLE IF NOT EXISTS sepia.embeds (
    id bigserial PRIMARY KEY,
    board_id bigint NOT NULL,
    token_hash text NOT NULL UNIQUE,
    level integer NOT NULL,
    made_by text NOT NULL,
    made_at timestamptz NOT NULL DEFAULT now(),
    stopped_at timestamptz
);
CREATE INDEX IF NOT EXISTS embeds_board ON sepia.embeds (board_id);
