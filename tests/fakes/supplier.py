"""A local server shaped like a supplier's messaging system, for tests and for the AdventureWorks sample.

It takes orders, delivery-date requests and expedite requests, each once per idempotency key: asking again with the
same key gets the same reply and changes nothing. It answers later, not in the reply, the way a supplier does: each
answer is a row in `/messages`, which the sample's `rest` connector reads on the next sync, so an agent sees it as data
when it comes back to the order.

    py -3 tests/fakes/supplier.py                  # prints {"port": port}, and runs until stdin closes
    py -3 tests/fakes/supplier.py --port 8794 --state data/supplier.json --answer-after 60 --forever

With `--answer-after`, everything waiting is answered that many seconds after it came in. Without it, a test answers
with POST /_answer. `--state` keeps what it holds in a file, so it survives a restart. The login is a bearer key,
`supplier-test-key`, which the connector sends from `?key=` in the address.

What a test can do besides: POST /_fail {"mode": "drop" | "busy" | "refuse", "times": n} makes the next writes fail,
"drop" after taking the write, so a retry has to find it by its key; GET /_taken lists what was really taken.
"""

import argparse
import json
import sys
import threading
import time
import urllib.parse
from datetime import date, datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

KEY = "supplier-test-key"

# What each write needs, and the kind of message that answers it.
WRITES = {
    "/orders": (["supplier_account", "order_number", "part_number", "quantity"], "order_confirmed"),
    "/date_requests": (["supplier_account", "order_number", "part_number"], "delivery_date"),
    "/expedites": (["supplier_account", "order_number", "part_number", "budget"], "expedite_accepted"),
}

# Accounts it doesn't deal with, so a test can see a refusal.
UNKNOWN_ACCOUNTS = {"NOBODY"}


class State:
    def __init__(self, path: str | None, answer_after: float | None):
        self.lock = threading.Lock()
        self.path = path
        self.answer_after = answer_after
        self.failing = {"mode": None, "times": 0}
        self.data = {"taken": [], "replies": {}, "messages": [], "next": 1}
        if path:
            try:
                with open(path, encoding="utf8") as f:
                    self.data = json.load(f)
            except FileNotFoundError:
                pass

    def save(self):
        if self.path:
            with open(self.path, "w", encoding="utf8") as f:
                json.dump(self.data, f)

    def number(self) -> int:
        n = self.data["next"]
        self.data["next"] = n + 1
        return n

    def answer(self, now: datetime, only_due: bool) -> int:
        """Answers what's waiting: an order is confirmed with a date, a date request gets one, an expedite is taken."""
        answered = 0
        for taken in self.data["taken"]:
            if taken.get("answered"):
                continue
            received = datetime.fromisoformat(taken["received_at"])
            if only_due and (self.answer_after is None or now - received < timedelta(seconds=self.answer_after)):
                continue
            kind = WRITES[taken["path"]][1]
            promised = (date.fromisoformat(taken["received_at"][:10]) + timedelta(days=taken.get("lead_days", 10))).isoformat()
            texts = {
                "order_confirmed": f"Thank you for order {taken['order_number']}. We will deliver on {promised}.",
                "delivery_date": f"Order {taken['order_number']} will arrive on {promised}.",
                "expedite_accepted": f"We will speed up order {taken['order_number']}.",
            }
            self.data["messages"].append({
                "id": f"msg-{self.number()}",
                "supplier_account": taken["supplier_account"],
                "supplier_reference": taken.get("supplier_reference"),
                "order_number": taken["order_number"],
                "part_number": taken["part_number"],
                "kind": kind,
                "text": texts[kind],
                "promised_date": promised if kind != "expedite_accepted" else None,
                "received_at": now.isoformat(),
            })
            taken["answered"] = True
            answered += 1
        if answered:
            self.save()
        return answered


class Handler(BaseHTTPRequestHandler):
    state: State = None

    def log_message(self, *args):
        pass

    def reply(self, status: int, body):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def body(self):
        return json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0))) or b"{}")

    def signed_in(self) -> bool:
        if self.headers.get("Authorization") == f"Bearer {KEY}":
            return True
        self.reply(401, {"error": {"message": "That key isn't right."}})
        return False

    def do_GET(self):
        parts = urllib.parse.urlsplit(self.path)
        if parts.path == "/_taken":
            with self.state.lock:
                return self.reply(200, self.state.data["taken"])
        if parts.path == "/messages":
            if not self.signed_in():
                return
            query = urllib.parse.parse_qs(parts.query)
            limit = int(query.get("limit", ["100"])[0])
            offset = int(query.get("offset", ["0"])[0])
            with self.state.lock:
                self.state.answer(datetime.now(timezone.utc).replace(tzinfo=None), only_due=True)
                messages = self.state.data["messages"]
                page = messages[offset:offset + limit]
                return self.reply(200, {"data": page, "has_more": offset + len(page) < len(messages)})
        return self.reply(404, {"error": {"message": "no such route"}})

    def do_POST(self):
        path = urllib.parse.urlsplit(self.path).path
        if path == "/_fail":
            with self.state.lock:
                self.state.failing = self.body()
            return self.reply(200, {"ok": True})
        if path == "/_answer":
            with self.state.lock:
                answered = self.state.answer(datetime.now(timezone.utc).replace(tzinfo=None), only_due=False)
            return self.reply(200, {"answered": answered})
        if path not in WRITES:
            return self.reply(404, {"error": {"message": "no such route"}})
        if not self.signed_in():
            return
        key = self.headers.get("Idempotency-Key")
        if not key:
            return self.reply(400, {"error": {"message": "Send an Idempotency-Key, so a retry can't do this twice."}})
        values = self.body()
        with self.state.lock:
            failing = self.state.failing
            mode = failing.get("mode") if failing.get("times", 0) > 0 else None
            if mode:
                failing["times"] -= 1
            if mode == "busy":
                return self.reply(503, {"error": {"message": "We're busy. Try again later."}})
            if mode == "refuse":
                return self.reply(400, {"error": {"message": "We can't take this."}})
            # The same key gets the same reply, and nothing happens twice.
            saved = self.state.data["replies"].get(key)
            if saved is None:
                needed, _ = WRITES[path]
                missing = [name for name in needed if values.get(name) in (None, "")]
                if missing:
                    return self.reply(422, {"error": {"message": f"This needs {', '.join(missing)}."}})
                if values["supplier_account"] in UNKNOWN_ACCOUNTS:
                    return self.reply(422, {"error": {"message": f"We have no account {values['supplier_account']}."}})
                number = self.state.number()
                taken = {**values, "path": path, "key": key, "received_at": datetime.now(timezone.utc).replace(tzinfo=None).isoformat()}
                saved = {"received": True}
                if path == "/orders":
                    taken["supplier_reference"] = saved["supplier_reference"] = f"SO-{number}"
                else:
                    taken["supplier_reference"] = None
                    saved["request"] = f"REQ-{number}"
                self.state.data["taken"].append(taken)
                self.state.data["replies"][key] = saved
                self.state.save()
        if mode == "drop":
            # It was taken, and the reply never arrives.
            self.close_connection = True
            self.connection.shutdown(2)
            return
        return self.reply(200, saved)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, default=0)
    parser.add_argument("--state")
    parser.add_argument("--answer-after", type=float)
    parser.add_argument("--forever", action="store_true", help="keep running even when stdin closes")
    args = parser.parse_args()
    Handler.state = State(args.state, args.answer_after)
    server = ThreadingHTTPServer(("127.0.0.1", args.port), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    print(json.dumps({"port": server.server_address[1]}), flush=True)
    if args.forever:
        while True:
            time.sleep(3600)
    sys.stdin.read()
    server.shutdown()
    return 0


if __name__ == "__main__":
    sys.exit(main())
