-- Discord, the second carrier of Sepia's channels (product.md C3, plan Track 6). The same three tables as Slack's: who
-- each person is there, codes for linking themselves, and what's posted, at most once by its key. See docs/discord.md.
--
-- A Discord user's id is the same in every server, so a link is a person and their user, with no server beside it.
-- `discord_messages` keeps whom a post was read for and at what clearance, and checks that again before it goes, as
-- Slack's does. `method` is `create` for a new message or `edit` for one Sepia already posted, which `edits` names
-- in `at_channel`. Once sent, `at_channel` and `message_id` say where it is, so a press or a reply can be matched to it.
--
-- `discord_interactions` holds the id of every interaction Discord sent, so one sent again is refused.
CREATE TABLE IF NOT EXISTS sepia.discord_links (
    person text PRIMARY KEY REFERENCES sepia.actors (id) ON DELETE CASCADE,
    discord_user text NOT NULL UNIQUE,
    digest boolean NOT NULL DEFAULT false,
    linked_by text NOT NULL,
    linked_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS sepia.discord_codes (
    code_hash text PRIMARY KEY,
    person text NOT NULL REFERENCES sepia.actors (id) ON DELETE CASCADE,
    ends_at timestamptz NOT NULL
);
CREATE TABLE IF NOT EXISTS sepia.discord_messages (
    id bigserial PRIMARY KEY,
    key text NOT NULL UNIQUE,
    person text,
    discord_user text NOT NULL,
    channel text,
    kind text NOT NULL,
    method text NOT NULL CHECK (method IN ('create', 'edit')),
    body jsonb,
    level integer NOT NULL DEFAULT 0,
    compartments text[] NOT NULL DEFAULT '{}',
    state text NOT NULL DEFAULT 'waiting' CHECK (state IN ('preparing', 'waiting', 'sending', 'sent', 'failed', 'unknown', 'dropped')),
    attempts integer NOT NULL DEFAULT 0,
    next_attempt timestamptz NOT NULL DEFAULT now(),
    edits text,
    at_channel text,
    message_id text,
    problem text,
    created_at timestamptz NOT NULL DEFAULT now(),
    sent_at timestamptz
);
CREATE INDEX IF NOT EXISTS discord_messages_waiting ON sepia.discord_messages (next_attempt) WHERE state = 'waiting';
CREATE INDEX IF NOT EXISTS discord_messages_sent ON sepia.discord_messages (message_id) WHERE state = 'sent';
CREATE TABLE IF NOT EXISTS sepia.discord_interactions (
    id text PRIMARY KEY,
    seen_at timestamptz NOT NULL DEFAULT now()
);
