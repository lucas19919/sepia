"""Email out, over SMTP. It only writes: each operation in the system's profile is one message.

The login is the mail server's address, as `smtp://user:password@host:port?from=sender@firm.example`, with the user
and password URL-encoded. `security` is `starttls` (the default, port 587), `tls` (port 465) or `none`, which only a
server on this machine may use, so a password never crosses a network in the clear.

An operation's message is declared in the profile, in a `mail` section the language leaves alone:

    operations:
      payment_reminder:
        params: { to: { type: string }, invoice_number: { type: string }, outstanding: { type: money } }
        idempotent: false
        mail:
          subject: "Payment reminder: invoice {invoice_number}"
          text: |
            {outstanding} is still open on invoice {invoice_number}.

A name in braces is filled from the parameters, so every value in the message comes from the record, as the action
read it. `to` is always the one address it goes to. An operation with no `mail` section takes `subject` and `text` as
parameters, which is how Sepia sends its own messages, such as digests.

What comes back: `done` once the server has taken the message, with its `message_id`; `rejected` when it certainly
wasn't taken, such as a recipient the server refuses or a server that can't be reached; and `unsure` when the message
was handed over and no answer came, so it may have gone. Mail can't be safely repeated, so its profile says
`idempotent: false`, and the outbox leaves an unsure message for a person.

Nothing a server says is passed on, only its reply code, because a refusal can quote the address it refused. Nor is any
part of the login.

Email in, over IMAP: replies to what was sent, read back from the same server's inbox. The login turns it on with
`imap`, the IMAP port, such as `smtp://user:password@mail.firm.example:587?from=billing@firm.example&imap=993`, using
the same user and password. `imap_security` is `tls` (the default), `starttls` or `none`, which again only a server on
this machine may use, and `mailbox` names the folder to read, `INBOX` unless it's set. `imap_host` names the IMAP
server when it isn't the SMTP one, such as `imap.gmail.com` beside `smtp.gmail.com`. Without `imap`, nothing is read.

`inbox` only ever reads: it opens the folder with EXAMINE and fetches with BODY.PEEK, so no message is marked read,
moved or deleted. It reads in order of the server's UIDs, from where it got to last time, at most `MOST_READ` at once.
For each message it gives the ids it answers that are this sender's own, its sender, subject and plain text, without
what it quotes of earlier messages. The worker matches a reply by those ids, never by who sent it. It also gives every
id the message refers to, whoever's they are, and who it went to, so an app that keeps the mailbox as threads (Email)
 can put the message in its thread.

A server that speaks JMAP, such as Stalwart, is read and written over JMAP instead, by `jmap.py`, which makes each
message with the code here and reads it with `mail_mime.py`, as this does: see there.

A reply in a thread: an operation that declares `in_reply_to` sends its message with In-Reply-To and References naming
that id, and its subject as "Re: ...", so the other side's mail program keeps it in the thread.

Copies: an operation that declares `cc` or `bcc` takes addresses there, separated by commas, or as a list, each checked
as `to` is. CC goes in the message's Cc header, which everyone it goes to sees. BCC goes only in the envelope (RCPT TO
here, and the envelope or the mail service's own field over JMAP, Gmail and Microsoft 365), never in a header, so no one
it goes to learns of the others.

Each message read also gives `cc`, the addresses in its Cc header alone (`to` still holds To and Cc), `html`, its HTML
part as it came (at most `LONGEST_HTML` characters), or null when it has none, and `files`, the name, type and size of
each file it carries, whether or not its text could be read.
"""

import imaplib
import ipaddress
import os
import re
import smtplib
import socket
import ssl
import time
import urllib.parse
from email.message import EmailMessage
from email.utils import format_datetime, getaddresses, parseaddr
from datetime import date, datetime, timezone
from pathlib import Path

from .base import METADATA_NAMES, PROD, Connector, Entity, OwnError, off_limits_ip, pinned, reach, reading
# What every mail connector shares for reading and making a message. MailError is the mail connectors' own error.
from .mail_mime import ADDRESS, MOST_COPIES, MailError, Unreadable, _address, attachments_of, read_message, unreadable

TIMEOUT = 30
# The ports mail is read on over IMAP.
IMAP_PORTS = (993, 143)
# Tries at reaching the server before giving up. Until the message is handed over, nothing has gone anywhere.
ATTEMPTS = 3
LOCAL = ("localhost", "127.0.0.1", "::1")
# The names clouds give the service that answers with the machine's own keys, which is never a mail server.
PLACE = re.compile(r"\{(\w+)\}")
# How many messages one read of the inbox takes. The rest wait for the next.
MOST_READ = 50


def copies_of(params: dict, field: str) -> list[str]:
    """The addresses in `cc` or `bcc`: comma-separated, or a list, each one checked as `to` is. A bad one is refused by
    where it is in the list, since what it holds could be anything."""
    given = params.get(field)
    if given is None or given == "":
        return []
    if isinstance(given, str):
        given = re.split(r"[,;]", given)
    if not isinstance(given, list):
        raise MailError(f"`{field}` is addresses separated by commas, or a list of them, so nothing was sent")
    out = []
    for n, value in enumerate(given, 1):
        if isinstance(value, str) and not value.strip():
            continue
        if not isinstance(value, str) or not ADDRESS.fullmatch(value.strip()):
            raise MailError(f"address {n} in `{field}` isn't one email address, so nothing was sent; fix it or leave it out")
        address = value.strip()
        if address.lower() not in [a.lower() for a in out]:
            out.append(address)
    if len(out) > MOST_COPIES:
        raise MailError(f"`{field}` holds more than {MOST_COPIES} addresses, so nothing was sent; send it to fewer")
    return out


def _shown(value) -> str:
    """A parameter as it reads in a message. Money reads as its amount and currency."""
    if value is None:
        return ""
    if isinstance(value, dict) and "amount" in value:
        amount = value.get("amount")
        try:
            amount = f"{float(amount):,.2f}"
        except (TypeError, ValueError):
            amount = str(amount)
        return f"{amount} {value.get('currency') or ''}".strip()
    if isinstance(value, bool):
        return "yes" if value else "no"
    if isinstance(value, float):
        return f"{value:,.2f}"
    if isinstance(value, (list, dict)):
        raise MailError("a list or a record can't go in a message")
    return str(value)


def fill(template: str, params: dict, declared: set, operation: str) -> str:
    """A template with each `{name}` taken from the parameters. A name the operation doesn't declare is the profile's
    mistake, so nothing is sent. An optional one left out reads as nothing."""

    def one(match):
        name = match.group(1)
        if name not in declared:
            raise MailError(f"the message for {operation} names {{{name}}}, which isn't one of its parameters")
        return _shown(params.get(name))

    return PLACE.sub(one, template)


def _close(conn: imaplib.IMAP4):
    try:
        conn.logout()
    except Exception:
        pass


def _quoted(name: str) -> str:
    return '"' + name.replace("\\", "\\\\").replace('"', '\\"') + '"'


def _number(data) -> int | None:
    """A number the server gave in a response code, such as UIDVALIDITY."""
    for item in data or []:
        if isinstance(item, bytes) and item.strip().isdigit():
            return int(item.strip())
    return None


def off_limits(host: str, port: int | None = None) -> bool:
    """Whether a mail server's host is a cloud's metadata service, which answers with the machine's own keys, so the
    login is never sent there: by its name, its address, or what its name resolves to now. A name that can't be looked
    up isn't, since nothing can reach it anyway. The same check as Sepia's own, in `sepia_gateway::hosts`."""
    name = host.strip("[]").rstrip(".").lower()
    if name in METADATA_NAMES:
        return True
    try:
        found = [ipaddress.ip_address(name)]
    except ValueError:
        try:
            found = [ipaddress.ip_address(str(info[4][0]).split("%")[0]) for info in socket.getaddrinfo(name, port or 0, proto=socket.IPPROTO_TCP)]
        except (OSError, ValueError, UnicodeError):
            return False
    return any(off_limits_ip(ip) for ip in found)


def may_reach(host: str, port: int, what: str) -> None:
    """Refuses a mail server a source mustn't reach, by the rule every connector keeps (`base.reach`): in production,
    one on a private network only when it's the host and port pinned for this source. A host pinned at the port it's sent
    to is read over IMAP too, since that's the same server and a source has one pin. One on this machine needs no setting
    outside production, since a sample's own mailbox is there."""
    if host in LOCAL and os.environ.get(PROD, "").strip() != "1":
        return
    sent_to = pinned()
    if port in IMAP_PORTS and sent_to is not None and sent_to[0] == host:
        port = sent_to[1]
    try:
        reach(host, port, what)
    except OwnError as e:
        raise MailError(f"{e}, so nothing was sent to it") from None


class Mail(Connector):
    def __init__(self, dsn: str, profile: dict | None = None):
        parts = urllib.parse.urlsplit(dsn)
        if parts.scheme != "smtp":
            raise MailError("the login is an smtp:// address, such as smtp://user:password@mail.firm.example:587?from=sepia@firm.example, or a jmaps:// one for a server that speaks JMAP")
        query = urllib.parse.parse_qs(parts.query)
        self.host = parts.hostname or ""
        if not self.host:
            raise MailError("the login names no mail server")
        if off_limits(self.host):
            raise MailError("the login's mail server is a cloud's metadata service, which no mail server is, so nothing was sent to it")
        self.security = query.get("security", ["starttls"])[0]
        if self.security not in ("starttls", "tls", "none"):
            raise MailError("security is starttls, tls or none")
        if self.security == "none" and self.host not in LOCAL:
            raise MailError("only a mail server on this machine may be used without TLS, so set security to starttls or tls")
        try:
            self.port = parts.port or {"starttls": 587, "tls": 465, "none": 25}[self.security]
        except ValueError:
            raise MailError("the login's port isn't a number") from None
        self.user = urllib.parse.unquote(parts.username) if parts.username else None
        self.password = urllib.parse.unquote(parts.password) if parts.password else None
        self.sender = _address(urllib.parse.unquote(query.get("from", [""])[0]), "the login's `from`")
        self.operations = {name: (op or {}) for name, op in ((profile or {}).get("operations") or {}).items()}
        # Email in, if the login turns it on.
        self.imap_port = None
        if query.get("imap"):
            try:
                self.imap_port = int(query["imap"][0])
            except ValueError:
                raise MailError("the login's `imap` is the IMAP port, such as 993") from None
        self.imap_security = query.get("imap_security", ["tls"])[0]
        if self.imap_security not in ("starttls", "tls", "none"):
            raise MailError("imap_security is tls, starttls or none")
        self.imap_host = query.get("imap_host", [self.host])[0].strip().lower().strip("[]")
        if not re.fullmatch(r"[a-z0-9.:-]{1,253}", self.imap_host):
            raise MailError("the login's `imap_host` isn't a server's name")
        if off_limits(self.imap_host):
            raise MailError("the login's `imap_host` is a cloud's metadata service, which no mail server is, so nothing was sent to it")
        if self.imap_port and self.imap_security == "none" and self.imap_host not in LOCAL:
            raise MailError("only a mail server on this machine may be read without TLS, so set imap_security to tls or starttls")
        self.mailbox = query.get("mailbox", ["INBOX"])[0]
        if not re.fullmatch(r"[\w./ -]{1,100}", self.mailbox):
            raise MailError("the login's `mailbox` holds characters a folder's name can't")

    def _open(self) -> smtplib.SMTP:
        may_reach(self.host, self.port, "the mail server")
        if self.security == "tls":
            server = smtplib.SMTP_SSL(self.host, self.port, timeout=TIMEOUT, context=ssl.create_default_context())
        else:
            server = smtplib.SMTP(self.host, self.port, timeout=TIMEOUT)
        server.ehlo()
        if self.security == "starttls":
            server.starttls(context=ssl.create_default_context())
            server.ehlo()
        if self.user:
            server.login(self.user, self.password or "")
        return server

    def _reach(self) -> smtplib.SMTP:
        """A connection that's ready to take a message. A server that's down or busy is tried again for a moment."""
        last = ""
        for attempt in range(ATTEMPTS):
            try:
                return self._open()
            except smtplib.SMTPAuthenticationError:
                raise MailError("the mail server refused the login, so nothing was sent") from None
            except smtplib.SMTPNotSupportedError:
                raise MailError("the mail server doesn't offer what the login asks for, such as STARTTLS or a login, so nothing was sent") from None
            except ssl.SSLError:
                raise MailError("the mail server's TLS couldn't be checked, so nothing was sent") from None
            except smtplib.SMTPResponseException as e:
                last = f"it answered {e.smtp_code}"
            except (OSError, smtplib.SMTPException) as e:
                last = type(e).__name__
            if attempt + 1 < ATTEMPTS:
                time.sleep(0.5 * 2**attempt)
        raise MailError(f"the mail server couldn't be reached, so nothing was sent ({last})")

    def check(self) -> dict:
        server = self._reach()
        try:
            server.quit()
        except (OSError, smtplib.SMTPException):
            pass
        return {"ok": True, "writes": sorted(self.operations)}

    def discover(self) -> list[Entity]:
        return []

    def read(self, schema: str, name: str, out: Path) -> int:
        raise LookupError("the mail connector has no tables: replies are read with `inbox`")

    def _imap(self) -> imaplib.IMAP4:
        """A signed-in IMAP connection. What the server says is never passed on, because it can quote the login."""
        may_reach(self.imap_host, self.imap_port, "the IMAP server")
        try:
            if self.imap_security == "tls":
                conn = imaplib.IMAP4_SSL(self.imap_host, self.imap_port, ssl_context=ssl.create_default_context(), timeout=TIMEOUT)
            else:
                conn = imaplib.IMAP4(self.imap_host, self.imap_port, timeout=TIMEOUT)
                if self.imap_security == "starttls":
                    conn.starttls(ssl_context=ssl.create_default_context())
        except ssl.SSLError:
            raise MailError("the mail server's TLS couldn't be checked, so nothing was read") from None
        except (OSError, imaplib.IMAP4.error) as e:
            raise MailError(f"the mail server's IMAP couldn't be reached, so nothing was read ({type(e).__name__})") from None
        try:
            conn.login(self.user or "", self.password or "")
        except (OSError, imaplib.IMAP4.error):
            _close(conn)
            raise MailError("the mail server refused the login for reading replies, so nothing was read") from None
        return conn

    def read_changes(self, schema, name, out, track, cursor, after: str | None = None):
        """A mailbox's one stream of changes: its messages past `cursor`, given back inline, as `inbox` reads them (and
        Gmail's, Microsoft 365's and JMAP's own `inbox`). A table read by what changed isn't a mailbox's."""
        if out is not None:
            return super().read_changes(schema, name, out, track, cursor)
        return self.inbox(cursor, after)

    def inbox(self, since: str | None = None, after: str | None = None) -> dict:
        """The messages in the folder past `since`, which is `validity:uid` from the last read. With none, or when the
        folder's UIDVALIDITY has changed, it reads from the day `after` (YYYY-MM-DD), or from now if that's not given.
        Gives `validity` and `last`, where the next read starts, and `more` if messages were left for it."""
        if not self.imap_port:
            return {"off": True}
        conn = self._imap()
        try:
            return self._read_folder(conn, since, after)
        except (OSError, imaplib.IMAP4.error) as e:
            raise MailError(f"reading the mail server's folder failed part way, so nothing from this read was kept ({type(e).__name__})") from None
        finally:
            _close(conn)

    def _read_folder(self, conn: imaplib.IMAP4, since: str | None, after: str | None) -> dict:
        kind, _ = conn.select(_quoted(self.mailbox), readonly=True)
        if kind != "OK":
            raise MailError("the mail server has no folder the login's `mailbox` names, so nothing was read")
        validity = _number(conn.response("UIDVALIDITY")[1])
        following = _number(conn.response("UIDNEXT")[1])
        last = None
        if since:
            known, _, uid = since.partition(":")
            if known.isdigit() and uid.isdigit() and validity is not None and int(known) == validity:
                last = int(uid)
        if last is not None:
            kind, found = conn.uid("SEARCH", f"UID {last + 1}:*")
        else:
            day = date.fromisoformat(after) if after else datetime.now(timezone.utc).date()
            kind, found = conn.uid("SEARCH", "SINCE", day.strftime("%d-%b-%Y"))
        if kind != "OK":
            raise MailError("the mail server wouldn't search its folder, so nothing was read")
        uids = sorted(int(u) for u in b" ".join(x for x in found if x).split() if u.isdigit())
        # `n:*` always gives the newest message, even when it's older than `n`.
        uids = [u for u in uids if last is None or u > last]
        taken, more = uids[:MOST_READ], len(uids) > MOST_READ
        messages = []
        for uid in taken:
            messages.append({"uid": uid, **self.one(f"{validity}:{uid}", lambda: self._fetched(conn, uid))})
        if taken:
            next_last = taken[-1]
        elif last is not None:
            next_last = last
        else:
            # Nothing since the day asked: from here on, only what arrives.
            next_last = (following - 1) if following else (uids[-1] if uids else 0)
        return {"validity": validity, "last": next_last, "more": more, "messages": messages}

    def _fetched(self, conn: imaplib.IMAP4, uid: int) -> dict:
        kind, data = conn.uid("FETCH", str(uid), "(BODY.PEEK[])")
        raw = next((part[1] for part in data or [] if isinstance(part, tuple) and len(part) > 1), None)
        if kind != "OK" or raw is None:
            raise MailError("the mail server didn't give a message it listed, so nothing from this read was kept")
        return self.reply(raw)

    # The messages earlier reads stopped on, by the names `one` gave them, as the worker says.
    pass_over = frozenset()

    def one(self, name: str, read) -> dict | None:
        """One message as `read` downloads and reads it, or `unreadable` when it can't be read, so it never stops the
        ones after it. One the server fails to give fails the whole read, since that may pass: the worker, which hears
        `name`, asks for it to be passed over once it has stopped the mailbox for a while, or at once if reading it
        hung."""
        if name in self.pass_over:
            return unreadable("Stopped")
        with reading(name):
            try:
                return read()
            except (Unreadable, ValueError, KeyError, TypeError, AttributeError) as e:
                return unreadable(type(e).__name__)

    def reply(self, raw: bytes) -> dict:
        """One message as the worker needs it. Only ids that end in this sender's own domain can be Sepia's."""
        return read_message(raw, self.sender)

    def compose(self, operation: str, params: dict, key: str) -> EmailMessage:
        declared = self.operations.get(operation)
        if declared is None:
            raise MailError(f"the profile has no operation {operation}")
        if not re.fullmatch(r"[\w.-]{1,200}", key):
            raise MailError("the key holds characters a key can't")
        to = _address(params.get("to"), "the address to send to")
        template = declared.get("mail") or {}
        names = set((declared.get("params") or {}).keys())
        if template:
            subject = fill(str(template.get("subject", "")), params, names, operation)
            text = fill(str(template.get("text", "")), params, names, operation)
        else:
            subject, text = params.get("subject"), params.get("text")
            if not isinstance(subject, str) or not isinstance(text, str):
                raise MailError(f"{operation} has no message in the profile, so it needs `subject` and `text`")
        # A header is one line, so a value can't add headers of its own.
        subject = " ".join(subject.split())
        if not subject:
            raise MailError(f"the message for {operation} has no subject")
        answering = None
        if "in_reply_to" in names and params.get("in_reply_to") is not None:
            answering = str(params["in_reply_to"]).strip().strip("<>")
            if not re.fullmatch(r"[^<>\s]{1,300}", answering):
                raise MailError("the id of the message it answers holds characters an id can't, so nothing was sent")
            if not re.match(r"(?i)re:", subject):
                subject = f"Re: {subject}"
        text = re.sub(r"\n{3,}", "\n\n", text.replace("\r\n", "\n").strip()) + "\n"
        cc, _ = self.copies(operation, params)
        message = EmailMessage()
        message["From"] = self.sender
        message["To"] = to
        if cc:
            message["Cc"] = ", ".join(cc)
        message["Subject"] = subject
        message["Date"] = format_datetime(datetime.now(timezone.utc))
        message["Message-ID"] = f"<{key}@{self.sender.rsplit('@', 1)[1]}>"
        if answering:
            message["In-Reply-To"] = f"<{answering}>"
            message["References"] = f"<{answering}>"
        message.set_content(text)
        for name, kind, data in attachments_of(params):
            maintype, subtype = kind.split("/", 1)
            message.add_attachment(data, maintype=maintype, subtype=subtype, filename=name)
        return message

    def copies(self, operation: str, params: dict) -> tuple[list[str], list[str]]:
        """Who else a message goes to: its `cc` and its `bcc`, neither repeating `to` or each other. Only an operation
        that declares them takes them, so a copy can't be added to one that doesn't."""
        names = set(((self.operations.get(operation) or {}).get("params") or {}).keys())
        found = {}
        for field in ("cc", "bcc"):
            addresses = copies_of(params, field)
            if addresses and field not in names:
                raise MailError(f"{operation} doesn't take `{field}`, so nothing was sent; declare it in the profile's params or leave it out")
            found[field] = addresses
        to = str(params.get("to") or "").strip().lower()
        cc = [a for a in found["cc"] if a.lower() != to]
        bcc = [a for a in found["bcc"] if a.lower() != to and a.lower() not in {c.lower() for c in cc}]
        return cc, bcc

    def write(self, operation: str, params: dict, key: str) -> dict:
        try:
            message = self.compose(operation, params, key)
            _, bcc = self.copies(operation, params)
            server = self._reach()
        except MailError as e:
            return {"outcome": "rejected", "message": str(e)}
        try:
            return self._hand_over(server, message, bcc)
        finally:
            try:
                server.close()
            except OSError:
                pass

    def _hand_over(self, server: smtplib.SMTP, message: EmailMessage, bcc: list[str] = ()) -> dict:
        """Gives the server one message: to `To` and `Cc`, and to `bcc`, which is only ever in the envelope. Until the
        end of its text has been sent, the server can't have taken it, and if it refuses any recipient, none get it."""
        to = parseaddr(message["To"])[1]
        cc = [address for _, address in getaddresses([str(message["Cc"])]) if address] if message["Cc"] else []
        nothing = "so nothing was sent"
        try:
            code, _ = server.mail(self.sender)
            if code != 250:
                return {"outcome": "rejected", "message": f"the mail server refused the sender ({code}), {nothing}"}
            for address, which in [(to, "the recipient")] + [(a, "a recipient in cc") for a in cc] + [(a, "a recipient in bcc") for a in bcc]:
                code, _ = server.rcpt(address)
                if code not in (250, 251):
                    return {"outcome": "rejected", "message": f"the mail server refused {which} ({code}), {nothing}"}
            server.putcmd("data")
            code, _ = server.getreply()
            if code != 354:
                return {"outcome": "rejected", "message": f"the mail server wouldn't take the message ({code}), {nothing}"}
        except (OSError, smtplib.SMTPException) as e:
            return {"outcome": "rejected", "message": f"the connection to the mail server broke before the message was handed over ({type(e).__name__}), {nothing}"}
        payload = smtplib.quotedata(message.as_string().replace("\r\n", "\n").replace("\n", "\r\n"))
        if not payload.endswith("\r\n"):
            payload += "\r\n"
        try:
            server.send((payload + ".\r\n").encode("utf-8"))
            code, _ = server.getreply()
        except (OSError, smtplib.SMTPException, socket.timeout) as e:
            return {"outcome": "unsure", "message": f"the message was handed to the mail server and no answer came back ({type(e).__name__}), so it may have been sent"}
        if code == 250:
            try:
                server.quit()
            except (OSError, smtplib.SMTPException):
                pass
            return {"outcome": "done", "result": {"message_id": message["Message-ID"]}}
        return {"outcome": "rejected", "message": f"the mail server didn't take the message ({code}), {nothing}"}
