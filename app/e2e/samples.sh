#!/bin/sh
# Serves the samples for the browser tests: each is seeded, synced into a store of its own, given a person called
# `e2e` who is cleared for everything in its model and signs in with $E2E_PASSWORD, and served on a port of its own,
# unseen on 8791, maritime on 8792, adventureworks on 8793 and crm on 8795, so a server already running on 8787 isn't
# touched. It runs until stopped. E2E_PORT moves them all, keeping their order, so a second checkout can test at the same
# time: E2E_PORT=8801 serves unseen on 8801 and crm on 8805, and the tests then need E2E_UNSEEN and the rest. With
# E2E_PORT, each sample's store is named after it too, as sepia_e2e_8801_unseen, so starting one checkout's samples
# never drops another's. Without it, the stores are sepia_e2e_unseen and the rest, as before. SAMPLES serves only the
# samples it names, such as SAMPLES=unseen, for the tests of one: `npm run test:e2e -- --project=unseen`.
#
# The stores are on the test store (SEPIA_TEST_STORE, 127.0.0.1:55442 unless it's set), never the one with the dev data.
# Each sample is seeded and synced once into a template there, named after a hash of the sample, the connectors, the
# fakes and the worker, and each run copies it, so a run only seeds and syncs a sample when one of those has changed.
# An older template of the same sample is dropped when its new one is made.
#
# crm reads from local servers shaped like Salesforce and Stripe, `tests/fakes/apis.py`, seeded with its story's first
# two steps and its near matches, so it has customers merged from both systems and possible duplicates. Only the
# dossier's and the possible duplicates' checks run on it.
#
# AdventureWorks also has its suppliers: the fake supplier on 8794 takes what the outbox sends it and answers two
# minutes later, the outbox runs beside the server, and a sync every five minutes brings the answers in. Its agents run
# in the server, once one has a model. Its requests for a delivery date go by email to the same fake mail server as
# unseen's, from the purchasing desk's own address. It has the fake Slack on 8799 and, as unseen does, the
# fake model on 8800, as an endpoint no job uses, for the test of an agent asking a person and the answer coming back.
#
# unseen signs in to a stand-in for Google, `tests/fakes/accounts.py`, whose drive holds one folder of prices.
#
# unseen sends its payment reminders and digests to the fake mail server, `tests/fakes/mail.py`, on 8796 for SMTP,
# 8797 for what it took (GET /_sent) and for putting replies in its inbox (POST /_receive), and 8798 for IMAP, so no
# mail leaves this machine. Its outbox runs beside its server, and reads the replies back every half minute.
#
#     E2E_PASSWORD=... sh app/e2e/samples.sh        # in one terminal
#     E2E_PASSWORD=... npm run test:e2e             # in app/, in another
#
# `sh scripts/test.sh e2e unseen` does both for the samples it names, and stops the samples afterwards.
#
# It stops at once if a port it would serve on is taken, and says which process holds it.
#
# It needs the containers from deploy/ running, and the app built.
set -e
cd "$(dirname "$0")/../.."
: "${E2E_PASSWORD:?Set E2E_PASSWORD to the password the e2e person signs in with. It needs 12 characters or more.}"
PY="${SEPIA_PYTHON:-py -3}"
base="${E2E_PORT:-8791}"
# The fakes of Slack and the rest are on this machine, which channels only reach when the operator says so.
export SEPIA_ALLOW_LOCAL_SERVICES=1
# Logins given in Build's Connect are sealed with this key, made up for the tests.
export SEPIA_SECRETS_KEY="${SEPIA_SECRETS_KEY:-e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0e2e0}"
stores="sepia_e2e_${E2E_PORT:+${E2E_PORT}_}"
samples=" ${SAMPLES:-unseen maritime adventureworks crm} "
test_store="${SEPIA_TEST_STORE:-127.0.0.1:55442}"
test_container="${SEPIA_TEST_STORE_CONTAINER:-sepia-core-test-store-1}"
erp_container="${SEPIA_ERP_CONTAINER:-sepia-core-sample-erp-1}"
[ "${E2E_SKIP_BUILD:-}" = "1" ] || cargo build -p sepia-worker -p sepia-http
# Served from a copy, so cargo can build again while they run. A server or outbox left from an earlier run holds the
# old copy open, and then the samples would run old code, so those stop first, and a copy that fails stops the script.
# Only those running from this checkout's copies, so another checkout's servers and tests carry on.
if command -v powershell.exe > /dev/null 2>&1; then
  here="$(cd data && pwd -W 2>/dev/null || pwd)"
  powershell.exe -NoProfile -Command "\$bin = ('$here' -replace '/', '\\') + '\\e2e\\bin\\*'; Get-Process sepia-engine,sepia-worker -ErrorAction SilentlyContinue | Where-Object { \$_.Path -like \$bin } | Stop-Process -Force" > /dev/null 2>&1 || true
  sleep 1
else
  pkill -f data/e2e/bin/sepia- 2> /dev/null || true
fi
mkdir -p data/e2e/bin
# From wherever cargo built them, which CARGO_TARGET_DIR moves, as it does while a server runs from target/debug.
built="${CARGO_TARGET_DIR:-target}/debug"
for exe in "$built/sepia-engine" "$built/sepia-worker"; do
  for file in "$exe" "$exe.exe"; do
    if [ -f "$file" ]; then cp "$file" data/e2e/bin/; fi
  done
done
ENGINE=data/e2e/bin/sepia-engine
WORKER=data/e2e/bin/sepia-worker

wanted() {
  case "$samples" in *" $1 "*) return 0 ;; *) return 1 ;; esac
}

# Which of these ports something on this machine listens on, one a line, with the process that holds it.
taken_ports() {
  if command -v powershell.exe > /dev/null 2>&1; then
    powershell.exe -NoProfile -Command "Get-NetTCPConnection -State Listen -LocalPort $(echo "$*" | tr ' ' ',') -ErrorAction SilentlyContinue | Sort-Object LocalPort -Unique | ForEach-Object { \$p = Get-Process -Id \$_.OwningProcess -ErrorAction SilentlyContinue; \"  \$(\$_.LocalPort): \$(\$p.ProcessName) (process \$(\$_.OwningProcess))\" }" 2> /dev/null | tr -d '\r'
  else
    for p in "$@"; do
      held=$(ss -ltnpH "sport = :$p" 2> /dev/null | head -n 1)
      if [ -n "$held" ]; then echo "  $p: $(echo "$held" | sed -n 's/.*users:(("\([^"]*\)",pid=\([0-9]*\).*/\1 (process \2)/p')"; fi
    done
  fi
}

# Google's stand-in, which prints its ports first and runs while its stdin stays open.
google_start() {
  rm -f data/e2e/accounts.json
  (while true; do sleep 3600; done) | $PY tests/fakes/accounts.py > data/e2e/accounts.json &
  while [ ! -s data/e2e/accounts.json ]; do sleep 1; done
  google=$($PY -c "import json; print(json.load(open('data/e2e/accounts.json'))['gdrive'])")
}

# Every port the samples and their fakes listen on must be free, or the tests would sign in against whatever holds it.
# This checkout's own servers from an earlier run were stopped above.
ports=""
if wanted unseen; then ports="$ports $base"; fi
if wanted maritime; then ports="$ports $((base + 1))"; fi
if wanted adventureworks; then ports="$ports $((base + 2)) $((base + 3)) $((base + 8))"; fi
if wanted crm; then ports="$ports $((base + 4))"; fi
if wanted unseen || wanted adventureworks; then ports="$ports $((base + 5)) $((base + 6)) $((base + 7)) $((base + 9))"; fi
# shellcheck disable=SC2086
taken="$(taken_ports $ports)"
if [ -n "$taken" ]; then
  echo "Ports the samples need are taken, so their browser tests would sign in against something else:" >&2
  echo "$taken" >&2
  echo "Stop what holds them, or move the samples with E2E_PORT, such as E2E_PORT=9111." >&2
  exit 1
fi

# Runs SQL on the test store, or on the sample ERP, and prints what it returns.
on_test_store() {
  docker exec "$test_container" psql -U sepia -d postgres -qAtc "$1"
}
on_erp() {
  docker exec "$erp_container" psql -U erp -d postgres -qAtc "$1"
}

store_of() {
  echo "host=${test_store%:*} port=${test_store##*:} user=sepia password=sepia-dev dbname=$1"
}

# The sample's template. Everything its seed and sync read goes into the hash in its name: the sample, the connectors,
# the fakes and the worker.
template_of() {
  worker_file="$WORKER"
  if [ -f "$WORKER.exe" ]; then worker_file="$WORKER.exe"; fi
  hash=$( (find "samples/$1" connectors tests/fakes -type f ! -name '*.pyc' | sort | xargs sha256sum; sha256sum < "$worker_file") | sha256sum | cut -c 1-12)
  echo "${stores}tpl_$1_$hash"
}

template_there() {
  [ -n "$(on_test_store "SELECT 1 FROM pg_database WHERE datname = '$1'")" ]
}

# Starts building a template under a name of its own, so a run stopped while building leaves no template half made,
# and prints the store to sync into.
template_start() {
  on_test_store "DROP DATABASE IF EXISTS $1_new WITH (FORCE)" > /dev/null
  on_test_store "CREATE DATABASE $1_new" > /dev/null
  store_of "$1_new"
}

# Makes what was built the sample's template, which nothing connects to after, and drops the sample's older ones.
template_done() {
  on_test_store "ALTER DATABASE $1_new RENAME TO $1" > /dev/null
  on_test_store "ALTER DATABASE $1 ALLOW_CONNECTIONS false" > /dev/null
  for old in $(on_test_store "SELECT datname FROM pg_database WHERE starts_with(datname, '${stores}tpl_$2_') AND datname <> '$1'"); do
    on_test_store "DROP DATABASE IF EXISTS $old WITH (FORCE)" > /dev/null
  done
}

# The sample's store for this run: a fresh copy of its template.
copy_template() {
  on_test_store "DROP DATABASE IF EXISTS $2 WITH (FORCE)" > /dev/null
  on_test_store "CREATE DATABASE $2 TEMPLATE $1" > /dev/null
}

erp_has() {
  [ -n "$(on_erp "SELECT 1 FROM pg_database WHERE datname = '$1'")" ]
}

# Maritime reads its sanctions list from a folder, the list vendor's daily file, which its seed writes there. Unseen
# reads no such source. The folder is this checkout's own, so another checkout's samples never read it.
mkdir -p data/e2e
lists_folder="$(cd data/e2e && pwd -W 2>/dev/null || pwd)/maritime-lists"
export SEPIA_SOURCE_LISTS_DSN="$lists_folder"
# unseen's and AdventureWorks' mail server, a fake that keeps what it takes.
if wanted unseen || wanted adventureworks; then
  mkdir -p data/e2e
  rm -f data/e2e/mail.json
  (while true; do sleep 3600; done) | $PY tests/fakes/mail.py --smtp $((base + 5)) --http $((base + 6)) --imap $((base + 7)) > data/e2e/mail.json &
  while [ ! -s data/e2e/mail.json ]; do sleep 1; done
  export SEPIA_SOURCE_MAIL_DSN="smtp://sepia:mail-test-password@127.0.0.1:$((base + 5))?security=none&from=billing%40unseen.example&imap=$((base + 7))&imap_security=none"
  # The fake model, which drafts a proposal on unseen and is an agent's model on AdventureWorks. No job uses it until a
  # test gives it one.
  (while true; do sleep 3600; done) | $PY tests/fakes/model.py --port $((base + 9)) > /dev/null &
  # Email's mailbox, once a test installs it: the same fake, as the firm's hello@ address.
  export SEPIA_SOURCE_MAILBOX_DSN="smtp://sepia:mail-test-password@127.0.0.1:$((base + 5))?security=none&from=hello%40unseen.example&imap=$((base + 7))&imap_security=none"
fi
port=$base
for sample in unseen maritime; do
  if wanted $sample; then
    db="$stores$sample"
    store="$(store_of "$db")"
    template="$(template_of $sample)"
    seed_args=""
    if [ $sample = maritime ]; then seed_args="--lists-folder $lists_folder"; fi
    if ! template_there "$template"; then
      building="$(template_start "$template")"
      $PY "samples/$sample/seed.py" $seed_args > /dev/null
      SEPIA_SOURCE_ERP_DSN="host=127.0.0.1 port=55441 user=erp password=erp-dev dbname=$sample" \
        $WORKER sync "samples/$sample/model" --store "$building" --raw "data/e2e/raw/$sample" --python "$PY" > /dev/null
      template_done "$template" $sample
    elif ! erp_has $sample; then
      # The server reads the sample's source too, so it's seeded again if it's gone.
      $PY "samples/$sample/seed.py" $seed_args > /dev/null
    fi
    # And maritime's list, which only needs its file written, touching no database.
    if [ $sample = maritime ] && [ ! -f "$lists_folder/targets.simple.csv" ]; then
      $PY samples/maritime/seed.py --lists-only "$lists_folder" > /dev/null
    fi
    copy_template "$template" "$db"
    # Served from a fresh copy of the model, so a change a test publishes, such as installing an app, writes there and
    # never into the checkout's sample.
    served_model="data/e2e/model/$sample"
    rm -rf "$served_model"
    mkdir -p data/e2e/model
    cp -r "samples/$sample/model" "$served_model"
    # Cleared for everything the model has, read from the model itself.
    top=$($PY -c "import re,sys; t=open(sys.argv[1]).read(); print(re.search(r'^levels: \[(.*)\]', t, re.M).group(1).split(',')[-1].strip())" "samples/$sample/model/ontology.yaml")
    all=$($PY -c "import re,sys; t=open(sys.argv[1]).read(); m=re.search(r'^compartments: \[(.*)\]', t, re.M); print(','.join(c.strip() for c in m.group(1).split(',')) if m and m.group(1).strip() else '')" "samples/$sample/model/ontology.yaml")
    if [ -n "$all" ]; then compartments="--compartments $all"; else compartments=""; fi
    $ENGINE actor add "$served_model" e2e --kind person --level "$top" $compartments --store "$store" > /dev/null
    printf '%s' "$E2E_PASSWORD" | $ENGINE person password "$served_model" e2e --store "$store" > /dev/null
    if [ "$sample" = unseen ]; then
      $ENGINE mail setup "$served_model" --system mail --app-url "http://127.0.0.1:$port" --digest-hour 0 --store "$store" > /dev/null
      $WORKER outbox "$served_model" --store "$store" --python "$PY" > /dev/null &
    fi
    # Google's app is set for unseen alone, so elsewhere its tiles still take a pasted token.
    unset SEPIA_KEY_GOOGLE_CLIENT_ID SEPIA_KEY_GOOGLE_CLIENT_SECRET SEPIA_GOOGLE_LOGIN_URL
    if [ "$sample" = unseen ]; then
      google_start
      # At localhost, which a browser takes for another site than 127.0.0.1, as Google is.
      export SEPIA_KEY_GOOGLE_CLIENT_ID=gd-client SEPIA_KEY_GOOGLE_CLIENT_SECRET=gd-client-secret SEPIA_GOOGLE_LOGIN_URL="http://localhost:$google"
    fi
    # Each sample's SQL server for BI tools on its own port, a thousand past its web server's, so they don't meet on 5433.
    SEPIA_STORE="$store" SEPIA_SOURCE_ERP_DSN="host=127.0.0.1 port=55441 user=erp password=erp-dev dbname=$sample" $ENGINE http "$served_model" --port "$port" --sql-port $((port + 1000)) &
    echo "$sample on http://127.0.0.1:$port"
  fi
  port=$((port + 1))
done

unset SEPIA_KEY_GOOGLE_CLIENT_ID SEPIA_KEY_GOOGLE_CLIENT_SECRET SEPIA_GOOGLE_LOGIN_URL

# AdventureWorks, restored into a database of its own on the sample ERP, so the one the worker's tests copy isn't
# touched. With E2E_PORT it's named after it, as the stores are, so two checkouts' browser tests can run at once.
sample=adventureworks
if wanted $sample; then
  model="samples/$sample"
  erp_db="adventureworks_e2e${E2E_PORT:+_${E2E_PORT}}"
  db="$stores$sample"
  store="$(store_of "$db")"
  template="$(template_of $sample)"
  rm -f data/e2e/supplier.json
  $PY tests/fakes/supplier.py --port $((base + 3)) --state data/e2e/supplier.json --answer-after 120 --forever > /dev/null &
  export SEPIA_SOURCE_ERP_DSN="host=127.0.0.1 port=55441 user=erp password=erp-dev dbname=$erp_db"
  export SEPIA_SOURCE_SUPPLIER_COMMS_DSN="http://127.0.0.1:$((base + 3))?key=supplier-test-key"
  export SEPIA_SOURCE_MAIL_DSN="smtp://sepia:mail-test-password@127.0.0.1:$((base + 5))?security=none&from=purchasing%40adventure-works.example&imap=$((base + 7))&imap_security=none"
  sleep 1
  if ! template_there "$template"; then
    building="$(template_start "$template")"
    sh "$model/seed.sh" "$erp_db" > /dev/null
    $WORKER sync "$model" --store "$building" --raw "data/e2e/raw/$sample" --python "$PY" > /dev/null
    template_done "$template" $sample
  elif ! erp_has "$erp_db"; then
    sh "$model/seed.sh" "$erp_db" > /dev/null
  fi
  copy_template "$template" "$db"
  $ENGINE actor add "$model" e2e --kind person --level restricted --compartments procurement,finance --store "$store" > /dev/null
  printf '%s' "$E2E_PASSWORD" | $ENGINE person password "$model" e2e --store "$store" > /dev/null
  # Pings' test asks a person from an agent and answers on Slack, so AdventureWorks has the fake Slack on base+8, and
  # the fake model on base+9 as an endpoint no job uses, until that test's own agent is made with it.
  (while true; do sleep 3600; done) | $PY tests/fakes/slack.py --port $((base + 8)) > /dev/null &
  export SEPIA_KEY_SLACK_E2E_BOT_TOKEN=xoxb-fake-token SEPIA_KEY_SLACK_E2E_SIGNING_SECRET=e2e-slack-signing-secret
  $ENGINE ai add "$model" e2e_fake --url "http://127.0.0.1:$((base + 9))/v1" --model fake-model --runs inside --highest-level confidential --compartments procurement,finance --store "$store" > /dev/null
  $WORKER outbox "$model" --store "$store" --python "$PY" > /dev/null &
  (while sleep 300; do $WORKER sync "$model" --store "$store" --raw "data/e2e/raw/$sample" --python "$PY" > /dev/null; done) &
  SEPIA_STORE="$store" $ENGINE http "$model" --port $((base + 2)) --sql-port $((base + 1002)) --agents &
  echo "$sample on http://127.0.0.1:$((base + 2)), its supplier on http://127.0.0.1:$((base + 3))"
fi

# crm, from the fake sales and billing systems. They run while their stdin stays open, and print their ports first.
# They hold their records only while they run, so they're seeded every time, and synced only into a new template.
sample=crm
if wanted $sample; then
  model="samples/$sample"
  db="$stores$sample"
  store="$(store_of "$db")"
  template="$(template_of $sample)"
  mkdir -p data/e2e
  rm -f data/e2e/apis.json
  (while true; do sleep 3600; done) | $PY tests/fakes/apis.py > data/e2e/apis.json &
  while [ ! -s data/e2e/apis.json ]; do sleep 1; done
  ports=$(head -n 1 data/e2e/apis.json)
  stripe=$($PY -c "import json,sys; print(json.loads(sys.argv[1])['stripe'])" "$ports")
  salesforce=$($PY -c "import json,sys; print(json.loads(sys.argv[1])['salesforce'])" "$ports")
  export SEPIA_SOURCE_BILLING_DSN="http://127.0.0.1:$stripe?key=sk_test_fake"
  export SEPIA_SOURCE_CRM_DSN="http://127.0.0.1:$salesforce?client_id=fake-client&client_secret=fake-secret"
  if template_there "$template"; then
    for step in first second near; do
      $PY "$model/seed.py" "$step" > /dev/null
    done
  else
    building="$(template_start "$template")"
    for step in first second near; do
      $PY "$model/seed.py" "$step" > /dev/null
      $WORKER sync "$model" --store "$building" --raw "data/e2e/raw/$sample" --python "$PY" > /dev/null
    done
    template_done "$template" $sample
  fi
  copy_template "$template" "$db"
  $ENGINE actor add "$model" e2e --kind person --level restricted --compartments sales,finance --store "$store" > /dev/null
  printf '%s' "$E2E_PASSWORD" | $ENGINE person password "$model" e2e --store "$store" > /dev/null
  SEPIA_STORE="$store" $ENGINE http "$model" --port $((base + 4)) --sql-port $((base + 1004)) &
  echo "$sample on http://127.0.0.1:$((base + 4))"
fi
wait
