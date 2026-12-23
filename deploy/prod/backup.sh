#!/bin/sh
# Backs up Sepia running from deploy/prod: its store, dumped at one moment, and everything in /sepia/data, in one
# archive encrypted with age, so this server can make backups but never read them. Run it from cron as root, such as
# nightly:
#
#     15 3 * * * sh /opt/sepia/deploy/prod/backup.sh >> /var/log/sepia-backup.log 2>&1
#
# Its settings are in deploy/prod/.env (see .env.example): SEPIA_BACKUP_AGE_RECIPIENT, which it needs,
# SEPIA_BACKUP_DIR and SEPIA_BACKUP_KEEP_DAYS, and restic's or Borg's own variables for a copy off the server.
#
# The archive, `sepia-<time>.tar.age`, holds:
#   - store.dump: `pg_dump --format=custom` of the store, inside one snapshot, so every table is from the same moment;
#   - counts.tsv: every table's rows, counted inside that same snapshot, which restore.sh checks a restore against;
#   - data.tar.gz: /sepia/data, with the model and the files Sepia holds;
#   - managed.tar.gz: the managed services' own folders, such as Garage's files and its metadata with the snapshots it
#     takes of it, when Sepia runs any (they're mounted read-only into Sepia at /sepia/managed-data);
#   - SHA256SUMS: each file's checksum, which restore.sh checks first.
# It's written under another name and renamed once it's whole, so a backup that stopped part way never looks finished.
# Nothing unencrypted is left behind: what's made on the way is removed, whether it finishes or not.
set -eu
. "$(dirname "$0")/common.sh"

recipient="$(setting SEPIA_BACKUP_AGE_RECIPIENT)"
[ -n "$recipient" ] || fail "set SEPIA_BACKUP_AGE_RECIPIENT in deploy/prod/.env to the age public key backups are encrypted to (age1...). Make the pair with \`age-keygen -o sepia-backup.key\` on another machine, and keep the key file there."
command -v age > /dev/null || fail "age isn't installed, so the backup can't be encrypted. Install it, such as with \`apt install age\`."
dir="$(setting SEPIA_BACKUP_DIR /var/backups/sepia)"
keep="$(setting SEPIA_BACKUP_KEEP_DAYS 14)"
store="$(store_container)"
data="${SEPIA_DATA_CONTAINER:-$(compose ps -q sepia 2> /dev/null)}"
[ -n "$data" ] || fail "Sepia isn't running, so /sepia/data can't be read. Start it with \`docker compose up -d\` in deploy/prod/."

umask 077
mkdir -p "$dir"
stamp="$(date -u +%Y%m%dT%H%M%SZ)"
work="$(mktemp -d "$dir/.partial-$stamp.XXXXXX")"
trap 'rm -rf "$work"' EXIT INT TERM

# Inside the store's container: one session exports a snapshot and holds it open, while pg_dump and the counts both
# read from it. Its output is a tar of store.dump and counts.tsv.
dump='set -eu
db="$1"; user="$2"; counts="$3"
work="$(mktemp -d)"
trap '\''exec 3>&- 2> /dev/null; rm -rf "$work"'\'' EXIT
mkfifo "$work/hold"
psql -X -q -At -v ON_ERROR_STOP=1 -U "$user" -d "$db" < "$work/hold" > "$work/snapshot" &
holder=$!
exec 3> "$work/hold"
echo "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY; SELECT pg_export_snapshot();" >&3
waited=0
until grep -q . "$work/snapshot" 2> /dev/null; do
  waited=$((waited + 1))
  if [ "$waited" -gt 300 ] || ! kill -0 "$holder" 2> /dev/null; then
    echo "sepia: the store did not give a snapshot to back up from. Check it is running and that $user can read $db." >&2
    exit 1
  fi
  sleep 0.1
done
snapshot="$(head -n 1 "$work/snapshot")"
mkdir "$work/out"
pg_dump -U "$user" -d "$db" --format=custom --snapshot="$snapshot" --file="$work/out/store.dump"
printf "%s\n" "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;" "SET TRANSACTION SNAPSHOT '\''$snapshot'\'';" "$counts" "COMMIT;" \
  | psql -X -q -At -v ON_ERROR_STOP=1 -U "$user" -d "$db" > "$work/out/counts.tsv"
echo "COMMIT;" >&3
exec 3>&-
wait "$holder"
tar -C "$work/out" -cf - store.dump counts.tsv'

say "backing up the store"
docker exec -i "$store" sh -c "$dump" dump "$database" "$user" "$COUNTS_SQL" | tar -C "$work" -xf -
[ -s "$work/store.dump" ] && [ -s "$work/counts.tsv" ] || fail "the store's dump came back empty, so there's no backup. What the store said is above."

say "backing up $data_dir"
docker exec "$data" tar -C "$data_dir" --exclude=./.restoring -czf - . > "$work/data.tar.gz"
tar -tzf - < "$work/data.tar.gz" > /dev/null || fail "$data_dir couldn't be read whole, so there's no backup."

files="store.dump counts.tsv data.tar.gz"
if docker exec "$data" test -d "$managed_dir" 2> /dev/null && [ -n "$(docker exec "$data" ls -A "$managed_dir" 2> /dev/null)" ]; then
  say "backing up the managed services in $managed_dir"
  docker exec "$data" tar -C "$managed_dir" -czf - . > "$work/managed.tar.gz"
  tar -tzf - < "$work/managed.tar.gz" > /dev/null || fail "$managed_dir couldn't be read whole, so there's no backup."
  files="$files managed.tar.gz"
fi

(cd "$work" && sha256sum $files > SHA256SUMS)
archive="$dir/sepia-$stamp.tar.age"
# Two backups in the same second, such as restore.sh taking one, keep both.
if [ -e "$archive" ]; then archive="$dir/sepia-$stamp-$$.tar.age"; fi
tar -C "$work" -cf - SHA256SUMS $files | age -r "$recipient" -o "$work/archive.age"
mv "$work/archive.age" "$archive"

tables="$(wc -l < "$work/counts.tsv" | tr -d ' ')"
rows="$(awk -F '\t' '{ n += $2 } END { print n + 0 }' "$work/counts.tsv")"
say "backed up to $archive: $tables tables, $rows rows, and $data_dir"

# Older backups than the days kept go, only ever this script's own.
find "$dir" -maxdepth 1 -name 'sepia-*.tar.age' -type f -mtime +"$keep" -exec rm -f {} +

# A copy off this server, with restic or Borg, when either is set up. Each encrypts again with its own password.
if [ -n "$(setting RESTIC_REPOSITORY)" ]; then
  command -v restic > /dev/null || fail "RESTIC_REPOSITORY is set but restic isn't installed. The backup is in $archive, but not copied off this server."
  RESTIC_REPOSITORY="$(setting RESTIC_REPOSITORY)"
  export RESTIC_REPOSITORY
  password_file="$(setting RESTIC_PASSWORD_FILE)"
  if [ -n "$password_file" ]; then export RESTIC_PASSWORD_FILE="$password_file"; fi
  restic backup --quiet --tag sepia "$archive"
  say "copied to restic's $RESTIC_REPOSITORY"
fi
if [ -n "$(setting BORG_REPO)" ]; then
  command -v borg > /dev/null || fail "BORG_REPO is set but Borg isn't installed. The backup is in $archive, but not copied off this server."
  BORG_REPO="$(setting BORG_REPO)"
  export BORG_REPO
  passcommand="$(setting BORG_PASSCOMMAND)"
  if [ -n "$passcommand" ]; then export BORG_PASSCOMMAND="$passcommand"; fi
  (cd "$dir" && borg create "::sepia-$stamp" "sepia-$stamp.tar.age")
  say "copied to Borg's $BORG_REPO"
fi
