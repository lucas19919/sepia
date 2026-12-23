-- Email (product.md, P9, PR 70): the messages of each thread an app files the firm's mailbox into. A thread is a record
-- of a type Sepia keeps, such as the Email pack's `Email`, and this holds its messages, read over IMAP or sent through
-- the outbox. Nobody reads this table directly: the engine's `thread` read gives a thread's messages only to someone who
-- may read the thread's record, so a message is at its thread's level, whatever that's raised to by what it links to.
--
-- `message_key` is the message's own id, without its angle brackets, and `refers_to` the ids it answers, from its
-- In-Reply-To and References, which is how a message finds its thread. `direction` is `in` for what came from outside
-- and `out` for what the firm sent, with `run_id` the action that sent it. `body` is what an outsider wrote, or what
-- was approved to go out, kept as text and only ever shown marked as untrusted. `thread_key` is the server's own id for
-- the thread, where it keeps threads, as JMAP's do: a message the server put in a thread joins it even when it names
-- nothing the thread holds.
CREATE TABLE IF NOT EXISTS sepia.email_messages (
    id bigserial PRIMARY KEY,
    system text NOT NULL,
    thread_type text NOT NULL,
    thread_id text NOT NULL,
    message_key text NOT NULL,
    refers_to text[] NOT NULL DEFAULT '{}',
    direction text NOT NULL,
    sender text,
    recipients text[] NOT NULL DEFAULT '{}',
    subject text,
    body text NOT NULL DEFAULT '',
    quoted boolean NOT NULL DEFAULT false,
    truncated boolean NOT NULL DEFAULT false,
    automatic boolean NOT NULL DEFAULT false,
    attachments integer NOT NULL DEFAULT 0,
    run_id bigint,
    sent_at timestamptz,
    read_at timestamptz NOT NULL DEFAULT now(),
    thread_key text,
    UNIQUE (system, message_key)
);
CREATE INDEX IF NOT EXISTS email_messages_thread ON sepia.email_messages (thread_type, thread_id, id);
CREATE INDEX IF NOT EXISTS email_messages_server_thread ON sepia.email_messages (system, thread_key);

-- Where a read of a mailbox got to, when it isn't an IMAP folder's UID: a JMAP account's state, as the connector gives it.
ALTER TABLE sepia.mail_inbox ADD COLUMN IF NOT EXISTS cursor text;
