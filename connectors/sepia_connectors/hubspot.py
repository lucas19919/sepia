"""HubSpot's CRM, through its API at api.hubapi.com: contacts, companies and deals, with the fields a firm added to them
itself, and what was written and done about them: notes, calls, tasks and meetings.

The login is a private app's access token, alone or as `https://api.hubapi.com?token=...`, or a refresh token from
HubSpot's OAuth with the app's client, `https://api.hubapi.com?refresh_token=...&client_id=...&client_secret=...`,
traded at HubSpot's own token endpoint (`base.OAuth`). A login only ever goes to `api.hubapi.com`. A HubSpot on this
machine, such as the fake in tests/fakes/hubspot.py, is read only with SEPIA_ALLOW_LOCAL_SERVICES=1.

HubSpot keeps every property as text, so each is read as its column's type here. A contact's company is its primary
company, and a deal's company and contact its first associated ones, so a binding can link them. A note, call, task or
meeting is kept with the first contact, company and deal it's about, and its HTML is read as its words. A field HubSpot
or the firm marks as sensitive isn't read. `owners` and `deal_stages` name the people and stages the records point to.
What the token may not read isn't listed. Tickets, products, quotes, emails and custom objects aren't read yet.

Read by what changed, a binding tracks `hs_lastmodifieddate`, the time HubSpot last changed a record. A whole read notes
HubSpot's newest change first, so a change made while it reads comes again next time. The next read searches only for
records changed since. HubSpot's search stops at 10,000 results a query, so a longer one starts again from the newest
change it has read. A record that's archived goes from the table at the binding's next whole read.
"""

import html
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
# A property HubSpot keeps as HTML, such as a note's body, read as its words.
HTML = "html"

def _record(modified: str, fields: list[Field], **associations: str) -> dict:
    return {"modified": modified, "fields": fields, "associations": associations}


# What somebody wrote or did, each kept with the contact, company and deal it's about.
ABOUT = {"contact_id": "contacts", "company_id": "companies", "deal_id": "deals"}

# Each object: the property HubSpot's search filters its last change by, HubSpot's own properties read, as columns with
# their types, and the objects whose first associated record becomes a column. The fields a firm added itself are asked
# for and come after these.
OBJECTS = {
    "contacts": _record("lastmodifieddate", [
        Field("email", "string"),
        Field("firstname", "string"),
        Field("lastname", "string"),
        Field("phone", "string"),
        Field("mobilephone", "string"),
        Field("company", "string"),
        Field("jobtitle", "string"),
        Field("lifecyclestage", "string"),
        Field("hs_lead_status", "string"),
        Field("address", "string"),
        Field("zip", "string"),
        Field("city", "string"),
        Field("state", "string"),
        Field("country", "string"),
        Field("website", "string"),
        Field("hubspot_owner_id", "string"),
        Field("company_id", "string", "associatedcompanyid"),
        Field("createdate", TIME_NAME),
    ]),
    "companies": _record("hs_lastmodifieddate", [
        Field("name", "string"),
        Field("domain", "string"),
        Field("website", "string"),
        Field("description", "string"),
        Field("type", "string"),
        Field("phone", "string"),
        Field("address", "string"),
        Field("zip", "string"),
        Field("city", "string"),
        Field("state", "string"),
        Field("country", "string"),
        Field("industry", "string"),
        Field("numberofemployees", "int64"),
        Field("annualrevenue", "double"),
        Field("lifecyclestage", "string"),
        Field("hubspot_owner_id", "string"),
        Field("createdate", TIME_NAME),
    ]),
    "deals": _record("hs_lastmodifieddate", [
        Field("dealname", "string"),
        Field("amount", "double"),
        Field("dealstage", "string"),
        Field("pipeline", "string"),
        Field("dealtype", "string"),
        Field("description", "string"),
        Field("closedate", TIME_NAME),
        Field("closed_won_reason", "string"),
        Field("closed_lost_reason", "string"),
        Field("hubspot_owner_id", "string"),
        Field("createdate", TIME_NAME),
    ], company_id="companies", contact_id="contacts"),
    "notes": _record("hs_lastmodifieddate", [
        Field("body", HTML, "hs_note_body"),
        Field("noted_at", TIME_NAME, "hs_timestamp"),
        Field("hubspot_owner_id", "string"),
        Field("createdate", TIME_NAME, "hs_createdate"),
    ], **ABOUT),
    "calls": _record("hs_lastmodifieddate", [
        Field("title", "string", "hs_call_title"),
        Field("body", HTML, "hs_call_body"),
        Field("called_at", TIME_NAME, "hs_timestamp"),
        Field("direction", "string", "hs_call_direction"),
        Field("duration_ms", "int64", "hs_call_duration"),
        Field("status", "string", "hs_call_status"),
        Field("outcome", "string", "hs_call_disposition"),
        Field("from_number", "string", "hs_call_from_number"),
        Field("to_number", "string", "hs_call_to_number"),
        Field("hubspot_owner_id", "string"),
        Field("createdate", TIME_NAME, "hs_createdate"),
    ], **ABOUT),
    "tasks": _record("hs_lastmodifieddate", [
        Field("subject", "string", "hs_task_subject"),
        Field("body", HTML, "hs_task_body"),
        Field("due_at", TIME_NAME, "hs_timestamp"),
        Field("status", "string", "hs_task_status"),
        Field("priority", "string", "hs_task_priority"),
        Field("task_type", "string", "hs_task_type"),
        Field("hubspot_owner_id", "string"),
        Field("createdate", TIME_NAME, "hs_createdate"),
    ], **ABOUT),
    "meetings": _record("hs_lastmodifieddate", [
        Field("title", "string", "hs_meeting_title"),
        Field("body", HTML, "hs_meeting_body"),
        Field("starts_at", TIME_NAME, "hs_meeting_start_time"),
        Field("ends_at", TIME_NAME, "hs_meeting_end_time"),
        Field("location", "string", "hs_meeting_location"),
        Field("outcome", "string", "hs_meeting_outcome"),
        Field("hubspot_owner_id", "string"),
        Field("createdate", TIME_NAME, "hs_createdate"),
    ], **ABOUT),
}

# What HubSpot calls each object in an association's path. Not every one is taken there by its name.
TYPE_IDS = {"contacts": "0-1", "companies": "0-2", "deals": "0-3", "notes": "0-46", "meetings": "0-47", "calls": "0-48", "tasks": "0-27"}

# Short lists read whole each time, since HubSpot can't be asked what changed in them: who owns a record, and what a
# deal's stage and pipeline are called.
LISTS = {
    "owners": [Field("id", "string"), Field("email", "string"), Field("first_name", "string"), Field("last_name", "string")],
    "deal_stages": [
        Field("id", "string"),
        Field("stage", "string"),
        Field("pipeline_id", "string"),
        Field("pipeline", "string"),
        Field("position", "int64"),
        Field("probability", "double"),
        Field("closed", "bool"),
    ],
}

# How a call ended, which HubSpot keeps as an id. An outcome a firm added itself stays as its id.
OUTCOMES = {
    "9d9162e7-6cf3-4944-bf63-4dff82258764": "Busy",
    "f240bbac-87c9-4f6e-bf70-924b57d47db7": "Connected",
    "a4c4c377-d246-4b32-a13b-75a56a4cd0ff": "Left live message",
    "b2cf5968-551e-4856-9783-52b3da59a7d0": "Left voicemail",
    "73a0d17f-1163-4015-bdd5-ec830791da20": "No answer",
    "17b47fee-58de-441e-a44c-c6300d46f273": "Wrong number",
}

# A firm's own property's type, as its column's. Any other, such as a choice from a list, is text.
OWN_TYPES = {"number": "double", "bool": "bool", "date": "date32[day]", "datetime": TIME_NAME}
# The names of properties one listing or search is asked for, in characters. With more, each page's records are asked for
# with all of them in a request of their own, since an address can only be so long, and a search too.
MOST_NAMED = 1_500

# A cursor: a time in UTC, to the millisecond, as this connector writes it.
CURSOR = re.compile(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z")
DAY = re.compile(r"\d{4}-(?:0[1-9]|1[0-2])-(?:0[1-9]|[12]\d|3[01])")
# What a token, a client's id or a page's place may hold, so none can carry anything else into a header or address.
PLAIN = re.compile(r"[A-Za-z0-9._~-]+")


class HubSpotError(OwnError):
    """Something went wrong with HubSpot, in Sepia's own words. It never holds the login or what HubSpot said."""


def _words(markup: str) -> str:
    """The words of a property HubSpot keeps as HTML, each paragraph and line on its own."""
    markup = re.sub(r"(?is)<(script|style|head)\b.*?</\1>", " ", markup)
    markup = re.sub(r"(?i)<br\s*/?>|</(?:p|div|li|tr|h[1-6])>", "\n", markup)
    text = html.unescape(re.sub(r"<[^>]*>", "", markup)).replace("\xa0", " ")
    lines = [" ".join(line.split()) for line in text.splitlines()]
    return "\n".join(line for line in lines if line)


class NotAllowed(HubSpotError):
    """The token hasn't the scope for what was asked."""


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


def _value(text, kind: str):
    """A property, which HubSpot gives as text, as its column's type, or nothing when it's empty or isn't one."""
    if text in (None, ""):
        return None
    if kind in ("int64", "double"):
        return _number(text, kind)
    if kind == TIME_NAME:
        return _time(text)
    if kind == "bool":
        return {"true": True, "false": False}.get(str(text).lower())
    if kind == "date32[day]":
        # A day is a day wherever it's read, so its text is taken as it is.
        when = _time(text) if str(text).lstrip("-").isdigit() else None
        day = when.date().isoformat() if when else str(text)[:10]
        return day if DAY.fullmatch(day) else None
    return _words(str(text)) if kind == HTML else text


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
        self._fields: dict[str, list[Field]] = {}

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
            raise NotAllowed(f"the token may not read {what}. Give the private app the scope to read it")
        if reply.status == 404:
            raise HubSpotError(f"HubSpot has no {what} here")
        # A batch HubSpot could only answer in part, such as records with nothing associated, is a 207.
        if reply.status not in (200, 207):
            raise HubSpotError(f"HubSpot answered {reply.status} when asked for {what}. Try again later")
        answer = reply.json("HubSpot")
        if not isinstance(answer, dict):
            raise HubSpotError("HubSpot answered with something Sepia can't read")
        return answer

    def _entity(self, schema: str, name: str):
        if schema != SCHEMA or name not in OBJECTS and name not in LISTS:
            raise LookupError(f"{schema}.{name} doesn't exist")

    def _own(self, name: str) -> list[Field]:
        """The fields the firm added to an object itself, by the names HubSpot keeps them under. HubSpot leaves out the
        ones marked as sensitive unless they're asked for, and Sepia never does. Without the scope to read what fields
        there are, only HubSpot's own are read."""
        try:
            found = self._ask(f"/crm/v3/properties/{name}?archived=false", what=f"the fields of {name}").get("results") or []
        except NotAllowed:
            return []
        spec = OBJECTS[name]
        taken = {"id", TRACKED, *spec["associations"], *(f.name for f in spec["fields"])}
        known = {f.path or f.name for f in spec["fields"]}
        own = []
        for p in sorted((p for p in found if isinstance(p, dict)), key=lambda p: str(p.get("name"))):
            given = str(p.get("name") or "")
            if p.get("hubspotDefined") or p.get("hidden") or p.get("archived") or p.get("dataSensitivity") not in (None, "non_sensitive"):
                continue
            if given in known or not PLAIN.fullmatch(given) or "." in given:
                continue
            column = f"{given}_property" if given in taken else given
            if column in taken:
                continue
            taken.add(column)
            own.append(Field(column, HTML if p.get("fieldType") == "html" else OWN_TYPES.get(str(p.get("type")), "string"), given))
        return own

    def _properties(self, name: str) -> list[Field]:
        """An object's properties that are read, HubSpot's own first."""
        if name not in self._fields:
            self._fields[name] = [*OBJECTS[name]["fields"], *self._own(name)]
        return self._fields[name]

    def _columns(self, name: str) -> list[Field]:
        """Every column of a table, in order. An object's are its id, its properties, what it's associated with, and when
        it last changed."""
        if name in LISTS:
            return LISTS[name]
        fields = [Field(f.name, "string" if f.type == HTML else f.type) for f in self._properties(name)]
        return [Field("id", "string"), *fields, *(Field(column, "string") for column in OBJECTS[name]["associations"]), Field(TRACKED, TIME_NAME)]

    # The connector's contract.

    def check(self) -> dict:
        self._ask("/crm/v3/objects/contacts?limit=1", what="contacts")
        return {"ok": True}

    def discover(self) -> list[Entity]:
        found = []
        for name in (*OBJECTS, *LISTS):
            try:
                # A token without an object's scope is told so here, and the object isn't listed.
                if name in LISTS:
                    next(iter(self._list(name)), None)
                else:
                    self._ask(f"/crm/v3/objects/{name}?limit=1", what=name)
            except NotAllowed:
                continue
            found.append(Entity(SCHEMA, name, [Column(f.name, f.type, f.name != "id") for f in self._columns(name)], ["id"]))
        return found

    def read(self, schema: str, name: str, out: Path) -> int:
        self._entity(schema, name)
        rows = self._list(name) if name in LISTS else self._shaped(name, self._listed(name))
        return write_rows(rows, self._columns(name), out, self.limit)

    def changes(self, schema: str, name: str, out: Path, track: str, cursor: str | None) -> tuple[int, str | None]:
        """Reads the records changed since the cursor, or every record with none. The cursor is the time of the newest
        change read, to the millisecond, in UTC."""
        self._entity(schema, name)
        if name in LISTS:
            raise HubSpotError(f"{name} is a short list HubSpot can't be asked the changes of, so it's read whole: take the binding's incremental column out")
        if track != TRACKED:
            raise HubSpotError(f"HubSpot reads changes by `{TRACKED}`, not `{track}`: set the binding's incremental column to {TRACKED}")
        if cursor is not None and not CURSOR.fullmatch(cursor):
            raise CursorExpired("the cursor isn't one HubSpot's connector wrote, so the table is read whole")
        fields = self._columns(name)
        if cursor is None:
            # HubSpot's newest change is noted before reading, so one made while the table is read comes again.
            newest = self._newest(name)
            rows = write_rows(self._shaped(name, self._listed(name)), fields, out, self.limit)
            return rows, newest
        newest = cursor

        def seen(records):
            nonlocal newest
            for record in records:
                when = record.get(TRACKED)
                if when is not None and _cursor(when) > newest:
                    newest = _cursor(when)
                yield record

        rows = write_rows(seen(self._shaped(name, self._searched(name, cursor))), fields, out, self.limit)
        return rows, newest

    # Reading.

    def _asked(self, name: str) -> list[str]:
        """The properties of an object to ask for, by HubSpot's names."""
        return [f.path or f.name for f in self._properties(name)] + [OBJECTS[name]["modified"]]

    def _many(self, name: str) -> bool:
        return len(",".join(self._asked(name))) > MOST_NAMED

    def _named(self, name: str) -> list[str]:
        """The properties a listing or a search is asked for: all of them, or with too many only the time a record last
        changed, and `_whole` asks for the rest."""
        return [OBJECTS[name]["modified"]] if self._many(name) else self._asked(name)

    def _whole(self, name: str, records: list[dict]) -> list[dict]:
        """A page of records with all their properties, each with the time it changed as the listing gave it, so a change
        made in between is read again next time. One archived in between is left out."""
        if not records or not self._many(name):
            return records
        body = {"properties": self._asked(name), "inputs": [{"id": r["id"]} for r in records]}
        answer = self._ask(f"/crm/v3/objects/{name}/batch/read", body, what=name)
        self._in_full(answer, name)
        found = {str(r.get("id")): r.get("properties") or {} for r in answer.get("results") or [] if isinstance(r, dict)}
        return [{**r, "properties": found[str(r["id"])]} for r in records if str(r["id"]) in found]

    def _in_full(self, answer: dict, what: str):
        """Checks a batch was answered in full. HubSpot counts a record that isn't there, or that has nothing
        associated, as an error of its own beside the rest's answers, and anything else means the read has to be done
        again."""
        for problem in answer.get("errors") or []:
            if problem.get("category") != "OBJECT_NOT_FOUND" and "NO_ASSOCIATIONS" not in str(problem.get("subCategory")):
                raise HubSpotError(f"HubSpot only gave some of the {what} it was asked for. Try again later")

    def _list(self, name: str):
        """The rows of one of the short lists."""
        if name == "owners":
            after = None
            while True:
                page = self._ask("/crm/v3/owners?" + urllib.parse.urlencode([("limit", str(PAGE))] + ([("after", after)] if after else [])), what="owners")
                for owner in page.get("results") or []:
                    yield {"id": str(owner.get("id")), "email": owner.get("email"), "first_name": owner.get("firstName"), "last_name": owner.get("lastName")}
                after = self._next(page)
                if not after:
                    return
        for pipeline in self._ask("/crm/v3/pipelines/deals", what="deal pipelines").get("results") or []:
            for stage in pipeline.get("stages") or []:
                about = stage.get("metadata") or {}
                yield {
                    "id": str(stage.get("id")),
                    "stage": stage.get("label"),
                    "pipeline_id": str(pipeline.get("id")),
                    "pipeline": pipeline.get("label"),
                    "position": _number(stage.get("displayOrder"), "int64"),
                    "probability": _number(about.get("probability"), "double"),
                    "closed": _value(about.get("isClosed"), "bool"),
                }

    def _listed(self, name: str):
        """Every record of an object that isn't archived, a page at a time."""
        properties = ",".join(self._named(name))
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
            "properties": self._named(name),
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
            for f in self._properties(name):
                row[f.name] = _value(properties.get(f.path or f.name), f.type)
            if name == "calls":
                row["outcome"] = OUTCOMES.get(row["outcome"], row["outcome"])
            row[TRACKED] = _time(record.get("updatedAt") or properties.get(spec["modified"]))
            return row

        def flush():
            rows = [shaped(r) for r in self._whole(name, batch)]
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
        path = f"/crm/v4/associations/{TYPE_IDS[name]}/{TYPE_IDS[other]}/batch/read"
        try:
            answer = self._ask(path, {"inputs": [{"id": i} for i in ids]}, what=f"{name}' {other}")
        except NotAllowed:
            # What a note is about may be something the token can't read. The note still is.
            return {}
        self._in_full(answer, f"{name}' {other}")
        linked = {}
        for result in answer.get("results") or []:
            source = str((result.get("from") or {}).get("id"))
            targets = [str(t.get("toObjectId")) for t in result.get("to") or [] if t.get("toObjectId") is not None]
            if targets:
                linked[source] = min(targets, key=lambda t: (len(t), t))
        return linked
