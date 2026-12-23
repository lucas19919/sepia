"""Salesforce, through its REST API. The org describes itself, so columns come from there.

The login is the org's address with one of these, as a query string:

    https://acme.my.salesforce.com?refresh_token=...&client_id=...&client_secret=...   (signed in from Build's Connect)
    https://acme.my.salesforce.com?client_id=...&client_secret=...                     (the client credentials flow)
    https://acme.my.salesforce.com?access_token=...                                    (for example from `sf org display`)

A refresh token is traded for an access token at the org's own address only (`base.OAuth`), and again when Salesforce
refuses the access token as expired. A refresh token the org rotates is kept sealed by the worker.

Read by what changed, a binding tracks `SystemModstamp`, or another time column the object has, such
as `LastModifiedDate`. The cursor is the newest value read, and the next read asks only for records changed since.
"""

import json
import re
import urllib.parse
from pathlib import Path

from .base import TIME_NAME, Column, Connector, CursorExpired, Entity, OAuth, OwnError, path_part
from .rest import Field, RestError, _to_timestamp, check_base_url, request_json, send, write_rows

VERSION = "v60.0"
SCHEMA = "sobjects"

# An org has hundreds of objects. These are described when listing, and any other can still be read by name.
CORE = ("Account", "Contact", "Opportunity", "Lead", "Case", "Product2", "Order")

# What can be written: each operation changes fields of one record, found by the Id in the parameter named, and each
# field takes the parameter named beside it. Setting a field to a value is safe to repeat.
OPERATIONS = {
    "set_contact_email": ("Contact", "contact_id", {"Email": "email"}),
}

# Compound fields repeat what their parts hold, and binary ones can't be read in bulk.
SKIPPED_TYPES = ("address", "location", "base64")

ARROW_TYPES = {
    "boolean": "bool",
    "int": "int64",
    "long": "int64",
    "double": "double",
    "currency": "double",
    "percent": "double",
    "date": "date32[day]",
    "datetime": TIME_NAME,
}


def path_only(link: str) -> str:
    """The next page Salesforce names, as a path on the server the login is for. Joined to that server as it is, a link
    such as `.evil.example/x` would send the token elsewhere, so anything but a plain path is refused."""
    parts = urllib.parse.urlsplit(link)
    plain = all(c.isprintable() and not c.isspace() and c != "\\" for c in link)
    if parts.scheme or parts.netloc or not parts.path.startswith("/") or parts.path.startswith("//") or not plain:
        raise RestError("Salesforce named a next page that isn't a path on its own server, so it wasn't followed")
    return parts.path + (f"?{parts.query}" if parts.query else "")


# A cursor: a time in UTC, to the millisecond, as this connector writes it.
CURSOR = re.compile(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z")


class Salesforce(Connector):
    def __init__(self, dsn: str):
        parts = urllib.parse.urlsplit(dsn)
        self.base = check_base_url(dsn)
        query = urllib.parse.parse_qs(parts.query)
        self.token = query.get("access_token", [None])[0]
        self.refresh = query.get("refresh_token", [None])[0]
        self.client = (query.get("client_id", [None])[0], query.get("client_secret", [None])[0])
        if not self.token and not all(self.client):
            raise RestError("the login needs access_token, refresh_token, or client_id and client_secret")
        # Signed in from Connect: the refresh token is traded at the org's own address, and only there.
        self.oauth = OAuth(f"{self.base}/services/oauth2/token", *self.client, self.refresh, "Salesforce") if self.refresh and all(self.client) and not self.token else None

    def _headers(self, renew: bool = False) -> dict:
        if self.oauth:
            self.token = self.oauth.renew() if renew else self.oauth.token()
        elif not self.token or (renew and all(self.client)):
            body = urllib.parse.urlencode({"grant_type": "client_credentials", "client_id": self.client[0], "client_secret": self.client[1]}).encode()
            reply = request_json(f"{self.base}/services/oauth2/token", {"Content-Type": "application/x-www-form-urlencoded"}, data=body)
            self.token = reply["access_token"]
        return {"Authorization": f"Bearer {self.token}"}

    def _get(self, path: str, params: list[tuple[str, str]] | None = None) -> dict:
        try:
            return request_json(f"{self.base}{path}", self._headers(), params)
        except RestError as e:
            # An access token that ran out is renewed once, when there's a way to get another.
            if not str(e).startswith("401") or not (self.oauth or all(self.client)):
                raise
            return request_json(f"{self.base}{path}", self._headers(renew=True), params)

    def write(self, operation: str, params: dict, key: str) -> dict:
        if operation not in OPERATIONS:
            return {"outcome": "rejected", "message": f"the Salesforce connector has no operation {operation}"}
        sobject, id_param, fields = OPERATIONS[operation]
        missing = [name for name in (id_param, *fields.values()) if name not in params]
        if missing:
            return {"outcome": "rejected", "message": f"{operation} needs {', '.join(missing)}"}
        record = path_part(params[id_param])
        if record is None:
            return {"outcome": "rejected", "message": f"{operation}'s {id_param} can't be . or .., so it wasn't sent"}
        body = json.dumps({field: params[name] for field, name in fields.items()}).encode()
        try:
            headers = {**self._headers(), "Content-Type": "application/json"}
        except OwnError as e:
            return {"outcome": "rejected", "message": f"the login was refused, so nothing was sent: {e}"}
        # Salesforce answers an update with no content, and has no idempotency key: setting a field twice is harmless.
        return send(f"{self.base}/services/data/{VERSION}/sobjects/{sobject}/{record}", headers, body, "PATCH")

    def check(self) -> dict:
        self._get(f"/services/data/{VERSION}/limits")
        return {"ok": True, "version": VERSION}

    def _fields(self, name: str) -> list[Field]:
        described = self._get(f"/services/data/{VERSION}/sobjects/{urllib.parse.quote(name)}/describe")
        return [
            Field(f["name"], ARROW_TYPES.get(f["type"], "string"))
            for f in described["fields"]
            if f["type"] not in SKIPPED_TYPES
        ]

    def discover(self) -> list[Entity]:
        listed = self._get(f"/services/data/{VERSION}/sobjects")["sobjects"]
        entities = []
        for item in listed:
            if not item.get("queryable"):
                continue
            columns = [Column(f.name, str(f.type), f.name != "Id") for f in self._fields(item["name"])] if item["name"] in CORE else []
            entities.append(Entity(SCHEMA, item["name"], columns, ["Id"]))
        return entities

    def _records(self, name: str, fields: list[Field], where: str = ""):
        soql = f"SELECT {', '.join(f.name for f in fields)} FROM {name}{where}"
        page = self._get(f"/services/data/{VERSION}/query", [("q", soql)])
        while True:
            yield from page.get("records", [])
            following = page.get("nextRecordsUrl")
            if page.get("done", True) or not following:
                return
            page = self._get(path_only(following))

    def read(self, schema: str, name: str, out: Path) -> int:
        if schema != SCHEMA or not name.replace("_", "").isalnum():
            raise LookupError(f"{schema}.{name} doesn't exist")
        fields = self._fields(name)
        return write_rows(self._records(name, fields), fields, out, self.limit)

    def changes(self, schema: str, name: str, out: Path, track: str, cursor: str | None) -> tuple[int, str | None]:
        """Reads the records changed since the cursor, by the time column the binding tracks. SOQL compares times to the
        second, so it asks from the cursor's second and leaves out what the last read already had."""
        if schema != SCHEMA or not name.replace("_", "").isalnum():
            raise LookupError(f"{schema}.{name} doesn't exist")
        fields = self._fields(name)
        if not any(f.name == track and f.type == TIME_NAME for f in fields):
            raise RestError(f"{name} has no time column {track} to read changes by: track SystemModstamp")
        if cursor is not None and not CURSOR.fullmatch(cursor):
            raise CursorExpired("the cursor isn't one Salesforce's connector wrote, so the table is read whole")
        since = _to_timestamp(cursor) if cursor else None
        where = f" WHERE {track} >= {cursor[:19]}Z ORDER BY {track}" if cursor else ""
        newest = since

        def changed(records):
            nonlocal newest
            for record in records:
                value = record.get(track)
                when = _to_timestamp(value) if value else None
                if since is not None and (when is None or when <= since):
                    continue
                if when is not None and (newest is None or when > newest):
                    newest = when
                yield record

        rows = write_rows(changed(self._records(name, fields, where)), fields, out, self.limit)
        return rows, newest.strftime("%Y-%m-%dT%H:%M:%S.") + f"{newest.microsecond // 1000:03d}Z" if newest else None
