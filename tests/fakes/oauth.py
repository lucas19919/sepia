"""What the fakes of systems that sign in with OAuth share: a token endpoint that trades a refresh
token for an access token, and can rotate the refresh token each time as Microsoft does, refusing the old one from then
on; and a way to make the system busy, answering 429 or 5xx a number of times, so a connector's backoff is seen.

A fake loads it from beside itself, since tests load fakes from their files rather than as a package, and keeps one
`Desk(client, refresh, access)`.
"""

from __future__ import annotations

import itertools
import threading
from urllib.parse import parse_qs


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

    def exchange(self, body: bytes) -> tuple[int, dict]:
        """Answers a refresh-token grant, as a token endpoint does."""
        form = {k: v[0] for k, v in parse_qs(body.decode("utf-8")).items()}
        with self.lock:
            self.exchanges += 1
            if (form.get("client_id"), form.get("client_secret")) != self.client:
                return 401, {"error": "invalid_client"}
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

