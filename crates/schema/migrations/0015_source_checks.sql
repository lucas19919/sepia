-- Each time someone checked a source from the browser: whether its login was set where Sepia runs, and whether the
-- source answered with it. What's kept is in Sepia's own words, chosen by what happened, so it never holds the login or
-- anything the source said: `outcome` has a code, what to fix, whether the login can write, and how many tables it has.
CREATE TABLE IF NOT EXISTS sepia.source_checks (
    id bigserial PRIMARY KEY,
    source text NOT NULL,
    connector text NOT NULL,
    checked_by text NOT NULL,
    checked_at timestamptz NOT NULL DEFAULT now(),
    ok boolean NOT NULL,
    outcome jsonb NOT NULL DEFAULT '{}'
);
CREATE INDEX IF NOT EXISTS source_checks_source ON sepia.source_checks (source, id);
