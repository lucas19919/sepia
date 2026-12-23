"""A local server shaped like Slack, for tests: its Web API on one side, and Slack sending signed requests on the other.

    py -3 tests/fakes/slack.py     # prints {"port": port}, and runs until stdin closes
    py -3 tests/fakes/slack.py --port PORT   # the same, on that port, as the browser tests run it

Slack's Web API, as Sepia calls it, at /api/METHOD:
- `chat.postMessage` and `chat.update` need the bot token `xoxb-fake-token`, keep what they were sent, and answer
  `{"ok": true, "ts": ...}`.
- Anything else answers `{"ok": false, "error": "unknown_method"}`.

What a test drives it with:
- `GET /_posts` lists every call it kept, in order, as `{"method": ..., "body": ...}`.
- `POST /_fail` with a list says how the next calls go wrong, one entry each: `{"status": 429, "retry_after": 0}`
  answers that status without keeping the post, `{"error": "channel_not_found"}` answers `ok: false`, and
  `{"drop": true}` keeps the post, as Slack would have posted it, then closes the connection without answering.
- `POST /_send` with `{"url", "secret", "kind", "body"}` posts to Sepia as Slack does, signed with `secret`. `kind` is
  `events` (a JSON body), `commands` (a form) or `interactivity` (a form whose `payload` is the JSON `body`).
  `"timestamp"` sets the request's time, and `"bad_signature": true` signs it wrongly. It answers
  `{"status", "body"}` with what Sepia said.

It stands in for Slack's shape, and can't prove how Slack itself behaves.
"""

import hashlib
import hmac
import json
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

TOKEN = "xoxb-fake-token"


class State:
    def __init__(self):
        self.lock = threading.Lock()
        self.posts = []
        self.failures = []
        self.next_ts = 1000


STATE = State()


def sign(secret: str, timestamp: str, body: str) -> str:
    digest = hmac.new(secret.encode(), f"v0:{timestamp}:{body}".encode(), hashlib.sha256).hexdigest()
    return f"v0={digest}"


def send_as_slack(order: dict) -> dict:
    kind = order["kind"]
    if kind == "events":
        body = json.dumps(order["body"])
        content_type = "application/json"
    elif kind == "commands":
        body = urllib.parse.urlencode(order["body"])
        content_type = "application/x-www-form-urlencoded"
    else:
        body = urllib.parse.urlencode({"payload": json.dumps(order["body"])})
        content_type = "application/x-www-form-urlencoded"
    timestamp = str(order.get("timestamp", int(time.time())))
    signature = sign(order["secret"], timestamp, body)
    if order.get("bad_signature"):
        signature = sign(order["secret"] + "-wrong", timestamp, body)
    request = urllib.request.Request(
        f"{order['url'].rstrip('/')}/api/slack/{kind}",
        data=body.encode(),
        method="POST",
        headers={"Content-Type": content_type, "X-Slack-Request-Timestamp": timestamp, "X-Slack-Signature": signature},
    )
    try:
        with urllib.request.urlopen(request, timeout=60) as response:
            return {"status": response.status, "body": response.read().decode()}
    except urllib.error.HTTPError as error:
        return {"status": error.code, "body": error.read().decode()}


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"

    def log_message(self, *args):
        pass

    def reply(self, status: int, value, headers=None):
        data = json.dumps(value).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        for name, val in (headers or {}).items():
            self.send_header(name, val)
        self.end_headers()
        self.wfile.write(data)

    def read_body(self) -> str:
        length = int(self.headers.get("Content-Length") or 0)
        return self.rfile.read(length).decode() if length else ""

    def do_GET(self):
        if self.path == "/_posts":
            with STATE.lock:
                return self.reply(200, list(STATE.posts))
        self.reply(404, {"ok": False, "error": "not_found"})

    def do_POST(self):
        text = self.read_body()
        if self.path == "/_fail":
            with STATE.lock:
                STATE.failures.extend(json.loads(text or "[]"))
            return self.reply(200, {"ok": True})
        if self.path == "/_send":
            return self.reply(200, send_as_slack(json.loads(text)))
        if not self.path.startswith("/api/"):
            return self.reply(404, {"ok": False, "error": "not_found"})
        method = self.path[len("/api/"):]
        if self.headers.get("Authorization") != f"Bearer {TOKEN}":
            return self.reply(200, {"ok": False, "error": "invalid_auth"})
        if method not in ("chat.postMessage", "chat.update"):
            return self.reply(200, {"ok": False, "error": "unknown_method"})
        try:
            body = json.loads(text)
        except ValueError:
            return self.reply(200, {"ok": False, "error": "invalid_json"})
        with STATE.lock:
            failure = STATE.failures.pop(0) if STATE.failures else None
            if failure and "status" in failure:
                pass
            elif failure and "error" in failure:
                pass
            else:
                STATE.next_ts += 1
                ts = f"{STATE.next_ts}.000100"
                STATE.posts.append({"method": method, "body": body, "ts": ts})
        if failure and "status" in failure:
            return self.reply(failure["status"], {"ok": False, "error": "ratelimited"}, {"Retry-After": str(failure.get("retry_after", 1))})
        if failure and "error" in failure:
            return self.reply(200, {"ok": False, "error": failure["error"]})
        if failure and failure.get("drop"):
            # Posted, as far as Slack is concerned, but the answer never arrives.
            self.close_connection = True
            return
        self.reply(200, {"ok": True, "channel": body.get("channel"), "ts": body.get("ts") or ts})


def main():
    port = int(sys.argv[sys.argv.index("--port") + 1]) if "--port" in sys.argv else 0
    server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    print(json.dumps({"port": server.server_address[1]}), flush=True)
    sys.stdin.read()
    server.shutdown()


if __name__ == "__main__":
    main()
