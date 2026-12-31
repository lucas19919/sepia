-- Files read before anyone opens them, and quotes that keep their words. Only added.
--
-- Where reading each file of a file store stands: the record's last change it was read at (`seen`), and whether its text
-- was kept (`read`), it has none (`no_text`), it's over the size Sepia reads (`too_big`), it's to be tried again
-- (`waiting`, or `failed` once that has gone on for a while, which is tried daily), or it's gone from the store (`gone`),
-- which takes its text out of Sepia too. The text itself is kept as a document, at the record's level.
CREATE TABLE IF NOT EXISTS sepia.file_reads (
    object_type text NOT NULL,
    object_id text NOT NULL,
    seen bigint NOT NULL,
    state text NOT NULL,
    attempts integer NOT NULL DEFAULT 0,
    next_attempt timestamptz,
    problem text,
    at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (object_type, object_id)
);

-- A quote points at a passage of a document as it is now. When the document is read again and that passage says something
-- else, or is gone, the quote is given the passage as it was, with its page, and is shown from that. It's read by whoever
-- may read the document, like the passage it came from.
ALTER TABLE sepia.run_quotes ADD COLUMN IF NOT EXISTS passage text;
ALTER TABLE sepia.run_quotes ADD COLUMN IF NOT EXISTS passage_page integer;
