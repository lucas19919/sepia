"""Local servers shaped like the parts of Stripe's and Salesforce's APIs that Sepia uses, for tests.

Salesforce's also signs people in with its OAuth web-server flow, as a connected app would: its authorize page agrees at
once and sends the browser back with a code, which its token endpoint trades, with the app's id and secret and the PKCE
verifier, for an access token, a refresh token and the org's address, here its own.

They hold what they're told to, list it the way the real APIs do, in pages, and take writes the way the
real APIs do, so the seed script works against them too.

For reading by what changed: Stripe's fake keeps an event for every change, lists them newest first
with `ending_before`, retrieves one record by id, filters lists by `created[gte]`, and forgets its events on
`/_forget_events`, as Stripe does after thirty days. A restricted key, `rk_test_fake`, can't read events. Salesforce's
stamps every record's `SystemModstamp` as it's written, a second apart, and answers `WHERE ... >= ... ORDER BY ...`.
Its token endpoint rotates the refresh token on `/_rotate` and refuses the old one from then on, and `/_expire_access`
makes the access token stop working. `/_busy` makes either answer 429 a number of times. They only prove Sepia follows the documented
shapes. They can't prove the real services behave that way, so the real run still has to happen.

    py -3 tests/fakes/apis.py     # prints {"stripe": port, "salesforce": port}, and runs until stdin closes

A showcase runs them as its firm's two systems for as long as its stack runs, on ports it picks, keeping what they hold
in a file so a restart doesn't lose it, and listing in pages of a hundred, as Stripe does:

    python tests/fakes/apis.py --stripe-port 8795 --salesforce-port 8796 --state data/systems.json --page 100 --forever
"""

import argparse
import base64
import datetime
import hashlib
import json
import os
import re
import sys
import threading
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

STRIPE_KEY = "sk_test_fake"
STRIPE_RESTRICTED = "rk_test_fake"
SALESFORCE_TOKEN = "fake-access-token"
SALESFORCE_CLIENT = ("fake-client", "fake-secret")
SALESFORCE_REFRESH = "fake-refresh-token"
VERSION = "v60.0"

CUSTOMER = {"object": "customer", "name": None, "email": None, "phone": None, "description": None, "created": 1767225600, "currency": None,
            "balance": 0, "delinquent": False, "address": None, "metadata": {}, "tax_ids": {"object": "list", "data": []}, "livemode": False}
INVOICE = {"object": "invoice", "number": None, "customer": None, "status": "open", "currency": "usd", "total": 0, "amount_due": 0, "amount_paid": 0,
           "amount_remaining": 0, "created": 1767225600, "due_date": None, "status_transitions": {"paid_at": None}, "metadata": {}, "livemode": False}
SUBSCRIPTION = {"object": "subscription", "customer": None, "status": "active", "currency": "usd", "created": 1767225600, "canceled_at": None,
                "cancel_at_period_end": False, "current_period_end": None, "items": {"object": "list", "data": []}, "metadata": {}, "livemode": False}
STRIPE_SHAPES = {"customers": (CUSTOMER, "cus"), "invoices": (INVOICE, "in"), "subscriptions": (SUBSCRIPTION, "sub")}

# Enough of each object to read, with the types Salesforce reports.
SOBJECTS = {
    "Account": {
        "Id": "id", "Name": "string", "AccountNumber": "string", "Type": "picklist", "Phone": "phone", "Website": "url", "Industry": "picklist",
        "AnnualRevenue": "currency", "BillingAddress": "address", "BillingCountry": "string", "Description": "textarea", "CreatedDate": "datetime",
    },
    # Salesforce notes when mail to a contact bounced, and clears it when the contact's address changes.
    "Contact": {
        "Id": "id", "AccountId": "reference", "LastName": "string", "FirstName": "string", "Email": "email", "EmailBouncedDate": "datetime",
        "CreatedDate": "datetime",
    },
    "Opportunity": {
        "Id": "id", "AccountId": "reference", "Name": "string", "StageName": "picklist", "Amount": "currency", "CloseDate": "date",
        "IsClosed": "boolean", "CreatedDate": "datetime",
    },
}
# Salesforce stamps every record when it's written.
for _fields in SOBJECTS.values():
    _fields["SystemModstamp"] = "datetime"
STAMP_FROM = 1767225600  # 2026-01-01, UTC
PAGE = 2  # Small, so paging always gets used. A showcase sets its own with --page.


class State:
    def __init__(self, file: str | None = None):
        self.lock = threading.Lock()
        self.file = file
        self.stripe = {name: [] for name in STRIPE_SHAPES}
        self.salesforce = {name: [] for name in SOBJECTS}
        self.next_id = 1000
        # What a test asked to go wrong, what was really applied, and replies saved by idempotency key.
        self.failing = {"mode": None, "times": 0}
        self.applied = []
        self.replies = {}
        # Codes the authorize page gave and not yet traded: each with its redirect address and PKCE challenge.
        self.codes = {}
        self.events = []
        self.clock = 0
        # The refresh token Salesforce takes now, whether it gives a new one each time, whether its access token works,
        # and every refresh token it ever took, for a test to look for where they mustn't be.
        self.refresh = SALESFORCE_REFRESH
        self.rotate = False
        self.access_valid = True
        self.every_refresh = [SALESFORCE_REFRESH]
        self.exchanges = 0
        self.busy = 0
        self.turned_away = 0

    def new_id(self, prefix: str) -> str:
        self.next_id += 1
        return f"{prefix}_{self.next_id}"

    def event(self, kind: str, record: dict):
        """Notes a change as a Stripe event, with the record as it is now. Called with the lock held."""
        self.next_id += 1
        self.events.append({"id": f"evt_{self.next_id}", "object": "event", "type": kind, "created": STAMP_FROM + self.next_id,
                            "data": {"object": json.loads(json.dumps(record))}})

    def stamp(self) -> str:
        """The next SystemModstamp, a second after the last. Called with the lock held."""
        self.clock += 1
        when = datetime.datetime.fromtimestamp(STAMP_FROM + self.clock, tz=datetime.timezone.utc)
        return when.strftime("%Y-%m-%dT%H:%M:%S.000+0000")

    KEPT = ("stripe", "salesforce", "next_id", "applied")

    def load(self):
        """What the file holds, if there is one: what the systems held when they last stopped."""
        if self.file and os.path.isfile(self.file):
            with open(self.file, encoding="utf-8") as f:
                kept = json.load(f)
            for name in self.KEPT:
                if name in kept:
                    setattr(self, name, kept[name])

    def save(self):
        """Keeps what the systems hold in the file, if there is one, after each write. Called with the lock held."""
        if not self.file:
            return
        with open(self.file + ".new", "w", encoding="utf-8") as f:
            json.dump({name: getattr(self, name) for name in self.KEPT}, f)
        os.replace(self.file + ".new", self.file)


def parse_form(body: bytes) -> dict:
    """Stripe's form encoding, where metadata[x]=y and address[city]=z are nested."""
    out = {}
    for key, values in urllib.parse.parse_qs(body.decode(), keep_blank_values=True).items():
        nested = re.fullmatch(r"(\w+)\[(\w+)\]", key)
        if nested:
            out.setdefault(nested.group(1), {})[nested.group(2)] = values[0]
        else:
            out[key] = values[0]
    return out


class Handler(BaseHTTPRequestHandler):
    state: State = None
    page: int = PAGE

    def log_message(self, *args):
        pass

    def reply(self, status: int, body):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def body(self) -> bytes:
        return self.rfile.read(int(self.headers.get("Content-Length", 0)))

    def route(self):
        parts = urllib.parse.urlsplit(self.path)
        return parts.path, urllib.parse.parse_qs(parts.query)

    def turned_away(self) -> bool:
        """Answers 429 while a test has made the system busy."""
        with self.state.lock:
            if self.state.busy <= 0:
                return False
            self.state.busy -= 1
            self.state.turned_away += 1
        self.send_response(429)
        self.send_header("Retry-After", "0")
        self.send_header("Content-Length", "0")
        self.end_headers()
        return True

    def do_GET(self):
        path, query = self.route()
        if not path.startswith("/_") and self.turned_away():
            return None
        if path == "/_applied":
            with self.state.lock:
                return self.reply(200, self.state.applied)
        if path == "/_seen":
            with self.state.lock:
                return self.reply(200, {"exchanges": self.state.exchanges, "every_refresh": self.state.every_refresh, "turned_away": self.state.turned_away})
        if path == "/v1/events":
            return self.stripe_events(query)
        if path.startswith("/v1/") and path.count("/") == 3:
            return self.stripe_retrieve(*path.removeprefix("/v1/").split("/"))
        if path.startswith("/v1/"):
            return self.stripe_list(path.removeprefix("/v1/"), query)
        if path == "/services/oauth2/authorize":
            return self.salesforce_authorize(query)
        return self.salesforce_get(path, query)

    def do_POST(self):
        self.written(self.post)

    def written(self, handle):
        """Handles a request that may change what the systems hold, and keeps what they hold afterwards."""
        handle()
        with self.state.lock:
            self.state.save()

    def post(self):
        path, _ = self.route()
        if path == "/_reset":
            with self.state.lock:
                fresh = State()
                self.state.stripe, self.state.salesforce = fresh.stripe, fresh.salesforce
                self.state.failing, self.state.applied, self.state.replies = fresh.failing, fresh.applied, fresh.replies
                self.state.events, self.state.refresh, self.state.rotate = fresh.events, fresh.refresh, fresh.rotate
                self.state.access_valid, self.state.every_refresh, self.state.busy = True, fresh.every_refresh, 0
            return self.reply(200, {"ok": True})
        if path == "/_fail":
            with self.state.lock:
                self.state.failing = json.loads(self.body())
            return self.reply(200, {"ok": True})
        if path in ("/_forget_events", "/_rotate", "/_expire_access", "/_busy"):
            given = json.loads(self.body() or b"{}")
            with self.state.lock:
                if path == "/_forget_events":
                    self.state.events = []
                elif path == "/_rotate":
                    self.state.rotate = bool(given.get("on", True))
                elif path == "/_expire_access":
                    self.state.access_valid = False
                else:
                    self.state.busy = int(given.get("times", 1))
            return self.reply(200, {"ok": True})
        if path == "/_put":
            # Records as Stripe would hold them, whole, for what a form can't say, such as a subscription's items and
            # their prices: {"subscriptions": [{...}, ...]}. Each takes the shape's defaults for what it leaves out.
            with self.state.lock:
                for name, records in json.loads(self.body()).items():
                    shape, prefix = STRIPE_SHAPES[name]
                    for given in records:
                        record = {**json.loads(json.dumps(shape)), **given}
                        record.setdefault("id", self.state.new_id(prefix))
                        self.state.stripe[name].append(record)
                        self.state.event(f"{shape['object']}.created", record)
            return self.reply(200, {"ok": True})
        if path == "/services/oauth2/token":
            return self.salesforce_token(urllib.parse.parse_qs(self.body().decode()))
        if path.startswith("/v1/"):
            return self.stripe_write(path.removeprefix("/v1/"))
        return self.salesforce_write(path)

    def do_PATCH(self):
        self.written(lambda: self.salesforce_write(self.route()[0]))

    def do_DELETE(self):
        self.written(self.delete)

    def delete(self):
        path, _ = self.route()
        if path.startswith("/v1/"):
            return self.stripe_delete(path.removeprefix("/v1/"))
        return self.salesforce_delete(path)

    # Stripe

    def stripe_authorised(self) -> bool:
        if self.headers.get("Authorization") in (f"Bearer {STRIPE_KEY}", f"Bearer {STRIPE_RESTRICTED}"):
            return True
        self.reply(401, {"error": {"message": "Invalid API Key provided", "type": "invalid_request_error"}})
        return False

    def stripe_list(self, name: str, query: dict):
        if not self.stripe_authorised():
            return None
        if name not in STRIPE_SHAPES:
            return self.reply(404, {"error": {"message": f"Unrecognized request URL: {name}"}})
        with self.state.lock:
            records = list(self.state.stripe[name])
        # Stripe lists canceled subscriptions only when asked for every status.
        if name == "subscriptions" and query.get("status", [None])[0] != "all":
            records = [r for r in records if r.get("status") != "canceled"]
        if "created[gte]" in query:
            records = [r for r in records if r.get("created", 0) >= int(query["created[gte]"][0])]
        after = query.get("starting_after", [None])[0]
        if after:
            ids = [r["id"] for r in records]
            records = records[ids.index(after) + 1:]
        limit = min(int(query.get("limit", ["10"])[0]), self.page)
        return self.reply(200, {"object": "list", "url": f"/v1/{name}", "has_more": len(records) > limit, "data": records[:limit]})

    def stripe_retrieve(self, name: str, record_id: str):
        if not self.stripe_authorised():
            return None
        with self.state.lock:
            record = next((r for r in self.state.stripe.get(name, []) if r["id"] == record_id), None)
        if record is None:
            return self.reply(404, {"error": {"code": "resource_missing", "message": f"No such {name}: '{record_id}'"}})
        return self.reply(200, record)

    def stripe_events(self, query: dict):
        """Events newest first, as Stripe lists them. `ending_before` gives the ones just after an event, and an event
        Stripe no longer has is refused. A restricted key can't read them."""
        if not self.stripe_authorised():
            return None
        if self.headers.get("Authorization") == f"Bearer {STRIPE_RESTRICTED}":
            return self.reply(403, {"error": {"message": "The provided key does not have the required permissions for this endpoint.", "type": "invalid_request_error"}})
        with self.state.lock:
            events = list(self.state.events)
        limit = min(int(query.get("limit", ["10"])[0]), self.page)
        ids = [e["id"] for e in events]
        before = query.get("ending_before", [None])[0]
        if before:
            if before not in ids:
                return self.reply(400, {"error": {"code": "resource_missing", "message": f"No such event: '{before}'", "type": "invalid_request_error"}})
            newer = events[ids.index(before) + 1:]
            page = newer[:limit]
            return self.reply(200, {"object": "list", "url": "/v1/events", "has_more": len(newer) > limit, "data": list(reversed(page))})
        newest_first = list(reversed(events))
        return self.reply(200, {"object": "list", "url": "/v1/events", "has_more": len(newest_first) > limit, "data": newest_first[:limit]})

    def stripe_write(self, path: str):
        if not self.stripe_authorised():
            return None
        form = parse_form(self.body())
        name, _, record_id = path.partition("/")
        if name not in STRIPE_SHAPES:
            return self.reply(404, {"error": {"message": f"Unrecognized request URL: {path}"}})
        record_id, _, verb = record_id.partition("/")
        if verb:
            return self.stripe_verb(name, record_id, verb)
        with self.state.lock:
            records = self.state.stripe[name]
            if record_id:
                record = next((r for r in records if r["id"] == record_id), None)
                if record is None:
                    return self.reply(404, {"error": {"message": f"No such {name}: {record_id}"}})
            else:
                shape, prefix = STRIPE_SHAPES[name]
                record = json.loads(json.dumps(shape))
                record["id"] = self.state.new_id(prefix)
                records.append(record)
            for key, value in form.items():
                if key in ("total", "amount_due", "amount_paid", "amount_remaining", "balance", "created", "due_date"):
                    value = int(value)
                if isinstance(value, dict) and isinstance(record.get(key), dict):
                    record[key].update(value)
                else:
                    record[key] = value
            self.state.event(f"{record['object']}.{'updated' if record_id else 'created'}", record)
        return self.reply(200, record)

    def stripe_verb(self, name: str, record_id: str, verb: str):
        """Moves an invoice along, the way Stripe's own verbs do. A key seen before gets the same reply, without
        doing it twice, and a test can ask for the connection to drop before or after it's applied."""
        key = self.headers.get("Idempotency-Key")
        with self.state.lock:
            if key in self.state.replies:
                return self.reply(*self.state.replies[key])
            mode = self.state.failing["mode"] if self.state.failing["times"] > 0 else None
            if mode:
                self.state.failing["times"] -= 1
            if mode == "drop_before":
                return None
            if mode == "server_error":
                return self.reply(500, {"error": {"message": "An error occurred with our API."}})
            invoice = next((r for r in self.state.stripe.get(name, []) if r["id"] == record_id), None)
            if invoice is None:
                return self.reply(404, {"error": {"message": f"No such {name}: {record_id}"}})
            allowed = {"mark_uncollectible": "uncollectible", "pay": "paid", "finalize": "open"}
            if verb not in allowed:
                return self.reply(404, {"error": {"message": f"Unrecognized request URL: {verb}"}})
            if invoice["status"] != "open" and verb != "finalize":
                status, body = 400, {"error": {"message": f"This invoice can't be changed, because it's {invoice['status']}.", "type": "invalid_request_error"}}
            else:
                invoice["status"] = allowed[verb]
                self.state.applied.append({"verb": verb, "id": record_id, "key": key})
                self.state.event("invoice.updated", invoice)
                status, body = 200, json.loads(json.dumps(invoice))
            if key:
                self.state.replies[key] = (status, body)
            if mode == "drop_after":
                return None
        return self.reply(status, body)

    def stripe_delete(self, path: str):
        if not self.stripe_authorised():
            return None
        name, _, record_id = path.partition("/")
        with self.state.lock:
            gone = next((r for r in self.state.stripe[name] if r["id"] == record_id), None)
            self.state.stripe[name] = [r for r in self.state.stripe[name] if r["id"] != record_id]
            if gone:
                self.state.event(f"{gone['object']}.deleted", gone)
        return self.reply(200, {"id": record_id, "deleted": True})

    # Salesforce

    def salesforce_authorize(self, query: dict):
        """The connected app's consent page, agreeing at once: back to the app's address with a code and the state."""
        one = lambda k: query.get(k, [""])[0]
        if one("client_id") != SALESFORCE_CLIENT[0] or one("response_type") != "code" or one("code_challenge_method") != "S256":
            return self.reply(400, {"error": "invalid_request"})
        with self.state.lock:
            code = f"fake-code-{self.state.new_id('c')}"
            self.state.codes[code] = (one("redirect_uri"), one("code_challenge"))
        self.send_response(302)
        self.send_header("Location", f"{one('redirect_uri')}?code={code}&state={urllib.parse.quote(one('state'))}")
        self.send_header("Content-Length", "0")
        self.end_headers()
        return None

    def salesforce_token(self, form: dict):
        one = lambda k: form.get(k, [""])[0]
        if (one("client_id"), one("client_secret")) != SALESFORCE_CLIENT:
            return self.reply(400, {"error": "invalid_client", "error_description": "invalid client credentials"})
        grant = one("grant_type")
        if grant == "client_credentials":
            return self.reply(200, {"access_token": SALESFORCE_TOKEN, "instance_url": "", "token_type": "Bearer"})
        if grant == "refresh_token":
            with self.state.lock:
                self.state.exchanges += 1
                if one("refresh_token") != self.state.refresh:
                    return self.reply(400, {"error": "invalid_grant", "error_description": "expired access/refresh token"})
                self.state.access_valid = True
                answer = {"access_token": SALESFORCE_TOKEN, "token_type": "Bearer"}
                if self.state.rotate:
                    self.state.refresh = f"rotated-refresh-{self.state.new_id('r')}-secret"
                    self.state.every_refresh.append(self.state.refresh)
                    answer["refresh_token"] = self.state.refresh
            return self.reply(200, answer)
        if grant == "authorization_code":
            with self.state.lock:
                given = self.state.codes.pop(one("code"), None)
            verifier = one("code_verifier").encode()
            challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier).digest()).decode().rstrip("=")
            if given is None or given[0] != one("redirect_uri") or given[1] != challenge:
                return self.reply(400, {"error": "invalid_grant", "error_description": "authentication failure"})
            own = f"http://127.0.0.1:{self.server.server_address[1]}"
            with self.state.lock:
                refresh = self.state.refresh
            return self.reply(200, {"access_token": SALESFORCE_TOKEN, "refresh_token": refresh, "instance_url": own, "token_type": "Bearer"})
        return self.reply(400, {"error": "unsupported_grant_type"})

    def salesforce_authorised(self) -> bool:
        with self.state.lock:
            valid = self.state.access_valid
        if valid and self.headers.get("Authorization") == f"Bearer {SALESFORCE_TOKEN}":
            return True
        self.reply(401, [{"message": "Session expired or invalid", "errorCode": "INVALID_SESSION_ID"}])
        return False

    def salesforce_get(self, path: str, query: dict):
        if not self.salesforce_authorised():
            return None
        prefix = f"/services/data/{VERSION}"
        if path == f"{prefix}/limits":
            return self.reply(200, {"DailyApiRequests": {"Max": 15000, "Remaining": 14999}})
        if path == f"{prefix}/sobjects":
            return self.reply(200, {"sobjects": [{"name": name, "queryable": True} for name in SOBJECTS]})
        described = re.fullmatch(rf"{prefix}/sobjects/(\w+)/describe", path)
        if described:
            fields = SOBJECTS.get(described.group(1))
            if fields is None:
                return self.reply(404, [{"message": "The requested resource does not exist", "errorCode": "NOT_FOUND"}])
            return self.reply(200, {"fields": [{"name": n, "type": t} for n, t in fields.items()]})
        if path == f"{prefix}/query":
            return self.salesforce_query(query["q"][0], 0)
        following = re.fullmatch(rf"{prefix}/query/(\d+)-(.+)", path)
        if following:
            return self.salesforce_query(urllib.parse.unquote(following.group(2)), int(following.group(1)))
        return self.reply(404, [{"message": "The requested resource does not exist", "errorCode": "NOT_FOUND"}])

    def salesforce_query(self, soql: str, offset: int):
        match = re.fullmatch(r"SELECT (.+) FROM (\w+)(?: WHERE (\w+) >= (\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z))?(?: ORDER BY (\w+))?", soql)
        if not match or match.group(2) not in SOBJECTS:
            return self.reply(400, [{"message": f"unexpected query: {soql}", "errorCode": "MALFORMED_QUERY"}])
        fields = [f.strip() for f in match.group(1).split(",")]
        for field in fields + [f for f in (match.group(3), match.group(5)) if f]:
            if SOBJECTS[match.group(2)].get(field) in (None, "address"):
                return self.reply(400, [{"message": f"No such column '{field}'", "errorCode": "INVALID_FIELD"}])
        with self.state.lock:
            records = list(self.state.salesforce[match.group(2)])
        # Times compare as Salesforce's own text does, to the second, which sorts as the times do.
        if match.group(3):
            since = match.group(4).replace("Z", "")
            records = [r for r in records if (r.get(match.group(3)) or "")[:19] >= since]
        if match.group(5):
            records.sort(key=lambda r: r.get(match.group(5)) or "")
        page = records[offset:offset + self.page]
        done = offset + self.page >= len(records)
        body = {
            "totalSize": len(records),
            "done": done,
            "records": [{"attributes": {"type": match.group(2)}, **{f: r.get(f) for f in fields}} for r in page],
        }
        if not done:
            body["nextRecordsUrl"] = f"/services/data/{VERSION}/query/{offset + self.page}-{urllib.parse.quote(soql)}"
        return self.reply(200, body)

    def salesforce_write(self, path: str):
        if not self.salesforce_authorised():
            return None
        match = re.fullmatch(rf"/services/data/{VERSION}/sobjects/(\w+)(?:/(\w+))?", path)
        if not match or match.group(1) not in SOBJECTS:
            return self.reply(404, [{"message": "The requested resource does not exist", "errorCode": "NOT_FOUND"}])
        name, record_id = match.groups()
        values = json.loads(self.body())
        with self.state.lock:
            records = self.state.salesforce[name]
            if record_id:
                record = next((r for r in records if r["Id"] == record_id), None)
                if record is None:
                    return self.reply(404, [{"message": "Provided external ID field does not exist", "errorCode": "NOT_FOUND"}])
                if name == "Contact" and "Email" in values and values["Email"] != record.get("Email"):
                    record["EmailBouncedDate"] = None
                record.update(values)
                record["SystemModstamp"] = self.state.stamp()
                return self.reply(204, {})
            record = {f: None for f in SOBJECTS[name]}
            # Salesforce always answers this one, because it works it out from the stage.
            if "IsClosed" in record:
                record["IsClosed"] = False
            record.update(values)
            record["Id"] = self.state.new_id(name[:3])
            record.setdefault("CreatedDate", "2026-01-01T00:00:00.000+0000")
            if record["CreatedDate"] is None:
                record["CreatedDate"] = "2026-01-01T00:00:00.000+0000"
            record["SystemModstamp"] = self.state.stamp()
            records.append(record)
        return self.reply(201, {"id": record["Id"], "success": True, "errors": []})

    def salesforce_delete(self, path: str):
        if not self.salesforce_authorised():
            return None
        match = re.fullmatch(rf"/services/data/{VERSION}/sobjects/(\w+)/(\w+)", path)
        name, record_id = match.groups()
        with self.state.lock:
            self.state.salesforce[name] = [r for r in self.state.salesforce[name] if r["Id"] != record_id]
        return self.reply(204, {})


def serve(stripe_port: int = 0, salesforce_port: int = 0, file: str | None = None, page: int = PAGE) -> dict:
    state = State(file)
    state.load()
    ports = {}
    for name, port in (("stripe", stripe_port), ("salesforce", salesforce_port)):
        handler = type(f"{name}Handler", (Handler,), {"state": state, "page": page})
        server = ThreadingHTTPServer(("127.0.0.1", port), handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        ports[name] = server.server_port
    return ports


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Local servers shaped like Stripe's and Salesforce's APIs.")
    parser.add_argument("--stripe-port", type=int, default=0, help="the port for Stripe, or any free one")
    parser.add_argument("--salesforce-port", type=int, default=0, help="the port for Salesforce, or any free one")
    parser.add_argument("--state", help="a file that keeps what the systems hold, so they hold it again after a restart")
    parser.add_argument("--page", type=int, default=PAGE, help="how many records one page of a list holds at most")
    parser.add_argument("--forever", action="store_true", help="run until stopped, rather than until stdin closes")
    args = parser.parse_args()
    print(json.dumps(serve(args.stripe_port, args.salesforce_port, args.state, args.page)), flush=True)
    if args.forever:
        threading.Event().wait()
    else:
        sys.stdin.read()
