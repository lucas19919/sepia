"""A local server shaped like the parts of HubSpot's CRM API that Sepia uses, for tests.

Contacts, companies and deals, listed a page at a time and searched by when they last changed, as HubSpot's
`/crm/v3/objects/{object}` and `/search` do, with deals' companies and contacts from `/crm/v4/associations`. It signs in
with a private app's token, `pat-fake-hubspot`, or by refresh token at `/oauth/v1/token` (tests/fakes/oauth.py). Every
write moves its clock on a second, from 2026-01-01, so each change is later than the last. Its search stops at
`search_limit` results a query, 10,000 as HubSpot's does unless a test lowers it.

What tests use besides: `/_put` adds records, `{"contacts": [{"properties": {...}}], "deals": [{..., "companies": [id]}]}`,
`/_touch` changes one, `{"object": "contacts", "id": "1", "properties": {...}}`, `/_archive` archives one, `/_limit`
sets the search limit, `/_busy` makes it busy, `/_reset` empties it, and `/_seen` says what it was asked.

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
OBJECTS = ("contacts", "companies", "deals")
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
        return True

    def do_GET(self):
        parts = urlsplit(self.path)
        query = parse_qs(parts.query)
        if parts.path == "/_seen":
            with STATE.lock:
                return self.reply(200, {"searches": STATE.searches, "lists": STATE.lists, "exchanges": STATE.desk.exchanges, "every_refresh": STATE.desk.every_refresh, "turned_away": STATE.desk.turned_away})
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
        given = json.loads(self.body() or b"{}")
        segments = parts.path.strip("/").split("/")
        if len(segments) == 5 and segments[:3] == ["crm", "v3", "objects"] and segments[3] in OBJECTS and segments[4] == "search":
            return self.search(segments[3], given)
        if len(segments) == 7 and segments[:3] == ["crm", "v4", "associations"] and segments[5:] == ["batch", "read"]:
            name, other = segments[3], segments[4]
            with STATE.lock:
                results = []
                for item in given.get("inputs") or []:
                    record = STATE.records.get(name, {}).get(str(item.get("id")))
                    if record and record["links"].get(other):
                        results.append({"from": {"id": record["id"]}, "to": [{"toObjectId": int(i), "associationTypes": [{"category": "HUBSPOT_DEFINED", "typeId": 1}]} for i in record["links"][other]]})
            return self.reply(200, {"status": "COMPLETE", "results": results})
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
