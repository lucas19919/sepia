-- An import is one decision, not one per row (PR 129). Each row of a file is still its own run of the type's create
-- action, on the audit log with its row and its retry key, and a run an import made names the file here. One that
-- needed nobody's approval isn't listed as a decision: Decisions, Decided and the Decision type leave it out, so a file
-- of a few hundred rows doesn't bury the decisions people made. One that waits for a person is listed as always.
-- Only added.
ALTER TABLE sepia.runs ADD COLUMN IF NOT EXISTS imported text;
