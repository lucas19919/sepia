-- Email in: replies to mail Sepia sent, read back from the mail system's inbox by the outbox worker.
--
-- A reply answers a decision (`run_id`) when it names the message Sepia sent for it, by the id in its In-Reply-To or
-- References, which holds the outbox's key for that call. It's then read at the level of the work it answers: whoever
-- may see the decision reads it, and nobody else learns it exists. A reply that names nothing Sepia sent is held for a
-- person who may manage, at the mail system's level (`level`), and never matched by its sender's address.
--
-- `message_key` is the reply's own Message-ID, or the mailbox's place for it when it has none, so a reply is kept once
-- however often the mailbox is read. `sender` and `sent_to` are addresses, which may be a record's contact details,
-- so they're shown only to readers cleared for what the message was sent to.
CREATE TABLE IF NOT EXISTS sepia.mail_replies (
    id bigserial PRIMARY KEY,
    system text NOT NULL,
    message_key text NOT NULL,
    run_id bigint,
    object text,
    state text NOT NULL CHECK (state IN ('answered', 'held', 'dropped')),
    sender text,
    sent_to text,
    subject text,
    body text NOT NULL DEFAULT '',
    quoted boolean NOT NULL DEFAULT false,
    truncated boolean NOT NULL DEFAULT false,
    automatic boolean NOT NULL DEFAULT false,
    attachments integer NOT NULL DEFAULT 0,
    level integer NOT NULL DEFAULT 0,
    sent_at timestamptz,
    received_at timestamptz NOT NULL DEFAULT now(),
    handled_by text,
    handled_at timestamptz,
    UNIQUE (system, message_key)
);
CREATE INDEX IF NOT EXISTS mail_replies_run ON sepia.mail_replies (run_id) WHERE run_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS mail_replies_held ON sepia.mail_replies (system, id) WHERE state = 'held';
-- Where the worker got to in each mail system's inbox: the mailbox's UIDVALIDITY and the last UID it read.
CREATE TABLE IF NOT EXISTS sepia.mail_inbox (
    system text PRIMARY KEY,
    validity bigint,
    last_uid bigint,
    read_at timestamptz,
    problem text
);
-- A reply names the message it answers by the outbox's key.
CREATE INDEX IF NOT EXISTS outbox_key ON sepia.outbox (idempotency_key);
