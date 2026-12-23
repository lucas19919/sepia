# What backup.sh and restore.sh share: their settings, how they reach the store's and Sepia's containers, and how the
# store's rows are counted. It's read by them, not run.
#
# Settings come from the environment, then from deploy/prod/.env. The containers are compose's `store` and `sepia`,
# unless SEPIA_STORE_CONTAINER and SEPIA_DATA_CONTAINER name others, as the tests do, with SEPIA_STORE_DATABASE,
# SEPIA_STORE_USER and SEPIA_DATA_DIR for what's in them. Postgres's tools run inside the store's container, so the
# server needs only Docker, tar, sha256sum and age.

here="$(cd "$(dirname "$0")" && pwd)"
# Git Bash on Windows would rewrite the containers' own paths, such as /sepia/data, into Windows ones.
export MSYS_NO_PATHCONV=1

fail() {
  echo "sepia: $*" >&2
  exit 1
}

say() {
  echo "sepia: $*" >&2
}

# A setting: the environment's value, or else .env's, or else the default given.
setting() {
  eval "value=\${$1:-}"
  if [ -z "$value" ] && [ -f "$here/.env" ]; then
    value="$(sed -n "s/^$1=//p" "$here/.env" | tail -n 1 | tr -d '\r')"
  fi
  printf '%s' "${value:-${2:-}}"
}

compose() {
  docker compose --project-directory "$here" -f "$here/docker-compose.yml" "$@"
}

store_container() {
  container="${SEPIA_STORE_CONTAINER:-$(compose ps -q store 2> /dev/null)}"
  [ -n "$container" ] || fail "the store isn't running. Start it with \`docker compose up -d store\` in deploy/prod/."
  printf '%s' "$container"
}

database="${SEPIA_STORE_DATABASE:-sepia}"
user="${SEPIA_STORE_USER:-sepia}"
data_dir="${SEPIA_DATA_DIR:-/sepia/data}"
# The managed services' folders, as they're mounted into Sepia, one folder each: garage/ is Garage's volume.
managed_dir="${SEPIA_MANAGED_DATA_DIR:-/sepia/managed-data}"

# Every table's rows, one line each as `schema.table<TAB>rows`, in the same order every time. A backup keeps the counts
# it was taken with, and a restore must come out with the same ones before it replaces anything.
COUNTS_SQL="SELECT format('SELECT %L || E''\\t'' || count(*) FROM %I.%I', n.nspname || '.' || c.relname, n.nspname, c.relname)
FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
WHERE c.relkind IN ('r', 'p') AND n.nspname NOT IN ('pg_catalog', 'information_schema') AND n.nspname NOT LIKE 'pg\\_%'
ORDER BY n.nspname, c.relname
\\gexec"
