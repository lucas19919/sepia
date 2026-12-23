-- The security review of 2026-12-05, blockers 2 and 3 and its minor findings on channels.
--
-- A link someone who may manage asks for, for a person, waits here until that person confirms it, by making a code in
-- Sepia and sending it from the account. Nothing here is a link: a press from the account does nothing until then.
CREATE TABLE IF NOT EXISTS sepia.channel_link_requests (
    carrier text NOT NULL,
    person text NOT NULL REFERENCES sepia.actors (id) ON DELETE CASCADE,
    account text NOT NULL,
    team text NOT NULL DEFAULT '',
    asked_by text NOT NULL,
    asked_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (carrier, person)
);
-- Each Slack request taken, by a hash of its signature, so the same request sent again within its five minutes is
-- refused, as Discord's interactions are.
CREATE TABLE IF NOT EXISTS sepia.slack_requests (
    signature text PRIMARY KEY,
    seen_at timestamptz NOT NULL DEFAULT now()
);
-- Each Teams activity taken, by its conversation and id, so an activity sent again is refused.
CREATE TABLE IF NOT EXISTS sepia.teams_activities (
    key text PRIMARY KEY,
    seen_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS slack_requests_seen ON sepia.slack_requests (seen_at);
CREATE INDEX IF NOT EXISTS teams_activities_seen ON sepia.teams_activities (seen_at);
