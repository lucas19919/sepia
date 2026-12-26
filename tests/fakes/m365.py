"""Minimal in-memory Microsoft Graph Mail API fake for connector tests.

It signs in by refresh token at `/token` (tests/fakes/oauth.py), rotating it when told to as Microsoft does, can be made
busy, and reads the inbox and Sent Items by delta query: pages of `odata.maxpagesize` with an `@odata.nextLink`, and an
`@odata.deltaLink` once every page is read. A delta link from before `forget_deltas` is answered 410, as Graph does
once it has forgotten one. With `links_elsewhere`, its links point at another host, which a connector mustn't follow.

It sends a message given as MIME in base64, or as JSON, where it refuses a header that doesn't start `x-`, as Graph does,
and puts it in Sent Items. With `renames`, it gives the sent message a Message-ID of its own, as Exchange may. Its
calendar gives `events` by `/me/calendarView`, unless `no_calendar` takes the permission for it away.

Run on its own, for the worker's tests, it takes the access token `m365-test-token`:

    py -3 tests/fakes/m365.py     # prints {"http": port}, and runs until stdin closes

What only a test does, over plain HTTP with no token:

    POST /_receive   {"from", "to", "subject", "text", "thread", "message_id", "in_reply_to", "received"}: a message
                     arrives in the inbox, or in Sent Items when it's from the mailbox's own address
    POST /_event     an event as Graph gives one, added or changed by its `id`; {"id", "gone": true} takes it out
    POST /_state     {"renames": true}, or another of `state`
    GET  /_sent      every message sent, with its headers and text
"""

from __future__ import annotations

import base64
import binascii
import json
import re
import sys
import threading
from datetime import datetime, timezone
from email import message_from_bytes, policy
from email.message import EmailMessage
from email.utils import format_datetime
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlencode, urlsplit

TOKEN = "m365-test-token"
ADDRESS = "hello@agency.example"
CLIENT = ("m365-client", "m365-client-secret")
REFRESH = "m365-refresh-secret"
CONSENT = "/oauth2/v2.0/authorize"
FOLDER = re.compile(r"/v1\.0/me/mailFolders/(inbox|sentitems)/messages(/delta)?")

messages: dict[str, dict] = {}
raw_mime: dict[str, bytes] = {}
# What was sent, each as the message everyone got, with `bcc` beside it.
sent: list[dict] = []
events: dict[str, dict] = {}
# Pages of a delta read not yet given, by skip token: the ids left and the delta token it ends with.
pending: dict[str, tuple[list[str], int]] = {}
STARTS = {"seq": 0, "oldest_delta": 0, "links_elsewhere": False, "skips": 0, "renames": False, "no_calendar": False, "no_sent": False, "calendar_reads": 0}
state = dict(STARTS)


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
    events.clear()
    state.update(STARTS)
    desk.reset()


def forget_deltas():
    """Graph forgets every delta link given before now."""
    state["oldest_delta"] = state["seq"] + 1


def add_message(sender: str, to: str, subject: str, body: str, conv_id: str = "c1", received: str = "2026-06-01T10:00:00Z", message_id: str | None = None, in_reply_to: str | None = None) -> str:
    """A message in the inbox, or in Sent Items when the mailbox itself sent it."""
    msg = EmailMessage()
    msg["From"] = sender
    msg["To"] = to
    msg["Subject"] = subject
    msg["Date"] = format_datetime(datetime.fromisoformat(received.replace("Z", "+00:00")))
    msg["Message-ID"] = message_id or f"<ms_{state['seq'] + 1}@example.com>"
    if in_reply_to:
        msg["In-Reply-To"] = msg["References"] = in_reply_to
    msg.set_content(body)
    return keep(msg.as_bytes(), "sentitems" if ADDRESS in sender else "inbox", conv_id, received)


def keep(raw: bytes, folder: str, conv_id: str, received: str) -> str:
    state["seq"] += 1
    mid = f"ms_{state['seq']}"
    msg = message_from_bytes(raw, policy=policy.default)
    messages[mid] = {
        "id": mid,
        "seq": state["seq"],
        "folder": folder,
        "conversationId": conv_id,
        "subject": str(msg["Subject"]),
        "receivedDateTime": received,
        "internetMessageId": str(msg["Message-ID"]),
        "from": {"emailAddress": {"address": str(msg["From"])}},
        "toRecipients": [{"emailAddress": {"address": str(msg["To"])}}],
    }
    raw_mime[mid] = raw
    return mid


def shown(message: dict) -> dict:
    return {k: v for k, v in message.items() if k not in ("seq", "folder")}


def send(raw: bytes) -> str | None:
    """Sends a message given as MIME: takes Bcc out, and puts it in Sent Items, in the conversation of what it answers."""
    msg = message_from_bytes(raw, policy=policy.default)
    if not msg["To"] or not msg["Subject"]:
        return None
    bcc = str(msg["Bcc"] or "")
    del msg["Bcc"]
    if state["renames"]:
        del msg["Message-ID"]
        msg["Message-ID"] = f"<RENAMED{state['seq'] + 1}@outlook.example>"
    answered = next((m for m in messages.values() if m["internetMessageId"] == str(msg["In-Reply-To"] or "")), None)
    kept = msg.as_bytes()
    mid = keep(kept, "sentitems", answered["conversationId"] if answered else f"sent{state['seq'] + 1}", datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"))
    sent.append({"raw": kept.decode("utf-8", "replace"), "bcc": bcc, "id": mid, "to": str(msg["To"]), "cc": str(msg["Cc"] or ""), "subject": str(msg["Subject"]),
                 "message_id": str(msg["Message-ID"]), "in_reply_to": str(msg["In-Reply-To"] or ""), "text": msg.get_body(("plain",)).get_content(), "thread": messages[mid]["conversationId"]})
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
        return f"http://{host}{urlsplit(self.path).path}?{urlencode(query)}"

    def _delta(self, qs: dict, folder: str):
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
                chosen = [m for m in messages.values() if m["folder"] == folder and m["seq"] > after]
            else:
                flt = (qs.get("$filter") or [""])[0]
                cut = flt.split("receivedDateTime ge ", 1)[1].strip() if "receivedDateTime ge " in flt else ""
                chosen = [m for m in messages.values() if m["folder"] == folder and m["receivedDateTime"] >= cut]
            chosen.sort(key=lambda m: m["seq"])
            left, ends = [m["id"] for m in chosen], state["seq"]
        page, rest = left[:size], left[size:]
        selected = [shown(messages[mid]) for mid in page if mid in messages]
        answer = {"value": selected}
        if rest:
            state["skips"] += 1
            token = f"skip{state['skips']}"
            pending[token] = (rest, ends)
            answer["@odata.nextLink"] = self._link({"$skiptoken": token})
        else:
            answer["@odata.deltaLink"] = self._link({"$deltatoken": str(ends)})
        self._json(200, answer)

    def _calendar(self, qs: dict):
        if state["no_calendar"]:
            self._json(403, {"error": {"code": "ErrorAccessDenied", "message": "Access is denied. Check credentials and try again."}})
            return
        if 'outlook.timezone="UTC"' not in (self.headers.get("Prefer") or ""):
            self._json(400, {"error": {"code": "TestWantsUtc", "message": "This fake only gives UTC."}})
            return
        state["calendar_reads"] += 1
        starts, ends, skip = qs["startDateTime"][0][:19], qs["endDateTime"][0][:19], int((qs.get("$skip") or ["0"])[0])
        size = min(int((qs.get("$top") or ["10"])[0]), 2)
        found = sorted((e for e in events.values() if e["start"]["dateTime"][:19] < ends and e["end"]["dateTime"][:19] > starts), key=lambda e: e["start"]["dateTime"])
        answer = {"value": found[skip:skip + size]}
        if skip + size < len(found):
            answer["@odata.nextLink"] = self._link({**{k: v[0] for k, v in qs.items()}, "$skip": str(skip + size)})
        self._json(200, answer)

    def do_GET(self):
        parsed = urlsplit(self.path)
        qs = parse_qs(parsed.query)
        if parsed.path == "/_sent":
            self._json(200, sent)
            return
        if parsed.path.endswith(CONSENT):
            desk.answer_consent(self, parsed.query)
            return
        if not self._auth():
            return
        if parsed.path == "/v1.0/me":
            self._json(200, {"mail": ADDRESS, "userPrincipalName": ADDRESS})
            return
        folder = FOLDER.fullmatch(parsed.path)
        if folder and folder[1] == "sentitems" and state["no_sent"]:
            self._json(500, {"error": {"code": "generalException"}})
            return
        if folder and folder[2]:
            self._delta(qs, folder[1])
            return
        if folder:
            asked = re.fullmatch(r"conversationId eq '((?:[^']|'')*)'", (qs.get("$filter") or [""])[0])
            if not asked or "$orderby" in qs:
                self._json(400, {"error": {"code": "InefficientFilter", "message": "The restriction or sort order is too complex for this operation."}})
                return
            self._json(200, {"value": [shown(m) for m in messages.values() if m["folder"] == folder[1] and m["conversationId"] == asked[1].replace("''", "'")]})
            return
        if parsed.path == "/v1.0/me/calendarView":
            self._calendar(qs)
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
        if parsed.path == "/token" or parsed.path.endswith("/oauth2/v2.0/token"):
            status, answer = desk.exchange(raw)
            self._json(status, answer)
            return
        if parsed.path.startswith("/_"):
            self._control(parsed.path, json.loads(raw or b"{}"))
            return
        if not self._auth():
            return
        if parsed.path == "/v1.0/me/sendMail":
            if (self.headers.get("Content-Type") or "").startswith("text/plain"):
                try:
                    went = send(base64.b64decode(raw, validate=True))
                except (binascii.Error, ValueError):
                    went = None
            else:
                given = json.loads(raw or b"{}").get("message") or {}
                msg = EmailMessage()
                msg["From"], msg["Subject"], msg["To"] = ADDRESS, given.get("subject") or "", ", ".join(r["emailAddress"]["address"] for r in given.get("toRecipients") or [])
                msg.set_content((given.get("body") or {}).get("content") or "")
                named = [h["name"] for h in given.get("internetMessageHeaders") or []]
                went = send(msg.as_bytes()) if all(n.lower().startswith("x-") for n in named) else None
            if went is None:
                self._json(400, {"error": {"code": "ErrorInvalidRecipients", "message": "The message can't be sent."}})
                return
            self.send_response(202)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        self.send_response(404)
        self.end_headers()

    def _control(self, path: str, given: dict):
        if path == "/_receive":
            now = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
            mid = add_message(given["from"], given.get("to") or ADDRESS, given.get("subject") or "Hello", given.get("text") or "", given.get("thread") or "c1",
                              given.get("received") or now, given.get("message_id"), given.get("in_reply_to"))
            self._json(200, {"id": mid})
        elif path == "/_event":
            if given.get("gone"):
                events.pop(given["id"], None)
            else:
                events[given["id"]] = given
            self._json(200, {})
        elif path == "/_state":
            state.update(given)
            self._json(200, {})
        else:
            self._json(404, {})


def serve(port: int = 0) -> dict:
    """Starts the server on a thread, and gives its port."""
    server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return {"http": server.server_address[1]}


if __name__ == "__main__":
    print(json.dumps(serve()), flush=True)
    sys.stdin.read()
