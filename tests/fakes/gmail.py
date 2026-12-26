"""Minimal in-memory Gmail REST API fake for connector tests.

It signs in by refresh token at `/token` (tests/fakes/oauth.py), which can rotate it, can be made busy, lists history in
pages of `HISTORY_PAGE`, and lets history older than `oldest_history` go, answering 404 as Gmail does.

Run on its own, for the worker's tests, it takes the access token `gmail-test-token`:

    py -3 tests/fakes/gmail.py     # prints {"http": port}, and runs until stdin closes

What only a test does, over plain HTTP with no token:

    POST /_receive   {"from", "to", "subject", "text", "thread", "message_id"}: a message arrives in the inbox
"""

from __future__ import annotations

import base64
import json
import sys
import threading
from email.message import EmailMessage
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit

TOKEN = "gmail-test-token"
ADDRESS = "hello@agency.example"
CLIENT = ("gmail-client", "gmail-client-secret")
REFRESH = "gmail-refresh-secret"
CONSENT = "/o/oauth2/v2/auth"
HISTORY_PAGE = 2

messages: dict[str, dict] = {}
sent: list[dict] = []
history_id = 100
oldest_history = 0
_seq = 0


def _load_desk():
    import importlib.util
    from pathlib import Path

    spec = importlib.util.spec_from_file_location("fake_oauth_gmail", Path(__file__).resolve().parent / "oauth.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.Desk(CLIENT, REFRESH, TOKEN)


desk = _load_desk()


def reset():
    global history_id, oldest_history, _seq
    messages.clear()
    sent.clear()
    history_id = 100
    oldest_history = 0
    _seq = 0
    desk.reset()


def forget_history():
    """Gmail lets the history before now go, so a cursor from before it has expired."""
    global oldest_history
    oldest_history = history_id + 1


def add_message(sender: str, to: str, subject: str, body: str, thread_id: str = "t1", message_id: str | None = None, labels: list[str] | None = None) -> str:
    global history_id, _seq
    _seq += 1
    history_id += 1
    mid = f"m_{_seq}"
    msg = EmailMessage()
    msg["From"] = sender
    msg["To"] = to
    msg["Subject"] = subject
    msg["Date"] = "Mon, 01 Jun 2026 10:00:00 +0000"
    msg["Message-ID"] = message_id or f"<{mid}@example.com>"
    msg.set_content(body)
    raw = base64.urlsafe_b64encode(msg.as_bytes()).decode("ascii").rstrip("=")
    messages[mid] = {
        "id": mid,
        "threadId": thread_id,
        "labelIds": labels or (["SENT"] if sender == ADDRESS else ["INBOX"]),
        "raw": raw,
        "historyId": history_id,
    }
    return mid


class Handler(BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        pass

    def _auth(self) -> bool:
        busy = desk.turn_away()
        if busy:
            self.send_response(busy[0])
            if busy[1] is not None:
                self.send_header("Retry-After", busy[1])
            self.send_header("Content-Length", "0")
            self.end_headers()
            return False
        if not desk.authorised(self.headers.get("Authorization")):
            self.send_response(401)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return False
        return True

    def _json(self, status: int, payload: dict):
        body = json.dumps(payload).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        parsed = urlsplit(self.path)
        qs = parse_qs(parsed.query)
        if parsed.path.endswith(CONSENT):
            desk.answer_consent(self, parsed.query)
            return
        if not self._auth():
            return
        if parsed.path == "/gmail/v1/users/me/profile":
            self._json(200, {"emailAddress": ADDRESS, "historyId": str(history_id)})
            return
        if parsed.path == "/gmail/v1/users/me/messages":
            self._json(200, {"messages": [{"id": m["id"], "threadId": m["threadId"]} for m in messages.values()]})
            return
        if parsed.path == "/gmail/v1/users/me/history":
            start = int((qs.get("startHistoryId") or ["0"])[0])
            if start < oldest_history:
                self._json(404, {"error": {"code": 404, "message": "Requested entity was not found."}})
                return
            offset = int((qs.get("pageToken") or ["0"])[0])
            added = [{"id": str(m["historyId"]), "messagesAdded": [{"message": {"id": m["id"], "threadId": m["threadId"]}}]} for m in messages.values() if m["historyId"] > start]
            page = {"history": added[offset:offset + HISTORY_PAGE], "historyId": str(history_id)}
            if offset + HISTORY_PAGE < len(added):
                page["nextPageToken"] = str(offset + HISTORY_PAGE)
            self._json(200, page)
            return
        if parsed.path.startswith("/gmail/v1/users/me/messages/"):
            mid = parsed.path[len("/gmail/v1/users/me/messages/"):]
            m = messages.get(mid)
            if not m:
                self.send_response(404)
                self.end_headers()
                return
            self._json(200, m)
            return
        self.send_response(404)
        self.end_headers()

    def do_POST(self):
        parsed = urlsplit(self.path)
        if parsed.path == "/token":
            length = int(self.headers.get("Content-Length") or 0)
            status, answer = desk.exchange(self.rfile.read(length))
            self._json(status, answer)
            return
        if parsed.path == "/_receive":
            length = int(self.headers.get("Content-Length") or 0)
            m = json.loads(self.rfile.read(length) or b"{}")
            mid = add_message(m["from"], m.get("to") or ADDRESS, m["subject"], m["text"], m.get("thread") or "t1", m.get("message_id"))
            self._json(200, {"id": mid})
            return
        if not self._auth():
            return
        length = int(self.headers.get("Content-Length") or 0)
        body = json.loads(self.rfile.read(length) or b"{}")
        if parsed.path == "/gmail/v1/users/me/messages/send":
            raw_b64 = body.get("raw") or ""
            pad = "=" * (-len(raw_b64) % 4)
            raw = base64.urlsafe_b64decode(raw_b64 + pad)
            tid = body.get("threadId") or f"t_{len(sent) + 1}"
            sent.append({"raw": raw.decode("utf-8", errors="replace"), "threadId": tid})
            self._json(200, {"id": f"sent_{len(sent)}", "threadId": tid})
            return
        self.send_response(404)
        self.end_headers()


def main() -> int:
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()
    print(json.dumps({"http": server.server_address[1]}), flush=True)
    sys.stdin.read()
    server.shutdown()
    return 0


if __name__ == "__main__":
    sys.exit(main())
