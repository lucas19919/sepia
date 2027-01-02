"""Jira Cloud's issues, projects and people. The login is a site's address with the email and API token of somebody who
may see what Sepia reads, and it only goes to that site:
    https://SITE.atlassian.net?user=EMAIL&token=TOKEN
A binding tracks `updated`. The fields a firm added to its issues are read by their names. Comments, worklogs and
attachments aren't read.
"""

import base64
import json
import re
import unicodedata
import urllib.parse
from datetime import datetime, timezone
from pathlib import Path

from .base import TIME_NAME, Column, Connector, Entity, OwnError, Policy, call, own_address
from .rest import OVERLAP, Field, Newest, _pick, listed, write_rows

ENDING = ".atlassian.net"
SCHEMA = "jira"
TRACKED = "updated"
PAGE = 100

ISSUE = [
    Field("id", "string"),
    Field("key", "string"),
    Field("summary", "string"),
    Field("description", "string"),
    Field("status", "string", "status.name"),
    Field("status_category", "string", "status.statusCategory.name"),
    Field("issue_type", "string", "issuetype.name"),
    Field("priority", "string", "priority.name"),
    Field("resolution", "string", "resolution.name"),
    Field("project_id", "string", "project.id"),
    Field("parent_id", "string", "parent.id"),
    Field("assignee_id", "string", "assignee.accountId"),
    Field("reporter_id", "string", "reporter.accountId"),
    Field("labels", "string"),
    Field("components", "string"),
    Field("due_date", "date32[day]", "duedate"),
    Field("resolved_at", TIME_NAME, "resolutiondate"),
    Field("seconds_estimated", "int64", "timeoriginalestimate"),
    Field("seconds_spent", "int64", "timespent"),
    Field("security_level", "string", "security.name"),
    Field("created", TIME_NAME),
    Field(TRACKED, TIME_NAME),
]
# Short lists read whole each time, since Jira can't be asked what changed in them.
LISTS = {
    "projects": [
        Field("id", "string"),
        Field("key", "string"),
        Field("name", "string"),
        Field("description", "string"),
        Field("type", "string", "projectTypeKey"),
        Field("category", "string", "projectCategory.name"),
        Field("lead_id", "string", "lead.accountId"),
    ],
    "users": [
        Field("id", "string", "accountId"),
        Field("name", "string", "displayName"),
        Field("email", "string", "emailAddress"),
        Field("type", "string", "accountType"),
        Field("active", "bool"),
    ],
}
# A firm's own field's type, as its column's. Of any other, only what has a name or a value is read, as text.
OWN_TYPES = {"number": "double", "date": "date32[day]", "datetime": TIME_NAME, "string": "string", "option": "string", "user": "string", "array": "string"}
# Where a card sits on a board, which means nothing outside Jira.
UNREAD = ("gh-lexo-rank",)
BLOCKS = ("paragraph", "heading", "listItem", "tableRow", "codeBlock", "blockquote", "rule", "panel")


class JiraError(OwnError):
    """Something went wrong with Jira, in Sepia's own words. It never holds the login or what Jira said."""


class NotAllowed(JiraError):
    """The login may not read what was asked."""


def words(document) -> str | None:
    """The words of a rich text field, which Jira gives as a tree, each paragraph and line on its own."""
    if not isinstance(document, dict):
        return document if isinstance(document, str) else None
    said: list[str] = []

    def read(node: dict):
        about = node.get("attrs") or {}
        kind = node.get("type")
        said.append(str(node.get("text") or about.get("text") or (about.get("url") if str(kind).endswith("Card") else "") or ""))
        for inner in node.get("content") or []:
            read(inner)
        if kind in BLOCKS or kind == "hardBreak":
            said.append("\n")
        elif kind in ("tableCell", "tableHeader"):
            said.append(" ")

    read(document)
    lines = (" ".join(line.split()) for line in "".join(said).splitlines())
    return "\n".join(line for line in lines if line) or None


def column_name(name: str) -> str:
    """A field's name as a column's: `Größe (m²)` is `grosse_m2`."""
    plain = unicodedata.normalize("NFKD", name.replace("ß", "ss")).encode("ascii", "ignore").decode().lower()
    return re.sub(r"[^a-z0-9]+", "_", plain).strip("_")


def _value(value, kind: str):
    """A field's value as its column's: a choice, a person or a sprint by its value, id or name, and several together."""
    if isinstance(value, list):
        return listed(_value(v, kind) for v in value)
    if isinstance(value, dict):
        if value.get("type") == "doc":
            return words(value)
        return next((str(value[key]) for key in ("accountId", "value", "name") if value.get(key) is not None), None)
    if kind in ("int64", "double"):
        return (int if kind == "int64" else float)(value) if isinstance(value, (int, float)) else None
    return value if value != "" else None


class Jira(Connector):
    policy = Policy(rate_per_second=10, burst=5, max_attempts=5, incremental=True)

    def __init__(self, dsn: str):
        parts = urllib.parse.urlsplit(dsn.strip())
        self.base = own_address(f"{parts.scheme}://{parts.netloc}", ENDING, "Jira")
        query = urllib.parse.parse_qs(parts.query)
        user, token = ((query.get(name) or [""])[0].strip() for name in ("user", "token"))
        if not user or not token or ":" in user or not (user + token).isprintable():
            raise JiraError("the login needs the site's address with an email and an API token, as https://SITE.atlassian.net?user=EMAIL&token=TOKEN")
        self.headers = {"Authorization": "Basic " + base64.b64encode(f"{user}:{token}".encode()).decode(), "Accept": "application/json"}
        self.signed_in = False
        self._own: list[Field] | None = None

    def _ask(self, path: str, what: str, params: dict | None = None, body: dict | None = None):
        """One request. Jira answers a login it doesn't know as it would a stranger, with what's public, which is often
        nothing. So the login is checked before anything is read, or every issue would look deleted."""
        if not self.signed_in and path != "myself":
            self._ask("myself", "who the login is")
        url = f"{self.base}/rest/api/3/{path}" + (f"?{urllib.parse.urlencode(params)}" if params else "")
        data = json.dumps(body).encode() if body is not None else None
        headers = {**self.headers, **({"Content-Type": "application/json"} if data else {})}
        reply = call(url, "POST" if data else "GET", headers, data, what="Jira", limit=64 * 1024 * 1024, attempts=self.policy.max_attempts, limiter=self.limiter())
        refused = {k.lower(): v for k, v in reply.headers.items()}.get("x-seraph-loginreason", "")
        if reply.status == 401 or "FAILED" in refused or "DENIED" in refused:
            raise JiraError("Jira refused the login. Give a new API token, with the email it belongs to")
        if reply.status == 403:
            raise NotAllowed(f"the login may not read {what}. Ask whoever runs Jira to let it")
        if reply.status != 200:
            raise JiraError(f"Jira answered {reply.status} when asked for {what}. Try again later")
        self.signed_in = True
        return reply.json("Jira")

    def _fields(self) -> list[Field]:
        """The fields the firm added to its issues. Of two with one name, the newer carries its number too."""
        if self._own is None:
            self._own, taken = [], {f.name for f in ISSUE}
            found = [f for f in self._ask("field", "the fields of issues") if f.get("custom") and re.fullmatch(r"customfield_\d+", str(f.get("id")))]
            for field in sorted(found, key=lambda f: int(f["id"].split("_")[1])):
                about, number = field.get("schema") or {}, field["id"].split("_")[1]
                if str(about.get("custom")).endswith(UNREAD) or about.get("type") not in OWN_TYPES:
                    continue
                name = column_name(str(field.get("name"))) or field["id"]
                if name in taken:
                    name = f"{name}_{number}"
                taken.add(name)
                self._own.append(Field(name, OWN_TYPES[about["type"]], field["id"]))
        return self._own

    def _columns(self, name: str) -> list[Field]:
        return LISTS[name] if name in LISTS else [*ISSUE, *self._fields()]

    def _entity(self, schema: str, name: str):
        if schema != SCHEMA or name != "issues" and name not in LISTS:
            raise LookupError(f"{schema}.{name} doesn't exist")

    # The connector's contract.

    def check(self) -> dict:
        self._ask("myself", "who the login is")
        return {"ok": True}

    def discover(self) -> list[Entity]:
        found = []
        for name in ("issues", *LISTS):
            try:
                if name in LISTS:
                    next(self._list(name), None)
            except NotAllowed:
                continue
            links = [{"columns": [c], "to": f"{SCHEMA}.{to}", "to_columns": ["id"]} for c, to in
                     {"issues": [("project_id", "projects"), ("parent_id", "issues"), ("assignee_id", "users"), ("reporter_id", "users")],
                      "projects": [("lead_id", "users")]}.get(name, [])]
            found.append(Entity(SCHEMA, name, [Column(f.name, f.type, f.name != "id") for f in self._columns(name)], ["id"], links))
        listed_too = {f"{SCHEMA}.{e.name}" for e in found}
        for entity in found:
            entity.foreign_keys = [link for link in entity.foreign_keys if link["to"] in listed_too]
        return found

    def read(self, schema: str, name: str, out: Path) -> int:
        self._entity(schema, name)
        rows = self._list(name) if name in LISTS else self._issues(None)
        return write_rows(rows, self._shape(name), out, self.limit)

    def changes(self, schema: str, name: str, out: Path, track: str, cursor: str | None) -> tuple[int, str | None]:
        self._entity(schema, name)
        if name in LISTS:
            raise JiraError(f"{name} is a short list Jira can't be asked the changes of, so it's read whole: take the binding's incremental column out")
        if track != TRACKED:
            raise JiraError(f"Jira reads changes by `{TRACKED}`, not `{track}`: set the binding's incremental column to {TRACKED}")
        newest = Newest(cursor, "Jira")
        rows = write_rows(newest.see(self._issues(newest.since), TRACKED), self._shape(name), out, self.limit)
        return rows, newest.cursor()

    # Reading.

    def _shape(self, name: str) -> list[Field]:
        return [Field(f.name, f.type) for f in self._columns(name)]

    def _issues(self, since: datetime | None):
        """Every issue, or those changed since a time. Jira reads a time in a search by the zone of whoever asks, so it's
        asked for the last so many minutes instead, and in the order issues were made, which nothing changes."""
        fields = self._columns("issues")
        search = 'created >= "1970-01-01"'
        if since is not None:
            ago = datetime.now(timezone.utc).replace(tzinfo=None) - since + OVERLAP
            search = f"updated >= -{max(1, int(ago.total_seconds() // 60) + 1)}m"
        body = {"jql": f"{search} ORDER BY created ASC, key ASC", "maxResults": PAGE, "fields": sorted({(f.path or f.name).split(".")[0] for f in fields} - {"id", "key"})}
        places = set()
        while True:
            page = self._ask("search/jql", "issues", body=body)
            if page.get("warnings"):
                raise JiraError("Jira only gave some of the issues it was asked for. Try again later")
            for issue in page.get("issues") or []:
                held = {**(issue.get("fields") or {}), "id": str(issue.get("id")), "key": issue.get("key")}
                yield {f.name: _value(_pick(held, f.path or f.name), f.type) for f in fields}
            place = page.get("nextPageToken")
            if not place:
                return
            if place in places:
                raise JiraError("Jira gave the same page of issues twice. Try again later")
            places.add(place)
            body["nextPageToken"] = place

    def _list(self, name: str):
        """The rows of one of the short lists."""
        start = 0
        while True:
            if name == "projects":
                page = self._ask("project/search", name, {"startAt": start, "maxResults": PAGE, "expand": "description,lead"})
                records, last = page.get("values") or [], page.get("isLast", True)
            else:
                records = self._ask("users/search", name, {"startAt": start, "maxResults": PAGE})
                last = not records
            for record in records:
                yield {f.name: _value(_pick(record, f.path or f.name), f.type) for f in LISTS[name]}
            start += len(records)
            if last or not records:
                return
