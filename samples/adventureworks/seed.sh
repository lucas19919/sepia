#!/bin/sh
# Restores the AdventureWorks sample into the sample ERP, as the database `adventureworks` or the one named, and adds
# its stock. It needs the containers from deploy/ running.
#
#     sh samples/adventureworks/seed.sh
#     sh samples/adventureworks/seed.sh adventureworks_e2e
#
# The dump holds every table the model reads except the inventory, so this adds production.productinventory from
# stock.sql, which says how.
set -e
cd "$(dirname "$0")"
db="${1:-adventureworks}"
erp="${SEPIA_ERP_CONTAINER:-sepia-core-sample-erp-1}"
# Git Bash would otherwise turn the arguments that start with a slash into Windows paths.
export MSYS_NO_PATHCONV=1
docker exec "$erp" psql -U erp -d postgres -qc "DROP DATABASE IF EXISTS $db WITH (FORCE)" -c "CREATE DATABASE $db"
docker exec -i "$erp" pg_restore -U erp -d "$db" --no-owner --no-acl < adventureworks.dump
docker exec -i "$erp" psql -U erp -d "$db" -q -v ON_ERROR_STOP=1 < stock.sql
echo "restored $db, with $(docker exec "$erp" psql -U erp -d "$db" -Atc 'SELECT count(*) FROM production.productinventory') inventory rows"
