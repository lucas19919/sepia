-- Job lanes (fast, ingest, heavy), per-source concurrency keys, lease ownership, and latency/dead-letter telemetry.

ALTER TABLE sepia.jobs
    ADD COLUMN IF NOT EXISTS lane text NOT NULL DEFAULT 'ingest',
    ADD COLUMN IF NOT EXISTS source_key text,
    ADD COLUMN IF NOT EXISTS claimed_by text,
    ADD COLUMN IF NOT EXISTS started_at timestamp with time zone,
    ADD COLUMN IF NOT EXISTS duration_ms integer,
    ADD COLUMN IF NOT EXISTS dead_lettered_at timestamp with time zone;

UPDATE sepia.jobs
SET lane = CASE
    WHEN kind = 'filing' THEN 'fast'
    WHEN kind = 'file_read' THEN 'ingest'
    ELSE 'heavy'
END
WHERE lane = 'ingest' AND kind <> 'file_read';

UPDATE sepia.jobs
SET source_key = COALESCE(
    NULLIF(payload->>'system', ''),
    NULLIF(payload->>'runner', ''),
    CASE WHEN kind = 'file_read' AND position(':' IN COALESCE(payload->>'object_id', '')) > 0
         THEN split_part(payload->>'object_id', ':', 1)
         ELSE NULL
    END
)
WHERE source_key IS NULL;

CREATE INDEX IF NOT EXISTS jobs_lane_due ON sepia.jobs USING btree (lane, state, next_attempt);

CREATE INDEX IF NOT EXISTS jobs_source_active ON sepia.jobs USING btree (source_key, state) WHERE (source_key IS NOT NULL);

CREATE INDEX IF NOT EXISTS jobs_dead_letter ON sepia.jobs USING btree (lane, dead_lettered_at DESC) WHERE (dead_lettered_at IS NOT NULL);
