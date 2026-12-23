"""WebDAV: Nextcloud, Synology, Hetzner Storage Box, ownCloud and a firm's own NAS."""

from __future__ import annotations

import base64
import http.client
import posixpath
from urllib.parse import quote, unquote, urlsplit

from .common import (
    MOST_BYTES, ALREADY_THERE, GONE, LakeError, Unanswered, Address, _segments, kind_of, _connection, _read_capped,
    Backend, MOST_ENTRIES, DEEPEST, _xml, _all, _text, _http_date,
)


class WebDAV(Backend):
    def __init__(self, address: Address):
        self.address = address
        self.user = address.one("user")
        self.password = address.one("password")
        if not self.user or not self.password:
            raise LakeError("the WebDAV login needs both user and password")
        if any(ord(c) < 32 for c in self.user + self.password):
            raise LakeError("the WebDAV login holds characters it can't")
        parts = _segments(address.path, "folder")
        self.base_path = "/" + "/".join(parts) if parts else ""
        token = base64.b64encode(f"{self.user}:{self.password}".encode("utf-8")).decode("ascii")
        self._auth = f"Basic {token}"

    def _origin(self) -> str:
        default = 443 if self.address.scheme == "https" else 80
        port = "" if self.address.port in (None, default) else f":{self.address.port}"
        return f"{self.address.scheme}://{self.address.host}{port}"

    def _href(self, rel: str = "", folder: bool = False) -> str:
        rel = rel.strip("/")
        joined = f"{self.base_path}/{rel}" if rel else (self.base_path or "/")
        encoded = "/" + "/".join(quote(seg, safe="-_.~") for seg in joined.split("/") if seg)
        if folder and not encoded.endswith("/"):
            encoded += "/"
        return encoded

    def _ours(self, href: str) -> str | None:
        parsed = urlsplit(href)
        path = unquote(parsed.path).rstrip("/")
        base = self.base_path.rstrip("/")
        if base:
            if path == base:
                return ""
            if not path.startswith(base + "/"):
                return None
            return path[len(base) + 1:].strip("/")
        return path.strip("/")

    def _request(self, method: str, target: str, headers: dict[str, str] | None = None, body: bytes | None = None, most: int | None = None) -> tuple[int, dict, bytes]:
        hdrs = {"authorization": self._auth}
        if headers:
            hdrs.update(headers)
        conn = _connection(self.address.scheme, self.address.host, self.address.port)
        try:
            conn.request(method, target, body=body, headers=hdrs)
            reply = conn.getresponse()
            return reply.status, {k.lower(): v for k, v in reply.getheaders()}, _read_capped(reply, most)
        except (OSError, http.client.HTTPException):
            raise Unanswered("the WebDAV server didn't answer. Check its address and that it can be reached from Sepia's server") from None
        finally:
            conn.close()

    def _refused(self, status: int, doing: str) -> LakeError:
        if status in (401, 403):
            return LakeError(f"the lake refused the login ({status}) while {doing}. Check the WebDAV user and password")
        if status == 404:
            return LakeError(f"there's no file or folder at that path any more while {doing}. Sync again to see what the store holds now")
        if status in (409, 412):
            return LakeError(ALREADY_THERE)
        return LakeError(f"the WebDAV server answered {status} while {doing}. Try again and check the server is working")

    def check(self) -> None:
        status, _, _ = self._request("PROPFIND", self._href("", folder=True), headers={"depth": "0"})
        if status not in (200, 207):
            raise self._refused(status, "checking the WebDAV folder")

    def _propfind(self, folder: str) -> tuple[list[dict], list[str]]:
        body = (
            b'<?xml version="1.0" encoding="utf-8"?>'
            b'<d:propfind xmlns:d="DAV:"><d:prop>'
            b"<d:resourcetype/><d:getcontentlength/><d:getlastmodified/><d:getetag/><d:getcontenttype/>"
            b"</d:prop></d:propfind>"
        )
        status, _, data = self._request(
            "PROPFIND",
            self._href(folder, folder=True),
            headers={"depth": "1", "content-type": "application/xml; charset=utf-8"},
            body=body,
        )
        if status not in (200, 207):
            raise self._refused(status, "listing the WebDAV folder")
        root = _xml(data)
        files: list[dict] = []
        subdirs: list[str] = []
        current = folder.strip("/")
        for resp in _all(root, "response"):
            href = _text(resp, "href") or ""
            rel = self._ours(href)
            if rel is None or rel == current:
                continue
            if any(seg.startswith(".") for seg in rel.split("/")):
                continue
            propstat = resp.find("propstat")
            prop = propstat.find("prop") if propstat is not None else resp.find("prop")
            if prop is None:
                continue
            rtype = prop.find("resourcetype")
            is_dir = rtype is not None and rtype.find("collection") is not None
            if is_dir:
                subdirs.append(rel)
            else:
                size_raw = _text(prop, "getcontentlength") or "0"
                try:
                    size = int(size_raw)
                except ValueError:
                    size = 0
                files.append({
                    "path": rel,
                    "size": size,
                    "modified": _http_date(_text(prop, "getlastmodified")),
                    "kind": _text(prop, "getcontenttype"),
                    "etag": (_text(prop, "getetag") or "").strip('"') or None,
                    "owner": None,
                })
        return files, subdirs

    def listing(self, limit: int | None) -> tuple[list[dict], set[str]]:
        files: list[dict] = []
        folders: set[str] = set()
        queue: list[tuple[str, int]] = [("", 0)]
        seen = 0
        while queue:
            folder, depth = queue.pop(0)
            found_files, found_dirs = self._propfind(folder)
            for d in found_dirs:
                seen += 1
                if seen > MOST_ENTRIES:
                    raise LakeError(f"the WebDAV store holds more than {MOST_ENTRIES} files and folders")
                folders.add(d)
                if depth < DEEPEST:
                    queue.append((d, depth + 1))
            for f in found_files:
                seen += 1
                if seen > MOST_ENTRIES:
                    raise LakeError(f"the WebDAV store holds more than {MOST_ENTRIES} files and folders")
                files.append(f)
                if limit is not None and len(files) >= limit:
                    return files, folders
        return files, folders

    def fetch(self, path: str) -> tuple[bytes, dict]:
        status, headers, data = self._request("GET", self._href(path), most=MOST_BYTES)
        if status != 200:
            raise self._refused(status, "opening the file")
        return data, {"kind": headers.get("content-type"), "etag": (headers.get("etag") or "").strip('"') or None}

    def _exists(self, path: str) -> bool:
        status, _, _ = self._request("HEAD", self._href(path))
        if status in (200, 204):
            return True
        if status == 404:
            return False
        raise self._refused(status, "looking for the file")

    def _ensure_dirs(self, folder: str) -> None:
        parts = [p for p in folder.strip("/").split("/") if p]
        acc = ""
        for p in parts:
            acc = f"{acc}/{p}" if acc else p
            status, _, _ = self._request("MKCOL", self._href(acc, folder=True))
            if status not in (200, 201, 204, 301, 405):
                raise self._refused(status, "creating folder")

    def create(self, path: str, data: bytes | str, content_type: str | None = None) -> str:
        if self._exists(path):
            raise LakeError(ALREADY_THERE)
        parent = posixpath.dirname(path)
        if parent:
            self._ensure_dirs(parent)
        payload = data.encode("utf-8") if isinstance(data, str) else bytes(data)
        self.changing = True
        status, _, _ = self._request("PUT", self._href(path), headers={"content-type": content_type or kind_of(path), "if-none-match": "*"}, body=payload)
        if status in (409, 412):
            raise LakeError(ALREADY_THERE)
        if status not in (200, 201, 204):
            raise self._refused(status, "uploading the file")
        return path

    def relocate(self, path: str, target: str) -> str:
        here, there = self._exists(path), self._exists(target)
        if not here and there:
            return target
        if not here:
            raise LakeError(GONE)
        if there:
            raise LakeError(ALREADY_THERE)
        parent = posixpath.dirname(target)
        if parent:
            self._ensure_dirs(parent)
        self.changing = True
        dest = self._origin() + self._href(target)
        status, _, _ = self._request("MOVE", self._href(path), headers={"destination": dest, "overwrite": "F"})
        if status in (409, 412):
            raise LakeError(ALREADY_THERE)
        if status not in (200, 201, 204):
            raise self._refused(status, "moving the file")
        return target

    def remove(self, path: str) -> None:
        self.changing = True
        status, _, _ = self._request("DELETE", self._href(path))
        if status not in (200, 204, 404):
            raise self._refused(status, "deleting the file")
