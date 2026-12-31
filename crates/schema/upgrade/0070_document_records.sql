-- Documents as records. Only added.
--
-- What kind of document it is, one of the model's kinds, and who said so: `sepia` when its own name did, or the person
-- who did. A kind can raise what a reader needs for the document, and that's kept in its level and compartments.
ALTER TABLE sepia.documents ADD COLUMN IF NOT EXISTS kind text;
ALTER TABLE sepia.documents ADD COLUMN IF NOT EXISTS kind_by text;
-- When the records it names were last looked for. Empty when it's new, or says something else than it did.
ALTER TABLE sepia.documents ADD COLUMN IF NOT EXISTS named_at timestamptz;

-- The records a document names, which Sepia found by a number (`number`) or a name (`name`) of theirs, with the words
-- and the passage. They're kept apart from `document_links`: a document is hidden from whoever can't read all it's
-- linked to, so something found in it must never become a link by itself. A mention shows only to someone who may read
-- both. A person can say it's right (`accepted`) or not (`rejected`), and what they said is never looked for again.
CREATE TABLE IF NOT EXISTS sepia.document_mentions (
    document_id text NOT NULL REFERENCES sepia.documents(id) ON DELETE CASCADE,
    object_type text NOT NULL,
    object_id text NOT NULL,
    how text NOT NULL,
    property text NOT NULL,
    said text NOT NULL,
    chunk_index integer,
    page integer,
    state text NOT NULL DEFAULT 'found',
    decided_by text,
    decided_at timestamptz,
    found_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (document_id, object_type, object_id)
);
CREATE INDEX IF NOT EXISTS document_mentions_by_object ON sepia.document_mentions (object_type, object_id);
CREATE INDEX IF NOT EXISTS documents_to_name ON sepia.documents (created_at) WHERE named_at IS NULL;
