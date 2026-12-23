-- PDFs dropped where spreadsheets are (product.md, P24 and O2, PR 126). A dropped file is a document like any other, kept
-- at a level from the start, and this is what Sepia read of it: the type it holds one of, what fills each input of that
-- type's create action with the passage it was read from, and where it stands. Nothing in it is a record until a person
-- accepts it. `card` groups the files sent to Decisions together, `run_id` is the run that made the record, and
-- `object_id` the record. What was read goes when its document goes. Only added.
CREATE TABLE IF NOT EXISTS sepia.dropped_files (
    id bigserial PRIMARY KEY,
    document_id text NOT NULL UNIQUE REFERENCES sepia.documents(id) ON DELETE CASCADE,
    dropped_by text NOT NULL,
    dropped_on text,
    dropped_at timestamptz NOT NULL DEFAULT now(),
    state text NOT NULL DEFAULT 'reading',
    why text,
    object_type text,
    action text,
    fields jsonb NOT NULL DEFAULT '{}'::jsonb,
    read_at timestamptz,
    card bigint,
    sent_at timestamptz,
    run_id bigint,
    object_id text,
    made_at timestamptz
);
CREATE INDEX IF NOT EXISTS dropped_files_by_person ON sepia.dropped_files (dropped_by) WHERE made_at IS NULL;
CREATE INDEX IF NOT EXISTS dropped_files_sent ON sepia.dropped_files (card) WHERE sent_at IS NOT NULL AND made_at IS NULL;
CREATE INDEX IF NOT EXISTS dropped_files_by_run ON sepia.dropped_files (run_id);
