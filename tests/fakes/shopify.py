"""A local server shaped like the parts of Shopify's GraphQL Admin API that Sepia uses. Every query is checked against
`shopify_schema.json`, which is taken from the schema Shopify publishes for 2026-10: a field or argument that isn't there
is refused. The token is `shpat_fake_shop`, or one given for the client ID and secret. Every write moves its clock on an
hour, from 2026-01-01. A test posts `/_put`, `/_touch`, `/_deny` (query fields), `/_throttle`, `/_expire` or `/_reset`.

    py -3 tests/fakes/shopify.py     # prints {"shopify": port}, and runs until stdin closes
"""

from __future__ import annotations

import argparse
import itertools
import json
import re
import sys
import threading
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs

TOKEN = "shpat_fake_shop"
CLIENT = ("shop-fake-client", "shpss_fake_secret")
SCHEMA = json.loads((Path(__file__).resolve().parent / "shopify_schema.json").read_text(encoding="utf-8"))
START = datetime(2026, 1, 1, tzinfo=timezone.utc)
MOST_COST = 1000
# Each list a query may ask for, and its records' type.
ROOTS = {"customers": "Customer", "orders": "Order", "products": "Product", "productVariants": "ProductVariant", "inventoryItems": "InventoryItem", "locations": "Location"}
WORDS = re.compile(r'"(?:[^"\\]|\\.)*"|\$?\w+|[{}()\[\]:!,]')


class Refused(Exception):
    def __init__(self, code: str | None, message: str):
        super().__init__(message)
        self.code = code


class State:
    def __init__(self):
        self.lock = threading.RLock()
        self.reset()

    def reset(self):
        self.records = {name: {} for name in ROOTS}
        self.ids, self.hours, self.tokens = itertools.count(1001), itertools.count(1), itertools.count(1)
        self.issued = {TOKEN}
        self.denied: set[str] = set()
        self.throttled = 0
        self.asked: list[dict] = []

    def stamp(self) -> str:
        return (START + timedelta(hours=next(self.hours))).strftime("%Y-%m-%dT%H:%M:%SZ")

    def put(self, name: str, given: dict) -> str:
        number = str(given.get("legacyResourceId") or next(self.ids))
        now = self.stamp()
        self.records[name][number] = {"id": f"gid://shopify/{ROOTS[name]}/{number}", "legacyResourceId": number, "createdAt": now, "updatedAt": now, **given}
        return number


STATE = State()


def parsed(query: str) -> list:
    """A query's selection: `[name, {argument: value}, [inner...]]` for each field."""
    words = WORDS.findall(query)
    at = 0

    def take(expected: str | None = None) -> str:
        nonlocal at
        word = words[at]
        at += 1
        if expected and word != expected:
            raise Refused(None, f"expected {expected} and not {word}")
        return word

    def value():
        word = take()
        if word == "[":
            items = []
            while words[at] != "]":
                items.append(value())
                if words[at] == ",":
                    take()
            take("]")
            return items
        return json.loads(word) if word.startswith('"') or word.isdigit() or word in ("true", "false", "null") else word

    def level() -> list:
        fields = []
        take("{")
        while words[at] != "}":
            name, given = take(), {}
            if words[at] == "(":
                take()
                while words[at] != ")":
                    argument = take()
                    take(":")
                    given[argument] = value()
                    if words[at] == ",":
                        take()
                take(")")
            fields.append([name, given, level() if words[at] == "{" else []])
        take("}")
        return fields

    if words[at] == "query":
        while words[at] != "{":
            at += 1
    return level()


def checked(kind: str, fields: list, variables: dict) -> int:
    """What a selection costs, once every field and argument in it is one the schema has."""
    cost = 0
    for name, given, inner in fields:
        known = SCHEMA.get(kind, {}).get(name)
        if known is None:
            raise Refused("undefinedField", f"Field '{name}' doesn't exist on type '{kind}'")
        arguments = known[1] if len(known) > 1 else {}
        for argument, value in given.items():
            if argument not in arguments:
                raise Refused("argumentNotAccepted", f"Field '{name}' doesn't accept argument '{argument}'")
            if argument == "sortKey" and value not in SCHEMA[arguments[argument]]:
                raise Refused("argumentLiteralsIncompatible", f"{value} isn't a sort key")
        missing = [a for a, t in arguments.items() if t.endswith("!") and a not in given]
        below = known[0].strip("[]!")
        if missing or (below in SCHEMA) != bool(inner):
            raise Refused("missingRequiredArguments", f"Field '{name}' is missing {missing or 'its fields, or has some it cannot'}")
        if inner:
            many = given.get("first", 1)
            many = variables.get(many[1:], 1) if isinstance(many, str) else many
            cost += (many or 1) * (1 + checked(below, inner, variables)) if below.endswith("Connection") else 1 + checked(below, inner, variables)
    return cost


def shown(record, fields: list, variables: dict):
    """A record as the query asks for it. A list within one is kept plainly, and given a page at a time."""
    if record is None:
        return None
    answer = {}
    for name, given, inner in fields:
        value = record.get(name)
        if name == "quantities":
            value = [q for q in value or [] if q["name"] in given["names"]]
        if any(field[0] == "pageInfo" for field in inner):
            value = page(value or [], given, variables, lambda n, r: str(n))
        answer[name] = [shown(v, inner, variables) for v in value] if isinstance(value, list) and inner else shown(value, inner, variables) if inner else value
    return answer


def page(records: list, given: dict, variables: dict, place) -> dict:
    def argument(name):
        value = given.get(name)
        return variables.get(value[1:]) if isinstance(value, str) and value.startswith("$") else value

    places = [place(n, r) for n, r in enumerate(records)]
    start = places.index(argument("after")) + 1 if argument("after") else 0
    some = records[start:start + argument("first")]
    return {"nodes": some, "pageInfo": {"hasNextPage": start + len(some) < len(records), "endCursor": places[start + len(some) - 1] if some else None}}


def found(name: str, search: str | None) -> list[dict]:
    records = sorted(STATE.records[name].values(), key=lambda r: int(r["legacyResourceId"]))
    for part in (search or "").split(" AND "):
        if match := re.fullmatch(r"updated_at:>='(.+)'", part):
            records = [r for r in records if r["updatedAt"] >= match[1]]
        elif match := re.fullmatch(r"id:>(\d+)", part):
            records = [r for r in records if int(r["legacyResourceId"]) > int(match[1])]
        elif part:
            raise Refused(None, f"Sepia's fake doesn't know the search {part}")
    return records


def answered(asked: dict) -> dict:
    variables = asked.get("variables") or {}
    fields = parsed(asked["query"])
    cost = checked("QueryRoot", fields, variables)
    state = {"maximumAvailable": 2000.0, "currentlyAvailable": 2000 - cost, "restoreRate": 100.0}
    if cost > MOST_COST:
        raise Refused("MAX_COST_EXCEEDED", f"Query cost is {cost}, which exceeds the single query max cost limit (1000).")
    if STATE.throttled:
        STATE.throttled -= 1
        return {"errors": [{"message": "Throttled", "extensions": {"code": "THROTTLED"}}], "extensions": {"cost": {"requestedQueryCost": cost, "throttleStatus": {**state, "currentlyAvailable": 0}}}}
    data = {}
    for name, given, inner in fields:
        if name in STATE.denied:
            raise Refused("ACCESS_DENIED", f"Access denied for {name} field. Required access: `read_{name}` access scope, for {TOKEN}.")
        if name == "shop":
            data[name] = shown({"name": "Kessler Shop", "currencyCode": "EUR"}, inner, variables)
        elif name in ROOTS:
            records = found(name, variables.get("query"))
            data[name] = {part: [shown(r, below, variables) for r in value] if part == "nodes" else value
                          for part, value in page(records, given, variables, lambda n, r: f"c{r['legacyResourceId']}").items() for field, _, below in inner if field == part}
        else:
            one = next((r for root in ("orders", "inventoryItems") for r in STATE.records[root].values() if r["id"] == variables["id"]), None)
            data[name] = shown(one, inner, variables)
    return {"data": data, "extensions": {"cost": {"requestedQueryCost": cost, "actualQueryCost": cost, "throttleStatus": state}}}


class Handler(BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        pass

    def reply(self, status: int, body):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        with STATE.lock:
            self.reply(200 if self.path == "/_seen" else 404, {"asked": STATE.asked})

    def do_POST(self):
        raw = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        with STATE.lock:
            if self.path == "/admin/oauth/access_token":
                form = {k: v[0] for k, v in parse_qs(raw.decode()).items()}
                if (form.get("client_id"), form.get("client_secret"), form.get("grant_type")) != (*CLIENT, "client_credentials"):
                    return self.reply(400, {"error": "shop_not_permitted", "error_description": f"Client credentials cannot be performed with {form}."})
                token = f"given-{next(STATE.tokens)}"
                STATE.issued.add(token)
                return self.reply(200, {"access_token": token, "scope": "read_products", "expires_in": 86399})
            given = json.loads(raw or b"{}")
            if self.path.startswith("/_"):
                return self.control(self.path, given)
            if not re.fullmatch(r"/admin/api/2026-10/graphql\.json", self.path):
                return self.reply(404, {"errors": "Not Found"})
            token = self.headers.get("X-Shopify-Access-Token")
            if token not in STATE.issued:
                return self.reply(401, {"errors": f"[API] Invalid API key or access token {token}"})
            STATE.asked.append(given)
            try:
                return self.reply(200, answered(given))
            except Refused as e:
                return self.reply(200, {"errors": [{"message": str(e), "extensions": {"code": e.code} if e.code else {}}]})

    def control(self, path: str, given: dict):
        if path == "/_reset":
            STATE.reset()
        elif path == "/_put":
            return self.reply(200, {name: [STATE.put(name, record) for record in records] for name, records in given.items()})
        elif path == "/_touch":
            STATE.records[given["name"]][str(given["id"])].update({**given["change"], "updatedAt": STATE.stamp()})
        elif path == "/_deny":
            STATE.denied = set(given["names"])
        elif path == "/_throttle":
            STATE.throttled = int(given["times"])
        elif path == "/_expire":
            STATE.issued = {TOKEN}
        else:
            return self.reply(404, {})
        return self.reply(200, {})


def serve(port: int = 0) -> dict:
    """Starts the server on a thread, and gives its port."""
    server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return {"shopify": server.server_address[1]}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="A local server shaped like Shopify's GraphQL Admin API.")
    parser.add_argument("--port", type=int, default=0, help="the port, or any free one")
    args = parser.parse_args()
    print(json.dumps(serve(args.port)), flush=True)
    sys.stdin.read()
