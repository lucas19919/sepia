"""A local server shaped like the parts of HubSpot's CRM API that Sepia uses, for tests.

Contacts, companies, deals, notes, calls, tasks and meetings, listed a page at a time and searched by when they last
changed, as HubSpot's `/crm/v3/objects/{object}` and `/search` do, read by id in a batch, and with what they're
associated with from `/crm/v4/associations`, which answers 207 when some have nothing. Which properties an object has, the
owners and the deal pipelines are read as HubSpot gives them. It signs in
with a private app's token, `pat-fake-hubspot`, or by refresh token at `/oauth/v1/token` (tests/fakes/oauth.py). Every
write moves its clock on a second, from 2026-01-01, so each change is later than the last. Its search stops at
`search_limit` results a query, 10,000 as HubSpot's does unless a test lowers it.

What tests use besides: `/_put` adds records, `{"contacts": [{"properties": {...}}], "deals": [{..., "companies": [id]}]}`,
`/_touch` changes one, `{"object": "contacts", "id": "1", "properties": {...}}`, `/_archive` archives one, `/_limit`
sets the search limit, `/_busy` makes it busy, `/_reset` empties it, and `/_seen` says what it was asked. `/_property`
adds a property a firm made, `{"object": "deals", "name": "roof_area", "type": "number"}`, and `/_deny` takes the scope for
some paths away, `{"paths": ["notes"]}`.

    py -3 tests/fakes/hubspot.py     # prints {"hubspot": port}, and runs until stdin closes
"""

from __future__ import annotations

import argparse
import importlib.util
import itertools
import json
import sys
import threading
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

TOKEN = "pat-fake-hubspot"
CLIENT = ("hubspot-fake-client", "hubspot-fake-secret")
REFRESH = "hubspot-fake-refresh"
TYPE_IDS = {"0-1": "contacts", "0-2": "companies", "0-3": "deals", "0-46": "notes", "0-47": "meetings", "0-48": "calls", "0-27": "tasks"}
OBJECTS = tuple(TYPE_IDS.values())
# As long as an address, and a search, may be.
LONGEST_ADDRESS, LONGEST_SEARCH = 4_000, 3_000
OWNERS = [{"id": "71", "email": "mara@example.com", "firstName": "Mara", "lastName": "Lind", "userId": 7, "archived": False}]
PIPELINES = [{"id": "default", "label": "Sales", "displayOrder": 0, "stages": [
    {"id": "contractsent", "label": "Offer sent", "displayOrder": 0, "metadata": {"isClosed": "false", "probability": "0.6"}},
    {"id": "closedwon", "label": "Won", "displayOrder": 1, "metadata": {"isClosed": "true", "probability": "1.0"}},
]}]
START = datetime(2026, 1, 1, tzinfo=timezone.utc)


def _load_desk():
    spec = importlib.util.spec_from_file_location("fake_oauth_hubspot", Path(__file__).resolve().parent / "oauth.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.Desk(CLIENT, REFRESH, TOKEN)


class State:
    def __init__(self):
        self.lock = threading.Lock()
        self.desk = _load_desk()
        self.reset()

    def reset(self):
        self.records = {name: {} for name in OBJECTS}
        self.ids = itertools.count(101)
        self.ticks = itertools.count(1)
        self.search_limit = 10_000
        self.searches: list[dict] = []
        self.lists = 0
        self.batches = 0
        self.properties = {name: [{"name": "hs_object_id", "label": "Record ID", "type": "number", "fieldType": "number", "hubspotDefined": True, "hidden": False}] for name in OBJECTS}
        self.denied: set[str] = set()
        self.desk.reset()

    def stamp(self) -> str:
        return (START + timedelta(seconds=next(self.ticks))).strftime("%Y-%m-%dT%H:%M:%S.000Z")

    def put(self, name: str, given: dict) -> dict:
        now = self.stamp()
        record_id = str(given.get("id") or next(self.ids))
        properties = {key: None if value is None else str(value) for key, value in (given.get("properties") or {}).items()}
        properties.update({"hs_object_id": record_id, "createdate": properties.get("createdate") or now, "lastmodifieddate": now, "hs_lastmodifieddate": now})
        record = {"id": record_id, "properties": properties, "createdAt": properties["createdate"], "updatedAt": now, "archived": False,
                  "links": {other: [str(i) for i in given.get(other) or []] for other in OBJECTS if other != name}}
        self.records[name][record_id] = record
        return record

    def touch(self, name: str, record_id: str, properties: dict):
        record = self.records[name][record_id]
        now = self.stamp()
        record["properties"].update({key: None if value is None else str(value) for key, value in properties.items()})
        record["properties"].update({"lastmodifieddate": now, "hs_lastmodifieddate": now})
        record["updatedAt"] = now


STATE = State()


def _millis(text: str) -> int:
    if text.isdigit():
        return int(text)
    return int(datetime.fromisoformat(text.replace("Z", "+00:00")).timestamp() * 1000)


def _shown(record: dict, wanted: list[str]) -> dict:
    properties = {key: record["properties"].get(key) for key in wanted}
    for always in ("hs_object_id", "createdate", "lastmodifieddate", "hs_lastmodifieddate"):
        properties.setdefault(always, record["properties"].get(always))
    return {"id": record["id"], "properties": properties, "createdAt": record["createdAt"], "updatedAt": record["updatedAt"], "archived": record["archived"]}


class Handler(BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        pass

    def reply(self, status: int, body=None):
        data = json.dumps(body if body is not None else {}).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def body(self) -> bytes:
        return self.rfile.read(int(self.headers.get("Content-Length") or 0))

    def authorised(self) -> bool:
        busy = STATE.desk.turn_away()
        if busy:
            self.send_response(busy[0])
            if busy[1] is not None:
                self.send_header("Retry-After", busy[1])
            self.send_header("Content-Length", "0")
            self.end_headers()
            return False
        if not STATE.desk.authorised(self.headers.get("Authorization")):
            # HubSpot's own refusal names what it was given, which a connector must never pass on.
            self.reply(401, {"status": "error", "message": f"Authentication credentials not found: {self.headers.get('Authorization')}", "category": "INVALID_AUTHENTICATION"})
            return False
        if any(part in STATE.denied for part in self.path.split("?", 1)[0].split("/")):
            self.reply(403, {"status": "error", "message": "This app hasn't been granted all required scopes to make this call.", "category": "MISSING_SCOPES"})
            return False
        if len(self.path) > LONGEST_ADDRESS:
            self.reply(414)
            return False
        return True

    def do_GET(self):
        parts = urlsplit(self.path)
        query = parse_qs(parts.query)
        if parts.path == "/_seen":
            with STATE.lock:
                return self.reply(200, {"searches": STATE.searches, "lists": STATE.lists, "batches": STATE.batches, "exchanges": STATE.desk.exchanges, "every_refresh": STATE.desk.every_refresh, "turned_away": STATE.desk.turned_away})
        if not self.authorised():
            return
        segments = parts.path.strip("/").split("/")
        if len(segments) == 4 and segments[:3] == ["crm", "v3", "objects"] and segments[3] in OBJECTS:
            name = segments[3]
            limit = min(int((query.get("limit") or ["10"])[0]), 100)
            offset = int((query.get("after") or ["0"])[0])
            wanted = ",".join(query.get("properties") or []).split(",")
            with STATE.lock:
                STATE.lists += 1
                records = [r for r in STATE.records[name].values() if not r["archived"]]
                records.sort(key=lambda r: int(r["id"]))
                page = {"results": [_shown(r, wanted) for r in records[offset:offset + limit]]}
            if offset + limit < len(records):
                page["paging"] = {"next": {"after": str(offset + limit), "link": f"https://api.hubapi.com{parts.path}?after={offset + limit}"}}
            return self.reply(200, page)
        if len(segments) == 4 and segments[:3] == ["crm", "v3", "properties"] and segments[3] in OBJECTS:
            with STATE.lock:
                return self.reply(200, {"results": STATE.properties[segments[3]]})
        if parts.path == "/crm/v3/owners":
            return self.reply(200, {"results": OWNERS})
        if parts.path == "/crm/v3/pipelines/deals":
            return self.reply(200, {"results": PIPELINES})
        return self.reply(404, {"status": "error", "message": "Not found"})

    def do_POST(self):
        parts = urlsplit(self.path)
        if parts.path == "/oauth/v1/token":
            status, answer = STATE.desk.exchange(self.body())
            return self.reply(status, answer)
        if parts.path.startswith("/_"):
            return self.control(parts.path, json.loads(self.body() or b"{}"))
        if not self.authorised():
            return
        raw = self.body()
        given = json.loads(raw or b"{}")
        segments = parts.path.strip("/").split("/")
        if len(segments) == 5 and segments[:3] == ["crm", "v3", "objects"] and segments[3] in OBJECTS and segments[4] == "search":
            if len(raw) > LONGEST_SEARCH:
                return self.reply(400, {"status": "error", "message": "The request body is too long.", "category": "VALIDATION_ERROR"})
            return self.search(segments[3], given)
        if len(segments) == 6 and segments[:3] == ["crm", "v3", "objects"] and segments[3] in OBJECTS and segments[4:] == ["batch", "read"]:
            wanted = [str(item.get("id")) for item in given.get("inputs") or []]
            if len(wanted) > 100:
                return self.reply(400, {"status": "error", "message": "Too many inputs", "category": "VALIDATION_ERROR"})
            with STATE.lock:
                STATE.batches += 1
                there = [STATE.records[segments[3]].get(i) for i in wanted]
                results = [_shown(r, given.get("properties") or []) for r in there if r and not r["archived"]]
            missing = len(wanted) - len(results)
            answer = {"status": "COMPLETE", "results": results}
            if missing:
                answer.update(numErrors=missing, errors=[{"status": "error", "category": "OBJECT_NOT_FOUND", "message": "Could not get some objects"}])
            return self.reply(207 if missing else 200, answer)
        if len(segments) == 7 and segments[:3] == ["crm", "v4", "associations"] and segments[5:] == ["batch", "read"]:
            name, other = (TYPE_IDS.get(s, s) for s in segments[3:5])
            with STATE.lock:
                results, errors = [], []
                for item in given.get("inputs") or []:
                    record = STATE.records.get(name, {}).get(str(item.get("id")))
                    if record and record["links"].get(other):
                        results.append({"from": {"id": record["id"]}, "to": [{"toObjectId": int(i), "associationTypes": [{"category": "HUBSPOT_DEFINED", "typeId": 1}]} for i in record["links"][other]]})
                    else:
                        errors.append({"status": "error", "category": "OBJECT_NOT_FOUND", "subCategory": "crm.associations.NO_ASSOCIATIONS_FOUND", "message": f"No {other} is associated with {name} {item.get('id')}."})
            answer = {"status": "COMPLETE", "results": results}
            if errors:
                answer.update(numErrors=len(errors), errors=errors)
            return self.reply(207 if errors else 200, answer)
        return self.reply(404, {"status": "error", "message": "Not found"})

    def search(self, name: str, given: dict):
        limit = min(int(given.get("limit") or 10), 200)
        offset = int(given.get("after") or 0)
        with STATE.lock:
            STATE.searches.append({"object": name, "body": given})
            if offset + limit > STATE.search_limit:
                return self.reply(400, {"status": "error", "message": "The search is limited to 10,000 results.", "category": "VALIDATION_ERROR"})
            records = [r for r in STATE.records[name].values() if not r["archived"]]
            for group in given.get("filterGroups") or []:
                for f in group.get("filters") or []:
                    prop, op, value = f["propertyName"], f["operator"], _millis(str(f["value"]))
                    have = lambda r: _millis(r["properties"][prop])
                    records = [r for r in records if {"GT": have(r) > value, "GTE": have(r) >= value, "LT": have(r) < value, "EQ": have(r) == value}[op]]
            for sort in given.get("sorts") or []:
                records.sort(key=lambda r: (_millis(r["properties"][sort["propertyName"]]), int(r["id"])), reverse=sort.get("direction") == "DESCENDING")
            wanted = given.get("properties") or []
            page = {"total": len(records), "results": [_shown(r, wanted) for r in records[offset:offset + limit]]}
        if offset + limit < len(records):
            page["paging"] = {"next": {"after": str(offset + limit)}}
        return self.reply(200, page)

    def control(self, path: str, given: dict):
        with STATE.lock:
            if path == "/_reset":
                STATE.reset()
                return self.reply(200, {})
            if path == "/_put":
                made = {name: [STATE.put(name, record)["id"] for record in given.get(name) or []] for name in OBJECTS}
                return self.reply(200, made)
            if path == "/_touch":
                STATE.touch(given["object"], str(given["id"]), given.get("properties") or {})
                return self.reply(200, {})
            if path == "/_archive":
                record = STATE.records[given["object"]][str(given["id"])]
                record["archived"] = True
                record["updatedAt"] = STATE.stamp()
                return self.reply(200, {})
            if path == "/_property":
                STATE.properties[given.pop("object")].append({"label": given["name"], "fieldType": "text", "hubspotDefined": False, "hidden": False, **given})
                return self.reply(200, {})
            if path == "/_deny":
                STATE.denied = set(given.get("paths") or [])
                return self.reply(200, {})
            if path == "/_limit":
                STATE.search_limit = int(given["limit"])
                return self.reply(200, {})
            if path == "/_busy":
                STATE.desk.busy_for(int(given.get("times", 1)), int(given.get("status", 429)), given.get("retry_after"))
                return self.reply(200, {})
            if path == "/_rotate":
                STATE.desk.rotate = bool(given.get("on", True))
                return self.reply(200, {})
            if path == "/_expire_access":
                STATE.desk.expire_access()
                return self.reply(200, {})
        return self.reply(404, {})


def serve(port: int = 0) -> dict:
    """Starts the server on a thread, and gives its port."""
    server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return {"hubspot": server.server_address[1]}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="A local server shaped like HubSpot's CRM API.")
    parser.add_argument("--port", type=int, default=0, help="the port, or any free one")
    args = parser.parse_args()
    print(json.dumps(serve(args.port)), flush=True)
    sys.stdin.read()
