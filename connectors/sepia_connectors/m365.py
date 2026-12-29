"""Email over Microsoft Graph Mail API (https://graph.microsoft.com): the mail connector for Microsoft 365 / Outlook.

Login DSN:
    m365s://graph.microsoft.com?access_token=TOKEN&from=hello@firm.example
    m365s://graph.microsoft.com?refresh_token=R&client_id=ID&client_secret=SEC&tenant=TENANT&from=hello@firm.example
    m365://127.0.0.1:PORT?access_token=TOKEN&from=hello@firm.example   # local fake only with SEPIA_ALLOW_LOCAL_SERVICES=1

Host-pinned to graph.microsoft.com, and login.microsoftonline.com for token refresh (or localhost when
SEPIA_ALLOW_LOCAL_SERVICES=1). Redirects are never followed, and neither is a next page or delta link to another host.
Errors never quote tokens or message content.

The refresh token is traded through `base.OAuth`, and again when Graph refuses the access token. Microsoft rotates
refresh tokens, and the worker keeps the new one sealed. Graph is asked with backoff while it answers 429 or 5xx.

New mail is read with Graph's delta query on the inbox, and once that's read to its end, on Sent Items, so what the firm
sent from Outlook joins its thread. The cursor, `m365:b:<json>`, keeps where each folder got to: the delta link Graph
gave, `d:<path>`, or the next page of a read that took more than one go, `n:<path>`, each as a path on Graph's own host.
Graph forgets a delta link after a while and answers 410: that folder is then read again from the day before, and the
answer says `expired`. A cursor from before Sent Items was read, `m365:d:`, `m365:n:` or `m365:t:<time>`, is the inbox's.

The worker keeps the firm's own message only in a thread somebody outside wrote in. So a message that answers one the
firm sent, perhaps weeks before, comes with that one (`_earlier`).

Meetings: about every `CALENDAR_MINUTES`, a read also gives the mailbox's `events` from `EVENTS_BACK` days back to
`EVENTS_AHEAD` ahead, each time a repeating one happens on its own, as `jmap.py` gives them. One marked private, personal
or confidential in Outlook is never read. It needs the permission Calendars.Read: without it, only the meetings are
missing, and the answer says why in `calendar_problem`. A failure in Sent Items is said the same way, in `sent_problem`,
so neither holds up what came in.

Sending: a message goes as MIME, whole. Graph refuses a message given as JSON that names what it answers, since it takes
only headers starting `x-` there. The message's own id goes in `X-Sepia-Message-ID` too, so the copy in Sent Items is
known for the one Sepia already keeps, and an answer to it for an answer to Sepia's, even where Exchange gave it another.
"""

from __future__ import annotations

import base64
import json
import os
import re
import urllib.parse
from datetime import date, datetime, timedelta, timezone

from .base import OAuth, OwnError, TooLong, call, own_link
from .jmap import EVENTS_AHEAD, EVENTS_BACK, MOST_EVENTS, whole_calendar
from .mail import LOCAL, MOST_READ, TIMEOUT, Mail, off_limits
from .mail_mime import ADDRESS, LONGEST_ANSWER, LONGEST_MESSAGE, MailError, Unreadable, _address, thread_id

ALLOW_LOCAL = "SEPIA_ALLOW_LOCAL_SERVICES"
# What a delta query reads of each message.
SELECTED = "id,conversationId,from,toRecipients,subject,receivedDateTime,internetMessageId"
INBOX, SENT = "inbox", "sentitems"
FOLDERS = "/v1.0/me/mailFolders"
# The cursor for both folders and the calendar.
BOTH = "m365:b:"
# Where a message Sepia sent keeps the id Sepia gave it, and how it's read back.
OWN_ID = "X-Sepia-Message-ID"
OWN_ID_LINE = re.compile(rb"^" + OWN_ID.encode() + rb":\s*<([^<>\s]{1,300})>", re.IGNORECASE | re.MULTILINE)
# The most of the firm's own messages read with one that answers them.
MOST_ANSWERED = 5
# How often the calendar is read again, in minutes, and what's read of each event.
CALENDAR_MINUTES = 10
EVENT_FIELDS = "id,iCalUId,type,originalStart,subject,start,end,location,onlineMeeting,organizer,attendees,isCancelled,sensitivity"
# What Graph calls an answer to an invitation, as the worker keeps it. Anything else hasn't answered yet.
ANSWERS = {"accepted": "accepted", "organizer": "accepted", "declined": "declined", "tentativelyAccepted": "tentative"}
# What a refresh asks for: Graph's mail permissions the app was given, and a refresh token to keep.
SCOPE = "offline_access https://graph.microsoft.com/.default"


def _utc(given) -> str | None:
    """A time as Graph gives one when it's asked for UTC, such as `2026-06-01T10:00:00.0000000`, as `...Z`."""
    text = str((given or {}).get("dateTime") or "")[:19] if isinstance(given, dict) else str(given or "")[:19]
    return f"{text}Z" if re.fullmatch(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}", text) else None


def _line(value, most: int = 300) -> str | None:
    return " ".join(str(value or "").split())[:most] or None


def _person(given) -> tuple[str | None, str | None]:
    """Someone's address and name, as Graph names a person."""
    about = (given or {}).get("emailAddress") if isinstance(given, dict) else None
    address = str((about or {}).get("address") or "").strip()
    return (address.lower() if ADDRESS.fullmatch(address) else None), _line((about or {}).get("name"), 200)


def _event(event: dict, account: str) -> dict | None:
    """One event as the worker keeps a meeting, or None for one that was cancelled, that its owner marked private, or
    that has no time."""
    uid, starts = _line(event.get("iCalUId") or event.get("id")), _utc(event.get("start"))
    if not uid or not starts or event.get("isCancelled") or str(event.get("sensitivity") or "normal") != "normal":
        return None
    # Each time a repeating event happens is its own meeting, by when it was first meant to be.
    if event.get("type") in ("occurrence", "exception"):
        uid = f"{uid}#{_utc(event.get('originalStart')) or starts}"
    attendees = []
    for person in event.get("attendees") or []:
        email, name = _person(person)
        if email and len(attendees) < 100:
            answer = (person.get("status") or {}).get("response")
            attendees.append({"email": email, "name": name, "status": ANSWERS.get(answer, "needs-action")})
    return {
        "uid": uid,
        "account": account,
        "title": _line(event.get("subject")),
        "starts_at": starts,
        "ends_at": _utc(event.get("end")),
        "location": _line((event.get("location") or {}).get("displayName")) or _line((event.get("onlineMeeting") or {}).get("joinUrl")),
        "organizer": _person(event.get("organizer"))[0],
        "attendees": attendees,
    }


class M365(Mail):
    def __init__(self, dsn: str, profile: dict | None = None):
        parts = urllib.parse.urlsplit(dsn)
        if parts.scheme not in ("m365s", "m365"):
            raise MailError("a Microsoft 365 login starts with m365s://")
        self.host = (parts.hostname or "").lower()
        if not self.host or not re.fullmatch(r"[a-z0-9.:-]{1,253}", self.host):
            raise MailError("the Microsoft 365 login names no host")
        if off_limits(self.host):
            raise MailError("the Microsoft 365 login points to a cloud metadata service, which is refused")
        local = self.host in LOCAL and os.environ.get(ALLOW_LOCAL, "").strip() == "1"
        self.scheme = "https" if parts.scheme == "m365s" else "http"
        if self.scheme == "http" and not local:
            raise MailError("Microsoft 365 logins must use m365s:// over TLS")
        if not local and not (self.host == "graph.microsoft.com" or self.host.endswith(".microsoft.com")):
            raise MailError("a Microsoft 365 login may only connect to graph.microsoft.com")
        try:
            self.port = parts.port or (443 if self.scheme == "https" else 80)
        except ValueError:
            raise MailError("the Microsoft 365 login's port isn't a number") from None
        query = urllib.parse.parse_qs(parts.query)
        one = lambda name: (query.get(name) or [""])[0].strip()
        self.access_token = one("access_token")
        refresh, client_id, client_secret = one("refresh_token"), one("client_id"), one("client_secret")
        if not self.access_token and not (refresh and client_id and client_secret):
            raise MailError("the Microsoft 365 login needs an access token or refresh credentials")
        tenant = one("tenant") or "common"
        if not re.fullmatch(r"[A-Za-z0-9.-]{1,100}", tenant):
            raise MailError("the Microsoft 365 login's tenant isn't a tenant id or domain")
        self.sender = _address(urllib.parse.unquote((query.get("from") or [""])[0]), "the login's `from`")
        self.operations = {name: (op or {}) for name, op in ((profile or {}).get("operations") or {}).items()}
        self.security = "tls" if self.scheme == "https" else "none"
        self.imap_port = None
        # The refresh token goes only to Microsoft's sign-in for the tenant, or to the local fake's own.
        token_url = f"{self._base()}/token" if local else f"https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token"
        self.oauth = None if self.access_token else OAuth(token_url, client_id, client_secret, refresh, "Microsoft 365", scope=one("scope") or SCOPE)

    def _base(self) -> str:
        default = 443 if self.scheme == "https" else 80
        port = "" if self.port == default else f":{self.port}"
        return f"{self.scheme}://{self.host}{port}"

    def _token(self, renew: bool = False) -> str:
        if self.oauth is None:
            return self.access_token
        try:
            return self.oauth.renew() if renew else self.oauth.token()
        except OwnError:
            raise MailError("Microsoft 365 refused the refresh token. Sign in again in Build's Connect") from None

    def _http(self, method: str, path: str, body: bytes | None = None, accept: str = "application/json", limit: int = LONGEST_ANSWER, prefer: str | None = None, kind: str = "application/json") -> tuple[int, bytes]:
        for attempt in range(2):
            headers = {"Authorization": f"Bearer {self._token(renew=attempt > 0)}", "Accept": accept}
            if body is not None:
                headers["Content-Type"] = kind
            if prefer:
                headers["Prefer"] = prefer
            try:
                reply = call(f"{self._base()}{path}", method, headers, body, what="Microsoft 365", limit=limit, timeout=TIMEOUT)
            except TooLong as e:
                raise Unreadable(str(e)) from None
            except OwnError:
                raise MailError("Microsoft 365 couldn't be reached from Sepia's server, or stayed busy") from None
            # An access token that ran out is renewed once, when there's a refresh token to renew it with.
            if reply.status == 401 and self.oauth is not None and attempt == 0:
                continue
            return reply.status, reply.body if 200 <= reply.status < 300 else b""
        return 401, b""

    def check(self) -> dict:
        status, raw = self._http("GET", "/v1.0/me")
        if status in (401, 403):
            raise MailError("Microsoft 365 refused the login. Check the token and Mail permissions")
        if status != 200:
            raise MailError(f"Microsoft 365 answered {status} while checking the mailbox")
        try:
            me = json.loads(raw)
        except ValueError:
            raise MailError("Microsoft 365's profile response couldn't be read") from None
        return {"ok": True, "read_only": False, "address": me.get("mail") or me.get("userPrincipalName") or self.sender}

    def _delta_from(self, folder: str, day: str) -> str:
        """The first page of a delta query on a folder, for mail received from `day` on. A sent message was received
        when it was sent."""
        when = day if "T" in day else f"{day}T00:00:00Z"
        return f"{FOLDERS}/{folder}/messages/delta?" + urllib.parse.urlencode({"$select": SELECTED, "$filter": f"receivedDateTime ge {when}"})

    def inbox(self, since: str | None = None, after: str | None = None) -> dict:
        """What came in past `since`, the cursor the last read gave, or with none, since the day `after` (YYYY-MM-DD).
        Once that's all read, what the firm sent, and the calendar when it's time."""
        day = after or (date.today() - timedelta(days=7)).isoformat()
        place = self._place(since)
        # Where Sent Items starts is kept until it's reached, since the inbox may take several reads first.
        start = place.get("from") or day
        read = self._folder(INBOX, place.get("inbox"), start if place.get("inbox") is None else day)
        place["inbox"] = read["place"]
        messages, more, expired, said = read["messages"], read["more"], read["expired"], {}
        if not more:
            try:
                sent = self._folder(SENT, place.get("sent"), start if place.get("sent") is None else day)
            except OwnError as e:
                said["sent_problem"] = str(e)
            else:
                place["sent"] = sent["place"]
                messages, more, expired = messages + sent["messages"], sent["more"], expired or sent["expired"]
        if place.get("sent"):
            place.pop("from", None)
        else:
            place["from"] = start
        now = datetime.now(timezone.utc)
        if not more and str(place.get("calendar") or "") <= (now - timedelta(minutes=CALENDAR_MINUTES)).strftime("%Y-%m-%dT%H:%M:%SZ"):
            place["calendar"] = now.strftime("%Y-%m-%dT%H:%M:%SZ")
            try:
                said.update(self._meetings(now))
            except (OwnError, ValueError, TypeError, AttributeError) as e:
                said["calendar_problem"] = str(e) if isinstance(e, OwnError) else "Microsoft 365's calendar couldn't be read, so no meetings were read"
        return {"cursor": BOTH + json.dumps(place, sort_keys=True, separators=(",", ":")), "more": more, "messages": messages, "expired": expired, **said}

    def _place(self, since: str | None) -> dict:
        """Where the last read got to in each folder, and when it last read the calendar."""
        if not since:
            return {}
        if since.startswith(BOTH):
            try:
                given = json.loads(since[len(BOTH):])
            except ValueError:
                given = None
            return {k: v for k, v in given.items() if k in ("inbox", "sent", "calendar", "from") and isinstance(v, str)} if isinstance(given, dict) else {}
        return {"inbox": since[len("m365:"):]} if since.startswith("m365:") else {}

    def _folder(self, folder: str, place: str | None, day: str) -> dict:
        """One page of what's new in a folder past `place`, or since `day`, oldest first, and where the next starts."""
        expired, path = False, self._delta_from(folder, day)
        if place and place[:2] in ("d:", "n:"):
            try:
                path = own_link(place[2:], self._base(), "Microsoft 365")
            except OwnError:
                expired = True
        elif place and place.startswith("t:") and re.fullmatch(r"[0-9T:.+Z-]{10,40}", place[2:].strip()):
            path = self._delta_from(folder, place[2:].strip())
        prefer = f"odata.maxpagesize={MOST_READ}"
        status, raw = self._http("GET", path, prefer=prefer)
        if status == 410 and not expired:
            # Graph has forgotten the delta link: the folder is read again from the day before.
            expired = True
            status, raw = self._http("GET", self._delta_from(folder, day), prefer=prefer)
        if status in (401, 403):
            raise MailError("Microsoft 365 refused the login while reading the mailbox")
        if status != 200:
            raise MailError(f"Microsoft 365 answered {status} while listing messages")
        listed = self._json(raw, "list of messages")

        messages, given, sent = [], set(), {}
        for item in listed.get("value") or []:
            # A message moved out of the folder or deleted comes as removed, and there's nothing to read.
            if not item.get("id") or "@removed" in item:
                continue
            message = self._message(item, own=folder == SENT)
            if message is None:
                continue
            for earlier in self._earlier(item, message, sent) if folder == INBOX and not message["own"] else []:
                if earlier["key"] not in given:
                    given.add(earlier["key"])
                    messages.append(earlier)
            messages.append(message)
        messages.sort(key=lambda m: str(m.get("sent_at") or ""))

        # The next read goes on from the next page, or from the delta link once every page is read. Both stay on
        # Graph's own host.
        following, delta = listed.get("@odata.nextLink"), listed.get("@odata.deltaLink")
        if following:
            place = f"n:{own_link(str(following), self._base(), 'Microsoft 365')}"
        elif delta:
            place = f"d:{own_link(str(delta), self._base(), 'Microsoft 365')}"
        return {"place": place or f"t:{day}", "more": bool(following), "messages": messages, "expired": expired}

    def _json(self, raw: bytes, what: str) -> dict:
        try:
            given = json.loads(raw)
        except ValueError:
            given = None
        if not isinstance(given, dict):
            raise MailError(f"Microsoft 365's {what} couldn't be read")
        return given

    def _message(self, item: dict, own: bool) -> dict | None:
        """One message, read from its MIME as the worker needs it, or None if it's gone. `own` is whether it's from Sent
        Items, where one Sepia sent is given the id Sepia knows it by."""
        mid = str(item["id"])
        message = self.one(mid, lambda: self._read(mid, own))
        if message is None:
            return None
        message["key"] = f"m365-{mid}"
        message["thread"] = thread_id(item.get("conversationId"))
        message["own"] = own or (message.get("from") or "").lower() == self.sender.lower()
        return message

    def _read(self, mid: str, own: bool) -> dict | None:
        status, raw = self._http("GET", f"/v1.0/me/messages/{urllib.parse.quote(mid, safe='')}/$value", accept="text/plain", limit=LONGEST_MESSAGE)
        if status == 404:
            return None
        if status != 200:
            raise MailError(f"Microsoft 365 answered {status} while reading a message")
        message = self.reply(raw)
        if own:
            known = OWN_ID_LINE.search(re.split(rb"\r?\n\r?\n", raw, maxsplit=1)[0])
            if known:
                message["message_id"] = known.group(1).decode("ascii", "replace")
        return message

    def _earlier(self, item: dict, message: dict, sent_in: dict) -> list[dict]:
        """What the firm sent that a message answers, from Sent Items, at most `MOST_ANSWERED`, newest first. Graph finds
        them by their conversation, kept in `sent_in` for the next message of the same one. If it can't, the message is
        read without them.

        Where Exchange gave a message Sepia sent an id of its own, the answer names that one: it's put right here, so the
        answer finds its thread and its decision."""
        conversation, wanted = str(item.get("conversationId") or ""), message.get("refers_to") or []
        if not conversation or not wanted:
            return []
        if conversation not in sent_in:
            query = {"$filter": "conversationId eq '" + conversation.replace("'", "''") + "'", "$select": SELECTED, "$top": str(MOST_READ)}
            status, raw = self._http("GET", f"{FOLDERS}/{SENT}/messages?" + urllib.parse.urlencode(query))
            listed = (self._json(raw, "list of messages").get("value") or []) if status == 200 else []
            sent_in[conversation] = {str(i.get("internetMessageId") or "").strip("<> "): i for i in listed if i.get("id")}
        by_id, found = sent_in[conversation], []
        for named in [w for w in wanted if w in by_id][:MOST_ANSWERED]:
            sent = self._message(by_id[named], own=True)
            if sent is None:
                continue
            found.append(sent)
            known = str(sent.get("message_id") or "")
            if known and known != named and known not in wanted:
                message["refers_to"] = [known, *message["refers_to"]]
                local, _, domain = known.rpartition("@")
                if local and domain.lower() == self.sender.rsplit("@", 1)[1].lower():
                    message["answers"] = [local, *(message.get("answers") or [])]
        return found

    def _meetings(self, now: datetime) -> dict:
        """The mailbox's meetings around now, and the days they're all of, so one that's gone from the calendar can be
        told from one that wasn't read."""
        starts, ends = ((now + timedelta(days=days)).strftime("%Y-%m-%dT%H:%M:%SZ") for days in (-EVENTS_BACK, EVENTS_AHEAD))
        query = {"startDateTime": starts, "endDateTime": ends, "$select": EVENT_FIELDS, "$orderby": "start/dateTime", "$top": "100"}
        path, events, seen, read = "/v1.0/me/calendarView?" + urllib.parse.urlencode(query), [], set(), 0
        while path and read < MOST_EVENTS:
            status, raw = self._http("GET", path, prefer='outlook.timezone="UTC"')
            if status in (401, 403):
                raise MailError("Microsoft 365 didn't let Sepia read the calendar, so no meetings were read. Give the app the permission Calendars.Read, and sign in again")
            if status != 200:
                raise MailError(f"Microsoft 365 answered {status} while reading the calendar, so no meetings were read")
            page = self._json(raw, "calendar")
            for item in page.get("value") or []:
                read += 1
                event = _event(item, self.sender.lower())
                if event and event["uid"] not in seen:
                    seen.add(event["uid"])
                    events.append(event)
            following = page.get("@odata.nextLink")
            path = own_link(str(following), self._base(), "Microsoft 365") if following else None
        return {"events": events, **({} if path else {"calendars": [whole_calendar(self.sender.lower(), now)]})}

    def write(self, operation: str, params: dict, key: str) -> dict:
        try:
            message = self.compose(operation, params, key)
            _, bcc = self.copies(operation, params)
        except MailError as e:
            return {"outcome": "rejected", "message": str(e)}
        message[OWN_ID] = str(message["Message-ID"])
        if bcc:
            # Exchange sends to these and takes the header out of what everyone gets.
            message["Bcc"] = ", ".join(bcc)
        body = base64.b64encode(message.as_bytes(policy=message.policy.clone(linesep="\r\n")))
        try:
            status, _ = self._http("POST", "/v1.0/me/sendMail", body=body, kind="text/plain")
        except MailError as e:
            return {"outcome": "unsure", "message": str(e)}
        if status == 413:
            return {"outcome": "rejected", "message": "the message is larger than Microsoft 365 takes from another program, about 3 MB with its files, so nothing was sent"}
        if status in (400, 401, 403):
            return {"outcome": "rejected", "message": f"Microsoft 365 refused to send the message ({status}), so nothing was sent"}
        if status not in (200, 202):
            return {"outcome": "unsure", "message": f"Microsoft 365 answered {status} while sending, so the message may or may not have gone"}
        return {"outcome": "done", "result": {"message_id": str(message["Message-ID"])}}
