#!/bin/sh
# Starts the shakedown stack and Sepia against it, to try by hand as docs/shakedown.md says. Ctrl-C stops Sepia; the
# stack stays up until down.sh. SHAKEDOWN_STRIPE=real uses a Stripe test key given in Build's Connect instead of stripe-mock.
set -e
cd "$(dirname "$0")/../.."
exec ${SEPIA_PYTHON:-$(command -v py > /dev/null 2>&1 && echo "py -3" || echo python3)} deploy/shakedown/shakedown.py up
