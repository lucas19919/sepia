-- Room an agent has earned (product.md, D6): one action it may run without a person, up to a limit, because a person
-- decided so from its record. `limits` holds an amount and a currency for each currency it may go alone in, and is
-- empty for an action that declares no amount, which then only goes alone within the agent's daily limit. `evidence`
-- is its record on that action as the person who gave the room read it: counts and decision numbers, never a value.
-- Room isn't changed once given. Taking it away, or giving more, ends it and keeps it here, so every change is on the
-- record.
CREATE TABLE IF NOT EXISTS sepia.agent_room (
    id bigserial PRIMARY KEY,
    agent text NOT NULL,
    object_type text NOT NULL,
    action text NOT NULL,
    limits jsonb NOT NULL DEFAULT '[]',
    evidence jsonb NOT NULL DEFAULT '{}',
    given_by text NOT NULL,
    given_at timestamptz NOT NULL DEFAULT now(),
    ended_by text,
    ended_at timestamptz
);
CREATE INDEX IF NOT EXISTS agent_room_by_agent ON sepia.agent_room (agent, object_type, action);
-- The room a run went ahead in without a person, if it did.
ALTER TABLE sepia.runs ADD COLUMN IF NOT EXISTS room_id bigint;
