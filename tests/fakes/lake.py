"""A local server shaped like the part of S3's API that Sepia's lake connector uses, for tests: ListObjectsV2 in pages,
HEAD, GET, PUT (with If-None-Match), copying with x-amz-copy-source, and DELETE, on one bucket.

It checks every request's AWS Signature Version 4 with its own key and secret, so a request signed with anything else,
or presigned in its address, is refused as S3 would. It keeps what was asked of it, so a test can see a sync only
listed and never read a file, and that nothing ever asked with a presigned address.

    py -3 tests/fakes/lake.py     # prints {"lake": port}, and runs until stdin closes

Its login, for SEPIA_SOURCE_<SOURCE>_DSN, with SEPIA_ALLOW_LOCAL_SERVICES=1:

    http://127.0.0.1:PORT/share?key=fake-key&secret=fake-secret

What only a test does, over plain HTTP with no signature:

    POST /_put       {"path": "a/b.txt", "text": "..." or "base64": "...", "owner": "dana", "kind": "text/plain"}
    GET  /_requests  every request so far: method, path, query names, and whether it was signed and presigned
    GET  /_objects   every object's path and size
    POST /_drop      {"path": "a/b.txt"}: the file goes, as when somebody deletes it in the store itself
    POST /_fail      {"times": 1}: the next requests that change something get no answer, as a lost connection would.
                     With "reads": true, it's the next requests for a file's contents instead
"""

import base64
import datetime as dt
import hashlib
import hmac
import json
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qsl, quote, unquote, urlsplit
from xml.sax.saxutils import escape

KEY = "fake-key"
SECRET = "fake-secret"
BUCKET = "share"
PAGE = 2  # Small, so paging always gets used.
NS = "http://s3.amazonaws.com/doc/2006-03-01/"

objects: dict[str, dict] = {}
requests: list[dict] = []
failing = {"times": 0, "reads": False}
lock = threading.Lock()


def _now() -> str:
    return dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.000Z")


def _error(code: str, status: int) -> tuple[int, bytes]:
    return status, f'<?xml version="1.0" encoding="UTF-8"?><Error><Code>{code}</Code><Message>{code}</Message><Resource>/{BUCKET}</Resource></Error>'.encode()


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def _reply(self, status: int, body: bytes = b"", headers: dict | None = None):
        self.send_response(status)
        for k, v in (headers or {}).items():
            self.send_header(k, v)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)

    def _body(self) -> bytes:
        length = int(self.headers.get("Content-Length") or 0)
        return self.rfile.read(length) if length else b""

    def _signed(self, body: bytes) -> bool:
        """Checks the request's Signature Version 4, as S3 does, from what was received."""
        auth = self.headers.get("Authorization") or ""
        if not auth.startswith("AWS4-HMAC-SHA256 "):
            return False
        fields = dict(part.strip().split("=", 1) for part in auth[len("AWS4-HMAC-SHA256 "):].split(","))
        credential = fields.get("Credential", "").split("/")
        if len(credential) != 5 or credential[0] != KEY:
            return False
        _, day, region, service, _ = credential
        names = fields.get("SignedHeaders", "").split(";")
        if "host" not in names or "x-amz-date" not in names or "x-amz-content-sha256" not in names:
            return False
        payload = self.headers.get("x-amz-content-sha256") or ""
        if payload != hashlib.sha256(body).hexdigest():
            return False
        parts = urlsplit(self.path)
        query = "&".join(f"{quote(k, safe='-_.~')}={quote(v, safe='-_.~')}" for k, v in sorted(parse_qsl(parts.query, keep_blank_values=True)))
        headers = "".join(f"{n}:{(self.headers.get(n) or '').strip()}\n" for n in names)
        canonical = "\n".join([self.command, parts.path, query, headers, ";".join(names), payload])
        stamp = self.headers.get("x-amz-date") or ""
        scope = f"{day}/{region}/{service}/aws4_request"
        to_sign = "\n".join(["AWS4-HMAC-SHA256", stamp, scope, hashlib.sha256(canonical.encode()).hexdigest()])
        signing = f"AWS4{SECRET}".encode()
        for part in (day, region, service, "aws4_request"):
            signing = hmac.new(signing, part.encode(), hashlib.sha256).digest()
        return hmac.compare_digest(hmac.new(signing, to_sign.encode(), hashlib.sha256).hexdigest(), fields.get("Signature", ""))

    def _handle(self):
        parts = urlsplit(self.path)
        body = self._body()
        if parts.path.startswith("/_"):
            return self._control(parts.path, body)
        query = dict(parse_qsl(parts.query, keep_blank_values=True))
        presigned = any(k.lower().startswith("x-amz-") for k in query)
        signed = self._signed(body)
        with lock:
            requests.append({"method": self.command, "path": unquote(parts.path), "query": sorted(query), "signed": signed, "presigned": presigned})
        if presigned or not signed:
            return self._reply(*_error("SignatureDoesNotMatch" if presigned else "AccessDenied", 403))
        segments = parts.path.lstrip("/").split("/", 1)
        if segments[0] != BUCKET:
            return self._reply(*_error("NoSuchBucket", 404))
        key = unquote(segments[1]) if len(segments) > 1 else ""
        if (self.command == "GET" and bool(key)) if failing["reads"] else self.command in ("PUT", "DELETE"):
            with lock:
                if failing["times"] > 0:
                    failing["times"] -= 1
                    self.close_connection = True
                    return
        if not key:
            if self.command == "GET" and query.get("list-type") == "2":
                return self._list(query)
            return self._reply(*_error("NotImplemented", 501))
        with lock:
            found = objects.get(key)
            if self.command in ("GET", "HEAD"):
                if found is None:
                    return self._reply(*_error("NoSuchKey", 404))
                return self._reply(200, found["data"], {"Content-Type": found["kind"], "ETag": f'"{found["etag"]}"', "Last-Modified": found["modified"]})
            if self.command == "DELETE":
                objects.pop(key, None)
                return self._reply(204)
            if self.command == "PUT":
                if self.headers.get("If-None-Match") == "*" and found is not None:
                    return self._reply(*_error("PreconditionFailed", 412))
                source = self.headers.get("x-amz-copy-source")
                if source:
                    bucket, _, from_key = unquote(source).lstrip("/").partition("/")
                    copied = objects.get(from_key) if bucket == BUCKET else None
                    if copied is None:
                        return self._reply(*_error("NoSuchKey", 404))
                    objects[key] = {**copied, "modified": _now()}
                    return self._reply(200, f"<CopyObjectResult><ETag>\"{copied['etag']}\"</ETag></CopyObjectResult>".encode())
                objects[key] = {"data": body, "kind": self.headers.get("Content-Type") or "application/octet-stream", "owner": KEY, "modified": _now(), "etag": hashlib.md5(body).hexdigest()}
                return self._reply(200, headers={"ETag": f'"{objects[key]["etag"]}"'})
        return self._reply(*_error("NotImplemented", 501))

    def _list(self, query: dict):
        prefix = query.get("prefix", "")
        start = int(query.get("continuation-token") or 0)
        with lock:
            keys = sorted(k for k in objects if k.startswith(prefix))
            page = keys[start : start + PAGE]
            items = []
            for k in page:
                o = objects[k]
                owner = f"<Owner><ID>{escape(o['owner'])}</ID><DisplayName>{escape(o['owner'])}</DisplayName></Owner>" if query.get("fetch-owner") == "true" else ""
                items.append(f"<Contents><Key>{escape(k)}</Key><LastModified>{o['modified']}</LastModified><ETag>&quot;{o['etag']}&quot;</ETag><Size>{len(o['data'])}</Size>{owner}<StorageClass>STANDARD</StorageClass></Contents>")
        more = start + PAGE < len(keys)
        token = f"<NextContinuationToken>{start + PAGE}</NextContinuationToken>" if more else ""
        body = f'<?xml version="1.0" encoding="UTF-8"?><ListBucketResult xmlns="{NS}"><Name>{BUCKET}</Name><Prefix>{escape(prefix)}</Prefix><KeyCount>{len(page)}</KeyCount><MaxKeys>{PAGE}</MaxKeys><IsTruncated>{"true" if more else "false"}</IsTruncated>{"".join(items)}{token}</ListBucketResult>'
        self._reply(200, body.encode(), {"Content-Type": "application/xml"})

    def _control(self, path: str, body: bytes):
        with lock:
            if path == "/_put":
                given = json.loads(body or b"{}")
                data = base64.b64decode(given["base64"]) if "base64" in given else str(given.get("text", "")).encode()
                objects[given["path"]] = {"data": data, "kind": given.get("kind") or "application/octet-stream", "owner": given.get("owner") or "nobody", "modified": given.get("modified") or _now(), "etag": hashlib.md5(data).hexdigest()}
                answer = {"ok": True}
            elif path == "/_drop":
                answer = {"ok": objects.pop(json.loads(body)["path"], None) is not None}
            elif path == "/_requests":
                answer = {"requests": requests}
            elif path == "/_objects":
                answer = {"objects": {k: len(o["data"]) for k, o in sorted(objects.items())}}
            elif path == "/_fail":
                given = json.loads(body or b"{}")
                failing.update(times=int(given.get("times", 1)), reads=bool(given.get("reads")))
                answer = {"ok": True}
            else:
                answer = {"error": "no such control"}
        self._reply(200, json.dumps(answer).encode(), {"Content-Type": "application/json"})

    do_GET = do_PUT = do_DELETE = do_HEAD = do_POST = _handle


def main():
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    print(json.dumps({"lake": server.server_address[1]}), flush=True)
    sys.stdin.read()
    server.shutdown()


if __name__ == "__main__":
    main()
