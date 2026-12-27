"""MySQL and MariaDB, read with PyMySQL. What it shares with SQL Server is in `databases.py`.

The login is `mysql://USER:PASSWORD@HOST[:PORT]/DATABASE`, and only that database's tables are read. The session is
read-only (`SET SESSION TRANSACTION READ ONLY`), and in UTC, so a `TIMESTAMP` is read as the moment it is. A `DATETIME`
has no zone, so it's read as UTC, as Sepia reads every time. The connection always uses TLS, verified for the host's
name unless the database is on this machine.
"""

import ssl

from .base import TIME
from .databases import DatabaseError, Login, SqlDatabase, read_login

DEFAULT_PORT = 3306

# MySQL's kinds of column, as information_schema's `data_type` names them, and how each is read.
# How many places along a large table a sample is read from.
PLACES = 20
WHOLE = ("tinyint", "smallint", "mediumint", "int", "integer", "bigint", "year")
DECIMAL = ("decimal", "numeric", "float", "double", "real")
TIMES = ("datetime", "timestamp")
TEXT = ("char", "varchar", "tinytext", "text", "mediumtext", "longtext", "enum", "set", "json", "time")
# Bytes, geometry and bit fields have no text a binding could read, so they're left out.
UNREAD = ("binary", "varbinary", "tinyblob", "blob", "mediumblob", "longblob", "geometry", "point", "linestring", "polygon",
          "multipoint", "multilinestring", "multipolygon", "geometrycollection", "bit", "vector")

# Driver errors by their number, as Sepia says them: never the driver's own words, which quote the user and host.
REFUSED = (1044, 1045, 1049, 1698, 3159)


class MySQL(SqlDatabase):
    what = "MySQL database"
    time_types = TIMES
    number_types = WHOLE

    def _read_login(self, dsn: str) -> Login:
        return read_login(dsn, "mysql", DEFAULT_PORT, "MySQL database")

    def _tls(self) -> ssl.SSLContext:
        """TLS, with the server's certificate verified for its host's name by the system's trusted authorities. On this
        machine, where nothing crosses a network, it's encrypted without verifying, as a test container's own
        certificate can't be."""
        context = ssl.create_default_context()
        context.minimum_version = ssl.TLSVersion.TLSv1_2
        if self.login.local:
            context.check_hostname = False
            context.verify_mode = ssl.CERT_NONE
        return context

    def _connect(self):
        import pymysql

        try:
            conn = pymysql.connect(host=self.login.host, port=self.login.port, user=self.login.user, password=self.login.password,
                                   database=self.login.database, ssl=self._tls(), connect_timeout=15, read_timeout=900,
                                   charset="utf8mb4", autocommit=True, local_infile=False)
        except pymysql.err.OperationalError as e:
            code = e.args[0] if e.args else None
            if code in REFUSED:
                raise DatabaseError("the MySQL database refused the login. Check the user, password and database") from None
            if isinstance(e.__cause__ or e.__context__, ssl.SSLError) or code == 2026:
                raise DatabaseError("the MySQL database's certificate couldn't be verified for its host, so nothing was sent. It needs a certificate a trusted authority signed for that name") from None
            raise DatabaseError("the MySQL database couldn't be reached. Check its host and port, and that it takes connections from Sepia's server") from None
        except ssl.SSLError:
            raise DatabaseError("the MySQL database's certificate couldn't be verified for its host, so nothing was sent. It needs a certificate a trusted authority signed for that name") from None
        except (OSError, pymysql.err.MySQLError) as e:
            raise DatabaseError(f"the MySQL database couldn't be reached ({type(e).__name__}). Check its host and port") from None
        try:
            with conn.cursor() as cursor:
                cursor.execute("SET SESSION TRANSACTION READ ONLY")
                cursor.execute("SET time_zone = '+00:00'")
                cursor.execute("SHOW SESSION STATUS LIKE 'Ssl_cipher'")
                cipher = cursor.fetchone()
        except Exception:
            conn.close()
            raise DatabaseError("the MySQL database wouldn't make the session read-only, so nothing was read") from None
        if not cipher or not cipher[1]:
            conn.close()
            raise DatabaseError("the MySQL database didn't encrypt the connection, so nothing was read")
        return conn

    def _streaming(self, conn):
        import pymysql.cursors

        return conn.cursor(pymysql.cursors.SSCursor)

    def quote(self, name: str) -> str:
        # PyMySQL puts parameters in with `%`, so a `%` in a name is doubled too, and every query is run with its
        # parameters, even none, so it's read back as one.
        return "`" + name.replace("`", "``").replace("%", "%%") + "`"

    def _run(self, cursor, query: str, params: list):
        cursor.execute(query, tuple(params))

    def _who(self, conn) -> tuple[str, str]:
        with conn.cursor() as cursor:
            cursor.execute("SELECT CURRENT_USER(), DATABASE()")
            user, database = cursor.fetchone()
        return user, database

    def _can_write(self, conn) -> bool:
        """Whether the login may change anything in its database: by a grant on every database, on this one, or on
        one of its tables."""
        changes = ("INSERT", "UPDATE", "DELETE", "DROP", "ALTER", "CREATE", "ALL PRIVILEGES")
        with conn.cursor() as cursor:
            cursor.execute("SHOW GRANTS FOR CURRENT_USER()")
            grants = [row[0] for row in cursor.fetchall()]
        database = self.login.database.replace("`", "``")
        for grant in grants:
            head, _, on = grant.partition(" ON ")
            target = on.split(" TO ", 1)[0].strip()
            if target.startswith(("*.*", f"`{database}`.", f"{database}.")) and any(word in head.upper() for word in changes):
                return True
        return False

    def _catalog(self, conn):
        with conn.cursor() as cursor:
            cursor.execute(
                """
                SELECT c.table_schema, c.table_name, c.column_name, c.data_type, c.is_nullable = 'YES'
                FROM information_schema.columns c
                JOIN information_schema.tables t ON t.table_schema = c.table_schema AND t.table_name = c.table_name
                WHERE t.table_type = 'BASE TABLE' AND c.table_schema = DATABASE()
                ORDER BY c.table_schema, c.table_name, c.ordinal_position
                """
            )
            columns = [(s, t, c, (d or "").lower(), n) for s, t, c, d, n in cursor.fetchall()]
            cursor.execute(
                """
                SELECT k.table_schema, k.table_name, k.column_name
                FROM information_schema.key_column_usage k
                WHERE k.table_schema = DATABASE() AND k.constraint_name = 'PRIMARY'
                ORDER BY k.table_schema, k.table_name, k.ordinal_position
                """
            )
            keys = list(cursor.fetchall())
            cursor.execute(
                """
                SELECT k.table_schema, k.table_name, k.constraint_name, k.column_name, k.referenced_table_schema, k.referenced_table_name, k.referenced_column_name
                FROM information_schema.key_column_usage k
                WHERE k.table_schema = DATABASE() AND k.referenced_table_name IS NOT NULL
                ORDER BY k.table_schema, k.table_name, k.constraint_name, k.ordinal_position
                """
            )
            foreign = list(cursor.fetchall())
        return columns, keys, foreign

    def _select(self, column):
        name = self.quote(column.name)
        if column.type in UNREAD:
            return None
        if column.type in DECIMAL:
            return f"CAST({name} AS DOUBLE) AS {name}"
        if column.type in WHOLE or column.type in TIMES or column.type == "date" or column.type in ("bool", "boolean"):
            return name
        return f"CAST({name} AS CHAR) AS {name}"

    def _arrow(self, column):
        import pyarrow as pa

        if column.type in WHOLE:
            # An unsigned BIGINT past what a signed one holds can't be written, and nobody counts that high.
            return pa.int64()
        if column.type in DECIMAL:
            return pa.float64()
        if column.type in TIMES:
            return TIME
        if column.type == "date":
            return pa.date32()
        return pa.string()

    def _highest(self, table: str, column) -> str:
        name = self.quote(column.name)
        if column.type in TIMES:
            return f"SELECT DATE_FORMAT(MAX({name}), '%%Y-%%m-%%d %%H:%%i:%%s.%%f') FROM {table}"
        return f"SELECT CAST(MAX({name}) AS CHAR) FROM {table}"

    def _limited(self, select: str, table: str, where: str, limit: int | None) -> str:
        return f"SELECT {select} FROM {table}{where}" + (f" LIMIT {int(limit)}" if limit is not None else "")

    def _holds(self, entity, conn) -> int | None:
        with conn.cursor() as cursor:
            cursor.execute("SELECT table_rows FROM information_schema.tables WHERE table_schema = %s AND table_name = %s", (entity.schema, entity.name))
            found = cursor.fetchone()
        return int(found[0]) if found and found[0] else None

    def _spread(self, select: str, entity, conn) -> tuple[str, list] | None:
        """MySQL has no sampling of its own, so this reads runs of rows from twenty places along a whole-number key,
        the last of them the newest rows. A table without one is read from its start."""
        key = next((c for c in entity.columns if [c.name] == entity.keys and c.type in WHOLE), None)
        holds = self._holds(entity, conn) if key else None
        if key is None or holds is None:
            return None
        quoted, table = self.quote(key.name), self._table(entity)
        with conn.cursor() as cursor:
            cursor.execute(f"SELECT MIN({quoted}), MAX({quoted}) FROM {table}")
            low, high = cursor.fetchone()
        if low is None or int(high) - int(low) < self.limit or self.share(entity, holds) is None:
            return None
        low, step = int(low), (int(high) - int(low) + 1) / PLACES
        starts = [low + round(step * n) for n in range(PLACES)] + [int(high) + 1]
        runs = [f"(SELECT {select} FROM {table} WHERE {quoted} >= %s AND {quoted} < %s ORDER BY {quoted}{' DESC' if n == PLACES - 1 else ''} LIMIT {self.limit // PLACES})" for n in range(PLACES)]
        return " UNION ALL ".join(runs), [v for n in range(PLACES) for v in (starts[n], starts[n + 1])]
