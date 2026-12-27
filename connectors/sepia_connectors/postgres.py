"""The SQL connector type, for Postgres sources."""

import decimal
import re
from contextlib import contextmanager
from pathlib import Path
from zoneinfo import ZoneInfo

import psycopg
from psycopg.conninfo import conninfo_to_dict
import pyarrow as pa
import pyarrow.parquet as pq

from .base import TIME, Column, Connector, Entity, OwnError, reach

BATCH_ROWS = 50_000
# A table up to this many pages is counted, and a larger one's rows are worked out from this many.
COUNTED_PAGES = 1000
# More rows than a page can hold.
ROWS_ON_A_PAGE = 300
WHOLE_NUMBER = re.compile(r"-?\d{1,18}")
# How values are looked up in a column, by its type, and which it could hold.
LOOKED_UP = {
    "smallint": ("bigint", WHOLE_NUMBER),
    "integer": ("bigint", WHOLE_NUMBER),
    "bigint": ("bigint", WHOLE_NUMBER),
    "numeric": ("numeric", WHOLE_NUMBER),
    "text": ("text", None),
    "character varying": ("text", None),
    "character": ("bpchar", None),
    "uuid": ("uuid", re.compile(r"[0-9a-fA-F]{8}(-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}")),
}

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


def _numbers(values, name: str) -> list:
    """A numeric column's values as Parquet holds them, which is to ten decimals. Postgres keeps as many as a sum came
    out with, and a number that isn't one, such as NaN, which is read as nothing."""
    to = decimal.Decimal(1).scaleb(-10)
    exact = decimal.Context(prec=38)
    try:
        return [v.quantize(to, context=exact) if v is not None and v.is_finite() else None for v in values]
    except decimal.InvalidOperation:
        raise PostgresError(f"the column {name} holds a number with more than 28 digits before its decimal point, so its table wasn't read. Correct it in the database, or give Sepia a view that leaves it out") from None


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
        self._kept: psycopg.Connection | None = None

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

    def sample(self, out_dir: Path, limit: int, only: set[str] | None = None) -> list[dict]:
        # One connection for all of it, since a system can have hundreds of tables.
        with psycopg.connect(self.dsn) as conn:
            self._kept = conn
            try:
                return super().sample(out_dir, limit, only)
            finally:
                self._kept = None

    @contextmanager
    def _connected(self):
        """A connection to read with: the one a sample keeps, or one of its own."""
        if self._kept is None:
            with psycopg.connect(self.dsn) as conn:
                yield conn
            return
        # Each table in its own transaction, so one that can't be read doesn't stop the rest.
        with self._kept.transaction():
            yield self._kept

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
            if not self.track and (percent := self.share(entity, self._holds(entity))) is not None:
                # From all over the table, by its pages, and the same ones each time.
                query += f" TABLESAMPLE SYSTEM ({percent:.6f}) REPEATABLE (1) LIMIT {2 * int(self.limit)}"
            else:
                query += f" LIMIT {int(self.limit)}"
        rows = 0
        out.parent.mkdir(parents=True, exist_ok=True)
        with self._connected() as conn, conn.cursor(name="sepia_read") as cursor:
            cursor.itersize = BATCH_ROWS
            cursor.execute(query, params or None)
            with pq.ParquetWriter(out, arrow_schema, compression="zstd") as writer:
                while batch := cursor.fetchmany(BATCH_ROWS):
                    columns = list(zip(*batch))
                    arrays = [self._array(col, field) for col, field in zip(columns, fields)]
                    writer.write_table(pa.Table.from_arrays(arrays, schema=arrow_schema))
                    rows += len(batch)
        return rows

    def _array(self, values, field: pa.Field) -> pa.Array:
        try:
            return pa.array(values, type=field.type)
        except pa.ArrowInvalid:
            if not pa.types.is_decimal(field.type):
                raise
            return pa.array(_numbers(values, field.name), type=field.type)

    def _column(self, c) -> str:
        name = _quote(c.name)
        if c.type not in ARROW_TYPES:
            return f"{name}::text AS {name}"
        if c.type == "timestamp without time zone" and self.timezone.upper() != "UTC":
            return f"(({name} AT TIME ZONE '{self.timezone}') AT TIME ZONE 'UTC') AS {name}"
        return name

    def total(self, entity: Entity, rows: int) -> int | None:
        about = getattr(self, "about", {}).get((entity.schema, entity.name))
        if about:
            return max(about, rows + 1)
        return rows if self.limit is None or rows < self.limit else self._holds(entity) or rows

    def _holds(self, entity: Entity) -> int:
        """About how many rows a table has, or 0 for one that can't hold more than a sample. Counting a large one can take
        a long time, so past a few megabytes it's worked out from the rows on some of its pages, which is right even where
        Postgres hasn't looked at it yet."""
        table = f"{_quote(entity.schema)}.{_quote(entity.name)}"
        with self._connected() as conn:
            pages = conn.execute("select pg_relation_size(%s::regclass) / current_setting('block_size')::int", [table]).fetchone()[0]
            if pages * ROWS_ON_A_PAGE <= self.limit:
                return 0
            if pages <= COUNTED_PAGES:
                return conn.execute(f"SELECT count(*) FROM {table}").fetchone()[0]
            percent = 100 * COUNTED_PAGES / pages
            some = conn.execute(f"SELECT count(*) FROM {table} TABLESAMPLE SYSTEM ({percent:.6f}) REPEATABLE (1)").fetchone()[0]
        return round(some * 100 / percent)

    def holds(self, schema: str, name: str, column: str, values: list[str]) -> list[str] | None:
        entity = next((e for e in self.discover() if e.schema == schema and e.name == name), None)
        held = next((c for c in entity.columns if c.name == column), None) if entity else None
        # As the column's own type, so its index is used, and only for values it could hold.
        cast, fits = LOOKED_UP.get(held.type, (None, None)) if held else (None, None)
        if cast is None:
            return None
        wanted = [v for v in values if fits is None or fits.fullmatch(v)]
        quoted = _quote(column)
        with psycopg.connect(self.dsn) as conn:
            conn.execute("SET statement_timeout = '60s'")
            rows = conn.execute(f"SELECT DISTINCT {quoted}::text FROM {_quote(schema)}.{_quote(name)} WHERE {quoted} = ANY(%s::{cast}[])", [wanted]).fetchall()
        # A fixed-length column's spaces at the end say nothing.
        found = {r[0].rstrip() for r in rows}
        return [v for v in wanted if v.rstrip() in found]
