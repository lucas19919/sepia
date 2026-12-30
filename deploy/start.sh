#!/bin/sh
# Starts Sepia as compose.yaml runs it: an empty workspace, or with SEPIA_SAMPLE a sample, seeded and synced the first
# time. While nobody may manage it, its log prints the one-time code that makes the first admin. SEPIA_BACKGROUND=off
# leaves out the outbox worker and the agents, for a showcase that runs their rounds itself.
set -e
cd /sepia
: "${SEPIA_STORE:?Set SEPIA_STORE to the store, as compose.yaml does.}"
sample="${SEPIA_SAMPLE:-}"
serve() {
  if [ "${SEPIA_BACKGROUND:-}" = off ]; then
    exec sepia-engine http data/model --host 0.0.0.0 --port 8787 --app app/dist
  fi
  exec bash deploy/serve.sh
}
mkdir -p data
# The key that seals the logins pasted in the browser. Unless it's set, a random one is made the first time and kept in
# the data volume, readable only here, in the file the image names in SEPIA_SECRETS_KEY_FILE. `docker compose down -v`
# forgets it with the logins it sealed. deploy/prod never makes one: it needs SEPIA_SECRETS_KEY set.
if [ -z "${SEPIA_SECRETS_KEY:-}" ]; then
  if [ ! -s data/secrets-key ]; then
    (umask 077 && python -c "import secrets; print(secrets.token_hex(32))" > data/secrets-key.new)
    mv data/secrets-key.new data/secrets-key
    echo "sepia: made a key to seal logins with, kept in the data volume. To use one of your own, set SEPIA_SECRETS_KEY before the first start."
  fi
  SEPIA_SECRETS_KEY="$(cat data/secrets-key)"
  export SEPIA_SECRETS_KEY
fi
if [ ! -d data/model ] && [ -n "$sample" ]; then
  rm -rf data/model.new
  if [ -d "samples/$sample/model" ]; then
    cp -r "samples/$sample/model" data/model.new
  elif [ -f "samples/$sample/ontology.yaml" ]; then
    # A sample whose model is at its top, such as AdventureWorks: only the model's own files.
    mkdir data/model.new
    cp "samples/$sample/ontology.yaml" "samples/$sample/bindings.yaml" data/model.new/
    if [ -d "samples/$sample/connectors" ]; then cp -r "samples/$sample/connectors" data/model.new/; fi
  else
    echo "There's no sample called $sample to start with. Set SEPIA_SAMPLE to unseen or maritime, or leave it unset for an empty workspace." >&2
    exit 1
  fi
  mv data/model.new data/model
  echo "$sample" > data/sample
fi
# The sample this install started with, if it started with one. An install keeps what it started with.
started_with="$(cat data/sample 2> /dev/null || true)"
if [ -n "$sample" ] && [ "$started_with" != "$sample" ]; then
  kept="an empty workspace"
  if [ -n "$started_with" ]; then kept="the $started_with sample"; fi
  echo "sepia: this install started with $kept, so it keeps it. Run \`docker compose down -v\` to start again with $sample."
fi
if [ -z "$started_with" ]; then
  # The engine says when it starts an empty workspace, only the first time, and prints the first admin's code.
  unset SEPIA_SAMPLE_ERP_DSN SEPIA_SAMPLE_LISTS_DSN
  serve
fi
# The sample's own systems, from the logins compose.yaml gives for them, unless a source's login is set already.
if [ -n "${SEPIA_SAMPLE_ERP_DSN:-}" ]; then export SEPIA_SOURCE_ERP_DSN="${SEPIA_SOURCE_ERP_DSN:-$SEPIA_SAMPLE_ERP_DSN dbname=$started_with}"; fi
if [ -n "${SEPIA_SAMPLE_LISTS_DSN:-}" ]; then export SEPIA_SOURCE_LISTS_DSN="${SEPIA_SOURCE_LISTS_DSN:-$SEPIA_SAMPLE_LISTS_DSN}"; fi
unset SEPIA_SAMPLE_ERP_DSN SEPIA_SAMPLE_LISTS_DSN
# A sample that sends email gets a mailbox of its own here, unless a mail server is set, so a reminder someone approves
# is sent and nothing leaves this machine.
if [ "${SEPIA_BACKGROUND:-}" != off ] && [ -z "${SEPIA_SOURCE_MAIL_DSN:-}" ] && [ -f data/model/connectors/mail.yaml ]; then
  python tests/fakes/mail.py --smtp 8798 --http 8799 --forever > /dev/null &
  export SEPIA_SOURCE_MAIL_DSN="smtp://sepia:mail-test-password@127.0.0.1:8798?security=none&from=billing%40$started_with.example"
  echo "sepia: what the sample emails goes to a mailbox in this container, and never leaves it."
fi
python deploy/sample.py source "$started_with"
if ! python deploy/sample.py synced; then
  echo "sepia: syncing the sample into the store, which can take a minute"
  # Only whether it worked goes to the log. What it said is kept in data/, and the manager in Build shows the run.
  if sepia-worker sync data/model --store "$SEPIA_STORE" > data/first-sync.json 2> data/first-sync.log; then
    echo "sepia: the sample is synced"
  else
    echo "sepia: the sample's first sync didn't finish. Sepia starts anyway, and Build shows what to fix."
  fi
fi
serve
