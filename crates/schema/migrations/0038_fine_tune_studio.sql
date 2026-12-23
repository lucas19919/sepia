-- Fine-Tune Studio Phase 2 (PR 64): runners, frozen datasets, training jobs, model registry, and clearance-tiered job routing.

CREATE TABLE IF NOT EXISTS sepia.ft_runners (
    name text PRIMARY KEY,
    url text NOT NULL,
    runs text NOT NULL CHECK (runs IN ('inside', 'external')),
    highest_level text NOT NULL,
    compartments text[] NOT NULL DEFAULT '{}',
    key_env text,
    created_by text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS sepia.ft_datasets (
    id bigserial PRIMARY KEY,
    name text NOT NULL,
    job text NOT NULL,
    format text NOT NULL CHECK (format IN ('sft', 'dpo')),
    model_version text NOT NULL,
    exported_by text NOT NULL,
    examples integer NOT NULL,
    excluded_by_clearance integer NOT NULL DEFAULT 0,
    redacted_values integer NOT NULL DEFAULT 0,
    trained_level text,
    trained_compartments text[] NOT NULL DEFAULT '{}',
    sha256 text NOT NULL,
    jsonl text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS ft_datasets_by_created ON sepia.ft_datasets (created_at DESC, id DESC);

CREATE TABLE IF NOT EXISTS sepia.ft_jobs (
    id bigserial PRIMARY KEY,
    dataset_id bigint NOT NULL REFERENCES sepia.ft_datasets(id) ON DELETE CASCADE,
    runner_name text NOT NULL REFERENCES sepia.ft_runners(name) ON DELETE RESTRICT,
    remote_job_id text,
    base_model text NOT NULL,
    method text NOT NULL CHECK (method IN ('lora', 'dpo')),
    params jsonb NOT NULL DEFAULT '{}',
    state text NOT NULL CHECK (state IN ('queued', 'training', 'done', 'failed')),
    progress real NOT NULL DEFAULT 0,
    artifact text,
    error text,
    started_by text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz
);

CREATE INDEX IF NOT EXISTS ft_jobs_by_dataset ON sepia.ft_jobs (dataset_id, id DESC);

CREATE TABLE IF NOT EXISTS sepia.ft_models (
    id bigserial PRIMARY KEY,
    name text NOT NULL UNIQUE,
    base_model text NOT NULL,
    job_id bigint REFERENCES sepia.ft_jobs(id) ON DELETE SET NULL,
    dataset_hash text NOT NULL,
    runner_name text NOT NULL,
    artifact text NOT NULL,
    endpoint_name text,
    trained_level text,
    trained_compartments text[] NOT NULL DEFAULT '{}',
    eval_run_id bigint REFERENCES sepia.eval_runs(id) ON DELETE SET NULL,
    eval_pass_rate double precision,
    state text NOT NULL CHECK (state IN ('ready', 'live', 'retired', 'rolled_back')),
    promoted_job text,
    created_by text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    promoted_at timestamptz
);

CREATE INDEX IF NOT EXISTS ft_models_by_job ON sepia.ft_models (promoted_job, state);

CREATE TABLE IF NOT EXISTS sepia.job_tiers (
    job text NOT NULL,
    endpoint_name text NOT NULL REFERENCES sepia.ai_endpoints(name) ON DELETE CASCADE,
    added_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (job, endpoint_name)
);
