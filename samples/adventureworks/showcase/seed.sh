#!/bin/sh
# Restores AdventureWorks into the showcase's own sample ERP, the first time its stack starts, with its stock from
# stock.sql. It runs in the Postgres image the sample ERP runs, which has pg_restore, from compose.yaml beside it, and
# never touches a sample ERP outside that stack. Once the database holds its stock, it changes nothing.
set -e
: "${PGHOST:?Set PGHOST to the sample ERP, as compose.yaml does.}"
db="${SEPIA_SAMPLE_DB:-adventureworks}"
until pg_isready -q -d postgres; do sleep 1; done
if psql -d "$db" -Atqc "SELECT 1 FROM production.productinventory LIMIT 1" > /dev/null 2>&1; then
  echo "AdventureWorks is restored already"
  exit 0
fi
if [ -n "$(psql -d postgres -Atqc "SELECT 1 FROM pg_database WHERE datname = '$db'")" ]; then
  echo "The sample ERP holds a database $db without AdventureWorks' stock, so a restore stopped part way. Run \`docker compose down -v\` with the same files, and start again." >&2
  exit 1
fi
echo "Restoring AdventureWorks, which takes a minute"
psql -d postgres -qc "CREATE DATABASE $db"
pg_restore -d "$db" --no-owner --no-acl /sample/adventureworks.dump
psql -d "$db" -q -v ON_ERROR_STOP=1 -f /sample/stock.sql
echo "AdventureWorks is restored, with $(psql -d "$db" -Atqc 'SELECT count(*) FROM production.productinventory') inventory rows"
