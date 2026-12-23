#!/bin/sh
# Brings the shakedown stack up from nothing, runs mail, Stripe and sign-in end to end against it, and takes it all down
# again (deploy/shakedown/shakedown.py says what each step proves). SHAKEDOWN_KEEP=1 leaves the stack up afterwards.
set -e
cd "$(dirname "$0")/../.."
exec ${SEPIA_PYTHON:-$(command -v py > /dev/null 2>&1 && echo "py -3" || echo python3)} deploy/shakedown/shakedown.py check
