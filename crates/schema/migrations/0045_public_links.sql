-- Links for people outside (product.md, P21, PR 83): a link that opens one finalized record's signing page and nothing
-- else of Sepia, and a request form an app publishes, whose requests become records.
--
-- `public_links` holds each signing link. Its secret is never kept: the outbox makes it as it sends the email, and
-- keeps only its SHA-256 in `token_hash`, so the link can't be shown again or read from the store or the logs. Until
-- it's sent, `token_hash` is empty and the link opens nothing. `level` and `compartments` are what the page needs, the
-- clearance of the frozen document it shows, which is all the link's reader is cleared for. `address` is where the
-- link and its codes go. A code is kept only as `code_hash`; `wrong_codes` counts wrong tries, and five lock the link.
-- `signed_from` is the SHA-256 of the network address the signature came from, never the address itself.
CREATE TABLE IF NOT EXISTS sepia.public_links (
    id bigserial PRIMARY KEY,
    app text NOT NULL,
    name text NOT NULL,
    object_type text NOT NULL,
    object_id text NOT NULL,
    document_id text,
    document_sha256 text,
    token_hash text,
    signer_name text,
    address text NOT NULL,
    message text,
    level integer NOT NULL,
    compartments text[] NOT NULL DEFAULT '{}',
    made_by text NOT NULL,
    made_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    sent_at timestamptz,
    opened_at timestamptz,
    opens integer NOT NULL DEFAULT 0,
    code_hash text,
    code_sent_at timestamptz,
    codes_sent integer NOT NULL DEFAULT 0,
    wrong_codes integer NOT NULL DEFAULT 0,
    confirmed_at timestamptz,
    locked_at timestamptz,
    revoked_at timestamptz,
    revoked_by text,
    revoked_why text,
    signed_at timestamptz,
    signed_name text,
    signed_from text,
    signed_document_id text,
    signed_document_sha256 text,
    run_id bigint
);

CREATE INDEX IF NOT EXISTS public_links_token ON sepia.public_links (token_hash) WHERE token_hash IS NOT NULL;
CREATE INDEX IF NOT EXISTS public_links_record ON sepia.public_links (object_type, object_id);

-- What happened to a link, for its protocol: made, sent, opened, a code sent, a wrong code, confirmed, locked, signed,
-- revoked. `detail` never holds a secret, a code or a network address.
CREATE TABLE IF NOT EXISTS sepia.public_link_events (
    id bigserial PRIMARY KEY,
    link_id bigint NOT NULL,
    at timestamptz NOT NULL DEFAULT now(),
    event text NOT NULL,
    detail jsonb NOT NULL DEFAULT '{}'
);

CREATE INDEX IF NOT EXISTS public_link_events_link ON sepia.public_link_events (link_id, id);

-- The emails a link sends, for the outbox worker: the link itself (`link`), a code (`code`) and the signed document
-- (`signed`), through the mail system `system`. None holds the link or the code: the engine writes `subject` and
-- `body` with a `{link}` or `{code}` blank, and the worker makes the secret as it sends, fills it in, and keeps only its
-- hash. `app_url` is Sepia's own address, which the link starts with, and `document_id` a document sent with it.
CREATE TABLE IF NOT EXISTS sepia.public_messages (
    id bigserial PRIMARY KEY,
    link_id bigint NOT NULL,
    kind text NOT NULL,
    system text NOT NULL,
    app_url text NOT NULL,
    subject text NOT NULL,
    body text NOT NULL,
    document_id text,
    state text NOT NULL DEFAULT 'waiting',
    attempts integer NOT NULL DEFAULT 0,
    problem text,
    message_id text,
    created_at timestamptz NOT NULL DEFAULT now(),
    next_attempt timestamptz NOT NULL DEFAULT now(),
    sent_at timestamptz
);

CREATE INDEX IF NOT EXISTS public_messages_waiting ON sepia.public_messages (next_attempt) WHERE state = 'waiting';

-- An app's request form, while it's on. `slug` is the form's address, which isn't a secret: it's meant to be put on
-- the firm's website. `level` and `compartments` are what its action needs to run, all its requests are cleared for.
-- Turning a form off ends its row; turning it on again makes a new one, at a new address.
CREATE TABLE IF NOT EXISTS sepia.public_forms (
    id bigserial PRIMARY KEY,
    app text NOT NULL,
    name text NOT NULL,
    slug text NOT NULL,
    level integer NOT NULL,
    compartments text[] NOT NULL DEFAULT '{}',
    turned_on_by text NOT NULL,
    turned_on_at timestamptz NOT NULL DEFAULT now(),
    turned_off_by text,
    turned_off_at timestamptz
);

CREATE INDEX IF NOT EXISTS public_forms_slug ON sepia.public_forms (slug);
