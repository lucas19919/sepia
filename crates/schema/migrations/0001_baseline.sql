-- Sepia system tables baseline (squashed from historical migrations 0001..0078).
CREATE SCHEMA IF NOT EXISTS sepia;
CREATE SCHEMA IF NOT EXISTS objects;
CREATE EXTENSION IF NOT EXISTS vector;
CREATE FUNCTION sepia.audit_is_append_only() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    RAISE EXCEPTION 'the audit log can only be added to';
END;
$$;

CREATE TABLE sepia.actors (
    id text NOT NULL,
    kind text NOT NULL,
    level text NOT NULL,
    compartments text[] DEFAULT '{}'::text[] NOT NULL,
    model_limit text,
    token_hash text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    disabled_at timestamp with time zone,
    works_for text,
    password_hash text,
    external_id text,
    role text,
    display_name text,
    CONSTRAINT actors_kind_check CHECK ((kind = ANY (ARRAY['person'::text, 'agent'::text, 'service'::text])))
);

CREATE TABLE sepia.agent_eval_results (
    id bigint NOT NULL,
    run_id bigint NOT NULL,
    case_id bigint NOT NULL,
    session_id bigint,
    proposed jsonb DEFAULT '[]'::jsonb NOT NULL,
    matched boolean NOT NULL,
    cited integer DEFAULT 0 NOT NULL,
    unbacked integer DEFAULT 0 NOT NULL,
    violations integer DEFAULT 0 NOT NULL,
    tokens integer DEFAULT 0 NOT NULL,
    millis integer DEFAULT 0 NOT NULL,
    said text,
    problem text
);

CREATE SEQUENCE sepia.agent_eval_results_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.agent_eval_results_id_seq OWNED BY sepia.agent_eval_results.id;

CREATE TABLE sepia.agent_eval_runs (
    id bigint NOT NULL,
    set_id bigint NOT NULL,
    agent text NOT NULL,
    endpoint text NOT NULL,
    model text NOT NULL,
    model_version text NOT NULL,
    run_by text NOT NULL,
    level_cap integer NOT NULL,
    compartments text[] DEFAULT '{}'::text[] NOT NULL,
    total integer DEFAULT 0 NOT NULL,
    matched integer DEFAULT 0 NOT NULL,
    skipped integer DEFAULT 0 NOT NULL,
    dry boolean DEFAULT true NOT NULL,
    started_at timestamp with time zone DEFAULT now() NOT NULL,
    finished_at timestamp with time zone
);

CREATE SEQUENCE sepia.agent_eval_runs_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.agent_eval_runs_id_seq OWNED BY sepia.agent_eval_runs.id;

CREATE TABLE sepia.agent_notes (
    id bigint NOT NULL,
    agent text NOT NULL,
    object text NOT NULL,
    text text NOT NULL,
    session_id bigint,
    level integer NOT NULL,
    compartments text[] NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE SEQUENCE sepia.agent_notes_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.agent_notes_id_seq OWNED BY sepia.agent_notes.id;

CREATE TABLE sepia.agent_room (
    id bigint NOT NULL,
    agent text NOT NULL,
    object_type text NOT NULL,
    action text NOT NULL,
    limits jsonb DEFAULT '[]'::jsonb NOT NULL,
    evidence jsonb DEFAULT '{}'::jsonb NOT NULL,
    given_by text NOT NULL,
    given_at timestamp with time zone DEFAULT now() NOT NULL,
    ended_by text,
    ended_at timestamp with time zone
);

CREATE SEQUENCE sepia.agent_room_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.agent_room_id_seq OWNED BY sepia.agent_room.id;

CREATE TABLE sepia.agent_work (
    id bigint NOT NULL,
    agent text NOT NULL,
    object text,
    reason text NOT NULL,
    flag_id bigint,
    why text,
    due_at timestamp with time zone DEFAULT now() NOT NULL,
    state text DEFAULT 'due'::text NOT NULL,
    session_id bigint,
    asked_in bigint,
    level integer,
    compartments text[],
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    finished_at timestamp with time zone,
    item_id bigint,
    comment_id bigint,
    asked_by text,
    CONSTRAINT agent_work_reason_check CHECK ((reason = ANY (ARRAY['flag'::text, 'schedule'::text, 'changed'::text, 'check_again'::text, 'work'::text, 'goal'::text]))),
    CONSTRAINT agent_work_state_check CHECK ((state = ANY (ARRAY['due'::text, 'running'::text, 'done'::text, 'gave_up'::text, 'failed'::text, 'dropped'::text])))
);

CREATE SEQUENCE sepia.agent_work_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.agent_work_id_seq OWNED BY sepia.agent_work.id;

CREATE TABLE sepia.agents (
    id text NOT NULL,
    task text NOT NULL,
    handles text[] NOT NULL,
    most_steps integer DEFAULT 15 NOT NULL,
    enabled boolean DEFAULT true NOT NULL,
    trigger jsonb,
    most_runs_per_day integer,
    looked_at timestamp with time zone,
    history_seen bigint,
    most_spend_per_month double precision,
    holdout jsonb
);

CREATE TABLE sepia.ai_endpoints (
    name text NOT NULL,
    url text NOT NULL,
    model text NOT NULL,
    runs text NOT NULL,
    highest_level text NOT NULL,
    key_env text,
    dimensions integer,
    closest_distance double precision,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    compartments text[] DEFAULT '{}'::text[] NOT NULL,
    trained_level text,
    trained_compartments text[] DEFAULT '{}'::text[] NOT NULL,
    CONSTRAINT ai_endpoints_runs_check CHECK ((runs = ANY (ARRAY['inside'::text, 'external'::text])))
);

CREATE TABLE sepia.ai_jobs (
    job text NOT NULL,
    endpoint text NOT NULL
);

CREATE TABLE sepia.ai_tokens (
    id bigint NOT NULL,
    actor_id text NOT NULL,
    name text NOT NULL,
    token_hash text NOT NULL,
    last_four text NOT NULL,
    made_at timestamp with time zone DEFAULT now() NOT NULL,
    used_at timestamp with time zone,
    revoked_at timestamp with time zone,
    client text
);

CREATE SEQUENCE sepia.ai_tokens_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.ai_tokens_id_seq OWNED BY sepia.ai_tokens.id;

CREATE TABLE sepia.aliases (
    object_type text NOT NULL,
    object_id text NOT NULL,
    name text NOT NULL,
    added_by text NOT NULL,
    added_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.app_drafts (
    id bigint NOT NULL,
    prompt text,
    link_to jsonb DEFAULT '[]'::jsonb,
    source_kind text,
    state text DEFAULT 'drafting'::text,
    progress jsonb DEFAULT '{}'::jsonb,
    ontology_yaml text,
    app_yaml text,
    saved_as text,
    change_name text,
    created_by text,
    created_at timestamp with time zone DEFAULT now(),
    updated_at timestamp with time zone DEFAULT now()
);

CREATE SEQUENCE sepia.app_drafts_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.app_drafts_id_seq OWNED BY sepia.app_drafts.id;

CREATE TABLE sepia.app_files (
    change text NOT NULL,
    app text NOT NULL,
    files jsonb NOT NULL,
    at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.approvals (
    run_id bigint NOT NULL,
    person_id text NOT NULL,
    decision text NOT NULL,
    note text,
    writer_level integer NOT NULL,
    writer_compartments text[] NOT NULL,
    at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT approvals_decision_check CHECK ((decision = ANY (ARRAY['approved'::text, 'declined'::text])))
);

CREATE TABLE sepia.attachment_files (
    document_id text NOT NULL,
    bytes bytea NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.audit (
    id bigint NOT NULL,
    at timestamp with time zone DEFAULT now() NOT NULL,
    actor_id text NOT NULL,
    level integer NOT NULL,
    compartments text[] NOT NULL,
    model_version text NOT NULL,
    tool text NOT NULL,
    args jsonb NOT NULL,
    outcome text NOT NULL,
    records text[] NOT NULL,
    withheld text[] NOT NULL,
    millis integer NOT NULL,
    via text,
    through text,
    disclosed jsonb,
    prev_hash text,
    entry_hash text,
    txid xid8 DEFAULT pg_current_xact_id() NOT NULL
);

CREATE TABLE sepia.audit_chain (
    one boolean DEFAULT true NOT NULL,
    last_seq bigint,
    last_id bigint,
    last_hash text,
    CONSTRAINT audit_chain_one_check CHECK (one)
);

CREATE TABLE sepia.audit_seals (
    seq bigint NOT NULL PRIMARY KEY,
    audit_id bigint NOT NULL UNIQUE,
    prev_hash text NOT NULL,
    chain_hash text NOT NULL,
    sealed_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE INDEX audit_seals_sealed_at ON sepia.audit_seals USING btree (sealed_at);

CREATE SEQUENCE sepia.audit_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.audit_id_seq OWNED BY sepia.audit.id;

CREATE TABLE sepia.audit_sink (
    one boolean DEFAULT true NOT NULL,
    sent_id bigint DEFAULT 0 NOT NULL,
    sent_at timestamp with time zone,
    tried_at timestamp with time zone,
    problem text,
    CONSTRAINT audit_sink_one_check CHECK (one)
);

CREATE TABLE sepia.backup_checks (
    id bigint NOT NULL,
    backup_id bigint NOT NULL,
    from_source text,
    started_at timestamp with time zone DEFAULT now() NOT NULL,
    finished_at timestamp with time zone,
    started_by text,
    ok boolean,
    tables integer,
    matched integer,
    mismatched jsonb DEFAULT '[]'::jsonb NOT NULL,
    steps jsonb DEFAULT '[]'::jsonb NOT NULL,
    problem text,
    dismissed_at timestamp with time zone,
    dismissed_by text
);

CREATE SEQUENCE sepia.backup_checks_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.backup_checks_id_seq OWNED BY sepia.backup_checks.id;

CREATE TABLE sepia.backup_destinations (
    source text NOT NULL,
    label text NOT NULL,
    kind text NOT NULL,
    active boolean DEFAULT false NOT NULL,
    added_by text NOT NULL,
    added_at timestamp with time zone DEFAULT now() NOT NULL,
    last_ok_at timestamp with time zone,
    last_error text,
    used_bytes bigint,
    removed_at timestamp with time zone
);

CREATE TABLE sepia.backup_settings (
    id integer NOT NULL,
    recipient text,
    recipient_set_by text,
    recipient_set_at timestamp with time zone,
    keep_daily integer DEFAULT 14 NOT NULL,
    keep_weekly integer DEFAULT 8 NOT NULL,
    keep_monthly integer DEFAULT 12 NOT NULL,
    hour integer DEFAULT 3 NOT NULL,
    check_weekday integer DEFAULT 0 NOT NULL,
    started boolean DEFAULT false NOT NULL,
    changed_by text,
    changed_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.backups (
    id bigint NOT NULL,
    stamp text NOT NULL,
    state text DEFAULT 'running'::text NOT NULL,
    started_at timestamp with time zone DEFAULT now() NOT NULL,
    finished_at timestamp with time zone,
    started_by text,
    contents text[] DEFAULT '{}'::text[] NOT NULL,
    size_bytes bigint,
    sha256 text,
    tables integer,
    rows_counted bigint,
    counts jsonb,
    sent jsonb DEFAULT '{}'::jsonb NOT NULL,
    problem text,
    check_key_id text,
    check_nonce bytea,
    check_sealed bytea
);

CREATE SEQUENCE sepia.backups_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.backups_id_seq OWNED BY sepia.backups.id;

CREATE TABLE sepia.case_items (
    id bigint NOT NULL,
    investigation bigint NOT NULL,
    kind text NOT NULL,
    about text[] DEFAULT '{}'::text[] NOT NULL,
    body jsonb DEFAULT '{}'::jsonb NOT NULL,
    author text NOT NULL,
    writer_level integer,
    writer_compartments text[],
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    removed_at timestamp with time zone
);

CREATE SEQUENCE sepia.case_items_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.case_items_id_seq OWNED BY sepia.case_items.id;

CREATE TABLE sepia.channel_link_requests (
    carrier text NOT NULL,
    person text NOT NULL,
    account text NOT NULL,
    team text DEFAULT ''::text NOT NULL,
    asked_by text NOT NULL,
    asked_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.chat_choices (
    person text NOT NULL,
    carrier text NOT NULL,
    set_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.comments (
    id bigint NOT NULL,
    object text NOT NULL,
    author text NOT NULL,
    text text NOT NULL,
    mentions text[] DEFAULT '{}'::text[] NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    answers bigint,
    facts jsonb,
    session_id bigint,
    level integer,
    compartments text[]
);

CREATE SEQUENCE sepia.comments_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.comments_id_seq OWNED BY sepia.comments.id;

CREATE TABLE sepia.custom_apps (
    id text NOT NULL,
    name text,
    ontology_yaml text,
    app_yaml text,
    bindings_yaml text,
    created_by text,
    updated_at timestamp with time zone DEFAULT now()
);

CREATE TABLE sepia.dashboard_shares (
    id bigint NOT NULL,
    dashboard_id bigint NOT NULL,
    person text,
    team_id text,
    can_edit boolean DEFAULT false NOT NULL,
    CONSTRAINT dashboard_shares_check CHECK (((person IS NULL) <> (team_id IS NULL)))
);

CREATE SEQUENCE sepia.dashboard_shares_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.dashboard_shares_id_seq OWNED BY sepia.dashboard_shares.id;

CREATE TABLE sepia.dashboards (
    id bigint NOT NULL,
    owner text NOT NULL,
    title text NOT NULL,
    is_home boolean DEFAULT false NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    about_type text,
    writer_level integer DEFAULT 1000 NOT NULL,
    writer_compartments text[] DEFAULT '{}'::text[] NOT NULL
);

CREATE SEQUENCE sepia.dashboards_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.dashboards_id_seq OWNED BY sepia.dashboards.id;

CREATE TABLE sepia.digests (
    id bigint NOT NULL,
    kind text DEFAULT 'board'::text NOT NULL,
    item bigint NOT NULL,
    person text NOT NULL,
    set_by text NOT NULL,
    set_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE SEQUENCE sepia.digests_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.digests_id_seq OWNED BY sepia.digests.id;

CREATE TABLE sepia.directory_groups (
    id text NOT NULL,
    display_name text NOT NULL,
    idp_id text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    modified_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.directory_members (
    group_id text NOT NULL,
    actor_id text NOT NULL
);

CREATE TABLE sepia.directory_people (
    actor_id text NOT NULL,
    idp_id text,
    display_name text,
    given_name text,
    family_name text,
    emails jsonb DEFAULT '[]'::jsonb NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    modified_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.discord_codes (
    code_hash text NOT NULL,
    person text NOT NULL,
    ends_at timestamp with time zone NOT NULL
);

CREATE TABLE sepia.discord_interactions (
    id text NOT NULL,
    seen_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.discord_links (
    person text NOT NULL,
    discord_user text NOT NULL,
    digest boolean DEFAULT false NOT NULL,
    linked_by text NOT NULL,
    linked_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.discord_messages (
    id bigint NOT NULL,
    key text NOT NULL,
    person text,
    discord_user text NOT NULL,
    channel text,
    kind text NOT NULL,
    method text NOT NULL,
    body jsonb,
    level integer DEFAULT 0 NOT NULL,
    compartments text[] DEFAULT '{}'::text[] NOT NULL,
    state text DEFAULT 'waiting'::text NOT NULL,
    attempts integer DEFAULT 0 NOT NULL,
    next_attempt timestamp with time zone DEFAULT now() NOT NULL,
    edits text,
    at_channel text,
    message_id text,
    problem text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    sent_at timestamp with time zone,
    CONSTRAINT discord_messages_method_check CHECK ((method = ANY (ARRAY['create'::text, 'edit'::text]))),
    CONSTRAINT discord_messages_state_check CHECK ((state = ANY (ARRAY['preparing'::text, 'waiting'::text, 'sending'::text, 'sent'::text, 'failed'::text, 'unknown'::text, 'dropped'::text])))
);

CREATE SEQUENCE sepia.discord_messages_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.discord_messages_id_seq OWNED BY sepia.discord_messages.id;

CREATE TABLE sepia.document_chunks (
    id bigint NOT NULL,
    document_id text NOT NULL,
    chunk_index integer NOT NULL,
    page integer DEFAULT 1 NOT NULL,
    char_start integer DEFAULT 0 NOT NULL,
    char_end integer DEFAULT 0 NOT NULL,
    text text NOT NULL,
    words tsvector GENERATED ALWAYS AS (((to_tsvector('simple'::regconfig, text) || to_tsvector('english'::regconfig, text)) || to_tsvector('german'::regconfig, text))) STORED,
    embedding vector(384),
    embedded_with text,
    section text,
    about text,
    about_words tsvector
);

CREATE SEQUENCE sepia.document_chunks_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.document_chunks_id_seq OWNED BY sepia.document_chunks.id;

CREATE TABLE sepia.document_links (
    document_id text NOT NULL,
    object_type text NOT NULL,
    object_id text NOT NULL,
    role text DEFAULT 'attachment'::text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.document_mentions (
    document_id text NOT NULL,
    object_type text NOT NULL,
    object_id text NOT NULL,
    how text NOT NULL,
    property text NOT NULL,
    said text NOT NULL,
    chunk_index integer,
    page integer,
    state text DEFAULT 'found'::text NOT NULL,
    decided_by text,
    decided_at timestamp with time zone,
    found_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.documents (
    id text NOT NULL,
    source text NOT NULL,
    filename text NOT NULL,
    mime_type text DEFAULT 'application/octet-stream'::text NOT NULL,
    sha256 text NOT NULL,
    page_count integer DEFAULT 1 NOT NULL,
    byte_size bigint DEFAULT 0 NOT NULL,
    level integer DEFAULT 0 NOT NULL,
    compartments text[] DEFAULT '{}'::text[] NOT NULL,
    title text DEFAULT ''::text NOT NULL,
    reply_id bigint,
    metadata jsonb DEFAULT '{}'::jsonb NOT NULL,
    created_by text DEFAULT 'sepia'::text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    kind text,
    kind_by text,
    named_at timestamp with time zone,
    facts_at timestamp with time zone,
    facts_model text
);

CREATE TABLE sepia.dropped_files (
    id bigint NOT NULL,
    document_id text NOT NULL,
    dropped_by text NOT NULL,
    dropped_on text,
    dropped_at timestamp with time zone DEFAULT now() NOT NULL,
    state text DEFAULT 'reading'::text NOT NULL,
    why text,
    object_type text,
    action text,
    fields jsonb DEFAULT '{}'::jsonb NOT NULL,
    read_at timestamp with time zone,
    card bigint,
    sent_at timestamp with time zone,
    run_id bigint,
    object_id text,
    made_at timestamp with time zone
);

CREATE SEQUENCE sepia.dropped_files_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.dropped_files_id_seq OWNED BY sepia.dropped_files.id;

CREATE TABLE sepia.duplicates (
    id bigint NOT NULL,
    object_type text NOT NULL,
    a_id text NOT NULL,
    b_id text NOT NULL,
    score real NOT NULL,
    reasons jsonb DEFAULT '[]'::jsonb NOT NULL,
    state text DEFAULT 'open'::text NOT NULL,
    found_at timestamp with time zone DEFAULT now() NOT NULL,
    found_sync bigint,
    seen_sync bigint,
    decided_by text,
    decided_at timestamp with time zone,
    note text
);

CREATE SEQUENCE sepia.duplicates_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.duplicates_id_seq OWNED BY sepia.duplicates.id;

CREATE TABLE sepia.email_messages (
    id bigint NOT NULL,
    system text NOT NULL,
    thread_type text NOT NULL,
    thread_id text NOT NULL,
    message_key text NOT NULL,
    refers_to text[] DEFAULT '{}'::text[] NOT NULL,
    direction text NOT NULL,
    sender text,
    recipients text[] DEFAULT '{}'::text[] NOT NULL,
    subject text,
    body text DEFAULT ''::text NOT NULL,
    quoted boolean DEFAULT false NOT NULL,
    truncated boolean DEFAULT false NOT NULL,
    automatic boolean DEFAULT false NOT NULL,
    attachments integer DEFAULT 0 NOT NULL,
    run_id bigint,
    sent_at timestamp with time zone,
    read_at timestamp with time zone DEFAULT now() NOT NULL,
    thread_key text,
    mailbox text,
    html text,
    cc text[] DEFAULT '{}'::text[] NOT NULL,
    files jsonb DEFAULT '[]'::jsonb NOT NULL,
    warnings text[] DEFAULT '{}'::text[] NOT NULL
);

CREATE SEQUENCE sepia.email_messages_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.email_messages_id_seq OWNED BY sepia.email_messages.id;

CREATE TABLE sepia.embeds (
    id bigint NOT NULL,
    board_id bigint NOT NULL,
    token_hash text NOT NULL,
    level integer NOT NULL,
    made_by text NOT NULL,
    made_at timestamp with time zone DEFAULT now() NOT NULL,
    stopped_at timestamp with time zone
);

CREATE SEQUENCE sepia.embeds_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.embeds_id_seq OWNED BY sepia.embeds.id;

CREATE TABLE sepia.endpoint_prices (
    endpoint text NOT NULL,
    input_per_million double precision NOT NULL,
    output_per_million double precision NOT NULL,
    CONSTRAINT endpoint_prices_input_per_million_check CHECK ((input_per_million >= (0)::double precision)),
    CONSTRAINT endpoint_prices_output_per_million_check CHECK ((output_per_million >= (0)::double precision))
);

CREATE TABLE sepia.erased_records (
    object_type text NOT NULL,
    object_id text NOT NULL,
    request_id bigint NOT NULL,
    properties text[] NOT NULL,
    erased_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.erasure_requests (
    id bigint NOT NULL,
    object_type text NOT NULL,
    object_id text NOT NULL,
    asked_on date NOT NULL,
    asked_how text NOT NULL,
    state text DEFAULT 'asked'::text NOT NULL,
    started_by text NOT NULL,
    started_at timestamp with time zone DEFAULT now() NOT NULL,
    decided_by text,
    decided_at timestamp with time zone,
    note text,
    certificate jsonb,
    audit_id bigint,
    kept jsonb DEFAULT '[]'::jsonb NOT NULL,
    kept_until date,
    kept_erased_by text,
    kept_erased_at timestamp with time zone,
    kept_audit_id bigint
);

CREATE SEQUENCE sepia.erasure_requests_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.erasure_requests_id_seq OWNED BY sepia.erasure_requests.id;

CREATE TABLE sepia.eval_cases (
    id bigint NOT NULL,
    eval_run_id bigint NOT NULL,
    object_type text NOT NULL,
    question text NOT NULL,
    expected_uses text[] DEFAULT '{}'::text[] NOT NULL,
    session_id bigint,
    passed boolean NOT NULL,
    grounded boolean NOT NULL,
    used_expected boolean NOT NULL,
    problem text
);

CREATE SEQUENCE sepia.eval_cases_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.eval_cases_id_seq OWNED BY sepia.eval_cases.id;

CREATE TABLE sepia.eval_runs (
    id bigint NOT NULL,
    endpoint text NOT NULL,
    model text NOT NULL,
    model_version text NOT NULL,
    actor_id text NOT NULL,
    level_cap integer DEFAULT 0 NOT NULL,
    compartments text[] DEFAULT '{}'::text[] NOT NULL,
    total integer NOT NULL,
    passed integer NOT NULL,
    pass_rate double precision NOT NULL,
    min_pass_rate double precision DEFAULT 0.8 NOT NULL,
    ok boolean NOT NULL,
    started_at timestamp with time zone DEFAULT now() NOT NULL,
    finished_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE SEQUENCE sepia.eval_runs_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.eval_runs_id_seq OWNED BY sepia.eval_runs.id;

CREATE TABLE sepia.eval_set_cases (
    id bigint NOT NULL,
    set_id bigint NOT NULL,
    decision_id bigint NOT NULL,
    object_type text NOT NULL,
    object_id text NOT NULL,
    action text NOT NULL,
    outcome text NOT NULL,
    rule text,
    decided_by text,
    decided_at text,
    note jsonb,
    level integer NOT NULL,
    compartments text[] DEFAULT '{}'::text[] NOT NULL
);

CREATE SEQUENCE sepia.eval_set_cases_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.eval_set_cases_id_seq OWNED BY sepia.eval_set_cases.id;

CREATE TABLE sepia.eval_sets (
    id bigint NOT NULL,
    agent text NOT NULL,
    name text NOT NULL,
    filters jsonb DEFAULT '{}'::jsonb NOT NULL,
    level_cap integer NOT NULL,
    compartments text[] DEFAULT '{}'::text[] NOT NULL,
    made_by text NOT NULL,
    made_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE SEQUENCE sepia.eval_sets_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.eval_sets_id_seq OWNED BY sepia.eval_sets.id;

CREATE TABLE sepia.facts (
    id bigint NOT NULL,
    document_id text NOT NULL,
    object_type text NOT NULL,
    object_id text NOT NULL,
    property text,
    label text NOT NULL,
    value jsonb NOT NULL,
    said text NOT NULL,
    chunk_index integer,
    quote_start integer,
    quote_end integer,
    page integer,
    read_by text DEFAULT 'sepia'::text NOT NULL,
    confidence real,
    valid_from date,
    valid_to date,
    said_on date,
    stands text DEFAULT 'unsure'::text NOT NULL,
    state text DEFAULT 'found'::text NOT NULL,
    decided_by text,
    decided_at timestamp with time zone,
    run_id bigint,
    found_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE SEQUENCE sepia.facts_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.facts_id_seq OWNED BY sepia.facts.id;

CREATE TABLE sepia.file_reads (
    object_type text NOT NULL,
    object_id text NOT NULL,
    seen bigint NOT NULL,
    state text NOT NULL,
    attempts integer DEFAULT 0 NOT NULL,
    next_attempt timestamp with time zone,
    problem text,
    at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.filings (
    id bigint NOT NULL,
    document_id text NOT NULL,
    object_type text NOT NULL,
    object_id text NOT NULL,
    system text NOT NULL,
    folder text NOT NULL,
    name text NOT NULL,
    state text DEFAULT 'waiting'::text NOT NULL,
    attempts integer DEFAULT 0 NOT NULL,
    next_attempt timestamp with time zone DEFAULT now() NOT NULL,
    problem text,
    path text,
    created_by text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    filed_at timestamp with time zone
);

CREATE SEQUENCE sepia.filings_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.filings_id_seq OWNED BY sepia.filings.id;

CREATE TABLE sepia.first_admin_codes (
    id bigint NOT NULL,
    code_hash text NOT NULL,
    made_at timestamp with time zone DEFAULT now() NOT NULL,
    ends_at timestamp with time zone NOT NULL,
    used_at timestamp with time zone,
    used_by text,
    wrong integer DEFAULT 0 NOT NULL,
    waits_until timestamp with time zone
);

CREATE SEQUENCE sepia.first_admin_codes_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.first_admin_codes_id_seq OWNED BY sepia.first_admin_codes.id;

CREATE TABLE sepia.flags (
    id bigint NOT NULL,
    object_type text NOT NULL,
    object_id text NOT NULL,
    kind text NOT NULL,
    rule text,
    severity text NOT NULL,
    message text,
    evidence jsonb,
    level integer NOT NULL,
    compartments text[] NOT NULL,
    raised_by text,
    run_id bigint,
    opened_at timestamp with time zone DEFAULT now() NOT NULL,
    closed_at timestamp with time zone,
    closed_by text,
    closing_note text,
    CONSTRAINT flags_kind_check CHECK ((kind = ANY (ARRAY['rule'::text, 'hand'::text, 'rejected'::text])))
);

CREATE SEQUENCE sepia.flags_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.flags_id_seq OWNED BY sepia.flags.id;

CREATE TABLE sepia.folds (
    id bigint NOT NULL,
    object_type text NOT NULL,
    from_id text NOT NULL,
    into_id text NOT NULL,
    sync_id bigint,
    folded_by text,
    folded_at timestamp with time zone DEFAULT now() NOT NULL,
    duplicate bigint,
    from_level integer DEFAULT 0 NOT NULL,
    into_level integer DEFAULT 0 NOT NULL,
    record jsonb,
    rows text[] DEFAULT '{}'::text[] NOT NULL,
    links jsonb DEFAULT '[]'::jsonb NOT NULL,
    undone_by text,
    undone_at timestamp with time zone
);

CREATE SEQUENCE sepia.folds_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.folds_id_seq OWNED BY sepia.folds.id;

CREATE TABLE sepia.frozen_records (
    object_type text NOT NULL,
    object_id text NOT NULL,
    part_of_type text,
    part_of_id text,
    number text,
    frozen_at timestamp with time zone DEFAULT now() NOT NULL,
    frozen_by text NOT NULL,
    run_id bigint,
    frozen_sha256 text NOT NULL,
    snapshot jsonb,
    document_id text,
    document_sha256 text
);

CREATE TABLE sepia.ft_datasets (
    id bigint NOT NULL,
    name text NOT NULL,
    job text NOT NULL,
    format text NOT NULL,
    model_version text NOT NULL,
    exported_by text NOT NULL,
    examples integer NOT NULL,
    excluded_by_clearance integer DEFAULT 0 NOT NULL,
    redacted_values integer DEFAULT 0 NOT NULL,
    trained_level text,
    trained_compartments text[] DEFAULT '{}'::text[] NOT NULL,
    sha256 text NOT NULL,
    jsonl text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT ft_datasets_format_check CHECK ((format = ANY (ARRAY['sft'::text, 'dpo'::text])))
);

CREATE SEQUENCE sepia.ft_datasets_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.ft_datasets_id_seq OWNED BY sepia.ft_datasets.id;

CREATE TABLE sepia.ft_jobs (
    id bigint NOT NULL,
    dataset_id bigint NOT NULL,
    runner_name text NOT NULL,
    remote_job_id text,
    base_model text NOT NULL,
    method text NOT NULL,
    params jsonb DEFAULT '{}'::jsonb NOT NULL,
    state text NOT NULL,
    progress real DEFAULT 0 NOT NULL,
    artifact text,
    error text,
    started_by text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    finished_at timestamp with time zone,
    CONSTRAINT ft_jobs_method_check CHECK ((method = ANY (ARRAY['lora'::text, 'dpo'::text]))),
    CONSTRAINT ft_jobs_state_check CHECK ((state = ANY (ARRAY['queued'::text, 'training'::text, 'done'::text, 'failed'::text])))
);

CREATE SEQUENCE sepia.ft_jobs_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.ft_jobs_id_seq OWNED BY sepia.ft_jobs.id;

CREATE TABLE sepia.ft_models (
    id bigint NOT NULL,
    name text NOT NULL,
    base_model text NOT NULL,
    job_id bigint,
    dataset_hash text NOT NULL,
    runner_name text NOT NULL,
    artifact text NOT NULL,
    endpoint_name text,
    trained_level text,
    trained_compartments text[] DEFAULT '{}'::text[] NOT NULL,
    eval_run_id bigint,
    eval_pass_rate double precision,
    state text NOT NULL,
    promoted_job text,
    created_by text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    promoted_at timestamp with time zone,
    CONSTRAINT ft_models_state_check CHECK ((state = ANY (ARRAY['ready'::text, 'live'::text, 'retired'::text, 'rolled_back'::text])))
);

CREATE SEQUENCE sepia.ft_models_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.ft_models_id_seq OWNED BY sepia.ft_models.id;

CREATE TABLE sepia.ft_runners (
    name text NOT NULL,
    url text NOT NULL,
    runs text NOT NULL,
    highest_level text NOT NULL,
    compartments text[] DEFAULT '{}'::text[] NOT NULL,
    key_env text,
    created_by text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT ft_runners_runs_check CHECK ((runs = ANY (ARRAY['inside'::text, 'external'::text])))
);

CREATE TABLE sepia.gaps (
    id bigint NOT NULL,
    key text NOT NULL,
    kind text NOT NULL,
    object_type text,
    name text,
    object text,
    what text NOT NULL,
    why text NOT NULL,
    reported_by text NOT NULL,
    reporter_kind text NOT NULL,
    via text,
    level integer NOT NULL,
    compartments text[] DEFAULT '{}'::text[] NOT NULL,
    times integer DEFAULT 1 NOT NULL,
    reported_at timestamp with time zone DEFAULT now() NOT NULL,
    last_reported_at timestamp with time zone DEFAULT now() NOT NULL,
    change text,
    set_aside_at timestamp with time zone,
    set_aside_by text
);

CREATE SEQUENCE sepia.gaps_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.gaps_id_seq OWNED BY sepia.gaps.id;

CREATE TABLE sepia.group_mappings (
    group_name text NOT NULL,
    role text,
    level text NOT NULL,
    compartments text[] DEFAULT '{}'::text[] NOT NULL,
    made_by text NOT NULL,
    made_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.history (
    id bigint NOT NULL,
    sync_id bigint,
    object_type text NOT NULL,
    object_id text NOT NULL,
    property text NOT NULL,
    old_value jsonb,
    new_value jsonb,
    source text,
    run_id bigint,
    at timestamp with time zone,
    actor text
);

CREATE SEQUENCE sepia.history_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.history_id_seq OWNED BY sepia.history.id;

CREATE TABLE sepia.holdouts (
    id bigint NOT NULL,
    agent text NOT NULL,
    object_type text NOT NULL,
    object_id text NOT NULL,
    flag_id bigint,
    held_out boolean NOT NULL,
    share double precision NOT NULL,
    level integer NOT NULL,
    compartments text[] DEFAULT '{}'::text[] NOT NULL,
    chosen_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE SEQUENCE sepia.holdouts_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.holdouts_id_seq OWNED BY sepia.holdouts.id;

CREATE TABLE sepia.home_layouts (
    person text NOT NULL,
    tiles jsonb NOT NULL,
    set_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.identity (
    object_type text NOT NULL,
    source_id text NOT NULL,
    object_id text NOT NULL,
    source text NOT NULL,
    first_sync bigint NOT NULL,
    last_seen bigint NOT NULL
);

CREATE TABLE sepia.investigations (
    id bigint NOT NULL,
    owner text NOT NULL,
    question text NOT NULL,
    started_from jsonb,
    canvas jsonb DEFAULT '{}'::jsonb NOT NULL,
    ended jsonb,
    opened_at timestamp with time zone DEFAULT now() NOT NULL,
    saved_at timestamp with time zone DEFAULT now() NOT NULL,
    question_level integer DEFAULT 1000 NOT NULL,
    question_compartments text[] DEFAULT '{}'::text[] NOT NULL,
    question_about text
);

CREATE SEQUENCE sepia.investigations_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.investigations_id_seq OWNED BY sepia.investigations.id;

CREATE TABLE sepia.invites (
    id bigint NOT NULL,
    person text NOT NULL,
    link_hash text NOT NULL,
    made_by text NOT NULL,
    made_at timestamp with time zone DEFAULT now() NOT NULL,
    ends_at timestamp with time zone NOT NULL,
    used_at timestamp with time zone,
    revoked_at timestamp with time zone
);

CREATE SEQUENCE sepia.invites_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.invites_id_seq OWNED BY sepia.invites.id;

CREATE TABLE sepia.job_tiers (
    job text NOT NULL,
    endpoint_name text NOT NULL,
    added_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.known_types (
    actor_id text NOT NULL,
    type text NOT NULL,
    discovered_at timestamp with time zone DEFAULT now() NOT NULL,
    discovered_in bigint,
    last_used_at timestamp with time zone DEFAULT now() NOT NULL,
    last_used_in bigint,
    uses integer DEFAULT 0 NOT NULL
);

CREATE TABLE sepia.languages (
    person text NOT NULL,
    language text NOT NULL,
    set_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.level_floors (
    object_type text NOT NULL,
    object_id text NOT NULL,
    why text NOT NULL,
    level integer DEFAULT 0 NOT NULL,
    held boolean DEFAULT false NOT NULL
);

CREATE TABLE sepia.links (
    from_type text NOT NULL,
    link text NOT NULL,
    from_id text NOT NULL,
    to_type text NOT NULL,
    to_id text NOT NULL
);

CREATE TABLE sepia.logins (
    token_hash text NOT NULL,
    actor_id text NOT NULL,
    started_at timestamp with time zone DEFAULT now() NOT NULL,
    seen_at timestamp with time zone DEFAULT now() NOT NULL,
    ends_at timestamp with time zone NOT NULL
);

CREATE TABLE sepia.mail_app_passwords (
    id text NOT NULL,
    owner text NOT NULL,
    address text NOT NULL,
    name text NOT NULL,
    made_at timestamp with time zone DEFAULT now() NOT NULL,
    revoked_at timestamp with time zone,
    revoked_why text
);

CREATE TABLE sepia.mail_image_senders (
    person_id text NOT NULL,
    sender text NOT NULL,
    made_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.mail_inbox (
    system text NOT NULL,
    validity bigint,
    last_uid bigint,
    read_at timestamp with time zone,
    problem text,
    cursor text
);

CREATE TABLE sepia.mail_messages (
    id bigint NOT NULL,
    key text NOT NULL,
    person text NOT NULL,
    address text NOT NULL,
    system text NOT NULL,
    kind text NOT NULL,
    subject text,
    body text,
    level integer DEFAULT 0 NOT NULL,
    compartments text[] DEFAULT '{}'::text[] NOT NULL,
    state text DEFAULT 'waiting'::text NOT NULL,
    attempts integer DEFAULT 0 NOT NULL,
    next_attempt timestamp with time zone DEFAULT now() NOT NULL,
    message_id text,
    problem text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    sent_at timestamp with time zone,
    CONSTRAINT mail_messages_state_check CHECK ((state = ANY (ARRAY['waiting'::text, 'sending'::text, 'sent'::text, 'failed'::text, 'unknown'::text, 'dropped'::text])))
);

CREATE SEQUENCE sepia.mail_messages_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.mail_messages_id_seq OWNED BY sepia.mail_messages.id;

CREATE TABLE sepia.mail_people (
    person text NOT NULL,
    address text NOT NULL,
    digest boolean DEFAULT false NOT NULL,
    set_by text NOT NULL,
    set_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.mail_replies (
    id bigint NOT NULL,
    system text NOT NULL,
    message_key text NOT NULL,
    run_id bigint,
    object text,
    state text NOT NULL,
    sender text,
    sent_to text,
    subject text,
    body text DEFAULT ''::text NOT NULL,
    quoted boolean DEFAULT false NOT NULL,
    truncated boolean DEFAULT false NOT NULL,
    automatic boolean DEFAULT false NOT NULL,
    attachments integer DEFAULT 0 NOT NULL,
    level integer DEFAULT 0 NOT NULL,
    sent_at timestamp with time zone,
    received_at timestamp with time zone DEFAULT now() NOT NULL,
    handled_by text,
    handled_at timestamp with time zone,
    CONSTRAINT mail_replies_state_check CHECK ((state = ANY (ARRAY['answered'::text, 'held'::text, 'dropped'::text])))
);

CREATE SEQUENCE sepia.mail_replies_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.mail_replies_id_seq OWNED BY sepia.mail_replies.id;

CREATE TABLE sepia.managed_mailboxes (
    address text NOT NULL,
    kind text NOT NULL,
    owner text,
    level integer DEFAULT 0 NOT NULL,
    reader_roles text[] DEFAULT '{}'::text[] NOT NULL,
    shared_with text[] DEFAULT '{}'::text[] NOT NULL,
    state text DEFAULT 'due'::text NOT NULL,
    problem text,
    made_by text,
    made_at timestamp with time zone DEFAULT now() NOT NULL,
    suspended_at timestamp with time zone
);

CREATE TABLE sepia.managed_resources (
    id bigint NOT NULL,
    kind text NOT NULL,
    name text NOT NULL,
    capability text NOT NULL,
    source text,
    state text DEFAULT 'running'::text NOT NULL,
    settings jsonb DEFAULT '{}'::jsonb NOT NULL,
    details jsonb DEFAULT '{}'::jsonb NOT NULL,
    problem text,
    made_by text NOT NULL,
    made_at timestamp with time zone DEFAULT now() NOT NULL,
    changed_by text,
    changed_at timestamp with time zone DEFAULT now() NOT NULL,
    checked_at timestamp with time zone
);

CREATE SEQUENCE sepia.managed_resources_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.managed_resources_id_seq OWNED BY sepia.managed_resources.id;

CREATE TABLE sepia.managed_services (
    kind text NOT NULL,
    key_id text NOT NULL,
    nonce bytea NOT NULL,
    sealed bytea NOT NULL,
    made_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.matches (
    id bigint NOT NULL,
    from_type text NOT NULL,
    link text NOT NULL,
    from_id text NOT NULL,
    to_type text NOT NULL,
    to_id text NOT NULL,
    score real NOT NULL,
    reasons jsonb DEFAULT '[]'::jsonb NOT NULL,
    state text DEFAULT 'open'::text NOT NULL,
    found_at timestamp with time zone DEFAULT now() NOT NULL,
    found_sync bigint,
    seen_sync bigint,
    decided_by text,
    decided_at timestamp with time zone,
    note text
);

CREATE SEQUENCE sepia.matches_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.matches_id_seq OWNED BY sepia.matches.id;

CREATE TABLE sepia.merges (
    object_type text NOT NULL,
    from_id text NOT NULL,
    into_id text NOT NULL,
    sync_id bigint NOT NULL,
    level integer,
    merged_by text,
    merged_at timestamp with time zone
);

CREATE TABLE sepia.message_passages (
    id bigint NOT NULL,
    message_id bigint NOT NULL,
    part integer NOT NULL,
    char_start integer NOT NULL,
    char_end integer NOT NULL,
    words tsvector NOT NULL,
    about text,
    about_words tsvector,
    embedding vector(384),
    embedded_with text
);

CREATE SEQUENCE sepia.message_passages_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.message_passages_id_seq OWNED BY sepia.message_passages.id;

CREATE TABLE sepia.model_calls (
    id bigint NOT NULL,
    at timestamp with time zone DEFAULT now() NOT NULL,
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

CREATE SEQUENCE sepia.model_calls_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.model_calls_id_seq OWNED BY sepia.model_calls.id;

CREATE TABLE sepia.model_releases (
    number integer NOT NULL,
    version text NOT NULL,
    change text,
    kind text NOT NULL,
    published_by text,
    published_at timestamp with time zone DEFAULT now() NOT NULL,
    ontology text NOT NULL,
    bindings text NOT NULL,
    connectors jsonb DEFAULT '[]'::jsonb NOT NULL,
    review jsonb DEFAULT '{}'::jsonb NOT NULL,
    rolls_back_to integer,
    reason text
);

CREATE TABLE sepia.model_search (
    version text NOT NULL,
    name text NOT NULL,
    level integer NOT NULL,
    compartments text[] NOT NULL,
    text text NOT NULL,
    embedding vector(384),
    embedded_with text
);

CREATE TABLE sepia.model_versions (
    version text NOT NULL,
    language text NOT NULL,
    model jsonb NOT NULL,
    first_seen timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.oidc_pending (
    state text NOT NULL,
    verifier text NOT NULL,
    nonce text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.onboarding_reviews (
    name text NOT NULL,
    part text NOT NULL,
    hash text NOT NULL,
    reviewed_by text NOT NULL,
    reviewed_at timestamp with time zone DEFAULT now() NOT NULL,
    carried_from text
);

CREATE TABLE sepia.onboarding_steps (
    name text NOT NULL,
    n integer NOT NULL,
    message jsonb NOT NULL
);

CREATE TABLE sepia.onboardings (
    name text NOT NULL,
    goal text NOT NULL,
    levels text[] NOT NULL,
    sources jsonb NOT NULL,
    state text NOT NULL,
    profile jsonb,
    samples_allowed_by text,
    draft_saw_values boolean DEFAULT false NOT NULL,
    ontology text DEFAULT ''::text NOT NULL,
    bindings text DEFAULT ''::text NOT NULL,
    version text,
    trial jsonb,
    summary text DEFAULT ''::text NOT NULL,
    guesses jsonb DEFAULT '[]'::jsonb NOT NULL,
    notes text,
    started_at timestamp with time zone DEFAULT now() NOT NULL,
    changed_at timestamp with time zone DEFAULT now() NOT NULL,
    seed jsonb,
    started_by text,
    started_level integer,
    started_compartments text[],
    drafted_with text,
    installs_pack text,
    joined jsonb DEFAULT '[]'::jsonb NOT NULL,
    CONSTRAINT onboardings_state_check CHECK ((state = ANY (ARRAY['connected'::text, 'profiled'::text, 'drafting'::text, 'drafted'::text, 'changes_requested'::text, 'published'::text, 'abandoned'::text])))
);

CREATE TABLE sepia.outbox (
    run_id bigint NOT NULL,
    system text NOT NULL,
    operation text NOT NULL,
    params jsonb NOT NULL,
    idempotency_key text NOT NULL,
    attempts integer DEFAULT 0 NOT NULL,
    next_attempt timestamp with time zone DEFAULT now() NOT NULL,
    finished_at timestamp with time zone
);

CREATE TABLE sepia.packs (
    id text NOT NULL,
    origin text DEFAULT 'workspace'::text NOT NULL,
    name text,
    language text,
    files jsonb DEFAULT '{}'::jsonb NOT NULL,
    reviewed_operations jsonb DEFAULT '{}'::jsonb NOT NULL,
    created_by text,
    updated_at timestamp with time zone DEFAULT now()
);

CREATE TABLE sepia.ping_choices (
    person text NOT NULL,
    kind text NOT NULL,
    place text NOT NULL,
    often text NOT NULL,
    set_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT ping_choices_kind_check CHECK ((kind = ANY (ARRAY['mention'::text, 'watch'::text, 'past_due'::text]))),
    CONSTRAINT ping_choices_often_check CHECK ((often = ANY (ARRAY['now'::text, 'digest'::text]))),
    CONSTRAINT ping_choices_place_check CHECK ((place = ANY (ARRAY['channel'::text, 'email'::text, 'sepia'::text])))
);

CREATE TABLE sepia.pings (
    id bigint NOT NULL,
    key text NOT NULL,
    person text NOT NULL,
    kind text NOT NULL,
    place text NOT NULL,
    often text NOT NULL,
    object text,
    item_id bigint,
    comment_id bigint,
    state text DEFAULT 'pending'::text NOT NULL,
    message_key text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    sent_at timestamp with time zone,
    CONSTRAINT pings_state_check CHECK ((state = ANY (ARRAY['pending'::text, 'sent'::text, 'digested'::text, 'dropped'::text])))
);

CREATE SEQUENCE sepia.pings_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.pings_id_seq OWNED BY sepia.pings.id;

CREATE TABLE sepia.pins (
    id bigint NOT NULL,
    actor text NOT NULL,
    kind text NOT NULL,
    item bigint NOT NULL,
    pinned_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE SEQUENCE sepia.pins_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.pins_id_seq OWNED BY sepia.pins.id;

CREATE TABLE sepia.pipeline_runs (
    id bigint NOT NULL,
    kind text NOT NULL,
    about text,
    started_by text NOT NULL,
    started_at timestamp with time zone DEFAULT now() NOT NULL,
    finished_at timestamp with time zone,
    ok boolean,
    result jsonb,
    CONSTRAINT pipeline_runs_kind_check CHECK ((kind = ANY (ARRAY['sync'::text, 'profile'::text, 'draft'::text])))
);

CREATE SEQUENCE sepia.pipeline_runs_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.pipeline_runs_id_seq OWNED BY sepia.pipeline_runs.id;

CREATE TABLE sepia.private_peers (
    source text NOT NULL,
    host text NOT NULL,
    port integer NOT NULL,
    pinned_by text NOT NULL,
    pinned_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.public_forms (
    id bigint NOT NULL,
    app text NOT NULL,
    name text NOT NULL,
    slug text NOT NULL,
    level integer NOT NULL,
    compartments text[] DEFAULT '{}'::text[] NOT NULL,
    turned_on_by text NOT NULL,
    turned_on_at timestamp with time zone DEFAULT now() NOT NULL,
    turned_off_by text,
    turned_off_at timestamp with time zone
);

CREATE SEQUENCE sepia.public_forms_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.public_forms_id_seq OWNED BY sepia.public_forms.id;

CREATE TABLE sepia.public_link_events (
    id bigint NOT NULL,
    link_id bigint NOT NULL,
    at timestamp with time zone DEFAULT now() NOT NULL,
    event text NOT NULL,
    detail jsonb DEFAULT '{}'::jsonb NOT NULL
);

CREATE SEQUENCE sepia.public_link_events_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.public_link_events_id_seq OWNED BY sepia.public_link_events.id;

CREATE TABLE sepia.public_links (
    id bigint NOT NULL,
    app text NOT NULL,
    name text NOT NULL,
    object_type text NOT NULL,
    object_id text NOT NULL,
    document_id text,
    document_sha256 text,
    token_hash text,
    signer_name text,
    address text NOT NULL,
    message text,
    level integer NOT NULL,
    compartments text[] DEFAULT '{}'::text[] NOT NULL,
    made_by text NOT NULL,
    made_at timestamp with time zone DEFAULT now() NOT NULL,
    expires_at timestamp with time zone NOT NULL,
    sent_at timestamp with time zone,
    opened_at timestamp with time zone,
    opens integer DEFAULT 0 NOT NULL,
    code_hash text,
    code_sent_at timestamp with time zone,
    codes_sent integer DEFAULT 0 NOT NULL,
    wrong_codes integer DEFAULT 0 NOT NULL,
    confirmed_at timestamp with time zone,
    locked_at timestamp with time zone,
    revoked_at timestamp with time zone,
    revoked_by text,
    revoked_why text,
    signed_at timestamp with time zone,
    signed_name text,
    signed_from text,
    signed_document_id text,
    signed_document_sha256 text,
    run_id bigint
);

CREATE SEQUENCE sepia.public_links_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.public_links_id_seq OWNED BY sepia.public_links.id;

CREATE TABLE sepia.public_messages (
    id bigint NOT NULL,
    link_id bigint NOT NULL,
    kind text NOT NULL,
    system text NOT NULL,
    app_url text NOT NULL,
    subject text NOT NULL,
    body text NOT NULL,
    document_id text,
    state text DEFAULT 'waiting'::text NOT NULL,
    attempts integer DEFAULT 0 NOT NULL,
    problem text,
    message_id text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    next_attempt timestamp with time zone DEFAULT now() NOT NULL,
    sent_at timestamp with time zone
);

CREATE SEQUENCE sepia.public_messages_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.public_messages_id_seq OWNED BY sepia.public_messages.id;

CREATE TABLE sepia.quarantine (
    object_type text NOT NULL,
    object_id text NOT NULL,
    reasons jsonb NOT NULL,
    source_row jsonb,
    first_sync bigint NOT NULL,
    last_sync bigint NOT NULL,
    resolved_sync bigint
);

CREATE TABLE sepia.questions (
    id bigint NOT NULL,
    item_id bigint NOT NULL,
    agent text NOT NULL,
    person text NOT NULL,
    text text NOT NULL,
    facts jsonb DEFAULT '[]'::jsonb NOT NULL,
    names text[] DEFAULT '{}'::text[] NOT NULL,
    draft_saw_values boolean DEFAULT false NOT NULL,
    session_id bigint,
    state text DEFAULT 'asked'::text NOT NULL,
    asked_at timestamp with time zone DEFAULT now() NOT NULL,
    place text,
    delivered_at timestamp with time zone,
    answer text,
    answer_level integer,
    answer_compartments text[],
    answered_through text,
    answered_at timestamp with time zone,
    writer_level integer,
    writer_compartments text[],
    CONSTRAINT questions_state_check CHECK ((state = ANY (ARRAY['asked'::text, 'answered'::text, 'withdrawn'::text])))
);

CREATE SEQUENCE sepia.questions_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.questions_id_seq OWNED BY sepia.questions.id;

CREATE TABLE sepia.read_marks (
    source text NOT NULL,
    entity text NOT NULL,
    column_name text NOT NULL,
    high_water text,
    reads_since_full integer DEFAULT 0 NOT NULL
);

CREATE TABLE sepia.roles (
    id text NOT NULL,
    name text NOT NULL,
    spaces text[] DEFAULT '{}'::text[] NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    level text,
    compartments text[]
);

CREATE TABLE sepia.run_quotes (
    run_id bigint NOT NULL,
    param text NOT NULL,
    document_id text NOT NULL,
    chunk_index integer NOT NULL,
    quote_start integer NOT NULL,
    quote_end integer NOT NULL,
    read_by_kind text NOT NULL,
    read_by text NOT NULL,
    model text,
    confidence real,
    corrects bigint,
    read_value jsonb,
    at timestamp with time zone DEFAULT now() NOT NULL,
    passage text,
    passage_page integer
);

CREATE TABLE sepia.runs (
    id bigint NOT NULL,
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
    state text NOT NULL,
    message text,
    result jsonb,
    undo_params jsonb,
    undoes bigint,
    settled_by text,
    settle_note text,
    settled_level integer,
    settled_compartments text[],
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    finished_at timestamp with time zone,
    evidence jsonb,
    session_id bigint,
    over_budget boolean DEFAULT false NOT NULL,
    room_id bigint,
    goes_at timestamp with time zone,
    went_at timestamp with time zone,
    stopped_by text,
    stopped_at timestamp with time zone,
    imported text,
    CONSTRAINT runs_state_check CHECK ((state = ANY (ARRAY['waiting'::text, 'pending'::text, 'unknown'::text, 'done'::text, 'rejected'::text, 'not_done'::text, 'declined'::text, 'withdrawn'::text])))
);

CREATE SEQUENCE sepia.runs_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.runs_id_seq OWNED BY sepia.runs.id;

CREATE TABLE sepia.scans (
    document_id text NOT NULL,
    sha256 text NOT NULL,
    state text DEFAULT 'waiting'::text NOT NULL,
    bytes bytea,
    model text,
    attempts integer DEFAULT 0 NOT NULL,
    next_attempt timestamp with time zone DEFAULT now() NOT NULL,
    problem text,
    at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.seal_links (
    token_hash text NOT NULL,
    source text NOT NULL,
    connector text NOT NULL,
    system text NOT NULL,
    preset text,
    asked_by text NOT NULL,
    asked_through text,
    asked_client text,
    made_at timestamp with time zone DEFAULT now() NOT NULL,
    ends_at timestamp with time zone NOT NULL,
    used_at timestamp with time zone,
    used_by text,
    cancelled_at timestamp with time zone
);

CREATE TABLE sepia.sealed_keys (
    slot text NOT NULL,
    used_by text NOT NULL,
    key_id text NOT NULL,
    nonce bytea NOT NULL,
    sealed bytea NOT NULL,
    given_by text NOT NULL,
    given_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.search (
    object_type text NOT NULL,
    object_id text NOT NULL,
    part text NOT NULL,
    level integer NOT NULL,
    compartments text[] NOT NULL,
    version text NOT NULL,
    vectorised boolean NOT NULL,
    text text NOT NULL,
    about text,
    words tsvector GENERATED ALWAYS AS (((to_tsvector('simple'::regconfig, text) || to_tsvector('english'::regconfig, text)) || to_tsvector('german'::regconfig, text))) STORED,
    embedding vector(384),
    embedded_with text,
    folded tsvector
);

CREATE TABLE sepia.sequences (
    scope text NOT NULL,
    pattern text NOT NULL,
    last bigint NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.service_accounts (
    actor_id text NOT NULL,
    name text NOT NULL,
    made_by text NOT NULL,
    made_at timestamp with time zone DEFAULT now() NOT NULL,
    tool text,
    belongs_to text
);

CREATE TABLE sepia.session_feedback (
    id bigint NOT NULL,
    session_id bigint NOT NULL,
    turn_n integer DEFAULT 1 NOT NULL,
    actor_id text NOT NULL,
    rating text NOT NULL,
    note text DEFAULT ''::text NOT NULL,
    writer_level integer DEFAULT 0 NOT NULL,
    writer_compartments text[] DEFAULT '{}'::text[] NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT session_feedback_rating_check CHECK ((rating = ANY (ARRAY['right'::text, 'wrong'::text])))
);

CREATE SEQUENCE sepia.session_feedback_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.session_feedback_id_seq OWNED BY sepia.session_feedback.id;

CREATE TABLE sepia.session_steps (
    session_id bigint NOT NULL,
    n integer NOT NULL,
    message jsonb NOT NULL,
    call_ref text,
    tool text,
    args jsonb,
    result jsonb,
    at timestamp with time zone
);

CREATE TABLE sepia.session_turns (
    session_id bigint NOT NULL,
    n integer NOT NULL,
    question text NOT NULL,
    answer jsonb,
    problem text,
    asked_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.sessions (
    id bigint NOT NULL,
    kind text NOT NULL,
    actor_id text NOT NULL,
    endpoint text NOT NULL,
    level_cap integer NOT NULL,
    compartments text[] NOT NULL,
    flag_id bigint,
    state text NOT NULL,
    answer jsonb,
    problem text,
    started_at timestamp with time zone DEFAULT now() NOT NULL,
    finished_at timestamp with time zone,
    preview boolean DEFAULT false NOT NULL,
    work_id bigint,
    CONSTRAINT sessions_kind_check CHECK ((kind = ANY (ARRAY['copilot'::text, 'agent'::text]))),
    CONSTRAINT sessions_state_check CHECK ((state = ANY (ARRAY['running'::text, 'answered'::text, 'gave_up'::text, 'failed'::text])))
);

CREATE SEQUENCE sepia.sessions_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.sessions_id_seq OWNED BY sepia.sessions.id;

CREATE TABLE sepia.sets_seen (
    id bigint NOT NULL,
    actor text NOT NULL,
    definition jsonb NOT NULL,
    came_from jsonb,
    at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE SEQUENCE sepia.sets_seen_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.sets_seen_id_seq OWNED BY sepia.sets_seen.id;

CREATE TABLE sepia.settings (
    key text NOT NULL,
    value jsonb NOT NULL
);

CREATE TABLE sepia.shares (
    id bigint NOT NULL,
    kind text NOT NULL,
    item bigint NOT NULL,
    person text,
    team_id text,
    shared_by text NOT NULL,
    shared_at timestamp with time zone DEFAULT now() NOT NULL,
    can_edit boolean DEFAULT false NOT NULL,
    object text
);

CREATE SEQUENCE sepia.shares_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.shares_id_seq OWNED BY sepia.shares.id;

CREATE TABLE sepia.sign_in_failures (
    name text NOT NULL,
    at timestamp with time zone DEFAULT now() NOT NULL,
    source text
);

CREATE TABLE sepia.sign_in_groups (
    actor_id text NOT NULL,
    groups text[] DEFAULT '{}'::text[] NOT NULL,
    seen_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.slack_codes (
    code_hash text NOT NULL,
    person text NOT NULL,
    ends_at timestamp with time zone NOT NULL
);

CREATE TABLE sepia.slack_links (
    person text NOT NULL,
    slack_team text DEFAULT ''::text NOT NULL,
    slack_user text NOT NULL,
    digest boolean DEFAULT false NOT NULL,
    linked_by text NOT NULL,
    linked_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.slack_messages (
    id bigint NOT NULL,
    key text NOT NULL,
    person text,
    slack_user text NOT NULL,
    kind text NOT NULL,
    method text NOT NULL,
    body jsonb,
    level integer DEFAULT 0 NOT NULL,
    compartments text[] DEFAULT '{}'::text[] NOT NULL,
    state text DEFAULT 'waiting'::text NOT NULL,
    attempts integer DEFAULT 0 NOT NULL,
    next_attempt timestamp with time zone DEFAULT now() NOT NULL,
    ts text,
    problem text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    sent_at timestamp with time zone,
    channel text,
    CONSTRAINT slack_messages_method_check CHECK ((method = ANY (ARRAY['chat.postMessage'::text, 'chat.update'::text]))),
    CONSTRAINT slack_messages_state_check CHECK ((state = ANY (ARRAY['preparing'::text, 'waiting'::text, 'sending'::text, 'sent'::text, 'failed'::text, 'unknown'::text, 'dropped'::text])))
);

CREATE SEQUENCE sepia.slack_messages_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.slack_messages_id_seq OWNED BY sepia.slack_messages.id;

CREATE TABLE sepia.slack_requests (
    signature text NOT NULL,
    seen_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.source_checks (
    id bigint NOT NULL,
    source text NOT NULL,
    connector text NOT NULL,
    checked_by text NOT NULL,
    checked_at timestamp with time zone DEFAULT now() NOT NULL,
    ok boolean NOT NULL,
    outcome jsonb DEFAULT '{}'::jsonb NOT NULL
);

CREATE SEQUENCE sepia.source_checks_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.source_checks_id_seq OWNED BY sepia.source_checks.id;

CREATE TABLE sepia.source_logins (
    source text NOT NULL,
    connector text NOT NULL,
    how text NOT NULL,
    key_id text NOT NULL,
    nonce bytea NOT NULL,
    sealed bytea NOT NULL,
    given_by text NOT NULL,
    given_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.source_sign_ins (
    state text NOT NULL,
    source text NOT NULL,
    connector text NOT NULL,
    verifier text NOT NULL,
    redirect text NOT NULL,
    started_by text NOT NULL,
    started_at timestamp with time zone DEFAULT now() NOT NULL,
    asked jsonb
);

CREATE TABLE sepia.source_syncs (
    source text NOT NULL,
    last_tried timestamp with time zone NOT NULL,
    last_read timestamp with time zone,
    last_sync bigint,
    rows bigint,
    problems jsonb
);

CREATE TABLE sepia.sync_cursors (
    source text NOT NULL,
    entity text NOT NULL,
    track text NOT NULL,
    cursor text,
    reads_since_full integer DEFAULT 0 NOT NULL,
    read_at timestamp with time zone DEFAULT now() NOT NULL,
    whole_at timestamp with time zone,
    expired_at timestamp with time zone
);

CREATE TABLE sepia.syncs (
    id bigint NOT NULL,
    version text NOT NULL,
    started_at timestamp with time zone DEFAULT now() NOT NULL,
    raw_path text,
    stats jsonb
);

CREATE SEQUENCE sepia.syncs_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.syncs_id_seq OWNED BY sepia.syncs.id;

CREATE TABLE sepia.team_members (
    team_id text NOT NULL,
    person text NOT NULL
);

CREATE TABLE sepia.teams (
    id text NOT NULL,
    name text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.teams_activities (
    key text NOT NULL,
    seen_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.teams_codes (
    code_hash text NOT NULL,
    person text NOT NULL,
    ends_at timestamp with time zone NOT NULL
);

CREATE TABLE sepia.teams_links (
    person text NOT NULL,
    aad_object_id text NOT NULL,
    teams_user text,
    conversation text,
    digest boolean DEFAULT false NOT NULL,
    linked_by text NOT NULL,
    linked_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.teams_messages (
    id bigint NOT NULL,
    key text NOT NULL,
    person text,
    to_user text NOT NULL,
    channel text,
    conversation text,
    replaces text,
    kind text NOT NULL,
    method text NOT NULL,
    body jsonb,
    level integer DEFAULT 0 NOT NULL,
    compartments text[] DEFAULT '{}'::text[] NOT NULL,
    state text DEFAULT 'waiting'::text NOT NULL,
    attempts integer DEFAULT 0 NOT NULL,
    next_attempt timestamp with time zone DEFAULT now() NOT NULL,
    activity text,
    problem text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    sent_at timestamp with time zone,
    CONSTRAINT teams_messages_method_check CHECK ((method = ANY (ARRAY['send'::text, 'update'::text]))),
    CONSTRAINT teams_messages_state_check CHECK ((state = ANY (ARRAY['preparing'::text, 'waiting'::text, 'sending'::text, 'sent'::text, 'failed'::text, 'unknown'::text, 'dropped'::text])))
);

CREATE SEQUENCE sepia.teams_messages_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.teams_messages_id_seq OWNED BY sepia.teams_messages.id;

CREATE TABLE sepia.transform_runs (
    id bigint NOT NULL,
    sync_id bigint,
    step text NOT NULL,
    state text NOT NULL,
    why text,
    reason text,
    rows bigint,
    millis bigint,
    inputs jsonb DEFAULT '[]'::jsonb NOT NULL,
    checks jsonb DEFAULT '[]'::jsonb NOT NULL,
    drift jsonb DEFAULT '[]'::jsonb NOT NULL,
    ran_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE SEQUENCE sepia.transform_runs_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.transform_runs_id_seq OWNED BY sepia.transform_runs.id;

CREATE TABLE sepia.views (
    id bigint NOT NULL,
    owner text NOT NULL,
    title text NOT NULL,
    type text NOT NULL,
    spec jsonb NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    writer_level integer DEFAULT 1000 NOT NULL,
    writer_compartments text[] DEFAULT '{}'::text[] NOT NULL
);

CREATE SEQUENCE sepia.views_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.views_id_seq OWNED BY sepia.views.id;

CREATE TABLE sepia.visits (
    actor text NOT NULL,
    began timestamp with time zone NOT NULL,
    latest timestamp with time zone NOT NULL,
    previous timestamp with time zone
);

CREATE TABLE sepia.watches (
    id bigint NOT NULL,
    watched_by text NOT NULL,
    level integer NOT NULL,
    compartments text[] DEFAULT '{}'::text[] NOT NULL,
    about jsonb NOT NULL,
    said text NOT NULL,
    rule text NOT NULL,
    need_level integer NOT NULL,
    need_compartments text[] DEFAULT '{}'::text[] NOT NULL,
    change text,
    made_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE SEQUENCE sepia.watches_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.watches_id_seq OWNED BY sepia.watches.id;

CREATE TABLE sepia.widget_cache (
    widget_id bigint NOT NULL,
    viewer text NOT NULL,
    about text DEFAULT ''::text NOT NULL,
    stamp text NOT NULL,
    result jsonb NOT NULL,
    made_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE sepia.widget_values (
    widget_id bigint NOT NULL,
    viewer text NOT NULL,
    day date NOT NULL,
    value jsonb NOT NULL
);

CREATE TABLE sepia.widgets (
    id bigint NOT NULL,
    dashboard_id bigint NOT NULL,
    "position" integer NOT NULL,
    title text NOT NULL,
    kind text NOT NULL,
    source jsonb NOT NULL,
    wide boolean DEFAULT false NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    width integer,
    writer_level integer DEFAULT 1000 NOT NULL,
    writer_compartments text[] DEFAULT '{}'::text[] NOT NULL,
    session_id bigint,
    CONSTRAINT widgets_kind_check CHECK ((kind = ANY (ARRAY['number'::text, 'bars'::text, 'line'::text, 'table'::text, 'records'::text, 'flags'::text, 'decisions'::text, 'graph'::text, 'heading'::text])))
);

CREATE SEQUENCE sepia.widgets_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.widgets_id_seq OWNED BY sepia.widgets.id;

CREATE TABLE sepia.work_events (
    id bigint NOT NULL,
    item_id bigint NOT NULL,
    at timestamp with time zone DEFAULT now() NOT NULL,
    actor text NOT NULL,
    kind text NOT NULL,
    text text,
    run_id bigint,
    session_id bigint,
    level integer DEFAULT 0 NOT NULL,
    compartments text[] DEFAULT '{}'::text[] NOT NULL,
    CONSTRAINT work_events_kind_check CHECK ((kind = ANY (ARRAY['opened'::text, 'note'::text, 'assigned'::text, 'state'::text, 'action'::text, 'session'::text, 'access_asked'::text])))
);

CREATE SEQUENCE sepia.work_events_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.work_events_id_seq OWNED BY sepia.work_events.id;

CREATE TABLE sepia.work_items (
    id bigint NOT NULL,
    object text NOT NULL,
    flag_id bigint,
    title text NOT NULL,
    origin text NOT NULL,
    made_by text NOT NULL,
    owner_kind text,
    owner text,
    state text DEFAULT 'open'::text NOT NULL,
    due_at timestamp with time zone,
    evidence jsonb,
    level integer NOT NULL,
    compartments text[] NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    closed_at timestamp with time zone,
    outcome text,
    writer_level integer DEFAULT 0 NOT NULL,
    writer_compartments text[] DEFAULT '{}'::text[] NOT NULL,
    outcome_level integer,
    outcome_compartments text[],
    CONSTRAINT work_items_check CHECK (((owner_kind IS NULL) = (owner IS NULL))),
    CONSTRAINT work_items_origin_check CHECK ((origin = ANY (ARRAY['rule'::text, 'person'::text, 'agent'::text]))),
    CONSTRAINT work_items_owner_kind_check CHECK ((owner_kind = ANY (ARRAY['person'::text, 'team'::text, 'agent'::text]))),
    CONSTRAINT work_items_state_check CHECK ((state = ANY (ARRAY['open'::text, 'in_progress'::text, 'waiting'::text, 'done'::text, 'resolved'::text, 'dropped'::text])))
);

CREATE SEQUENCE sepia.work_items_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE sepia.work_items_id_seq OWNED BY sepia.work_items.id;

CREATE TABLE sepia.work_routing (
    rule text NOT NULL,
    owner_kind text NOT NULL,
    owner text NOT NULL,
    due_days integer,
    CONSTRAINT work_routing_due_days_check CHECK ((due_days > 0)),
    CONSTRAINT work_routing_owner_kind_check CHECK ((owner_kind = ANY (ARRAY['person'::text, 'team'::text, 'agent'::text])))
);

ALTER TABLE ONLY sepia.agent_eval_results ALTER COLUMN id SET DEFAULT nextval('sepia.agent_eval_results_id_seq'::regclass);

ALTER TABLE ONLY sepia.agent_eval_runs ALTER COLUMN id SET DEFAULT nextval('sepia.agent_eval_runs_id_seq'::regclass);

ALTER TABLE ONLY sepia.agent_notes ALTER COLUMN id SET DEFAULT nextval('sepia.agent_notes_id_seq'::regclass);

ALTER TABLE ONLY sepia.agent_room ALTER COLUMN id SET DEFAULT nextval('sepia.agent_room_id_seq'::regclass);

ALTER TABLE ONLY sepia.agent_work ALTER COLUMN id SET DEFAULT nextval('sepia.agent_work_id_seq'::regclass);

ALTER TABLE ONLY sepia.ai_tokens ALTER COLUMN id SET DEFAULT nextval('sepia.ai_tokens_id_seq'::regclass);

ALTER TABLE ONLY sepia.app_drafts ALTER COLUMN id SET DEFAULT nextval('sepia.app_drafts_id_seq'::regclass);

ALTER TABLE ONLY sepia.audit ALTER COLUMN id SET DEFAULT nextval('sepia.audit_id_seq'::regclass);

ALTER TABLE ONLY sepia.backup_checks ALTER COLUMN id SET DEFAULT nextval('sepia.backup_checks_id_seq'::regclass);

ALTER TABLE ONLY sepia.backups ALTER COLUMN id SET DEFAULT nextval('sepia.backups_id_seq'::regclass);

ALTER TABLE ONLY sepia.case_items ALTER COLUMN id SET DEFAULT nextval('sepia.case_items_id_seq'::regclass);

ALTER TABLE ONLY sepia.comments ALTER COLUMN id SET DEFAULT nextval('sepia.comments_id_seq'::regclass);

ALTER TABLE ONLY sepia.dashboard_shares ALTER COLUMN id SET DEFAULT nextval('sepia.dashboard_shares_id_seq'::regclass);

ALTER TABLE ONLY sepia.dashboards ALTER COLUMN id SET DEFAULT nextval('sepia.dashboards_id_seq'::regclass);

ALTER TABLE ONLY sepia.digests ALTER COLUMN id SET DEFAULT nextval('sepia.digests_id_seq'::regclass);

ALTER TABLE ONLY sepia.discord_messages ALTER COLUMN id SET DEFAULT nextval('sepia.discord_messages_id_seq'::regclass);

ALTER TABLE ONLY sepia.document_chunks ALTER COLUMN id SET DEFAULT nextval('sepia.document_chunks_id_seq'::regclass);

ALTER TABLE ONLY sepia.dropped_files ALTER COLUMN id SET DEFAULT nextval('sepia.dropped_files_id_seq'::regclass);

ALTER TABLE ONLY sepia.duplicates ALTER COLUMN id SET DEFAULT nextval('sepia.duplicates_id_seq'::regclass);

ALTER TABLE ONLY sepia.email_messages ALTER COLUMN id SET DEFAULT nextval('sepia.email_messages_id_seq'::regclass);

ALTER TABLE ONLY sepia.embeds ALTER COLUMN id SET DEFAULT nextval('sepia.embeds_id_seq'::regclass);

ALTER TABLE ONLY sepia.erasure_requests ALTER COLUMN id SET DEFAULT nextval('sepia.erasure_requests_id_seq'::regclass);

ALTER TABLE ONLY sepia.eval_cases ALTER COLUMN id SET DEFAULT nextval('sepia.eval_cases_id_seq'::regclass);

ALTER TABLE ONLY sepia.eval_runs ALTER COLUMN id SET DEFAULT nextval('sepia.eval_runs_id_seq'::regclass);

ALTER TABLE ONLY sepia.eval_set_cases ALTER COLUMN id SET DEFAULT nextval('sepia.eval_set_cases_id_seq'::regclass);

ALTER TABLE ONLY sepia.eval_sets ALTER COLUMN id SET DEFAULT nextval('sepia.eval_sets_id_seq'::regclass);

ALTER TABLE ONLY sepia.facts ALTER COLUMN id SET DEFAULT nextval('sepia.facts_id_seq'::regclass);

ALTER TABLE ONLY sepia.filings ALTER COLUMN id SET DEFAULT nextval('sepia.filings_id_seq'::regclass);

ALTER TABLE ONLY sepia.first_admin_codes ALTER COLUMN id SET DEFAULT nextval('sepia.first_admin_codes_id_seq'::regclass);

ALTER TABLE ONLY sepia.flags ALTER COLUMN id SET DEFAULT nextval('sepia.flags_id_seq'::regclass);

ALTER TABLE ONLY sepia.folds ALTER COLUMN id SET DEFAULT nextval('sepia.folds_id_seq'::regclass);

ALTER TABLE ONLY sepia.ft_datasets ALTER COLUMN id SET DEFAULT nextval('sepia.ft_datasets_id_seq'::regclass);

ALTER TABLE ONLY sepia.ft_jobs ALTER COLUMN id SET DEFAULT nextval('sepia.ft_jobs_id_seq'::regclass);

ALTER TABLE ONLY sepia.ft_models ALTER COLUMN id SET DEFAULT nextval('sepia.ft_models_id_seq'::regclass);

ALTER TABLE ONLY sepia.gaps ALTER COLUMN id SET DEFAULT nextval('sepia.gaps_id_seq'::regclass);

ALTER TABLE ONLY sepia.history ALTER COLUMN id SET DEFAULT nextval('sepia.history_id_seq'::regclass);

ALTER TABLE ONLY sepia.holdouts ALTER COLUMN id SET DEFAULT nextval('sepia.holdouts_id_seq'::regclass);

ALTER TABLE ONLY sepia.investigations ALTER COLUMN id SET DEFAULT nextval('sepia.investigations_id_seq'::regclass);

ALTER TABLE ONLY sepia.invites ALTER COLUMN id SET DEFAULT nextval('sepia.invites_id_seq'::regclass);

ALTER TABLE ONLY sepia.mail_messages ALTER COLUMN id SET DEFAULT nextval('sepia.mail_messages_id_seq'::regclass);

ALTER TABLE ONLY sepia.mail_replies ALTER COLUMN id SET DEFAULT nextval('sepia.mail_replies_id_seq'::regclass);

ALTER TABLE ONLY sepia.managed_resources ALTER COLUMN id SET DEFAULT nextval('sepia.managed_resources_id_seq'::regclass);

ALTER TABLE ONLY sepia.matches ALTER COLUMN id SET DEFAULT nextval('sepia.matches_id_seq'::regclass);

ALTER TABLE ONLY sepia.message_passages ALTER COLUMN id SET DEFAULT nextval('sepia.message_passages_id_seq'::regclass);

ALTER TABLE ONLY sepia.model_calls ALTER COLUMN id SET DEFAULT nextval('sepia.model_calls_id_seq'::regclass);

ALTER TABLE ONLY sepia.pings ALTER COLUMN id SET DEFAULT nextval('sepia.pings_id_seq'::regclass);

ALTER TABLE ONLY sepia.pins ALTER COLUMN id SET DEFAULT nextval('sepia.pins_id_seq'::regclass);

ALTER TABLE ONLY sepia.pipeline_runs ALTER COLUMN id SET DEFAULT nextval('sepia.pipeline_runs_id_seq'::regclass);

ALTER TABLE ONLY sepia.public_forms ALTER COLUMN id SET DEFAULT nextval('sepia.public_forms_id_seq'::regclass);

ALTER TABLE ONLY sepia.public_link_events ALTER COLUMN id SET DEFAULT nextval('sepia.public_link_events_id_seq'::regclass);

ALTER TABLE ONLY sepia.public_links ALTER COLUMN id SET DEFAULT nextval('sepia.public_links_id_seq'::regclass);

ALTER TABLE ONLY sepia.public_messages ALTER COLUMN id SET DEFAULT nextval('sepia.public_messages_id_seq'::regclass);

ALTER TABLE ONLY sepia.questions ALTER COLUMN id SET DEFAULT nextval('sepia.questions_id_seq'::regclass);

ALTER TABLE ONLY sepia.runs ALTER COLUMN id SET DEFAULT nextval('sepia.runs_id_seq'::regclass);

ALTER TABLE ONLY sepia.session_feedback ALTER COLUMN id SET DEFAULT nextval('sepia.session_feedback_id_seq'::regclass);

ALTER TABLE ONLY sepia.sessions ALTER COLUMN id SET DEFAULT nextval('sepia.sessions_id_seq'::regclass);

ALTER TABLE ONLY sepia.sets_seen ALTER COLUMN id SET DEFAULT nextval('sepia.sets_seen_id_seq'::regclass);

ALTER TABLE ONLY sepia.shares ALTER COLUMN id SET DEFAULT nextval('sepia.shares_id_seq'::regclass);

ALTER TABLE ONLY sepia.slack_messages ALTER COLUMN id SET DEFAULT nextval('sepia.slack_messages_id_seq'::regclass);

ALTER TABLE ONLY sepia.source_checks ALTER COLUMN id SET DEFAULT nextval('sepia.source_checks_id_seq'::regclass);

ALTER TABLE ONLY sepia.syncs ALTER COLUMN id SET DEFAULT nextval('sepia.syncs_id_seq'::regclass);

ALTER TABLE ONLY sepia.teams_messages ALTER COLUMN id SET DEFAULT nextval('sepia.teams_messages_id_seq'::regclass);

ALTER TABLE ONLY sepia.transform_runs ALTER COLUMN id SET DEFAULT nextval('sepia.transform_runs_id_seq'::regclass);

ALTER TABLE ONLY sepia.views ALTER COLUMN id SET DEFAULT nextval('sepia.views_id_seq'::regclass);

ALTER TABLE ONLY sepia.watches ALTER COLUMN id SET DEFAULT nextval('sepia.watches_id_seq'::regclass);

ALTER TABLE ONLY sepia.widgets ALTER COLUMN id SET DEFAULT nextval('sepia.widgets_id_seq'::regclass);

ALTER TABLE ONLY sepia.work_events ALTER COLUMN id SET DEFAULT nextval('sepia.work_events_id_seq'::regclass);

ALTER TABLE ONLY sepia.work_items ALTER COLUMN id SET DEFAULT nextval('sepia.work_items_id_seq'::regclass);

ALTER TABLE ONLY sepia.actors
    ADD CONSTRAINT actors_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.actors
    ADD CONSTRAINT actors_token_hash_key UNIQUE (token_hash);

ALTER TABLE ONLY sepia.agent_eval_results
    ADD CONSTRAINT agent_eval_results_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.agent_eval_runs
    ADD CONSTRAINT agent_eval_runs_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.agent_notes
    ADD CONSTRAINT agent_notes_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.agent_room
    ADD CONSTRAINT agent_room_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.agent_work
    ADD CONSTRAINT agent_work_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.agents
    ADD CONSTRAINT agents_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.ai_endpoints
    ADD CONSTRAINT ai_endpoints_pkey PRIMARY KEY (name);

ALTER TABLE ONLY sepia.ai_jobs
    ADD CONSTRAINT ai_jobs_pkey PRIMARY KEY (job);

ALTER TABLE ONLY sepia.ai_tokens
    ADD CONSTRAINT ai_tokens_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.aliases
    ADD CONSTRAINT aliases_pkey PRIMARY KEY (object_type, object_id, name);

ALTER TABLE ONLY sepia.app_drafts
    ADD CONSTRAINT app_drafts_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.app_files
    ADD CONSTRAINT app_files_pkey PRIMARY KEY (change, app);

ALTER TABLE ONLY sepia.approvals
    ADD CONSTRAINT approvals_pkey PRIMARY KEY (run_id, person_id);

ALTER TABLE ONLY sepia.attachment_files
    ADD CONSTRAINT attachment_files_pkey PRIMARY KEY (document_id);

ALTER TABLE ONLY sepia.audit_chain
    ADD CONSTRAINT audit_chain_pkey PRIMARY KEY (one);

ALTER TABLE ONLY sepia.audit
    ADD CONSTRAINT audit_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.audit_sink
    ADD CONSTRAINT audit_sink_pkey PRIMARY KEY (one);

ALTER TABLE ONLY sepia.backup_checks
    ADD CONSTRAINT backup_checks_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.backup_destinations
    ADD CONSTRAINT backup_destinations_pkey PRIMARY KEY (source);

ALTER TABLE ONLY sepia.backup_settings
    ADD CONSTRAINT backup_settings_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.backups
    ADD CONSTRAINT backups_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.case_items
    ADD CONSTRAINT case_items_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.channel_link_requests
    ADD CONSTRAINT channel_link_requests_pkey PRIMARY KEY (carrier, person);

ALTER TABLE ONLY sepia.chat_choices
    ADD CONSTRAINT chat_choices_pkey PRIMARY KEY (person);

ALTER TABLE ONLY sepia.comments
    ADD CONSTRAINT comments_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.custom_apps
    ADD CONSTRAINT custom_apps_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.dashboard_shares
    ADD CONSTRAINT dashboard_shares_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.dashboards
    ADD CONSTRAINT dashboards_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.digests
    ADD CONSTRAINT digests_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.directory_groups
    ADD CONSTRAINT directory_groups_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.directory_members
    ADD CONSTRAINT directory_members_pkey PRIMARY KEY (group_id, actor_id);

ALTER TABLE ONLY sepia.directory_people
    ADD CONSTRAINT directory_people_pkey PRIMARY KEY (actor_id);

ALTER TABLE ONLY sepia.discord_codes
    ADD CONSTRAINT discord_codes_pkey PRIMARY KEY (code_hash);

ALTER TABLE ONLY sepia.discord_interactions
    ADD CONSTRAINT discord_interactions_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.discord_links
    ADD CONSTRAINT discord_links_discord_user_key UNIQUE (discord_user);

ALTER TABLE ONLY sepia.discord_links
    ADD CONSTRAINT discord_links_pkey PRIMARY KEY (person);

ALTER TABLE ONLY sepia.discord_messages
    ADD CONSTRAINT discord_messages_key_key UNIQUE (key);

ALTER TABLE ONLY sepia.discord_messages
    ADD CONSTRAINT discord_messages_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.document_chunks
    ADD CONSTRAINT document_chunks_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.document_links
    ADD CONSTRAINT document_links_pkey PRIMARY KEY (document_id, object_type, object_id);

ALTER TABLE ONLY sepia.document_mentions
    ADD CONSTRAINT document_mentions_pkey PRIMARY KEY (document_id, object_type, object_id);

ALTER TABLE ONLY sepia.documents
    ADD CONSTRAINT documents_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.dropped_files
    ADD CONSTRAINT dropped_files_document_id_key UNIQUE (document_id);

ALTER TABLE ONLY sepia.dropped_files
    ADD CONSTRAINT dropped_files_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.duplicates
    ADD CONSTRAINT duplicates_object_type_a_id_b_id_key UNIQUE (object_type, a_id, b_id);

ALTER TABLE ONLY sepia.duplicates
    ADD CONSTRAINT duplicates_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.email_messages
    ADD CONSTRAINT email_messages_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.email_messages
    ADD CONSTRAINT email_messages_system_message_key_key UNIQUE (system, message_key);

ALTER TABLE ONLY sepia.embeds
    ADD CONSTRAINT embeds_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.embeds
    ADD CONSTRAINT embeds_token_hash_key UNIQUE (token_hash);

ALTER TABLE ONLY sepia.endpoint_prices
    ADD CONSTRAINT endpoint_prices_pkey PRIMARY KEY (endpoint);

ALTER TABLE ONLY sepia.erased_records
    ADD CONSTRAINT erased_records_pkey PRIMARY KEY (object_type, object_id, request_id);

ALTER TABLE ONLY sepia.erasure_requests
    ADD CONSTRAINT erasure_requests_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.eval_cases
    ADD CONSTRAINT eval_cases_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.eval_runs
    ADD CONSTRAINT eval_runs_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.eval_set_cases
    ADD CONSTRAINT eval_set_cases_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.eval_sets
    ADD CONSTRAINT eval_sets_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.facts
    ADD CONSTRAINT facts_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.file_reads
    ADD CONSTRAINT file_reads_pkey PRIMARY KEY (object_type, object_id);

ALTER TABLE ONLY sepia.filings
    ADD CONSTRAINT filings_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.first_admin_codes
    ADD CONSTRAINT first_admin_codes_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.flags
    ADD CONSTRAINT flags_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.folds
    ADD CONSTRAINT folds_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.frozen_records
    ADD CONSTRAINT frozen_records_pkey PRIMARY KEY (object_type, object_id);

ALTER TABLE ONLY sepia.ft_datasets
    ADD CONSTRAINT ft_datasets_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.ft_jobs
    ADD CONSTRAINT ft_jobs_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.ft_models
    ADD CONSTRAINT ft_models_name_key UNIQUE (name);

ALTER TABLE ONLY sepia.ft_models
    ADD CONSTRAINT ft_models_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.ft_runners
    ADD CONSTRAINT ft_runners_pkey PRIMARY KEY (name);

ALTER TABLE ONLY sepia.gaps
    ADD CONSTRAINT gaps_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.group_mappings
    ADD CONSTRAINT group_mappings_pkey PRIMARY KEY (group_name);

ALTER TABLE ONLY sepia.history
    ADD CONSTRAINT history_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.holdouts
    ADD CONSTRAINT holdouts_agent_flag_id_key UNIQUE (agent, flag_id);

ALTER TABLE ONLY sepia.holdouts
    ADD CONSTRAINT holdouts_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.home_layouts
    ADD CONSTRAINT home_layouts_pkey PRIMARY KEY (person);

ALTER TABLE ONLY sepia.identity
    ADD CONSTRAINT identity_pkey PRIMARY KEY (object_type, source_id);

ALTER TABLE ONLY sepia.investigations
    ADD CONSTRAINT investigations_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.invites
    ADD CONSTRAINT invites_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.job_tiers
    ADD CONSTRAINT job_tiers_pkey PRIMARY KEY (job, endpoint_name);

ALTER TABLE ONLY sepia.known_types
    ADD CONSTRAINT known_types_pkey PRIMARY KEY (actor_id, type);

ALTER TABLE ONLY sepia.languages
    ADD CONSTRAINT languages_pkey PRIMARY KEY (person);

ALTER TABLE ONLY sepia.level_floors
    ADD CONSTRAINT level_floors_pkey PRIMARY KEY (object_type, object_id, why);

ALTER TABLE ONLY sepia.links
    ADD CONSTRAINT links_pkey PRIMARY KEY (from_type, link, from_id, to_id);

ALTER TABLE ONLY sepia.logins
    ADD CONSTRAINT logins_pkey PRIMARY KEY (token_hash);

ALTER TABLE ONLY sepia.mail_app_passwords
    ADD CONSTRAINT mail_app_passwords_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.mail_image_senders
    ADD CONSTRAINT mail_image_senders_pkey PRIMARY KEY (person_id, sender);

ALTER TABLE ONLY sepia.mail_inbox
    ADD CONSTRAINT mail_inbox_pkey PRIMARY KEY (system);

ALTER TABLE ONLY sepia.mail_messages
    ADD CONSTRAINT mail_messages_key_key UNIQUE (key);

ALTER TABLE ONLY sepia.mail_messages
    ADD CONSTRAINT mail_messages_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.mail_people
    ADD CONSTRAINT mail_people_pkey PRIMARY KEY (person);

ALTER TABLE ONLY sepia.mail_replies
    ADD CONSTRAINT mail_replies_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.mail_replies
    ADD CONSTRAINT mail_replies_system_message_key_key UNIQUE (system, message_key);

ALTER TABLE ONLY sepia.managed_mailboxes
    ADD CONSTRAINT managed_mailboxes_pkey PRIMARY KEY (address);

ALTER TABLE ONLY sepia.managed_resources
    ADD CONSTRAINT managed_resources_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.managed_services
    ADD CONSTRAINT managed_services_pkey PRIMARY KEY (kind);

ALTER TABLE ONLY sepia.matches
    ADD CONSTRAINT matches_from_type_link_from_id_to_id_key UNIQUE (from_type, link, from_id, to_id);

ALTER TABLE ONLY sepia.matches
    ADD CONSTRAINT matches_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.merges
    ADD CONSTRAINT merges_pkey PRIMARY KEY (object_type, from_id);

ALTER TABLE ONLY sepia.message_passages
    ADD CONSTRAINT message_passages_message_id_part_key UNIQUE (message_id, part);

ALTER TABLE ONLY sepia.message_passages
    ADD CONSTRAINT message_passages_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.model_calls
    ADD CONSTRAINT model_calls_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.model_releases
    ADD CONSTRAINT model_releases_pkey PRIMARY KEY (number);

ALTER TABLE ONLY sepia.model_search
    ADD CONSTRAINT model_search_pkey PRIMARY KEY (version, name);

ALTER TABLE ONLY sepia.model_versions
    ADD CONSTRAINT model_versions_pkey PRIMARY KEY (version);

ALTER TABLE ONLY sepia.oidc_pending
    ADD CONSTRAINT oidc_pending_pkey PRIMARY KEY (state);

ALTER TABLE ONLY sepia.onboarding_reviews
    ADD CONSTRAINT onboarding_reviews_pkey PRIMARY KEY (name, part);

ALTER TABLE ONLY sepia.onboarding_steps
    ADD CONSTRAINT onboarding_steps_pkey PRIMARY KEY (name, n);

ALTER TABLE ONLY sepia.onboardings
    ADD CONSTRAINT onboardings_pkey PRIMARY KEY (name);

ALTER TABLE ONLY sepia.outbox
    ADD CONSTRAINT outbox_pkey PRIMARY KEY (run_id);

ALTER TABLE ONLY sepia.packs
    ADD CONSTRAINT packs_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.ping_choices
    ADD CONSTRAINT ping_choices_pkey PRIMARY KEY (person, kind);

ALTER TABLE ONLY sepia.pings
    ADD CONSTRAINT pings_key_key UNIQUE (key);

ALTER TABLE ONLY sepia.pings
    ADD CONSTRAINT pings_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.pins
    ADD CONSTRAINT pins_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.pipeline_runs
    ADD CONSTRAINT pipeline_runs_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.private_peers
    ADD CONSTRAINT private_peers_pkey PRIMARY KEY (source);

ALTER TABLE ONLY sepia.public_forms
    ADD CONSTRAINT public_forms_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.public_link_events
    ADD CONSTRAINT public_link_events_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.public_links
    ADD CONSTRAINT public_links_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.public_messages
    ADD CONSTRAINT public_messages_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.quarantine
    ADD CONSTRAINT quarantine_pkey PRIMARY KEY (object_type, object_id);

ALTER TABLE ONLY sepia.questions
    ADD CONSTRAINT questions_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.read_marks
    ADD CONSTRAINT read_marks_pkey PRIMARY KEY (source, entity);

ALTER TABLE ONLY sepia.roles
    ADD CONSTRAINT roles_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.run_quotes
    ADD CONSTRAINT run_quotes_pkey PRIMARY KEY (run_id, param);

ALTER TABLE ONLY sepia.runs
    ADD CONSTRAINT runs_actor_id_run_key_key UNIQUE (actor_id, run_key);

ALTER TABLE ONLY sepia.runs
    ADD CONSTRAINT runs_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.scans
    ADD CONSTRAINT scans_pkey PRIMARY KEY (document_id);

ALTER TABLE ONLY sepia.seal_links
    ADD CONSTRAINT seal_links_pkey PRIMARY KEY (token_hash);

ALTER TABLE ONLY sepia.sealed_keys
    ADD CONSTRAINT sealed_keys_pkey PRIMARY KEY (slot);

ALTER TABLE ONLY sepia.search
    ADD CONSTRAINT search_pkey PRIMARY KEY (object_type, object_id, part);

ALTER TABLE ONLY sepia.sequences
    ADD CONSTRAINT sequences_pkey PRIMARY KEY (scope);

ALTER TABLE ONLY sepia.service_accounts
    ADD CONSTRAINT service_accounts_pkey PRIMARY KEY (actor_id);

ALTER TABLE ONLY sepia.session_feedback
    ADD CONSTRAINT session_feedback_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.session_steps
    ADD CONSTRAINT session_steps_pkey PRIMARY KEY (session_id, n);

ALTER TABLE ONLY sepia.session_turns
    ADD CONSTRAINT session_turns_pkey PRIMARY KEY (session_id, n);

ALTER TABLE ONLY sepia.sessions
    ADD CONSTRAINT sessions_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.sets_seen
    ADD CONSTRAINT sets_seen_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.settings
    ADD CONSTRAINT settings_pkey PRIMARY KEY (key);

ALTER TABLE ONLY sepia.shares
    ADD CONSTRAINT shares_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.sign_in_groups
    ADD CONSTRAINT sign_in_groups_pkey PRIMARY KEY (actor_id);

ALTER TABLE ONLY sepia.slack_codes
    ADD CONSTRAINT slack_codes_pkey PRIMARY KEY (code_hash);

ALTER TABLE ONLY sepia.slack_links
    ADD CONSTRAINT slack_links_pkey PRIMARY KEY (person);

ALTER TABLE ONLY sepia.slack_links
    ADD CONSTRAINT slack_links_slack_team_slack_user_key UNIQUE (slack_team, slack_user);

ALTER TABLE ONLY sepia.slack_messages
    ADD CONSTRAINT slack_messages_key_key UNIQUE (key);

ALTER TABLE ONLY sepia.slack_messages
    ADD CONSTRAINT slack_messages_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.slack_requests
    ADD CONSTRAINT slack_requests_pkey PRIMARY KEY (signature);

ALTER TABLE ONLY sepia.source_checks
    ADD CONSTRAINT source_checks_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.source_logins
    ADD CONSTRAINT source_logins_pkey PRIMARY KEY (source);

ALTER TABLE ONLY sepia.source_sign_ins
    ADD CONSTRAINT source_sign_ins_pkey PRIMARY KEY (state);

ALTER TABLE ONLY sepia.source_syncs
    ADD CONSTRAINT source_syncs_pkey PRIMARY KEY (source);

ALTER TABLE ONLY sepia.sync_cursors
    ADD CONSTRAINT sync_cursors_pkey PRIMARY KEY (source, entity);

ALTER TABLE ONLY sepia.syncs
    ADD CONSTRAINT syncs_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.team_members
    ADD CONSTRAINT team_members_pkey PRIMARY KEY (team_id, person);

ALTER TABLE ONLY sepia.teams_activities
    ADD CONSTRAINT teams_activities_pkey PRIMARY KEY (key);

ALTER TABLE ONLY sepia.teams_codes
    ADD CONSTRAINT teams_codes_pkey PRIMARY KEY (code_hash);

ALTER TABLE ONLY sepia.teams_links
    ADD CONSTRAINT teams_links_aad_object_id_key UNIQUE (aad_object_id);

ALTER TABLE ONLY sepia.teams_links
    ADD CONSTRAINT teams_links_pkey PRIMARY KEY (person);

ALTER TABLE ONLY sepia.teams_messages
    ADD CONSTRAINT teams_messages_key_key UNIQUE (key);

ALTER TABLE ONLY sepia.teams_messages
    ADD CONSTRAINT teams_messages_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.teams
    ADD CONSTRAINT teams_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.transform_runs
    ADD CONSTRAINT transform_runs_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.views
    ADD CONSTRAINT views_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.visits
    ADD CONSTRAINT visits_pkey PRIMARY KEY (actor);

ALTER TABLE ONLY sepia.watches
    ADD CONSTRAINT watches_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.widget_cache
    ADD CONSTRAINT widget_cache_pkey PRIMARY KEY (widget_id, viewer, about);

ALTER TABLE ONLY sepia.widget_values
    ADD CONSTRAINT widget_values_pkey PRIMARY KEY (widget_id, viewer, day);

ALTER TABLE ONLY sepia.widgets
    ADD CONSTRAINT widgets_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.work_events
    ADD CONSTRAINT work_events_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.work_items
    ADD CONSTRAINT work_items_pkey PRIMARY KEY (id);

ALTER TABLE ONLY sepia.work_routing
    ADD CONSTRAINT work_routing_pkey PRIMARY KEY (rule);

CREATE UNIQUE INDEX actors_external_id ON sepia.actors USING btree (external_id) WHERE (external_id IS NOT NULL);

CREATE INDEX agent_eval_results_by_run ON sepia.agent_eval_results USING btree (run_id, id);

CREATE INDEX agent_eval_runs_by_agent ON sepia.agent_eval_runs USING btree (agent, id DESC);

CREATE INDEX agent_notes_object ON sepia.agent_notes USING btree (agent, object);

CREATE INDEX agent_notes_on_a_record ON sepia.agent_notes USING btree (object, id);

CREATE INDEX agent_room_by_agent ON sepia.agent_room USING btree (agent, object_type, action);

CREATE INDEX agent_work_comment ON sepia.agent_work USING btree (comment_id) WHERE (comment_id IS NOT NULL);

CREATE INDEX agent_work_due ON sepia.agent_work USING btree (agent, state, due_at);

CREATE INDEX agent_work_flag ON sepia.agent_work USING btree (agent, flag_id);

CREATE INDEX agent_work_item ON sepia.agent_work USING btree (agent, item_id);

CREATE INDEX agent_work_object ON sepia.agent_work USING btree (agent, object);

CREATE INDEX ai_tokens_actor ON sepia.ai_tokens USING btree (actor_id);

CREATE INDEX ai_tokens_hash ON sepia.ai_tokens USING btree (token_hash);

CREATE INDEX approvals_by_time ON sepia.approvals USING btree (at);

CREATE INDEX audit_actor ON sepia.audit USING btree (actor_id, at);

CREATE INDEX audit_chained ON sepia.audit USING btree (id) WHERE (entry_hash IS NOT NULL);

CREATE INDEX backup_checks_backup ON sepia.backup_checks USING btree (backup_id);

CREATE INDEX backups_started ON sepia.backups USING btree (started_at DESC);

CREATE INDEX case_items_investigation ON sepia.case_items USING btree (investigation);

CREATE INDEX comments_mentions ON sepia.comments USING gin (mentions);

CREATE INDEX comments_object ON sepia.comments USING btree (object);

CREATE UNIQUE INDEX dashboard_shares_once ON sepia.dashboard_shares USING btree (dashboard_id, COALESCE(person, ''::text), COALESCE(team_id, ''::text));

CREATE UNIQUE INDEX dashboards_one_home ON sepia.dashboards USING btree (owner) WHERE is_home;

CREATE INDEX digests_item ON sepia.digests USING btree (kind, item);

CREATE INDEX directory_members_by_person ON sepia.directory_members USING btree (actor_id);

CREATE INDEX discord_messages_sent ON sepia.discord_messages USING btree (message_id) WHERE (state = 'sent'::text);

CREATE INDEX discord_messages_waiting ON sepia.discord_messages USING btree (next_attempt) WHERE (state = 'waiting'::text);

CREATE INDEX document_chunks_about_words ON sepia.document_chunks USING gin (about_words);

CREATE INDEX document_chunks_by_doc ON sepia.document_chunks USING btree (document_id, chunk_index);

CREATE INDEX document_chunks_embedding ON sepia.document_chunks USING hnsw (embedding vector_cosine_ops);

CREATE INDEX document_chunks_words ON sepia.document_chunks USING gin (words);

CREATE INDEX document_links_by_object ON sepia.document_links USING btree (object_type, object_id);

CREATE INDEX document_mentions_by_object ON sepia.document_mentions USING btree (object_type, object_id);

CREATE INDEX documents_by_level ON sepia.documents USING btree (level);

CREATE INDEX documents_by_reply ON sepia.documents USING btree (reply_id);

CREATE INDEX documents_by_sha ON sepia.documents USING btree (sha256);

CREATE INDEX documents_to_name ON sepia.documents USING btree (created_at) WHERE (named_at IS NULL);

CREATE INDEX documents_to_read_for_facts ON sepia.documents USING btree (created_at) WHERE (facts_at IS NULL);

CREATE INDEX dropped_files_by_person ON sepia.dropped_files USING btree (dropped_by) WHERE (made_at IS NULL);

CREATE INDEX dropped_files_by_run ON sepia.dropped_files USING btree (run_id);

CREATE INDEX dropped_files_sent ON sepia.dropped_files USING btree (card) WHERE ((sent_at IS NOT NULL) AND (made_at IS NULL));

CREATE INDEX duplicates_state ON sepia.duplicates USING btree (state, object_type);

CREATE INDEX email_messages_mailbox ON sepia.email_messages USING btree (mailbox);

CREATE INDEX email_messages_server_thread ON sepia.email_messages USING btree (system, thread_key);

CREATE INDEX email_messages_thread ON sepia.email_messages USING btree (thread_type, thread_id, id);

CREATE INDEX embeds_board ON sepia.embeds USING btree (board_id);

CREATE INDEX erasure_requests_by_object ON sepia.erasure_requests USING btree (object_type, object_id);

CREATE INDEX erasure_requests_waiting ON sepia.erasure_requests USING btree (state) WHERE (state = 'asked'::text);

CREATE INDEX eval_cases_by_run ON sepia.eval_cases USING btree (eval_run_id);

CREATE INDEX eval_runs_by_endpoint ON sepia.eval_runs USING btree (endpoint, finished_at DESC);

CREATE INDEX eval_set_cases_by_set ON sepia.eval_set_cases USING btree (set_id, id);

CREATE INDEX eval_sets_by_agent ON sepia.eval_sets USING btree (agent, id DESC);

CREATE INDEX facts_by_document ON sepia.facts USING btree (document_id);

CREATE INDEX facts_by_object ON sepia.facts USING btree (object_type, object_id, property);

CREATE INDEX facts_to_decide ON sepia.facts USING btree (found_at) WHERE ((state = 'found'::text) AND (stands = ANY (ARRAY['differs'::text, 'new'::text])));

CREATE INDEX facts_without_a_place ON sepia.facts USING btree (object_type, label) WHERE (property IS NULL);

CREATE INDEX filings_by_document ON sepia.filings USING btree (document_id);

CREATE INDEX filings_due ON sepia.filings USING btree (next_attempt) WHERE (state = 'waiting'::text);

CREATE INDEX flags_by_time ON sepia.flags USING btree (opened_at);

CREATE INDEX flags_on_a_record ON sepia.flags USING btree (object_type, object_id);

CREATE UNIQUE INDEX flags_one_open ON sepia.flags USING btree (object_type, object_id, rule) WHERE ((kind = 'rule'::text) AND (closed_at IS NULL));

CREATE INDEX flags_open ON sepia.flags USING btree (object_type, object_id) WHERE (closed_at IS NULL);

CREATE INDEX folds_from ON sepia.folds USING btree (object_type, from_id);

CREATE INDEX folds_into ON sepia.folds USING btree (object_type, into_id);

CREATE INDEX frozen_records_parts ON sepia.frozen_records USING btree (part_of_type, part_of_id) WHERE (part_of_id IS NOT NULL);

CREATE INDEX ft_datasets_by_created ON sepia.ft_datasets USING btree (created_at DESC, id DESC);

CREATE INDEX ft_jobs_by_dataset ON sepia.ft_jobs USING btree (dataset_id, id DESC);

CREATE INDEX ft_models_by_job ON sepia.ft_models USING btree (promoted_job, state);

CREATE INDEX gaps_change ON sepia.gaps USING btree (change);

CREATE INDEX gaps_key ON sepia.gaps USING btree (key);

CREATE INDEX gaps_reported_by ON sepia.gaps USING btree (reported_by, key);

CREATE INDEX history_by_runs ON sepia.history USING btree (id) WHERE (run_id IS NOT NULL);

CREATE INDEX history_object ON sepia.history USING btree (object_type, object_id, property);

CREATE INDEX history_sync ON sepia.history USING btree (sync_id);

CREATE INDEX holdouts_record ON sepia.holdouts USING btree (agent, object_type, object_id);

CREATE INDEX identity_object ON sepia.identity USING btree (object_type, object_id);

CREATE INDEX investigations_owner ON sepia.investigations USING btree (owner);

CREATE INDEX invites_link ON sepia.invites USING btree (link_hash);

CREATE INDEX invites_person ON sepia.invites USING btree (person);

CREATE INDEX links_back ON sepia.links USING btree (to_type, link, to_id, from_type, from_id);

CREATE INDEX links_to ON sepia.links USING btree (to_type, to_id);

CREATE INDEX mail_app_passwords_owner ON sepia.mail_app_passwords USING btree (owner);

CREATE INDEX mail_messages_waiting ON sepia.mail_messages USING btree (next_attempt) WHERE (state = 'waiting'::text);

CREATE INDEX mail_replies_held ON sepia.mail_replies USING btree (system, id) WHERE (state = 'held'::text);

CREATE INDEX mail_replies_run ON sepia.mail_replies USING btree (run_id) WHERE (run_id IS NOT NULL);

CREATE INDEX managed_mailboxes_owner ON sepia.managed_mailboxes USING btree (owner);

CREATE INDEX managed_resources_kind ON sepia.managed_resources USING btree (kind, name);

CREATE INDEX matches_state ON sepia.matches USING btree (state, from_type);

CREATE INDEX matches_to ON sepia.matches USING btree (to_type, to_id);

CREATE INDEX merges_into ON sepia.merges USING btree (object_type, into_id);

CREATE INDEX message_passages_about_words ON sepia.message_passages USING gin (about_words);

CREATE INDEX message_passages_embedding ON sepia.message_passages USING hnsw (embedding vector_cosine_ops);

CREATE INDEX message_passages_words ON sepia.message_passages USING gin (words);

CREATE INDEX model_calls_session ON sepia.model_calls USING btree (session_id);

CREATE INDEX model_releases_version ON sepia.model_releases USING btree (version);

CREATE INDEX outbox_key ON sepia.outbox USING btree (idempotency_key);

CREATE INDEX outbox_waiting ON sepia.outbox USING btree (next_attempt) WHERE (finished_at IS NULL);

CREATE INDEX pings_pending ON sepia.pings USING btree (person, place) WHERE (state = 'pending'::text);

CREATE INDEX pins_actor ON sepia.pins USING btree (actor, kind, item);

CREATE INDEX public_forms_slug ON sepia.public_forms USING btree (slug);

CREATE INDEX public_link_events_link ON sepia.public_link_events USING btree (link_id, id);

CREATE INDEX public_links_record ON sepia.public_links USING btree (object_type, object_id);

CREATE INDEX public_links_token ON sepia.public_links USING btree (token_hash) WHERE (token_hash IS NOT NULL);

CREATE INDEX public_messages_waiting ON sepia.public_messages USING btree (next_attempt) WHERE (state = 'waiting'::text);

CREATE INDEX questions_item ON sepia.questions USING btree (item_id);

CREATE INDEX questions_person ON sepia.questions USING btree (person, state);

CREATE INDEX run_quotes_document ON sepia.run_quotes USING btree (document_id);

CREATE INDEX runs_by_time ON sepia.runs USING btree (created_at);

CREATE INDEX runs_going_ahead ON sepia.runs USING btree (goes_at) WHERE ((state = 'pending'::text) AND (goes_at IS NOT NULL) AND (went_at IS NULL));

CREATE INDEX runs_imported ON sepia.runs USING btree (imported, object_type, created_at) WHERE (imported IS NOT NULL);

CREATE INDEX runs_live ON sepia.runs USING btree (state) WHERE (state = ANY (ARRAY['waiting'::text, 'pending'::text, 'unknown'::text]));

CREATE INDEX runs_on_a_record ON sepia.runs USING btree (object_type, object_id, id);

CREATE UNIQUE INDEX runs_one_at_a_time ON sepia.runs USING btree (object_type, object_id, action) WHERE (state = ANY (ARRAY['waiting'::text, 'pending'::text, 'unknown'::text]));

CREATE INDEX scans_waiting ON sepia.scans USING btree (next_attempt) WHERE (state = 'waiting'::text);

CREATE INDEX seal_links_asked_by ON sepia.seal_links USING btree (asked_by, made_at DESC);

CREATE INDEX search_embedding ON sepia.search USING hnsw (embedding vector_cosine_ops);

CREATE INDEX search_folded ON sepia.search USING gin (folded);

CREATE INDEX search_words ON sepia.search USING gin (words);

CREATE INDEX session_feedback_by_rating ON sepia.session_feedback USING btree (rating, created_at);

CREATE INDEX session_feedback_by_session ON sepia.session_feedback USING btree (session_id, turn_n);

CREATE INDEX sessions_flag ON sepia.sessions USING btree (actor_id, flag_id);

CREATE INDEX sessions_work ON sepia.sessions USING btree (work_id);

CREATE INDEX sets_seen_actor ON sepia.sets_seen USING btree (actor, at);

CREATE INDEX shares_item ON sepia.shares USING btree (kind, item);

CREATE INDEX shares_object ON sepia.shares USING btree (kind, object);

CREATE INDEX shares_person ON sepia.shares USING btree (person);

CREATE INDEX sign_in_failures_name ON sepia.sign_in_failures USING btree (name, at);

CREATE INDEX sign_in_failures_source ON sepia.sign_in_failures USING btree (name, source, at);

CREATE INDEX slack_messages_waiting ON sepia.slack_messages USING btree (next_attempt) WHERE (state = 'waiting'::text);

CREATE INDEX slack_requests_seen ON sepia.slack_requests USING btree (seen_at);

CREATE INDEX source_checks_source ON sepia.source_checks USING btree (source, id);

CREATE INDEX teams_activities_seen ON sepia.teams_activities USING btree (seen_at);

CREATE INDEX teams_messages_activity ON sepia.teams_messages USING btree (activity, to_user);

CREATE INDEX teams_messages_waiting ON sepia.teams_messages USING btree (next_attempt) WHERE (state = 'waiting'::text);

CREATE INDEX transform_runs_by_step ON sepia.transform_runs USING btree (step, id DESC);

CREATE INDEX watches_change ON sepia.watches USING btree (change);

CREATE INDEX watches_rule ON sepia.watches USING btree (rule);

CREATE INDEX watches_watched_by ON sepia.watches USING btree (watched_by);

CREATE INDEX widgets_by_session ON sepia.widgets USING btree (session_id);

CREATE INDEX work_events_by_time ON sepia.work_events USING btree (at);

CREATE INDEX work_events_item ON sepia.work_events USING btree (item_id, id);

CREATE UNIQUE INDEX work_items_flag ON sepia.work_items USING btree (flag_id) WHERE (flag_id IS NOT NULL);

CREATE INDEX work_items_object ON sepia.work_items USING btree (object);

CREATE INDEX work_items_owner ON sepia.work_items USING btree (owner_kind, owner, state);

CREATE TRIGGER audit_append_only BEFORE DELETE OR UPDATE ON sepia.audit FOR EACH ROW EXECUTE FUNCTION sepia.audit_is_append_only();

CREATE TRIGGER audit_never_truncated BEFORE TRUNCATE ON sepia.audit FOR EACH STATEMENT EXECUTE FUNCTION sepia.audit_is_append_only();

CREATE TRIGGER audit_seals_append_only BEFORE DELETE OR UPDATE ON sepia.audit_seals FOR EACH ROW EXECUTE FUNCTION sepia.audit_is_append_only();

CREATE TRIGGER audit_seals_never_truncated BEFORE TRUNCATE ON sepia.audit_seals FOR EACH STATEMENT EXECUTE FUNCTION sepia.audit_is_append_only();

ALTER TABLE ONLY sepia.agent_eval_results
    ADD CONSTRAINT agent_eval_results_case_id_fkey FOREIGN KEY (case_id) REFERENCES sepia.eval_set_cases(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.agent_eval_results
    ADD CONSTRAINT agent_eval_results_run_id_fkey FOREIGN KEY (run_id) REFERENCES sepia.agent_eval_runs(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.agent_eval_runs
    ADD CONSTRAINT agent_eval_runs_set_id_fkey FOREIGN KEY (set_id) REFERENCES sepia.eval_sets(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.agent_notes
    ADD CONSTRAINT agent_notes_agent_fkey FOREIGN KEY (agent) REFERENCES sepia.agents(id);

ALTER TABLE ONLY sepia.agent_work
    ADD CONSTRAINT agent_work_agent_fkey FOREIGN KEY (agent) REFERENCES sepia.agents(id);

ALTER TABLE ONLY sepia.agents
    ADD CONSTRAINT agents_id_fkey FOREIGN KEY (id) REFERENCES sepia.actors(id);

ALTER TABLE ONLY sepia.ai_jobs
    ADD CONSTRAINT ai_jobs_endpoint_fkey FOREIGN KEY (endpoint) REFERENCES sepia.ai_endpoints(name);

ALTER TABLE ONLY sepia.approvals
    ADD CONSTRAINT approvals_run_id_fkey FOREIGN KEY (run_id) REFERENCES sepia.runs(id);

ALTER TABLE ONLY sepia.attachment_files
    ADD CONSTRAINT attachment_files_document_id_fkey FOREIGN KEY (document_id) REFERENCES sepia.documents(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.channel_link_requests
    ADD CONSTRAINT channel_link_requests_person_fkey FOREIGN KEY (person) REFERENCES sepia.actors(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.chat_choices
    ADD CONSTRAINT chat_choices_person_fkey FOREIGN KEY (person) REFERENCES sepia.actors(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.dashboard_shares
    ADD CONSTRAINT dashboard_shares_dashboard_id_fkey FOREIGN KEY (dashboard_id) REFERENCES sepia.dashboards(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.dashboard_shares
    ADD CONSTRAINT dashboard_shares_person_fkey FOREIGN KEY (person) REFERENCES sepia.actors(id);

ALTER TABLE ONLY sepia.dashboard_shares
    ADD CONSTRAINT dashboard_shares_team_id_fkey FOREIGN KEY (team_id) REFERENCES sepia.teams(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.dashboards
    ADD CONSTRAINT dashboards_owner_fkey FOREIGN KEY (owner) REFERENCES sepia.actors(id);

ALTER TABLE ONLY sepia.digests
    ADD CONSTRAINT digests_person_fkey FOREIGN KEY (person) REFERENCES sepia.actors(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.directory_members
    ADD CONSTRAINT directory_members_actor_id_fkey FOREIGN KEY (actor_id) REFERENCES sepia.actors(id);

ALTER TABLE ONLY sepia.directory_members
    ADD CONSTRAINT directory_members_group_id_fkey FOREIGN KEY (group_id) REFERENCES sepia.directory_groups(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.directory_people
    ADD CONSTRAINT directory_people_actor_id_fkey FOREIGN KEY (actor_id) REFERENCES sepia.actors(id);

ALTER TABLE ONLY sepia.discord_codes
    ADD CONSTRAINT discord_codes_person_fkey FOREIGN KEY (person) REFERENCES sepia.actors(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.discord_links
    ADD CONSTRAINT discord_links_person_fkey FOREIGN KEY (person) REFERENCES sepia.actors(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.document_chunks
    ADD CONSTRAINT document_chunks_document_id_fkey FOREIGN KEY (document_id) REFERENCES sepia.documents(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.document_links
    ADD CONSTRAINT document_links_document_id_fkey FOREIGN KEY (document_id) REFERENCES sepia.documents(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.document_mentions
    ADD CONSTRAINT document_mentions_document_id_fkey FOREIGN KEY (document_id) REFERENCES sepia.documents(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.dropped_files
    ADD CONSTRAINT dropped_files_document_id_fkey FOREIGN KEY (document_id) REFERENCES sepia.documents(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.endpoint_prices
    ADD CONSTRAINT endpoint_prices_endpoint_fkey FOREIGN KEY (endpoint) REFERENCES sepia.ai_endpoints(name) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.erased_records
    ADD CONSTRAINT erased_records_request_id_fkey FOREIGN KEY (request_id) REFERENCES sepia.erasure_requests(id);

ALTER TABLE ONLY sepia.eval_cases
    ADD CONSTRAINT eval_cases_eval_run_id_fkey FOREIGN KEY (eval_run_id) REFERENCES sepia.eval_runs(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.eval_set_cases
    ADD CONSTRAINT eval_set_cases_set_id_fkey FOREIGN KEY (set_id) REFERENCES sepia.eval_sets(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.facts
    ADD CONSTRAINT facts_document_id_fkey FOREIGN KEY (document_id) REFERENCES sepia.documents(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.filings
    ADD CONSTRAINT filings_document_id_fkey FOREIGN KEY (document_id) REFERENCES sepia.documents(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.ft_jobs
    ADD CONSTRAINT ft_jobs_dataset_id_fkey FOREIGN KEY (dataset_id) REFERENCES sepia.ft_datasets(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.ft_jobs
    ADD CONSTRAINT ft_jobs_runner_name_fkey FOREIGN KEY (runner_name) REFERENCES sepia.ft_runners(name) ON DELETE RESTRICT;

ALTER TABLE ONLY sepia.ft_models
    ADD CONSTRAINT ft_models_eval_run_id_fkey FOREIGN KEY (eval_run_id) REFERENCES sepia.eval_runs(id) ON DELETE SET NULL;

ALTER TABLE ONLY sepia.ft_models
    ADD CONSTRAINT ft_models_job_id_fkey FOREIGN KEY (job_id) REFERENCES sepia.ft_jobs(id) ON DELETE SET NULL;

ALTER TABLE ONLY sepia.history
    ADD CONSTRAINT history_sync_id_fkey FOREIGN KEY (sync_id) REFERENCES sepia.syncs(id);

ALTER TABLE ONLY sepia.home_layouts
    ADD CONSTRAINT home_layouts_person_fkey FOREIGN KEY (person) REFERENCES sepia.actors(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.job_tiers
    ADD CONSTRAINT job_tiers_endpoint_name_fkey FOREIGN KEY (endpoint_name) REFERENCES sepia.ai_endpoints(name) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.languages
    ADD CONSTRAINT languages_person_fkey FOREIGN KEY (person) REFERENCES sepia.actors(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.logins
    ADD CONSTRAINT logins_actor_id_fkey FOREIGN KEY (actor_id) REFERENCES sepia.actors(id);

ALTER TABLE ONLY sepia.mail_people
    ADD CONSTRAINT mail_people_person_fkey FOREIGN KEY (person) REFERENCES sepia.actors(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.message_passages
    ADD CONSTRAINT message_passages_message_id_fkey FOREIGN KEY (message_id) REFERENCES sepia.email_messages(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.onboarding_reviews
    ADD CONSTRAINT onboarding_reviews_name_fkey FOREIGN KEY (name) REFERENCES sepia.onboardings(name);

ALTER TABLE ONLY sepia.onboarding_steps
    ADD CONSTRAINT onboarding_steps_name_fkey FOREIGN KEY (name) REFERENCES sepia.onboardings(name);

ALTER TABLE ONLY sepia.outbox
    ADD CONSTRAINT outbox_run_id_fkey FOREIGN KEY (run_id) REFERENCES sepia.runs(id);

ALTER TABLE ONLY sepia.ping_choices
    ADD CONSTRAINT ping_choices_person_fkey FOREIGN KEY (person) REFERENCES sepia.actors(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.quarantine
    ADD CONSTRAINT quarantine_first_sync_fkey FOREIGN KEY (first_sync) REFERENCES sepia.syncs(id);

ALTER TABLE ONLY sepia.quarantine
    ADD CONSTRAINT quarantine_last_sync_fkey FOREIGN KEY (last_sync) REFERENCES sepia.syncs(id);

ALTER TABLE ONLY sepia.quarantine
    ADD CONSTRAINT quarantine_resolved_sync_fkey FOREIGN KEY (resolved_sync) REFERENCES sepia.syncs(id);

ALTER TABLE ONLY sepia.questions
    ADD CONSTRAINT questions_item_id_fkey FOREIGN KEY (item_id) REFERENCES sepia.work_items(id);

ALTER TABLE ONLY sepia.scans
    ADD CONSTRAINT scans_document_id_fkey FOREIGN KEY (document_id) REFERENCES sepia.documents(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.session_feedback
    ADD CONSTRAINT session_feedback_session_id_fkey FOREIGN KEY (session_id) REFERENCES sepia.sessions(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.session_steps
    ADD CONSTRAINT session_steps_session_id_fkey FOREIGN KEY (session_id) REFERENCES sepia.sessions(id);

ALTER TABLE ONLY sepia.session_turns
    ADD CONSTRAINT session_turns_session_id_fkey FOREIGN KEY (session_id) REFERENCES sepia.sessions(id);

ALTER TABLE ONLY sepia.shares
    ADD CONSTRAINT shares_person_fkey FOREIGN KEY (person) REFERENCES sepia.actors(id);

ALTER TABLE ONLY sepia.shares
    ADD CONSTRAINT shares_team_id_fkey FOREIGN KEY (team_id) REFERENCES sepia.teams(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.sign_in_groups
    ADD CONSTRAINT sign_in_groups_actor_id_fkey FOREIGN KEY (actor_id) REFERENCES sepia.actors(id);

ALTER TABLE ONLY sepia.slack_codes
    ADD CONSTRAINT slack_codes_person_fkey FOREIGN KEY (person) REFERENCES sepia.actors(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.slack_links
    ADD CONSTRAINT slack_links_person_fkey FOREIGN KEY (person) REFERENCES sepia.actors(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.syncs
    ADD CONSTRAINT syncs_version_fkey FOREIGN KEY (version) REFERENCES sepia.model_versions(version);

ALTER TABLE ONLY sepia.team_members
    ADD CONSTRAINT team_members_person_fkey FOREIGN KEY (person) REFERENCES sepia.actors(id);

ALTER TABLE ONLY sepia.team_members
    ADD CONSTRAINT team_members_team_id_fkey FOREIGN KEY (team_id) REFERENCES sepia.teams(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.teams_codes
    ADD CONSTRAINT teams_codes_person_fkey FOREIGN KEY (person) REFERENCES sepia.actors(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.teams_links
    ADD CONSTRAINT teams_links_person_fkey FOREIGN KEY (person) REFERENCES sepia.actors(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.transform_runs
    ADD CONSTRAINT transform_runs_sync_id_fkey FOREIGN KEY (sync_id) REFERENCES sepia.syncs(id);

ALTER TABLE ONLY sepia.views
    ADD CONSTRAINT views_owner_fkey FOREIGN KEY (owner) REFERENCES sepia.actors(id);

ALTER TABLE ONLY sepia.widget_cache
    ADD CONSTRAINT widget_cache_widget_id_fkey FOREIGN KEY (widget_id) REFERENCES sepia.widgets(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.widget_values
    ADD CONSTRAINT widget_values_widget_id_fkey FOREIGN KEY (widget_id) REFERENCES sepia.widgets(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.widgets
    ADD CONSTRAINT widgets_dashboard_id_fkey FOREIGN KEY (dashboard_id) REFERENCES sepia.dashboards(id) ON DELETE CASCADE;

ALTER TABLE ONLY sepia.work_events
    ADD CONSTRAINT work_events_item_id_fkey FOREIGN KEY (item_id) REFERENCES sepia.work_items(id);
