-- The audit log can't be emptied with TRUNCATE either (the security review of 2026-12-05). The trigger from the first
-- migration stops UPDATE and DELETE row by row, and TRUNCATE skips row triggers, so this one runs once for the
-- statement. Nothing in Sepia truncates the audit log, so no write of the previous version can fail on it.
CREATE OR REPLACE TRIGGER audit_never_truncated BEFORE TRUNCATE ON sepia.audit
    FOR EACH STATEMENT EXECUTE FUNCTION sepia.audit_is_append_only();
