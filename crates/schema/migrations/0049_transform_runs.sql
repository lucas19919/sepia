-- Staged transforms (product.md, P29, PR 91): what each step of a model's `transforms.yaml` did on each sync.
--
-- One row a step a sync, kept whether the step ran or was held. `state` is `done`, `drift` (it ran, and what it reads
-- changed shape in a way it doesn't depend on) or `held` (it didn't run, so the types it fills keep their last good
-- rows). `why` says what held it: `check` (one of its checks failed), `column_gone` (a column it reads is gone),
-- `failed` (its SQL failed as it ran) or `upstream` (something it reads wasn't read, or was held). `inputs` keeps each
-- input's columns and their types, so the next sync can tell what changed. `checks` and `drift` say what was found, in
-- counts and column names: never a row's values. `sync_id` is the sync that loaded after it, and stays empty when the
-- sync stopped before it loaded.
CREATE TABLE IF NOT EXISTS sepia.transform_runs (
    id bigserial PRIMARY KEY,
    sync_id bigint REFERENCES sepia.syncs (id),
    step text NOT NULL,
    state text NOT NULL,
    why text,
    reason text,
    rows bigint,
    millis bigint,
    inputs jsonb NOT NULL DEFAULT '[]'::jsonb,
    checks jsonb NOT NULL DEFAULT '[]'::jsonb,
    drift jsonb NOT NULL DEFAULT '[]'::jsonb,
    ran_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS transform_runs_by_step ON sepia.transform_runs (step, id DESC);
