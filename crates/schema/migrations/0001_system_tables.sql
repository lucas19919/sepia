-- The system tables as they were when the store began counting its migrations. A store made by any earlier version
-- of Sepia ends up the same as a new one. Almost every statement only makes what's missing. The two checks on
-- `widgets.kind` and `agent_work.reason` are dropped and made again, so rows from before must pass them, and the audit
-- log's function and trigger are replaced with the same ones.
CREATE SCHEMA IF NOT EXISTS sepia;
CREATE SCHEMA IF NOT EXISTS objects;
CREATE TABLE IF NOT EXISTS sepia.model_versions (
    version text PRIMARY KEY,
    language text NOT NULL,
    model jsonb NOT NULL,
    first_seen timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS sepia.syncs (
    id bigserial PRIMARY KEY,
    version text NOT NULL REFERENCES sepia.model_versions (version),
    started_at timestamptz NOT NULL DEFAULT now(),
    raw_path text,
    stats jsonb
);
CREATE TABLE IF NOT EXISTS sepia.history (
    id bigserial PRIMARY KEY,
    sync_id bigint NOT NULL REFERENCES sepia.syncs (id),
    object_type text NOT NULL,
    object_id text NOT NULL,
    property text NOT NULL,
    old_value jsonb,
    new_value jsonb,
    source text
);
CREATE INDEX IF NOT EXISTS history_object ON sepia.history (object_type, object_id, property);
CREATE INDEX IF NOT EXISTS history_sync ON sepia.history (sync_id);
CREATE TABLE IF NOT EXISTS sepia.links (
    from_type text NOT NULL,
    link text NOT NULL,
    from_id text NOT NULL,
    to_type text NOT NULL,
    to_id text NOT NULL,
    PRIMARY KEY (from_type, link, from_id, to_id)
);
CREATE INDEX IF NOT EXISTS links_to ON sepia.links (to_type, to_id);
CREATE TABLE IF NOT EXISTS sepia.quarantine (
    object_type text NOT NULL,
    object_id text NOT NULL,
    reasons jsonb NOT NULL,
    source_row jsonb,
    first_sync bigint NOT NULL REFERENCES sepia.syncs (id),
    last_sync bigint NOT NULL REFERENCES sepia.syncs (id),
    resolved_sync bigint REFERENCES sepia.syncs (id),
    PRIMARY KEY (object_type, object_id)
);
CREATE TABLE IF NOT EXISTS sepia.actors (
    id text PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN ('person', 'agent', 'service')),
    level text NOT NULL,
    compartments text[] NOT NULL DEFAULT '{}',
    model_limit text,
    token_hash text NOT NULL UNIQUE,
    created_at timestamptz NOT NULL DEFAULT now(),
    disabled_at timestamptz
);
CREATE TABLE IF NOT EXISTS sepia.audit (
    id bigserial PRIMARY KEY,
    at timestamptz NOT NULL DEFAULT now(),
    actor_id text NOT NULL,
    level integer NOT NULL,
    compartments text[] NOT NULL,
    model_version text NOT NULL,
    tool text NOT NULL,
    args jsonb NOT NULL,
    outcome text NOT NULL,
    records text[] NOT NULL,
    withheld text[] NOT NULL,
    millis integer NOT NULL
);
CREATE INDEX IF NOT EXISTS audit_actor ON sepia.audit (actor_id, at);
CREATE TABLE IF NOT EXISTS sepia.identity (
    object_type text NOT NULL,
    source_id text NOT NULL,
    object_id text NOT NULL,
    source text NOT NULL,
    first_sync bigint NOT NULL,
    last_seen bigint NOT NULL,
    PRIMARY KEY (object_type, source_id)
);
CREATE INDEX IF NOT EXISTS identity_object ON sepia.identity (object_type, object_id);
CREATE TABLE IF NOT EXISTS sepia.merges (
    object_type text NOT NULL,
    from_id text NOT NULL,
    into_id text NOT NULL,
    sync_id bigint NOT NULL,
    PRIMARY KEY (object_type, from_id)
);
CREATE INDEX IF NOT EXISTS merges_into ON sepia.merges (object_type, into_id);
CREATE EXTENSION IF NOT EXISTS vector;
CREATE TABLE IF NOT EXISTS sepia.search (
    object_type text NOT NULL,
    object_id text NOT NULL,
    part text NOT NULL,
    level integer NOT NULL,
    compartments text[] NOT NULL,
    version text NOT NULL,
    vectorised boolean NOT NULL,
    text text NOT NULL,
    about text,
    words tsvector GENERATED ALWAYS AS (
        to_tsvector('simple'::regconfig, text) || to_tsvector('english'::regconfig, text) || to_tsvector('german'::regconfig, text)
    ) STORED,
    embedding vector(384),
    embedded_with text,
    PRIMARY KEY (object_type, object_id, part)
);
CREATE INDEX IF NOT EXISTS search_words ON sepia.search USING gin (words);
CREATE INDEX IF NOT EXISTS search_embedding ON sepia.search USING hnsw (embedding vector_cosine_ops);
CREATE TABLE IF NOT EXISTS sepia.model_search (
    version text NOT NULL,
    name text NOT NULL,
    level integer NOT NULL,
    compartments text[] NOT NULL,
    text text NOT NULL,
    embedding vector(384),
    embedded_with text,
    PRIMARY KEY (version, name)
);
ALTER TABLE sepia.history ALTER COLUMN sync_id DROP NOT NULL;
ALTER TABLE sepia.history ADD COLUMN IF NOT EXISTS run_id bigint;
ALTER TABLE sepia.history ADD COLUMN IF NOT EXISTS at timestamptz;
CREATE INDEX IF NOT EXISTS history_by_runs ON sepia.history (id) WHERE run_id IS NOT NULL;
ALTER TABLE sepia.actors ADD COLUMN IF NOT EXISTS works_for text;
CREATE TABLE IF NOT EXISTS sepia.runs (
    id bigserial PRIMARY KEY,
    object_type text NOT NULL,
    object_id text,
    action text NOT NULL,
    model_version text NOT NULL,
    actor_id text NOT NULL,
    on_behalf_of text,
    run_key text NOT NULL,
    params jsonb NOT NULL,
    reason text NOT NULL,
    writer_level integer NOT NULL,
    writer_compartments text[] NOT NULL,
    approvals_needed integer NOT NULL,
    state text NOT NULL CHECK (state IN ('waiting', 'pending', 'unknown', 'done', 'rejected', 'not_done', 'declined', 'withdrawn')),
    message text,
    result jsonb,
    undo_params jsonb,
    undoes bigint,
    settled_by text,
    settle_note text,
    settled_level integer,
    settled_compartments text[],
    created_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz,
    UNIQUE (actor_id, run_key)
);
CREATE UNIQUE INDEX IF NOT EXISTS runs_one_at_a_time ON sepia.runs (object_type, object_id, action) WHERE state IN ('waiting', 'pending', 'unknown');
CREATE INDEX IF NOT EXISTS runs_live ON sepia.runs (state) WHERE state IN ('waiting', 'pending', 'unknown');
CREATE TABLE IF NOT EXISTS sepia.approvals (
    run_id bigint NOT NULL REFERENCES sepia.runs (id),
    person_id text NOT NULL,
    decision text NOT NULL CHECK (decision IN ('approved', 'declined')),
    note text,
    writer_level integer NOT NULL,
    writer_compartments text[] NOT NULL,
    at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (run_id, person_id)
);
CREATE TABLE IF NOT EXISTS sepia.flags (
    id bigserial PRIMARY KEY,
    object_type text NOT NULL,
    object_id text NOT NULL,
    kind text NOT NULL CHECK (kind IN ('rule', 'hand', 'rejected')),
    rule text,
    severity text NOT NULL,
    message text,
    evidence jsonb,
    level integer NOT NULL,
    compartments text[] NOT NULL,
    raised_by text,
    run_id bigint,
    opened_at timestamptz NOT NULL DEFAULT now(),
    closed_at timestamptz,
    closed_by text,
    closing_note text
);
CREATE UNIQUE INDEX IF NOT EXISTS flags_one_open ON sepia.flags (object_type, object_id, rule) WHERE kind = 'rule' AND closed_at IS NULL;
CREATE INDEX IF NOT EXISTS flags_open ON sepia.flags (object_type, object_id) WHERE closed_at IS NULL;
CREATE TABLE IF NOT EXISTS sepia.outbox (
    run_id bigint PRIMARY KEY REFERENCES sepia.runs (id),
    system text NOT NULL,
    operation text NOT NULL,
    params jsonb NOT NULL,
    idempotency_key text NOT NULL,
    attempts integer NOT NULL DEFAULT 0,
    next_attempt timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz
);
CREATE INDEX IF NOT EXISTS outbox_waiting ON sepia.outbox (next_attempt) WHERE finished_at IS NULL;
ALTER TABLE sepia.audit ADD COLUMN IF NOT EXISTS via text;
ALTER TABLE sepia.runs ADD COLUMN IF NOT EXISTS evidence jsonb;
CREATE TABLE IF NOT EXISTS sepia.ai_endpoints (
    name text PRIMARY KEY,
    url text NOT NULL,
    model text NOT NULL,
    runs text NOT NULL CHECK (runs IN ('inside', 'external')),
    highest_level text NOT NULL,
    key_env text,
    dimensions integer,
    closest_distance double precision,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS sepia.ai_jobs (
    job text PRIMARY KEY,
    endpoint text NOT NULL REFERENCES sepia.ai_endpoints (name)
);
CREATE TABLE IF NOT EXISTS sepia.model_calls (
    id bigserial PRIMARY KEY,
    at timestamptz NOT NULL DEFAULT now(),
    job text NOT NULL,
    endpoint text NOT NULL,
    model text NOT NULL,
    runs text NOT NULL,
    actor_id text,
    session_id bigint,
    level_cap integer,
    request_sha256 text NOT NULL,
    request_bytes integer NOT NULL,
    reply_bytes integer NOT NULL,
    prompt_tokens integer,
    completion_tokens integer,
    items integer NOT NULL,
    attempts integer NOT NULL,
    millis integer NOT NULL,
    outcome text NOT NULL
);
CREATE INDEX IF NOT EXISTS model_calls_session ON sepia.model_calls (session_id);
CREATE TABLE IF NOT EXISTS sepia.agents (
    id text PRIMARY KEY REFERENCES sepia.actors (id),
    task text NOT NULL,
    handles text[] NOT NULL,
    most_steps integer NOT NULL DEFAULT 15,
    enabled boolean NOT NULL DEFAULT true
);
CREATE TABLE IF NOT EXISTS sepia.sessions (
    id bigserial PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN ('copilot', 'agent')),
    actor_id text NOT NULL,
    endpoint text NOT NULL,
    level_cap integer NOT NULL,
    compartments text[] NOT NULL,
    flag_id bigint,
    state text NOT NULL CHECK (state IN ('running', 'answered', 'gave_up', 'failed')),
    answer jsonb,
    problem text,
    started_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz
);
CREATE INDEX IF NOT EXISTS sessions_flag ON sepia.sessions (actor_id, flag_id);
CREATE TABLE IF NOT EXISTS sepia.session_steps (
    session_id bigint NOT NULL REFERENCES sepia.sessions (id),
    n integer NOT NULL,
    message jsonb NOT NULL,
    call_ref text,
    tool text,
    args jsonb,
    result jsonb,
    PRIMARY KEY (session_id, n)
);
CREATE TABLE IF NOT EXISTS sepia.onboardings (
    name text PRIMARY KEY,
    goal text NOT NULL,
    levels text[] NOT NULL,
    sources jsonb NOT NULL,
    state text NOT NULL CHECK (state IN ('connected', 'profiled', 'drafting', 'drafted', 'changes_requested', 'published', 'abandoned')),
    profile jsonb,
    samples_allowed_by text,
    draft_saw_values boolean NOT NULL DEFAULT false,
    ontology text NOT NULL DEFAULT '',
    bindings text NOT NULL DEFAULT '',
    version text,
    trial jsonb,
    summary text NOT NULL DEFAULT '',
    guesses jsonb NOT NULL DEFAULT '[]',
    notes text,
    started_at timestamptz NOT NULL DEFAULT now(),
    changed_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS sepia.onboarding_reviews (
    name text NOT NULL REFERENCES sepia.onboardings (name),
    part text NOT NULL,
    hash text NOT NULL,
    reviewed_by text NOT NULL,
    reviewed_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (name, part)
);
CREATE TABLE IF NOT EXISTS sepia.onboarding_steps (
    name text NOT NULL REFERENCES sepia.onboardings (name),
    n integer NOT NULL,
    message jsonb NOT NULL,
    PRIMARY KEY (name, n)
);
ALTER TABLE sepia.actors ADD COLUMN IF NOT EXISTS password_hash text;
CREATE TABLE IF NOT EXISTS sepia.logins (
    token_hash text PRIMARY KEY,
    actor_id text NOT NULL REFERENCES sepia.actors (id),
    started_at timestamptz NOT NULL DEFAULT now(),
    seen_at timestamptz NOT NULL DEFAULT now(),
    ends_at timestamptz NOT NULL
);
CREATE TABLE IF NOT EXISTS sepia.sign_in_failures (
    name text NOT NULL,
    at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS sign_in_failures_name ON sepia.sign_in_failures (name, at);
CREATE TABLE IF NOT EXISTS sepia.session_turns (
    session_id bigint NOT NULL REFERENCES sepia.sessions (id),
    n integer NOT NULL,
    question text NOT NULL,
    answer jsonb,
    problem text,
    asked_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (session_id, n)
);
CREATE TABLE IF NOT EXISTS sepia.dashboards (
    id bigserial PRIMARY KEY,
    owner text NOT NULL REFERENCES sepia.actors (id),
    title text NOT NULL,
    is_home boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS dashboards_one_home ON sepia.dashboards (owner) WHERE is_home;
CREATE TABLE IF NOT EXISTS sepia.widgets (
    id bigserial PRIMARY KEY,
    dashboard_id bigint NOT NULL REFERENCES sepia.dashboards (id) ON DELETE CASCADE,
    position integer NOT NULL,
    title text NOT NULL,
    kind text NOT NULL CHECK (kind IN ('number', 'bars', 'table')),
    source jsonb NOT NULL,
    wide boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now()
);
-- Widgets grew more kinds, a width on a grid of twelve, and the clearance of whoever wrote their title. A store from
-- before keeps its widgets: their titles count as written at the top, so nobody below sees them until they're renamed.
ALTER TABLE sepia.widgets DROP CONSTRAINT IF EXISTS widgets_kind_check;
ALTER TABLE sepia.widgets ADD CONSTRAINT widgets_kind_check
    CHECK (kind IN ('number', 'bars', 'line', 'table', 'records', 'flags', 'decisions', 'graph', 'heading'));
ALTER TABLE sepia.widgets ADD COLUMN IF NOT EXISTS width integer;
ALTER TABLE sepia.widgets ADD COLUMN IF NOT EXISTS writer_level integer NOT NULL DEFAULT 1000;
ALTER TABLE sepia.widgets ADD COLUMN IF NOT EXISTS writer_compartments text[] NOT NULL DEFAULT '{}';
ALTER TABLE sepia.dashboards ADD COLUMN IF NOT EXISTS about_type text;
ALTER TABLE sepia.dashboards ADD COLUMN IF NOT EXISTS writer_level integer NOT NULL DEFAULT 1000;
ALTER TABLE sepia.dashboards ADD COLUMN IF NOT EXISTS writer_compartments text[] NOT NULL DEFAULT '{}';
-- What a number showed each viewer, once a day, so a tile can say how it changed. Only ever shown to that viewer.
CREATE TABLE IF NOT EXISTS sepia.widget_values (
    widget_id bigint NOT NULL REFERENCES sepia.widgets (id) ON DELETE CASCADE,
    viewer text NOT NULL,
    day date NOT NULL,
    value jsonb NOT NULL,
    PRIMARY KEY (widget_id, viewer, day)
);
-- A widget's last result for one viewer, good while the data it read hasn't changed: `stamp` names the newest sync,
-- action and flag, and a different stamp means it's read again.
CREATE TABLE IF NOT EXISTS sepia.widget_cache (
    widget_id bigint NOT NULL REFERENCES sepia.widgets (id) ON DELETE CASCADE,
    viewer text NOT NULL,
    about text NOT NULL DEFAULT '',
    stamp text NOT NULL,
    result jsonb NOT NULL,
    made_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (widget_id, viewer, about)
);
CREATE TABLE IF NOT EXISTS sepia.teams (
    id text PRIMARY KEY,
    name text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS sepia.team_members (
    team_id text NOT NULL REFERENCES sepia.teams (id) ON DELETE CASCADE,
    person text NOT NULL REFERENCES sepia.actors (id),
    PRIMARY KEY (team_id, person)
);
CREATE TABLE IF NOT EXISTS sepia.dashboard_shares (
    id bigserial PRIMARY KEY,
    dashboard_id bigint NOT NULL REFERENCES sepia.dashboards (id) ON DELETE CASCADE,
    person text REFERENCES sepia.actors (id),
    team_id text REFERENCES sepia.teams (id) ON DELETE CASCADE,
    can_edit boolean NOT NULL DEFAULT false,
    CHECK ((person IS NULL) <> (team_id IS NULL))
);
CREATE UNIQUE INDEX IF NOT EXISTS dashboard_shares_once ON sepia.dashboard_shares (dashboard_id, COALESCE(person, ''), COALESCE(team_id, ''));
-- A session can be a preview, which changes nothing, and a run says which session started it.
ALTER TABLE sepia.sessions ADD COLUMN IF NOT EXISTS preview boolean NOT NULL DEFAULT false;
ALTER TABLE sepia.runs ADD COLUMN IF NOT EXISTS session_id bigint;
-- Where each table read by what changed left off, and how many reads of changes since the last whole read.
CREATE TABLE IF NOT EXISTS sepia.read_marks (
    source text NOT NULL,
    entity text NOT NULL,
    column_name text NOT NULL,
    high_water text,
    reads_since_full integer NOT NULL DEFAULT 0,
    PRIMARY KEY (source, entity)
);
-- Each source's own last sync: when it was last tried and last read, and what stopped it the last time it failed.
CREATE TABLE IF NOT EXISTS sepia.source_syncs (
    source text PRIMARY KEY,
    last_tried timestamptz NOT NULL,
    last_read timestamptz,
    last_sync bigint,
    rows bigint,
    problems jsonb
);
-- Settings that aren't anyone's own, such as how people sign in.
CREATE TABLE IF NOT EXISTS sepia.settings (
    key text PRIMARY KEY,
    value jsonb NOT NULL
);
-- A sign-in started at the firm's identity provider, until the browser comes back or it runs out.
CREATE TABLE IF NOT EXISTS sepia.oidc_pending (
    state text PRIMARY KEY,
    verifier text NOT NULL,
    nonce text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
-- Who a person is at the identity provider, when that isn't their sign-in name here.
ALTER TABLE sepia.actors ADD COLUMN IF NOT EXISTS external_id text;
CREATE UNIQUE INDEX IF NOT EXISTS actors_external_id ON sepia.actors (external_id) WHERE external_id IS NOT NULL;
CREATE TABLE IF NOT EXISTS sepia.views (
    id bigserial PRIMARY KEY,
    owner text NOT NULL REFERENCES sepia.actors (id),
    title text NOT NULL,
    type text NOT NULL,
    spec jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS sepia.pipeline_runs (
    id bigserial PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN ('sync', 'profile', 'draft')),
    about text,
    started_by text NOT NULL,
    started_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz,
    ok boolean,
    result jsonb
);
ALTER TABLE sepia.onboardings ADD COLUMN IF NOT EXISTS seed jsonb;
ALTER TABLE sepia.onboarding_reviews ADD COLUMN IF NOT EXISTS carried_from text;
-- An agent's own work: what it's due to look at and why, and what it wrote down about a record. A flag, a
-- schedule, a change or its own follow-up puts a record here. A run that waited only because its agent had used up
-- what it may run alone in a day says so.
ALTER TABLE sepia.agents ADD COLUMN IF NOT EXISTS trigger jsonb;
ALTER TABLE sepia.agents ADD COLUMN IF NOT EXISTS most_runs_per_day integer;
ALTER TABLE sepia.agents ADD COLUMN IF NOT EXISTS looked_at timestamptz;
ALTER TABLE sepia.agents ADD COLUMN IF NOT EXISTS history_seen bigint;
ALTER TABLE sepia.runs ADD COLUMN IF NOT EXISTS over_budget boolean NOT NULL DEFAULT false;
CREATE TABLE IF NOT EXISTS sepia.agent_work (
    id bigserial PRIMARY KEY,
    agent text NOT NULL REFERENCES sepia.agents (id),
    object text NOT NULL,
    reason text NOT NULL CHECK (reason IN ('flag', 'schedule', 'changed', 'check_again')),
    flag_id bigint,
    why text,
    due_at timestamptz NOT NULL DEFAULT now(),
    state text NOT NULL DEFAULT 'due' CHECK (state IN ('due', 'running', 'done', 'gave_up', 'failed', 'dropped')),
    session_id bigint,
    asked_in bigint,
    level integer,
    compartments text[],
    created_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz
);
CREATE INDEX IF NOT EXISTS agent_work_due ON sepia.agent_work (agent, state, due_at);
CREATE INDEX IF NOT EXISTS agent_work_flag ON sepia.agent_work (agent, flag_id);
CREATE INDEX IF NOT EXISTS agent_work_object ON sepia.agent_work (agent, object);
ALTER TABLE sepia.sessions ADD COLUMN IF NOT EXISTS work_id bigint;
CREATE INDEX IF NOT EXISTS sessions_work ON sepia.sessions (work_id);
CREATE TABLE IF NOT EXISTS sepia.agent_notes (
    id bigserial PRIMARY KEY,
    agent text NOT NULL REFERENCES sepia.agents (id),
    object text NOT NULL,
    text text NOT NULL,
    session_id bigint,
    level integer NOT NULL,
    compartments text[] NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS agent_notes_object ON sepia.agent_notes (agent, object);
-- Work: something that needs handling, owned by a person, a team or an agent until it's done. See design/work.md.
CREATE TABLE IF NOT EXISTS sepia.work_items (
    id bigserial PRIMARY KEY,
    object text NOT NULL,
    flag_id bigint,
    title text NOT NULL,
    origin text NOT NULL CHECK (origin IN ('rule', 'person', 'agent')),
    made_by text NOT NULL,
    owner_kind text CHECK (owner_kind IN ('person', 'team', 'agent')),
    owner text,
    state text NOT NULL DEFAULT 'open' CHECK (state IN ('open', 'in_progress', 'waiting', 'done', 'resolved', 'dropped')),
    due_at timestamptz,
    evidence jsonb,
    level integer NOT NULL,
    compartments text[] NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    closed_at timestamptz,
    outcome text,
    -- Who wrote the title and evidence: they're shown as written only to readers cleared as high.
    writer_level integer NOT NULL DEFAULT 0,
    writer_compartments text[] NOT NULL DEFAULT '{}',
    CHECK ((owner_kind IS NULL) = (owner IS NULL))
);
CREATE UNIQUE INDEX IF NOT EXISTS work_items_flag ON sepia.work_items (flag_id) WHERE flag_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS work_items_owner ON sepia.work_items (owner_kind, owner, state);
CREATE INDEX IF NOT EXISTS work_items_object ON sepia.work_items (object);
CREATE TABLE IF NOT EXISTS sepia.work_events (
    id bigserial PRIMARY KEY,
    item_id bigint NOT NULL REFERENCES sepia.work_items (id),
    at timestamptz NOT NULL DEFAULT now(),
    actor text NOT NULL,
    kind text NOT NULL CHECK (kind IN ('opened', 'note', 'assigned', 'state', 'action', 'session', 'access_asked')),
    text text,
    run_id bigint,
    session_id bigint,
    level integer NOT NULL DEFAULT 0,
    compartments text[] NOT NULL DEFAULT '{}'
);
CREATE INDEX IF NOT EXISTS work_events_item ON sepia.work_events (item_id, id);
-- Who gets a rule's work, and how long they have. Settings, not the model, so a firm's org chart never sits in it.
CREATE TABLE IF NOT EXISTS sepia.work_routing (
    rule text PRIMARY KEY,
    owner_kind text NOT NULL CHECK (owner_kind IN ('person', 'team', 'agent')),
    owner text NOT NULL,
    due_days integer CHECK (due_days > 0)
);
-- Agents and work: an item an agent owns feeds its run queue, and a standing goal runs with no record. A goal's
-- piece of work has no object.
ALTER TABLE sepia.agent_work ADD COLUMN IF NOT EXISTS item_id bigint;
ALTER TABLE sepia.agent_work ALTER COLUMN object DROP NOT NULL;
ALTER TABLE sepia.agent_work DROP CONSTRAINT IF EXISTS agent_work_reason_check;
ALTER TABLE sepia.agent_work ADD CONSTRAINT agent_work_reason_check CHECK (reason IN ('flag', 'schedule', 'changed', 'check_again', 'work', 'goal'));
CREATE INDEX IF NOT EXISTS agent_work_item ON sepia.agent_work (agent, item_id);
-- Spend: what a model endpoint costs, per million tokens in and out, in the firm's currency, and what an agent may
-- spend in a month. The firm's own cap is in settings, under `spend`.
CREATE TABLE IF NOT EXISTS sepia.endpoint_prices (
    endpoint text PRIMARY KEY REFERENCES sepia.ai_endpoints (name) ON DELETE CASCADE,
    input_per_million double precision NOT NULL CHECK (input_per_million >= 0),
    output_per_million double precision NOT NULL CHECK (output_per_million >= 0)
);
ALTER TABLE sepia.agents ADD COLUMN IF NOT EXISTS most_spend_per_month double precision;
-- Slack: who each person is there, codes for linking themselves, and what's posted to them. A message is posted at
-- most once: its key is unique, and one that may have gone out is never posted again. See docs/slack.md.
CREATE TABLE IF NOT EXISTS sepia.slack_links (
    person text PRIMARY KEY REFERENCES sepia.actors (id) ON DELETE CASCADE,
    slack_team text NOT NULL DEFAULT '',
    slack_user text NOT NULL,
    digest boolean NOT NULL DEFAULT false,
    linked_by text NOT NULL,
    linked_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (slack_team, slack_user)
);
CREATE TABLE IF NOT EXISTS sepia.slack_codes (
    code_hash text PRIMARY KEY,
    person text NOT NULL REFERENCES sepia.actors (id) ON DELETE CASCADE,
    ends_at timestamptz NOT NULL
);
CREATE TABLE IF NOT EXISTS sepia.slack_messages (
    id bigserial PRIMARY KEY,
    key text NOT NULL UNIQUE,
    person text,
    slack_user text NOT NULL,
    kind text NOT NULL,
    method text NOT NULL CHECK (method IN ('chat.postMessage', 'chat.update')),
    body jsonb,
    level integer NOT NULL DEFAULT 0,
    compartments text[] NOT NULL DEFAULT '{}',
    state text NOT NULL DEFAULT 'waiting' CHECK (state IN ('preparing', 'waiting', 'sending', 'sent', 'failed', 'unknown', 'dropped')),
    attempts integer NOT NULL DEFAULT 0,
    next_attempt timestamptz NOT NULL DEFAULT now(),
    ts text,
    problem text,
    created_at timestamptz NOT NULL DEFAULT now(),
    sent_at timestamptz
);
CREATE INDEX IF NOT EXISTS slack_messages_waiting ON sepia.slack_messages (next_attempt) WHERE state = 'waiting';
-- A call made from another channel, such as a button in Slack, says so on the record.
ALTER TABLE sepia.audit ADD COLUMN IF NOT EXISTS through text;
CREATE OR REPLACE FUNCTION sepia.audit_is_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'the audit log can only be added to';
END;
$$ LANGUAGE plpgsql;
CREATE OR REPLACE TRIGGER audit_append_only BEFORE UPDATE OR DELETE ON sepia.audit
    FOR EACH ROW EXECUTE FUNCTION sepia.audit_is_append_only();
