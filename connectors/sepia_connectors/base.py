"""The contract every connector follows, and what those that call a web API share: backoff, OAuth refresh, cursors, and
where a source's connector may reach. The engine's registry, `crates/core/src/connectors.rs`, says which of `VERBS`
each connector speaks."""

import contextlib
import email.utils
import ipaddress
import json
import os
import random
import re
import socket
import ssl
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from abc import ABC, abstractmethod
from dataclasses import asdict, dataclass, field
from datetime import datetime, timezone
from pathlib import Path


class OwnError(Exception):
    """An error whose words are a connector's own, so it holds no login and nothing a library quoted from one."""


def path_part(value) -> str | None:
    """A value for one part of a write's path, quoted so it stays one part. `None` for `.` or `..`, which would move
    the call to another endpoint on the same host, with the login."""
    text = str(value)
    return None if text in (".", "..") else urllib.parse.quote(text, safe="")


def failure(error: Exception) -> str:
    """What a failed read of one entity can say. A connector's own error says what went wrong in its own words. A
    library's error can quote the source's host and user, such as a refused Postgres connection does, so only its
    kind is kept."""
    return f"{type(error).__name__}: {error}" if isinstance(error, OwnError) else type(error).__name__


@dataclass
class Column:
    name: str
    type: str
    nullable: bool


@dataclass
class Entity:
    """A table, or a connector's equivalent."""

    schema: str
    name: str
    columns: list[Column]
    keys: list[str]
    # Declared links to other entities, each with `columns`, `to` and `to_columns`. Many sources declare none.
    foreign_keys: list[dict] = field(default_factory=list)


# Times are written as plain UTC, because the worker's DuckDB can't convert a time with a zone, and the
# language counts a timestamp as its UTC date anyway. This is that type's name, as pyarrow writes it.
TIME_NAME = "timestamp[us]"


def arrow_type(name: str):
    """A column's type by its name, as pyarrow writes it, such as `string` or `timestamp[us]`. pyarrow is imported the
    first time one is needed, since it takes about a second and a write never needs it."""
    import pyarrow as pa

    return {"string": pa.string(), "int64": pa.int64(), "double": pa.float64(), "bool": pa.bool_(), "date32[day]": pa.date32(), TIME_NAME: pa.timestamp("us")}[name]


def __getattr__(name: str):
    """`TIME`, the type itself, for the connectors that read with pyarrow anyway."""
    if name == "TIME":
        return arrow_type(TIME_NAME)
    raise AttributeError(f"module {__name__!r} has no attribute {name!r}")


def file_name(schema: str, name: str) -> str:
    """A table's file, named so that `/`, `..` or anything else in a table's name can't reach outside its folder.
    The worker names files the same way."""

    def safe(part: str) -> str:
        return "".join(c if c.isascii() and (c.isalnum() or c in "_-") else "".join(f"%{b:02X}" for b in c.encode()) for c in part)

    return f"{safe(schema)}.{safe(name)}.parquet"


class CursorExpired(OwnError):
    """The system no longer knows a cursor, such as a Stripe event older than thirty days, a Gmail history id it has let
    go, or a Microsoft 365 delta link that's gone stale. The read starts again from nothing and reads the table whole."""


@dataclass
class Changes:
    """What one read by what changed found: how many rows it wrote, where the next read starts, whether it read every
    row (no cursor was given, or it had expired), and whether that was because the cursor had expired."""

    rows: int
    cursor: str | None
    whole: bool
    expired: bool = False


# The verbs every connector speaks, in the registry's order.
VERBS = ("discover", "read_changes", "stream", "watch", "write", "probe", "provision")

# A probe's steps, in the order a connector takes them, each with what to fix when it's the one that failed. None of
# them quotes the login, the system's address or anything it said.
STEPS = ("reach", "tls", "sign_in", "read", "write")
FIXES = {
    "reach": "Check the system is up and that Sepia's server can reach its address. In production, a private address needs its host and port pinned for this source.",
    "tls": "Check the system offers a certificate a trusted authority signed for its address's name, and that the address uses that name.",
    "sign_in": "Check the login: its user and password, key or token, and that it may sign in from Sepia's server.",
    "read": "Check the login may read what Sepia lists, such as the system's tables, files or messages.",
    "write": "Check the login may write, if Sepia's actions are to change the system.",
}


def step_of(error: BaseException) -> str:
    """Which of a probe's steps an error stopped it at, from its kind and, for our own errors, our own words. Anything
    else is counted a failed read, since the system answered."""
    seen = set()
    while error is not None and id(error) not in seen:
        seen.add(id(error))
        if isinstance(error, (ssl.SSLError, ssl.CertificateError)):
            return "tls"
        if isinstance(error, (socket.gaierror, ConnectionError, TimeoutError, socket.timeout, Unreachable)):
            return "reach"
        name = type(error).__name__.lower()
        if "auth" in name or "permission" in name or "access" in name:
            return "sign_in"
        if isinstance(error, OwnError):
            text = str(error).lower()
            if any(w in text for w in ("certificate", "tls", "host key")):
                return "tls"
            if any(w in text for w in ("pins exactly", "metadata service", "this machine", "has to use https", "couldn't be reached", "can't be reached", "didn't answer", "no host")):
                return "reach"
            if any(w in text for w in ("refused the login", "refused the token", "refused the key", "sign in", "signed in", "password", "unauthor", "forbidden", " 401", " 403")):
                return "sign_in"
        error = error.__cause__ or error.__context__
    return "read"


@dataclass(frozen=True)
class Policy:
    """Standard runtime contract for a connector: pacing, retry limits, and whether it supports incremental watermarks."""

    rate_per_second: int | None = None
    burst: int = 5
    max_attempts: int = 5
    first_wait: float = 1.0
    longest_wait: float = 60.0
    incremental: bool = True


class RateLimiter:
    """Thread-safe token bucket limiter for outbound API calls. Sleeps through `base.sleep` so tests stay fast."""

    def __init__(self, rate_per_second: float, burst: int = 5):
        self.rate = max(float(rate_per_second), 0.1)
        self.capacity = max(float(burst), 1.0)
        self._tokens = self.capacity
        self._at = time.monotonic()
        self._lock = threading.Lock()

    def acquire(self) -> float:
        wait = 0.0
        with self._lock:
            now = time.monotonic()
            elapsed = max(0.0, now - self._at)
            self._tokens = min(self.capacity, self._tokens + elapsed * self.rate)
            self._at = now
            # Below nothing, each call waits behind those already waiting.
            self._tokens -= 1.0
            wait = max(0.0, -self._tokens / self.rate)
        if wait > 0:
            sleep(wait)
        return wait


# Each connector's pace in this process, by its class and rate.
_PACES: dict[tuple[type, float], RateLimiter] = {}


class Connector(ABC):
    # Where a read stops, when it's only taking a sample.
    limit: int | None = None
    # Default contract policy; subclasses override with their service's pacing and retry bounds.
    policy: Policy = Policy()

    @classmethod
    def verbs(cls) -> list[str]:
        """The verbs this connector speaks: `discover`, `read_changes` and `probe` always, and the others it does
        itself rather than refusing as `Connector` does."""
        spoken = {"discover", "read_changes", "probe"}
        for verb in ("stream", "watch", "write", "provision"):
            if getattr(cls, verb) is not getattr(Connector, verb):
                spoken.add(verb)
        return [v for v in VERBS if v in spoken]

    @classmethod
    def contract(cls) -> dict:
        """The connector's declared runtime contract, checked against `crates/core/src/connectors.rs`."""
        p = cls.policy
        return {
            "verbs": cls.verbs(),
            "incremental": p.incremental,
            "rate_per_second": p.rate_per_second,
            "max_attempts": p.max_attempts,
        }

    def limiter(self) -> RateLimiter | None:
        """Paces calls to `policy.rate_per_second`, or `SEPIA_CONNECTOR_RPS` if set. A process reads one source and makes
        a connector for each operation, so the pace is kept by class and carries over from one to the next."""
        env_rps = os.environ.get("SEPIA_CONNECTOR_RPS", "").strip()
        rps = float(env_rps) if env_rps and env_rps.replace(".", "", 1).isdigit() and float(env_rps) > 0 else self.policy.rate_per_second
        if rps is None:
            return None
        return _PACES.setdefault((type(self), rps), RateLimiter(rps, self.policy.burst))

    # How many rows the tables read only here and there hold, about, by schema and name.
    about: dict[tuple[str, str], int]

    @abstractmethod
    def check(self) -> dict:
        """Can we connect, and with what permissions? `probe` asks this and says which step failed."""

    def probe(self, say=None) -> dict:
        """Whether the system can be reached, over TLS, signed in to, read and written, each as a step, and when one
        fails, which, with a plain fix. `say` gives what the error may say, which is our own words only unless the
        caller takes the login out of a library's; the fix never quotes anything."""
        try:
            found = self.check()
        except Exception as e:
            step = step_of(e)
            steps = [{"step": s, "ok": True} for s in STEPS[: STEPS.index(step)]] + [{"step": step, "ok": False, "fix": FIXES[step]}]
            return {"ok": False, "error": (say or failure)(e), "step": step, "fix": FIXES[step], "steps": steps}
        read_only = found.get("read_only") if isinstance(found, dict) else None
        steps = [{"step": s, "ok": True} for s in STEPS[:4]]
        # Whether the login may write is only known once an action writes, unless the system says.
        steps.append({"step": "write", "ok": None if read_only is None else not read_only, **({"fix": FIXES["write"]} if read_only else {})})
        return {**(found if isinstance(found, dict) else {"ok": True}), "steps": steps}

    @abstractmethod
    def discover(self) -> list[Entity]:
        """What entities, fields and keys exist?"""

    @abstractmethod
    def read(self, schema: str, name: str, out: Path) -> int:
        """Writes one entity to a Parquet file, and returns how many rows it held."""

    def read_entity(self, entity: Entity, out: Path) -> int:
        """Reads an entity that's already been found, so a connector can skip finding it again."""
        return self.read(entity.schema, entity.name, out)

    def changes(self, schema: str, name: str, out: Path, track: str, cursor: str | None) -> tuple[int, str | None]:
        """Writes the rows that changed since `cursor` to a Parquet file, or every row without one, and gives how many
        and the next cursor. `track` is the column the binding reads changes by. When the system no longer knows the
        cursor it raises `CursorExpired`, and `read_changes` reads the entity whole."""
        if not hasattr(self, "track"):
            raise OwnError(f"this connector reads whole tables only, so {schema}.{name} can't be read by what changed. Remove `incremental` from its binding")
        self.track, self.since = track, cursor
        rows = self.read(schema, name, out)
        return rows, self.high_water

    def read_changes(self, schema: str, name: str, out: Path, track: str, cursor: str | None) -> Changes:
        """Reads by what changed since `cursor`, and when the cursor has expired, reads the entity whole instead, so
        the worker replaces the table rather than adding to it."""
        if cursor:
            try:
                rows, following = self.changes(schema, name, out, track, cursor)
                return Changes(rows, following or cursor, whole=False)
            except CursorExpired:
                rows, following = self.changes(schema, name, out, track, None)
                return Changes(rows, following, whole=True, expired=True)
        rows, following = self.changes(schema, name, out, track, None)
        return Changes(rows, following, whole=True)

    def share(self, entity: Entity, holds: int) -> float | None:
        """The percentage of a table to read for a sample from all over it, or none when it's small enough to read whole.
        That comes to about the limit. Nothing cuts it off there, because what's cut is the end of the table, where the
        newest rows are. `total` then says about how many rows the table holds."""
        if not hasattr(self, "about"):
            self.about = {}
        self.about.pop((entity.schema, entity.name), None)
        if self.limit is None or holds <= self.limit * 1.2:
            return None
        self.about[(entity.schema, entity.name)] = holds
        return 100.0 * self.limit / holds

    def total(self, entity: Entity, rows: int) -> int | None:
        """How many rows an entity holds, given how many a limited read got, if that can be known."""
        return rows if self.limit is None or rows < self.limit else None

    def holds(self, schema: str, name: str, column: str, values: list[str]) -> list[str] | None:
        """Which of these values a column holds, looked up in the whole table and not only in what a sample read, or
        none when the system can't say. `sample` reads part of a large table, so this is how a link into it is found."""
        return None

    def sample(self, out_dir: Path, limit: int, only: set[str] | None = None) -> list[dict]:
        """Writes up to `limit` rows of every entity, or of those `only` names as `schema.name`, to a file each, and
        says what it found. A table that holds more is read here and there rather than from its start, where a connector
        can. One entity that can't be read is reported and doesn't stop the rest."""
        self.limit = limit
        found = []
        for entity in self.discover():
            if only is not None and f"{entity.schema}.{entity.name}" not in only:
                continue
            still_going()
            item = asdict(entity)
            if entity.columns:
                out = out_dir / file_name(entity.schema, entity.name)
                try:
                    rows = self.read_entity(entity, out)
                    item.update(file=str(out), rows=rows, total=self.total(entity, rows))
                except Exception as e:
                    item["error"] = failure(e)
            else:
                item["error"] = "this connector doesn't list its columns, so it wasn't read"
            found.append(item)
        return found

    def write(self, operation: str, params: dict, key: str) -> dict:
        """Runs one declared operation, with `key` so a retry can't do it twice. The outcome is `done` with a `result`,
        or with a `message` `rejected` if nothing happened, and `unsure` if it may have."""
        return {"outcome": "rejected", "message": "this connector can't write yet"}

    def stream(self, path: str) -> tuple[bytes, dict]:
        """One item's bytes and what it is, such as a file someone opens through Sepia's guard."""
        raise OwnError("this connector has no items to open")

    def watch(self, since: str | None = None) -> dict:
        """What changed since `since`, for a system that tells Sepia itself rather than being asked."""
        raise OwnError("this connector can't watch yet: Sepia reads it on its schedule")

    def provision(self, params: dict) -> dict:
        """Sets the system up for Sepia, such as a managed store's bucket. Optional."""
        raise OwnError("this connector can't set its system up: set it up where it runs")


# Where a source's connector may reach. The same rule as `sepia_gateway::hosts::source_refused`.

ALLOW_LOCAL = "SEPIA_ALLOW_LOCAL_SERVICES"
PROD = "SEPIA_PROD"
# The `host:port` pinned for this connector's source, which the worker sets from `sepia.private_peers`.
PRIVATE_PEER = "SEPIA_PRIVATE_PEER"
METADATA_NAMES = ("metadata.google.internal", "metadata", "instance-data", "instance-data.ec2.internal", "metadata.tencentyun.com")


# The IPv6 ranges a network translates to IPv4 (NAT64), which hold the IPv4 address in their last 32 bits.
NAT64 = (ipaddress.ip_network("64:ff9b::/96"), ipaddress.ip_network("64:ff9b:1::/48"))


def canonical(ip):
    """The address a packet ends up at: an IPv4 address written inside an IPv6 one, as a mapped, NAT64 or 6to4 address
    is, is that IPv4 address."""
    if not isinstance(ip, ipaddress.IPv6Address):
        return ip
    if ip.ipv4_mapped or ip.sixtofour:
        return ip.ipv4_mapped or ip.sixtofour
    if any(ip in network for network in NAT64):
        return ipaddress.IPv4Address(int(ip) & 0xFFFFFFFF)
    return ip


def off_limits_ip(ip) -> bool:
    """A link-local address, where clouds keep the service that answers with the machine's own keys, or one no system
    has."""
    ip = canonical(ip)
    return ip.is_link_local or ip.is_unspecified or ip.is_multicast or str(ip) in ("255.255.255.255", "100.100.100.200", "fd00:ec2::254")


def private_ip(ip) -> bool:
    """On a private network a firm runs: RFC 1918, the shared range Tailscale uses, or IPv6's unique local addresses.
    Not this machine."""
    ip = canonical(ip)
    if ip.is_loopback:
        return False
    if isinstance(ip, ipaddress.IPv4Address):
        return ip.is_private or ip in ipaddress.ip_network("100.64.0.0/10")
    return ip in ipaddress.ip_network("fc00::/7")


def pinned() -> tuple[str, int] | None:
    """The private `host:port` pinned for this source, if the worker gave one."""
    text = os.environ.get(PRIVATE_PEER, "").strip()
    host, sep, port = text.rpartition(":")
    if not sep or not port.isdigit():
        return None
    return host.strip("[]").lower(), int(port)


def reach(host: str, port: int, what: str = "the system") -> list:
    """Refuses an address a source's connector mustn't reach, and gives the addresses it checked: never a cloud's
    metadata service, this machine only with SEPIA_ALLOW_LOCAL_SERVICES=1, and in production (SEPIA_PROD=1) a private
    address only at the host and port pinned for this source. What it says never names the host."""
    name = host.strip("[]").lower()
    if name.endswith("."):
        name = name[:-1]
    if name in METADATA_NAMES:
        raise OwnError(f"{what}'s address is a cloud's metadata service, which Sepia never reaches, pinned or not")
    try:
        found = [ipaddress.ip_address(name.split("%")[0])]
    except ValueError:
        try:
            found = [ipaddress.ip_address(str(info[4][0]).split("%")[0]) for info in socket.getaddrinfo(name, port, proto=socket.IPPROTO_TCP)]
        except (OSError, ValueError, UnicodeError):
            found = []
    if any(off_limits_ip(ip) for ip in found):
        raise OwnError(f"{what}'s address points at a cloud's metadata service, which Sepia never reaches, pinned or not")
    if name == "localhost" or any(canonical(ip).is_loopback for ip in found):
        if os.environ.get(ALLOW_LOCAL, "").strip() != "1":
            raise OwnError(f"{what} on this machine needs SEPIA_ALLOW_LOCAL_SERVICES=1 where Sepia runs")
        return found
    if os.environ.get(PROD, "").strip() == "1" and any(private_ip(ip) for ip in found) and pinned() != (name, int(port)):
        raise OwnError(f"{what}'s address is on a private network, and in production a source reaches one only once an admin pins exactly that host and port for it")
    return found


def own_address(address: str, ending: str, what: str) -> str:
    """A hosted system's address, such as `https://acme.atlassian.net`, which a login may go to: https, and a name ending
    in the system's own. Or one on this machine when local services are allowed. Any other is refused without being
    repeated."""
    refused = OwnError(f"the login's address isn't one of {what}'s own addresses, ending in {ending}, so nothing was sent to it")
    parts = urllib.parse.urlsplit(address.strip())
    host = (parts.hostname or "").lower()
    try:
        port = parts.port
    except ValueError:
        raise refused from None
    if "@" in parts.netloc:
        raise refused
    if host in ("localhost", "127.0.0.1") and parts.scheme in ("http", "https"):
        reach(host, port or 80, what)
        return f"{parts.scheme}://{host}" + (f":{port}" if port else "")
    labels = host.removesuffix(ending).split(".") if host.endswith(ending) else []
    if parts.scheme != "https" or port not in (None, 443) or not labels or not all(re.fullmatch(r"[a-z0-9]([a-z0-9-]*[a-z0-9])?", label) for label in labels):
        raise refused
    return f"https://{host}"


# Telling the worker an operation is still going. It ends a process it has heard nothing from for too long
# (`crates/worker/src/source.rs`), so what takes long says so between its parts.

# How often it's said, in seconds, at most.
SAY_EVERY = 5.0
# What passes a word on while `serve` answers, and when one last went. An operation that's a process of its own has
# nobody listening.
_TELL = None
_TOLD = 0.0


def telling(tell):
    """Sets what passes a word to the worker, from now on."""
    global _TELL, _TOLD
    _TELL, _TOLD = tell, time.monotonic()


def still_going():
    """Says the operation has got somewhere since the last time, such as another page or another part of a table."""
    global _TOLD
    if _TELL is not None and time.monotonic() - _TOLD >= SAY_EVERY:
        _TOLD = time.monotonic()
        _TELL({})


@contextlib.contextmanager
def reading(message: str):
    """Says which of a mailbox's messages is being read, and that it's done. When the read stops in between, the worker
    knows which message it stopped on, and can pass it over."""
    global _TOLD
    if _TELL is not None:
        _TOLD = time.monotonic()
        _TELL({"at": message})
    yield
    if _TELL is not None:
        _TELL({"at": None})


# Asking a web API: one way for every connector, with backoff.

# How many times a request is tried, and the longest it waits between tries.
ATTEMPTS = 5
LONGEST_WAIT = 60.0
# The first wait, doubled each time: 1, 2, 4 and 8 seconds, each with up to a quarter more at random, so several
# workers that were turned away together don't come back together.
FIRST_WAIT = 1.0
# The statuses that mean "not now": too many requests, and the server's own trouble.
BUSY = (429, 500, 502, 503, 504)


def sleep(seconds: float):
    """Waits. A test replaces this to see the waits without waiting."""
    time.sleep(seconds)


def backoff(attempt: int, retry_after: str | None = None, *, first_wait: float = FIRST_WAIT, longest_wait: float = LONGEST_WAIT) -> float:
    """How long to wait before try `attempt + 1`: what the service asked for in `Retry-After` (seconds or RFC 9110
    HTTP-date), or otherwise twice as long as the last time, never more than `longest_wait`."""
    asked = None
    if retry_after:
        text = retry_after.strip()
        try:
            asked = float(text)
        except ValueError:
            try:
                when = email.utils.parsedate_to_datetime(text)
                if when.tzinfo is None:
                    when = when.replace(tzinfo=timezone.utc)
                asked = max(0.0, (when - datetime.now(timezone.utc)).total_seconds())
            except (TypeError, ValueError, OverflowError):
                asked = None
    if asked is not None and asked >= 0:
        return min(asked, longest_wait)
    wait = first_wait * 2.0**attempt
    return min(wait + random.uniform(0, wait / 4), longest_wait)


class _NoRedirects(urllib.request.HTTPRedirectHandler):
    """A redirect isn't followed: it could carry a token to another host."""

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def web_opener(context=None) -> urllib.request.OpenerDirector:
    """Opens http and https addresses and nothing else: urllib's own opener also reads `file:`, `ftp:` and `data:` ones.
    It takes no proxy from the environment and follows no redirect, so a request only goes to the host its connector
    named."""
    opener = urllib.request.OpenerDirector()
    for handler in (urllib.request.UnknownHandler(), urllib.request.HTTPHandler(), urllib.request.HTTPSHandler(context=context),
                    urllib.request.HTTPDefaultErrorHandler(), _NoRedirects(), urllib.request.HTTPErrorProcessor()):
        opener.add_handler(handler)
    return opener


OPENER = web_opener()


@dataclass
class Reply:
    status: int
    headers: dict
    body: bytes

    def json(self, what: str = "the service"):
        try:
            return json.loads(self.body or b"{}")
        except ValueError:
            raise OwnError(f"{what} answered with something that isn't JSON") from None


class TooLong(OwnError):
    """A service answered with more than Sepia reads."""


class Unreachable(OwnError):
    """A request couldn't reach its service, or the service stayed busy. It says neither the address nor the login."""


def call(url: str, method: str = "GET", headers: dict | None = None, data: bytes | None = None, *, what: str = "the service",
         limit: int = 16 * 1024 * 1024, timeout: float = 60, attempts: int = ATTEMPTS, first_wait: float = FIRST_WAIT,
         longest_wait: float = LONGEST_WAIT, limiter: RateLimiter | None = None) -> Reply:
    """Asks once, and again after a wait while the service says it's busy (429 or 5xx), up to `attempts` times. Any
    other answer comes back as it is, for the connector to read. A redirect isn't followed. The address and headers are
    never in what this raises, because they can hold a token."""
    last = ""
    tries = max(1, attempts)
    for attempt in range(tries):
        still_going()
        if limiter is not None:
            limiter.acquire()
        request = urllib.request.Request(url, data=data, headers=headers or {}, method=method)
        try:
            with OPENER.open(request, timeout=timeout) as response:
                body = response.read(limit + 1)
                if len(body) > limit:
                    raise TooLong(f"{what} answered with more than Sepia reads")
                return Reply(response.status, dict(response.headers.items()), body)
        except urllib.error.HTTPError as e:
            try:
                body = e.read(limit)
            except OSError:
                body = b""
            finally:
                e.close()
            if e.code not in BUSY:
                return Reply(e.code, dict(e.headers.items()) if e.headers else {}, body)
            last = f"it answered {e.code}"
            if attempt + 1 < tries:
                sleep(backoff(attempt, e.headers.get("Retry-After") if e.headers else None, first_wait=first_wait, longest_wait=longest_wait))
        except (urllib.error.URLError, OSError):
            last = "it couldn't be reached"
            if attempt + 1 < tries:
                sleep(backoff(attempt, first_wait=first_wait, longest_wait=longest_wait))
    raise Unreachable(f"{what} kept failing ({last}), so Sepia stopped asking. Try again later")


def own_link(link: str, base: str, what: str = "the service") -> str:
    """A next page or delta link a service gave, as a path and query on the server its login is for. A link to any
    other host, or one that could be read as one, is refused, so a token never follows it there."""
    plain = all(c.isprintable() and not c.isspace() and c != "\\" for c in link)
    parts = urllib.parse.urlsplit(link)
    own = urllib.parse.urlsplit(base)
    if parts.scheme or parts.netloc:
        if (parts.scheme.lower(), parts.netloc.lower()) != (own.scheme.lower(), own.netloc.lower()):
            plain = False
    if not plain or not parts.path.startswith("/") or parts.path.startswith("//"):
        raise OwnError(f"{what} named a next page that isn't on its own server, so it wasn't followed")
    return parts.path + (f"?{parts.query}" if parts.query else "")


# OAuth: one refresh-token exchange for every connector that signs in that way.

# Access tokens this process has been given, by token endpoint, client and refresh token, each with when it runs out,
# so a sync's operations share one exchange rather than making one each.
_ACCESS: dict[tuple[str, str, str], tuple[str, float]] = {}
# A refresh token the system rotated during this operation, for the worker to keep sealed. Never printed but in the
# operation's own answer, as `rotated`, which the worker takes out before anything reads it. The worker is told it at
# once too, since the old one may have stopped working by the time an operation that hangs is ended.
_ROTATED: list[str] = []


def rotated() -> str | None:
    """The refresh token a system rotated during this operation, if it did, once: asking again gives nothing."""
    token = _ROTATED[-1] if _ROTATED else None
    _ROTATED.clear()
    return token


class OAuth:
    """Trades a refresh token for an access token at `token_url`, pinned to the system's own host, and hands a rotated
    refresh token to the worker, which seals it in the source's login. A refused refresh never says what the system
    said, which can quote what it was given."""

    def __init__(self, token_url: str, client_id: str, client_secret: str, refresh_token: str, what: str, scope: str | None = None):
        self.token_url, self.client_id, self.client_secret, self.refresh_token = token_url, client_id, client_secret, refresh_token
        self.what, self.scope = what, scope

    def _key(self) -> tuple[str, str, str]:
        return (self.token_url, self.client_id, self.refresh_token)

    def token(self) -> str:
        """An access token, from this process's last exchange while it lasts, or a new one."""
        held = _ACCESS.get(self._key())
        if held and held[1] > time.time() + 60:
            return held[0]
        return self.renew()

    def renew(self) -> str:
        """A new access token, as when the last one was refused."""
        _ACCESS.pop(self._key(), None)
        form = {"grant_type": "refresh_token", "refresh_token": self.refresh_token, "client_id": self.client_id, "client_secret": self.client_secret}
        if self.scope:
            form["scope"] = self.scope
        reply = call(self.token_url, "POST", {"Content-Type": "application/x-www-form-urlencoded", "Accept": "application/json"},
                     urllib.parse.urlencode(form).encode(), what=f"{self.what}'s sign-in", limit=1024 * 1024)
        if reply.status in (400, 401, 403):
            raise OwnError(f"{self.what} refused the refresh token, so Sepia couldn't sign in. Sign in again in Build's Connect")
        if reply.status != 200:
            raise OwnError(f"{self.what}'s sign-in answered {reply.status}. Try again later")
        given = reply.json(f"{self.what}'s sign-in")
        access = given.get("access_token") if isinstance(given, dict) else None
        if not isinstance(access, str) or not access:
            raise OwnError(f"{self.what}'s sign-in gave no access token. Sign in again in Build's Connect")
        new = given.get("refresh_token")
        if isinstance(new, str) and new and new != self.refresh_token:
            self.refresh_token = new
            _ROTATED.append(new)
            if _TELL is not None:
                _TELL({"rotated": {"refresh_token": new}})
        try:
            lasts = float(given.get("expires_in") or 3600)
        except (TypeError, ValueError):
            lasts = 3600.0
        _ACCESS[self._key()] = (access, time.time() + lasts)
        return access
