-- Erasing a person under the GDPR, keeping what GoBD retains (product.md, P36, PR 98).
--
-- A request is started from a record's dossier by someone cleared for everything, and waits in Decisions until another
-- such person approves it (`state`: `asked`, then `done`, `declined` or `withdrawn`). `asked_on` and `asked_how` are
-- when and how the person asked, which the law's month to answer counts from. Approved, it runs in one transaction:
-- the properties the model marks `personal` are blanked on the record, the records that belong to it, and every
-- version of their history; their notes, attachments and search entries go. Records frozen under GoBD
-- (`sepia.frozen_records`) are kept as they are, with their documents, and listed in `kept`; `kept_until` is when the
-- last one's retention ends, eight years after the end of the year it was finalized (§ 147 AO). From then on Decisions
-- offers to erase them too, and `kept_erased_at` says when that was done.
--
-- `certificate` counts and addresses what was erased, never the values, and is the same as the line it put on the
-- audit log, `audit_id`. The audit log itself is never changed.
CREATE TABLE IF NOT EXISTS sepia.erasure_requests (
    id bigserial PRIMARY KEY,
    object_type text NOT NULL,
    object_id text NOT NULL,
    asked_on date NOT NULL,
    asked_how text NOT NULL,
    state text NOT NULL DEFAULT 'asked',
    started_by text NOT NULL,
    started_at timestamptz NOT NULL DEFAULT now(),
    decided_by text,
    decided_at timestamptz,
    note text,
    certificate jsonb,
    audit_id bigint,
    kept jsonb NOT NULL DEFAULT '[]'::jsonb,
    kept_until date,
    kept_erased_by text,
    kept_erased_at timestamptz,
    kept_audit_id bigint
);

CREATE INDEX IF NOT EXISTS erasure_requests_by_object ON sepia.erasure_requests (object_type, object_id);
CREATE INDEX IF NOT EXISTS erasure_requests_waiting ON sepia.erasure_requests (state) WHERE state = 'asked';

-- Each record an erasure blanked, and which of its properties, so its dossier says Erased where the values were, as of
-- any date too.
CREATE TABLE IF NOT EXISTS sepia.erased_records (
    object_type text NOT NULL,
    object_id text NOT NULL,
    request_id bigint NOT NULL REFERENCES sepia.erasure_requests (id),
    properties text[] NOT NULL,
    erased_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (object_type, object_id, request_id)
);
