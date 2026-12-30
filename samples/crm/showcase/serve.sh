#!/bin/sh
# Starts the master data showcase's stand-ins for Salesforce and Stripe, then Sepia. They run on Sepia's own 127.0.0.1,
# since the connectors only go without TLS to this machine, and keep what they hold in data/.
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
