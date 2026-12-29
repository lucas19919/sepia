"""Email over Gmail REST API (https://gmail.googleapis.com): the mail connector for Google Workspace / Gmail accounts.

Login DSN:
    gmails://gmail.googleapis.com?access_token=TOKEN&from=hello@firm.example
    gmails://gmail.googleapis.com?refresh_token=R&client_id=ID&client_secret=SEC&from=hello@firm.example
    gmail://127.0.0.1:PORT?access_token=TOKEN&from=hello@firm.example   # local fake only with SEPIA_ALLOW_LOCAL_SERVICES=1

Host-pinned to gmail.googleapis.com (and oauth2.googleapis.com for token refresh), or localhost when
SEPIA_ALLOW_LOCAL_SERVICES=1. Redirects are never followed. Errors never quote tokens or message content.

The refresh token is traded through `base.OAuth`, and again when Gmail refuses the access token. Gmail is asked with
backoff while it answers 429 or 5xx. New mail is read from the mailbox's `historyId`, the cursor
`gmail:h:<id>`. Gmail lets old history go, and answers 404 for it: the inbox is then read again from the day before,
and the answer says `expired`.
"""

from __future__ import annotations

import base64
import json
import os
import re
import urllib.parse
from datetime import date, timedelta

from .base import OAuth, OwnError, TooLong, call
from .mail import LOCAL, MOST_READ, TIMEOUT, Mail, off_limits
from .mail_mime import LONGEST_ANSWER, LONGEST_MESSAGE, MailError, Unreadable, _address, thread_id

ALLOW_LOCAL = "SEPIA_ALLOW_LOCAL_SERVICES"


class Gmail(Mail):
    def __init__(self, dsn: str, profile: dict | None = None):
        parts = urllib.parse.urlsplit(dsn)
        if parts.scheme not in ("gmails", "gmail"):
            raise MailError("a Gmail login starts with gmails://")
        self.host = (parts.hostname or "").lower()
        if not self.host or not re.fullmatch(r"[a-z0-9.:-]{1,253}", self.host):
            raise MailError("the Gmail login names no host")
        if off_limits(self.host):
            raise MailError("the Gmail login points to a cloud metadata service, which is refused")
        local = self.host in LOCAL and os.environ.get(ALLOW_LOCAL, "").strip() == "1"
        self.scheme = "https" if parts.scheme == "gmails" else "http"
        if self.scheme == "http" and not local:
            raise MailError("Gmail logins must use gmails:// over TLS")
        if not local and not (self.host == "gmail.googleapis.com" or self.host.endswith(".googleapis.com")):
            raise MailError("a Gmail login may only connect to googleapis.com")
        try:
            self.port = parts.port or (443 if self.scheme == "https" else 80)
        except ValueError:
            raise MailError("the Gmail login's port isn't a number") from None
        query = urllib.parse.parse_qs(parts.query)
        self.access_token = (query.get("access_token") or [""])[0].strip()
        self.refresh_token = (query.get("refresh_token") or [""])[0].strip()
        self.client_id = (query.get("client_id") or [""])[0].strip()
        self.client_secret = (query.get("client_secret") or [""])[0].strip()
        if not self.access_token and not (self.refresh_token and self.client_id and self.client_secret):
            raise MailError("the Gmail login needs an access token or refresh credentials")
        self.sender = _address(urllib.parse.unquote((query.get("from") or [""])[0]), "the login's `from`")
        self.operations = {name: (op or {}) for name, op in ((profile or {}).get("operations") or {}).items()}
        self.security = "tls" if self.scheme == "https" else "none"
        self.imap_port = None
        self._local = local
        # The refresh token goes only to Google's token endpoint, or to the local fake's own.
        token_url = f"{self._base()}/token" if local else "https://oauth2.googleapis.com/token"
        self.oauth = None if self.access_token else OAuth(token_url, self.client_id, self.client_secret, self.refresh_token, "Gmail")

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
            raise MailError("Gmail refused the refresh token. Sign in again in Build's Connect") from None

    def _http(self, method: str, path: str, body: bytes | None = None, limit: int = LONGEST_ANSWER) -> tuple[int, bytes]:
        for attempt in range(2):
            headers = {"Authorization": f"Bearer {self._token(renew=attempt > 0)}", "Accept": "application/json"}
            if body is not None:
                headers["Content-Type"] = "application/json"
            try:
                reply = call(f"{self._base()}{path}", method, headers, body, what="Gmail", limit=limit, timeout=TIMEOUT)
            except TooLong as e:
                raise Unreadable(str(e)) from None
            except OwnError:
                raise MailError("Gmail couldn't be reached from Sepia's server, or stayed busy") from None
            # An access token that ran out is renewed once, when there's a refresh token to renew it with.
            if reply.status == 401 and self.oauth is not None and attempt == 0:
                continue
            return reply.status, reply.body if 200 <= reply.status < 300 else b""
        return 401, b""

    def check(self) -> dict:
        status, raw = self._http("GET", "/gmail/v1/users/me/profile")
        if status in (401, 403):
            raise MailError("Gmail refused the login. Check the token and scopes")
        if status != 200:
            raise MailError(f"Gmail answered {status} while checking the mailbox")
        try:
            profile = json.loads(raw)
        except ValueError:
            raise MailError("Gmail's profile response couldn't be read") from None
        return {"ok": True, "read_only": False, "address": profile.get("emailAddress") or self.sender}

    def inbox(self, since: str | None = None, after: str | None = None) -> dict:
        status, raw = self._http("GET", "/gmail/v1/users/me/profile")
        if status in (401, 403):
            raise MailError("Gmail refused the login while reading the mailbox")
        if status != 200:
            raise MailError(f"Gmail answered {status} while reading the mailbox")
        profile = json.loads(raw)
        current_history = str(profile.get("historyId") or "")

        ids: list[str] = []
        used_history = expired = False
        if since and since.startswith("gmail:h:"):
            start_h = since[len("gmail:h:"):].strip()
            if start_h.isdigit():
                # Every page of what was added since, so no message is skipped between two reads.
                page_token = None
                found_at: dict[str, str] = {}
                while True:
                    asked = {"startHistoryId": start_h, "historyTypes": "messageAdded", **({"pageToken": page_token} if page_token else {})}
                    h_status, h_raw = self._http("GET", f"/gmail/v1/users/me/history?{urllib.parse.urlencode(asked)}")
                    if h_status == 404:
                        # Gmail has let this history go: the inbox is read again from the day before.
                        ids, expired = [], True
                        break
                    if h_status != 200:
                        raise MailError(f"Gmail answered {h_status} while checking new messages")
                    used_history = True
                    hist = json.loads(h_raw)
                    for rec in hist.get("history") or []:
                        for added in rec.get("messagesAdded") or []:
                            mid = (added.get("message") or {}).get("id")
                            if mid and mid not in ids:
                                ids.append(str(mid))
                                found_at[str(mid)] = str(rec.get("id") or "")
                    if hist.get("historyId"):
                        current_history = str(hist["historyId"])
                    page_token = hist.get("nextPageToken")
                    if not page_token:
                        break
                if expired:
                    used_history = False
                elif len(ids) > MOST_READ and found_at.get(ids[MOST_READ - 1], "").isdigit():
                    # More than one read takes: the next starts from the history of the last message this one reads.
                    current_history = found_at[ids[MOST_READ - 1]]
            else:
                expired = True

        if not used_history:
            day = after or (date.today() - timedelta(days=7)).isoformat()
            q = f"after:{day.replace('-', '/')}"
            qs = urllib.parse.urlencode({"maxResults": str(MOST_READ), "q": q})
            l_status, l_raw = self._http("GET", f"/gmail/v1/users/me/messages?{qs}")
            if l_status in (401, 403):
                raise MailError("Gmail refused the login while listing messages")
            if l_status != 200:
                raise MailError(f"Gmail answered {l_status} while listing messages")
            listed = json.loads(l_raw)
            ids = [str(m["id"]) for m in (listed.get("messages") or []) if isinstance(m, dict) and m.get("id")]

        messages = []
        for mid in ids[:MOST_READ]:
            msg = self.one(mid, lambda: self._message(mid))
            if msg is not None:
                messages.append({"thread": None, "own": False, **msg, "key": f"gmail-{mid}"})

        messages.sort(key=lambda m: (str(m.get("at") or ""), str(m.get("key") or "")))
        cursor = f"gmail:h:{current_history}" if current_history else (since or "")
        return {"cursor": cursor, "more": len(ids) > MOST_READ, "messages": messages, "expired": expired}

    def _message(self, mid: str) -> dict | None:
        """One message, or None if it's gone."""
        # It comes as base64, a third longer than the message.
        status, raw = self._http("GET", f"/gmail/v1/users/me/messages/{urllib.parse.quote(mid, safe='')}?format=raw", limit=LONGEST_MESSAGE * 3 // 2)
        if status == 404:
            return None
        if status != 200:
            raise MailError(f"Gmail answered {status} while reading a message")
        payload = json.loads(raw)
        b64 = payload.get("raw") or ""
        msg = self.reply(base64.urlsafe_b64decode(b64 + "=" * (-len(b64) % 4)))
        msg["thread"] = thread_id(payload.get("threadId"))
        msg["own"] = "SENT" in set(payload.get("labelIds") or []) and (msg.get("from") or "").lower() == self.sender.lower()
        return msg

    def write(self, operation: str, params: dict, key: str) -> dict:
        try:
            message = self.compose(operation, params, key)
            _, bcc = self.copies(operation, params)
        except MailError as e:
            return {"outcome": "rejected", "message": str(e)}
        # Gmail takes BCC as a Bcc header in what it's given, sends to those addresses, and takes the header out of the
        # message everyone gets.
        if bcc:
            message["Bcc"] = ", ".join(bcc)
        raw_b64 =base64.urlsafe_b64encode(message.as_bytes()).decode("ascii").rstrip("=")
        body: dict = {"raw": raw_b64}
        if params.get("thread"):
            body["threadId"] = str(params["thread"])
        try:
            status, resp_raw = self._http("POST", "/gmail/v1/users/me/messages/send", body=json.dumps(body).encode("utf-8"))
        except MailError as e:
            return {"outcome": "unsure", "message": str(e)}
        if status in (400, 401, 403):
            return {"outcome": "rejected", "message": f"Gmail refused to send the message ({status}), so nothing was sent"}
        if status not in (200, 201):
            return {"outcome": "unsure", "message": f"Gmail answered {status} while sending, so the message may or may not have gone"}
        try:
            sent = json.loads(resp_raw)
        except ValueError:
            sent = {}
        return {"outcome": "done", "result": {"message_id": str(message["Message-ID"]), "thread": sent.get("threadId")}}
