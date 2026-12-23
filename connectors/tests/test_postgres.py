"""The Postgres connector's probe, with nothing running: a database that doesn't take TLS, when the login asks for it,
is told apart in Sepia's own words, and nothing psycopg said reaches the probe's answer.

    cd connectors && py -3 -m unittest tests.test_postgres
"""

from __future__ import annotations

import unittest
from unittest import mock

import psycopg

from sepia_connectors.postgres import Postgres


class NoTls(unittest.TestCase):
    def test_a_database_without_tls_is_said_in_sepias_words(self):
        said = 'connection failed: connection to server at "10.0.0.4", port 5432 failed: server does not support SSL, but SSL was required'
        source = Postgres("postgresql://rosa:hunter2@10.0.0.4/ledger?sslmode=require")
        with mock.patch.object(psycopg, "connect", side_effect=psycopg.OperationalError(said)):
            probed = source.probe()
        self.assertFalse(probed["ok"])
        self.assertEqual(probed["step"], "tls")
        self.assertIn("doesn't take TLS", probed["error"])
        for secret in ("10.0.0.4", "rosa", "hunter2", "ledger"):
            self.assertNotIn(secret, str(probed))

    def test_anything_else_is_only_its_kind(self):
        source = Postgres("postgresql://rosa:hunter2@10.0.0.4/ledger?sslmode=require")
        with mock.patch.object(psycopg, "connect", side_effect=psycopg.OperationalError('password authentication failed for user "rosa"')):
            probed = source.probe()
        self.assertEqual(probed["error"], "OperationalError")


if __name__ == "__main__":
    unittest.main()
