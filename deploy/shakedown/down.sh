#!/bin/sh
# Takes the shakedown stack down with its volumes, and forgets Sepia's model, so the next start is from nothing. The
# values in data/shakedown/values.env stay.
set -e
cd "$(dirname "$0")/../.."
exec ${SEPIA_PYTHON:-$(command -v py > /dev/null 2>&1 && echo "py -3" || echo python3)} deploy/shakedown/shakedown.py down
