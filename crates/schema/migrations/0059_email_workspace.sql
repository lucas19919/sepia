-- The email workspace (product.md, P44, PR 106): what a message is beyond its text, and a person's choice to show a
-- sender's images.
--
-- `email_messages` keeps a message's HTML as the mailbox gave it (cleaned again each time it's shown), who it was copied
-- to, its attachments by name, type and size, and what Sepia found in it: `instructions` when it reads as instructions
-- to whoever handles it, `lookalike` when its sender's domain is made to look like one the firm writes with.
ALTER TABLE sepia.email_messages ADD COLUMN IF NOT EXISTS html text;
ALTER TABLE sepia.email_messages ADD COLUMN IF NOT EXISTS cc text[] NOT NULL DEFAULT '{}';
ALTER TABLE sepia.email_messages ADD COLUMN IF NOT EXISTS files jsonb NOT NULL DEFAULT '[]';
ALTER TABLE sepia.email_messages ADD COLUMN IF NOT EXISTS warnings text[] NOT NULL DEFAULT '{}';

-- A sender whose remote images a person chose to always see ("Always for this sender"). Trackers stay blocked.
CREATE TABLE IF NOT EXISTS sepia.mail_image_senders (
    person_id text NOT NULL,
    sender text NOT NULL,
    made_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (person_id, sender)
);
