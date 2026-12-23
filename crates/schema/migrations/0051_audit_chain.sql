-- The audit log as a hash chain an auditor can check (product.md P35, PR 97). Each entry written from now on keeps the
-- hash of the entry before it (`prev_hash`) and its own (`entry_hash`, SHA-256 over the entry's canonical form and
-- `prev_hash`), so changing or deleting one breaks the chain from there on. `crates/engine/src/audit.rs` writes and
-- checks them, and says what the canonical form is. The log can only be added to (the triggers of migrations 1 and
-- 31 stay as they are), so the entries written before this stay unchained, and the chain starts at the first one
-- written after it.
ALTER TABLE sepia.audit ADD COLUMN IF NOT EXISTS prev_hash text;
ALTER TABLE sepia.audit ADD COLUMN IF NOT EXISTS entry_hash text;
CREATE INDEX IF NOT EXISTS audit_chained ON sepia.audit (id) WHERE entry_hash IS NOT NULL;

-- The chain's head: the last entry chained, and its hash. Writing an entry takes this one row's lock, so entries are
-- chained one at a time and in the order of their ids, and it says where the log should end, so entries cut off the
-- end are missed too. Nothing else writes it. Its row is made by the first entry chained, so the table starts empty.
CREATE TABLE IF NOT EXISTS sepia.audit_chain (
    one boolean PRIMARY KEY DEFAULT true CHECK (one),
    last_id bigint,
    last_hash text
);

-- How far the audit log has been sent to the firm's SIEM, which Settings' Access sets up (`setups.rs`, `audit.rs`):
-- the last entry it took, and the last try's outcome as a plain code, never what the SIEM said. Its row is made by the
-- outbox's first round with a sink set up.
CREATE TABLE IF NOT EXISTS sepia.audit_sink (
    one boolean PRIMARY KEY DEFAULT true CHECK (one),
    sent_id bigint NOT NULL DEFAULT 0,
    sent_at timestamptz,
    tried_at timestamptz,
    problem text
);
