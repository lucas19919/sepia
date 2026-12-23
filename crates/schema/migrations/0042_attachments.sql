-- Attachments on any record (product.md, P18, PR 80): a file someone puts on a record's dossier, and the queue that
-- files documents into the firm's connected file store.
--
-- `attachment_files` holds the bytes of a document Sepia keeps itself, one row per document in `sepia.documents`, which
-- says its level, its compartments and the record it's on. Nobody reads this table directly: the engine's
-- `attachment_file` gives the bytes only to someone who may read the document and every record it's linked to, and the
-- outbox worker reads them only to file them. They're in the store, rather than in a folder beside the engine, because
-- the outbox worker is another program that shares only the store with it, and the store's backups then hold them too.
CREATE TABLE IF NOT EXISTS sepia.attachment_files (
    document_id text PRIMARY KEY REFERENCES sepia.documents (id) ON DELETE CASCADE,
    bytes bytea NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

-- A document waiting to be filed into the connected file store (`file_to_drive`), or filed, or given up on. The outbox
-- worker sends each through the store's `upload` operation, and tries again after 1, 5, 15 and 60 minutes before it's
-- `failed`, which Build's Data shows to whoever may manage, with a way to try again. `folder` is where it goes, worked
-- out from the firm's filing pattern when it was queued, so it's at the document's level and shown only with it.
CREATE TABLE IF NOT EXISTS sepia.filings (
    id bigserial PRIMARY KEY,
    document_id text NOT NULL REFERENCES sepia.documents (id) ON DELETE CASCADE,
    object_type text NOT NULL,
    object_id text NOT NULL,
    system text NOT NULL,
    folder text NOT NULL,
    name text NOT NULL,
    state text NOT NULL DEFAULT 'waiting',
    attempts integer NOT NULL DEFAULT 0,
    next_attempt timestamptz NOT NULL DEFAULT now(),
    problem text,
    path text,
    created_by text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    filed_at timestamptz
);

CREATE INDEX IF NOT EXISTS filings_due ON sepia.filings (next_attempt) WHERE state = 'waiting';
CREATE INDEX IF NOT EXISTS filings_by_document ON sepia.filings (document_id);
