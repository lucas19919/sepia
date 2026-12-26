"""What the fakes of systems that sign in with OAuth share: a consent page that sends the browser back with a code, as
Google's and Microsoft's do, once a person clicks Allow in a browser and at once for a program; a token endpoint that trades that code, or a refresh token, for an access
token, and can rotate the refresh token each time as Microsoft does, refusing the old one from then
on; and a way to make the system busy, answering 429 or 5xx a number of times, so a connector's backoff is seen.

A fake loads it from beside itself, since tests load fakes from their files rather than as a package, and keeps one
`Desk(client, refresh, access)`.
"""

from __future__ import annotations

import base64
import hashlib
import html
import itertools
import threading
from urllib.parse import parse_qs, urlencode


class Desk:
    def __init__(self, client: tuple[str, str], refresh: str, access: str):
        self.lock = threading.Lock()
        self.client, self.first_refresh, self.static = client, refresh, access
        self.reset()

    def reset(self):
        with self.lock:
            self.refresh = self.first_refresh
            self.rotate = False
            self.issued: set[str] = {self.static}
            self.exchanges = 0
            # Every refresh token this desk has ever accepted, so a test can look for them where they mustn't be.
            self.every_refresh = [self.first_refresh]
            self.busy = {"left": 0, "status": 429, "retry_after": None}
            self.turned_away = 0
            self.numbers = itertools.count(1)
            # Codes given and not traded yet: the address and challenge each came with, and what it's good for.
            self.codes: dict[str, tuple[str, str, str, bool]] = {}
            # What somebody let the app have, once they've signed in, and what they untick next time.
            self.agreed: set[str] | None = None
            self.unticked: set[str] = set()
            self.refuse = False

    def authorised(self, header: str | None) -> bool:
        with self.lock:
            return bool(header) and header.startswith("Bearer ") and header[len("Bearer "):] in self.issued

    def expire_access(self):
        """Every access token stops working, as when an hour has passed, but the static one a login may name."""
        with self.lock:
            self.issued = {self.static}

    def busy_for(self, times: int, status: int = 429, retry_after: str | None = None):
        with self.lock:
            self.busy = {"left": times, "status": status, "retry_after": retry_after}

    def turn_away(self) -> tuple[int, str | None] | None:
        """Whether this request is turned away as busy, with its status and Retry-After."""
        with self.lock:
            if self.busy["left"] <= 0:
                return None
            self.busy["left"] -= 1
            self.turned_away += 1
            return self.busy["status"], self.busy["retry_after"]

    def consent(self, query: str) -> tuple[int, str]:
        """The consent page: 302 and where it sends the browser back to, or 400 and what's wrong with what was asked. A
        login that lasts is only given when it's asked for, in Google's way or Microsoft's."""
        asked = {k: v[0] for k, v in parse_qs(query).items()}
        if asked.get("client_id") != self.client[0] or asked.get("response_type") != "code" or asked.get("code_challenge_method") != "S256":
            return 400, "invalid_request"
        with self.lock:
            if self.refuse:
                return 302, f"{asked['redirect_uri']}?{urlencode({'error': 'access_denied', 'error_description': 'they said <no>', 'state': asked['state']})}"
            scopes = asked.get("scope", "").split()
            given = [s for s in scopes if s not in self.unticked]
            lasts = "offline_access" in scopes or (asked.get("access_type") == "offline" and "consent" in asked.get("prompt", ""))
            code = f"desk-code-{next(self.numbers)}-secret"
            self.codes[code] = (asked["redirect_uri"], asked["code_challenge"], " ".join(given), lasts)
        return 302, f"{asked['redirect_uri']}?{urlencode({'code': code, 'state': asked['state']})}"

    def answer_consent(self, handler, query: str):
        """Answers a request for the consent page. A browser gets a page to click Allow on, since coming back from another
        site's page is what decides which cookies a browser sends. A program is sent straight back."""
        status, answer = self.consent(query)
        page = b""
        if status == 302 and "text/html" in (handler.headers.get("Accept") or ""):
            status, page = 200, f'<!doctype html><title>Stand-in</title><a href="{html.escape(answer)}">Allow</a>'.encode()
        handler.send_response(status)
        if status == 302:
            handler.send_header("Location", answer)
        handler.send_header("Content-Type", "text/html; charset=utf-8")
        handler.send_header("Content-Length", str(len(page)))
        handler.end_headers()
        handler.wfile.write(page)

    def _trade(self, form: dict) -> tuple[int, dict]:
        """A code for tokens, once, at the address it was given for and with the verifier its challenge was made from."""
        redirect, challenge, given, lasts = self.codes.pop(form.get("code"), (None, None, "", False))
        made = base64.urlsafe_b64encode(hashlib.sha256(form.get("code_verifier", "").encode()).digest()).decode().rstrip("=")
        if redirect is None or redirect != form.get("redirect_uri") or challenge != made:
            return 400, {"error": "invalid_grant", "error_description": "The code is wrong or was used."}
        access = f"access-{next(self.numbers)}"
        self.issued.add(access)
        self.agreed = set(given.split())
        answer = {"access_token": access, "token_type": "Bearer", "expires_in": 3600, "scope": " ".join(s for s in given.split() if s != "offline_access")}
        if lasts:
            answer["refresh_token"] = self.refresh
        return 200, answer

    def exchange(self, body: bytes) -> tuple[int, dict]:
        """Answers a code or a refresh-token grant, as a token endpoint does."""
        form = {k: v[0] for k, v in parse_qs(body.decode("utf-8")).items()}
        with self.lock:
            self.exchanges += 1
            if (form.get("client_id"), form.get("client_secret")) != self.client:
                return 401, {"error": "invalid_client"}
            if form.get("grant_type") == "authorization_code":
                return self._trade(form)
            # Renewing asks for no more than was agreed to.
            if self.agreed is not None and form.get("scope") and not set(form["scope"].split()) <= self.agreed:
                return 400, {"error": "invalid_scope"}
            if form.get("grant_type") != "refresh_token" or form.get("refresh_token") != self.refresh:
                return 400, {"error": "invalid_grant", "error_description": "The refresh token is invalid or expired."}
            number = next(self.numbers)
            access = f"access-{number}"
            self.issued.add(access)
            answer = {"access_token": access, "token_type": "Bearer", "expires_in": 3600}
            if self.rotate:
                self.refresh = f"rotated-refresh-{number}-secret"
                self.every_refresh.append(self.refresh)
                answer["refresh_token"] = self.refresh
            return 200, answer

