"""The Postgres connector's probe, with nothing running: a database that doesn't take TLS, when the login asks for it,
is told apart in Sepia's own words, and nothing psycopg said reaches the probe's answer.

    cd connectors && py -3 -m unittest tests.test_postgres
"""

from __future__ import annotations

import unittest
from decimal import Decimal
from unittest import mock

import psycopg
import pyarrow as pa

from sepia_connectors.__main__ import _without_login
from sepia_connectors.postgres import Postgres, PostgresError


class WhatAFailedReadSays(unittest.TestCase):
    LOGIN = "postgresql://rosa:hunter2@10.0.0.4/ledger"

    def test_a_value_from_a_table_is_never_said(self):
        for kind, words in (
            (psycopg.errors.InvalidTextRepresentation, 'invalid input syntax for type integer: "Kessler owes 4200"'),
            (psycopg.errors.DatetimeFieldOverflow, 'date/time field value out of range: "Kessler owes 4200"'),
            (psycopg.DataError, "can't load Kessler owes 4200"),
            (ValueError, "Kessler owes 4200"),
        ):
            with self.subTest(kind=kind.__name__):
                self.assertEqual(_without_login(kind(words), self.LOGIN), kind.__name__)

    def test_what_the_connection_or_a_name_got_wrong_still_is_without_the_login(self):
        said = _without_login(psycopg.errors.UndefinedTable('relation "sales.orders" does not exist'), self.LOGIN)
        self.assertIn('"sales.orders" does not exist', said)
        said = _without_login(psycopg.OperationalError('connection to server at "10.0.0.4" failed: password authentication failed for user "rosa"'), self.LOGIN)
        self.assertIn("password authentication failed", said)
        for part in ("10.0.0.4", "rosa", "hunter2"):
            self.assertNotIn(part, said)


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


class Numbers(unittest.TestCase):
    def test_a_number_with_more_decimals_than_parquet_holds_is_read_to_ten_and_one_that_isnt_a_number_as_nothing(self):
        source = Postgres("postgresql://rosa:hunter2@10.0.0.4/ledger")
        field = pa.field("average", pa.decimal128(38, 10))
        read = source._array([Decimal("1") / Decimal("7"), None, Decimal("NaN"), Decimal("12.5")], field).to_pylist()
        self.assertEqual(read, [Decimal("0.1428571429"), None, None, Decimal("12.5")])
        with self.assertRaises(PostgresError) as caught:
            source._array([Decimal("1E+30")], field)
        self.assertIn("the column average holds a number with more than 28 digits", str(caught.exception))
        self.assertNotIn("1E+30", str(caught.exception))


if __name__ == "__main__":
    unittest.main()
