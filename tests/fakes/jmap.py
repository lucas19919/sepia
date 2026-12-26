"""A local JMAP mail server (RFC 8620 and RFC 8621), shaped like Stalwart's, for tests. No mail leaves it.

It speaks enough JMAP for the mail connector's JMAP side: the session at /.well-known/jmap (moved, as Stalwart moves it,
to /jmap/session on the same host), Mailbox/get, Identity/get, Email/get, Email/query, Email/changes, Thread/get,
Email/set (create and destroy) and EmailSubmission/set (create, with onSuccessUpdateEmail), and downloading a message
whole. It has Inbox, Sent, Drafts and Trash, and one identity, hello@agency.example. Plain HTTP, so the connector only
reaches it on this machine with `jmap://`. The login is `sepia` and `mail-test-password`, or the API key
`jmap-test-api-key` as a bearer token.

    py -3 tests/fakes/jmap.py          # prints {"http": port}, and runs until stdin closes

The connector's login for it is `jmap://sepia:mail-test-password@127.0.0.1:PORT?from=hello@agency.example`.

Messages join a thread when they name one of its messages in In-Reply-To or References, as a server threads them, or
when `/_receive` says `thread_of` another message's id, as a server that also threads by subject would.

What a test can do, on the same port:
- POST /_receive puts a message in Inbox (or `mailbox: "sent"`), from `from`, to `to`, with `subject`, `text`, and
  optionally `message_id`, `in_reply_to`, `references` and `thread_of`. It answers with the message's `id` and `threadId`.
- GET /_sent lists each message submitted, with its `from`, `to`, `subject`, `text`, `message_id`, `in_reply_to` and
  `references`.
- GET /_requests lists every request: its `method`, `path`, whether its login was `ok`, and the JMAP `calls` it made.
- POST /_fail {"mode": ...}: "submission" refuses the next submission; "drop" closes the next submitting request's
  connection once it's done, without answering; "changes" makes the next Email/changes answer cannotCalculateChanges.
- POST /_session {"api_host": "localhost"} names another host in the session's apiUrl.

Several mailboxes, as the mail server Sepia runs has: the master user `sepia-master` with `master-test-secret`
signs in to any address's own mailbox as `ADDRESS%sepia-master`, with that address as its account and identity.
`/_receive` with `account: ADDRESS` puts a message in that mailbox, `cc` (addresses, separated by commas) adds a Cc
header, `html` adds an HTML part beside its text, and `attachments: [{name, type, text}]` attaches files to it, or `base64` in place of `text`. `GET /jmap/eventsource/` streams `state` events as
the signed-in mailbox's mail changes, for at most ten seconds.

Sending: `/_sent` also gives each message's `cc`, the Cc it was made with, `bcc`, the envelope's recipients that are in
neither its To nor its Cc, and `header_bcc`, any Bcc the message itself was made with, which should always be empty.

Calendars and contacts (JMAP for Calendars, and JMAP for Contacts, RFC 9610): the session offers both, and answers
CalendarEvent/query (by `after` and `before`) and CalendarEvent/get, and ContactCard/query and ContactCard/get, for the
signed-in mailbox. `utcStart` and `utcEnd` are given only for an event that was put with them, as a server that works
them out would.
- POST /_event puts a CalendarEvent (JSCalendar: `uid`, `title`, `start`, `timeZone`, `duration`, `participants`, ...)
  in `account`'s calendar, or the identity's. POST /_card puts a ContactCard (JSContact) in `account`'s address book.
- POST /_session {"without": ["calendars", "contacts"]} takes those out of the session, and {"utc": false} makes a
  CalendarEvent/get that asks for `utcStart` or `utcEnd` fail with invalidArguments.
- POST /_fail {"mode": "calendars"} or {"mode": "contacts"} makes the next CalendarEvent/query or ContactCard/query
  fail with serverFail.
"""

import argparse
import base64
import json
import re
import sys
import threading
import time
import urllib.parse
from datetime import datetime, timedelta, timezone
from zoneinfo import ZoneInfo
from email.message import EmailMessage
from email.utils import format_datetime
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

USER = "sepia"
PASSWORD = "mail-test-password"
API_KEY = "jmap-test-api-key"
ACCOUNT = "a1"
IDENTITY = "hello@agency.example"
BOXES = {"inbox": "mb-inbox", "sent": "mb-sent", "drafts": "mb-drafts", "trash": "mb-trash"}
MASTER = "sepia-master"
MASTER_SECRET = "master-test-secret"


def account_of(owner: str) -> str:
    return ACCOUNT if owner == IDENTITY else f"a-{owner}"


class State:
    def __init__(self):
        self.lock = threading.Lock()
        self.emails = {}
        self.blobs = {}
        self.next_blob = 1
        self.log = []  # (state number, "created" or "updated", email id)
        self.number = 0
        self.next_id = 1
        self.next_thread = 1
        self.sent = []
        self.requests = []
        self.failing = None
        self.api_host = None
        self.port = 0
        self.events = []
        self.cards = []
        self.without = []
        self.utc = True


STATE = State()


def ids(value) -> list:
    if value is None:
        return []
    if isinstance(value, str):
        value = [value]
    return [str(v).strip().strip("<>") for v in value if str(v).strip()]


def now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%fZ")


def thread_for(refers: list, thread_of: str | None, owner: str = IDENTITY) -> str:
    for email in STATE.emails.values():
        if email.get("owner", IDENTITY) != owner:
            continue
        if email["messageId"] in refers or (thread_of and email["messageId"] == thread_of):
            return email["threadId"]
    STATE.next_thread += 1
    return f"t{STATE.next_thread - 1}"


def keep(sender: str, to: list, subject: str, text: str, message_id: str, in_reply_to: list, references: list, boxes: dict, keywords: dict, thread_of=None, received=None, owner: str = IDENTITY, attached: list | None = None, cc: list | None = None, html: str | None = None) -> dict:
    """Keeps one message, as raw RFC 5322 and its JMAP properties. Called with the lock held."""
    message = EmailMessage()
    message["From"] = sender
    message["To"] = ", ".join(to)
    if cc:
        message["Cc"] = ", ".join(cc)
    message["Subject"] = subject
    message["Date"] = format_datetime(datetime.now(timezone.utc))
    message["Message-ID"] = f"<{message_id}>"
    if in_reply_to:
        message["In-Reply-To"] = " ".join(f"<{i}>" for i in in_reply_to)
    if references:
        message["References"] = " ".join(f"<{i}>" for i in references)
    message.set_content(text)
    if html:
        message.add_alternative(html, subtype="html")
    for part in attached or []:
        maintype, _, subtype = (part.get("type") or "text/plain").partition("/")
        data = base64.b64decode(part["base64"]) if "base64" in part else part.get("text", "").encode()
        message.add_attachment(data, maintype=maintype, subtype=subtype or "plain", filename=part.get("name") or "file.txt")
    raw = bytes(message)
    email_id = f"e{STATE.next_id}"
    STATE.next_id += 1
    email = {
        "id": email_id,
        "blobId": f"b-{email_id}",
        "threadId": thread_for(in_reply_to + references, thread_of, owner),
        "owner": owner,
        "mailboxIds": dict(boxes),
        "keywords": dict(keywords),
        "from": [{"email": sender}],
        "to": [{"email": t} for t in to],
        "cc": [{"email": c} for c in cc or []],
        "subject": subject,
        "messageId": message_id,
        "inReplyTo": in_reply_to,
        "references": references,
        "receivedAt": received or now(),
        "size": len(raw),
        "raw": raw,
        "text": text,
    }
    STATE.emails[email_id] = email
    STATE.number += 1
    STATE.log.append((STATE.number, "created", email_id))
    return email


def shown(email: dict, properties) -> dict:
    names = properties or ["id", "blobId", "threadId", "mailboxIds", "keywords", "from", "to", "subject", "receivedAt", "size"]
    out = {}
    for name in names:
        if name == "messageId":
            out[name] = [email["messageId"]]
        elif name in email and name not in ("raw", "text", "owner"):
            out[name] = email[name]
    out["id"] = email["id"]
    return out


def matches(email: dict, condition: dict) -> bool:
    if "operator" in condition:
        results = [matches(email, c) for c in condition.get("conditions") or []]
        return {"AND": all, "OR": any, "NOT": lambda r: not any(r)}[condition["operator"]](results)
    if "inMailbox" in condition and not email["mailboxIds"].get(condition["inMailbox"]):
        return False
    if "after" in condition and email["receivedAt"][:19] < condition["after"][:19]:
        return False
    return True


def event_times(event: dict) -> tuple[datetime, datetime]:
    """When an event starts and ends in UTC, as a server works it out to answer a query."""
    if event.get("utcStart"):
        starts = datetime.fromisoformat(event["utcStart"].replace("Z", "+00:00"))
    else:
        zone = event.get("timeZone")
        starts = datetime.fromisoformat(event["start"]).replace(tzinfo=ZoneInfo(zone) if zone else timezone.utc).astimezone(timezone.utc)
    if event.get("utcEnd"):
        return starts, datetime.fromisoformat(event["utcEnd"].replace("Z", "+00:00"))
    found = re.fullmatch(r"P(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?)?", event.get("duration") or "PT0S")
    days, hours, minutes = (int(n or 0) for n in found.groups()) if found else (0, 0, 0)
    return starts, starts + timedelta(days=days, hours=hours, minutes=minutes)


def picked(item: dict, properties) -> dict:
    """An event or card with only the properties asked for, as /get gives it."""
    out = {k: v for k, v in item.items() if k != "owner" and (properties is None or k in properties)}
    out["id"] = item["id"]
    return out


def state_name() -> str:
    return f"s{STATE.number}"


def method(name: str, args: dict, created: dict, out: list, call_id: str, owner: str = IDENTITY):
    """One JMAP method call for the signed-in mailbox, answered into `out`. Called with the lock held."""
    ACCOUNT = account_of(owner)
    IDENTITY = owner
    if args.get("accountId") not in (None, ACCOUNT):
        out.append(["error", {"type": "accountNotFound"}, call_id])
        return
    everything = STATE.emails
    mine = {i: e for i, e in everything.items() if e.get("owner", globals()["IDENTITY"]) == owner}
    STATE.emails = mine
    try:
        _method(name, args, created, out, call_id, ACCOUNT, IDENTITY)
    finally:
        for i, e in STATE.emails.items():
            everything[i] = e
        for i in set(mine) - set(STATE.emails):
            everything.pop(i, None)
        STATE.emails = everything


def _method(name: str, args: dict, created: dict, out: list, call_id: str, ACCOUNT: str, IDENTITY: str):
    if name == "Mailbox/get":
        out.append([name, {"accountId": ACCOUNT, "state": "m1", "list": [{"id": i, "role": r, "name": r.title()} for r, i in BOXES.items()], "notFound": []}, call_id])
    elif name == "Identity/get":
        out.append([name, {"accountId": ACCOUNT, "state": "i1", "list": [{"id": "id-1", "email": IDENTITY, "name": "Agency"}], "notFound": []}, call_id])
    elif name == "Email/get":
        wanted = args.get("ids")
        found = [shown(STATE.emails[i], args.get("properties")) for i in (wanted if wanted is not None else list(STATE.emails)) if i in STATE.emails]
        missing = [i for i in wanted or [] if i not in STATE.emails]
        out.append([name, {"accountId": ACCOUNT, "state": state_name(), "list": found, "notFound": missing}, call_id])
    elif name == "Email/query":
        listed = sorted((e for e in STATE.emails.values() if matches(e, args.get("filter") or {})), key=lambda e: (e["receivedAt"], e["id"]))
        position, limit = int(args.get("position") or 0), int(args.get("limit") or 256)
        out.append([name, {"accountId": ACCOUNT, "queryState": state_name(), "position": position, "ids": [e["id"] for e in listed[position : position + limit]], "total": len(listed), "canCalculateChanges": False}, call_id])
    elif name == "Email/changes":
        since = str(args.get("sinceState") or "")
        if STATE.failing == "changes" or not since.startswith("s") or not since[1:].isdigit() or int(since[1:]) > STATE.number:
            if STATE.failing == "changes":
                STATE.failing = None
            out.append(["error", {"type": "cannotCalculateChanges"}, call_id])
            return
        after = [entry for entry in STATE.log if entry[0] > int(since[1:])]
        most = int(args.get("maxChanges") or 1000)
        taken, more = after[:most], len(after) > most
        new = taken[-1][0] if taken and more else STATE.number
        created = [i for _, kind, i in taken if kind == "created" and i in STATE.emails]
        updated = [i for _, kind, i in taken if kind == "updated" and i in STATE.emails and i not in created]
        out.append([name, {"accountId": ACCOUNT, "oldState": since, "newState": f"s{new}", "hasMoreChanges": more, "created": created, "updated": updated, "destroyed": []}, call_id])
    elif name == "Thread/get":
        threads = []
        for thread in args.get("ids") or []:
            emails = sorted((e for e in STATE.emails.values() if e["threadId"] == thread), key=lambda e: (e["receivedAt"], e["id"]))
            if emails:
                threads.append({"id": thread, "emailIds": [e["id"] for e in emails]})
        out.append([name, {"accountId": ACCOUNT, "state": state_name(), "list": threads, "notFound": []}, call_id])
    elif name == "Email/set":
        answer = {"accountId": ACCOUNT, "oldState": state_name(), "created": {}, "notCreated": {}, "destroyed": [], "notDestroyed": {}}
        for creation, props in (args.get("create") or {}).items():
            text = ""
            for part in props.get("textBody") or []:
                text += ((props.get("bodyValues") or {}).get(part.get("partId")) or {}).get("value", "")
            message_ids = ids(props.get("messageId")) or [f"made-{STATE.next_id}@fake.example"]
            email = keep(
                (props.get("from") or [{}])[0].get("email", ""),
                [t.get("email", "") for t in props.get("to") or []],
                props.get("subject") or "",
                text,
                message_ids[0],
                ids(props.get("inReplyTo")),
                ids(props.get("references")),
                props.get("mailboxIds") or {},
                props.get("keywords") or {},
                owner=IDENTITY,
                cc=[c.get("email", "") for c in props.get("cc") or []],
            )
            email["bcc"] = [b.get("email", "") for b in props.get("bcc") or []]
            attachments = []
            for att in props.get("attachments") or []:
                blob = STATE.blobs.get(att.get("blobId"))
                if blob is None:
                    answer["notCreated"][creation] = {"type": "blobNotFound"}
                    STATE.emails.pop(email["id"], None)
                    email = None
                    break
                attachments.append({"name": att.get("name"), "type": att.get("type"), "blobId": att.get("blobId"), "size": len(blob["data"]), "base64": base64.b64encode(blob["data"]).decode()})
            if email is None:
                continue
            email["attachments"] = attachments
            created[f"#{creation}"] = email["id"]
            answer["created"][creation] = {"id": email["id"], "blobId": email["blobId"], "threadId": email["threadId"], "size": email["size"]}
        for email_id in args.get("destroy") or []:
            if STATE.emails.pop(email_id, None):
                answer["destroyed"].append(email_id)
        answer["newState"] = state_name()
        out.append([name, answer, call_id])
    elif name in ("CalendarEvent/query", "ContactCard/query"):
        mode = "calendars" if name.startswith("Calendar") else "contacts"
        if STATE.failing == mode:
            STATE.failing = None
            # A real server's description can quote what it was sent, so this one quotes the login, which mustn't be passed on.
            out.append(["error", {"type": "serverFail", "description": f"{IDENTITY} {PASSWORD} {MASTER_SECRET}"}, call_id])
            return
        items = [i for i in (STATE.events if mode == "calendars" else STATE.cards) if i["owner"] == IDENTITY]
        if mode == "calendars":
            window = args.get("filter") or {}
            after = datetime.fromisoformat(window["after"].replace("Z", "+00:00")) if window.get("after") else None
            before = datetime.fromisoformat(window["before"].replace("Z", "+00:00")) if window.get("before") else None
            items = [e for e in items if (after is None or event_times(e)[1] >= after) and (before is None or event_times(e)[0] < before)]
            items.sort(key=lambda e: event_times(e)[0])
        position, limit = int(args.get("position") or 0), min(int(args.get("limit") or 256), 256)
        out.append([name, {"accountId": ACCOUNT, "queryState": "q1", "position": position, "ids": [i["id"] for i in items[position : position + limit]], "total": len(items), "canCalculateChanges": False}, call_id])
    elif name in ("CalendarEvent/get", "ContactCard/get"):
        properties = args.get("properties")
        if name == "CalendarEvent/get" and not STATE.utc and properties and ({"utcStart", "utcEnd"} & set(properties)):
            out.append(["error", {"type": "invalidArguments"}, call_id])
            return
        pool = {i["id"]: i for i in (STATE.events if name.startswith("Calendar") else STATE.cards) if i["owner"] == IDENTITY}
        wanted = args.get("ids")
        if wanted is not None and len(wanted) > 500:
            out.append(["error", {"type": "requestTooLarge"}, call_id])
            return
        found = [picked(pool[i], properties) for i in (wanted if wanted is not None else list(pool)) if i in pool]
        out.append([name, {"accountId": ACCOUNT, "state": "c1", "list": found, "notFound": [i for i in wanted or [] if i not in pool]}, call_id])
    elif name == "EmailSubmission/set":
        answer = {"accountId": ACCOUNT, "created": {}, "notCreated": {}}
        updates = {}
        for creation, props in (args.get("create") or {}).items():
            email_id = created.get(props.get("emailId"), props.get("emailId"))
            email = STATE.emails.get(email_id)
            if STATE.failing == "submission":
                STATE.failing = None
                answer["notCreated"][creation] = {"type": "forbiddenFrom", "description": "refused hello@agency.example"}
                continue
            if email is None or props.get("identityId") != "id-1":
                answer["notCreated"][creation] = {"type": "invalidProperties"}
                continue
            rcpt = [r.get("email") for r in ((props.get("envelope") or {}).get("rcptTo") or [])] or [t["email"] for t in email["to"]]
            shown_to = {t["email"].lower() for t in email["to"] + email.get("cc", [])}
            STATE.sent.append({
                "from": email["from"][0]["email"],
                "to": rcpt,
                "cc": [c["email"] for c in email.get("cc", [])],
                "bcc": [r for r in rcpt if r.lower() not in shown_to],
                "header_bcc": email.get("bcc") or [],
                "subject": email["subject"],
                "text": email["text"],
                "message_id": f"<{email['messageId']}>",
                "in_reply_to": " ".join(f"<{i}>" for i in email["inReplyTo"]),
                "references": " ".join(f"<{i}>" for i in email["references"]),
                "attachments": email.get("attachments") or [],
            })
            answer["created"][creation] = {"id": f"sub-{len(STATE.sent)}"}
            updates[f"#{creation}"] = email_id
        out.append([name, answer, call_id])
        changed = {}
        for reference, patch in (args.get("onSuccessUpdateEmail") or {}).items():
            email_id = updates.get(reference)
            if not email_id:
                continue
            email = STATE.emails[email_id]
            for path, value in patch.items():
                kind, _, key = path.partition("/")
                target = email["mailboxIds"] if kind == "mailboxIds" else email["keywords"]
                if value is None:
                    target.pop(key, None)
                else:
                    target[key] = value
            STATE.number += 1
            STATE.log.append((STATE.number, "updated", email_id))
            changed[email_id] = None
        if changed:
            out.append(["Email/set", {"accountId": ACCOUNT, "updated": changed, "newState": state_name()}, call_id])
    else:
        out.append(["error", {"type": "unknownMethod"}, call_id])


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"

    def log_message(self, *args):
        pass

    def reply(self, status: int, body, headers: dict | None = None, raw: bytes | None = None):
        data = raw if raw is not None else json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "message/rfc822" if raw is not None else "application/json")
        self.send_header("Content-Length", str(len(data)))
        for name, value in (headers or {}).items():
            self.send_header(name, value)
        self.end_headers()
        self.wfile.write(data)

    def signed_in(self) -> str:
        self.owner = IDENTITY
        given = self.headers.get("Authorization") or ""
        if given == f"Bearer {API_KEY}":
            return "ok"
        if given.startswith("Basic "):
            try:
                user, _, password = base64.b64decode(given[6:]).decode().partition(":")
            except ValueError:
                return "bad"
            address, sep, master = user.rpartition("%")
            if sep and master == MASTER and password == MASTER_SECRET and "@" in address:
                self.owner = address.lower()
                return "ok"
            return "ok" if (user, password) == (USER, PASSWORD) else "bad"
        return "none" if not given else "bad"

    def note(self, login: str, calls=None):
        with STATE.lock:
            STATE.requests.append({"method": self.command, "path": self.path, "login": login, "host": self.headers.get("Host"), "calls": calls or [], "mailbox": getattr(self, "owner", IDENTITY)})

    def do_GET(self):
        if self.path == "/_sent":
            with STATE.lock:
                return self.reply(200, list(STATE.sent))
        if self.path == "/_requests":
            with STATE.lock:
                return self.reply(200, list(STATE.requests))
        login = self.signed_in()
        self.note(login)
        if login != "ok":
            return self.reply(401, {"type": "about:blank", "status": 401, "detail": "You have to sign in"}, {"WWW-Authenticate": 'Basic realm="Stalwart"'})
        if self.path == "/.well-known/jmap":
            return self.reply(307, {}, {"Location": "/jmap/session"})
        if self.path == "/jmap/session":
            host = STATE.api_host or "127.0.0.1"
            base = f"http://127.0.0.1:{STATE.port}"
            account = account_of(self.owner)
            capabilities = {"urn:ietf:params:jmap:core": {"maxObjectsInGet": 500}, "urn:ietf:params:jmap:mail": {}, "urn:ietf:params:jmap:submission": {}}
            primary = {"urn:ietf:params:jmap:mail": account, "urn:ietf:params:jmap:submission": account}
            for kind in ("calendars", "contacts"):
                if kind not in STATE.without:
                    capabilities[f"urn:ietf:params:jmap:{kind}"] = {}
                    primary[f"urn:ietf:params:jmap:{kind}"] = account
            return self.reply(200, {
                "capabilities": capabilities,
                "accounts": {account: {"name": self.owner, "isPersonal": True, "isReadOnly": False, "accountCapabilities": {}}},
                "primaryAccounts": primary,
                "username": USER if self.owner == IDENTITY else self.owner,
                "apiUrl": f"http://{host}:{STATE.port}/jmap/",
                "downloadUrl": base + "/jmap/download/{accountId}/{blobId}/{name}?accept={type}",
                "uploadUrl": base + "/jmap/upload/{accountId}/",
                "eventSourceUrl": base + "/jmap/eventsource/?types={types}&closeafter={closeafter}&ping={ping}",
                "state": "session-1",
            })
        if self.path.startswith("/jmap/eventsource/"):
            return self.events()
        if self.path.startswith("/jmap/download/"):
            parts = urllib.parse.urlsplit(self.path).path.split("/")
            blob = urllib.parse.unquote(parts[4]) if len(parts) > 4 else ""
            with STATE.lock:
                email = next((e for e in STATE.emails.values() if e["blobId"] == blob and e.get("owner", IDENTITY) == self.owner), None)
            if email is None:
                return self.reply(404, {"type": "about:blank", "status": 404})
            return self.reply(200, None, raw=email["raw"])
        self.reply(404, {"error": "not_found"})

    def events(self):
        """The signed-in mailbox's state changes, as an event source, for at most ten seconds."""
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        account = account_of(self.owner)

        def mine() -> int:
            with STATE.lock:
                return len([e for e in STATE.emails.values() if e.get("owner", IDENTITY) == self.owner])

        seen, ends = mine(), time.monotonic() + 10
        try:
            while time.monotonic() < ends:
                time.sleep(0.1)
                now_count = mine()
                if now_count != seen:
                    seen = now_count
                    data = json.dumps({"@type": "StateChange", "changed": {account: {"Email": state_name()}}})
                    self.wfile.write(f"event: state\ndata: {data}\n\n".encode())
                    self.wfile.flush()
        except OSError:
            pass
        self.close_connection = True

    def do_POST(self):
        length = int(self.headers.get("Content-Length") or 0)
        raw_body = self.rfile.read(length) if length else b""
        if self.path.startswith("/jmap/upload/"):
            login = self.signed_in()
            self.note(login)
            if login != "ok":
                return self.reply(401, {"type": "about:blank", "status": 401})
            ctype = self.headers.get("Content-Type") or "application/octet-stream"
            with STATE.lock:
                blob_id = f"u{STATE.next_blob}"
                STATE.next_blob += 1
                STATE.blobs[blob_id] = {"type": ctype, "data": raw_body}
            return self.reply(201, {"accountId": ACCOUNT, "blobId": blob_id, "type": ctype, "size": len(raw_body)})
        body = json.loads(raw_body or b"{}")
        if self.path == "/_receive":
            with STATE.lock:
                mailbox = BOXES.get(body.get("mailbox") or "inbox")
                email = keep(
                    body.get("from", ""),
                    [body.get("to") or body.get("account") or IDENTITY],
                    body.get("subject", ""),
                    body.get("text", ""),
                    ids(body.get("message_id"))[0] if body.get("message_id") else f"r{time.time_ns()}@outside.example",
                    ids(body.get("in_reply_to")),
                    ids(body.get("references")),
                    {mailbox: True},
                    {"$seen": True} if mailbox == BOXES["sent"] else {},
                    (ids(body.get("thread_of")) or [None])[0],
                    body.get("received_at"),
                    owner=(body.get("account") or IDENTITY).lower(),
                    attached=body.get("attachments"),
                    cc=[c.strip() for c in str(body.get("cc") or "").split(",") if c.strip()],
                    html=body.get("html"),
                )
            return self.reply(200, {"id": email["id"], "threadId": email["threadId"]})
        if self.path in ("/_event", "/_card"):
            with STATE.lock:
                pool = STATE.events if self.path == "/_event" else STATE.cards
                item = {k: v for k, v in body.items() if k != "account"}
                item["owner"] = (body.get("account") or IDENTITY).lower()
                item["id"] = f"{'ev' if self.path == '/_event' else 'cd'}{len(pool) + 1}"
                item.setdefault("uid", f"uid-{item['id']}")
                pool.append(item)
            return self.reply(200, {"id": item["id"], "uid": item["uid"]})
        if self.path == "/_fail":
            with STATE.lock:
                STATE.failing = body.get("mode")
            return self.reply(200, {"failing": STATE.failing})
        if self.path == "/_session":
            with STATE.lock:
                if "api_host" in body:
                    STATE.api_host = body.get("api_host")
                if "without" in body:
                    STATE.without = list(body.get("without") or [])
                if "utc" in body:
                    STATE.utc = bool(body.get("utc"))
            return self.reply(200, {"api_host": STATE.api_host, "without": STATE.without, "utc": STATE.utc})
        login = self.signed_in()
        calls = [c[0] for c in body.get("methodCalls") or [] if isinstance(c, list) and c]
        self.note(login, calls)
        if login != "ok":
            return self.reply(401, {"type": "about:blank", "status": 401})
        if self.path != "/jmap/":
            return self.reply(404, {"error": "not_found"})
        out, created = [], {}
        with STATE.lock:
            for name, args, call_id in body.get("methodCalls") or []:
                method(name, args or {}, created, out, call_id, self.owner)
            drop = STATE.failing == "drop" and "EmailSubmission/set" in calls
            if drop:
                STATE.failing = None
        if drop:
            self.close_connection = True
            self.connection.close()
            return
        self.reply(200, {"methodResponses": out, "sessionState": "session-1"})


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--http", type=int, default=0)
    parser.add_argument("--forever", action="store_true", help="keep running even when stdin closes")
    args = parser.parse_args()
    server = ThreadingHTTPServer(("127.0.0.1", args.http), Handler)
    server.daemon_threads = True
    STATE.port = server.server_address[1]
    threading.Thread(target=server.serve_forever, daemon=True).start()
    print(json.dumps({"http": STATE.port}), flush=True)
    if args.forever:
        while True:
            time.sleep(3600)
    sys.stdin.read()
    server.shutdown()
    return 0


if __name__ == "__main__":
    sys.exit(main())
