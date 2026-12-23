-- An agent's known world: the types it has discovered, so its next run starts with their tools (product.md, G5). Each
-- row says when it first discovered the type and in which session, and when and in which session it last used it, so a
-- type it hasn't used for a while drops out. It holds only type names and times, never what was read, and it's read
-- again at the agent's clearance each time, so a type it can't read any more drops out at once.
CREATE TABLE IF NOT EXISTS sepia.known_types (
    actor_id text NOT NULL,
    type text NOT NULL,
    discovered_at timestamptz NOT NULL DEFAULT now(),
    discovered_in bigint,
    last_used_at timestamptz NOT NULL DEFAULT now(),
    last_used_in bigint,
    uses integer NOT NULL DEFAULT 0,
    PRIMARY KEY (actor_id, type)
);
