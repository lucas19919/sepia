"""What every lake backend shares: the login's address, the checks on paths and names, plain HTTP with a size
cap, and the `Backend` each kind of store fills in."""

from __future__ import annotations

import contextlib
import datetime as dt
import email.utils
import hashlib
import http.client
import ipaddress
import mimetypes
import os
import posixpath
import re
import ssl
from dataclasses import dataclass
from urllib.parse import parse_qs, unquote, urlsplit
from xml.etree import ElementTree

from ..base import TIME_NAME, OwnError, reach


# What a file opened through Sepia may weigh, the same as the document engine reads.
MOST_BYTES = 25 * 1024 * 1024
# The longest path Sepia writes, in bytes: S3's longest key, less room for a prefix.
LONGEST_PATH = 800
TIMEOUT = 60
ALLOW_LOCAL = "SEPIA_ALLOW_LOCAL_SERVICES"
EMPTY_SHA = hashlib.sha256(b"").hexdigest()

FILES = [
    ("path", "string", False),
    ("name", "string", True),
    ("folder", "string", True),
    ("top", "string", True),
    ("size", "int64", True),
    ("kind", "string", True),
    ("extension", "string", True),
    ("modified", TIME_NAME, True),
    ("owner", "string", True),
    ("etag", "string", True),
]
FOLDERS = [
    ("path", "string", False),
    ("name", "string", True),
    ("parent", "string", True),
    ("top", "string", True),
]
TABLES = {"files": FILES, "folders": FOLDERS}

ALREADY_THERE = "a file is already at that path, so nothing changed. Choose another name or folder, or move that file first"
GONE = "there's no file at that path any more, so nothing changed. Sync again to see what the lake holds now"


class LakeError(OwnError):
    """Something about the lake, in Sepia's words. It never holds the login, the lake's address or a file's contents."""


class Unanswered(LakeError):
    """The lake didn't answer, so a change asked of it may or may not have happened."""


# The login


@dataclass
class Address:
    scheme: str
    host: str
    port: int | None
    path: str
    query: dict

    def one(self, name: str) -> str:
        return (self.query.get(name) or [""])[0].strip()


def _local(host: str) -> bool:
    return host in ("localhost", "127.0.0.1", "::1", "[::1]")


def _off_limits(host: str) -> bool:
    """A link-local or unspecified address, where clouds keep the service that answers with the machine's own keys."""
    try:
        ip = ipaddress.ip_address(host.strip("[]"))
    except ValueError:
        return host.rstrip(".") in ("metadata.google.internal", "metadata", "instance-data", "instance-data.ec2.internal")
    return ip.is_link_local or ip.is_unspecified or ip.is_multicast or str(ip) == "100.100.100.200"


def _pinned_here(host: str, port: int) -> bool:
    """Whether the worker handed this connector exactly this host and port as the source's pin."""
    pin = os.environ.get("SEPIA_PRIVATE_PEER", "").strip().lower()
    return bool(pin) and pin == f"{host}:{port}"


def read_address(dsn: str) -> Address:
    """The login's address, checked as the gateway checks a host. What's wrong with one is said without quoting it."""
    parts = urlsplit(dsn.strip())
    if parts.scheme not in ("https", "http", "sftp"):
        raise LakeError("the login has to be the file store's https address, such as https://s3.eu-central-1.amazonaws.com/BUCKET?key=...&secret=..., or an SFTP server's sftp:// address")
    if parts.username or parts.password or "@" in parts.netloc:
        raise LakeError("the login's address can't hold a name or password: give its keys after ?")
    host = (parts.hostname or "").lower()
    if not host or not re.fullmatch(r"[a-z0-9.\-_:\[\]]+", host):
        raise LakeError("the login's address has no host that can be read")
    if _off_limits(host):
        raise LakeError("the login's address isn't a lake Sepia may reach: it's a cloud's own metadata service")
    # Storage Sepia runs beside itself answers plain http on the internal network, with no way out: only at the
    # host and port pinned for this source, and only for the login its Provisioner made.
    managed = parts.scheme == "http" and "managed=garage" in parts.query.split("&") and _pinned_here(host, parts.port or 80)
    if parts.scheme == "http" and not managed and not (_local(host) and os.environ.get(ALLOW_LOCAL, "").strip() == "1"):
        raise LakeError("the address has to use https, unless the lake is on this machine and SEPIA_ALLOW_LOCAL_SERVICES=1 is set")
    if _local(host) and os.environ.get(ALLOW_LOCAL, "").strip() != "1":
        raise LakeError("a lake on this machine needs SEPIA_ALLOW_LOCAL_SERVICES=1 where Sepia runs")
    try:
        port = parts.port
    except ValueError:
        raise LakeError("the login's address has a port that isn't a number") from None
    # A private address only in production once it's pinned for this source, and never a metadata service by what a
    # name resolves to: said in the lake's own words.
    try:
        reach(host, port or {"https": 443, "http": 80, "sftp": 22}[parts.scheme], "the lake")
    except OwnError as e:
        raise LakeError(str(e)) from None
    return Address(parts.scheme, host, port, parts.path, parse_qs(parts.query, keep_blank_values=True))


def _segments(raw: str, what: str) -> list[str]:
    """A folder in a login, each part decoded, since Sepia writes each part encoded as an address needs it."""
    segments = [unquote(s) for s in raw.split("/") if s]
    if any(s in (".", "..") or "\\" in s or not s.isprintable() for s in segments):
        raise LakeError(f"the login's {what} isn't a plain path. Give it as folders written with /, such as clients/acme")
    return segments


def _plain_key(text: str, what: str) -> str:
    if not text:
        raise LakeError(f"the login needs its {what}")
    if any(not c.isprintable() or c.isspace() for c in text):
        raise LakeError(f"the {what} holds characters a key can't. Check it was copied whole")
    return text


# Paths, as actions give them


def check_path(path: str, what: str = "path") -> str:
    """A file's path as an action gives it: inside the lake, written with `/`, never reaching out with `..`."""
    text = str(path or "").strip()
    if not text:
        raise LakeError(f"the {what} is empty. Give the file's path, such as clients/acme/offer.pdf")
    if text.startswith("/") or "\\" in text or any(ord(c) < 32 for c in text):
        raise LakeError(f"the {what} has to be a path inside the lake, written with `/`, such as clients/acme/offer.pdf")
    segments = text.split("/")
    if any(s in ("", ".", "..") for s in segments):
        raise LakeError(f"the {what} has an empty part, `.` or `..`. Write it as folders and a name, such as clients/acme/offer.pdf")
    if len(text.encode("utf-8")) > LONGEST_PATH:
        raise LakeError(f"the {what} is too long for the lake. Use a shorter one")
    return text


def check_name(name: str, what: str = "name") -> str:
    """One name, of a file in a folder: no `/`, and never `.`, `..` or hidden."""
    text = str(name or "").strip()
    if not text or "/" in text or "\\" in text or text.startswith(".") or any(ord(c) < 32 for c in text):
        raise LakeError(f"the {what} has to be one name, without `/` and not starting with a dot, such as notes.md")
    return text


def kind_of(name: str) -> str:
    guessed, _ = mimetypes.guess_type(name)
    if guessed:
        return guessed
    ext = posixpath.splitext(name)[1].lower()
    return {".md": "text/markdown", ".yaml": "application/yaml", ".yml": "application/yaml"}.get(ext, "application/octet-stream")


def _top(path: str) -> str | None:
    return path.split("/", 1)[0] if "/" in path else None


def _moment(text: str | None):
    if not text:
        return None
    try:
        moment = dt.datetime.fromisoformat(str(text).replace("Z", "+00:00"))
    except ValueError:
        return None
    return moment.astimezone(dt.timezone.utc).replace(tzinfo=None) if moment.tzinfo else moment


def _connection(scheme: str, host: str, port: int | None) -> http.client.HTTPConnection:
    host = host.strip("[]")
    if scheme == "https":
        return http.client.HTTPSConnection(host, port, timeout=TIMEOUT, context=ssl.create_default_context())
    return http.client.HTTPConnection(host, port, timeout=TIMEOUT)


def _read_capped(reply: http.client.HTTPResponse, most: int | None) -> bytes:
    if most is None:
        return reply.read()
    data = reply.read(most + 1)
    if len(data) > most:
        raise LakeError(f"the file is larger than {most // (1024 * 1024)} MB, which is the most Sepia opens")
    return data


# What every lake does


class Backend:
    """One kind of lake. Each change says `done`, or raises: `LakeError` if nothing changed, `Unanswered` if the lake
    didn't answer, which counts as unsure once `changing` is set, since the change may then have happened."""

    # Whether the lake has been asked to change something, after which a lost answer means it may have.
    changing = False

    def check(self) -> None:
        raise NotImplementedError

    def listing(self, limit: int | None) -> tuple[list[dict], set[str]]:
        """Every file below the login's folder, each `path`, `size`, `modified`, `owner` and `etag`, and every folder."""
        raise NotImplementedError

    def fetch(self, path: str) -> tuple[bytes, dict]:
        """One file's bytes, and its `kind` if the lake says it. Never more than 25 MB."""
        raise NotImplementedError

    def create(self, path: str, data: bytes | str, content_type: str | None = None) -> str:
        """A new file at `path`, never replacing one there. Its path, as the store wrote it."""
        raise NotImplementedError

    def relocate(self, path: str, target: str) -> str:
        """The file at `path` moved to `target`, in another folder or under another name but not both, never
        replacing one there. Done already counts as done."""
        raise NotImplementedError

    def remove(self, path: str) -> None:
        """The file gone. Gone already counts as done."""
        raise NotImplementedError


# The most a listing walks, so a store far larger than a firm's files doesn't run a sync forever.
MOST_ENTRIES = 200_000
DEEPEST = 32


@contextlib.contextmanager
def _as_lake_error():
    """Keep refusals as a `LakeError`, the one name Sepia passes on the words of."""
    yield


def _xml(data: bytes) -> ElementTree.Element:
    if b"<!DOCTYPE" in data[:2048] or b"<!ENTITY" in data[:2048]:
        raise LakeError("the lake's reply wasn't the XML S3 sends")
    try:
        root = ElementTree.fromstring(data)
    except ElementTree.ParseError:
        raise LakeError("the lake's reply wasn't the XML S3 sends. Check the address is an S3-compatible store") from None
    for element in root.iter():
        if "}" in element.tag:
            element.tag = element.tag.split("}", 1)[1]
    return root


def _all(root: ElementTree.Element, tag: str) -> list[ElementTree.Element]:
    return [e for e in root if e.tag == tag]


def _text(element: ElementTree.Element, tag: str) -> str | None:
    found = element.find(tag)
    return found.text if found is not None else None


def _http_date(text: str | None):
    if not text:
        return None
    try:
        parsed = email.utils.parsedate_to_datetime(text)
    except (TypeError, ValueError):
        return _moment(text)
    if parsed is None:
        return None
    return parsed.astimezone(dt.timezone.utc).replace(tzinfo=None) if parsed.tzinfo else parsed
