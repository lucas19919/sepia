-- What a sign-in with a system was started for. Only added.
--
-- Beside the source and connector: the kind of system (`preset`), the folder it should read, and whether it was started
-- in the first setup. Never a login. Empty for one started by an older Sepia, which only signed in with Salesforce.
ALTER TABLE sepia.source_sign_ins ADD COLUMN IF NOT EXISTS asked jsonb;
