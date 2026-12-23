-- Logins given in Build's Connect (product.md, B9). Each is kept only sealed, with ChaCha20-Poly1305 under the key in
-- SEPIA_SECRETS_KEY, which the store never holds: `key_id` only names which key it was, so a login sealed with an
-- older one can be told apart. Nothing reads `nonce` or `sealed` but the worker, when it starts a connector, and
-- SEPIA_SOURCE_<SOURCE>_DSN wins when it's set. `how` says how it was given: typed, or signed in with the system.
CREATE TABLE IF NOT EXISTS sepia.source_logins (
    source text PRIMARY KEY,
    connector text NOT NULL,
    how text NOT NULL,
    key_id text NOT NULL,
    nonce bytea NOT NULL,
    sealed bytea NOT NULL,
    given_by text NOT NULL,
    given_at timestamptz NOT NULL DEFAULT now()
);

-- A sign-in with a system (Salesforce's OAuth web-server flow) that's been started and not finished: its state, the
-- PKCE verifier, the address the system sends the browser back to, and who started it, since only they may finish it.
-- Rows older than ten minutes are deleted as new ones come.
CREATE TABLE IF NOT EXISTS sepia.source_sign_ins (
    state text PRIMARY KEY,
    source text NOT NULL,
    connector text NOT NULL,
    verifier text NOT NULL,
    redirect text NOT NULL,
    started_by text NOT NULL,
    started_at timestamptz NOT NULL DEFAULT now()
);
