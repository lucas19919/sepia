"""An outside service an action calls: a deploy, a preview's upload or promotion, a CI workflow, or
anything else that takes an HTTP request. It only ever writes, and only through the outbox, once a person has approved
the action, with the action's idempotency key in `Idempotency-Key` so a retry can't do it twice.

The login is the service's address, pinned to its one host, and a token, sealed in Build's Connect or set as
SEPIA_SOURCE_<SYSTEM>_DSN:

    https://hooks.example.com/base?auth=bearer&token=...     # sent as Authorization: Bearer ...
    https://hooks.example.com/base?auth=hmac&token=...       # signs each request, and the token itself never leaves

With `hmac`, each request carries `X-Sepia-Timestamp` and `X-Sepia-Signature: sha256=HEX`, an HMAC-SHA256 of
`TIMESTAMP.BODY` under the token, so the service can check it came from Sepia and wasn't changed or replayed late.

What each operation sends is in the system's profile, `connectors/<system>.yaml`, under `webhook`:

    connector: webhook
    type: webhook
    security: { level: internal }
    operations:
      promote:
        params: { preview_id: { type: string }, rights_confirmed: { type: boolean } }
        returns: { url: { type: string } }
        idempotent: true
        webhook: { method: POST, path: /previews/{preview_id}/promote }

A name in braces in the path comes from the parameters, and the rest go as a JSON body. What comes back is only what
`returns` declares.

Where a request may go, so the token can't be sent anywhere else and a request can't reach inside the firm:

- Only to the login's host, over https. A path can't name another host: it's joined to the login's address, and one
  holding `//`, `..`, `@`, `\\`, `?` or `#` is refused.
- No redirect is followed. A service that answers with one has its answer treated as a no.
- The host is looked up once a request, and every address it gives has to be a public one: never this machine, a
  private network, a link-local address where clouds keep their metadata service, or an unspecified, multicast or
  reserved one. The request then goes to the address that was checked, so a name that answers differently a second time
  (DNS rebinding) can't move it. This machine and private networks are allowed only with
  SEPIA_ALLOW_LOCAL_SERVICES=1, as for every other service, and plain http only to this machine then.

Nothing it says quotes the token, the address's query, or what the service answered beyond its status.
"""

import hashlib
import hmac
import http.client
import ipaddress
import json
import os
import re
import socket
import ssl
import time
import urllib.parse
from pathlib import Path

from .base import Connector, Entity, OwnError, path_part

ALLOW_LOCAL = "SEPIA_ALLOW_LOCAL_SERVICES"
METADATA_NAMES = ("metadata.google.internal", "metadata", "instance-data", "instance-data.ec2.internal", "metadata.tencentyun.com")
# Alibaba Cloud's metadata service, in the shared range, and AWS's over IPv6.
METADATA_ADDRESSES = ("100.100.100.200", "fd00:ec2::254")
CGNAT = ipaddress.ip_network("100.64.0.0/10")
WRITES = ("POST", "PUT", "PATCH", "DELETE")
TIMEOUT = 30
ATTEMPTS = 3
LONGEST_TOKEN = 4096


class WebhookError(OwnError):
    """What went wrong, in the connector's own words: never the token, the address's query, or the service's reply."""


def _local_allowed() -> bool:
    return os.environ.get(ALLOW_LOCAL, "").strip() == "1"


def kind_of(address: str) -> str:
    """`public`, `local` (this machine or a private network, allowed only when the operator says so) or `never` (a
    link-local, metadata, unspecified, multicast or reserved address)."""
    ip = ipaddress.ip_address(address.split("%", 1)[0])
    if ip.version == 6 and ip.ipv4_mapped:
        ip = ip.ipv4_mapped
    # Python counts IPv6's loopback among the reserved addresses, so it's looked at first.
    if ip.is_loopback:
        return "local"
    if str(ip) in METADATA_ADDRESSES or ip.is_link_local or ip.is_unspecified or ip.is_multicast or ip.is_reserved:
        return "never"
    if ip.is_private or (ip.version == 4 and ip in CGNAT) or not ip.is_global:
        return "local"
    return "public"


def resolve(host: str, port: int) -> list[str]:
    """Every address a host has now. Kept apart so a test can stand in for the name server."""
    return sorted({info[4][0] for info in socket.getaddrinfo(host, port, type=socket.SOCK_STREAM)})


def pinned_address(host: str, port: int, https: bool) -> str:
    """The one address a request goes to: the host's, looked up now, once every address it has passed. Says what's
    wrong without naming the host."""
    try:
        found = resolve(host.strip("[]"), port)
    except OSError:
        raise WebhookError("the service's host couldn't be looked up") from None
    if not found:
        raise WebhookError("the service's host has no address")
    kinds = {kind_of(a) for a in found}
    if "never" in kinds:
        raise WebhookError("the service's host points at an address no service may have, such as a cloud's metadata service")
    if "local" in kinds and not _local_allowed():
        raise WebhookError(f"the service's host points at this machine or a private network, which needs {ALLOW_LOCAL}=1 where Sepia runs")
    if not https and not all(ipaddress.ip_address(a.split("%", 1)[0]).is_loopback for a in found):
        raise WebhookError("the address has to use https, unless the service is on this machine")
    return found[0]


class _PinnedHttps(http.client.HTTPSConnection):
    """https to the address that was checked, with the certificate checked against the host's own name."""

    def __init__(self, host: str, port: int, address: str):
        super().__init__(host, port, timeout=TIMEOUT, context=ssl.create_default_context())
        self.address = address

    def connect(self):
        sock = socket.create_connection((self.address, self.port), self.timeout)
        self.sock = self._context.wrap_socket(sock, server_hostname=self.host)


class _PinnedHttp(http.client.HTTPConnection):
    def __init__(self, host: str, port: int, address: str):
        super().__init__(host, port, timeout=TIMEOUT)
        self.address = address

    def connect(self):
        self.sock = socket.create_connection((self.address, self.port), self.timeout)


def _plain_path(path: str) -> bool:
    return path.startswith("/") and not any(bad in path for bad in ("//", "\\", "@", "?", "#", "%2e", "%2E", "%2f", "%2F")) and ".." not in path.split("/") and "." not in path.split("/") and not any(c.isspace() or ord(c) < 32 for c in path)


class Webhook(Connector):
    def __init__(self, dsn: str, profile: dict | None = None):
        parts = urllib.parse.urlsplit(dsn.strip())
        if parts.scheme not in ("https", "http"):
            raise WebhookError("the login has to be the service's https address, with ?auth=bearer&token=... or ?auth=hmac&token=...")
        if parts.username or parts.password or "@" in parts.netloc:
            raise WebhookError("the login's address can't hold a name or password: give the token after ?token=")
        host = (parts.hostname or "").lower()
        if not host or not re.fullmatch(r"[a-z0-9.\-_]+|\[[0-9a-f:]+\]", host if ":" not in host else f"[{host}]"):
            raise WebhookError("the login's address has no host that can be read")
        if host.rstrip(".") in METADATA_NAMES:
            raise WebhookError("the service's host is a cloud's metadata service, which no service may be")
        try:
            port = parts.port
        except ValueError:
            raise WebhookError("the login's address has a port that isn't a number") from None
        base = parts.path.rstrip("/")
        if base and not _plain_path(base):
            raise WebhookError("the login's address has a path Sepia can't use: give it without //, .. or encoded slashes")
        query = urllib.parse.parse_qs(parts.query)
        self.auth = (query.get("auth") or ["bearer"])[0].strip().lower()
        if self.auth not in ("bearer", "hmac"):
            raise WebhookError("the login's auth has to be bearer or hmac")
        self.token = (query.get("token") or [""])[0]
        if not self.token or len(self.token) > LONGEST_TOKEN or any(c.isspace() or ord(c) < 33 or ord(c) > 126 for c in self.token):
            raise WebhookError("the login needs a token of printable characters, with no spaces, after ?token=")
        self.https = parts.scheme == "https"
        if not self.https and not (host in ("localhost", "127.0.0.1", "::1") and _local_allowed()):
            raise WebhookError("the address has to use https, unless the service is on this machine")
        self.host = host
        self.port = port or (443 if self.https else 80)
        self.base = base
        self.operations = {name: (op or {}) for name, op in ((profile or {}).get("operations") or {}).items()}

    # A webhook is only called, never read.

    def check(self) -> dict:
        """Whether the address may be reached: its host is looked up and checked, and nothing is sent."""
        pinned_address(self.host, self.port, self.https)
        return {"ok": True, "read_only": False, "writes": sorted(name for name, op in self.operations.items() if op.get("webhook"))}

    def discover(self) -> list[Entity]:
        return []

    def read(self, schema: str, name: str, out: Path) -> int:
        raise LookupError("a webhook has nothing to read")

    def _request(self, operation: str, params: dict) -> tuple[str, str, bytes] | dict:
        """The method, path and body one operation sends, or a refusal."""
        op = self.operations.get(operation)
        declared = (op or {}).get("webhook")
        if not isinstance(declared, dict):
            return {"outcome": "rejected", "message": f"the profile doesn't say where {operation} goes, so it wasn't sent"}
        method = str(declared.get("method", "POST")).upper()
        if method not in WRITES:
            return {"outcome": "rejected", "message": f"{operation} would be sent as {method}, which isn't a write"}
        path = str(declared.get("path", "/"))
        if not _plain_path(path if path != "/" else "/x"):
            return {"outcome": "rejected", "message": f"{operation}'s path in the profile isn't a plain path on the service, so it wasn't sent"}
        values = dict(params)
        for name in re.findall(r"{(\w+)}", path):
            if values.get(name) in (None, ""):
                return {"outcome": "rejected", "message": f"{operation} needs {name}"}
            part = path_part(values.pop(name))
            if part is None:
                return {"outcome": "rejected", "message": f"{operation}'s {name} can't be . or .., so it wasn't sent"}
            path = path.replace(f"{{{name}}}", part)
        body = json.dumps(values, separators=(",", ":"), sort_keys=True, default=str).encode()
        return method, f"{self.base}{path}", body

    def _headers(self, body: bytes, key: str) -> dict:
        headers = {"Content-Type": "application/json", "Idempotency-Key": key, "User-Agent": "Sepia"}
        if self.auth == "bearer":
            headers["Authorization"] = f"Bearer {self.token}"
        else:
            stamp = str(int(time.time()))
            signature = hmac.new(self.token.encode(), stamp.encode() + b"." + body, hashlib.sha256).hexdigest()
            headers["X-Sepia-Timestamp"] = stamp
            headers["X-Sepia-Signature"] = f"sha256={signature}"
        return headers

    def _returns(self, operation: str, body: bytes) -> dict:
        """Only what the profile says the operation returns, so nothing else the service said reaches the record."""
        declared = (self.operations.get(operation) or {}).get("returns") or {}
        try:
            said = json.loads(body or b"{}")
        except ValueError:
            return {}
        if not isinstance(said, dict):
            return {}
        return {name: said[name] for name in declared if name in said and not isinstance(said[name], (dict, list))}

    def write(self, operation: str, params: dict, key: str) -> dict:
        built = self._request(operation, params)
        if isinstance(built, dict):
            return built
        method, path, body = built
        if not key or len(key) > 255 or any(c.isspace() for c in key):
            return {"outcome": "rejected", "message": "the call had no idempotency key Sepia could send, so it wasn't sent"}
        try:
            address = pinned_address(self.host, self.port, self.https)
        except WebhookError as e:
            return {"outcome": "rejected", "message": f"it wasn't sent: {e}"}
        last = ""
        for attempt in range(ATTEMPTS):
            connection = (_PinnedHttps if self.https else _PinnedHttp)(self.host, self.port, address)
            try:
                connection.request(method, path, body=body, headers=self._headers(body, key))
                response = connection.getresponse()
                status, reason, answer, wait = response.status, response.reason, response.read(), response.getheader("Retry-After")
            except (OSError, http.client.HTTPException) as e:
                # It may have arrived before the connection went.
                return {"outcome": "unsure", "message": f"the connection to the service failed part way: {type(e).__name__}"}
            finally:
                connection.close()
            last = f"{status} {reason}"
            if 200 <= status < 300:
                return {"outcome": "done", "result": self._returns(operation, answer)}
            if status == 303:
                return {"outcome": "unsure", "message": "the service took it and pointed elsewhere for the result, which Sepia doesn't follow"}
            if 300 <= status < 400:
                return {"outcome": "rejected", "message": f"the service answered {last}, a redirect, which Sepia doesn't follow, so nothing more was sent"}
            if status == 429 and attempt + 1 < ATTEMPTS:
                try:
                    time.sleep(min(float(wait or 2 ** attempt), 30))
                except ValueError:
                    time.sleep(2 ** attempt)
                continue
            if status in (408, 409, 425) or status >= 500:
                return {"outcome": "unsure", "message": f"the service answered {last}"}
            return {"outcome": "rejected", "message": f"the service answered {last}"}
        return {"outcome": "rejected", "message": f"it kept saying it's busy, so nothing was done: {last}"}
