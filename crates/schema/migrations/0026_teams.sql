-- Microsoft Teams (product.md, C4): the second carrier of Sepia's channels, through the Bot Framework. Who each person
-- is there, codes for linking themselves, and what's posted. See docs/teams.md.
--
-- A link is a person and their Azure AD object id in the firm's tenant. `teams_user` (the Bot Framework's id for them,
-- 29:...) and `conversation` (their one-to-one chat with Sepia) are filled in once they've written to Sepia, or once
-- Sepia has opened the chat, so it can write to them first.
CREATE TABLE IF NOT EXISTS sepia.teams_links (
    person text PRIMARY KEY REFERENCES sepia.actors (id) ON DELETE CASCADE,
    aad_object_id text NOT NULL UNIQUE,
    teams_user text,
    conversation text,
    digest boolean NOT NULL DEFAULT false,
    linked_by text NOT NULL,
    linked_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS sepia.teams_codes (
    code_hash text PRIMARY KEY,
    person text NOT NULL REFERENCES sepia.actors (id) ON DELETE CASCADE,
    ends_at timestamptz NOT NULL
);
-- Each message, posted at most once: its key is unique, and one that may have gone out is never posted again. `to_user`
-- is the AAD object id of the person it's for, or the channel's id for a shared channel (`channel`). `method` is send
-- (a new message) or update (replacing `replaces`, the message a press was on, in `conversation`). `activity` is the
-- id Teams gave the message once it was posted, which an answer to a question finds it by.
CREATE TABLE IF NOT EXISTS sepia.teams_messages (
    id bigserial PRIMARY KEY,
    key text NOT NULL UNIQUE,
    person text,
    to_user text NOT NULL,
    channel text,
    conversation text,
    replaces text,
    kind text NOT NULL,
    method text NOT NULL CHECK (method IN ('send', 'update')),
    body jsonb,
    level integer NOT NULL DEFAULT 0,
    compartments text[] NOT NULL DEFAULT '{}',
    state text NOT NULL DEFAULT 'waiting' CHECK (state IN ('preparing', 'waiting', 'sending', 'sent', 'failed', 'unknown', 'dropped')),
    attempts integer NOT NULL DEFAULT 0,
    next_attempt timestamptz NOT NULL DEFAULT now(),
    activity text,
    problem text,
    created_at timestamptz NOT NULL DEFAULT now(),
    sent_at timestamptz
);
CREATE INDEX IF NOT EXISTS teams_messages_waiting ON sepia.teams_messages (next_attempt) WHERE state = 'waiting';
CREATE INDEX IF NOT EXISTS teams_messages_activity ON sepia.teams_messages (activity, to_user);
