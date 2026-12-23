-- Agent evals (product.md, P33, PR 95): an agent replayed on decided cases in a dry run, and scored.
--
-- An eval set freezes decided cases for one agent. Each case is a record a person decided an action on, the signal it
-- came from if any, and what was expected: the action a person approved, or nothing where a person declined. A case
-- keeps the record's address and what reading it needed then (`level`, `compartments`), never the record's values, so
-- a reader below that never sees the case, and one who can't read the record now doesn't either. `note` is the
-- decider's note as it was read at the set's ceiling (`level_cap`, `compartments`), and is shown only to a reader
-- cleared for that.
--
-- A run replays the agent on a set with one model, as a preview: nothing is written and nothing goes to the outbox.
-- `level_cap` and `compartments` are what the run was capped at, the agent's clearance and its model's together. Each
-- case's result keeps what the agent proposed (an action's name and the record it's on), whether that matched, the
-- numbers it cited and those it couldn't back, guard refusals, tokens and time. What the agent said is shown only to
-- a reader cleared for what the run was capped at. Scores are counted again for each reader, over the cases they may
-- read, so a run's totals here are what its runner saw.
-- These are new tables; 0037's `eval_runs` and `eval_cases` stay the model endpoint evals they are.
CREATE TABLE IF NOT EXISTS sepia.eval_sets (
    id bigserial PRIMARY KEY,
    agent text NOT NULL,
    name text NOT NULL,
    filters jsonb NOT NULL DEFAULT '{}'::jsonb,
    level_cap integer NOT NULL,
    compartments text[] NOT NULL DEFAULT '{}',
    made_by text NOT NULL,
    made_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS eval_sets_by_agent ON sepia.eval_sets (agent, id DESC);

CREATE TABLE IF NOT EXISTS sepia.eval_set_cases (
    id bigserial PRIMARY KEY,
    set_id bigint NOT NULL REFERENCES sepia.eval_sets (id) ON DELETE CASCADE,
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
    compartments text[] NOT NULL DEFAULT '{}'
);
CREATE INDEX IF NOT EXISTS eval_set_cases_by_set ON sepia.eval_set_cases (set_id, id);

CREATE TABLE IF NOT EXISTS sepia.agent_eval_runs (
    id bigserial PRIMARY KEY,
    set_id bigint NOT NULL REFERENCES sepia.eval_sets (id) ON DELETE CASCADE,
    agent text NOT NULL,
    endpoint text NOT NULL,
    model text NOT NULL,
    model_version text NOT NULL,
    run_by text NOT NULL,
    level_cap integer NOT NULL,
    compartments text[] NOT NULL DEFAULT '{}',
    total integer NOT NULL DEFAULT 0,
    matched integer NOT NULL DEFAULT 0,
    skipped integer NOT NULL DEFAULT 0,
    dry boolean NOT NULL DEFAULT true,
    started_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz
);
CREATE INDEX IF NOT EXISTS agent_eval_runs_by_agent ON sepia.agent_eval_runs (agent, id DESC);

CREATE TABLE IF NOT EXISTS sepia.agent_eval_results (
    id bigserial PRIMARY KEY,
    run_id bigint NOT NULL REFERENCES sepia.agent_eval_runs (id) ON DELETE CASCADE,
    case_id bigint NOT NULL REFERENCES sepia.eval_set_cases (id) ON DELETE CASCADE,
    session_id bigint,
    proposed jsonb NOT NULL DEFAULT '[]'::jsonb,
    matched boolean NOT NULL,
    cited integer NOT NULL DEFAULT 0,
    unbacked integer NOT NULL DEFAULT 0,
    violations integer NOT NULL DEFAULT 0,
    tokens integer NOT NULL DEFAULT 0,
    millis integer NOT NULL DEFAULT 0,
    said text,
    problem text
);
CREATE INDEX IF NOT EXISTS agent_eval_results_by_run ON sepia.agent_eval_results (run_id, id);
