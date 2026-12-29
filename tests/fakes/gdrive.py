"""Minimal in-memory Google Drive v3 API fake for connector tests. It signs in with a fixed token, or by refresh token at
`/token` (tests/fakes/oauth.py)."""

from __future__ import annotations

import hashlib
import json
from http.server import BaseHTTPRequestHandler
from urllib.parse import parse_qs, urlsplit

TOKEN = "gd-test-token"
CLIENT = ("gd-client", "gd-client-secret")
REFRESH = "gd-refresh-secret"
CONSENT = "/o/oauth2/v2/auth"
FOLDER_MIME = "application/vnd.google-apps.folder"
SHEET_MIME = "application/vnd.google-apps.spreadsheet"
# My Drive's own folder, which `files/root` answers with and which a listing never has.
ROOT = "gd_root"
# The parent to give for what somebody else shared with the account: a listing has it, and it names no folder it's in.
SHARED = ""

items: dict[str, dict] = {}
blobs: dict[str, bytes] = {}
# The files whose contents were asked for, by name.
fetched: list[str] = []
_seq = 0


def _load_desk():
    import importlib.util
    from pathlib import Path

    spec = importlib.util.spec_from_file_location("fake_oauth_gdrive", Path(__file__).resolve().parent / "oauth.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.Desk(CLIENT, REFRESH, TOKEN)


desk = _load_desk()


def _next_id() -> str:
    global _seq
    _seq += 1
    return f"gd_{_seq}"


def reset():
    global _seq
    desk.reset()
    items.clear()
    blobs.clear()
    fetched.clear()
    _seq = 0


def _parents(parent: str | None) -> list[str]:
    return [] if parent == SHARED else [parent or ROOT]


def add_folder(name: str, parent: str | None = None) -> str:
    fid = _next_id()
    items[fid] = {
        "id": fid,
        "name": name,
        "mimeType": FOLDER_MIME,
        "parents": _parents(parent),
        "trashed": False,
        "modifiedTime": "2026-06-01T10:00:00Z",
    }
    return fid


def add_file(name: str, data: bytes, parent: str | None = None, mime: str = "text/plain", owner: str = "Dana") -> str:
    fid = _next_id()
    items[fid] = {
        "id": fid,
        "name": name,
        "mimeType": mime,
        "size": str(len(data)),
        "parents": _parents(parent),
        "trashed": False,
        "modifiedTime": "2026-06-01T10:00:00Z",
        "owners": [{"displayName": owner}],
        "md5Checksum": hashlib.md5(data).hexdigest(),
    }
    # A Google Sheet has no size and no checksum of its own.
    if mime == SHEET_MIME:
        items[fid].pop("size")
        items[fid].pop("md5Checksum")
    blobs[fid] = data
    return fid


def change(fid: str, data: bytes, modified: str = "2026-06-02T10:00:00Z"):
    blobs[fid] = data
    items[fid]["modifiedTime"] = modified
    if "md5Checksum" in items[fid]:
        items[fid].update(size=str(len(data)), md5Checksum=hashlib.md5(data).hexdigest())


class Handler(BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        pass

    def _auth(self) -> bool:
        if not desk.authorised(self.headers.get("Authorization")):
            self.send_response(401)
            self.end_headers()
            return False
        return True

    def _json(self, status: int, payload: dict):
        body = json.dumps(payload).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        parsed = urlsplit(self.path)
        qs = parse_qs(parsed.query)
        if parsed.path.endswith(CONSENT):
            desk.answer_consent(self, parsed.query)
            return
        if not self._auth():
            return
        if parsed.path == "/drive/v3/files":
            live = [it for it in items.values() if not it.get("trashed")]
            self._json(200, {"files": live})
            return
        if parsed.path == "/drive/v3/files/root":
            self._json(200, {"id": ROOT})
            return
        if parsed.path.startswith("/drive/v3/files/"):
            rest = parsed.path[len("/drive/v3/files/"):]
            fid = rest.split("/", 1)[0]
            if fid not in items or items[fid].get("trashed"):
                self.send_response(404)
                self.end_headers()
                return
            if qs.get("alt") == ["media"] or rest.endswith("/export"):
                data = blobs.get(fid, b"")
                fetched.append(items[fid]["name"])
                self.send_response(200)
                self.send_header("Content-Type", items[fid].get("mimeType") or "application/octet-stream")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
                return
        self.send_response(404)
        self.end_headers()

    def do_POST(self):
        parsed = urlsplit(self.path)
        length = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(length)
        if parsed.path == "/token":
            self._json(*desk.exchange(body))
            return
        if not self._auth():
            return
        if parsed.path == "/drive/v3/files":
            meta = json.loads(body)
            fid = add_folder(meta["name"], (meta.get("parents") or [None])[0])
            self._json(200, items[fid])
            return
        if parsed.path == "/upload/drive/v3/files":
            ctype = self.headers.get("Content-Type") or ""
            boundary = ctype.split("boundary=", 1)[1].strip().encode("utf-8")
            parts = body.split(b"--" + boundary)
            meta_raw = parts[1].split(b"\r\n\r\n", 1)[1].rstrip(b"\r\n")
            file_part = parts[2]
            file_hdrs, file_data = file_part.split(b"\r\n\r\n", 1)
            file_data = file_data.rstrip(b"\r\n")
            mime = "application/octet-stream"
            for line in file_hdrs.decode("utf-8", errors="ignore").splitlines():
                if line.lower().startswith("content-type:"):
                    mime = line.split(":", 1)[1].strip()
            meta = json.loads(meta_raw)
            fid = add_file(meta["name"], file_data, (meta.get("parents") or [None])[0], mime=mime)
            self._json(200, items[fid])
            return
        self.send_response(404)
        self.end_headers()

    def do_PATCH(self):
        # Read before any answer: a connection closed with some of it unread can lose the answer.
        sent = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        if not self._auth():
            return
        parsed = urlsplit(self.path)
        qs = parse_qs(parsed.query)
        patch = json.loads(sent or b"{}")
        if parsed.path.startswith("/drive/v3/files/"):
            fid = parsed.path[len("/drive/v3/files/"):]
            it = items.get(fid)
            if not it:
                self.send_response(404)
                self.end_headers()
                return
            if "name" in patch:
                it["name"] = patch["name"]
            if "trashed" in patch:
                it["trashed"] = bool(patch["trashed"])
            parents = list(it.get("parents") or [])
            for r in (qs.get("removeParents") or [""])[0].split(","):
                if r and r in parents:
                    parents.remove(r)
            for a in (qs.get("addParents") or [""])[0].split(","):
                if a and a not in parents:
                    parents.append(a)
            it["parents"] = parents
            self._json(200, it)
            return
        self.send_response(404)
        self.end_headers()
