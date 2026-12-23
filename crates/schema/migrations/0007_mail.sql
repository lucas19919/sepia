-- Email from Sepia to people: each person's address and whether they want a daily digest, and every message waiting
-- to go, sent at most once. A message is rendered at its reader's clearance, capped at what the mail system may
-- receive, and keeps that clearance, so the outbox worker can check the reader is still cleared for it before it goes.
-- Mail an action sends, such as a reminder to a customer, goes through `sepia.outbox` like any other call.
CREATE TABLE IF NOT EXISTS sepia.mail_people (
    person text PRIMARY KEY REFERENCES sepia.actors (id) ON DELETE CASCADE,
    address text NOT NULL,
    digest boolean NOT NULL DEFAULT false,
    set_by text NOT NULL,
    set_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS sepia.mail_messages (
    id bigserial PRIMARY KEY,
    key text NOT NULL UNIQUE,
    person text NOT NULL,
    address text NOT NULL,
    system text NOT NULL,
    kind text NOT NULL,
    subject text,
    body text,
    level integer NOT NULL DEFAULT 0,
    compartments text[] NOT NULL DEFAULT '{}',
    state text NOT NULL DEFAULT 'waiting' CHECK (state IN ('waiting', 'sending', 'sent', 'failed', 'unknown', 'dropped')),
    attempts integer NOT NULL DEFAULT 0,
    next_attempt timestamptz NOT NULL DEFAULT now(),
    message_id text,
    problem text,
    created_at timestamptz NOT NULL DEFAULT now(),
    sent_at timestamptz
);
CREATE INDEX IF NOT EXISTS mail_messages_waiting ON sepia.mail_messages (next_attempt) WHERE state = 'waiting';
