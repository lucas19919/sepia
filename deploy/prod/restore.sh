#!/bin/sh
# Restores a backup made by backup.sh, checking it before anything is replaced:
#
#     sh deploy/prod/restore.sh --check sepia-20261214T031500Z.tar.age   # checks it restores, and changes nothing
#     sh deploy/prod/restore.sh sepia-20261214T031500Z.tar.age           # restores it
#
# The archive is opened with the age identity in SEPIA_BACKUP_AGE_IDENTITY, or given with `-i FILE`: the key file made
# with the public key backups are encrypted to, which belongs off this server and is only brought here to restore.
#
# Every checksum must match, and the store must restore into a scratch database with every table's rows the same as
# when the backup was taken. Only then is anything replaced: a backup of how things are now is taken first, unless
# --no-backup-first is given, Sepia is stopped, the scratch database and the store swap names in one transaction,
# /sepia/data is replaced with the backup's, and so is each managed service's volume the backup holds, such as Garage's,
# with that service stopped, and Sepia and the services are started again. The store as it was is kept as
# `sepia_before_<time>`, to drop once the restore is known to be right.
set -eu
. "$(dirname "$0")/common.sh"

check_only=""
backup_first=1
identity="$(setting SEPIA_BACKUP_AGE_IDENTITY)"
archive=""
while [ $# -gt 0 ]; do
  case "$1" in
    --check) check_only=1 ;;
    --no-backup-first) backup_first="" ;;
    -i) identity="${2:-}"; shift ;;
    -*) fail "there's no option $1. Give --check, --no-backup-first or -i FILE, then the backup." ;;
    *) archive="$1" ;;
  esac
  shift
done
[ -n "$archive" ] || fail "name the backup to restore, such as \`sh deploy/prod/restore.sh --check /var/backups/sepia/sepia-<time>.tar.age\`."
[ -f "$archive" ] || fail "there's no backup at $archive."
[ -n "$identity" ] || fail "give the age key file the backup was encrypted to, with -i FILE or SEPIA_BACKUP_AGE_IDENTITY."
[ -f "$identity" ] || fail "there's no age key file at $identity."
command -v age > /dev/null || fail "age isn't installed, so the backup can't be opened. Install it, such as with \`apt install age\`."
store="$(store_container)"

umask 077
work="$(mktemp -d)"
scratch="${database}_restoring"
trap 'rm -rf "$work"' EXIT INT TERM

say "opening $archive"
age -d -i "$identity" "$archive" | tar -C "$work" -xf - || fail "the backup couldn't be opened with $identity. Check it's the key the backup was encrypted to."
(cd "$work" && sha256sum -c --quiet SHA256SUMS) || fail "the backup's checksums don't match, so it's damaged. Nothing was changed. Restore an older one."
tar -tzf - < "$work/data.tar.gz" > /dev/null || fail "the backup's copy of $data_dir is damaged. Nothing was changed. Restore an older one."
if [ -f "$work/managed.tar.gz" ]; then
  tar -tzf - < "$work/managed.tar.gz" > /dev/null || fail "the backup's copy of the managed services is damaged. Nothing was changed. Restore an older one."
fi

# Inside the store's container: the dump comes on stdin, goes into the scratch database, and every table's rows are
# counted there, the same way the backup counted them.
restore='set -eu
db="$1"; user="$2"; scratch="$3"; counts="$4"
export PGOPTIONS="-c client_min_messages=warning"
work="$(mktemp -d)"
trap '\''rm -rf "$work"'\'' EXIT
cat > "$work/store.dump"
psql -X -q -v ON_ERROR_STOP=1 -U "$user" -d postgres -v scratch="$scratch" > /dev/null << SQL
DROP DATABASE IF EXISTS :"scratch" WITH (FORCE);
CREATE DATABASE :"scratch" TEMPLATE template0;
SQL
pg_restore -U "$user" -d "$scratch" --exit-on-error "$work/store.dump"
printf "%s\n" "$counts" | psql -X -q -At -v ON_ERROR_STOP=1 -U "$user" -d "$scratch"'

drop_scratch() {
  echo 'DROP DATABASE IF EXISTS :"scratch" WITH (FORCE);' | docker exec -i "$store" psql -X -q -U "$user" -d postgres -v scratch="$scratch" > /dev/null 2>&1 || true
}

say "restoring the store into $scratch, to check it"
if ! docker exec -i "$store" sh -c "$restore" restore "$database" "$user" "$scratch" "$COUNTS_SQL" < "$work/store.dump" > "$work/restored.tsv"; then
  drop_scratch
  fail "the store didn't restore. Nothing was changed. What Postgres said is above."
fi
if ! cmp -s "$work/counts.tsv" "$work/restored.tsv"; then
  drop_scratch
  say "these tables came back with other row counts than the backup was taken with (backup, then restored):"
  diff "$work/counts.tsv" "$work/restored.tsv" >&2 || true
  fail "the restore doesn't match the backup, so nothing was changed. Restore an older one."
fi
tables="$(wc -l < "$work/counts.tsv" | tr -d ' ')"
rows="$(awk -F '\t' '{ n += $2 } END { print n + 0 }' "$work/counts.tsv")"
say "the store restores: every checksum and all $tables tables' rows match, $rows rows in all"

if [ -n "$check_only" ]; then
  drop_scratch
  say "checked only, so nothing was changed"
  exit 0
fi

if [ -n "$backup_first" ]; then
  say "backing up how things are now, first"
  sh "$here/backup.sh" || { drop_scratch; fail "the backup of how things are now didn't finish, so nothing was changed. Give --no-backup-first to restore without one."; }
fi

# Replacing /sepia/data, with Sepia stopped: what the backup holds is unpacked beside it first, then what's there is
# emptied, keeping the volumes mounted in it, and the backup's moved in.
replace_data='set -eu
dir="$1"
cd "$dir"
rm -rf .restoring
mkdir .restoring
tar -C .restoring -xzf -
empty() {
  for entry in "$1"/* "$1"/.[!.]* "$1"/..?*; do
    if [ ! -e "$entry" ] && [ ! -L "$entry" ]; then continue; fi
    if [ "$entry" = "$dir/.restoring" ]; then continue; fi
    if [ -d "$entry" ] && [ ! -L "$entry" ] && [ "$(stat -c %d "$entry")" != "$(stat -c %d "$1")" ]; then
      empty "$entry"
    else
      rm -rf "$entry"
    fi
  done
}
empty "$dir"
cp -a .restoring/. ./
rm -rf .restoring'

if [ -n "${SEPIA_DATA_CONTAINER:-}" ]; then
  # Containers named by hand are left running: whoever named them stopped what uses them.
  run_in_data() { docker exec -i "$SEPIA_DATA_CONTAINER" sh -c "$replace_data" replace "$data_dir"; }
  stop_sepia() { :; }
  start_sepia() { :; }
else
  run_in_data() { compose run --rm --no-deps -T --entrypoint sh sepia -c "$replace_data" replace "$data_dir"; }
  stop_sepia() { compose stop sepia; }
  start_sepia() { compose up -d sepia caddy garage; }
fi

before="${database}_before_$(date -u +%Y%m%d%H%M%S)"
say "stopping Sepia, and swapping the store for the restored one"
stop_sepia
docker exec -i "$store" psql -X -q -v ON_ERROR_STOP=1 -U "$user" -d postgres -v db="$database" -v scratch="$scratch" -v before="$before" > /dev/null << 'SQL' || { start_sepia; fail "the store couldn't be swapped, so it's as it was, and Sepia is started again. What Postgres said is above."; }
BEGIN;
SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = :'db' AND pid <> pg_backend_pid();
ALTER DATABASE :"db" RENAME TO :"before";
ALTER DATABASE :"scratch" RENAME TO :"db";
COMMIT;
SQL
say "replacing $data_dir"
run_in_data < "$work/data.tar.gz" || fail "the store is restored, but $data_dir couldn't be replaced, so Sepia is left stopped. Fix what's said above and run this again, or swap the store back from $before."
if [ -f "$work/managed.tar.gz" ] && [ -z "${SEPIA_DATA_CONTAINER:-}" ]; then
  # Each managed service's folder in the backup goes back into that service's volume, with the service stopped. The
  # services' own images have no shell, so Sepia's image does the unpacking.
  mkdir "$work/managed"
  tar -C "$work/managed" -xzf - < "$work/managed.tar.gz"
  project="$(compose config --format json 2> /dev/null | sed -n 's/^ *"name": *"\([^"]*\)".*/\1/p' | head -n 1)"
  for service in "$work/managed"/*/; do
    [ -d "$service" ] || continue
    name="$(basename "$service")"
    volume="$(docker volume ls -q --filter "label=com.docker.compose.project=${project:-sepia-prod}" --filter "label=com.docker.compose.volume=$name")"
    [ -n "$volume" ] || { say "there's no $name volume here, so its backup was left out. Start it once with \`docker compose up -d $name\` and run this again to restore it."; continue; }
    say "replacing $name's volume"
    compose stop "$name" > /dev/null 2>&1 || true
    tar -C "$service" -cf - . | docker run --rm -i --user 10001:10001 -v "$volume:/target" --entrypoint sh sepia:prod -c 'set -eu; cd /target; find . -mindepth 1 -delete; tar -xf -' \
      || fail "the store and $data_dir are restored, but $name's volume couldn't be replaced. Fix what's said above and run this again."
  done
fi
start_sepia
say "restored from $archive. The store as it was is kept as $before: once Sepia is right, drop it with"
say "  docker compose exec store psql -U $user -d postgres -c 'DROP DATABASE $before'"
