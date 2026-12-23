#!/bin/sh
# Copies every crate Sepia builds with, from this machine's cargo cache, into deploy/crates/vendor, so the image builds
# without fetching any. Nothing is downloaded: it fails if the cache lacks a crate, and then a `cargo build` here fetches it once.
set -e
cd "$(dirname "$0")/../.."
echo "Copying the crates into deploy/crates/vendor, which takes a minute or two."
cargo vendor --quiet --offline --locked deploy/crates/vendor > /dev/null
echo "The crates are in deploy/crates/vendor. Build the image with: docker compose up --build"
