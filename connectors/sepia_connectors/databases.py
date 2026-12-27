"""What the MySQL and SQL Server connectors share: reading a login, the hosts a login may go to,
reading a database's tables as they're listed, and reading only the rows that changed.

A login is `mysql://USER:PASSWORD@HOST[:PORT]/DATABASE` or `mssql://USER:PASSWORD@HOST[:PORT]/DATABASE`, with every
part percent-encoded, as Build's Connect writes it. It only goes to its own host:

- A cloud's metadata service, by its name, its address or what its name resolves to, is refused, and so is an address
  no database has, such as 0.0.0.0. A database inside the firm's own network is what these connectors are for, so a
  private address is allowed.
- A database on this machine is read only with SEPIA_ALLOW_LOCAL_SERVICES=1, as the tests' containers are.
- The connection is always encrypted, and the server's certificate is verified for its host name with the system's
  trusted authorities. Only a database on this machine, where nothing crosses a network, is read without verifying it.

Only what was found by listing the database is ever read: a table or column is named in a query only after it has been
found in the database's own catalog, and always quoted, so a name can't carry SQL. Values, such as a cursor, are always
passed as parameters. Each connector only ever reads, and its session is read-only where the database has one.

Read by what changed, a binding tracks a time column that's set on every change, such as `updated_at`, or a key that
only grows, such as an `id` from `AUTO_INCREMENT` or `IDENTITY`, for a table rows are only added to. The highest value is
noted first, and only rows up to it are read, so a row changed while it reads comes in the next read instead.
"""

import ipaddress
import os
import re
import socket
import urllib.parse
from abc import abstractmethod
from dataclasses import dataclass
from pathlib import Path

from .base import Column, Connector, Entity, OwnError, reach

ALLOW_LOCAL = "SEPIA_ALLOW_LOCAL_SERVICES"
LOCAL = ("localhost", "127.0.0.1", "::1")
BATCH_ROWS = 20_000
# The names clouds give their metadata services, which answer with the machine's own keys. The same as Sepia's own,
# in `sepia_gateway::hosts`.
METADATA_NAMES = ("metadata.google.internal", "metadata", "instance-data", "instance-data.ec2.internal", "metadata.tencentyun.com")

# What a cursor may be: a time, as the database writes one as text, or a whole number.
TIME_CURSOR = re.compile(r"\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}:\d{2}(\.\d{1,7})?")
NUMBER_CURSOR = re.compile(r"-?\d{1,19}")
# A whole number as a sample writes it, to look one up.
WHOLE_NUMBER = re.compile(r"-?\d{1,18}")


class DatabaseError(OwnError):
    """Something went wrong with a database, in Sepia's own words: never the login, and never what the database said,
    which can quote the user, the host or a value."""


@dataclass
class Login:
    host: str
    port: int
    user: str
    password: str
    database: str

    @property
    def local(self) -> bool:
        return self.host in LOCAL


def _off_limits_ip(ip) -> bool:
    if isinstance(ip, ipaddress.IPv6Address) and ip.ipv4_mapped:
        ip = ip.ipv4_mapped
    return ip.is_link_local or ip.is_unspecified or ip.is_multicast or str(ip) in ("255.255.255.255", "100.100.100.200", "fd00:ec2::254")


def off_limits(host: str, port: int) -> bool:
    """Whether a host is a cloud's metadata service or an address no database has: by its name, its address, or what
    its name resolves to now. A name that can't be looked up isn't, since nothing can reach it anyway."""
    name = host.strip("[]").rstrip(".").lower()
    if name in METADATA_NAMES:
        return True
    try:
        found = [ipaddress.ip_address(name)]
    except ValueError:
        try:
            found = [ipaddress.ip_address(str(info[4][0]).split("%")[0]) for info in socket.getaddrinfo(name, port, proto=socket.IPPROTO_TCP)]
        except (OSError, ValueError, UnicodeError):
            return False
    return any(_off_limits_ip(ip) for ip in found)


def read_login(dsn: str, scheme: str, default_port: int, what: str) -> Login:
    """A login's parts, checked before anything is sent. What's wrong with one is said without quoting it."""
    parts = urllib.parse.urlsplit(dsn.strip())
    if parts.scheme != scheme:
        raise DatabaseError(f"the login is a {scheme}:// address, such as {scheme}://USER:PASSWORD@HOST/DATABASE")
    host = (parts.hostname or "").lower()
    if not host or not re.fullmatch(r"[a-z0-9.\-_:]+", host) or len(host) > 255:
        raise DatabaseError("the login names no host that can be read")
    try:
        port = parts.port or default_port
    except ValueError:
        raise DatabaseError("the login's port isn't a number") from None
    if parts.query or parts.fragment:
        raise DatabaseError("the login takes nothing after its database's name")
    if off_limits(host, port):
        raise DatabaseError(f"the login's host isn't a database Sepia may reach: it's a cloud's metadata service, or an address no {what} has")
    if host in LOCAL and os.environ.get(ALLOW_LOCAL, "").strip() != "1":
        raise DatabaseError(f"a {what} on this machine needs SEPIA_ALLOW_LOCAL_SERVICES=1 where Sepia runs. Otherwise give its host on the network")
    # In production, a private address only once it's pinned for this source.
    try:
        reach(host, port, f"the {what}")
    except OwnError as e:
        raise DatabaseError(str(e)) from None
    user = urllib.parse.unquote(parts.username or "")
    password = urllib.parse.unquote(parts.password or "")
    database = urllib.parse.unquote(parts.path.lstrip("/"))
    if not user or not database or "/" in database:
        raise DatabaseError(f"the login needs a user and one database, as {scheme}://USER:PASSWORD@HOST/DATABASE")
    for part in (user, password, database):
        if any(not c.isprintable() for c in part) or "\x00" in part:
            raise DatabaseError("the login holds characters a login can't. Check it was copied whole")
    return Login(host, port, user, password, database)


class SqlDatabase(Connector):
    """A database read through its own catalog. Each database says how it connects, quotes a name, lists its tables,
    reads a column of each kind, and limits a sample."""

    # What a database's driver calls a parameter in a query.
    placeholder = "%s"
    # A name for the database, in what this says.
    what = "database"

    def __init__(self, dsn: str):
        self.login = self._read_login(dsn)
        # Reading only what changed: the column that grows on every change, the last value read, and where the next
        # read starts.
        self.track: str | None = None
        self.since: str | None = None
        self.high_water: str | None = None
        self._found: list[Entity] | None = None

    @abstractmethod
    def _read_login(self, dsn: str) -> Login: ...

    @abstractmethod
    def _connect(self):
        """An open connection, encrypted, read-only where the database has that. Failing to connect raises a
        `DatabaseError` in Sepia's own words."""

    @abstractmethod
    def quote(self, name: str) -> str: ...

    @abstractmethod
    def _catalog(self, conn) -> tuple[list, list, list]:
        """The tables' columns, `(schema, table, column, type, nullable)`, their primary keys, `(schema, table, column)`
        in order, and their foreign keys, `(schema, table, name, column, to_schema, to_table, to_column)` in order."""

    @abstractmethod
    def _select(self, column: Column) -> str | None:
        """How a column is read, so its value comes as its Parquet type, or none when it can't be read at all."""

    @abstractmethod
    def _arrow(self, column: Column): ...

    @abstractmethod
    def _highest(self, table: str, column: Column) -> str: ...

    @abstractmethod
    def _limited(self, select: str, table: str, where: str, limit: int | None) -> str: ...

    def _spread(self, select: str, entity: Entity, conn) -> tuple[str, list] | None:
        """A query for a sample from all over a table that holds more than one, or none to read it from its start."""
        return None

    @abstractmethod
    def _can_write(self, conn) -> bool: ...

    @abstractmethod
    def _who(self, conn) -> tuple[str, str]: ...

    # Kinds of column a binding can read changes by.
    time_types: tuple[str, ...] = ()
    number_types: tuple[str, ...] = ()

    def check(self) -> dict:
        conn = self._connect()
        try:
            user, database = self._who(conn)
            return {"ok": True, "user": user, "database": database, "read_only": not self._can_write(conn), "encrypted": True}
        except OwnError:
            raise
        except Exception as e:
            raise DatabaseError(f"the {self.what} answered, but couldn't say what the login may do ({type(e).__name__})") from None
        finally:
            conn.close()

    def discover(self) -> list[Entity]:
        if self._found is not None:
            return self._found
        conn = self._connect()
        try:
            columns, keys, foreign = self._catalog(conn)
        except OwnError:
            raise
        except Exception as e:
            raise DatabaseError(f"the {self.what}'s tables couldn't be listed ({type(e).__name__}). Check the login may read them") from None
        finally:
            conn.close()
        entities: dict[tuple[str, str], Entity] = {}
        for schema, table, name, data_type, nullable in columns:
            entity = entities.setdefault((schema, table), Entity(schema, table, [], []))
            entity.columns.append(Column(name, data_type, bool(nullable)))
        for schema, table, name in keys:
            if (schema, table) in entities:
                entities[(schema, table)].keys.append(name)
        links: dict[tuple, dict] = {}
        for schema, table, constraint, name, to_schema, to_table, to_name in foreign:
            if (schema, table) in entities:
                link = links.setdefault((schema, table, constraint), {"columns": [], "to": f"{to_schema}.{to_table}", "to_columns": []})
                link["columns"].append(name)
                link["to_columns"].append(to_name)
        for (schema, table, _), link in links.items():
            entities[(schema, table)].foreign_keys.append(link)
        self._found = list(entities.values())
        return self._found

    def _found_entity(self, schema: str, name: str) -> Entity:
        """A table as the database's catalog lists it, or nothing: a name that isn't one of its tables is never put in
        a query."""
        entity = next((e for e in self.discover() if e.schema == schema and e.name == name), None)
        if entity is None:
            raise LookupError(f"{schema}.{name} isn't one of the {self.what}'s tables")
        return entity

    def read(self, schema: str, name: str, out: Path) -> int:
        return self.read_entity(self._found_entity(schema, name), out)

    def _table(self, entity: Entity) -> str:
        return f"{self.quote(entity.schema)}.{self.quote(entity.name)}"

    def _cursor_value(self, column: Column, value: str):
        """A cursor as a parameter of its column's kind, or an expired cursor when it isn't one this connector wrote."""
        from .base import CursorExpired

        if column.type in self.number_types:
            if not NUMBER_CURSOR.fullmatch(value):
                raise CursorExpired(f"the cursor isn't one the {self.what} connector wrote for {column.name}, so the table is read whole")
            return int(value)
        if not TIME_CURSOR.fullmatch(value):
            raise CursorExpired(f"the cursor isn't one the {self.what} connector wrote for {column.name}, so the table is read whole")
        return value.replace(" ", "T")

    def read_entity(self, entity: Entity, out: Path) -> int:
        import pyarrow as pa
        import pyarrow.parquet as pq

        readable = [(c, self._select(c)) for c in entity.columns]
        readable = [(c, s) for c, s in readable if s is not None]
        if not readable:
            raise DatabaseError(f"{entity.schema}.{entity.name} has no column Sepia can read")
        fields = [pa.field(c.name, self._arrow(c)) for c, _ in readable]
        arrow_schema = pa.schema(fields)
        table = self._table(entity)
        conditions: list[str] = []
        params: list = []
        conn = self._connect()
        try:
            if self.track:
                column = next((c for c in entity.columns if c.name == self.track), None)
                if column is None:
                    raise LookupError(f"{entity.schema}.{entity.name} has no column {self.track}")
                if column.type not in self.time_types + self.number_types:
                    raise DatabaseError(f"{self.track} can't be read by what changed: track a time set on every change, such as updated_at, or a key that only grows")
                since = self._cursor_value(column, self.since) if self.since is not None else None
                quoted = self.quote(column.name)
                with_cursor = conn.cursor()
                try:
                    self._run(with_cursor, self._highest(table, column), [])
                    found = with_cursor.fetchone()
                finally:
                    with_cursor.close()
                self.high_water = None if not found or found[0] is None else str(found[0])
                if self.high_water is not None:
                    # A whole read keeps a row whose column isn't set yet, though a read of changes can't find it.
                    unset = f" OR {quoted} IS NULL" if since is None else ""
                    conditions.append(f"({quoted} <= {self._param(column)}{unset})")
                    params.append(self._cursor_value(column, self.high_water))
                if since is not None:
                    conditions.append(f"{quoted} > {self._param(column)}")
                    params.append(since)
            where = " WHERE " + " AND ".join(conditions) if conditions else ""
            select = ", ".join(s for _, s in readable)
            query = self._limited(select, table, where, self.limit)
            spread = self._from_all_over(select, entity, conn) if self.limit is not None and not conditions else None
            out.parent.mkdir(parents=True, exist_ok=True)
            rows = 0
            cursor = self._streaming(conn)
            try:
                try:
                    self._run(cursor, *(spread or (query, params)))
                except Exception:
                    if spread is None:
                        raise
                    # A server that won't sample is still read from the table's start.
                    self.about.pop((entity.schema, entity.name), None)
                    self._run(cursor, query, params)
                with pq.ParquetWriter(out, arrow_schema, compression="zstd") as writer:
                    while batch := cursor.fetchmany(BATCH_ROWS):
                        columns = list(zip(*batch))
                        arrays = [pa.array(list(col), type=field.type) for col, field in zip(columns, fields)]
                        writer.write_table(pa.Table.from_arrays(arrays, schema=arrow_schema))
                        rows += len(batch)
            finally:
                cursor.close()
            return rows
        except (OwnError, LookupError):
            raise
        except Exception as e:
            raise DatabaseError(f"{entity.schema}.{entity.name} couldn't be read ({type(e).__name__}). Check the login may read it") from None
        finally:
            conn.close()

    def _from_all_over(self, select: str, entity: Entity, conn) -> tuple[str, list] | None:
        try:
            return self._spread(select, entity, conn)
        except Exception:
            return None

    # How many values one query looks up.
    looked_up = 1000

    def holds(self, schema: str, name: str, column: str, values: list[str]) -> list[str] | None:
        entity = self._found_entity(schema, name)
        held = next((c for c in entity.columns if c.name == column), None)
        if held is None:
            return None
        whole = held.type in self.number_types
        wanted = {str(int(v)): int(v) for v in values if WHOLE_NUMBER.fullmatch(v)} if whole else {v: v for v in values}
        found: list[str] = []
        conn = self._connect()
        try:
            cursor = conn.cursor()
            try:
                keys = list(wanted.values())
                for start in range(0, len(keys), self.looked_up):
                    some = keys[start:start + self.looked_up]
                    marks = ", ".join([self.placeholder] * len(some))
                    self._run(cursor, f"SELECT DISTINCT {self.quote(column)} FROM {self._table(entity)} WHERE {self.quote(column)} IN ({marks})", some)
                    found.extend(str(r[0]) for r in cursor.fetchall())
            finally:
                cursor.close()
        finally:
            conn.close()
        return [v for v in found if v in wanted]

    def total(self, entity: Entity, rows: int) -> int | None:
        """Counting a table that didn't fit in a sample can take a long time, so this is the database's own count of its
        rows, which may be an estimate."""
        about = getattr(self, "about", {}).get((entity.schema, entity.name))
        if about:
            return max(about, rows + 1)
        if self.limit is None or rows < self.limit:
            return rows
        conn = self._connect()
        try:
            return self._holds(entity, conn)
        finally:
            conn.close()

    @abstractmethod
    def _holds(self, entity: Entity, conn) -> int | None:
        """How many rows the database says a table has, without counting them."""

    def _streaming(self, conn):
        """A cursor that reads rows as they're fetched, rather than all at once."""
        return conn.cursor()

    def _param(self, column: Column) -> str:
        """Where a value for a column goes in a query."""
        return self.placeholder

    def _run(self, cursor, query: str, params: list):
        """Runs a query with its values as parameters, never in its text."""
        cursor.execute(query, params) if params else cursor.execute(query)
