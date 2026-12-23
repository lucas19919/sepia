#!/bin/sh
# Starts crm's two systems beside Sepia, then Sepia itself, as the master data showcase's compose.yaml runs it. The
# systems are the local servers in tests/fakes/apis.py, shaped like Salesforce and Stripe, on Sepia's own 127.0.0.1,
# since the connectors only go without TLS to this machine. They keep what they hold in data/, so a restart doesn't lose
# it. The first time, the showcase's story is seeded into them (seed.py's `story` step), before Sepia's first sync.
set -e
cd /sepia
mkdir -p data
python tests/fakes/apis.py --stripe-port 8795 --salesforce-port 8796 --state data/crm-systems.json --page 100 --forever > /dev/null &
until python -c "import socket; socket.create_connection(('127.0.0.1', 8796), 1)" 2> /dev/null; do sleep 1; done
if [ ! -f data/crm-seeded ]; then
  echo "sepia: seeding crm's sales and billing systems with the showcase's story"
  python samples/crm/seed.py story > /dev/null
  touch data/crm-seeded
fi
exec sh deploy/start.sh
