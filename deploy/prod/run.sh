#!/bin/bash
# Starts Sepia in its production image: the engine, behind Caddy, and the outbox worker (deploy/serve.sh). A new
# install's log prints the one-time code that makes the first admin.
set -u
cd /sepia
: "${SEPIA_STORE:?Set SEPIA_STORE to the store, as deploy/prod/docker-compose.yml does.}"
mkdir -p data/model data/blobs
exec bash deploy/serve.sh --secure-cookies --forwarded-for
