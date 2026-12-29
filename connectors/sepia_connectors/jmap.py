"""Email over JMAP (RFC 8620 and RFC 8621), the protocol Stalwart speaks natively: the mail connector for a server that
offers it, with IMAP and SMTP (`mail.py`) kept for any server that doesn't. Which one runs is the login's: a
`jmaps://` address is JMAP, and an `smtp://` one is IMAP and SMTP. Everything else, the messages an operation sends and
what the worker is given for each message read, is the mail connector's own, so the two never drift apart.

The login is `jmaps://user:password@mail.firm.example?from=hello@firm.example`, with the user and password
URL-encoded, or `jmaps://:API_KEY@mail.firm.example?from=...` for an API key, which is sent as a bearer token. A port
may follow the host. `jmap://` is plain HTTP, which only a server on this machine may use, so a password never crosses
a network in the clear. `from` is the address replies are sent as, which needs an identity of that address on the
account.

Only the login's host is ever sent the login. The session (`/.well-known/jmap`, or where it moves to on the same host)
names the addresses to call, and one on any other host, scheme or port is refused before anything is sent to it.
Redirects aren't followed except for the session's own move on the same host, and no proxy is used. Nothing a server
says is passed on but its status code or a JMAP error's type, because a refusal can quote what it was sent.

Reading: the first read takes the Inbox and Sent messages received since the day the worker gives, oldest first, at
most `MOST_READ` at a time, with the earlier messages of each of their threads (`Thread/get`), and keeps the account's
state from before it started. Each read after that asks what changed since that state (`Email/changes`), so nothing is
read twice and nothing is missed. A state the server can no longer answer from starts again a week back, and the worker
skips what it already has. Each message is downloaded whole and read exactly as over IMAP, and also gives its `thread`,
the server's thread id, and `own`, whether the account sent it, as a message in Sent from one of its identities.
Reading never marks, moves or deletes anything.

Sending: an operation's message is made as the mail connector makes it, created in Drafts (`Email/set`), and sent with
`EmailSubmission/set` as the identity of `from`, moving to Sent once it's gone. It comes back `done` with its
`message_id` and `thread`, `rejected` when the server certainly didn't send it, and `unsure` when the request went and
no answer came. The outbox only calls this once a run's approvals are in.

The mail server Sepia runs: its login is `jmap://sepia-master:SECRET@stalwart:8080?master=1&from=...`, plain HTTP
only because the host and port are the ones pinned for the source on Sepia's own network, and `master=1` signs in to
each mailbox as Stalwart's master user does, as `ADDRESS%sepia-master`. The worker names the mailboxes to read with
`--accounts`, the server's active ones; each message read says which `mailbox` it came from, and the cursor keeps where
each mailbox got to. Sending goes from the `from` address's own mailbox. `watch` waits on each mailbox's event source
(RFC 8620, 7.3) for its mail to change, at most `WATCH_SECONDS`, and says only whether it did.

Meetings and contacts: when the session offers JMAP for Calendars (`urn:ietf:params:jmap:calendars`) or JMAP for
Contacts (RFC 9610, `urn:ietf:params:jmap:contacts`), a read that isn't the next page of an earlier one also gives each
mailbox's `events`, from `EVENTS_BACK` days back to `EVENTS_AHEAD` ahead, at most `MOST_EVENTS`, with their times in
UTC, and its `cards`, at most `MOST_CARDS`. The worker keeps them by their `uid`, so reading them again changes nothing.
`calendars` says which days of whose calendar were read whole, so a meeting that's gone from them is known to be gone.
A server that fails at either only loses that part: the mail read stands, and the answer says why in
`calendar_problem` or `contacts_problem`, in Sepia's own words.
"""

import base64
import copy
import json
import re
import ssl
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from datetime import date, datetime, timedelta, timezone
from zoneinfo import ZoneInfo

from .base import pinned, web_opener
from .mail import LOCAL, MOST_READ, TIMEOUT, Mail, may_reach, off_limits
from .mail_mime import ADDRESS, LONGEST_ANSWER, LONGEST_MESSAGE, MailError, Unreadable, _address, _clean, body_text, files_of, thread_id

CORE = "urn:ietf:params:jmap:core"
MAIL = "urn:ietf:params:jmap:mail"
SUBMISSION = "urn:ietf:params:jmap:submission"
CALENDARS = "urn:ietf:params:jmap:calendars"
CONTACTS = "urn:ietf:params:jmap:contacts"
# The meetings read, from this many days back to this many ahead, and the most meetings and contacts one read gives.
EVENTS_BACK = 30
EVENTS_AHEAD = 90
MOST_EVENTS = 500
MOST_CARDS = 1000
# What JSCalendar (RFC 8984) calls a participant's answer, as the worker keeps it. Anything else hasn't answered yet.
ANSWERS = ("accepted", "declined", "tentative", "needs-action")
DURATION = re.compile(r"P(?:(\d+)W)?(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?(?:(\d+(?:\.\d+)?)S)?)?")
# The most messages of one thread read with it, beside the message that brought it.
MOST_IN_A_THREAD = 50
# A read that can't continue from its state starts again this many days back.
DAYS_BACK = 7
ERROR_TYPE = re.compile(r"[A-Za-z]{1,60}")
# The longest `watch` waits for a mailbox to change before saying nothing did.
WATCH_SECONDS = 300
# Where a cursor over several mailboxes starts.
MANY = "jmap:m:"


class _Unsent(Exception):
    """The request never reached the server whole, so nothing it asked for happened."""


class _NoAnswer(Exception):
    """The request went, and no answer came back."""


class _Failed(MailError):
    """The server failed while it had the request, so what it asked for may have happened."""


class _NoRedirects(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def _error_type(answer) -> str:
    kind = str((answer or {}).get("type") or "")
    return kind if ERROR_TYPE.fullmatch(kind) else "an error"


def _utc(value) -> datetime | None:
    """A UTCDate the server gave, such as `utcStart`, or None when it isn't one."""
    if not isinstance(value, str):
        return None
    try:
        when = datetime.fromisoformat(value.strip().replace("Z", "+00:00"))
    except ValueError:
        return None
    return when.astimezone(timezone.utc) if when.tzinfo else when.replace(tzinfo=timezone.utc)


def _duration(value) -> timedelta | None:
    """An ISO 8601 duration as JSCalendar writes one, such as PT1H30M or P1D, or None when it isn't one."""
    found = DURATION.fullmatch(value.strip()) if isinstance(value, str) else None
    if not found or value.strip() in ("P", "PT"):
        return None
    weeks, days, hours, minutes, seconds = (float(n) if n else 0.0 for n in found.groups())
    return timedelta(weeks=weeks, days=days, hours=hours, minutes=minutes, seconds=seconds)


def _iso(when: datetime | None) -> str | None:
    return when.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ") if when else None


def _mailto(value) -> str | None:
    """An address from a participant's `email` or its `sendTo`, which names it as `mailto:...`."""
    if isinstance(value, dict):
        value = value.get("imip") or next((v for v in value.values() if isinstance(v, str) and v.lower().startswith("mailto:")), None)
    if not isinstance(value, str):
        return None
    address = urllib.parse.unquote(value.strip()[7:] if value.strip().lower().startswith("mailto:") else value.strip())
    return address.lower() if ADDRESS.fullmatch(address) else None


def _text(value, longest: int = 300) -> str:
    return " ".join(_clean(str(value)).split())[:longest] if value is not None else ""


def _times(event: dict) -> tuple[datetime | None, datetime | None]:
    """When an event starts and ends in UTC: the server's own `utcStart` and `utcEnd`, or its `start` in its `timeZone`
    and its `duration`. A start with no time zone floats, and is read as UTC. A zone this machine doesn't know can't be
    placed, so the event isn't given."""
    starts, ends = _utc(event.get("utcStart")), _utc(event.get("utcEnd"))
    if starts is None:
        try:
            local = datetime.fromisoformat(str(event.get("start") or "").strip())
        except ValueError:
            return None, None
        zone = event.get("timeZone")
        try:
            place = ZoneInfo(zone) if isinstance(zone, str) and zone and zone not in ("UTC", "Etc/UTC") else timezone.utc
        except (ValueError, LookupError, OSError):
            return None, None
        starts = (local.replace(tzinfo=place) if local.tzinfo is None else local).astimezone(timezone.utc)
    if ends is None:
        lasts = _duration(event.get("duration"))
        ends = starts + lasts if lasts is not None else None
    return starts, ends


def _event(event: dict, account: str) -> dict | None:
    """One event as the worker keeps a meeting, or None for one that can't be placed, that was cancelled or that its
    owner marked private or secret."""
    uid = _text(event.get("uid") or event.get("id"), 300)
    if not uid or str(event.get("status") or "").lower() == "cancelled":
        return None
    # A server leaves `privacy` out when it's public.
    if str(event.get("privacy") or "public").lower() != "public":
        return None
    starts, ends = _times(event)
    if starts is None:
        return None
    # Each time a repeating event happens is its own meeting.
    if isinstance(event.get("recurrenceId"), str) and event["recurrenceId"].strip():
        uid = f"{uid}#{_text(event['recurrenceId'], 40)}"
    places = [p for p in (event.get("locations") or {}).values() if isinstance(p, dict)]
    online = [p for p in (event.get("virtualLocations") or {}).values() if isinstance(p, dict)]
    location = next((_text(p.get("name")) for p in places if p.get("name")), None) or next((_text(p.get("name") or p.get("uri")) for p in online if p.get("name") or p.get("uri")), None)
    attendees, organizer = [], None
    for person in (event.get("participants") or {}).values():
        if not isinstance(person, dict):
            continue
        email = _mailto(person.get("email")) or _mailto(person.get("sendTo"))
        if not email:
            continue
        roles = person.get("roles") or {}
        if organizer is None and isinstance(roles, dict) and (roles.get("owner") or roles.get("organizer")):
            organizer = email
        status = str(person.get("participationStatus") or "needs-action").lower()
        if len(attendees) < 100:
            attendees.append({"email": email, "name": _text(person.get("name"), 200), "status": status if status in ANSWERS else "needs-action"})
    if organizer is None:
        organizer = _mailto(event.get("replyTo"))
    return {
        "uid": uid,
        "account": account,
        "title": _text(event.get("title")),
        "starts_at": _iso(starts),
        "ends_at": _iso(ends),
        "location": location or None,
        "organizer": organizer,
        "attendees": attendees,
    }


def _card(card: dict, account: str) -> dict | None:
    """One contact card (JSContact, RFC 9553) as the worker keeps a contact, or None for a group of them."""
    uid = _text(card.get("uid") or card.get("id"), 300)
    if not uid or str(card.get("kind") or "individual").lower() == "group":
        return None
    name = card.get("name") if isinstance(card.get("name"), dict) else {}
    full = name.get("full") or card.get("fullName")
    if not full:
        parts = [c.get("value") for c in name.get("components") or [] if isinstance(c, dict) and c.get("kind") != "separator" and c.get("value")]
        full = " ".join(str(p) for p in parts)
    emails = []
    for entry in (card.get("emails") or {}).values():
        address = _mailto((entry or {}).get("address")) if isinstance(entry, dict) else None
        if address and address not in emails and len(emails) < 20:
            emails.append(address)
    phones = [p.get("number") for p in (card.get("phones") or {}).values() if isinstance(p, dict) and p.get("number")]
    companies = [o.get("name") for o in (card.get("organizations") or {}).values() if isinstance(o, dict) and o.get("name")]
    phone = _text(re.sub(r"(?i)^tel:", "", str(phones[0])), 60) if phones else None
    return {
        "uid": uid,
        "account": account,
        "name": _text(full),
        "emails": emails,
        "phone": phone or None,
        "company": _text(companies[0]) if companies else None,
    }


def whole_calendar(account: str, now: datetime) -> dict:
    """The days a calendar was read whole, so the worker can tell a meeting that's gone from one that wasn't read. A day
    is left out at each end, where a server may count an event by another zone."""
    return {"account": account, "from": _iso(now - timedelta(days=EVENTS_BACK - 1)), "to": _iso(now + timedelta(days=EVENTS_AHEAD - 1))}


class Jmap(Mail):
    # The days of the calendar just read, when it was read whole.
    _whole: dict | None = None

    def __init__(self, dsn: str, profile: dict | None = None):
        parts = urllib.parse.urlsplit(dsn)
        if parts.scheme not in ("jmaps", "jmap"):
            raise MailError("a JMAP login is a jmaps:// address, such as jmaps://user:password@mail.firm.example?from=hello@firm.example")
        self.host = (parts.hostname or "").lower()
        if not self.host or not re.fullmatch(r"[a-z0-9.:-]{1,253}", self.host):
            raise MailError("the login names no mail server")
        if off_limits(self.host):
            raise MailError("the login's mail server is a cloud's metadata service, which no mail server is, so nothing was sent to it")
        self.scheme = "https" if parts.scheme == "jmaps" else "http"
        try:
            self.port = parts.port or (443 if self.scheme == "https" else 80)
        except ValueError:
            raise MailError("the login's port isn't a number") from None
        # Plain HTTP only on this machine, or to the mail server Sepia runs beside itself, pinned for the source.
        if self.scheme == "http" and self.host not in LOCAL and pinned() != (self.host, self.port):
            raise MailError("only a mail server on this machine may be used without TLS, so the login starts jmaps://")
        may_reach(self.host, self.port, "the mail server")
        user = urllib.parse.unquote(parts.username) if parts.username else ""
        secret = urllib.parse.unquote(parts.password) if parts.password else ""
        if not secret:
            raise MailError("the login has no password or API key")
        if user:
            self._authorization = "Basic " + base64.b64encode(f"{user}:{secret}".encode()).decode()
        else:
            self._authorization = f"Bearer {secret}"
        query = urllib.parse.parse_qs(parts.query)
        self.sender = _address(urllib.parse.unquote(query.get("from", [""])[0]), "the login's `from`")
        # Signing in to each of several mailboxes as the master user, and the mailboxes the worker named.
        self.master = query.get("master", [""])[0] == "1" and bool(user)
        self._master_login = (user, secret) if self.master else None
        self.default_sender = self.sender
        self.accounts = None
        self._sessions = {}
        self.operations = {name: (op or {}) for name, op in ((profile or {}).get("operations") or {}).items()}
        self.security = "tls" if self.scheme == "https" else "none"
        self.imap_port = None
        context = ssl.create_default_context()
        self._opener = web_opener(context)
        self._session = None
        if self.master:
            self._as(self.sender)

    # Which mailbox is signed in to

    def _as(self, address: str):
        """Signs in to one mailbox as the master user, keeping each mailbox's session."""
        if not self.master:
            return
        if self._session is not None:
            self._sessions[self.sender] = self._session
        user, secret = self._master_login
        self._authorization = "Basic " + base64.b64encode(f"{address}%{user}:{secret}".encode()).decode()
        self.sender = address
        self._session = self._sessions.get(address)

    def _mailboxes_named(self) -> list:
        names = []
        for address in self.accounts or [self.default_sender]:
            address = str(address).strip().lower()
            if address and _address(address, "a mailbox to read") and address not in names:
                names.append(address)
        return names

    # What the login may be sent to

    def _origin(self, url: str) -> tuple:
        parts = urllib.parse.urlsplit(url)
        try:
            port = parts.port or (443 if parts.scheme == "https" else 80)
        except ValueError:
            port = None
        return (parts.scheme, (parts.hostname or "").lower(), port)

    def _ours(self, url: str) -> bool:
        return self._origin(url) == (self.scheme, self.host, self.port)

    def _base(self) -> str:
        host = f"[{self.host}]" if ":" in self.host else self.host
        return f"{self.scheme}://{host}:{self.port}"

    def _http(self, method: str, url: str, body: bytes | None = None, limit: int = LONGEST_ANSWER, content_type: str = "application/json") -> tuple[int, bytes, str | None]:
        """One request to the login's own host: its status, body and where it says to go instead. A request for any
        other host is refused before it's made."""
        if not self._ours(url):
            raise MailError("the mail server named another host to call, so Sepia sent it nothing")
        request = urllib.request.Request(url, data=body, method=method)
        request.add_header("Authorization", self._authorization)
        request.add_header("Accept", "application/json")
        if body is not None:
            request.add_header("Content-Type", content_type)
        try:
            response = self._opener.open(request, timeout=TIMEOUT)
        except urllib.error.HTTPError as e:
            location = e.headers.get("Location") if e.headers else None
            e.close()
            return e.code, b"", location
        except urllib.error.URLError as e:
            if isinstance(e.reason, ssl.SSLError):
                raise MailError("the mail server's TLS couldn't be checked") from None
            raise _Unsent(type(e.reason).__name__) from None
        except OSError as e:
            raise _NoAnswer(type(e).__name__) from None
        try:
            data = response.read(limit + 1)
        except OSError as e:
            raise _NoAnswer(type(e).__name__) from None
        finally:
            response.close()
        if len(data) > limit:
            raise Unreadable("the mail server's answer was too long to read")
        return response.status, data, None

    def _refused(self, status: int, what: str):
        if status in (401, 403):
            raise MailError(f"the mail server refused the login, so {what}")
        if status >= 500:
            raise _Failed(f"the mail server failed ({status}), so {what}")
        raise MailError(f"the mail server answered {status}, so {what}")

    def _load_session(self, what: str) -> dict:
        if self._session is not None:
            return self._session
        url = f"{self._base()}/.well-known/jmap"
        try:
            status, data, location = self._http("GET", url)
            if status in (301, 302, 307, 308) and location:
                moved = urllib.parse.urljoin(url, location)
                if not self._ours(moved):
                    raise MailError(f"the mail server moved its JMAP session to another host, so {what}")
                status, data, _ = self._http("GET", moved)
        except (_Unsent, _NoAnswer) as e:
            raise MailError(f"the mail server couldn't be reached, so {what} ({e})") from None
        if status != 200:
            self._refused(status, what)
        try:
            session = json.loads(data)
            account = session["primaryAccounts"][MAIL]
            api = urllib.parse.urljoin(url, session["apiUrl"])
            download = session["downloadUrl"]
            upload = session.get("uploadUrl")
        except (ValueError, KeyError, TypeError):
            raise MailError(f"the mail server's JMAP session couldn't be read, so {what}") from None
        if MAIL not in (session.get("capabilities") or {}):
            raise MailError(f"the mail server doesn't offer JMAP mail, so {what}; use an smtp:// login instead")
        # Its addresses are only ever on the login's own host.
        sample = download.replace("{accountId}", "a").replace("{blobId}", "b").replace("{name}", "n").replace("{type}", "t")
        upload_ok = not upload or self._ours(urllib.parse.urljoin(url, upload.replace("{accountId}", "a")))
        if not self._ours(api) or not self._ours(urllib.parse.urljoin(url, sample)) or not upload_ok:
            raise MailError(f"the mail server's JMAP session names another host, so Sepia sent it nothing and {what}")
        primary = session.get("primaryAccounts") if isinstance(session.get("primaryAccounts"), dict) else {}
        most = (session.get("capabilities") or {}).get(CORE) or {}
        self._session = {
            "account": str(account),
            "accounts": {CALENDARS: str(primary.get(CALENDARS) or account), CONTACTS: str(primary.get(CONTACTS) or account)},
            "most_in_get": most.get("maxObjectsInGet") if isinstance(most.get("maxObjectsInGet"), int) and most["maxObjectsInGet"] > 0 else 500,
            "api": api,
            "download": urllib.parse.urljoin(url, download),
            "upload": urllib.parse.urljoin(url, upload) if upload else None,
            "capabilities": session.get("capabilities") or {},
            "events": urllib.parse.urljoin(url, session["eventSourceUrl"]) if isinstance(session.get("eventSourceUrl"), str) else None,
        }
        return self._session

    def _upload_blob(self, content_type: str, data: bytes, what: str) -> str:
        """Uploads one attachment blob to the server's JMAP uploadUrl on the login's own host."""
        session = self._load_session(what)
        template = session.get("upload")
        if not template:
            raise MailError(f"the mail server doesn't offer JMAP uploads, {what}")
        url = template.replace("{accountId}", urllib.parse.quote(session["account"], safe=""))
        status, body, _ = self._http("POST", url, data, content_type=content_type)
        if status not in (200, 201):
            self._refused(status, what)
        try:
            blob_id = json.loads(body)["blobId"]
        except (ValueError, KeyError, TypeError):
            raise MailError(f"the mail server's upload answer couldn't be read, {what}") from None
        if not isinstance(blob_id, str) or not blob_id:
            raise MailError(f"the mail server's upload answer had no blob id, {what}")
        return blob_id

    def _call(self, calls: list, what: str) -> dict:
        """Makes JMAP method calls in one request, and gives each answer by its call id. A call the server refused
        stops it, saying only the error's type."""
        session = self._load_session(what)
        using = [CORE, MAIL] + ([SUBMISSION] if any(c[0].startswith("EmailSubmission") or c[0].startswith("Identity") for c in calls) else [])
        using += [CALENDARS] if any(c[0].startswith("Calendar") for c in calls) else []
        using += [CONTACTS] if any(c[0].startswith("Contact") or c[0].startswith("AddressBook") for c in calls) else []
        body = json.dumps({"using": using, "methodCalls": calls}).encode()
        status, data, _ = self._http("POST", session["api"], body)
        if status != 200:
            self._refused(status, what)
        try:
            answers = json.loads(data)["methodResponses"]
        except (ValueError, KeyError, TypeError):
            raise MailError(f"the mail server's answer couldn't be read, so {what}") from None
        found = {}
        for name, answer, call_id in answers:
            if name == "error" and call_id not in found:
                found[call_id] = ("error", answer)
            elif call_id not in found:
                found[call_id] = (name, answer)
        return found

    def _answer(self, found: dict, call_id: str, what: str) -> dict:
        name, answer = found.get(call_id, ("error", {}))
        if name == "error":
            raise MailError(f"the mail server refused part of the request ({_error_type(answer)}), so {what}")
        return answer

    def _mailboxes(self, what: str) -> dict:
        account = self._load_session(what)["account"]
        found = self._call([["Mailbox/get", {"accountId": account, "ids": None, "properties": ["id", "role"]}, "m"]], what)
        boxes = {}
        for box in self._answer(found, "m", what).get("list") or []:
            if box.get("role") and box["role"] not in boxes:
                boxes[box["role"]] = box["id"]
        return boxes

    def _identities(self, what: str) -> list:
        account = self._load_session(what)["account"]
        found = self._call([["Identity/get", {"accountId": account, "ids": None}, "i"]], what)
        return [(i.get("id"), str(i.get("email") or "").lower()) for i in self._answer(found, "i", what).get("list") or []]

    # The connector's operations

    def check(self) -> dict:
        what = "nothing was checked"
        self._as(self.default_sender)
        try:
            session = self._load_session(what)
            if SUBMISSION not in session["capabilities"]:
                raise MailError("the mail server doesn't offer JMAP submission, so Sepia can read but not send; use an smtp:// login to send")
            if not any(email == self.sender.lower() for _, email in self._identities(what)):
                raise MailError("the account has no identity that sends as the login's `from`, so nothing could be sent; add one on the mail server or change `from`")
        except (_Unsent, _NoAnswer) as e:
            raise MailError(f"the mail server couldn't be reached ({e})") from None
        return {"ok": True, "writes": sorted(self.operations), "reads": True}

    def inbox(self, since: str | None = None, after: str | None = None) -> dict:
        """What arrived past `since`, the cursor the last read gave, or with none, the Inbox and Sent since the day
        `after` (YYYY-MM-DD), or today. Gives `cursor`, where the next read starts, and `more` if it should go on."""
        what = "nothing was read"
        try:
            if self.master:
                return self._read_many(since, after, what)
            read = self._read(since, after, what)
            if not (since or "").startswith("jmap:q:"):
                self._add_meetings_and_contacts(read, self.sender)
            return read
        except (_Unsent, _NoAnswer) as e:
            raise MailError(f"the mail server couldn't be reached, so {what} ({e})") from None

    def _add_meetings_and_contacts(self, read: dict, address: str):
        """Adds the signed-in mailbox's events and cards to a read's answer, when its server offers them. A failure
        loses only them, and the answer says why, naming the mailbox when it's one of several."""
        capabilities = self._load_session("nothing was read")["capabilities"]
        for capability, key, problem, take in (
            (CALENDARS, "events", "calendar_problem", self._events),
            (CONTACTS, "cards", "contacts_problem", self._cards),
        ):
            if capability not in capabilities:
                continue
            read.setdefault(key, [])
            what = "no meetings were read" if key == "events" else "no contacts were read"
            try:
                read[key] += take(address, what)
                if key == "events" and self._whole:
                    read.setdefault("calendars", []).append(self._whole)
            except MailError as e:
                said = str(e)
            except (_Unsent, _NoAnswer) as e:
                said = f"the mail server couldn't be reached, so {what} ({e})"
            except (ValueError, TypeError, KeyError, AttributeError):
                said = f"the mail server's answer couldn't be read, so {what}"
            else:
                continue
            said = f"{address}: {said}" if self.master else said
            read[problem] = f"{read[problem]}; {said}" if read.get(problem) else said

    def _all(self, kind: str, account: str, arguments: dict, most: int, properties, what: str) -> list:
        """Every object of a kind that a query finds, at most `most`: the query a page at a time, as the server pages
        it, then the objects as many at a time as the server takes."""
        ids, position = [], 0
        while len(ids) < most:
            asked = {"accountId": account, **arguments, "position": position, "limit": most - len(ids)}
            answer = self._answer(self._call([[f"{kind}/query", asked, "q"]], what), "q", what)
            page = [i for i in answer.get("ids") or [] if isinstance(i, str)]
            new = [i for i in page if i not in ids]
            ids += new
            position += len(page)
            total = answer.get("total")
            if not new or (isinstance(total, int) and position >= total):
                break
        found, step = [], self._session["most_in_get"]
        for start in range(0, len(ids[:most]), step):
            asked = {"accountId": account, "ids": ids[start:start + step], "properties": properties}
            found += [o for o in self._answer(self._call([[f"{kind}/get", asked, "g"]], what), "g", what).get("list") or [] if isinstance(o, dict)]
        return found

    def _events(self, address: str, what: str) -> list:
        """The mailbox's events from `EVENTS_BACK` days back to `EVENTS_AHEAD` ahead, each time a repeating one happens
        on its own. The server's own UTC times are asked for, and if it doesn't know them, worked out from each start."""
        account = self._load_session(what)["accounts"][CALENDARS]
        now = datetime.now(timezone.utc)
        window = {"after": _iso(now - timedelta(days=EVENTS_BACK)), "before": _iso(now + timedelta(days=EVENTS_AHEAD))}
        arguments = {"filter": window, "sort": [{"property": "start", "isAscending": True}], "expandRecurrences": True}
        wanted = ["id", "uid", "recurrenceId", "status", "privacy", "title", "start", "timeZone", "duration", "locations", "virtualLocations", "participants", "replyTo"]
        try:
            found = self._all("CalendarEvent", account, arguments, MOST_EVENTS, wanted + ["utcStart", "utcEnd"], what)
        except MailError as e:
            # A server that doesn't work out UTC times refuses to be asked for them.
            if "invalidArguments" not in str(e):
                raise
            found = self._all("CalendarEvent", account, arguments, MOST_EVENTS, wanted, what)
        self._whole = whole_calendar(address, now) if len(found) < MOST_EVENTS else None
        events, seen = [], set()
        for event in found:
            made = _event(event, address)
            if made and made["uid"] not in seen:
                seen.add(made["uid"])
                events.append(made)
        return events

    def _cards(self, address: str, what: str) -> list:
        """The mailbox's contact cards, at most `MOST_CARDS`."""
        account = self._load_session(what)["accounts"][CONTACTS]
        wanted = ["id", "uid", "kind", "name", "emails", "phones", "organizations"]
        found = self._all("ContactCard", account, {}, MOST_CARDS, wanted, what)
        cards, seen = [], set()
        for card in found:
            made = _card(card, address)
            if made and made["uid"] not in seen:
                seen.add(made["uid"])
                cards.append(made)
        return cards

    def _read_many(self, since: str | None, after: str | None, what: str) -> dict:
        """Each named mailbox's messages past where it got to, each saying its `mailbox`, with one cursor for all."""
        places = {}
        if since and since.startswith(MANY):
            try:
                places = {str(k): str(v) for k, v in json.loads(since[len(MANY):]).items()}
            except (ValueError, AttributeError):
                places = {}
        cursors, messages, more, extras = {}, [], False, {}
        try:
            for address in self._mailboxes_named():
                self._as(address)
                place = places.get(address)
                read = self._read(place, after if place is None else None, what)
                for message in read["messages"]:
                    message["mailbox"] = address
                    message["key"] = f"jmap-{address}-{message['key'][len('jmap-'):]}"
                    messages.append(message)
                cursors[address] = read["cursor"]
                more = more or bool(read["more"])
                # Meetings and contacts come with each mailbox's first page, not again with the pages after it.
                if not (place or "").startswith("jmap:q:"):
                    self._add_meetings_and_contacts(extras, address)
        finally:
            self._as(self.default_sender)
        return {"cursor": MANY + json.dumps(cursors, sort_keys=True, separators=(",", ":")), "more": more, "messages": messages, **extras}

    def watch(self, since: str | None = None) -> dict:
        """Waits on each named mailbox's event source until its mail changes, or `WATCH_SECONDS`, and says whether it
        did. Nothing a server pushes is passed on."""
        what = "nothing was watched"
        names = self._mailboxes_named() if self.master else [self.sender]
        # Done as soon as one changed, or none is left waiting. The others' servers may say nothing for half a minute.
        changed, waiting, done = [], len(names), threading.Event()
        lock = threading.Lock()
        deadline = time.monotonic() + WATCH_SECONDS

        def one(address: str):
            nonlocal waiting
            mine = copy.copy(self)
            mine._sessions = dict(self._sessions)
            mine._as(address)
            try:
                if mine._waited(deadline, done, what):
                    with lock:
                        changed.append(address)
                    done.set()
            except (MailError, _Unsent, _NoAnswer):
                pass
            finally:
                with lock:
                    waiting -= 1
                    if not waiting:
                        done.set()

        for address in names:
            threading.Thread(target=one, args=(address,), daemon=True).start()
        done.wait(WATCH_SECONDS + 5)
        with lock:
            return {"changed": bool(changed), "mailboxes": sorted(changed)}

    def _waited(self, deadline: float, done: threading.Event, what: str) -> bool:
        """Whether this mailbox's mail changed before the deadline, by its event source."""
        session = self._load_session(what)
        template = session.get("events")
        if not template:
            raise MailError(f"the mail server offers no event source, so {what}")
        account = session["account"]
        state = self._state(account, what)
        url = template.replace("{types}", "Email").replace("{closeafter}", "no").replace("{ping}", "30")
        if not self._ours(url):
            raise MailError(f"the mail server's event source is on another host, so Sepia sent it nothing and {what}")
        request = urllib.request.Request(url, method="GET")
        request.add_header("Authorization", self._authorization)
        request.add_header("Accept", "text/event-stream")
        try:
            response = self._opener.open(request, timeout=60)
        except (urllib.error.URLError, OSError):
            raise _Unsent("the event source couldn't be opened") from None
        try:
            event = ""
            while time.monotonic() < deadline and not done.is_set():
                line = response.readline(64 * 1024)
                if not line:
                    return False
                line = line.decode("utf-8", "replace").strip()
                if line.startswith("event:"):
                    event = line[len("event:"):].strip()
                elif line.startswith("data:") and event == "state":
                    try:
                        pushed = json.loads(line[len("data:"):])["changed"][account]["Email"]
                    except (ValueError, KeyError, TypeError):
                        continue
                    if pushed != state:
                        return True
                elif not line:
                    event = ""
            return False
        except OSError:
            return False
        finally:
            response.close()

    def _state(self, account: str, what: str) -> str:
        found = self._call([["Email/get", {"accountId": account, "ids": [], "properties": ["id"]}, "s"]], what)
        state = self._answer(found, "s", what).get("state")
        if not isinstance(state, str) or not state:
            raise MailError(f"the mail server gave no state to read on from, so {what}")
        return state

    def _read(self, since: str | None, after: str | None, what: str) -> dict:
        account = self._load_session(what)["account"]
        boxes = self._mailboxes(what)
        inbox, sent = boxes.get("inbox"), boxes.get("sent")
        if not inbox:
            raise MailError(f"the account has no Inbox, so {what}")
        own = {email for _, email in self._identities(what)} | {self.sender.lower()}
        cursor = since or ""
        if cursor.startswith("jmap:s:"):
            state = cursor[len("jmap:s:"):]
            found = self._call([["Email/changes", {"accountId": account, "sinceState": state, "maxChanges": MOST_READ}, "c"]], what)
            name, answer = found.get("c", ("error", {}))
            if name == "error" and _error_type(answer) == "cannotCalculateChanges":
                day = (datetime.now(timezone.utc) - timedelta(days=DAYS_BACK)).date().isoformat()
                return self._query(account, self._state(account, what), 0, day, inbox, sent, own, what)
            answer = self._answer(found, "c", what)
            ids = [i for i in answer.get("created") or [] if isinstance(i, str)]
            listed = self._listed(account, ids, inbox, sent, own, what)
            more = bool(answer.get("hasMoreChanges"))
            return {"cursor": f"jmap:s:{answer.get('newState') or state}", "more": more, "messages": self._messages(listed, what)}
        if cursor.startswith("jmap:q:"):
            state, position, day = (cursor[len("jmap:q:"):].rsplit(":", 2) + ["", "", ""])[:3]
            if position.isdigit() and re.fullmatch(r"\d{4}-\d{2}-\d{2}", day):
                return self._query(account, state, int(position), day, inbox, sent, own, what)
        day = after if after and re.fullmatch(r"\d{4}-\d{2}-\d{2}", after) else datetime.now(timezone.utc).date().isoformat()
        return self._query(account, self._state(account, what), 0, day, inbox, sent, own, what)

    def _query(self, account: str, state: str, position: int, day: str, inbox: str, sent: str | None, own: set, what: str) -> dict:
        """The first read: Inbox and Sent since `day`, a page at a time, then each page's threads."""
        boxes = [{"inMailbox": inbox}] + ([{"inMailbox": sent}] if sent else [])
        start = datetime.combine(date.fromisoformat(day), datetime.min.time(), tzinfo=timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
        query = {
            "accountId": account,
            "filter": {"operator": "AND", "conditions": [{"after": start}, {"operator": "OR", "conditions": boxes}]},
            "sort": [{"property": "receivedAt", "isAscending": True}],
            "position": position,
            "limit": MOST_READ,
            "calculateTotal": True,
        }
        found = self._call([["Email/query", query, "q"]], what)
        answer = self._answer(found, "q", what)
        ids = [i for i in answer.get("ids") or [] if isinstance(i, str)]
        listed = self._listed(account, ids, inbox, sent, own, what)
        # Each thread comes whole, as far as the account holds it, so its earlier messages are read with it.
        threads = sorted({m["threadId"] for m in listed if m.get("threadId")})
        if threads:
            got = self._answer(self._call([["Thread/get", {"accountId": account, "ids": threads}, "t"]], what), "t", what)
            seen = {m["id"] for m in listed}
            earlier = []
            for thread in got.get("list") or []:
                earlier += [i for i in (thread.get("emailIds") or [])[-MOST_IN_A_THREAD:] if isinstance(i, str) and i not in seen]
            if earlier:
                listed += self._listed(account, earlier, inbox, sent, own, what)
        total = answer.get("total")
        following = position + len(ids)
        more = bool(ids) and (following < total if isinstance(total, int) else len(ids) == MOST_READ)
        cursor = f"jmap:q:{state}:{following}:{day}" if more else f"jmap:s:{state}"
        return {"cursor": cursor, "more": more, "messages": self._messages(listed, what)}

    def _listed(self, account: str, ids: list, inbox: str, sent: str | None, own: set, what: str) -> list:
        """The messages with these ids that came in to the Inbox, or that the account sent, each marked which."""
        if not ids:
            return []
        properties = ["id", "threadId", "mailboxIds", "blobId", "from", "receivedAt"]
        got = self._answer(self._call([["Email/get", {"accountId": account, "ids": ids, "properties": properties}, "g"]], what), "g", what)
        listed = []
        for email in got.get("list") or []:
            boxes = email.get("mailboxIds") or {}
            senders = {str(a.get("email") or "").lower() for a in email.get("from") or [] if isinstance(a, dict)}
            if sent and boxes.get(sent) and senders & own:
                email["own"] = True
            elif boxes.get(inbox) and not senders & own:
                email["own"] = False
            else:
                continue
            listed.append(email)
        return listed

    def _messages(self, listed: list, what: str) -> list:
        """Each message downloaded and read as the mail connector reads one, oldest first."""
        download = self._load_session(what)["download"]
        account = self._session["account"]
        messages, done = [], set()
        for email in sorted(listed, key=lambda e: (str(e.get("receivedAt") or ""), str(e.get("id")))):
            if email["id"] in done or not isinstance(email.get("blobId"), str):
                continue
            done.add(email["id"])
            url = (
                download.replace("{accountId}", urllib.parse.quote(account, safe=""))
                .replace("{blobId}", urllib.parse.quote(email["blobId"], safe=""))
                .replace("{name}", "message.eml")
                .replace("{type}", urllib.parse.quote("message/rfc822", safe=""))
            )
            message = self.one(f"{self.sender}/{email['id']}", lambda: self._downloaded(url))
            message["key"] = f"jmap-{email['id']}"
            message["thread"] = thread_id(email.get("threadId"))
            message["own"] = email["own"]
            messages.append(message)
        return messages

    def _downloaded(self, url: str) -> dict:
        status, raw, _ = self._http("GET", url, limit=LONGEST_MESSAGE)
        if status != 200:
            raise MailError(f"the mail server didn't give a message it listed ({status}), so nothing from this read was kept")
        return self.reply(raw)

    def write(self, operation: str, params: dict, key: str) -> dict:
        nothing = "so nothing was sent"
        self._as(self.default_sender)
        try:
            message = self.compose(operation, params, key)
            cc, bcc = self.copies(operation, params)
            session = self._load_session(nothing)
            if SUBMISSION not in session["capabilities"]:
                raise MailError(f"the mail server doesn't offer JMAP submission, {nothing}")
            boxes = self._mailboxes(nothing)
            identity = next((i for i, email in self._identities(nothing) if email == self.sender.lower()), None)
            uploaded = [
                {"blobId": self._upload_blob(ctype, data, nothing), "type": ctype, "name": name, "disposition": "attachment"}
                for name, ctype, data in files_of(message)
            ]
        except MailError as e:
            return {"outcome": "rejected", "message": str(e)}
        except (_Unsent, _NoAnswer) as e:
            return {"outcome": "rejected", "message": f"the mail server couldn't be reached, {nothing} ({e})"}
        if identity is None:
            return {"outcome": "rejected", "message": f"the account has no identity that sends as the login's `from`, {nothing}"}
        sent, drafts = boxes.get("sent"), boxes.get("drafts")
        if not sent:
            return {"outcome": "rejected", "message": f"the account has no Sent mailbox, {nothing}"}
        to = _address(message["To"], "the address to send to")
        message_id = str(message["Message-ID"])
        answering = [str(message["In-Reply-To"]).strip("<>")] if message["In-Reply-To"] else None
        email = {
            "mailboxIds": {drafts or sent: True},
            "keywords": {"$draft": True, "$seen": True} if drafts else {"$seen": True},
            "from": [{"email": self.sender}],
            "to": [{"email": to}],
            "subject": str(message["Subject"]),
            "messageId": [message_id.strip("<>")],
            "inReplyTo": answering,
            "references": answering,
            "sentAt": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "bodyValues": {"text": {"value": body_text(message)}},
            "textBody": [{"partId": "text", "type": "text/plain"}],
        }
        if cc:
            email["cc"] = [{"email": a} for a in cc]
        if uploaded:
            email["attachments"] = uploaded
        # BCC is only in the envelope, so the message itself never names who else it went to.
        recipients = [{"email": a} for a in [to] + cc + bcc]
        submission = {"emailId": "#email", "identityId": identity, "envelope": {"mailFrom": {"email": self.sender}, "rcptTo": recipients}}
        submit = {"accountId": session["account"], "create": {"send": submission}}
        if drafts:
            submit["onSuccessUpdateEmail"] = {"#send": {f"mailboxIds/{drafts}": None, f"mailboxIds/{sent}": True, "keywords/$draft": None}}
        calls = [["Email/set", {"accountId": session["account"], "create": {"email": email}}, "e"], ["EmailSubmission/set", submit, "s"]]
        try:
            found = self._call(calls, nothing)
        except _Unsent as e:
            return {"outcome": "rejected", "message": f"the request never reached the mail server ({e}), {nothing}"}
        except _NoAnswer as e:
            return {"outcome": "unsure", "message": f"the message was handed to the mail server and no answer came back ({e}), so it may have been sent"}
        except _Failed:
            return {"outcome": "unsure", "message": "the mail server failed while it had the message, so it may have been sent"}
        except MailError as e:
            return {"outcome": "rejected", "message": str(e)}
        made = self._made(found, "e", "email")
        if made is None:
            return {"outcome": "rejected", "message": f"the mail server wouldn't make the message ({self._why(found, 'e', 'email')}), {nothing}"}
        if self._made(found, "s", "send") is None:
            why = self._why(found, "s", "send")
            # The draft it made isn't left lying in Drafts.
            try:
                self._call([["Email/set", {"accountId": session["account"], "destroy": [made.get("id")]}, "d"]], nothing)
            except (MailError, _Unsent, _NoAnswer):
                pass
            return {"outcome": "rejected", "message": f"the mail server wouldn't send the message ({why}), {nothing}"}
        return {"outcome": "done", "result": {"message_id": message_id, "thread": made.get("threadId")}}

    def _made(self, found: dict, call_id: str, creation: str):
        name, answer = found.get(call_id, ("error", {}))
        if name == "error":
            return None
        made = (answer.get("created") or {}).get(creation)
        return made if isinstance(made, dict) else None

    def _why(self, found: dict, call_id: str, creation: str) -> str:
        name, answer = found.get(call_id, ("error", {}))
        if name == "error":
            return _error_type(answer)
        return _error_type((answer.get("notCreated") or {}).get(creation))
