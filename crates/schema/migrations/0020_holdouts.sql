-- An agent's holdout: the share of its items it leaves alone, chosen at random, so the difference between what it
-- worked and what it left is its effect (product.md, A8). `holdout` on the agent is that setting, as
-- {"share": 0.2, "measure": "Type.metric"}: the share and the measure its value is judged by. Empty means no holdout.
ALTER TABLE sepia.agents ADD COLUMN IF NOT EXISTS holdout jsonb;

-- Each item an agent met while it had a holdout, and which group it fell in, chosen when the agent first met it and
-- never changed. A record stays in the group it first fell in, whichever of its signals the agent meets later.
-- `level` and `compartments` are what reading the item needs: its signal's, or its type's when it came without one.
CREATE TABLE IF NOT EXISTS sepia.holdouts (
    id bigserial PRIMARY KEY,
    agent text NOT NULL,
    object_type text NOT NULL,
    object_id text NOT NULL,
    flag_id bigint,
    held_out boolean NOT NULL,
    share double precision NOT NULL,
    level integer NOT NULL,
    compartments text[] NOT NULL DEFAULT '{}',
    chosen_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (agent, flag_id)
);
CREATE INDEX IF NOT EXISTS holdouts_record ON sepia.holdouts (agent, object_type, object_id);
