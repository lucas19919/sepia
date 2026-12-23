"""The SQL connector type, for Postgres sources."""

import re
from pathlib import Path
from zoneinfo import ZoneInfo

import psycopg
from psycopg.conninfo import conninfo_to_dict
import pyarrow as pa
import pyarrow.parquet as pq

from .base import TIME, Column, Connector, Entity, OwnError, reach

BATCH_ROWS = 50_000

# Source types that Parquet holds as they are. Anything else is read as text, so an unusual type can't
# break a sync, and the binding decides what to do with it.
ARROW_TYPES = {
    "smallint": pa.int16(),
    "integer": pa.int32(),
    "bigint": pa.int64(),
    "boolean": pa.bool_(),
    "real": pa.float32(),
    "double precision": pa.float64(),
    "numeric": pa.decimal128(38, 10),
    "date": pa.date32(),
    "timestamp without time zone": TIME,
    "timestamp with time zone": TIME,
    "text": pa.string(),
    "character varying": pa.string(),
    "character": pa.string(),
}


def _quote(name: str) -> str:
    return '"' + name.replace('"', '""') + '"'


def _zone(timezone: str) -> str:
    """A zone name Postgres and Python both know, checked before it goes anywhere near SQL."""
    if not re.fullmatch(r"[A-Za-z][A-Za-z0-9_+\-]*(/[A-Za-z0-9_+\-]+)*", timezone):
        raise ValueError(f"{timezone!r} isn't a time zone")
    ZoneInfo(timezone)
    return timezone


class PostgresError(OwnError):
    """Something went wrong with a Postgres database, in Sepia's own words: never the login, and never what the
    database said, which can quote the user or the host."""


class Postgres(Connector):
    def __init__(self, dsn: str, timezone: str = "UTC"):
        self.dsn = dsn
        # In production, a private address only once it's pinned for this source. This machine, and a socket's
        # folder, are as they were.
        try:
            given = conninfo_to_dict(dsn)
        except psycopg.ProgrammingError:
            given = {}
        host = str(given.get("host") or "")
        if host and not host.startswith("/") and "," not in host and host not in ("localhost", "127.0.0.1", "::1"):
            port = str(given.get("port") or "5432")
            reach(host, int(port) if port.isdigit() else 5432, "the database")
        # A timestamp with no zone is in the source's zone, so it's read as UTC. One with a zone is already exact.
        self.timezone = _zone(timezone)
        # Reading only what changed: the column that grows on every change, the last value read, and where the next
        # read starts.
        self.track: str | None = None
        self.since: str | None = None
        self.high_water: str | None = None

    def check(self) -> dict:
        try:
            conn = psycopg.connect(self.dsn)
        except psycopg.OperationalError as e:
            # A login typed in Build's Connect asks for TLS, and psycopg's words for a database that doesn't take it
            # quote its address, so only which thing it was is said.
            if "does not support SSL" in str(e):
                raise PostgresError("the database doesn't take TLS, and the login asks for it") from None
            raise
        with conn:
            user, database, read_only = conn.execute(
                "select current_user, current_database(), current_setting('default_transaction_read_only')"
            ).fetchone()
        return {"ok": True, "user": user, "database": database, "read_only": read_only == "on"}

    def discover(self) -> list[Entity]:
        with psycopg.connect(self.dsn) as conn:
            columns = conn.execute(
                """
                select c.table_schema, c.table_name, c.column_name, c.data_type, c.is_nullable = 'YES'
                from information_schema.columns c
                join information_schema.tables t using (table_schema, table_name)
                where t.table_type = 'BASE TABLE'
                  and c.table_schema not in ('pg_catalog', 'information_schema')
                order by 1, 2, c.ordinal_position
                """
            ).fetchall()
            keys = conn.execute(
                """
                select k.table_schema, k.table_name, k.column_name
                from information_schema.table_constraints c
                join information_schema.key_column_usage k using (constraint_schema, constraint_name)
                where c.constraint_type = 'PRIMARY KEY'
                order by k.table_schema, k.table_name, k.ordinal_position
                """
            ).fetchall()
            foreign_keys = conn.execute(
                """
                select n.nspname, c.relname, array_agg(a.attname::text order by k.ord), fn.nspname, f.relname, array_agg(fa.attname::text order by k.ord)
                from pg_constraint con
                join pg_class c on c.oid = con.conrelid
                join pg_namespace n on n.oid = c.relnamespace
                join pg_class f on f.oid = con.confrelid
                join pg_namespace fn on fn.oid = f.relnamespace
                cross join lateral unnest(con.conkey, con.confkey) with ordinality as k(col, fcol, ord)
                join pg_attribute a on a.attrelid = con.conrelid and a.attnum = k.col
                join pg_attribute fa on fa.attrelid = con.confrelid and fa.attnum = k.fcol
                where con.contype = 'f'
                group by con.oid, n.nspname, c.relname, fn.nspname, f.relname
                order by 1, 2, con.oid
                """
            ).fetchall()
        entities: dict[tuple[str, str], Entity] = {}
        for schema, table, name, data_type, nullable in columns:
            entity = entities.setdefault((schema, table), Entity(schema, table, [], []))
            entity.columns.append(Column(name, data_type, nullable))
        for schema, table, name in keys:
            if (schema, table) in entities:
                entities[(schema, table)].keys.append(name)
        for schema, table, names, to_schema, to_table, to_names in foreign_keys:
            if (schema, table) in entities:
                entities[(schema, table)].foreign_keys.append({"columns": names, "to": f"{to_schema}.{to_table}", "to_columns": to_names})
        return list(entities.values())

    def read(self, schema: str, name: str, out: Path) -> int:
        entity = next((e for e in self.discover() if e.schema == schema and e.name == name), None)
        if entity is None:
            raise LookupError(f"{schema}.{name} doesn't exist")
        return self.read_entity(entity, out)

    def read_entity(self, entity: Entity, out: Path) -> int:
        fields = [pa.field(c.name, ARROW_TYPES.get(c.type, pa.string())) for c in entity.columns]
        arrow_schema = pa.schema(fields)
        # A type Parquet doesn't hold directly is read as text.
        select = ", ".join(self._column(c) for c in entity.columns)
        table = f"{_quote(entity.schema)}.{_quote(entity.name)}"
        query = f"SELECT {select} FROM {table}"
        params: list[str] = []
        if self.track:
            if self.track not in {c.name for c in entity.columns}:
                raise LookupError(f"{entity.schema}.{entity.name} has no column {self.track}")
            column = _quote(self.track)
            # The highest value is taken first, and only rows up to it are read. A row that changes while this
            # reads goes past it, so the next read finds it instead of it slipping between the two.
            with psycopg.connect(self.dsn) as conn:
                self.high_water = conn.execute(f"SELECT max({column})::text FROM {table}").fetchone()[0]
            conditions = []
            if self.high_water is not None:
                conditions.append(f"{column} <= %s")
                params.append(self.high_water)
            if self.since is not None:
                conditions.append(f"{column} > %s")
                params.append(self.since)
            if conditions:
                query += " WHERE " + " AND ".join(conditions)
        if self.limit is not None:
            query += f" LIMIT {int(self.limit)}"
        rows = 0
        out.parent.mkdir(parents=True, exist_ok=True)
        with psycopg.connect(self.dsn) as conn, conn.cursor(name="sepia_read") as cursor:
            cursor.itersize = BATCH_ROWS
            cursor.execute(query, params or None)
            with pq.ParquetWriter(out, arrow_schema, compression="zstd") as writer:
                while batch := cursor.fetchmany(BATCH_ROWS):
                    columns = list(zip(*batch))
                    arrays = [pa.array(col, type=field.type) for col, field in zip(columns, fields)]
                    writer.write_table(pa.Table.from_arrays(arrays, schema=arrow_schema))
                    rows += len(batch)
        return rows

    def _column(self, c) -> str:
        name = _quote(c.name)
        if c.type not in ARROW_TYPES:
            return f"{name}::text AS {name}"
        if c.type == "timestamp without time zone" and self.timezone.upper() != "UTC":
            return f"(({name} AT TIME ZONE '{self.timezone}') AT TIME ZONE 'UTC') AS {name}"
        return name

    def total(self, entity: Entity, rows: int) -> int | None:
        """Counting a table that didn't fit in a sample can take a long time, so this is Postgres's own estimate."""
        if self.limit is None or rows < self.limit:
            return rows
        with psycopg.connect(self.dsn) as conn:
            found = conn.execute("select reltuples::bigint from pg_class where oid = %s::regclass", [f"{_quote(entity.schema)}.{_quote(entity.name)}"]).fetchone()
        return found[0] if found and found[0] > 0 else None
