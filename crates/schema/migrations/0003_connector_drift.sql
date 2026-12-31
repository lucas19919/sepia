-- Source table schema snapshots and structured schema-drift diffs per (source, entity) on sepia.sync_cursors.

ALTER TABLE sepia.sync_cursors
    ADD COLUMN IF NOT EXISTS schema_columns jsonb,
    ADD COLUMN IF NOT EXISTS schema_drift jsonb,
    ADD COLUMN IF NOT EXISTS drift_at timestamp with time zone;
