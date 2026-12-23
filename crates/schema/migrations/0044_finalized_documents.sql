-- Documents that are finalized (product.md, P19, PR 81): numbers without gaps, records frozen once they're final, and
-- the document each one was frozen with.
--
-- `sequences` holds the last number given in each run of numbers, such as `RE-2026-` for a pattern `RE-{YYYY}-{0000}`
-- in 2026. A number is taken in the same transaction that finalizes its record, by locking and moving this row on, so
-- two finalized at once wait for each other, and a finalizing that fails gives its number back by rolling back. A
-- draft never takes one.
CREATE TABLE IF NOT EXISTS sepia.sequences (
    scope text PRIMARY KEY,
    pattern text NOT NULL,
    last bigint NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now()
);

-- A record that's finalized, and the records that are parts of it, such as its lines. `frozen_sha256` is the SHA-256
-- of `snapshot`, what the record and its parts held when it was frozen, written out with its keys in order; the
-- document rendered from it is `document_id`, whose bytes are in `sepia.attachment_files` and whose own SHA-256 is
-- `document_sha256`. A part has no snapshot of its own: `part_of_type` and `part_of_id` name what it's part of.
--
-- The engine refuses any action on a frozen record but the corrections its pack declares, such as recording a payment
-- or issuing a credit note, and any action at all on a part. Nothing updates or deletes these rows.
CREATE TABLE IF NOT EXISTS sepia.frozen_records (
    object_type text NOT NULL,
    object_id text NOT NULL,
    part_of_type text,
    part_of_id text,
    number text,
    frozen_at timestamptz NOT NULL DEFAULT now(),
    frozen_by text NOT NULL,
    run_id bigint,
    frozen_sha256 text NOT NULL,
    snapshot jsonb,
    document_id text,
    document_sha256 text,
    PRIMARY KEY (object_type, object_id)
);

CREATE INDEX IF NOT EXISTS frozen_records_parts ON sepia.frozen_records (part_of_type, part_of_id) WHERE part_of_id IS NOT NULL;
