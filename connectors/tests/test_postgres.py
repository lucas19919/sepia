"""The Postgres connector, with nothing running.

    cd connectors && py -3 -m unittest tests.test_postgres
"""

from __future__ import annotations

import datetime
import tempfile
import unittest
from decimal import Decimal
from pathlib import Path
from unittest import mock

import psycopg
import pyarrow as pa
import pyarrow.parquet as pq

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


class Connecting(unittest.TestCase):
    def tries(self, words: str, used_password: bool) -> int:
        refused = psycopg.OperationalError(words, pgconn=mock.Mock(used_password=used_password))
        with mock.patch.object(psycopg, "connect", side_effect=refused) as connect, mock.patch("sepia_connectors.postgres.sleep"), self.assertRaises(psycopg.OperationalError):
            Postgres("host=/tmp")._connect()
        return connect.call_count

    def test_a_refused_password_is_never_tried_again_in_any_language(self):
        self.assertEqual(self.tries("FATAL:  Passwort-Authentifizierung für Benutzer »rosa« fehlgeschlagen", True), 1)
        self.assertEqual(self.tries("connection timeout expired", False), 3)


class Copying(unittest.TestCase):
    """What Postgres sends for a COPY as CSV, a row at a time, and the file it becomes."""

    def copied(self, lines: list[str], schema: pa.Schema) -> list[dict] | None:
        conn = mock.MagicMock()
        conn.__enter__.return_value = conn
        cursor = conn.cursor.return_value.__enter__.return_value
        cursor.copy.return_value.__enter__.return_value = [line.encode() for line in lines]
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(psycopg, "connect", return_value=conn):
            out = Path(folder) / "table.parquet"
            rows = Postgres("host=/tmp")._copied("SELECT 1", [], schema, out)
            if rows is None:
                return None
            held = pq.read_table(out)
        self.assertEqual(held.schema.names, schema.names)
        self.assertEqual(held.num_rows, rows)
        return held.to_pylist()

    def test_an_empty_text_isnt_a_missing_one_and_line_breaks_and_quotes_stay(self):
        lines = ['"",\n', ",\n", '"one\ntwo, ""three""",null\n', "漢字,NA\n"]
        rows = self.copied(lines, pa.schema([("a", pa.string()), ("b", pa.string())]))
        self.assertEqual(rows, [{"a": "", "b": None}, {"a": None, "b": None}, {"a": 'one\ntwo, "three"', "b": "null"}, {"a": "漢字", "b": "NA"}])

    def test_a_lone_column_keeps_its_missing_values(self):
        self.assertEqual(self.copied(["\n", '""\n', "x\n", "\n"], pa.schema([("a", pa.string())])), [{"a": None}, {"a": ""}, {"a": "x"}, {"a": None}])

    def test_each_type_comes_back_as_it_was(self):
        schema = pa.schema([("n", pa.int64()), ("d", pa.decimal128(38, 10)), ("f", pa.float64()), ("b", pa.bool_()), ("day", pa.date32()), ("at", pa.timestamp("us"))])
        rows = self.copied(["-7,12.5,0.1,t,2024-02-29,2024-02-29 23:59:59.123456\n", ",,,f,,2024-01-01 00:00:00\n"], schema)
        self.assertEqual(rows[0], {"n": -7, "d": Decimal("12.5"), "f": 0.1, "b": True, "day": datetime.date(2024, 2, 29), "at": datetime.datetime(2024, 2, 29, 23, 59, 59, 123456)})
        self.assertEqual(rows[1], {"n": None, "d": None, "f": None, "b": False, "day": None, "at": datetime.datetime(2024, 1, 1)})

    def test_a_value_that_doesnt_fit_leaves_the_table_to_be_read_row_by_row(self):
        self.assertIsNone(self.copied(["1.12345678901234\n"], pa.schema([("d", pa.decimal128(38, 10))])))
        self.assertIsNone(self.copied(["infinity\n"], pa.schema([("day", pa.date32())])))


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
