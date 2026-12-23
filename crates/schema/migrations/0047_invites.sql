-- Invites (product.md, P25, PR 87): the first-run setup's last step invites people, each with a link that lets them
-- choose their own password once and signs them in. Their account is made as they're invited, with no password.
--
-- The link's secret is never kept: only its SHA-256, in `link_hash`, so it can't be shown again or read from the store
-- or the logs. A link works once (`used_at`), until `ends_at`, and not after it's revoked (`revoked_at`), as when the
-- person is given a password another way. `made_by` is who invited them.
CREATE TABLE IF NOT EXISTS sepia.invites (
    id bigserial PRIMARY KEY,
    person text NOT NULL,
    link_hash text NOT NULL,
    made_by text NOT NULL,
    made_at timestamptz NOT NULL DEFAULT now(),
    ends_at timestamptz NOT NULL,
    used_at timestamptz,
    revoked_at timestamptz
);
CREATE INDEX IF NOT EXISTS invites_link ON sepia.invites (link_hash);
CREATE INDEX IF NOT EXISTS invites_person ON sepia.invites (person);
