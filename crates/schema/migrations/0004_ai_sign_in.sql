-- Signing in to Sepia from a person's own AI by its address alone. A connection made that way is an AI token that runs
-- out and is renewed, and the code the AI is sent back with is worth one connection.

ALTER TABLE sepia.ai_tokens
    ADD COLUMN IF NOT EXISTS client_id text,
    ADD COLUMN IF NOT EXISTS ends_at timestamp with time zone,
    ADD COLUMN IF NOT EXISTS renewal_family text,
    ADD COLUMN IF NOT EXISTS renewal_hash text,
    ADD COLUMN IF NOT EXISTS renewal_before text,
    ADD COLUMN IF NOT EXISTS renewed_at timestamp with time zone,
    ADD COLUMN IF NOT EXISTS renewal_ends_at timestamp with time zone;

CREATE INDEX IF NOT EXISTS ai_tokens_renewal ON sepia.ai_tokens USING btree (renewal_family) WHERE (renewal_family IS NOT NULL);

CREATE TABLE IF NOT EXISTS sepia.ai_sign_ins (
    code_hash text NOT NULL PRIMARY KEY,
    actor_id text NOT NULL,
    client_id text NOT NULL,
    name text NOT NULL,
    redirect_uri text NOT NULL,
    challenge text NOT NULL,
    made_at timestamp with time zone DEFAULT now() NOT NULL,
    ends_at timestamp with time zone NOT NULL,
    used_at timestamp with time zone,
    token_id bigint
);

CREATE INDEX IF NOT EXISTS ai_sign_ins_actor ON sepia.ai_sign_ins USING btree (actor_id);
