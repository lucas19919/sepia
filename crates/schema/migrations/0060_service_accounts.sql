-- Build's External tools (product.md, P45, PR 108). A service account made there for a BI tool keeps the name a person
-- gave it, who made it and when, beside its row in `sepia.actors`, which keeps its clearance and its secret's hash. An
-- account made from the command line has no row here, and is shown by its id. Only added.
CREATE TABLE IF NOT EXISTS sepia.service_accounts (
    actor_id text PRIMARY KEY,
    name text NOT NULL,
    made_by text NOT NULL,
    made_at timestamptz NOT NULL DEFAULT now()
);
