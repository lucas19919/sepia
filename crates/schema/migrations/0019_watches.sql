-- What someone asked to watch: a record, a set or a number, and the line it crosses. Each drafts a rule, which goes to
-- whoever looks after the model as a change (`change`, a name in sepia.onboardings), and does nothing until it's
-- published. `rule` is the rule it drafted, written `Type.rule`. The watch is kept at the clearance of whoever made it
-- (`level`, `compartments`), and `need_level` and `need_compartments` are what the rule it drafted names, which is
-- what a reader needs to see it. Once the rule is live, its signals go to whoever watched, unless routing in Settings
-- says otherwise.
CREATE TABLE IF NOT EXISTS sepia.watches (
    id bigserial PRIMARY KEY,
    watched_by text NOT NULL,
    level integer NOT NULL,
    compartments text[] NOT NULL DEFAULT '{}',
    about jsonb NOT NULL,
    said text NOT NULL,
    rule text NOT NULL,
    need_level integer NOT NULL,
    need_compartments text[] NOT NULL DEFAULT '{}',
    change text,
    made_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS watches_rule ON sepia.watches (rule);
CREATE INDEX IF NOT EXISTS watches_watched_by ON sepia.watches (watched_by);
CREATE INDEX IF NOT EXISTS watches_change ON sepia.watches (change);
