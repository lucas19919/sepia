"""Microsoft SQL Server and Azure SQL, read through Microsoft's ODBC driver with pyodbc. What it
shares with MySQL is in `databases.py`.

The login is `mssql://USER:PASSWORD@HOST[:PORT]/DATABASE`, and every schema of that database is read but SQL Server's
own. The connection is always encrypted (`Encrypt=yes`), with the server's certificate verified for its host's name
(`TrustServerCertificate=no`), unless the database is on this machine. Sepia only ever reads, and asks for a read-only
connection (`ApplicationIntent=ReadOnly`), which a server with replicas sends to one. A `datetimeoffset` is read as UTC,
and a `datetime2` or `datetime`, which has no zone, as the UTC time it says.

It needs Microsoft's ODBC Driver 18 or 17 for SQL Server where Sepia runs.
"""

import re

from .base import TIME
from .databases import DatabaseError, Login, SqlDatabase, read_login

DEFAULT_PORT = 1433

# SQL Server's kinds of column, as INFORMATION_SCHEMA's DATA_TYPE names them, and how each is read.
WHOLE = ("tinyint", "smallint", "int", "bigint")
DECIMAL = ("decimal", "numeric", "money", "smallmoney", "float", "real")
TIMES = ("datetime", "datetime2", "smalldatetime", "datetimeoffset")
TEXT = ("char", "varchar", "nchar", "nvarchar", "text", "ntext", "xml", "uniqueidentifier", "time", "sql_variant")
# Bytes, a row's version, and spatial and tree types have no text a binding could read, so they're left out.
UNREAD = ("binary", "varbinary", "image", "timestamp", "rowversion", "geometry", "geography", "hierarchyid")

# SQL Server's own schemas, which hold no firm's data.
OWN_SCHEMAS = ("sys", "INFORMATION_SCHEMA", "guest", "db_owner", "db_accessadmin", "db_securityadmin", "db_ddladmin",
               "db_backupoperator", "db_datareader", "db_datawriter", "db_denydatareader", "db_denydatawriter")

# The driver's SQLSTATE for a login refused, and for a certificate or connection it couldn't make.
REFUSED = ("28000", "42000")


def driver() -> str:
    """The newest of Microsoft's ODBC drivers for SQL Server that's installed."""
    import pyodbc

    found = [d for d in pyodbc.drivers() if re.fullmatch(r"ODBC Driver \d+ for SQL Server", d)]
    if not found:
        raise DatabaseError("Microsoft's ODBC Driver 18 for SQL Server isn't installed where Sepia runs, so SQL Server can't be read. Install it, then check again")
    return max(found, key=lambda d: int(re.search(r"\d+", d).group()))


def braced(value: str) -> str:
    """A value in an ODBC connection string, in braces with any closing brace doubled, so a `;` in a password can't
    start another setting."""
    return "{" + value.replace("}", "}}") + "}"


class MSSQL(SqlDatabase):
    what = "SQL Server database"
    placeholder = "?"
    time_types = ("datetime", "datetime2", "smalldatetime")
    number_types = WHOLE

    def _read_login(self, dsn: str) -> Login:
        return read_login(dsn, "mssql", DEFAULT_PORT, "SQL Server database")

    def connection_string(self, name: str) -> str:
        """What the driver is given. Only a database on this machine, where nothing crosses a network, is read without
        verifying its certificate, as a test container's own can't be."""
        login = self.login
        trust = "yes" if login.local else "no"
        return ";".join([
            f"DRIVER={braced(name)}",
            f"SERVER={braced(f'tcp:{login.host},{login.port}')}",
            f"DATABASE={braced(login.database)}",
            f"UID={braced(login.user)}",
            f"PWD={braced(login.password)}",
            "Encrypt=yes",
            f"TrustServerCertificate={trust}",
            "ApplicationIntent=ReadOnly",
            "MultiSubnetFailover=no",
            "Connection Timeout=15",
        ])

    def _connect(self):
        import pyodbc

        try:
            conn = pyodbc.connect(self.connection_string(driver()), autocommit=True, timeout=15)
        except pyodbc.Error as e:
            state = str(e.args[0]) if e.args else ""
            said = " ".join(str(a) for a in e.args[1:]).lower()
            if state == "28000":
                raise DatabaseError("the SQL Server database refused the login. Check the user, password and database") from None
            if "certificate" in said or "ssl" in said or "tls" in said:
                raise DatabaseError("the SQL Server database's certificate couldn't be verified for its host, so nothing was sent. It needs a certificate a trusted authority signed for that name") from None
            if state == "42000":
                raise DatabaseError("the SQL Server database refused the login. Check the user, password and database") from None
            raise DatabaseError("the SQL Server database couldn't be reached. Check its host and port, and that it takes connections from Sepia's server") from None
        conn.timeout = 900
        try:
            cursor = conn.cursor()
            cursor.execute("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
            cursor.execute("SELECT encrypt_option FROM sys.dm_exec_connections WHERE session_id = @@SPID")
            encrypted = cursor.fetchone()
            cursor.close()
        except pyodbc.Error:
            encrypted = None
        if encrypted is not None and str(encrypted[0]).upper() != "TRUE":
            conn.close()
            raise DatabaseError("the SQL Server database didn't encrypt the connection, so nothing was read")
        return conn

    def quote(self, name: str) -> str:
        return "[" + name.replace("]", "]]") + "]"

    def _param(self, column) -> str:
        # A cursor is a datetime2's text, to the 100 nanoseconds, which a datetime can't hold, so it's compared as one.
        return "CAST(? AS DATETIME2)" if column.type in self.time_types else "?"

    def _run(self, cursor, query: str, params: list):
        cursor.execute(query, *params) if params else cursor.execute(query)

    def _streaming(self, conn):
        cursor = conn.cursor()
        cursor.arraysize = 5000
        return cursor

    def _who(self, conn) -> tuple[str, str]:
        cursor = conn.cursor()
        try:
            cursor.execute("SELECT SUSER_SNAME(), DB_NAME()")
            user, database = cursor.fetchone()
        finally:
            cursor.close()
        return user, database

    def _can_write(self, conn) -> bool:
        cursor = conn.cursor()
        try:
            cursor.execute(
                "SELECT CASE WHEN HAS_PERMS_BY_NAME(DB_NAME(), 'DATABASE', 'INSERT') = 1 OR HAS_PERMS_BY_NAME(DB_NAME(), 'DATABASE', 'UPDATE') = 1"
                " OR HAS_PERMS_BY_NAME(DB_NAME(), 'DATABASE', 'DELETE') = 1 OR HAS_PERMS_BY_NAME(DB_NAME(), 'DATABASE', 'ALTER') = 1 THEN 1 ELSE 0 END"
            )
            return bool(cursor.fetchone()[0])
        finally:
            cursor.close()

    def _catalog(self, conn):
        own = ", ".join("?" for _ in OWN_SCHEMAS)
        cursor = conn.cursor()
        try:
            cursor.execute(
                f"""
                SELECT c.TABLE_SCHEMA, c.TABLE_NAME, c.COLUMN_NAME, c.DATA_TYPE, CASE WHEN c.IS_NULLABLE = 'YES' THEN 1 ELSE 0 END
                FROM INFORMATION_SCHEMA.COLUMNS c
                JOIN INFORMATION_SCHEMA.TABLES t ON t.TABLE_SCHEMA = c.TABLE_SCHEMA AND t.TABLE_NAME = c.TABLE_NAME
                WHERE t.TABLE_TYPE = 'BASE TABLE' AND c.TABLE_SCHEMA NOT IN ({own})
                ORDER BY c.TABLE_SCHEMA, c.TABLE_NAME, c.ORDINAL_POSITION
                """,
                *OWN_SCHEMAS,
            )
            columns = [(s, t, c, (d or "").lower(), n) for s, t, c, d, n in cursor.fetchall()]
            cursor.execute(
                """
                SELECT k.TABLE_SCHEMA, k.TABLE_NAME, k.COLUMN_NAME
                FROM INFORMATION_SCHEMA.TABLE_CONSTRAINTS c
                JOIN INFORMATION_SCHEMA.KEY_COLUMN_USAGE k ON k.CONSTRAINT_SCHEMA = c.CONSTRAINT_SCHEMA AND k.CONSTRAINT_NAME = c.CONSTRAINT_NAME
                WHERE c.CONSTRAINT_TYPE = 'PRIMARY KEY'
                ORDER BY k.TABLE_SCHEMA, k.TABLE_NAME, k.ORDINAL_POSITION
                """
            )
            keys = [tuple(r) for r in cursor.fetchall()]
            cursor.execute(
                """
                SELECT ps.name, pt.name, fk.name, pc.name, rs.name, rt.name, rc.name
                FROM sys.foreign_keys fk
                JOIN sys.foreign_key_columns fkc ON fkc.constraint_object_id = fk.object_id
                JOIN sys.tables pt ON pt.object_id = fkc.parent_object_id
                JOIN sys.schemas ps ON ps.schema_id = pt.schema_id
                JOIN sys.columns pc ON pc.object_id = fkc.parent_object_id AND pc.column_id = fkc.parent_column_id
                JOIN sys.tables rt ON rt.object_id = fkc.referenced_object_id
                JOIN sys.schemas rs ON rs.schema_id = rt.schema_id
                JOIN sys.columns rc ON rc.object_id = fkc.referenced_object_id AND rc.column_id = fkc.referenced_column_id
                ORDER BY ps.name, pt.name, fk.name, fkc.constraint_column_id
                """
            )
            foreign = [tuple(r) for r in cursor.fetchall()]
        finally:
            cursor.close()
        return columns, keys, foreign

    def _select(self, column):
        name = self.quote(column.name)
        if column.type in UNREAD:
            return None
        if column.type in DECIMAL:
            return f"CAST({name} AS FLOAT) AS {name}"
        if column.type == "datetimeoffset":
            return f"CAST(SWITCHOFFSET({name}, '+00:00') AS DATETIME2) AS {name}"
        if column.type in WHOLE or column.type in TIMES or column.type in ("date", "bit"):
            return name
        return f"CAST({name} AS NVARCHAR(MAX)) AS {name}"

    def _arrow(self, column):
        import pyarrow as pa

        if column.type in WHOLE:
            return pa.int64()
        if column.type in DECIMAL:
            return pa.float64()
        if column.type in TIMES:
            return TIME
        if column.type == "date":
            return pa.date32()
        if column.type == "bit":
            return pa.bool_()
        return pa.string()

    def _highest(self, table: str, column) -> str:
        name = self.quote(column.name)
        if column.type in self.time_types:
            return f"SELECT CONVERT(NVARCHAR(40), CAST(MAX({name}) AS DATETIME2), 126) FROM {table}"
        return f"SELECT CAST(MAX({name}) AS NVARCHAR(40)) FROM {table}"

    def _limited(self, select: str, table: str, where: str, limit: int | None) -> str:
        top = f"TOP ({int(limit)}) " if limit is not None else ""
        return f"SELECT {top}{select} FROM {table}{where}"

    def _spread(self, select: str, entity, conn) -> tuple[str, list] | None:
        percent = self.share(entity, self._holds(entity, conn) or 0)
        if percent is None:
            return None
        return f"SELECT TOP ({2 * int(self.limit)}) {select} FROM {self._table(entity)} TABLESAMPLE SYSTEM ({percent:.6f} PERCENT) REPEATABLE (1)", []

    def _holds(self, entity, conn) -> int | None:
        cursor = conn.cursor()
        try:
            cursor.execute("SELECT SUM(p.rows) FROM sys.partitions p WHERE p.object_id = OBJECT_ID(?) AND p.index_id IN (0, 1)", self._table(entity))
            found = cursor.fetchone()
        finally:
            cursor.close()
        return int(found[0]) if found and found[0] else None
