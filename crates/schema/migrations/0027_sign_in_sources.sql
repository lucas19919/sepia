-- Where each wrong password came from (the security review of 2026-12-05). Signing in is held back for the address
-- that keeps guessing, not for the name, so nobody can keep a real person out by guessing their password from
-- elsewhere. Rows older than a day are deleted as new ones come, so addresses aren't kept.
ALTER TABLE sepia.sign_in_failures ADD COLUMN IF NOT EXISTS source text;
CREATE INDEX IF NOT EXISTS sign_in_failures_source ON sepia.sign_in_failures (name, source, at);
