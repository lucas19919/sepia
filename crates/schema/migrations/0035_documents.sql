-- Semantic document engine: extracted documents, object links, and citation-indexed chunks.

CREATE TABLE IF NOT EXISTS sepia.documents (
    id text PRIMARY KEY,
    source text NOT NULL,
    filename text NOT NULL,
    mime_type text NOT NULL DEFAULT 'application/octet-stream',
    sha256 text NOT NULL,
    page_count integer NOT NULL DEFAULT 1,
    byte_size bigint NOT NULL DEFAULT 0,
    level integer NOT NULL DEFAULT 0,
    compartments text[] NOT NULL DEFAULT '{}',
    title text NOT NULL DEFAULT '',
    reply_id bigint,
    metadata jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_by text NOT NULL DEFAULT 'sepia',
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS documents_by_sha ON sepia.documents (sha256);
CREATE INDEX IF NOT EXISTS documents_by_reply ON sepia.documents (reply_id);
CREATE INDEX IF NOT EXISTS documents_by_level ON sepia.documents (level);

CREATE TABLE IF NOT EXISTS sepia.document_links (
    document_id text NOT NULL REFERENCES sepia.documents(id) ON DELETE CASCADE,
    object_type text NOT NULL,
    object_id text NOT NULL,
    role text NOT NULL DEFAULT 'attachment',
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (document_id, object_type, object_id)
);

CREATE INDEX IF NOT EXISTS document_links_by_object ON sepia.document_links (object_type, object_id);

CREATE TABLE IF NOT EXISTS sepia.document_chunks (
    id bigserial PRIMARY KEY,
    document_id text NOT NULL REFERENCES sepia.documents(id) ON DELETE CASCADE,
    chunk_index integer NOT NULL,
    page integer NOT NULL DEFAULT 1,
    char_start integer NOT NULL DEFAULT 0,
    char_end integer NOT NULL DEFAULT 0,
    text text NOT NULL,
    words tsvector GENERATED ALWAYS AS (
        to_tsvector('simple'::regconfig, text) ||
        to_tsvector('english'::regconfig, text) ||
        to_tsvector('german'::regconfig, text)
    ) STORED,
    embedding vector(384),
    embedded_with text
);

CREATE INDEX IF NOT EXISTS document_chunks_by_doc ON sepia.document_chunks (document_id, chunk_index);
CREATE INDEX IF NOT EXISTS document_chunks_words ON sepia.document_chunks USING gin (words);
CREATE INDEX IF NOT EXISTS document_chunks_embedding ON sepia.document_chunks USING hnsw (embedding vector_cosine_ops);
