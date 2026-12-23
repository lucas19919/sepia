-- Managed services and verified backups (product.md, P42, PR 104). Each table is only added.
--
-- `sepia.managed_services`: the secrets of each opt-in service Sepia runs beside itself as a Compose service, such as
-- Garage for file storage: its admin key and any secret of its own (Garage's RPC secret), as one JSON object sealed
-- under SEPIA_SECRETS_KEY for the service's kind. Sepia makes them once, at its first start with the service's key
-- folder mounted, and gives the service only its own files there. It reaches the service over the internal network,
-- never through a Docker socket.
CREATE TABLE IF NOT EXISTS sepia.managed_services (
    kind text PRIMARY KEY,
    key_id text NOT NULL,
    nonce bytea NOT NULL,
    sealed bytea NOT NULL,
    made_at timestamptz NOT NULL DEFAULT now()
);

-- `sepia.managed_resources`: what Sepia provisioned in a managed service, such as a bucket for Drive or for Backups:
-- the service's kind, the resource's name in it, the capability it meets, the source it's read as, and its state:
-- `running`, `suspended`, `removed` or `failed`. `settings` is what the person asked for, such as how much space,
-- and `details` what the service said, such as the bucket's name and how much is used. Neither ever holds a secret:
-- the source's login is sealed in `sepia.source_logins`. A resource is turned on, off and removed by a person on
-- Sepia's own screens, never an agent or an AI over MCP.
CREATE TABLE IF NOT EXISTS sepia.managed_resources (
    id bigserial PRIMARY KEY,
    kind text NOT NULL,
    name text NOT NULL,
    capability text NOT NULL,
    source text,
    state text NOT NULL DEFAULT 'running',
    settings jsonb NOT NULL DEFAULT '{}',
    details jsonb NOT NULL DEFAULT '{}',
    problem text,
    made_by text NOT NULL,
    made_at timestamptz NOT NULL DEFAULT now(),
    changed_by text,
    changed_at timestamptz NOT NULL DEFAULT now(),
    checked_at timestamptz
);
CREATE INDEX IF NOT EXISTS managed_resources_kind ON sepia.managed_resources (kind, name);

-- Backups (P42): Sepia's own, encrypted with age to the recovery key's public half, which is all Sepia keeps of it, and
-- sent with restic to each destination. One row of settings: the recipient, what's kept (14 daily, 8 weekly and 12
-- monthly), the hour they run and the day the newest is restored into a scratch database and checked.
CREATE TABLE IF NOT EXISTS sepia.backup_settings (
    id integer PRIMARY KEY,
    recipient text,
    recipient_set_by text,
    recipient_set_at timestamptz,
    keep_daily integer NOT NULL DEFAULT 14,
    keep_weekly integer NOT NULL DEFAULT 8,
    keep_monthly integer NOT NULL DEFAULT 12,
    hour integer NOT NULL DEFAULT 3,
    check_weekday integer NOT NULL DEFAULT 0,
    started boolean NOT NULL DEFAULT false,
    changed_by text,
    changed_at timestamptz NOT NULL DEFAULT now()
);

-- Where backups go: each a source of the `restic` connector, whose login is sealed in `sepia.source_logins`. `kind` is
-- how it's reached (`here`, `s3`, `sftp`, `storagebox`, `webdav`) and `label` what a person called it. A destination
-- is used once it's `active`; one taken away keeps its row, with `removed_at`.
CREATE TABLE IF NOT EXISTS sepia.backup_destinations (
    source text PRIMARY KEY,
    label text NOT NULL,
    kind text NOT NULL,
    active boolean NOT NULL DEFAULT false,
    added_by text NOT NULL,
    added_at timestamptz NOT NULL DEFAULT now(),
    last_ok_at timestamptz,
    last_error text,
    used_bytes bigint,
    removed_at timestamptz
);

-- Each backup: when, what it held, how big it was, its checksum, every table's rows as it counted them, and where it
-- went (`sent`: each destination's source with its snapshot or what went wrong, in Sepia's own words). The newest
-- backup alone keeps a key that opens it, sealed, so its restore can be checked; the next backup takes it away, so a
-- stolen server can read no backup older than what it holds itself.
CREATE TABLE IF NOT EXISTS sepia.backups (
    id bigserial PRIMARY KEY,
    stamp text NOT NULL,
    state text NOT NULL DEFAULT 'running',
    started_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz,
    started_by text,
    contents text[] NOT NULL DEFAULT '{}',
    size_bytes bigint,
    sha256 text,
    tables integer,
    rows_counted bigint,
    counts jsonb,
    sent jsonb NOT NULL DEFAULT '{}',
    problem text,
    check_key_id text,
    check_nonce bytea,
    check_sealed bytea
);
CREATE INDEX IF NOT EXISTS backups_started ON sepia.backups (started_at DESC);

-- Each restore check: the backup, the destination it was read back from, and how it went: how many tables there were,
-- how many matched, and the ones that didn't with their rows backed up and restored, never a row's values. A failed
-- one waits in Decisions for whoever may manage sources until it's dismissed or a later check passes.
CREATE TABLE IF NOT EXISTS sepia.backup_checks (
    id bigserial PRIMARY KEY,
    backup_id bigint NOT NULL,
    from_source text,
    started_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz,
    started_by text,
    ok boolean,
    tables integer,
    matched integer,
    mismatched jsonb NOT NULL DEFAULT '[]',
    steps jsonb NOT NULL DEFAULT '[]',
    problem text,
    dismissed_at timestamptz,
    dismissed_by text
);
CREATE INDEX IF NOT EXISTS backup_checks_backup ON sepia.backup_checks (backup_id);
