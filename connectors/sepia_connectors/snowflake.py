"""One Snowflake database's tables and views, over Snowflake's SQL API. The login is the account's address, the database,
a warehouse that runs the queries, and a programmatic access token, and it only goes to that account:
    https://ACCOUNT.snowflakecomputing.com/DATABASE?warehouse=WAREHOUSE&token=TOKEN[&role=ROLE]
Sepia only selects. A name is taken as Snowflake takes one: in capitals, unless it's in double quotes. Columns of bytes,
places and vectors aren't read.
"""

import json
import re
import time
import urllib.parse
import uuid
import zlib
from dataclasses import dataclass
from datetime import date, datetime, timedelta

from .base import TIME, CursorExpired, Policy, call, own_address, sleep
from .databases import NUMBER_CURSOR, DatabaseError, SqlDatabase

ENDING = ".snowflakecomputing.com"
# How long one query may take, and the most one part of its rows may hold.
LONGEST_QUERY = 900
MOST_BYTES = 256 * 1024 * 1024
TIMES = ("timestamp_ntz", "timestamp_ltz", "timestamp_tz")
DECIMAL = ("number", "float", "decfloat")
NESTED = ("variant", "object", "array", "map")
UNREAD = ("binary", "geography", "geometry", "vector", "file")
TIME_CURSOR = re.compile(r"\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}\.\d{9}")
PLAIN = re.compile(r"[A-Za-z0-9._~+/=-]+")
EPOCH = datetime(1970, 1, 1)


@dataclass
class Account:
    base: str
    database: str
    warehouse: str
    role: str
    token: str


def own_name(name: str) -> str:
    """A name as Snowflake keeps it: as it is in double quotes, and in capitals otherwise."""
    name = name.strip()
    return name[1:-1].replace('""', '"') if len(name) > 2 and name[0] == name[-1] == '"' else name.upper()


def _time(text: str) -> datetime:
    """A time without a zone, given as seconds since 1970 with a fraction."""
    seconds, _, fraction = text.partition(".")
    return EPOCH + timedelta(seconds=int(seconds), microseconds=int((fraction + "000000")[:6]) * (-1 if seconds.startswith("-") else 1))


def reader(column: dict):
    """What turns a value of a result's column, which is always text, into its own kind."""
    kind = str(column.get("type")).lower()
    if kind == "fixed":
        return int if not column.get("scale") else float
    return {"real": float, "decfloat": float, "boolean": lambda v: v.lower() in ("true", "1"), "date": lambda v: date(1970, 1, 1) + timedelta(days=int(v)), "timestamp_ntz": _time}.get(kind, str)


class Connection:
    """A way to run queries, one request each. Nothing stays open between them."""

    def __init__(self, login: Account, attempts: int):
        self.login, self.attempts = login, attempts

    def cursor(self) -> "Cursor":
        return Cursor(self)

    def close(self):
        pass

    def ask(self, path: str, body: dict | None = None) -> tuple[int, dict]:
        headers = {"Authorization": f"Bearer {self.login.token}", "X-Snowflake-Authorization-Token-Type": "PROGRAMMATIC_ACCESS_TOKEN",
                   "Accept": "application/json", "Content-Type": "application/json", "User-Agent": "Sepia/1.0"}
        data = json.dumps(body).encode() if body is not None else None
        reply = call(f"{self.login.base}{path}", "POST" if data else "GET", headers, data, what="Snowflake", limit=MOST_BYTES, timeout=120, attempts=self.attempts)
        if reply.status in (401, 403):
            raise DatabaseError("Snowflake refused the login. Check the token hasn't run out, and that its user has a network policy that lets Sepia's server in")
        if {k.lower(): v for k, v in reply.headers.items()}.get("content-encoding", "").lower() == "gzip":
            opened = zlib.decompressobj(wbits=31)
            reply.body = opened.decompress(reply.body, MOST_BYTES)
            if opened.unconsumed_tail:
                raise DatabaseError("Snowflake answered with more at once than Sepia reads")
        answer = reply.json("Snowflake")
        if not isinstance(answer, dict):
            raise DatabaseError("Snowflake answered with something Sepia can't read")
        return reply.status, answer


class Cursor:
    """One query's rows, a part at a time as Snowflake gives them."""

    def __init__(self, conn: Connection):
        self.conn, self.rows, self.parts, self.next, self.names = conn, [], 0, 1, []

    def execute(self, query: str, params: list = ()):
        login = self.conn.login
        body = {"statement": query, "timeout": LONGEST_QUERY, "database": login.database, "warehouse": login.warehouse, "parameters": {"TIMEZONE": "UTC"},
                **({"role": login.role} if login.role else {}),
                **({"bindings": {str(n): {"type": "FIXED" if isinstance(p, int) else "TEXT", "value": str(p)} for n, p in enumerate(params, 1)}} if params else {})}
        status, answer = self.conn.ask(f"/api/v2/statements?requestId={uuid.uuid4()}", body)
        handle = str(answer.get("statementHandle") or "")
        until, wait = time.monotonic() + LONGEST_QUERY + 60, 0.5
        while status == 202:
            if not re.fullmatch(r"[A-Za-z0-9-]+", handle) or time.monotonic() > until:
                raise DatabaseError("Snowflake took too long to answer, so Sepia stopped waiting. Give it a larger warehouse, or try again later")
            sleep(wait)
            wait = min(wait * 1.5, 5.0)
            status, answer = self.conn.ask(f"/api/v2/statements/{handle}")
        if status != 200:
            code = str(answer.get("code") or status)
            if code == "000606":
                raise DatabaseError("Snowflake has no warehouse running for the login. Check the warehouse's name, and that the token's role may use it")
            raise DatabaseError(f"Snowflake couldn't run a query (its code is {code if re.fullmatch(r'[0-9A-Z]{1,10}', code) else 'unknown'}). Check the database's name, and that the token's role may read it")
        about = answer.get("resultSetMetaData") or {}
        self.handle, columns = handle, about.get("rowType") or []
        self.names = [str(c.get("name")) for c in columns]
        self.read = [reader(c) for c in columns]
        self.parts, self.next = len(about.get("partitionInfo") or []), 1
        self.rows = self._own(answer)

    def _own(self, answer: dict) -> list[tuple]:
        rows = [tuple(None if v is None else read(v) for v, read in zip(row, self.read)) for row in answer.get("data") or []]
        rows.reverse()
        return rows

    def fetchmany(self, size: int) -> list[tuple]:
        while not self.rows and self.next < self.parts:
            status, answer = self.conn.ask(f"/api/v2/statements/{self.handle}?partition={self.next}")
            if status != 200:
                raise DatabaseError("Snowflake stopped partway through a table. Try again later")
            self.next += 1
            self.rows = self._own(answer)
        return [self.rows.pop() for _ in range(min(size, len(self.rows)))]

    def fetchone(self) -> tuple | None:
        return next(iter(self.fetchmany(1)), None)

    def fetchall(self) -> list[tuple]:
        found = []
        while some := self.fetchmany(10_000):
            found += some
        return found

    def close(self):
        self.rows = []


class Snowflake(SqlDatabase):
    policy = Policy(max_attempts=5, incremental=True)
    what = "Snowflake database"
    placeholder = "?"
    time_types = TIMES
    number_types = ("integer",)

    def _read_login(self, dsn: str) -> Account:
        parts = urllib.parse.urlsplit(dsn.strip())
        base = own_address(f"{parts.scheme}://{parts.netloc}", ENDING, "Snowflake")
        query = urllib.parse.parse_qs(parts.query)
        warehouse, role, token = ((query.get(name) or [""])[0] for name in ("warehouse", "role", "token"))
        database = urllib.parse.unquote(parts.path.strip("/"))
        if not database or not warehouse or not token:
            raise DatabaseError("the login needs a database, a warehouse and a token, as https://ACCOUNT.snowflakecomputing.com/DATABASE?warehouse=WAREHOUSE&token=TOKEN")
        if not PLAIN.fullmatch(token) or not (database + warehouse + role).isprintable():
            raise DatabaseError("the login holds characters a login can't. Check it was copied whole")
        return Account(base, own_name(database), own_name(warehouse), own_name(role) if role else "", token)

    def _connect(self) -> Connection:
        return Connection(self.login, self.policy.max_attempts)

    def quote(self, name: str) -> str:
        return '"' + name.replace('"', '""') + '"'

    def _asked(self, conn, query: str, params: list = ()) -> tuple[list[str], list[tuple]]:
        cursor = conn.cursor()
        cursor.execute(query, params)
        return cursor.names, cursor.fetchall()

    def _who(self, conn) -> tuple[str, str]:
        _, [(user, database)] = self._asked(conn, "SELECT CURRENT_USER(), CURRENT_DATABASE()")
        if database is None:
            raise DatabaseError("Snowflake has no database of that name for the login. Check its name, and that the token's role may use it")
        return user, database

    def _can_write(self, conn) -> None:
        return None

    def _catalog(self, conn):
        _, found = self._asked(conn, """
            SELECT c.TABLE_SCHEMA, c.TABLE_NAME, c.COLUMN_NAME, c.DATA_TYPE, c.NUMERIC_PRECISION, c.NUMERIC_SCALE, c.IS_NULLABLE
            FROM INFORMATION_SCHEMA.COLUMNS c
            JOIN INFORMATION_SCHEMA.TABLES t ON t.TABLE_SCHEMA = c.TABLE_SCHEMA AND t.TABLE_NAME = c.TABLE_NAME
            WHERE c.TABLE_SCHEMA <> 'INFORMATION_SCHEMA' AND t.TABLE_TYPE NOT IN ('TEMPORARY TABLE', 'EVENT TABLE')
            ORDER BY c.TABLE_SCHEMA, c.TABLE_NAME, c.ORDINAL_POSITION
        """)
        columns = [(s, t, c, "integer" if kind == "NUMBER" and not scale else str(kind).lower(), null != "NO") for s, t, c, kind, _, scale, null in found]
        database = self.quote(self.login.database)
        keys = self._named(conn, f"SHOW PRIMARY KEYS IN DATABASE {database}", ("schema_name", "table_name", "column_name"))
        foreign = self._named(conn, f"SHOW IMPORTED KEYS IN DATABASE {database}", ("fk_schema_name", "fk_table_name", "fk_name", "fk_column_name", "pk_schema_name", "pk_table_name", "pk_column_name"))
        return columns, keys, foreign

    def _named(self, conn, show: str, wanted: tuple[str, ...]) -> list[tuple]:
        """The keys Snowflake knows of, in order. It doesn't enforce them, so a table without one is read all the same."""
        try:
            names, rows = self._asked(conn, show)
            at, order = [names.index(name) for name in wanted], names.index("key_sequence")
        except (DatabaseError, ValueError):
            return []
        rows.sort(key=lambda row: int(row[order]))
        return [tuple(row[n] for n in at) for row in rows]

    def _utc(self, name: str, kind: str) -> str:
        return name if kind == "timestamp_ntz" else f"CONVERT_TIMEZONE('UTC', {name})::TIMESTAMP_NTZ"

    def _select(self, column) -> str | None:
        name = self.quote(column.name)
        if column.type in UNREAD:
            return None
        if column.type in TIMES:
            return f"{self._utc(name, column.type)} AS {name}"
        if column.type in NESTED:
            return f"TO_JSON({name}::VARIANT) AS {name}"
        if column.type in ("integer", "date", "boolean", "text", *DECIMAL):
            return name
        return f"TO_VARCHAR({name}) AS {name}"

    def _arrow(self, column):
        import pyarrow as pa

        if column.type in TIMES:
            return TIME
        if column.type in DECIMAL:
            return pa.float64()
        return {"integer": pa.int64(), "date": pa.date32(), "boolean": pa.bool_()}.get(column.type, pa.string())

    def _cursor_value(self, column, value: str):
        whole = column.type in self.number_types
        if not (NUMBER_CURSOR if whole else TIME_CURSOR).fullmatch(value):
            raise CursorExpired(f"the cursor isn't one the Snowflake connector wrote for {column.name}, so the table is read whole")
        return int(value) if whole else value

    def _param(self, column) -> str:
        return "?" if column.type in self.number_types else "TO_TIMESTAMP_NTZ(?, 'YYYY-MM-DD HH24:MI:SS.FF9')"

    def _highest(self, table: str, column) -> str:
        highest = f"MAX({self.quote(column.name)})"
        if column.type in self.number_types:
            return f"SELECT TO_VARCHAR({highest}) FROM {table}"
        return f"SELECT TO_VARCHAR({self._utc(highest, column.type)}, 'YYYY-MM-DD HH24:MI:SS.FF9') FROM {table}"

    def _limited(self, select: str, table: str, where: str, limit: int | None) -> str:
        return f"SELECT {select} FROM {table}{where}" + (f" LIMIT {int(limit)}" if limit is not None else "")

    def _spread(self, select: str, entity, conn) -> tuple[str, list] | None:
        if self.share(entity, self._holds(entity, conn) or 0) is None:
            return None
        return f"SELECT {select} FROM {self._table(entity)} SAMPLE ROW ({int(self.limit)} ROWS)", []

    def _holds(self, entity, conn) -> int | None:
        _, rows = self._asked(conn, "SELECT ROW_COUNT FROM INFORMATION_SCHEMA.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?", [entity.schema, entity.name])
        return rows[0][0] if rows else None
