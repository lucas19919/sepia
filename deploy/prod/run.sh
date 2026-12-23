#!/bin/bash
# Starts Sepia in its production image, as deploy/prod/docker-compose.yml runs it: the engine, behind Caddy, and once
# it answers, the outbox worker that sends what actions call out for. A new install starts as an empty workspace, and
# its log prints the one-time code that makes the first admin.
#
# A SIGTERM, as `docker compose stop` sends, goes to both: the engine finishes the requests it's answering, and the
# outbox the call it's sending, and each then stops. If either stops by itself, the other is stopped too, so the
# container ends and Docker starts it again.
set -u
cd /sepia
: "${SEPIA_STORE:?Set SEPIA_STORE to the store, as deploy/prod/docker-compose.yml does.}"
mkdir -p data/model data/blobs

sepia-engine http data/model --host 0.0.0.0 --port 8787 --app app/dist --secure-cookies --forwarded-for --agents &
engine=$!
outbox=""

stop() {
  kill -TERM "$engine" $outbox 2> /dev/null || true
}
trap stop TERM INT

# The engine brings the store up to date before it answers, so the outbox starts only once it does.
until python deploy/prod/ready.py 2> /dev/null; do
  if ! kill -0 "$engine" 2> /dev/null; then
    wait "$engine"
    exit $?
  fi
  sleep 2
done
sepia-worker outbox data/model --store "$SEPIA_STORE" &
outbox=$!

wait -n "$engine" "$outbox"
status=$?
stop
wait "$engine" 2> /dev/null
wait "$outbox" 2> /dev/null
exit "$status"
