-- The mail server Sepia runs (product.md, P43, PR 105): the firm's mailboxes on it, the app passwords people make for
-- their phones and mail apps, and the levels a mailbox gives the threads filed from it.
--
-- `managed_mailboxes` holds each mailbox Sepia keeps on the server. A personal one is a person's own (`owner`), made
-- when they're invited and suspended when they're deactivated; a shared one is read by the people whose role is in
-- `reader_roles` and who are cleared for its `level`, or by everyone cleared for its level when no role is named.
-- `state` is `due` until the server has it, then `active`, or `suspended`; `suspend_due` is a suspension the server
-- hasn't taken yet, tried again until it has. A personal mailbox's owner may share it with others in `shared_with`.
CREATE TABLE IF NOT EXISTS sepia.managed_mailboxes (
    address text PRIMARY KEY,
    kind text NOT NULL,
    owner text,
    level integer NOT NULL DEFAULT 0,
    reader_roles text[] NOT NULL DEFAULT '{}',
    shared_with text[] NOT NULL DEFAULT '{}',
    state text NOT NULL DEFAULT 'due',
    problem text,
    made_by text,
    made_at timestamptz NOT NULL DEFAULT now(),
    suspended_at timestamptz
);
CREATE INDEX IF NOT EXISTS managed_mailboxes_owner ON sepia.managed_mailboxes (owner);

-- An app password: only its id, its name and when it was made. The password is shown once, as it's made, and the server
-- keeps only its hash, under the id; Sepia keeps neither. One revoked, or taken away when its owner is deactivated, has
-- `revoked_at`.
CREATE TABLE IF NOT EXISTS sepia.mail_app_passwords (
    id text PRIMARY KEY,
    owner text NOT NULL,
    address text NOT NULL,
    name text NOT NULL,
    made_at timestamptz NOT NULL DEFAULT now(),
    revoked_at timestamptz,
    revoked_why text
);
CREATE INDEX IF NOT EXISTS mail_app_passwords_owner ON sepia.mail_app_passwords (owner);

-- The least a record's level may be, for a reason of Sepia's own, such as the mailbox a thread was filed from. `held`
-- means only some people may read it, such as a personal mailbox's owner: the record is then above everyone's
-- clearance to every read but the one that checks who it's held for, so nothing else lists, counts or finds it.
CREATE TABLE IF NOT EXISTS sepia.level_floors (
    object_type text NOT NULL,
    object_id text NOT NULL,
    why text NOT NULL,
    level integer NOT NULL DEFAULT 0,
    held boolean NOT NULL DEFAULT false,
    PRIMARY KEY (object_type, object_id, why)
);

-- Which of the server's mailboxes a message was read from, for a mail system that reads several.
ALTER TABLE sepia.email_messages ADD COLUMN IF NOT EXISTS mailbox text;
CREATE INDEX IF NOT EXISTS email_messages_mailbox ON sepia.email_messages (mailbox);
