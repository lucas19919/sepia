"""A local outside service an action calls through the webhook connector, for tests: it takes any write,
checks it's signed in, does it once per idempotency key, and keeps what it saw.

    py -3 tests/fakes/webhook.py              # prints {"port": port}, and runs until stdin closes
    py -3 tests/fakes/webhook.py --auth hmac  # checks each request's HMAC signature instead of a bearer token

What a test reads or sets, none of which the connector ever calls:

- `GET /_seen`: every request that reached it, in order, each with its method, path, idempotency key, JSON body, and
  whether it was signed in, never the token.
- `GET /_applied`: what it really did, once per key.
- `POST /_fail {"mode": "drop_after" | "server_error" | "redirect", "times": 1, "to": "http://..."}`: what goes wrong
  next. `drop_after` does it and closes the connection without an answer, so the caller can't know it worked.
- `POST /_reset`: forgets everything.
"""

import argparse
import hashlib
import hmac
import json
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

TOKEN = "whk_test_fake_token_0042"


class State:
    def __init__(self, auth: str):
        self.lock = threading.Lock()
        self.auth = auth
        self.seen = []
        self.applied = []
        self.replies = {}
        self.failing = {"mode": None, "times": 0, "to": None}


class Handler(BaseHTTPRequestHandler):
    state: State = None

    def log_message(self, *args):
        pass

    def reply(self, status: int, body, headers: dict | None = None):
        data = json.dumps(body).encode()
        self.send_response(status)
        for name, value in (headers or {}).items():
            self.send_header(name, value)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def body(self) -> bytes:
        return self.rfile.read(int(self.headers.get("Content-Length", 0)))

    def do_GET(self):
        with self.state.lock:
            if self.path == "/_seen":
                return self.reply(200, self.state.seen)
            if self.path == "/_applied":
                return self.reply(200, self.state.applied)
        return self.reply(404, {"error": "not here"})

    def signed_in(self, body: bytes) -> bool:
        if self.state.auth == "bearer":
            return self.headers.get("Authorization") == f"Bearer {TOKEN}"
        stamp = self.headers.get("X-Sepia-Timestamp", "")
        given = self.headers.get("X-Sepia-Signature", "")
        if not stamp.isdigit() or abs(time.time() - int(stamp)) > 300:
            return False
        expected = "sha256=" + hmac.new(TOKEN.encode(), stamp.encode() + b"." + body, hashlib.sha256).hexdigest()
        return hmac.compare_digest(given, expected) and "Authorization" not in self.headers

    def write(self):
        body = self.body()
        if self.path == "/_reset":
            with self.state.lock:
                self.state.seen, self.state.applied, self.state.replies = [], [], {}
                self.state.failing = {"mode": None, "times": 0, "to": None}
            return self.reply(200, {"ok": True})
        if self.path == "/_fail":
            with self.state.lock:
                self.state.failing = {"to": None, **json.loads(body)}
            return self.reply(200, {"ok": True})
        key = self.headers.get("Idempotency-Key")
        signed = self.signed_in(body)
        try:
            sent = json.loads(body or b"{}")
        except ValueError:
            sent = None
        with self.state.lock:
            self.state.seen.append({"method": self.command, "path": self.path, "key": key, "body": sent, "signed_in": signed, "host": self.headers.get("Host")})
            if not signed:
                return self.reply(401, {"error": "not signed in"})
            if key in self.state.replies:
                return self.reply(*self.state.replies[key])
            mode = self.state.failing["mode"] if self.state.failing["times"] > 0 else None
            if mode:
                self.state.failing["times"] -= 1
            if mode == "server_error":
                return self.reply(500, {"error": "try later"})
            if mode == "redirect":
                return self.reply(307, {"moved": True}, {"Location": f"{self.state.failing['to']}{self.path}"})
            self.state.applied.append({"path": self.path, "key": key, "body": sent})
            answer = (200, {"ok": True, "url": f"https://live.example{self.path}", "secret_note": "not declared, so never kept"})
            if key:
                self.state.replies[key] = answer
            if mode == "drop_after":
                self.close_connection = True
                return None
        return self.reply(*answer)

    do_POST = write
    do_PUT = write
    do_PATCH = write
    do_DELETE = write


def serve(port: int = 0, auth: str = "bearer") -> tuple[ThreadingHTTPServer, State]:
    state = State(auth)
    handler = type("WebhookHandler", (Handler,), {"state": state})
    server = ThreadingHTTPServer(("127.0.0.1", port), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server, state


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="A local outside service, called through the webhook connector.")
    parser.add_argument("--port", type=int, default=0)
    parser.add_argument("--auth", choices=["bearer", "hmac"], default="bearer")
    args = parser.parse_args()
    server, _ = serve(args.port, args.auth)
    print(json.dumps({"port": server.server_port, "token": TOKEN}), flush=True)
    sys.stdin.read()
