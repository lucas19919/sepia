"""The MySQL and SQL Server connectors, against real servers: the test-only containers in
deploy/docker-compose.yml, `docker compose -p sepia-core --profile connectors up -d test-mysql test-mssql`. A test that
needs one skips when it isn't running. The rest need nothing.

Each reads only what its database's catalog lists, quotes every name, and passes every value as a parameter, so a table
named to carry SQL is read as a table and nothing else runs. A read by what changed takes `updated_at` or a growing key.
A login never goes to a cloud's metadata service, and goes to this machine only when local services are allowed. Its
connection is always encrypted, and verified for its host, which a container's own certificate fails. No error holds
the password.

    cd connectors && py -3 -m unittest tests.test_databases
"""

from __future__ import annotations

import json
import os
import socket
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from sepia_connectors import databases
from sepia_connectors.base import CursorExpired
from sepia_connectors.databases import DatabaseError, Login, read_login

CONNECTORS = Path(__file__).resolve().parents[1]
# The containers' made-up passwords, as deploy/docker-compose.yml sets them.
MYSQL_ROOT = ("root", "mysql-test-only", 55443)
MSSQL_SA = ("sa", "Mssql-test-only-1", 55444)
# What the tests' own reading login is called, with a password made up here. It may only read.
READER, READER_PASSWORD = "sepia_reader", "Reader-pw;}{-hunter2"
# A table whose name tries to end the query and drop another.
NASTY = "orders`]; DROP TABLE keep; --"


def _rows(out: Path) -> list[dict]:
    import pyarrow.parquet as pq

    return pq.read_table(out).to_pylist()


def _listening(port: int) -> bool:
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=1):
            return True
    except OSError:
        return False


def _q(text: str) -> str:
    from urllib.parse import quote

    return quote(text, safe="")


class Logins(unittest.TestCase):
    """What a login may say, and where it may go. Nothing here connects."""

    def test_a_metadata_service_or_an_address_no_database_has_is_refused_without_the_password(self):
        for scheme in ("mysql", "mssql"):
            for host in ("169.254.169.254", "metadata.google.internal", "metadata", "[fe80::1]", "0.0.0.0", "100.100.100.200", "[::ffff:169.254.169.254]", "224.0.0.1"):
                with self.subTest(scheme=scheme, host=host), mock.patch.dict(os.environ, {"SEPIA_ALLOW_LOCAL_SERVICES": "1"}):
                    with self.assertRaises(DatabaseError) as caught:
                        read_login(f"{scheme}://reader:hunter2-secret@{host}/shop", scheme, 3306, "database")
                    self.assertIn("metadata service", str(caught.exception))
                    self.assertNotIn("hunter2", str(caught.exception))

    def test_a_name_that_resolves_to_a_metadata_service_is_refused(self):
        found = [(socket.AF_INET, socket.SOCK_STREAM, 6, "", ("169.254.169.254", 3306))]
        with mock.patch.object(databases.socket, "getaddrinfo", return_value=found):
            with self.assertRaises(DatabaseError):
                read_login("mysql://reader:hunter2@db.rebound.example/shop", "mysql", 3306, "database")

    def test_this_machine_needs_local_services_allowed_and_a_private_network_is_fine(self):
        with mock.patch.dict(os.environ, {"SEPIA_ALLOW_LOCAL_SERVICES": ""}):
            with self.assertRaises(DatabaseError) as caught:
                read_login("mysql://reader:hunter2@127.0.0.1:55443/shop", "mysql", 3306, "MySQL database")
            self.assertIn("SEPIA_ALLOW_LOCAL_SERVICES", str(caught.exception))
            login = read_login("mssql://reader:p%40ss%2Fw%3Ard@10.0.0.4/erp", "mssql", 1433, "database")
        self.assertEqual((login.host, login.port, login.user, login.password, login.database), ("10.0.0.4", 1433, "reader", "p@ss/w:rd", "erp"))

    def test_a_login_that_isnt_one_is_refused_unrepeated(self):
        for dsn in ("postgresql://a:hunter2@db/x", "mysql://a:hunter2@db/x?ssl=false", "mysql://a:hunter2@db/", "mysql://:hunter2@db/x", "mysql://a:hunter2@db:port/x", "mysql://a:hunter2@db/x/y"):
            with self.subTest(dsn=dsn):
                with self.assertRaises(DatabaseError) as caught:
                    read_login(dsn, "mysql", 3306, "database")
                self.assertNotIn("hunter2", str(caught.exception))

    def test_sql_server_is_encrypted_and_verified_and_a_password_cant_add_a_setting(self):
        from sepia_connectors.mssql import MSSQL

        with mock.patch.dict(os.environ, {"SEPIA_ALLOW_LOCAL_SERVICES": "1"}):
            remote = MSSQL(f"mssql://reader:{_q('x};TrustServerCertificate=yes;{')}@db.firm.example/erp")
            local = MSSQL("mssql://reader:pw@127.0.0.1:55444/erp")
        text = remote.connection_string("ODBC Driver 18 for SQL Server")
        self.assertIn("Encrypt=yes", text)
        self.assertIn("TrustServerCertificate=no", text)
        self.assertIn("PWD={x}};TrustServerCertificate=yes;{}", text)
        self.assertEqual(text.count("TrustServerCertificate=no"), 1)
        self.assertIn("TrustServerCertificate=yes", local.connection_string("ODBC Driver 18 for SQL Server").replace("PWD={pw}", ""))

    def test_mysql_verifies_a_certificate_for_its_host_unless_its_on_this_machine(self):
        import ssl

        from sepia_connectors.mysql import MySQL

        with mock.patch.dict(os.environ, {"SEPIA_ALLOW_LOCAL_SERVICES": "1"}):
            remote = MySQL("mysql://reader:pw@db.firm.example/shop")._tls()
            local = MySQL("mysql://reader:pw@127.0.0.1:55443/shop")._tls()
        self.assertEqual((remote.verify_mode, remote.check_hostname), (ssl.CERT_REQUIRED, True))
        self.assertEqual(local.verify_mode, ssl.CERT_NONE)


class Database:
    """One test database on a container, made and dropped by its administrator, with tables, a growing key, a time set
    on every change, a link, a table named to carry SQL, and a login that may only read."""

    def __init__(self, kind: str):
        self.kind = kind
        self.name = f"sepia_t{os.getpid()}"

    def admin(self):
        if self.kind == "mysql":
            import pymysql

            user, password, port = MYSQL_ROOT
            return pymysql.connect(host="127.0.0.1", port=port, user=user, password=password, ssl={"check_hostname": False}, autocommit=True)
        import pyodbc

        from sepia_connectors.mssql import driver

        user, password, port = MSSQL_SA
        return pyodbc.connect(f"DRIVER={{{driver()}}};SERVER=tcp:127.0.0.1,{port};UID={user};PWD={password};Encrypt=yes;TrustServerCertificate=yes", autocommit=True)

    def run(self, *statements):
        conn = self.admin()
        try:
            cursor = conn.cursor()
            for statement in statements:
                cursor.execute(statement)
        finally:
            conn.close()

    def make(self):
        n = self.name
        if self.kind == "mysql":
            nasty = "`" + NASTY.replace("`", "``") + "`"
            self.run(
                f"DROP DATABASE IF EXISTS {n}", f"CREATE DATABASE {n}",
                f"CREATE TABLE {n}.clients (id INT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(80) NOT NULL, since DATE)",
                f"CREATE TABLE {n}.orders (id INT AUTO_INCREMENT PRIMARY KEY, client_id INT, total DECIMAL(12,2), note TEXT, "
                f"updated_at DATETIME(6) NULL, photo BLOB, FOREIGN KEY (client_id) REFERENCES {n}.clients(id))",
                f"CREATE TABLE {n}.keep (id INT PRIMARY KEY)",
                f"CREATE TABLE {n}.{nasty} (id INT PRIMARY KEY, `we%s ird` VARCHAR(10))",
                f"INSERT INTO {n}.clients (name, since) VALUES ('Kessler Bau', '2025-05-01'), ('Vogt Design', NULL)",
                f"INSERT INTO {n}.orders (client_id, total, note, updated_at) VALUES (1, 1200.50, 'roof', '2026-01-01 10:00:00.250000'), "
                f"(2, 80, 'ä ö 中', '2026-01-02 10:00:00'), (1, 5, 'not stamped yet', NULL)",
                f"INSERT INTO {n}.keep VALUES (1)", f"INSERT INTO {n}.{nasty} VALUES (7, 'x')",
                f"DROP USER IF EXISTS '{READER}'@'%'", f"CREATE USER '{READER}'@'%' IDENTIFIED BY '{READER_PASSWORD}'",
                f"GRANT SELECT ON {n}.* TO '{READER}'@'%'",
            )
            return
        nasty = "[" + NASTY.replace("]", "]]") + "]"
        self.run(
            f"IF DB_ID('{n}') IS NOT NULL BEGIN ALTER DATABASE {n} SET SINGLE_USER WITH ROLLBACK IMMEDIATE; DROP DATABASE {n} END",
            f"CREATE DATABASE {n}",
            f"USE {n}; CREATE TABLE dbo.clients (id INT IDENTITY PRIMARY KEY, name NVARCHAR(80) NOT NULL, since DATE)",
            f"USE {n}; CREATE TABLE dbo.orders (id INT IDENTITY PRIMARY KEY, client_id INT REFERENCES dbo.clients(id), total DECIMAL(12,2), "
            f"note NVARCHAR(MAX), updated_at DATETIME2 NULL, placed DATETIMEOFFSET NULL, paid BIT, photo VARBINARY(MAX), version ROWVERSION)",
            f"USE {n}; CREATE TABLE dbo.keep (id INT PRIMARY KEY)",
            f"USE {n}; EXEC('CREATE SCHEMA sales')",
            f"USE {n}; CREATE TABLE sales.{nasty} (id INT PRIMARY KEY, [we%s ird] NVARCHAR(10))",
            f"USE {n}; INSERT INTO dbo.clients (name, since) VALUES (N'Kessler Bau', '2025-05-01'), (N'Vogt Design', NULL)",
            f"USE {n}; INSERT INTO dbo.orders (client_id, total, note, updated_at, placed, paid) VALUES "
            f"(1, 1200.50, N'roof', '2026-01-01T10:00:00.25', '2026-01-01T12:00:00+02:00', 1), (2, 80, N'ä ö 中', '2026-01-02T10:00:00', NULL, 0), "
            f"(1, 5, N'not stamped yet', NULL, NULL, NULL)",
            f"USE {n}; INSERT INTO dbo.keep VALUES (1)", f"USE {n}; INSERT INTO sales.{nasty} VALUES (7, N'x')",
            f"IF SUSER_ID('{READER}') IS NOT NULL DROP LOGIN {READER}",
            f"CREATE LOGIN {READER} WITH PASSWORD = '{READER_PASSWORD}', CHECK_POLICY = OFF",
            f"USE {n}; CREATE USER {READER} FOR LOGIN {READER}; ALTER ROLE db_datareader ADD MEMBER {READER}",
        )

    def fill(self):
        """A table of 20,000 rows, whose last hundred have a state no other has."""
        table = f"{self.name}.big" if self.kind == "mysql" else f"{self.name}.dbo.big"
        rows = [f"({i}, 'A-{i:06}', '{'new' if i > 19_900 else 'old'}')" for i in range(1, 20_001)]
        self.run(
            f"CREATE TABLE {table} (id INT PRIMARY KEY, code VARCHAR(20), state VARCHAR(10))",
            *(f"INSERT INTO {table} VALUES {', '.join(rows[at:at + 1000])}" for at in range(0, len(rows), 1000)),
            *([f"ANALYZE TABLE {table}"] if self.kind == "mysql" else []),
        )

    def drop(self):
        n = self.name
        if self.kind == "mysql":
            self.run(f"DROP DATABASE IF EXISTS {n}", f"DROP USER IF EXISTS '{READER}'@'%'")
        else:
            self.run(f"IF DB_ID('{n}') IS NOT NULL BEGIN ALTER DATABASE {n} SET SINGLE_USER WITH ROLLBACK IMMEDIATE; DROP DATABASE {n} END",
                     f"IF SUSER_ID('{READER}') IS NOT NULL DROP LOGIN {READER}")

    def login(self, user: str = READER, password: str = READER_PASSWORD) -> str:
        port = MYSQL_ROOT[2] if self.kind == "mysql" else MSSQL_SA[2]
        return f"{self.kind}://{_q(user)}:{_q(password)}@127.0.0.1:{port}/{self.name}"


class Against:
    """The same tests on each database. A subclass names it, its class and its schema."""

    kind = ""
    schema = ""
    nasty_schema = ""

    @classmethod
    def setUpClass(cls):
        port = MYSQL_ROOT[2] if cls.kind == "mysql" else MSSQL_SA[2]
        if not _listening(port):
            raise unittest.SkipTest(f"the test-{cls.kind} container isn't running: docker compose -p sepia-core --profile connectors up -d test-mysql test-mssql")
        if cls.kind == "mssql":
            try:
                from sepia_connectors.mssql import driver

                driver()
            except Exception:
                raise unittest.SkipTest("Microsoft's ODBC driver for SQL Server isn't installed here")
        cls.allow = mock.patch.dict(os.environ, {"SEPIA_ALLOW_LOCAL_SERVICES": "1"})
        cls.allow.start()
        cls.db = Database(cls.kind)
        cls.db.make()

    @classmethod
    def tearDownClass(cls):
        cls.db.drop()
        cls.allow.stop()

    def setUp(self):
        self.out = Path(tempfile.mkdtemp()) / "table.parquet"

    def connector(self, login: str | None = None):
        if self.kind == "mysql":
            from sepia_connectors.mysql import MySQL

            return MySQL(login or self.db.login())
        from sepia_connectors.mssql import MSSQL

        return MSSQL(login or self.db.login())

    def test_the_catalog_is_profiled_with_keys_and_links_and_the_login_only_reads(self):
        reader = self.connector()
        checked = reader.check()
        self.assertEqual((checked["ok"], checked["read_only"], checked["encrypted"]), (True, True, True))
        admin = MYSQL_ROOT if self.kind == "mysql" else MSSQL_SA
        self.assertFalse(self.connector(self.db.login(admin[0], admin[1])).check()["read_only"])
        found = {(e.schema, e.name): e for e in reader.discover()}
        self.assertIn((self.schema, "orders"), found)
        self.assertIn((self.nasty_schema, NASTY), found)
        orders = found[(self.schema, "orders")]
        self.assertEqual(orders.keys, ["id"])
        self.assertEqual(orders.foreign_keys, [{"columns": ["client_id"], "to": f"{self.schema}.clients", "to_columns": ["id"]}])

    def test_a_table_is_read_with_its_types_and_unreadable_columns_left_out(self):
        reader = self.connector()
        reader.limit = 2
        self.assertEqual(reader.read(self.schema, "orders", self.out), 2)
        reader.limit = None
        self.assertEqual(reader.read(self.schema, "orders", self.out), 3)
        rows = sorted(_rows(self.out), key=lambda r: r["id"])
        self.assertNotIn("photo", rows[0])
        self.assertEqual((rows[0]["total"], rows[0]["note"]), (1200.5, "roof"))
        self.assertEqual(rows[1]["note"], "ä ö 中")
        self.assertEqual(rows[0]["updated_at"].isoformat(), "2026-01-01T10:00:00.250000")
        if self.kind == "mssql":
            self.assertEqual(rows[0]["placed"].isoformat(), "2026-01-01T10:00:00", "an offset is read as UTC")
            self.assertIs(rows[0]["paid"], True)
            self.assertNotIn("version", rows[0])
        self.assertEqual(reader.read(self.schema, "clients", self.out), 2)
        self.assertEqual({r["since"].isoformat() if r["since"] else None for r in _rows(self.out)}, {"2025-05-01", None})

    def test_a_table_named_to_carry_sql_is_read_as_a_table_and_nothing_else_runs(self):
        reader = self.connector()
        self.assertEqual(reader.read(self.nasty_schema, NASTY, self.out), 1)
        self.assertEqual(_rows(self.out), [{"id": 7, "we%s ird": "x"}])
        self.assertEqual(reader.read(self.schema, "keep", self.out), 1, "the table it named is still there")
        for schema, name in ((self.schema, "keep; DROP TABLE keep"), (self.schema, "keep` WHERE 1=0 --"), ("information_schema", "tables"), (self.schema, "KEEP ")):
            with self.subTest(name=name), self.assertRaises(LookupError):
                reader.read(schema, name, self.out)

    def test_a_second_read_by_updated_at_or_a_growing_key_reads_only_what_changed(self):
        first = self.connector().read_changes(self.schema, "orders", self.out, "updated_at", None)
        self.assertEqual((first.rows, first.whole), (3, True), "a whole read keeps the row not stamped yet")
        self.assertTrue(first.cursor.startswith("2026-01-02"), first.cursor)
        table = f"{self.db.name}.orders" if self.kind == "mysql" else f"{self.db.name}.dbo.orders"
        self.db.run(f"UPDATE {table} SET note = 'roof, again', updated_at = '2026-02-01T08:00:00' WHERE id = 1")
        self.addCleanup(self.db.run, f"UPDATE {table} SET note = 'roof', updated_at = '2026-01-01T10:00:00.25' WHERE id = 1")
        second = self.connector().read_changes(self.schema, "orders", self.out, "updated_at", first.cursor)
        self.assertEqual((second.rows, second.whole), (1, False))
        self.assertEqual(_rows(self.out)[0]["note"], "roof, again")
        third = self.connector().read_changes(self.schema, "orders", self.out, "updated_at", second.cursor)
        self.assertEqual(third.rows, 0)

        by_key = self.connector().read_changes(self.schema, "clients", self.out, "id", "1")
        self.assertEqual((by_key.rows, by_key.cursor), (1, "2"))
        expired = self.connector().read_changes(self.schema, "orders", self.out, "updated_at", "1 OR 1=1")
        self.assertEqual((expired.rows, expired.expired), (3, True))
        with self.assertRaises(CursorExpired):
            self.connector().changes(self.schema, "clients", self.out, "id", "1; DROP TABLE keep")
        with self.assertRaises(DatabaseError):
            self.connector().changes(self.schema, "clients", self.out, "name", None)
        with self.assertRaises(LookupError):
            self.connector().changes(self.schema, "clients", self.out, "nope", None)

    def test_a_large_table_is_sampled_from_all_over_and_looked_up_whole(self):
        self.db.fill()
        reader = self.connector()
        found = next(e for e in reader.sample(self.out.parent, 2000, {f"{self.schema}.big"}))
        rows = _rows(self.out.parent / Path(found["file"]).name)
        self.assertEqual(found["rows"], len(rows))
        self.assertTrue(1000 <= len(rows) <= 4000 and found["total"] > 10_000, (len(rows), found["total"]))
        ids = [r["id"] for r in rows]
        self.assertEqual(len(set(ids)), len(ids))
        self.assertGreater(max(ids) - min(ids), 10_000)
        if self.kind == "mysql":
            self.assertIn("new", {r["state"] for r in rows})
        self.assertEqual(reader.holds(self.schema, "big", "id", ["7", "19999", "20001", "x"]), ["7", "19999"])
        self.assertEqual(reader.holds(self.schema, "big", "code", ["A-000007", "A-7"]), ["A-000007"])
        self.assertIsNone(reader.holds(self.schema, "big", "nope", ["7"]))

    def test_a_wrong_password_is_refused_and_never_repeated(self):
        with self.assertRaises(DatabaseError) as caught:
            self.connector(self.db.login(READER, "Wrong-hunter2-pw")).check()
        self.assertIn("refused the login", str(caught.exception))
        self.assertNotIn("hunter2", str(caught.exception))
        self.assertNotIn(READER, str(caught.exception))

    def test_a_certificate_that_cant_be_verified_for_its_host_stops_the_login(self):
        # Verified as for any database off this machine: the container's own certificate wasn't signed by anyone trusted.
        with mock.patch.object(Login, "local", new_callable=mock.PropertyMock, return_value=False):
            with self.assertRaises(DatabaseError) as caught:
                self.connector().check()
        self.assertIn("certificate couldn't be verified", str(caught.exception))
        self.assertNotIn("hunter2", str(caught.exception))

    def test_through_the_command_line_nothing_secret_is_printed(self):
        env = {**os.environ, "PYTHONPATH": str(CONNECTORS), "SEPIA_ALLOW_LOCAL_SERVICES": "1", "SEPIA_SOURCE_DB_DSN": self.db.login()}
        args = [sys.executable, "-m", "sepia_connectors", "sample", "--connector", self.kind, "--dsn-env", "SEPIA_SOURCE_DB_DSN", "--out-dir", str(self.out.parent), "--limit", "100"]
        done = subprocess.run(args, capture_output=True, text=True, env=env, timeout=120)
        answer = json.loads(done.stdout.splitlines()[-1])
        self.assertTrue(answer["ok"], done.stdout + done.stderr)
        sampled = {(e["schema"], e["name"]): e for e in answer["entities"]}
        self.assertEqual(sampled[(self.schema, "orders")]["rows"], 3)
        env["SEPIA_SOURCE_DB_DSN"] = self.db.login(READER, "Wrong-hunter2-pw")
        check = [sys.executable, "-m", "sepia_connectors", "check", "--connector", self.kind, "--dsn-env", "SEPIA_SOURCE_DB_DSN"]
        done = subprocess.run(check, capture_output=True, text=True, env=env, timeout=120)
        answer = json.loads(done.stdout.splitlines()[-1])
        self.assertFalse(answer["ok"])
        self.assertNotIn("hunter2", done.stdout + done.stderr)


class OnMySQL(Against, unittest.TestCase):
    kind = "mysql"
    schema = f"sepia_t{os.getpid()}"
    nasty_schema = f"sepia_t{os.getpid()}"


class OnSQLServer(Against, unittest.TestCase):
    kind = "mssql"
    schema = "dbo"
    nasty_schema = "sales"


if __name__ == "__main__":
    unittest.main()
