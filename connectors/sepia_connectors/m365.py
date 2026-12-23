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

New mail is read with Graph's delta query on the inbox. The cursor is the delta link Graph gave,
`m365:d:<path>`, or the next page of a read that took more than one go, `m365:n:<path>`, each as a path on Graph's own
host. Graph forgets a delta link after a while and answers 410: the inbox is then read again from the day before, and
the answer says `expired`. A cursor from before delta links, `m365:t:<time>`, starts a delta query from that time.
"""

from __future__ import annotations

import base64
import json
import os
import re
import urllib.parse
from datetime import date, timedelta

from .base import OAuth, OwnError, call, own_link
from .mail import LOCAL, MOST_READ, TIMEOUT, Mail, off_limits
from .mail_mime import LONGEST_ANSWER, LONGEST_MESSAGE, MailError, _address, body_text, files_of, thread_id

ALLOW_LOCAL = "SEPIA_ALLOW_LOCAL_SERVICES"
# What a delta query reads of each message.
SELECTED = "id,conversationId,from,toRecipients,subject,receivedDateTime,internetMessageId"
DELTA = "/v1.0/me/mailFolders/inbox/messages/delta"
# What a refresh asks for: Graph's mail permissions the app was given, and a refresh token to keep.
SCOPE = "offline_access https://graph.microsoft.com/.default"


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

    def _http(self, method: str, path: str, body: bytes | None = None, accept: str = "application/json", limit: int = LONGEST_ANSWER, prefer: str | None = None) -> tuple[int, bytes]:
        for attempt in range(2):
            headers = {"Authorization": f"Bearer {self._token(renew=attempt > 0)}", "Accept": accept}
            if body is not None:
                headers["Content-Type"] = "application/json"
            if prefer:
                headers["Prefer"] = prefer
            try:
                reply = call(f"{self._base()}{path}", method, headers, body, what="Microsoft 365", limit=limit, timeout=TIMEOUT)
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

    def _delta_from(self, day: str) -> str:
        """The first page of a delta query on the inbox, for mail received from `day` on."""
        when = day if "T" in day else f"{day}T00:00:00Z"
        return f"{DELTA}?" + urllib.parse.urlencode({"$select": SELECTED, "$filter": f"receivedDateTime ge {when}"})

    def inbox(self, since: str | None = None, after: str | None = None) -> dict:
        day = after or (date.today() - timedelta(days=7)).isoformat()
        expired = False
        if since and since[:7] in ("m365:d:", "m365:n:"):
            try:
                path = own_link(since[7:], self._base(), "Microsoft 365")
            except OwnError:
                path, expired = self._delta_from(day), True
        elif since and since.startswith("m365:t:") and re.fullmatch(r"[0-9T:.+Z-]{10,40}", since[7:].strip()):
            path = self._delta_from(since[7:].strip())
        else:
            path = self._delta_from(day)
        prefer = f"odata.maxpagesize={MOST_READ}"
        status, raw = self._http("GET", path, prefer=prefer)
        if status == 410 and not expired:
            # Graph has forgotten the delta link: the inbox is read again from the day before.
            expired = True
            status, raw = self._http("GET", self._delta_from(day), prefer=prefer)
        if status in (401, 403):
            raise MailError("Microsoft 365 refused the login while reading the mailbox")
        if status != 200:
            raise MailError(f"Microsoft 365 answered {status} while listing messages")
        try:
            listed = json.loads(raw)
        except ValueError:
            raise MailError("Microsoft 365's list of messages couldn't be read") from None
        items = listed.get("value") or []

        messages = []
        for item in items[:MOST_READ]:
            mid = str(item.get("id") or "")
            # A message moved out of the inbox or deleted comes as removed, and there's nothing to read.
            if not mid or "@removed" in item:
                continue
            r_status, mime_bytes = self._http("GET", f"/v1.0/me/messages/{urllib.parse.quote(mid, safe='')}/$value", accept="text/plain", limit=LONGEST_MESSAGE)
            if r_status == 404:
                continue
            if r_status != 200:
                raise MailError(f"Microsoft 365 answered {r_status} while reading a message")
            msg = self.reply(mime_bytes)
            sender = (msg.get("from") or "").lower()
            msg["key"] = f"m365-{mid}"
            msg["thread"] = thread_id(item.get("conversationId"))
            msg["own"] = sender == self.sender.lower()
            messages.append(msg)

        # The next read goes on from the next page, or from the delta link once every page is read. Both stay on
        # Graph's own host.
        following = listed.get("@odata.nextLink")
        delta = listed.get("@odata.deltaLink")
        if following:
            cursor = f"m365:n:{own_link(str(following), self._base(), 'Microsoft 365')}"
        elif delta:
            cursor = f"m365:d:{own_link(str(delta), self._base(), 'Microsoft 365')}"
        else:
            cursor = since or ""
        return {"cursor": cursor, "more": bool(following), "messages": messages, "expired": expired}

    def write(self, operation: str, params: dict, key: str) -> dict:
        try:
            message = self.compose(operation, params, key)
            cc, bcc = self.copies(operation, params)
        except MailError as e:
            return {"outcome": "rejected", "message": str(e)}
        to = _address(message["To"], "the address to send to")
        msg_obj: dict = {
            "subject": str(message["Subject"]),
            "body": {"contentType": "Text", "content": body_text(message)},
            "toRecipients": [{"emailAddress": {"address": to}}],
        }
        # Graph's own fields: BCC goes in bccRecipients, which Graph never puts in the message's headers.
        if cc:
            msg_obj["ccRecipients"] = [{"emailAddress": {"address": a}} for a in cc]
        if bcc:
            msg_obj["bccRecipients"] = [{"emailAddress": {"address": a}} for a in bcc]
        files = files_of(message)
        if files:
            msg_obj["attachments"] = [
                {"@odata.type": "#microsoft.graph.fileAttachment", "name": name, "contentType": kind, "contentBytes": base64.b64encode(data).decode("ascii")}
                for name, kind, data in files
            ]
        headers = []
        if message["In-Reply-To"]:
            headers.append({"name": "In-Reply-To", "value": str(message["In-Reply-To"])})
        if headers:
            msg_obj["internetMessageHeaders"] = headers
        payload = json.dumps({"message": msg_obj, "saveToSentItems": True}).encode("utf-8")
        try:
            status, _ = self._http("POST", "/v1.0/me/sendMail", body=payload)
        except MailError as e:
            return {"outcome": "unsure", "message": str(e)}
        if status in (400, 401, 403):
            return {"outcome": "rejected", "message": f"Microsoft 365 refused to send the message ({status}), so nothing was sent"}
        if status not in (200, 202):
            return {"outcome": "unsure", "message": f"Microsoft 365 answered {status} while sending, so the message may or may not have gone"}
        return {"outcome": "done", "result": {"message_id": str(message["Message-ID"])}}
