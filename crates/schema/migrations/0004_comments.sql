-- People's comments on a record, and who each one mentions. A comment is read at the record's level: anyone who may
-- read the record reads its comments, so it keeps no clearance of its own. `object` is the record as `Type/id`, as it
-- was called when the comment was written. `mentions` holds the ids of the people it mentions, each checked when it was
-- written, and checked again whenever their Home reads it.
CREATE TABLE IF NOT EXISTS sepia.comments (
    id bigserial PRIMARY KEY,
    object text NOT NULL,
    author text NOT NULL,
    text text NOT NULL,
    mentions text[] NOT NULL DEFAULT '{}',
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS comments_object ON sepia.comments (object);
CREATE INDEX IF NOT EXISTS comments_mentions ON sepia.comments USING gin (mentions);
