-- Click to quote (product.md, O2, PR 119). An action's input read from a document keeps the passage it was read from:
-- the document and its chunk, the quoted span as characters into the chunk's text, who read it (a rule, a model's agent
-- or a person) and how sure a model was. A correction keeps the run it corrects and the value that was read there.
-- Each row is read again through the guard, so a reader who may not read the document learns nothing of it. Only added.
CREATE TABLE IF NOT EXISTS sepia.run_quotes (
    run_id bigint NOT NULL,
    param text NOT NULL,
    document_id text NOT NULL,
    chunk_index integer NOT NULL,
    quote_start integer NOT NULL,
    quote_end integer NOT NULL,
    read_by_kind text NOT NULL,
    read_by text NOT NULL,
    model text,
    confidence real,
    corrects bigint,
    read_value jsonb,
    at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (run_id, param)
);
CREATE INDEX IF NOT EXISTS run_quotes_document ON sepia.run_quotes (document_id);
