#!/bin/sh
# Sepia's tests, in the tiers every PR uses. While building, run only what changed; before opening the PR, run
# `full` once.
#
#     sh scripts/test.sh quick guard::              # one suite: the guard tests, which serve the engine (sepia-http)
#     sh scripts/test.sh quick guard::a_viewer sync::  # a test, and a worker suite; each suite is its file's name
#     sh scripts/test.sh quick confidential         # any test whose name has this in it, in every test binary
#     sh scripts/test.sh e2e unseen                 # the browser tests on one sample
#     sh scripts/test.sh full                       # what the branch's changes need, before the PR is opened
#     sh scripts/test.sh full --all                 # everything, whatever changed
#     sh scripts/test.sh full --dry-run             # says what `full` would run, and runs nothing
#
# `full` runs what the branch's changes since staging touch. Only docs or design: nothing. Only some test suites: those
# suites. Anything else, such as `app/`, `crates/`, `connectors/`, `samples/`, `tests/fakes/` or a script: everything,
# which is the whole workspace's tests, the app's unit tests and build, and then the browser tests on all four samples.
# It says what it skipped and why. A suite that fails doesn't stop the rest: every test binary, the app's tests and the
# browser tests all run, and every failure is listed at the end. It takes a lock for the whole PC, so only one full run
# goes at a time, and a second one waits its turn.
#
# The browser tests run two samples at a time, each in a Playwright of its own, when the PC has more than 12 GB free as
# they start, and one at a time otherwise. Samples share nothing, so the two can't get in each other's way. E2E_AT_ONCE
# sets how many.
#
# The tests need the containers from deploy/: `docker compose -p sepia-core up -d store sample-erp test-store`.
# E2E_PORT moves the browser tests' samples off 8791, and E2E_PASSWORD is the password their person signs in with,
# made up for the run when it isn't set.
set -e
cd "$(dirname "$0")/.."
here="$(pwd)"
: "${SEPIA_PYTHON:=py -3}"
export SEPIA_PYTHON

# The engine's, the server's and the worker's suites, from their files.
suite_crate() {
  for crate in engine http worker; do
    if [ -f "crates/$crate/tests/$1.rs" ]; then
      echo "$crate"
      return
    fi
  done
}

quick() {
  if [ $# -eq 0 ]; then
    echo "Name what to run, such as \`sh scripts/test.sh quick guard::\`." >&2
    exit 2
  fi
  engine=""
  http=""
  worker=""
  other=""
  for filter in "$@"; do
    case "$(suite_crate "${filter%%::*}")" in
      engine) engine="$engine $filter" ;;
      http) http="$http $filter" ;;
      worker) worker="$worker $filter" ;;
      *) other="$other $filter" ;;
    esac
  done
  # shellcheck disable=SC2086
  if [ -n "$engine" ]; then cargo test -p sepia-engine --test all -- $engine; fi
  # shellcheck disable=SC2086
  if [ -n "$http" ]; then cargo test -p sepia-http --test all -- $http; fi
  # shellcheck disable=SC2086
  if [ -n "$worker" ]; then cargo test -p sepia-worker --test all -- $worker; fi
  # shellcheck disable=SC2086
  if [ -n "$other" ]; then cargo test -p sepia-engine -p sepia-http -p sepia-worker -- $other; fi
}

# Serves the samples named, runs the browser tests on them, and stops the samples again.
# Extra Playwright arguments may follow `--`, e.g. `sh scripts/test.sh e2e unseen -- decisions.e2e.ts`.
e2e() {
  samples=""
  extra=""
  after=""
  for arg in "$@"; do
    if [ "$arg" = "--" ]; then
      after=1
      continue
    fi
    if [ -n "$after" ]; then extra="$extra $arg"
    else samples="$samples $arg"; fi
  done
  samples="${samples:-unseen maritime adventureworks crm}"
  base="${E2E_PORT:-8791}"
  if [ -z "$E2E_PASSWORD" ]; then
    E2E_PASSWORD="$($SEPIA_PYTHON -c "import secrets; print(secrets.token_urlsafe(18))")"
  fi
  export E2E_PASSWORD
  (cd app && npm run build > /dev/null) || { echo "The app didn't build, so the browser tests can't run." >&2; return 1; }
  mkdir -p data/e2e
  SAMPLES="$samples" sh app/e2e/samples.sh > data/e2e/samples.log 2>&1 &
  served=$!
  trap 'stop_samples' EXIT INT TERM
  ports=""
  projects=""
  for sample in $samples; do
    case "$sample" in
      unseen) port=$base; export E2E_UNSEEN="http://127.0.0.1:$port" ;;
      maritime) port=$((base + 1)); export E2E_MARITIME="http://127.0.0.1:$port" ;;
      adventureworks) port=$((base + 2)); export E2E_ADVENTUREWORKS="http://127.0.0.1:$port" ;;
      crm) port=$((base + 4)); export E2E_CRM="http://127.0.0.1:$port" ;;
      *) echo "There's no sample called $sample. They're unseen, maritime, adventureworks and crm." >&2; exit 2 ;;
    esac
    ports="$ports $port"
    projects="$projects --project=$sample"
  done
  for port in $ports; do
    waited=0
    until curl -s -o /dev/null "http://127.0.0.1:$port/"; do
      if ! kill -0 "$served" 2> /dev/null; then
        echo "The samples stopped before they were served. What they said is in data/e2e/samples.log:" >&2
        tail -n 20 data/e2e/samples.log >&2
        return 1
      fi
      waited=$((waited + 2))
      if [ "$waited" -gt 1800 ]; then
        echo "The sample on port $port wasn't served after half an hour. What the samples said is in data/e2e/samples.log." >&2
        return 1
      fi
      sleep 2
    done
  done
  at_once="${E2E_AT_ONCE:-$(free_gb_over 12 && echo 2 || echo 1)}"
  if [ "$at_once" -lt 2 ] || [ "$(echo $samples | wc -w)" -lt 2 ]; then
    # shellcheck disable=SC2086
    (cd app && npx playwright test $projects $extra)
    return
  fi
  # Each group of samples runs in a Playwright of its own, with its own results and report.
  echo "Running the browser tests on $at_once samples at a time."
  pids=""
  group=0
  while [ "$group" -lt "$at_once" ]; do
    mine=""
    i=0
    for sample in $samples; do
      if [ $((i % at_once)) -eq "$group" ]; then mine="$mine --project=$sample"; fi
      i=$((i + 1))
    done
    # shellcheck disable=SC2086
    (cd app && PLAYWRIGHT_HTML_OUTPUT_DIR="playwright-report/group-$group" npx playwright test $mine $extra --output="test-results/group-$group" > "../data/e2e/playwright-$group.log" 2>&1) &
    pids="$pids $!"
    group=$((group + 1))
  done
  failed=""
  group=0
  for pid in $pids; do
    if ! wait "$pid"; then failed=1; fi
    tail -n 40 "data/e2e/playwright-$group.log"
    group=$((group + 1))
  done
  echo "Each group's whole output is in data/e2e/playwright-<group>.log, and its report in app/playwright-report/group-<group>."
  if [ -n "$failed" ]; then return 1; fi
}

# Whether the PC has more than this many GB of memory free.
free_gb_over() {
  if command -v powershell.exe > /dev/null 2>&1; then
    free=$(powershell.exe -NoProfile -Command "[int]((Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1MB)" 2> /dev/null | tr -d '\r')
  else
    free=$(awk '/MemAvailable/ { print int($2 / 1048576) }' /proc/meminfo 2> /dev/null)
  fi
  [ -n "$free" ] && [ "$free" -gt "$1" ]
}

stop_samples() {
  if [ -n "$served" ]; then
    # The servers are the script's children, so stopping its whole tree stops them, and nothing else.
    if [ -r "/proc/$served/winpid" ]; then
      taskkill //T //F //PID "$(cat "/proc/$served/winpid")" > /dev/null 2>&1 || true
    else
      pkill -P "$served" 2> /dev/null || true
      kill "$served" 2> /dev/null || true
    fi
    served=""
    # The samples' stores are copies of their templates, made again by the next run, so none is kept.
    for sample in $samples; do
      docker exec "${SEPIA_TEST_STORE_CONTAINER:-sepia-core-test-store-1}" psql -U sepia -d postgres -qc \
        "DROP DATABASE IF EXISTS sepia_e2e_${E2E_PORT:+${E2E_PORT}_}$sample WITH (FORCE)" > /dev/null 2>&1 || true
    done
  fi
  free_lock
}

# One full run at a time on this PC. The lock is a folder, made in one step, holding the process that made it, so a
# lock whose process is gone is taken over. It's kept in the git folder every worktree of this checkout shares.
lock="${SEPIA_TEST_LOCK:-$(git rev-parse --path-format=absolute --git-common-dir)/sepia-test-full.lock}"
locked=""
take_lock() {
  mkdir -p "$(dirname "$lock")"
  said=""
  until mkdir "$lock" 2> /dev/null; do
    holder="$(cat "$lock/pid" 2> /dev/null || true)"
    if [ -n "$holder" ] && ! kill -0 "$holder" 2> /dev/null; then
      echo "The last full run (process $holder) stopped without letting go of the lock, so this one takes it."
      rm -rf "$lock"
      continue
    fi
    if [ -z "$holder" ] && [ -n "$(find "$lock" -maxdepth 0 -mmin +1 2> /dev/null)" ]; then
      # A lock that's held by nobody a minute after it was made was left by a run that stopped while taking it.
      rm -rf "$lock"
      continue
    fi
    if [ -z "$said" ]; then
      echo "Another full run is going ($(cat "$lock/where" 2> /dev/null || echo "somewhere")). This one waits its turn."
      said=1
    fi
    sleep 10
  done
  echo $$ > "$lock/pid"
  echo "$here" > "$lock/where"
  locked=1
}

free_lock() {
  if [ -n "$locked" ]; then
    rm -rf "$lock"
    locked=""
  fi
}

# What the branch changed since it left staging, committed or not: one path a line. Without a staging branch, since main.
changed_files() {
  base=$(git merge-base HEAD origin/staging 2> /dev/null || git merge-base HEAD origin/main 2> /dev/null || git merge-base HEAD main)
  { git diff --name-only "$base"; git ls-files --others --exclude-standard; } | sort -u
}

full() {
  all=""
  dry=""
  for flag in "$@"; do
    case "$flag" in
      --all) all=1 ;;
      --dry-run) dry=1 ;;
      *) echo "full takes --all and --dry-run, not $flag." >&2; exit 2 ;;
    esac
  done
  if [ -z "$dry" ]; then
    take_lock
    trap 'free_lock' EXIT INT TERM
  fi
  started=$(date +%s)
  if [ -n "$all" ]; then
    everything="because of --all"
  else
    everything=""
    suites=""
    run_app=""
    run_rust=""
    changed=$(changed_files)
    for path in $changed; do
      case "$path" in
        *.md | docs/*) ;;
        crates/engine/tests/all.rs | crates/http/tests/all.rs | crates/worker/tests/all.rs) run_rust=1 ;;
        crates/engine/tests/*.rs | crates/http/tests/*.rs | crates/worker/tests/*.rs)
          suite=$(basename "$path" .rs)
          if [ -f "$path" ]; then suites="$suites $suite::"; fi ;;
        app/*) run_app=1 ;;
        crates/*) run_rust=1 ;;
        *) everything="because $path changed" ;;
      esac
      if [ -n "$everything" ]; then break; fi
    done
    if [ -n "$run_app" ] && [ -n "$run_rust" ]; then
      everything="because both app/ and crates/ changed"
    fi
  fi
  if [ -n "$dry" ]; then
    if [ -n "$everything" ]; then echo "full would run everything, $everything."
    elif [ -n "$run_app" ]; then echo "full would run app unit tests, build, and e2e unseen (only app/ changed)."
    elif [ -n "$run_rust" ]; then echo "full would run cargo test --workspace (only crates/ changed)."
    elif [ -n "$suites" ]; then echo "full would run only these suites:$suites."
    else echo "full would run nothing: only docs and design changed, or nothing did."; fi
    return
  fi
  if [ -n "$everything" ]; then
    echo "Running everything, $everything. A failure doesn't stop the run: each is listed at the end."
    failures=""
    mkdir -p data
    # cargo goes on to every test binary however one fares, and each binary runs all its tests.
    { status=0; cargo test --workspace --no-fail-fast 2>&1 || status=$?; echo "$status" > data/test-full-cargo.status; } | tee data/test-full-cargo.log
    if [ "$(cat data/test-full-cargo.status)" != 0 ]; then
      tests=$(sed -n 's/^test \(.*\) \.\.\. FAILED\r*$/\1/p' data/test-full-cargo.log | sort -u)
      if [ -n "$tests" ]; then
        for t in $tests; do failures="$failures
- cargo: $t"; done
      else
        failures="$failures
- cargo, though no test said it failed, so something may not have built: see data/test-full-cargo.log"
      fi
    fi
    if ! (cd app && npm test); then failures="$failures
- the app's unit tests: see their output above"; fi
    echo "cargo and the app's tests took $(( $(date +%s) - started ))s. Now the browser tests on all four samples."
    if ! e2e unseen maritime adventureworks crm; then failures="$failures
- the browser tests: see data/e2e/ and app/playwright-report/"; fi
    if [ -n "$failures" ]; then
      echo "The full run took $(( $(date +%s) - started ))s, and these failed:$failures"
      return 1
    fi
  elif [ -n "$run_app" ]; then
    echo "Only app/ changed: running hygiene, app unit tests, build, and e2e unseen."
    (cd app && npm run hygiene && npm test)
    e2e unseen
  elif [ -n "$run_rust" ]; then
    echo "Only crates/ changed: running cargo test --workspace (skipping browser tests)."
    cargo test --workspace --no-fail-fast
  elif [ -n "$suites" ]; then
    echo "Only test suites changed, so this runs those:$suites. It skips the rest of cargo's tests, the app's and the"
    echo "browser tests, since nothing they run changed. \`full --all\` runs everything."
    # shellcheck disable=SC2086
    quick $suites
  elif [ -n "$changed" ]; then
    echo "Only docs and design changed since staging, so there's nothing to test. \`full --all\` runs everything anyway."
  else
    echo "Nothing changed since staging, so there's nothing to test. \`full --all\` runs everything anyway."
  fi
  echo "The full run took $(( $(date +%s) - started ))s."
}

command="$1"
[ $# -gt 0 ] && shift
case "$command" in
  quick) quick "$@" ;;
  e2e) e2e "$@" ;;
  full) full "$@" ;;
  *) echo "Say which tests: quick <filter>..., e2e [sample]... or full. The top of scripts/test.sh says more." >&2; exit 2 ;;
esac
