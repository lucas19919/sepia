"""HubSpot's CRM, through its API at api.hubapi.com: contacts, companies and deals.

The login is a private app's access token, alone or as `https://api.hubapi.com?token=...`, or a refresh token from
HubSpot's OAuth with the app's client, `https://api.hubapi.com?refresh_token=...&client_id=...&client_secret=...`,
traded at HubSpot's own token endpoint (`base.OAuth`). A login only ever goes to `api.hubapi.com`. A HubSpot on this
machine, such as the fake in tests/fakes/hubspot.py, is read only with SEPIA_ALLOW_LOCAL_SERVICES=1.

HubSpot keeps every property as text, so each is read as its column's type here. A contact's company is its primary
company, and a deal's company and contact its first associated ones, so a binding can link them.

Read by what changed, a binding tracks `hs_lastmodifieddate`, the time HubSpot last changed a record. A whole read notes
HubSpot's newest change first, so a change made while it reads comes again next time. The next read searches only for
records changed since. HubSpot's search stops at 10,000 results a query, so a longer one starts again from the newest
change it has read. A record that's archived goes from the table at the binding's next whole read.
"""

import json
import os
import re
import urllib.parse
from datetime import timezone
from pathlib import Path

from .base import TIME_NAME, Column, Connector, CursorExpired, Entity, OAuth, OwnError, call
from .rest import Field, _to_timestamp, write_rows

API = "https://api.hubapi.com"
HOST = "api.hubapi.com"
SCHEMA = "crm"
PAGE = 100
# HubSpot's search gives at most this many results for one query, however it's paged.
SEARCH_LIMIT = 10_000
ALLOW_LOCAL = "SEPIA_ALLOW_LOCAL_SERVICES"
LOCAL = ("localhost", "127.0.0.1", "::1")

# The one column a binding reads HubSpot's changes by.
TRACKED = "hs_lastmodifieddate"

# Each object: the property HubSpot's search filters a contact's or another record's last change by, the properties
# read, as columns with their types, and the objects whose first associated record becomes a column.
OBJECTS = {
    "contacts": {
        "modified": "lastmodifieddate",
        "fields": [
            Field("email", "string"),
            Field("firstname", "string"),
            Field("lastname", "string"),
            Field("phone", "string"),
            Field("company", "string"),
            Field("jobtitle", "string"),
            Field("lifecyclestage", "string"),
            Field("city", "string"),
            Field("country", "string"),
            Field("hubspot_owner_id", "string"),
            Field("company_id", "string", "associatedcompanyid"),
            Field("createdate", TIME_NAME),
        ],
        "associations": {},
    },
    "companies": {
        "modified": "hs_lastmodifieddate",
        "fields": [
            Field("name", "string"),
            Field("domain", "string"),
            Field("phone", "string"),
            Field("city", "string"),
            Field("country", "string"),
            Field("industry", "string"),
            Field("numberofemployees", "int64"),
            Field("annualrevenue", "double"),
            Field("lifecyclestage", "string"),
            Field("hubspot_owner_id", "string"),
            Field("createdate", TIME_NAME),
        ],
        "associations": {},
    },
    "deals": {
        "modified": "hs_lastmodifieddate",
        "fields": [
            Field("dealname", "string"),
            Field("amount", "double"),
            Field("dealstage", "string"),
            Field("pipeline", "string"),
            Field("closedate", TIME_NAME),
            Field("hubspot_owner_id", "string"),
            Field("createdate", TIME_NAME),
        ],
        "associations": {"company_id": "companies", "contact_id": "contacts"},
    },
}

# A cursor: a time in UTC, to the millisecond, as this connector writes it.
CURSOR = re.compile(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z")
# What a token, a client's id or a page's place may hold, so none can carry anything else into a header or address.
PLAIN = re.compile(r"[A-Za-z0-9._~-]+")


class HubSpotError(OwnError):
    """Something went wrong with HubSpot, in Sepia's own words. It never holds the login or what HubSpot said."""


def fields_of(name: str) -> list[Field]:
    """Every column of an object, in order: its id, its properties, its associations, and when it last changed."""
    spec = OBJECTS[name]
    return [Field("id", "string"), *spec["fields"], *(Field(column, "string") for column in spec["associations"]), Field(TRACKED, TIME_NAME, "_modified")]


def _local_allowed() -> bool:
    return os.environ.get(ALLOW_LOCAL, "").strip() == "1"


def pinned_base(address: str) -> str:
    """HubSpot's own address, or a HubSpot on this machine when local services are allowed. Any other host, a port on
    HubSpot's, a name or password in the address, or plain http to anywhere else, is refused without being repeated."""
    parts = urllib.parse.urlsplit(address.strip())
    host = (parts.hostname or "").lower()
    try:
        port = parts.port
    except ValueError:
        raise HubSpotError("the login's address isn't HubSpot's own address, https://api.hubapi.com") from None
    if parts.username or parts.password or "@" in parts.netloc:
        raise HubSpotError("the login's address can't hold a name or password: give the token after ?token=")
    if host in LOCAL or parts.netloc.lower().startswith("[::1]"):
        if not _local_allowed():
            raise HubSpotError("a HubSpot on this machine needs SEPIA_ALLOW_LOCAL_SERVICES=1 where Sepia runs. Otherwise use https://api.hubapi.com")
        if parts.scheme not in ("http", "https"):
            raise HubSpotError("the login's address isn't HubSpot's own address, https://api.hubapi.com")
        shown = f"[{host}]" if ":" in host else host
        return f"{parts.scheme}://{shown}" + (f":{port}" if port else "")
    if parts.scheme != "https" or host != HOST or port not in (None, 443) or parts.path not in ("", "/"):
        raise HubSpotError("the login's address isn't HubSpot's own address, https://api.hubapi.com, so nothing was sent to it")
    return API


def _plain(value: str | None, what: str) -> str | None:
    if value is None:
        return None
    if not PLAIN.fullmatch(value):
        raise HubSpotError(f"the {what} holds characters it can't. Check it was copied whole")
    return value


def _number(value, kind: str):
    """A property HubSpot gives as text, as its column's number, or nothing when it isn't one."""
    if value in (None, ""):
        return None
    try:
        return int(float(value)) if kind == "int64" else float(value)
    except (TypeError, ValueError):
        return None


def _time(value):
    """A time HubSpot gives as ISO 8601 text, or as milliseconds since 1970, in UTC with its zone, so a column reads it
    as it is wherever Sepia runs."""
    if value in (None, ""):
        return None
    text = str(value)
    try:
        when = _to_timestamp(int(text) / 1000) if text.isdigit() else _to_timestamp(text)
    except ValueError:
        return None
    return when.replace(tzinfo=timezone.utc)


def _cursor(when) -> str:
    return when.strftime("%Y-%m-%dT%H:%M:%S.") + f"{when.microsecond // 1000:03d}Z"


def _millis(when) -> int:
    """A time as HubSpot's search compares times: milliseconds since 1970."""
    return int(when.timestamp() * 1000)


class HubSpot(Connector):
    def __init__(self, dsn: str):
        dsn = dsn.strip()
        if "://" not in dsn:
            # A private app's token, alone.
            self.base, query = API, {"token": [dsn]}
        else:
            self.base = pinned_base(dsn.split("?", 1)[0])
            query = urllib.parse.parse_qs(urllib.parse.urlsplit(dsn).query)
        one = lambda name: (query.get(name) or [None])[0]
        self.token = _plain(one("token") or one("access_token"), "token")
        refresh = _plain(one("refresh_token"), "refresh token")
        client = (_plain(one("client_id"), "client id"), _plain(one("client_secret"), "client secret"))
        if not self.token and not (refresh and all(client)):
            raise HubSpotError("the login needs a private app's token, or a refresh token with the app's client_id and client_secret")
        # Signed in with HubSpot's OAuth: the refresh token is traded at HubSpot's own address, and only there.
        self.oauth = OAuth(f"{self.base}/oauth/v1/token", client[0], client[1], refresh, "HubSpot") if not self.token else None

    # Asking HubSpot.

    def _headers(self, renew: bool = False) -> dict:
        if self.oauth:
            self.token = self.oauth.renew() if renew else self.oauth.token()
        return {"Authorization": f"Bearer {self.token}", "Accept": "application/json"}

    def _ask(self, path: str, body: dict | None = None, what: str = "HubSpot"):
        """One request, its access token renewed once if HubSpot says it ran out. What HubSpot says when it refuses is
        never passed on: it can quote what it was sent."""
        data = json.dumps(body).encode() if body is not None else None
        method = "POST" if body is not None else "GET"
        for renew in (False, True):
            headers = {**self._headers(renew), **({"Content-Type": "application/json"} if data is not None else {})}
            reply = call(f"{self.base}{path}", method, headers, data, what="HubSpot")
            if reply.status == 401 and self.oauth and not renew:
                continue
            break
        if reply.status == 401:
            raise HubSpotError("HubSpot refused the token. Give a new private app token, or sign in again, in Build's Connect")
        if reply.status == 403:
            raise HubSpotError(f"the token may not read {what}. Give the private app the scope to read it")
        if reply.status == 404:
            raise HubSpotError(f"HubSpot has no {what} here")
        if reply.status != 200:
            raise HubSpotError(f"HubSpot answered {reply.status} when asked for {what}. Try again later")
        answer = reply.json("HubSpot")
        if not isinstance(answer, dict):
            raise HubSpotError("HubSpot answered with something Sepia can't read")
        return answer

    def _entity(self, schema: str, name: str):
        if schema != SCHEMA or name not in OBJECTS:
            raise LookupError(f"{schema}.{name} doesn't exist")

    # The connector's contract.

    def check(self) -> dict:
        self._ask("/crm/v3/objects/contacts?limit=1", what="contacts")
        return {"ok": True}

    def discover(self) -> list[Entity]:
        return [Entity(SCHEMA, name, [Column(f.name, str(f.type), f.name != "id") for f in fields_of(name)], ["id"]) for name in OBJECTS]

    def read(self, schema: str, name: str, out: Path) -> int:
        self._entity(schema, name)
        return write_rows(self._shaped(name, self._listed(name)), fields_of(name), out, self.limit)

    def changes(self, schema: str, name: str, out: Path, track: str, cursor: str | None) -> tuple[int, str | None]:
        """Reads the records changed since the cursor, or every record with none. The cursor is the time of the newest
        change read, to the millisecond, in UTC."""
        self._entity(schema, name)
        if track != TRACKED:
            raise HubSpotError(f"HubSpot reads changes by `{TRACKED}`, not `{track}`: set the binding's incremental column to {TRACKED}")
        if cursor is not None and not CURSOR.fullmatch(cursor):
            raise CursorExpired("the cursor isn't one HubSpot's connector wrote, so the table is read whole")
        fields = fields_of(name)
        if cursor is None:
            # HubSpot's newest change is noted before reading, so one made while the table is read comes again.
            newest = self._newest(name)
            rows = write_rows(self._shaped(name, self._listed(name)), fields, out, self.limit)
            return rows, newest
        newest = cursor

        def seen(records):
            nonlocal newest
            for record in records:
                when = record.get("_modified")
                if when is not None and _cursor(when) > newest:
                    newest = _cursor(when)
                yield record

        rows = write_rows(seen(self._shaped(name, self._searched(name, cursor))), fields, out, self.limit)
        return rows, newest

    # Reading.

    def _properties(self, name: str) -> list[str]:
        spec = OBJECTS[name]
        return [f.path or f.name for f in spec["fields"]] + [spec["modified"]]

    def _listed(self, name: str):
        """Every record of an object that isn't archived, a page at a time."""
        properties = ",".join(self._properties(name))
        after = None
        while True:
            params = [("limit", str(PAGE)), ("properties", properties), ("archived", "false")] + ([("after", after)] if after else [])
            page = self._ask(f"/crm/v3/objects/{name}?{urllib.parse.urlencode(params)}", what=name)
            yield from page.get("results") or []
            after = self._next(page)
            if not after:
                return

    def _next(self, page: dict) -> str | None:
        """Where the next page starts, as HubSpot named it. Its link is never followed, only its place."""
        after = ((page.get("paging") or {}).get("next") or {}).get("after")
        if after is None:
            return None
        return _plain(str(after), "next page HubSpot named")

    def _search(self, name: str, operator: str | None, value: str | None, direction: str, after: str | None, limit: int | None = None) -> dict:
        modified = OBJECTS[name]["modified"]
        body = {
            "filterGroups": [{"filters": [{"propertyName": modified, "operator": operator, "value": value}]}] if operator else [],
            "sorts": [{"propertyName": modified, "direction": direction}],
            "properties": self._properties(name),
            "limit": limit or PAGE,
        }
        if after:
            body["after"] = after
        return self._ask(f"/crm/v3/objects/{name}/search", body, what=name)

    def _newest(self, name: str) -> str | None:
        """The time of HubSpot's newest change to an object, as a cursor, or none when it has no records."""
        found = self._search(name, None, None, "DESCENDING", None, limit=1).get("results") or []
        when = _time(found[0].get("updatedAt") or (found[0].get("properties") or {}).get(OBJECTS[name]["modified"])) if found else None
        return _cursor(when) if when else None

    def _searched(self, name: str, cursor: str):
        """The records changed after the cursor, oldest change first. A search that reaches HubSpot's limit starts
        again from the newest change it has read, leaving out the records it has already given at that time."""
        operator, since = "GT", _millis(_time(cursor))
        newest, given_at = since, set()
        after = None
        while True:
            page = self._search(name, operator, str(since), "ASCENDING", after)
            for record in page.get("results") or []:
                when = _time(record.get("updatedAt") or (record.get("properties") or {}).get(OBJECTS[name]["modified"]))
                ms = _millis(when) if when else since
                if ms == newest and record.get("id") in given_at:
                    continue
                if ms > newest:
                    newest, given_at = ms, set()
                given_at.add(record.get("id"))
                yield record
            after = self._next(page)
            if not after:
                return
            if not after.isdigit() or int(after) + PAGE > SEARCH_LIMIT:
                operator, since, after = "GTE", newest, None

    def _shaped(self, name: str, records):
        """Each record as its columns read it: its properties as their types, with its associations, a page at a time."""
        spec = OBJECTS[name]
        batch: list[dict] = []

        def shaped(record: dict) -> dict:
            properties = record.get("properties") or {}
            row = {"id": str(record.get("id"))}
            for f in spec["fields"]:
                value = properties.get(f.path or f.name)
                if f.type in ("int64", "double"):
                    value = _number(value, f.type)
                elif f.type == TIME_NAME:
                    value = _time(value)
                row[f.path or f.name] = value
            row["_modified"] = _time(record.get("updatedAt") or properties.get(spec["modified"]))
            return row

        def flush():
            rows = [shaped(r) for r in batch]
            for column, other in spec["associations"].items():
                linked = self._associated(name, other, [row["id"] for row in rows])
                for row in rows:
                    row[column] = linked.get(row["id"])
            batch.clear()
            return rows

        for record in records:
            batch.append(record)
            if len(batch) >= PAGE:
                yield from flush()
        if batch:
            yield from flush()

    def _associated(self, name: str, other: str, ids: list[str]) -> dict[str, str]:
        """Each record's first associated record of another object, by id, asked for a page of records at once."""
        if not ids:
            return {}
        answer = self._ask(f"/crm/v4/associations/{name}/{other}/batch/read", {"inputs": [{"id": i} for i in ids]}, what=f"{name}' {other}")
        linked = {}
        for result in answer.get("results") or []:
            source = str((result.get("from") or {}).get("id"))
            targets = [str(t.get("toObjectId")) for t in result.get("to") or [] if t.get("toObjectId") is not None]
            if targets:
                linked[source] = min(targets, key=lambda t: (len(t), t))
        return linked
