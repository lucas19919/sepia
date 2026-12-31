-- Search over what documents and email say, by words and by meaning. Only added.
--
-- `section` is the heading a document's passage is under, as the extractor found it. `about` says which document the
-- passage is from: its title and file name, how it opens and the section. It goes into the passage's vector, and its
-- words count for the passage too, so a contract's clause is found by whose contract it is. Both are at the document's
-- level, like the passage. Every write of a document fills `about`, and the next sync fills it for what's already there.
ALTER TABLE sepia.document_chunks ADD COLUMN IF NOT EXISTS section text;
ALTER TABLE sepia.document_chunks ADD COLUMN IF NOT EXISTS about text;
ALTER TABLE sepia.document_chunks ADD COLUMN IF NOT EXISTS about_words tsvector;
CREATE INDEX IF NOT EXISTS document_chunks_about_words ON sepia.document_chunks USING gin (about_words);

-- The passages of each email message: where in its `body` each one is, its words and its vector. The text itself stays
-- in `email_messages`, and goes from here when the message does. Like the message, a passage is read only by someone
-- who may read the thread's record. `about` is the message's subject, where whoever reads the thread may read that.
CREATE TABLE IF NOT EXISTS sepia.message_passages (
    id bigserial PRIMARY KEY,
    message_id bigint NOT NULL REFERENCES sepia.email_messages (id) ON DELETE CASCADE,
    part integer NOT NULL,
    char_start integer NOT NULL,
    char_end integer NOT NULL,
    words tsvector NOT NULL,
    about text,
    about_words tsvector,
    embedding vector(384),
    embedded_with text,
    UNIQUE (message_id, part)
);
CREATE INDEX IF NOT EXISTS message_passages_words ON sepia.message_passages USING gin (words);
CREATE INDEX IF NOT EXISTS message_passages_about_words ON sepia.message_passages USING gin (about_words);
CREATE INDEX IF NOT EXISTS message_passages_embedding ON sepia.message_passages USING hnsw (embedding vector_cosine_ops);
