#!/bin/bash
# Runs the engine in Sepia's images, and once that answers, the outbox worker. A SIGTERM goes to both, and each finishes
# what it's doing. If either stops by itself the other is stopped too, so the container ends and Docker starts it again.
set -u
cd /sepia

sepia-engine http data/model --host 0.0.0.0 --port 8787 --app app/dist --agents "$@" &
engine=$!
outbox=""
asked=""

stop() {
  kill -TERM "$engine" $outbox 2> /dev/null || true
}
trap 'asked=yes; stop' TERM INT

# The engine brings the store up to date before it answers, so the outbox starts only once it does.
until python deploy/ready.py 2> /dev/null; do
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
# Stopping because it was asked to is no failure.
if [ -n "$asked" ]; then exit 0; fi
exit "$status"
