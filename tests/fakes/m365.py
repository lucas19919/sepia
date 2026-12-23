"""Minimal in-memory Microsoft Graph Mail API fake for connector tests.

It signs in by refresh token at `/token` (tests/fakes/oauth.py), rotating it when told to as Microsoft does, can be made
busy, and reads the inbox by delta query: pages of `odata.maxpagesize` with an `@odata.nextLink`, and an
`@odata.deltaLink` once every page is read. A delta link from before `forget_deltas` is answered 410, as Graph does
once it has forgotten one. With `links_elsewhere`, its links point at another host, which a connector mustn't follow.
"""

from __future__ import annotations

import json
from email.message import EmailMessage
from http.server import BaseHTTPRequestHandler
from urllib.parse import parse_qs, urlencode, urlsplit

TOKEN = "m365-test-token"
ADDRESS = "hello@agency.example"
CLIENT = ("m365-client", "m365-client-secret")
REFRESH = "m365-refresh-secret"
DELTA = "/v1.0/me/mailFolders/inbox/messages/delta"

messages: dict[str, dict] = {}
raw_mime: dict[str, bytes] = {}
sent: list[dict] = []
# Pages of a delta read not yet given, by skip token: the ids left and the delta token it ends with.
pending: dict[str, tuple[list[str], int]] = {}
state = {"seq": 0, "oldest_delta": 0, "links_elsewhere": False, "skips": 0}


def _load_desk():
    import importlib.util
    from pathlib import Path

    spec = importlib.util.spec_from_file_location("fake_oauth_m365", Path(__file__).resolve().parent / "oauth.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.Desk(CLIENT, REFRESH, TOKEN)


desk = _load_desk()


def reset():
    messages.clear()
    raw_mime.clear()
    sent.clear()
    pending.clear()
    state.update(seq=0, oldest_delta=0, links_elsewhere=False, skips=0)
    desk.reset()


def forget_deltas():
    """Graph forgets every delta link given before now."""
    state["oldest_delta"] = state["seq"] + 1


def add_message(sender: str, to: str, subject: str, body: str, conv_id: str = "c1", received: str = "2026-06-01T10:00:00Z") -> str:
    state["seq"] += 1
    mid = f"ms_{state['seq']}"
    msg = EmailMessage()
    msg["From"] = sender
    msg["To"] = to
    msg["Subject"] = subject
    msg["Date"] = "Mon, 01 Jun 2026 10:00:00 +0000"
    msg["Message-ID"] = f"<{mid}@example.com>"
    msg.set_content(body)
    messages[mid] = {
        "id": mid,
        "seq": state["seq"],
        "conversationId": conv_id,
        "subject": subject,
        "receivedDateTime": received,
        "from": {"emailAddress": {"address": sender}},
        "toRecipients": [{"emailAddress": {"address": to}}],
    }
    raw_mime[mid] = msg.as_bytes()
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

    def _link(self, query: dict) -> str:
        host = "graph.evil.example" if state["links_elsewhere"] else self.headers.get("Host")
        return f"http://{host}{DELTA}?{urlencode(query)}"

    def _delta(self, qs: dict):
        size = 10
        prefer = self.headers.get("Prefer") or ""
        if "odata.maxpagesize=" in prefer:
            size = int(prefer.split("odata.maxpagesize=", 1)[1].split(",")[0])
        if "$skiptoken" in qs:
            left, ends = pending.pop(qs["$skiptoken"][0], (None, 0))
            if left is None:
                self._json(410, {"error": {"code": "syncStateNotFound", "message": "The sync state was not found."}})
                return
        else:
            if "$deltatoken" in qs:
                after = int(qs["$deltatoken"][0])
                if after < state["oldest_delta"]:
                    self._json(410, {"error": {"code": "syncStateNotFound", "message": "The sync state was not found."}})
                    return
                chosen = [m for m in messages.values() if m["seq"] > after]
            else:
                flt = (qs.get("$filter") or [""])[0]
                cut = flt.split("receivedDateTime ge ", 1)[1].strip() if "receivedDateTime ge " in flt else ""
                chosen = [m for m in messages.values() if m["receivedDateTime"] >= cut]
            chosen.sort(key=lambda m: m["seq"])
            left, ends = [m["id"] for m in chosen], state["seq"]
        page, rest = left[:size], left[size:]
        selected = [{k: v for k, v in messages[mid].items() if k != "seq"} for mid in page if mid in messages]
        answer = {"value": selected}
        if rest:
            state["skips"] += 1
            token = f"skip{state['skips']}"
            pending[token] = (rest, ends)
            answer["@odata.nextLink"] = self._link({"$skiptoken": token})
        else:
            answer["@odata.deltaLink"] = self._link({"$deltatoken": str(ends)})
        self._json(200, answer)

    def do_GET(self):
        if not self._auth():
            return
        parsed = urlsplit(self.path)
        qs = parse_qs(parsed.query)
        if parsed.path == "/v1.0/me":
            self._json(200, {"mail": ADDRESS, "userPrincipalName": ADDRESS})
            return
        if parsed.path == DELTA:
            self._delta(qs)
            return
        if parsed.path.startswith("/v1.0/me/messages/") and parsed.path.endswith("/$value"):
            mid = parsed.path[len("/v1.0/me/messages/"):-len("/$value")]
            data = raw_mime.get(mid)
            if data is None:
                self.send_response(404)
                self.end_headers()
                return
            self.send_response(200)
            self.send_header("Content-Type", "text/plain")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return
        self.send_response(404)
        self.end_headers()

    def do_POST(self):
        parsed = urlsplit(self.path)
        length = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(length)
        if parsed.path == "/token":
            status, answer = desk.exchange(raw)
            self._json(status, answer)
            return
        if not self._auth():
            return
        body = json.loads(raw or b"{}")
        if parsed.path == "/v1.0/me/sendMail":
            sent.append(body)
            self.send_response(202)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        self.send_response(404)
        self.end_headers()
