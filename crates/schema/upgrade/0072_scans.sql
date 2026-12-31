-- Scans. Only added.
--
-- The documents that have pages which are only a picture of text, and whether the worker has read them: `waiting` until it
-- has, then `read`, `failed` once it has stopped trying, or `none` where it looked and there were no such pages. `bytes` is
-- the file itself, only while it's waiting and only where nothing else keeps it, as for a file that came by email. What's
-- read is kept as the document's passages, never here, and `sha256` says which file it was read from.
CREATE TABLE IF NOT EXISTS sepia.scans (
    document_id text PRIMARY KEY REFERENCES sepia.documents(id) ON DELETE CASCADE,
    sha256 text NOT NULL,
    state text NOT NULL DEFAULT 'waiting',
    bytes bytea,
    model text,
    attempts integer NOT NULL DEFAULT 0,
    next_attempt timestamptz NOT NULL DEFAULT now(),
    problem text,
    at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS scans_waiting ON sepia.scans (next_attempt) WHERE state = 'waiting';
