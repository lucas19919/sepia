-- When each person was last on Home, so Home can say what changed since. A visit is a run of opens close together:
-- `began` is when this one began, `latest` the latest open in it, and `previous` when the one before it ended, which
-- is what "since you were last here" counts from. It holds only times, never what was shown.
CREATE TABLE IF NOT EXISTS sepia.visits (
    actor text PRIMARY KEY,
    began timestamptz NOT NULL,
    latest timestamptz NOT NULL,
    previous timestamptz
);
