-- Fine-Tune Studio Phase 0B: in-engine eval runs and per-case results for model endpoints.

CREATE TABLE IF NOT EXISTS sepia.eval_runs (
    id bigserial PRIMARY KEY,
    endpoint text NOT NULL,
    model text NOT NULL,
    model_version text NOT NULL,
    actor_id text NOT NULL,
    level_cap integer NOT NULL DEFAULT 0,
    compartments text[] NOT NULL DEFAULT '{}',
    total integer NOT NULL,
    passed integer NOT NULL,
    pass_rate double precision NOT NULL,
    min_pass_rate double precision NOT NULL DEFAULT 0.8,
    ok boolean NOT NULL,
    started_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS eval_runs_by_endpoint ON sepia.eval_runs (endpoint, finished_at DESC);

CREATE TABLE IF NOT EXISTS sepia.eval_cases (
    id bigserial PRIMARY KEY,
    eval_run_id bigint NOT NULL REFERENCES sepia.eval_runs(id) ON DELETE CASCADE,
    object_type text NOT NULL,
    question text NOT NULL,
    expected_uses text[] NOT NULL DEFAULT '{}',
    session_id bigint,
    passed boolean NOT NULL,
    grounded boolean NOT NULL,
    used_expected boolean NOT NULL,
    problem text
);

CREATE INDEX IF NOT EXISTS eval_cases_by_run ON sepia.eval_cases (eval_run_id);
