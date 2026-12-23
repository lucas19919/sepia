-- Keys pasted once in Settings (product.md, decision 8, PR 54): channel tokens, model keys and sign-in secrets. Each is
-- kept only sealed, with ChaCha20-Poly1305 under the key in SEPIA_SECRETS_KEY, as Connect seals a source's login
-- (0033). `slot` is the name of the variable that would hold it, such as SEPIA_KEY_SLACK_BOT_TOKEN, and that variable
-- wins when it's set. `used_by` is the one use it opens for, such as `slack` or a model's name and host, and is part
-- of what was sealed, so a key moved to another slot or use doesn't open. Nothing reads `nonce` or `sealed` but the
-- code that sends the key to its own system, and turning a setup off deletes its rows.
CREATE TABLE IF NOT EXISTS sepia.sealed_keys (
    slot text PRIMARY KEY,
    used_by text NOT NULL,
    key_id text NOT NULL,
    nonce bytea NOT NULL,
    sealed bytea NOT NULL,
    given_by text NOT NULL,
    given_at timestamptz NOT NULL DEFAULT now()
);
