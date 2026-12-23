-- The one-time codes that make the first admin of a new install. The server prints each code to its log as it makes
-- it, and only the code's SHA-256 is kept here. A code works once (`used_at`), until `ends_at`, and only while nobody
-- may manage Sepia. A newer code ends the ones before it. `wrong` counts the wrong codes tried against it, and after
-- every fifth one, tries wait until `waits_until`.
CREATE TABLE IF NOT EXISTS sepia.first_admin_codes (
    id bigserial PRIMARY KEY,
    code_hash text NOT NULL,
    made_at timestamptz NOT NULL DEFAULT now(),
    ends_at timestamptz NOT NULL,
    used_at timestamptz,
    used_by text,
    wrong integer NOT NULL DEFAULT 0,
    waits_until timestamptz
);
