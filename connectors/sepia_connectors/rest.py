"""What REST connectors share: asking for JSON, retrying politely, sending writes, and writing rows to Parquet."""

import http.client
import itertools
import json
import re
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass
from datetime import date, datetime, timedelta, timezone
from pathlib import Path

from .base import ATTEMPTS, OPENER, TIME_NAME, Column, Connector, CursorExpired, Entity, OwnError, Policy, RateLimiter, arrow_type, backoff, call, path_part, reach, sleep

BATCH_ROWS = 10_000


class RestError(OwnError):
    """A request failed. It holds what the service said, and never the login."""


def check_base_url(url: str) -> str:
    """A login only goes over TLS, except to this machine, where the test servers run, and there only with
    SEPIA_ALLOW_LOCAL_SERVICES=1."""
    parts = urllib.parse.urlsplit(url)
    local = parts.hostname in ("localhost", "127.0.0.1")
    if parts.scheme != "https" and not (parts.scheme == "http" and local):
        raise RestError("the address has to use https")
    # In production, a private address only once it's pinned for this source.
    try:
        reach(parts.hostname or "", parts.port or (443 if parts.scheme == "https" else 80), "the system")
    except OwnError as e:
        raise RestError(str(e)) from None
    return f"{parts.scheme}://{parts.netloc}"


def request_json(url: str, headers: dict, params: list[tuple[str, str]] | None = None, data: bytes | None = None, *,
                 limiter: RateLimiter | None = None, policy: Policy | None = None) -> dict:
    """Asks for JSON. It waits and asks again while the service is busy, with backoff (`base.call`), never follows a
    redirect, and gives up on anything else, saying what the service said."""
    if params:
        url = f"{url}?{urllib.parse.urlencode(params)}"
    p = policy or Policy()
    reply = call(url, "POST" if data is not None else "GET", headers, data, attempts=p.max_attempts, first_wait=p.first_wait, longest_wait=p.longest_wait, limiter=limiter)
    if reply.status >= 300:
        raise RestError(f"{reply.status} {_said(reply.status, reply.body)}")
    try:
        return json.loads(reply.body or b"{}")
    except ValueError:
        raise RestError("the service answered with something that isn't JSON") from None


def send(url: str, headers: dict, data: bytes, method: str = "POST", *, limiter: RateLimiter | None = None, policy: Policy | None = None) -> dict:
    """Sends one write, and says what became of it. A service that says no has changed nothing, and one that's
    busy hasn't started. Anything else may have happened, and it's for the outbox to decide what to do next."""
    p = policy or Policy()
    tries = max(1, p.max_attempts)
    last = ""
    for attempt in range(tries):
        if limiter is not None:
            limiter.acquire()
        request = urllib.request.Request(url, headers=headers, data=data, method=method)
        try:
            with OPENER.open(request, timeout=60) as response:
                body = response.read()
        except urllib.error.HTTPError as e:
            last = f"{e.code} {_message(e)}"
            if e.code == 429:
                sleep(min(backoff(attempt, e.headers.get("Retry-After") if e.headers else None, first_wait=p.first_wait, longest_wait=p.longest_wait), 30))
                continue
            if e.code in (408, 409, 425) or e.code >= 500:
                return {"outcome": "unsure", "message": last}
            return {"outcome": "rejected", "message": last}
        except (OSError, http.client.HTTPException) as e:
            return {"outcome": "unsure", "message": f"{type(e).__name__}: {e}"}
        try:
            return {"outcome": "done", "result": json.loads(body or b"{}")}
        except ValueError:
            return {"outcome": "done", "result": {}}
    return {"outcome": "rejected", "message": f"It kept saying it's busy, so nothing was done: {last}"}


def _message(error: urllib.error.HTTPError) -> str:
    """The service's own explanation, if it gave one."""
    try:
        return _said(error.code, error.read(), str(error.reason))
    except OSError:
        return str(error.reason)


def _said(status: int, raw: bytes, reason: str | None = None) -> str:
    """What a service said with an error status, from its JSON, or the status's own name."""
    reason = reason or http.client.responses.get(status, "")
    try:
        body = json.loads(raw)
    except ValueError:
        return reason
    if isinstance(body, list) and body:
        body = body[0]
    if isinstance(body, dict):
        inner = body.get("error")
        if isinstance(inner, dict):
            return str(inner.get("message", reason))
        return str(body.get("message") or body.get("error_description") or reason)
    return reason


@dataclass
class Field:
    """One column of an entity: its type by the name pyarrow writes it with, such as `string`, and `path`, where its
    value sits in a record, by dotted keys."""

    name: str
    type: str
    path: str | None = None


def _to_timestamp(value):
    """A time as plain UTC."""
    if isinstance(value, (int, float)):
        when = datetime.fromtimestamp(value, tz=timezone.utc)
    else:
        when = datetime.fromisoformat(str(value).replace("Z", "+00:00").replace("+0000", "+00:00"))
    return when.astimezone(timezone.utc).replace(tzinfo=None)


def _convert(value, ty: str):
    """Fits a JSON value to its column. Nested values are kept as JSON text, for a binding to read."""
    if value is None:
        return None
    if ty == TIME_NAME:
        return _to_timestamp(value)
    if ty == "date32[day]":
        return date.fromisoformat(str(value)[:10])
    if ty == "string":
        return value if isinstance(value, str) else json.dumps(value)
    return value


def _pick(record: dict, path: str):
    value = record
    for part in path.split("."):
        if not isinstance(value, dict):
            return None
        value = value.get(part)
    return value


def write_rows(rows, fields: list[Field], out: Path, limit: int | None = None) -> int:
    """Writes records to Parquet, in batches, so a big entity doesn't fill memory. It stops asking at `limit`."""
    import pyarrow as pa
    import pyarrow.parquet as pq

    schema = pa.schema([pa.field(f.name, arrow_type(f.type)) for f in fields])
    out.parent.mkdir(parents=True, exist_ok=True)
    count = 0
    batch = []

    def flush(writer):
        columns = [pa.array([_convert(_pick(r, f.path or f.name), f.type) for r in batch], type=arrow_type(f.type)) for f in fields]
        writer.write_table(pa.Table.from_arrays(columns, schema=schema))
        batch.clear()

    with pq.ParquetWriter(out, schema, compression="zstd") as writer:
        for row in itertools.islice(rows, limit):
            batch.append(row)
            count += 1
            if len(batch) >= BATCH_ROWS:
                flush(writer)
        if batch:
            flush(writer)
    return count


# Reading what changed from a system whose search is a little behind its records: each read starts a few minutes before
# the last one's newest change, and a record read twice is only written over.
OVERLAP = timedelta(minutes=5)
CURSOR = re.compile(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z")


class Newest:
    """The newest change a read has seen, and so where the next one starts: never later than when this one did, since
    what changes meanwhile may not have been read."""

    def __init__(self, cursor: str | None, what: str):
        if cursor is not None and not CURSOR.fullmatch(cursor):
            raise CursorExpired(f"the cursor isn't one {what}'s connector wrote, so the table is read whole")
        self.since = _to_timestamp(cursor) if cursor else None
        self.seen = self.since
        self.started = datetime.now(timezone.utc).replace(tzinfo=None)

    def see(self, rows, column: str):
        for row in rows:
            if row.get(column):
                when = _to_timestamp(row[column])
                self.seen = max(self.seen or when, when)
            yield row

    def cursor(self) -> str | None:
        """To the millisecond, in UTC."""
        if self.seen is None:
            return None
        when = min(self.seen, self.started)
        return when.strftime("%Y-%m-%dT%H:%M:%S.") + f"{when.microsecond // 1000:03d}Z"


def listed(values) -> str | None:
    """Several values in one column, such as a record's tags."""
    return "; ".join(str(v) for v in values or [] if v not in (None, "")) or None


# A system described by its own profile, rather than one this package knows.

DECLARED_SCHEMA = "api"
DECLARED_PAGE = 100

# Each kind a profile declares, as the type its column is written with.
TYPES = {
    "string": "string",
    "text": "string",
    "integer": "int64",
    "decimal": "double",
    "boolean": "bool",
    "date": "date32[day]",
    "timestamp": TIME_NAME,
}


def load_profile(path: str) -> dict:
    import yaml

    with open(path, encoding="utf8") as f:
        profile = yaml.safe_load(f) or {}
    if not isinstance(profile, dict):
        raise RestError("the profile isn't a mapping")
    return profile


class Declared(Connector):
    """A REST system its own profile describes. The login is `https://HOST/base?key=...`, the key a bearer token.
    A profile's `rest: entities: <name>: { path, key, fields }` is read as `api.<name>`, by `?limit=&offset=`, from
    `{"data": [...], "has_more": true}`. An operation's `rest: { method, path }` sends its parameters as JSON, with
    `{names}` in the path filled from them, and the idempotency key in `Idempotency-Key`."""

    policy = Policy(rate_per_second=10, burst=5, max_attempts=5, incremental=True)

    def __init__(self, dsn: str, profile: dict):
        self.base = check_base_url(dsn)
        query = urllib.parse.parse_qs(urllib.parse.urlsplit(dsn).query)
        self.key = query.get("key", [""])[0]
        if self.key and not re.fullmatch(r"[\w.-]+", self.key):
            raise RestError("the key holds characters a key can't, so it wasn't used")
        rest = profile.get("rest") or {}
        self.prefix = "/" + str(rest.get("base_path", "")).strip("/") if rest.get("base_path") else ""
        self.entities = rest.get("entities") or {}
        self.operations = {name: (op or {}).get("rest") for name, op in (profile.get("operations") or {}).items()}

    def _headers(self) -> dict:
        return {"Authorization": f"Bearer {self.key}"} if self.key else {}

    def _url(self, path: str) -> str:
        return f"{self.base}{self.prefix}/{str(path).lstrip('/')}"

    def _fields(self, name: str) -> list[Field]:
        declared = self.entities[name].get("fields") or {}
        fields = []
        for field, kind in declared.items():
            if kind not in TYPES:
                raise RestError(f"{name}.{field} has a type the connector doesn't know: {kind}")
            fields.append(Field(field, TYPES[kind]))
        return fields

    def check(self) -> dict:
        for name, entity in self.entities.items():
            request_json(self._url(entity["path"]), self._headers(), [("limit", "1")], limiter=self.limiter(), policy=self.policy)
            break
        return {"ok": True, "writes": sorted(name for name, op in self.operations.items() if op)}

    def discover(self) -> list[Entity]:
        out = []
        for name, entity in self.entities.items():
            key = entity.get("key", "id")
            columns = [Column(f.name, str(f.type), f.name != key) for f in self._fields(name)]
            out.append(Entity(DECLARED_SCHEMA, name, columns, [key]))
        return out

    def _records(self, name: str):
        offset = 0
        while True:
            page = request_json(self._url(self.entities[name]["path"]), self._headers(), [("limit", str(DECLARED_PAGE)), ("offset", str(offset))], limiter=self.limiter(), policy=self.policy)
            records = page.get("data", [])
            yield from records
            if not page.get("has_more") or not records:
                return
            offset += len(records)

    def read(self, schema: str, name: str, out: Path) -> int:
        if schema != DECLARED_SCHEMA or name not in self.entities:
            raise LookupError(f"{schema}.{name} doesn't exist")
        return write_rows(self._records(name), self._fields(name), out, self.limit)

    def write(self, operation: str, params: dict, key: str) -> dict:
        declared = self.operations.get(operation)
        if not declared:
            return {"outcome": "rejected", "message": f"the profile doesn't say where {operation} goes, so it wasn't sent"}
        method = str(declared.get("method", "POST")).upper()
        if method not in ("POST", "PUT", "PATCH"):
            return {"outcome": "rejected", "message": f"{operation} would be sent as {method}, which isn't a write"}
        values = dict(params)
        path = str(declared.get("path", ""))
        for name in re.findall(r"{(\w+)}", path):
            if name not in values:
                return {"outcome": "rejected", "message": f"{operation} needs {name}"}
            part = path_part(values.pop(name))
            if part is None:
                return {"outcome": "rejected", "message": f"{operation}'s {name} can't be . or .., so it wasn't sent"}
            path = path.replace(f"{{{name}}}", part)
        headers = {**self._headers(), "Content-Type": "application/json", "Idempotency-Key": key}
        return send(self._url(path), headers, json.dumps(values).encode(), method, limiter=self.limiter(), policy=self.policy)
