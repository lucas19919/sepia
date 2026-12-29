"""Minimal in-memory OneDrive / Microsoft Graph Drive fake for connector tests. It signs in with a fixed token, or by
refresh token at `/token` (tests/fakes/oauth.py)."""

from __future__ import annotations

import hashlib
import json
import posixpath
from http.server import BaseHTTPRequestHandler
from urllib.parse import unquote, urlsplit

TOKEN = "od-test-token"
CLIENT = ("od-client", "od-client-secret")
REFRESH = "od-refresh-secret"
CONSENT = "/oauth2/v2.0/authorize"

files: dict[str, tuple[bytes, str]] = {}
dirs: set[str] = set()


def _load_desk():
    import importlib.util
    from pathlib import Path

    spec = importlib.util.spec_from_file_location("fake_oauth_onedrive", Path(__file__).resolve().parent / "oauth.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.Desk(CLIENT, REFRESH, TOKEN)


desk = _load_desk()


def reset():
    desk.reset()
    files.clear()
    dirs.clear()
    dirs.add("")


def put_file(path: str, data: bytes, mime: str = "text/plain"):
    path = path.strip("/")
    files[path] = (data, mime)
    parent = posixpath.dirname(path)
    while parent:
        dirs.add(parent)
        parent = posixpath.dirname(parent)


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

    def _parse(self) -> tuple[str, str]:
        """Returns (rel_path, action) where action is '', 'children', 'content', or 'drive'."""
        path = unquote(urlsplit(self.path).path)
        for prefix in ("/v1.0/me/drive", "/v1.0/drives/"):
            if path == "/v1.0/me/drive":
                return "", "drive"
            if path.startswith(prefix):
                rest = path[len("/v1.0/me/drive"):] if prefix == "/v1.0/me/drive" else "/" + path[len(prefix):].split("/", 1)[1]
                if rest in ("", "/"):
                    return "", "drive"
                if rest == "/root/children":
                    return "", "children"
                if rest.startswith("/root:/"):
                    tail = rest[len("/root:/"):]
                    if tail.endswith(":/children"):
                        return tail[:-len(":/children")].strip("/"), "children"
                    if tail.endswith(":/content"):
                        return tail[:-len(":/content")].strip("/"), "content"
                    return tail.strip("/").rstrip(":"), ""
        return "", "unknown"

    def do_GET(self):
        parsed = urlsplit(self.path)
        if parsed.path.endswith(CONSENT):
            desk.answer_consent(self, parsed.query)
            return
        if not self._auth():
            return
        rel, action = self._parse()
        if action == "drive":
            self._json(200, {"id": "drive_1", "driveType": "business"})
            return
        if action == "children":
            if rel not in dirs:
                self.send_response(404)
                self.end_headers()
                return
            out = []
            for d in sorted(dirs):
                if d and posixpath.dirname(d) == rel:
                    out.append({"name": posixpath.basename(d), "folder": {"childCount": 0}})
            for p, (data, mime) in sorted(files.items()):
                if posixpath.dirname(p) == rel:
                    out.append({
                        "name": posixpath.basename(p),
                        "size": len(data),
                        "lastModifiedDateTime": "2026-06-01T10:00:00Z",
                        "file": {"mimeType": mime},
                        "eTag": f'"{hashlib.md5(data).hexdigest()}"',
                        "createdBy": {"user": {"displayName": "Dana"}},
                    })
            self._json(200, {"value": out})
            return
        if action == "content":
            if rel not in files:
                self.send_response(404)
                self.end_headers()
                return
            data, mime = files[rel]
            self.send_response(200)
            self.send_header("Content-Type", mime)
            self.send_header("ETag", f'"{hashlib.md5(data).hexdigest()}"')
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return
        if action == "":
            if rel in files:
                self._json(200, {"name": posixpath.basename(rel)})
                return
        self.send_response(404)
        self.end_headers()

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        path = urlsplit(self.path).path
        if path == "/token" or path.endswith("/oauth2/v2.0/token"):
            self._json(*desk.exchange(body))
            return
        self.send_response(404)
        self.end_headers()

    def do_PUT(self):
        # Read before any answer: a connection closed with some of it unread can lose the answer.
        sent = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        if not self._auth():
            return
        rel, action = self._parse()
        if action != "content" or not rel:
            self.send_response(404)
            self.end_headers()
            return
        if "conflictBehavior=fail" in self.path and rel in files:
            self.send_response(409)
            self.end_headers()
            return
        put_file(rel, sent, self.headers.get("Content-Type") or "application/octet-stream")
        self._json(201, {"name": posixpath.basename(rel)})

    def do_PATCH(self):
        sent = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        if not self._auth():
            return
        rel, action = self._parse()
        if action != "" or rel not in files:
            self.send_response(404)
            self.end_headers()
            return
        body = json.loads(sent or b"{}")
        new_name = body.get("name") or posixpath.basename(rel)
        ref = (body.get("parentReference") or {}).get("path") or ""
        parent = ref.split("/drive/root:", 1)[1].strip("/") if "/drive/root:" in ref else posixpath.dirname(rel)
        target = f"{parent}/{new_name}" if parent else new_name
        if target in files and target != rel:
            self.send_response(409)
            self.end_headers()
            return
        data, mime = files.pop(rel)
        put_file(target, data, mime)
        self._json(200, {"name": new_name})

    def do_DELETE(self):
        if not self._auth():
            return
        rel, action = self._parse()
        if action == "" and rel in files:
            del files[rel]
            self.send_response(204)
        else:
            self.send_response(404)
        self.end_headers()
