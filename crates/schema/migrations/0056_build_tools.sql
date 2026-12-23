-- Build as tools (product.md, P41, PR 103). Three things the tools need, each only added.
--
-- `sepia.seal_links`: a sealing link `start_connect` makes, for a person to type a source's login into Sepia
-- themselves, so no login ever passes through the AI that asked. Only the link's token's hash is kept. A link names
-- the source, its connector and the system on Connect's board it signs in to, who asked and through what (`mcp`,
-- `copilot`, `api` or Sepia's own screens) and as which client, when it ends (15 minutes after it was made), and when
-- and by whom it was used or cancelled. It works once: `used_at` is set when its login is sealed.
CREATE TABLE IF NOT EXISTS sepia.seal_links (
    token_hash text PRIMARY KEY,
    source text NOT NULL,
    connector text NOT NULL,
    system text NOT NULL,
    preset text,
    asked_by text NOT NULL,
    asked_through text,
    asked_client text,
    made_at timestamptz NOT NULL DEFAULT now(),
    ends_at timestamptz NOT NULL,
    used_at timestamptz,
    used_by text,
    cancelled_at timestamptz
);
CREATE INDEX IF NOT EXISTS seal_links_asked_by ON sepia.seal_links (asked_by, made_at DESC);

-- `sepia.ai_tokens`: the tokens a person makes in Settings' Me for their own AI, each named for the client it's given
-- to. A token acts as its person, at their clearance as it stands, and every call is on the audit log as them. Only its
-- hash is kept; it's shown once. Revoking one, or the person being deactivated, ends it at once.
CREATE TABLE IF NOT EXISTS sepia.ai_tokens (
    id bigserial PRIMARY KEY,
    actor_id text NOT NULL,
    name text NOT NULL,
    token_hash text NOT NULL,
    last_four text NOT NULL,
    made_at timestamptz NOT NULL DEFAULT now(),
    used_at timestamptz,
    revoked_at timestamptz
);
CREATE INDEX IF NOT EXISTS ai_tokens_hash ON sepia.ai_tokens (token_hash);
CREATE INDEX IF NOT EXISTS ai_tokens_actor ON sepia.ai_tokens (actor_id);

-- Which AI drafted a change, as Changes shows it beside its starter: a token's name such as "Claude Code on the PC",
-- `Ask`, `MCP` or `API`, or null when a person started it on Sepia's own screens. And the pack a change installs, so a
-- write to another system the pack brings can be reviewed in the change, and the change waits until it is.
ALTER TABLE sepia.onboardings ADD COLUMN IF NOT EXISTS drafted_with text;
ALTER TABLE sepia.onboardings ADD COLUMN IF NOT EXISTS installs_pack text;
