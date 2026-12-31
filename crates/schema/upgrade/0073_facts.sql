-- What documents say about records, and the other names a record goes by. Only added.
--
-- A fact is one value a document states of a record it's filed on or names: which property, the value as the property
-- holds it, the document's own words and where they are. `property` is empty when the model has no place for it, and
-- `label` is what the document calls it. `read_by` is `sepia` for what was read on this machine, or the model that read
-- it, with how sure it was. `valid_from` and `valid_to` are the days the document says it holds, and `said_on` the
-- document's own date.
--
-- `stands` is how it compares with the record now, worked out again whenever the record changes: `same`, `differs`,
-- `new` (the record has none), `past` (a later document says it too, or its time is over), `later` (its time hasn't
-- come) or `unsure` (the two can't be compared). `state` is what a person made of it: `found` until someone says,
-- `accepted` when they used it, through the action in `run_id`, `kept` when the record's own value stays, and
-- `rejected` when it isn't about this record.
--
-- A fact shows only to someone who may read the document, the record and the property.
CREATE TABLE IF NOT EXISTS sepia.facts (
    id bigserial PRIMARY KEY,
    document_id text NOT NULL REFERENCES sepia.documents(id) ON DELETE CASCADE,
    object_type text NOT NULL,
    object_id text NOT NULL,
    property text,
    label text NOT NULL,
    value jsonb NOT NULL,
    said text NOT NULL,
    chunk_index integer,
    quote_start integer,
    quote_end integer,
    page integer,
    read_by text NOT NULL DEFAULT 'sepia',
    confidence real,
    valid_from date,
    valid_to date,
    said_on date,
    stands text NOT NULL DEFAULT 'unsure',
    state text NOT NULL DEFAULT 'found',
    decided_by text,
    decided_at timestamptz,
    run_id bigint,
    found_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS facts_by_document ON sepia.facts (document_id);
CREATE INDEX IF NOT EXISTS facts_by_object ON sepia.facts (object_type, object_id, property);
CREATE INDEX IF NOT EXISTS facts_to_decide ON sepia.facts (found_at) WHERE state = 'found' AND stands IN ('differs', 'new');
CREATE INDEX IF NOT EXISTS facts_without_a_place ON sepia.facts (object_type, label) WHERE property IS NULL;

-- When a document was last read for what it says, and the model that read it, if one did.
ALTER TABLE sepia.documents ADD COLUMN IF NOT EXISTS facts_at timestamptz;
ALTER TABLE sepia.documents ADD COLUMN IF NOT EXISTS facts_model text;
CREATE INDEX IF NOT EXISTS documents_to_read_for_facts ON sepia.documents (created_at) WHERE facts_at IS NULL;

-- The other names a record goes by, such as what a customer's own letters call it. Documents that use one name the
-- record, and search finds it by it. A name shows to whoever may read the record's title.
CREATE TABLE IF NOT EXISTS sepia.aliases (
    object_type text NOT NULL,
    object_id text NOT NULL,
    name text NOT NULL,
    added_by text NOT NULL,
    added_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (object_type, object_id, name)
);
