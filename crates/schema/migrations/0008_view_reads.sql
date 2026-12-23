-- What a read of a governed view gave, for its audit line. A view can give a million rows, so the line keeps how many it
-- gave and a SHA-256 of their ids, and lists the ids themselves in `records` only when there are 1,000 or fewer.
ALTER TABLE sepia.audit ADD COLUMN IF NOT EXISTS disclosed jsonb;
