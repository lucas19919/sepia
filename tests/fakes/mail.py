"""A local mail server, shaped like any SMTP and IMAP server, for tests and for the unseen sample. No mail leaves it.

It speaks enough SMTP for the mail connector: EHLO, AUTH PLAIN and LOGIN, MAIL, RCPT, DATA, RSET, NOOP and QUIT, with no
TLS, so the connector only reaches it on this machine with `security=none`. The login is `sepia` and `mail-test-password`.
Every message it takes is kept, and a small HTTP server beside it says what it took.

It also has one IMAP folder, INBOX, holding the replies a test puts there, which the connector reads back: CAPABILITY,
LOGIN, SELECT and EXAMINE, UID SEARCH (by UID range, SINCE a day, or ALL), UID FETCH, NOOP and LOGOUT. Every command it's
sent is kept, so a test can check the connector only ever reads. A message fetched with BODY[] from a folder opened with
SELECT is marked seen, as a real server would.

    py -3 tests/fakes/mail.py          # prints {"smtp": port, "imap": port, "http": port}, and runs until stdin closes
    py -3 tests/fakes/mail.py --smtp 8796 --http 8797 --imap 8798 --forever

The connector's login for it is
`smtp://sepia:mail-test-password@127.0.0.1:PORT?security=none&from=billing@unseen.example&imap=IMAP_PORT&imap_security=none`.

What a test can do: GET /_sent lists each message taken, with its `from`, `to` (every recipient in the envelope),
`subject`, `text`, `message_id`, the `in_reply_to` and `references` a reply names, `cc`, the addresses in its Cc
header, `bcc`, the envelope's recipients in neither its To nor its Cc, and `header_bcc`, any Bcc header it came with,
which should always be empty.
POST /_fail {"mode": ..., "times": n} makes the next messages fail:
- "refuse_recipient": RCPT gets 550, so nothing is taken;
- "busy": the connection gets 421 at once, so nothing is taken;
- "refuse_data": the end of the message gets 554, so nothing is taken;
- "drop": the message is taken, and the connection closes before its 250, so the sender can't know.
POST /_clear forgets what it took.

POST /_receive puts a message in INBOX, from `from`, `to`, `subject`, `text`, and optionally `in_reply_to`,
`references` (message ids, with or without their angle brackets), `message_id`, `html` (sent as the HTML part, with
`text` as the plain one unless it's left out) and `headers` (more headers, by name), or from `raw`, a whole message. It
answers with the message's `uid`. GET /_inbox lists INBOX, each with its `uid` and whether it's `seen`. GET /_imap lists
every IMAP command, as its name and arguments. POST /_renumber gives INBOX a new UIDVALIDITY and new UIDs, as a server
does when a folder is rebuilt.
"""

import argparse
import base64
import json
import socketserver
import sys
import threading
import time
import re
from datetime import date, datetime, timezone
from email import message_from_string, policy
from email.message import EmailMessage
from email.utils import format_datetime, getaddresses
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

USER = "sepia"
PASSWORD = "mail-test-password"


class State:
    def __init__(self):
        self.lock = threading.Lock()
        self.sent = []
        self.failing = None
        self.times = 0
        self.inbox = []
        self.validity = 1
        self.next_uid = 1
        self.imap_log = []

    def failure(self, *modes: str) -> str | None:
        """Takes one failure of one of these modes, if one is set."""
        with self.lock:
            if self.failing in modes and self.times > 0:
                self.times -= 1
                return self.failing
            return None


STATE = State()


class Smtp(socketserver.StreamRequestHandler):
    def say(self, line: str):
        self.wfile.write((line + "\r\n").encode())
        self.wfile.flush()

    def read_line(self) -> str | None:
        line = self.rfile.readline(65536)
        if not line:
            return None
        return line.decode("utf-8", "replace").rstrip("\r\n")

    def handle(self):
        if STATE.failure("busy"):
            self.say("421 4.3.2 Too busy, try later")
            return
        self.say("220 fake-mail ESMTP ready")
        signed_in, sender, recipients = False, None, []
        while True:
            line = self.read_line()
            if line is None:
                return
            verb, _, rest = line.partition(" ")
            verb = verb.upper()
            if verb in ("EHLO", "HELO"):
                if verb == "EHLO":
                    self.wfile.write(b"250-fake-mail\r\n250-AUTH PLAIN LOGIN\r\n250 8BITMIME\r\n")
                    self.wfile.flush()
                else:
                    self.say("250 fake-mail")
            elif verb == "AUTH":
                signed_in = self.auth(rest)
                if not signed_in:
                    self.say("535 5.7.8 Authentication failed")
                else:
                    self.say("235 2.7.0 Authenticated")
            elif verb == "MAIL":
                if not signed_in:
                    self.say("530 5.7.0 Authentication required")
                    continue
                sender, recipients = rest.split(":", 1)[-1].strip().strip("<>"), []
                self.say("250 2.1.0 OK")
            elif verb == "RCPT":
                if sender is None:
                    self.say("503 5.5.1 MAIL first")
                    continue
                address = rest.split(":", 1)[-1].strip().strip("<>")
                if STATE.failure("refuse_recipient"):
                    # A real server quotes the address it refused, so this does too, and the connector mustn't pass it on.
                    self.say(f"550 5.1.1 <{address}>: Recipient address rejected")
                    continue
                recipients.append(address)
                self.say("250 2.1.5 OK")
            elif verb == "DATA":
                if not recipients:
                    self.say("503 5.5.1 RCPT first")
                    continue
                self.say("354 End data with <CR><LF>.<CR><LF>")
                lines = []
                while True:
                    part = self.read_line()
                    if part is None:
                        return
                    if part == ".":
                        break
                    lines.append(part[1:] if part.startswith("..") else part)
                if STATE.failure("refuse_data"):
                    self.say("554 5.7.1 Message refused")
                else:
                    dropped = STATE.failure("drop")
                    self.keep(sender, recipients, "\r\n".join(lines))
                    if dropped:
                        return
                    self.say("250 2.0.0 OK: queued")
                sender, recipients = None, []
            elif verb == "RSET":
                sender, recipients = None, []
                self.say("250 2.0.0 OK")
            elif verb == "NOOP":
                self.say("250 2.0.0 OK")
            elif verb == "QUIT":
                self.say("221 2.0.0 Bye")
                return
            else:
                self.say("502 5.5.2 Command not recognized")

    def auth(self, rest: str) -> bool:
        mechanism, _, initial = rest.partition(" ")
        mechanism = mechanism.upper()
        try:
            if mechanism == "PLAIN":
                if not initial:
                    self.say("334 ")
                    initial = self.read_line() or ""
                _, user, password = base64.b64decode(initial).decode().split("\0")
            elif mechanism == "LOGIN":
                self.say("334 VXNlcm5hbWU6")
                user = base64.b64decode(self.read_line() or "").decode()
                self.say("334 UGFzc3dvcmQ6")
                password = base64.b64decode(self.read_line() or "").decode()
            else:
                return False
        except (ValueError, UnicodeDecodeError):
            return False
        return user == USER and password == PASSWORD

    def keep(self, sender: str, recipients: list, raw: str):
        message = message_from_string(raw, policy=policy.default)
        body = message.get_body(("plain",))
        shown = {a.lower() for _, a in getaddresses([str(v) for v in (message.get_all("To") or []) + (message.get_all("Cc") or [])]) if a}
        with STATE.lock:
            STATE.sent.append({
                "from": sender,
                "to": recipients,
                "header_to": str(message["To"] or ""),
                "cc": [a for _, a in getaddresses([str(v) for v in message.get_all("Cc") or []]) if a],
                "bcc": [r for r in recipients if r.lower() not in shown],
                "header_bcc": str(message["Bcc"] or ""),
                "subject": str(message["Subject"] or ""),
                "message_id": str(message["Message-ID"] or ""),
                "in_reply_to": str(message["In-Reply-To"] or ""),
                "references": str(message["References"] or ""),
                "text": body.get_content().replace("\r\n", "\n") if body else "",
                "received_at": time.time(),
            })


MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
TOKEN = re.compile(r'"((?:[^"\\]|\\.)*)"|(\S+)')


def tokens(text: str) -> list[str]:
    """An IMAP command's arguments, with quoted strings unquoted."""
    out = []
    for quoted, atom in TOKEN.findall(text):
        out.append(re.sub(r"\\(.)", r"\1", quoted) if atom == "" else atom)
    return out


def receive(body: dict) -> int:
    """Puts one message in INBOX, and gives its UID."""
    if body.get("raw"):
        raw = body["raw"].encode("utf-8") if isinstance(body["raw"], str) else bytes(body["raw"])
    else:
        message = EmailMessage()
        message["From"] = body.get("from", "someone@outside.example")
        message["To"] = body.get("to", "billing@unseen.example")
        message["Subject"] = body.get("subject", "")
        message["Date"] = format_datetime(datetime.now(timezone.utc))
        message["Message-ID"] = body.get("message_id") or f"<reply-{time.time_ns()}@outside.example>"

        def bracketed(value):
            values = value if isinstance(value, list) else [value]
            return " ".join(v if v.startswith("<") else f"<{v}>" for v in values if v)

        if body.get("in_reply_to"):
            message["In-Reply-To"] = bracketed(body["in_reply_to"])
        if body.get("references"):
            message["References"] = bracketed(body["references"])
        for name, value in (body.get("headers") or {}).items():
            message[name] = value
        if body.get("text") is not None:
            message.set_content(body["text"])
        if body.get("html") is not None:
            if body.get("text") is None:
                message.set_content(body["html"], subtype="html")
            else:
                message.add_alternative(body["html"], subtype="html")
        raw = message.as_bytes(policy=policy.SMTP)
    with STATE.lock:
        uid = STATE.next_uid
        STATE.next_uid += 1
        STATE.inbox.append({"uid": uid, "raw": raw, "day": datetime.now(timezone.utc).date(), "seen": False})
        return uid


class Imap(socketserver.StreamRequestHandler):
    def say(self, line: str):
        self.wfile.write((line + "\r\n").encode())
        self.wfile.flush()

    def handle(self):
        self.say("* OK [CAPABILITY IMAP4rev1 AUTH=PLAIN] fake-mail IMAP4rev1 ready")
        signed_in, chosen = False, None
        while True:
            line = self.rfile.readline(65536)
            if not line:
                return
            line = line.decode("utf-8", "replace").rstrip("\r\n")
            tag, _, rest = line.partition(" ")
            verb, _, rest = rest.partition(" ")
            verb = verb.upper()
            args = tokens(rest)
            if verb == "UID" and args:
                verb, args = f"UID {args[0].upper()}", args[1:]
            with STATE.lock:
                # The password isn't kept, so a test can't confuse it with what the connector sent.
                STATE.imap_log.append({"command": verb, "args": args[:1] if verb == "LOGIN" else args})
            if verb == "CAPABILITY":
                self.say("* CAPABILITY IMAP4rev1 AUTH=PLAIN")
                self.say(f"{tag} OK CAPABILITY completed")
            elif verb == "NOOP":
                self.say(f"{tag} OK NOOP completed")
            elif verb == "LOGOUT":
                self.say("* BYE fake-mail logging out")
                self.say(f"{tag} OK LOGOUT completed")
                return
            elif verb == "LOGIN":
                if len(args) == 2 and args[0] == USER and args[1] == PASSWORD:
                    signed_in = True
                    self.say(f"{tag} OK LOGIN completed")
                else:
                    # A real server can say who it refused, so this does too, and the connector mustn't pass it on.
                    self.say(f"{tag} NO [AUTHENTICATIONFAILED] Invalid credentials for {args[0] if args else ''}")
            elif not signed_in:
                self.say(f"{tag} BAD Log in first")
            elif verb in ("SELECT", "EXAMINE"):
                if not args or args[0].upper() != "INBOX":
                    self.say(f"{tag} NO [NONEXISTENT] No such folder")
                    continue
                chosen = verb
                with STATE.lock:
                    count, validity, following = len(STATE.inbox), STATE.validity, STATE.next_uid
                self.say("* FLAGS (\\Seen \\Answered \\Flagged \\Deleted \\Draft)")
                self.say(f"* {count} EXISTS")
                self.say("* 0 RECENT")
                self.say(f"* OK [UIDVALIDITY {validity}] UIDs valid")
                self.say(f"* OK [UIDNEXT {following}] Predicted next UID")
                self.say(f"{tag} OK [{'READ-ONLY' if verb == 'EXAMINE' else 'READ-WRITE'}] {verb} completed")
            elif chosen is None:
                self.say(f"{tag} BAD Choose a folder first")
            elif verb == "UID SEARCH":
                self.say("* SEARCH " + " ".join(str(u) for u in self.search(args)))
                self.say(f"{tag} OK SEARCH completed")
            elif verb == "UID FETCH" and args:
                wanted = set(self.uids(args[0]))
                what = " ".join(args[1:]).upper()
                with STATE.lock:
                    found = [(n + 1, m) for n, m in enumerate(STATE.inbox) if m["uid"] in wanted]
                for number, message in found:
                    if "BODY.PEEK[]" not in what and chosen == "SELECT":
                        message["seen"] = True
                    raw = message["raw"]
                    self.wfile.write(f"* {number} FETCH (UID {message['uid']} BODY[] {{{len(raw)}}}\r\n".encode() + raw + b")\r\n")
                self.say(f"{tag} OK FETCH completed")
            else:
                self.say(f"{tag} BAD Command not recognized")

    def uids(self, spec: str) -> list[int]:
        with STATE.lock:
            present = [m["uid"] for m in STATE.inbox]
        highest = max(present) if present else 0
        out = []
        for part in spec.split(","):
            low, _, high = part.partition(":")
            low = highest if low == "*" else int(low)
            high = low if not high else (highest if high == "*" else int(high))
            low, high = min(low, high), max(low, high)
            out.extend(u for u in present if low <= u <= high)
        return out

    def search(self, args: list[str]) -> list[int]:
        upper = [a.upper() for a in args]
        if upper[:1] == ["UID"] and len(args) > 1:
            return self.uids(args[1])
        if upper[:1] == ["SINCE"] and len(args) > 1:
            day, month, year = args[1].split("-")
            since = date(int(year), MONTHS.index(month.title()) + 1, int(day))
            with STATE.lock:
                return [m["uid"] for m in STATE.inbox if m["day"] >= since]
        with STATE.lock:
            return [m["uid"] for m in STATE.inbox]


class Control(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def reply(self, status: int, body):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.path == "/_sent":
            with STATE.lock:
                return self.reply(200, list(STATE.sent))
        if self.path == "/_inbox":
            with STATE.lock:
                return self.reply(200, [{"uid": m["uid"], "seen": m["seen"]} for m in STATE.inbox])
        if self.path == "/_imap":
            with STATE.lock:
                return self.reply(200, list(STATE.imap_log))
        self.reply(404, {"error": "not_found"})

    def do_POST(self):
        length = int(self.headers.get("Content-Length") or 0)
        body = json.loads(self.rfile.read(length) or b"{}")
        if self.path == "/_fail":
            with STATE.lock:
                STATE.failing, STATE.times = body.get("mode"), int(body.get("times", 1))
            return self.reply(200, {"failing": STATE.failing, "times": STATE.times})
        if self.path == "/_clear":
            with STATE.lock:
                STATE.sent.clear()
            return self.reply(200, {"cleared": True})
        if self.path == "/_receive":
            return self.reply(200, {"uid": receive(body)})
        if self.path == "/_renumber":
            with STATE.lock:
                STATE.validity += 1
                for message in STATE.inbox:
                    message["uid"] = STATE.next_uid
                    STATE.next_uid += 1
                return self.reply(200, {"validity": STATE.validity})
        self.reply(404, {"error": "not_found"})


class Server(socketserver.ThreadingTCPServer):
    daemon_threads = True
    allow_reuse_address = True


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--smtp", type=int, default=0)
    parser.add_argument("--http", type=int, default=0)
    parser.add_argument("--imap", type=int, default=0)
    parser.add_argument("--forever", action="store_true", help="keep running even when stdin closes")
    args = parser.parse_args()
    smtp = Server(("127.0.0.1", args.smtp), Smtp)
    imap = Server(("127.0.0.1", args.imap), Imap)
    control = ThreadingHTTPServer(("127.0.0.1", args.http), Control)
    threading.Thread(target=smtp.serve_forever, daemon=True).start()
    threading.Thread(target=imap.serve_forever, daemon=True).start()
    threading.Thread(target=control.serve_forever, daemon=True).start()
    print(json.dumps({"smtp": smtp.server_address[1], "imap": imap.server_address[1], "http": control.server_address[1]}), flush=True)
    if args.forever:
        while True:
            time.sleep(3600)
    sys.stdin.read()
    smtp.shutdown()
    imap.shutdown()
    control.shutdown()
    return 0


if __name__ == "__main__":
    sys.exit(main())
