"""Minimal in-memory WebDAV fake for connector tests (PROPFIND, GET, HEAD, PUT, MKCOL, MOVE, DELETE), signed in to as
`alice` with `dav-password`, under `/dav`, as a NAS such as a Synology serves its shares.

Run on its own, for the worker's tests:

    py -3 tests/fakes/webdav.py     # prints {"http": port}, and runs until stdin closes

What only a test does, over plain HTTP with no login:

    POST /_put   {"path": "a/b.txt", "text": "..."}: a file is put on the share
"""

from __future__ import annotations

import base64
import hashlib
import json
import posixpath
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import unquote, urlsplit
from xml.sax.saxutils import escape

USER = "alice"
PASSWORD = "dav-password"
PREFIX = "/dav"

files: dict[str, tuple[bytes, str]] = {}
dirs: set[str] = set()


def reset():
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
        # Read whether it's wanted or not: a connection closed with some of it unread can lose the answer.
        self.sent = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        expected = "Basic " + base64.b64encode(f"{USER}:{PASSWORD}".encode()).decode()
        if self.headers.get("Authorization") != expected:
            self.send_response(401)
            self.end_headers()
            return False
        return True

    def _rel(self, path: str | None = None) -> str | None:
        raw = unquote(urlsplit(path or self.path).path)
        if not raw.startswith(PREFIX):
            return None
        return raw[len(PREFIX):].strip("/")

    def do_POST(self):
        if urlsplit(self.path).path != "/_put":
            self.send_response(404)
            self.end_headers()
            return
        length = int(self.headers.get("Content-Length") or 0)
        given = json.loads(self.rfile.read(length) or b"{}")
        put_file(given["path"], given["text"].encode("utf-8"), given.get("kind") or "text/plain")
        self.send_response(201)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def do_PROPFIND(self):
        if not self._auth():
            return
        rel = self._rel()
        if rel is None:
            self.send_response(404)
            self.end_headers()
            return
        depth = self.headers.get("Depth", "1")
        if rel not in dirs and rel not in files:
            self.send_response(404)
            self.end_headers()
            return
        items = []
        if rel in dirs:
            items.append((rel, True, 0, ""))
            if depth != "0":
                for d in sorted(dirs):
                    if d and posixpath.dirname(d) == rel:
                        items.append((d, True, 0, ""))
                for p, (data, mime) in sorted(files.items()):
                    if posixpath.dirname(p) == rel:
                        items.append((p, False, len(data), mime))
        else:
            data, mime = files[rel]
            items.append((rel, False, len(data), mime))
        parts = ['<?xml version="1.0" encoding="utf-8"?><d:multistatus xmlns:d="DAV:">']
        for p, is_dir, size, mime in items:
            href = f"{PREFIX}/{p}" if p else f"{PREFIX}/"
            if is_dir and not href.endswith("/"):
                href += "/"
            if is_dir:
                props = "<d:resourcetype><d:collection/></d:resourcetype>"
            else:
                etag = hashlib.md5(files[p][0]).hexdigest()
                props = (
                    f"<d:resourcetype/><d:getcontentlength>{size}</d:getcontentlength>"
                    f"<d:getlastmodified>Mon, 01 Jun 2026 10:00:00 GMT</d:getlastmodified>"
                    f"<d:getetag>\"{etag}\"</d:getetag><d:getcontenttype>{escape(mime)}</d:getcontenttype>"
                )
            parts.append(f"<d:response><d:href>{escape(href)}</d:href><d:propstat><d:prop>{props}</d:prop></d:propstat></d:response>")
        parts.append("</d:multistatus>")
        body = "".join(parts).encode("utf-8")
        self.send_response(207)
        self.send_header("Content-Type", "application/xml")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_HEAD(self):
        if not self._auth():
            return
        rel = self._rel()
        if rel in files or rel in dirs:
            self.send_response(200)
        else:
            self.send_response(404)
        self.end_headers()

    def do_GET(self):
        if not self._auth():
            return
        rel = self._rel()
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

    def do_MKCOL(self):
        if not self._auth():
            return
        rel = self._rel()
        if rel is None:
            self.send_response(404)
            self.end_headers()
            return
        if rel in dirs:
            self.send_response(405)
            self.end_headers()
            return
        dirs.add(rel)
        self.send_response(201)
        self.end_headers()

    def do_PUT(self):
        if not self._auth():
            return
        rel = self._rel()
        if rel is None:
            self.send_response(404)
            self.end_headers()
            return
        data = self.sent
        if self.headers.get("If-None-Match") == "*" and rel in files:
            self.send_response(412)
            self.end_headers()
            return
        put_file(rel, data, self.headers.get("Content-Type") or "application/octet-stream")
        self.send_response(201)
        self.end_headers()

    def do_MOVE(self):
        if not self._auth():
            return
        src = self._rel()
        dest = self._rel(self.headers.get("Destination") or "")
        if src not in files or dest is None:
            self.send_response(404)
            self.end_headers()
            return
        if self.headers.get("Overwrite") == "F" and dest in files:
            self.send_response(412)
            self.end_headers()
            return
        data, mime = files.pop(src)
        put_file(dest, data, mime)
        self.send_response(201)
        self.end_headers()

    def do_DELETE(self):
        if not self._auth():
            return
        rel = self._rel()
        if rel in files:
            del files[rel]
            self.send_response(204)
        else:
            self.send_response(404)
        self.end_headers()


def main() -> int:
    reset()
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()
    print(json.dumps({"http": server.server_address[1]}), flush=True)
    sys.stdin.read()
    server.shutdown()
    return 0


if __name__ == "__main__":
    sys.exit(main())
