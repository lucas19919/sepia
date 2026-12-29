"""S3-compatible object stores: AWS, MinIO, Wasabi, Cloudflare R2 and others, signed with AWS Signature V4."""

from __future__ import annotations

import datetime as dt
import hashlib
import hmac
import http.client
import re
from urllib.parse import quote
from xml.etree import ElementTree

from .common import (
    MOST_BYTES, EMPTY_SHA, ALREADY_THERE, GONE, LakeError, Unanswered, Address, _segments, _plain_key, kind_of,
    _moment, _connection, _read_capped, Backend, _xml, _all, _text,
)


class S3(Backend):
    def __init__(self, address: Address):
        self.address = address
        self.key = _plain_key(address.one("key"), "access key, as ?key=...")
        self.secret = _plain_key(address.one("secret"), "secret, as &secret=...")
        self.virtual = address.one("style").lower() == "virtual"
        segments = _segments(address.path, "folder")
        if self.virtual:
            self.bucket, prefix_parts = address.host.split(".", 1)[0], segments
        else:
            if not segments:
                raise LakeError("the login's address names no bucket. Put it after the host, such as https://s3.eu-central-1.amazonaws.com/BUCKET")
            self.bucket, prefix_parts = segments[0], segments[1:]
        if not re.fullmatch(r"[a-z0-9][a-z0-9.\-]{1,61}[a-z0-9]", self.bucket):
            raise LakeError("the bucket's name isn't one S3 allows: lower-case letters, digits, dots and dashes")
        self.prefix = "/".join(prefix_parts) + ("/" if prefix_parts else "")
        self.region = address.one("region") or _region_of(address.host)

    def _where(self, key: str | None) -> str:
        """The request's path: the bucket's, or an object's in it."""
        path = "" if self.virtual else f"/{self.bucket}"
        if key is not None:
            path += "/" + quote(key, safe="/~")
        return path or "/"

    def _host_header(self) -> str:
        default = 443 if self.address.scheme == "https" else 80
        return self.address.host if self.address.port in (None, default) else f"{self.address.host}:{self.address.port}"

    def _sign(self, method: str, path: str, query: list[tuple[str, str]], headers: dict[str, str], payload_sha: str) -> dict[str, str]:
        """Signs a request with AWS Signature Version 4, in its Authorization header."""
        now = dt.datetime.now(dt.timezone.utc)
        stamp, day = now.strftime("%Y%m%dT%H%M%SZ"), now.strftime("%Y%m%d")
        signed = {k.lower(): str(v).strip() for k, v in headers.items()}
        signed.update({"host": self._host_header(), "x-amz-date": stamp, "x-amz-content-sha256": payload_sha})
        names = sorted(signed)
        canonical_query = "&".join(f"{quote(k, safe='-_.~')}={quote(v, safe='-_.~')}" for k, v in sorted(query))
        canonical = "\n".join([method, path, canonical_query, "".join(f"{n}:{signed[n]}\n" for n in names), ";".join(names), payload_sha])
        scope = f"{day}/{self.region}/s3/aws4_request"
        to_sign = "\n".join(["AWS4-HMAC-SHA256", stamp, scope, hashlib.sha256(canonical.encode("utf-8")).hexdigest()])
        signing = f"AWS4{self.secret}".encode("utf-8")
        for part in (day, self.region, "s3", "aws4_request"):
            signing = hmac.new(signing, part.encode("utf-8"), hashlib.sha256).digest()
        signature = hmac.new(signing, to_sign.encode("utf-8"), hashlib.sha256).hexdigest()
        signed["authorization"] = f"AWS4-HMAC-SHA256 Credential={self.key}/{scope}, SignedHeaders={';'.join(names)}, Signature={signature}"
        return signed

    def _request(self, method: str, key: str | None = None, query: list[tuple[str, str]] | None = None, headers: dict | None = None, body: bytes = b"", most: int | None = None) -> tuple[int, dict, bytes]:
        query = query or []
        path = self._where(key)
        payload_sha = hashlib.sha256(body).hexdigest() if body else EMPTY_SHA
        signed = self._sign(method, path, query, headers or {}, payload_sha)
        target = path + ("?" + "&".join(f"{quote(k, safe='-_.~')}={quote(v, safe='-_.~')}" for k, v in query) if query else "")
        connection = _connection(self.address.scheme, self.address.host, self.address.port)
        try:
            connection.request(method, target, body=body or None, headers=signed)
            reply = connection.getresponse()
            return reply.status, {k.lower(): v for k, v in reply.getheaders()}, _read_capped(reply, most)
        except (OSError, http.client.HTTPException):
            raise Unanswered("the lake didn't answer. Check its address is right and that it can be reached from Sepia's server") from None
        finally:
            connection.close()

    def _refused(self, status: int, data: bytes, doing: str) -> LakeError:
        """What a reply that isn't a success says, by S3's code for it and never its words, which can name the bucket."""
        code = _code_of(data)
        if code in ("AccessDenied", "InvalidAccessKeyId", "SignatureDoesNotMatch", "AllAccessDisabled") or status in (401, 403):
            return LakeError(f"the lake refused the login ({code or status}) while {doing}. Check the access key and secret, and that the key may do this in the bucket")
        if code == "NoSuchBucket":
            return LakeError("the bucket in the login isn't there. Check its name in the address")
        if code == "NoSuchKey" or status == 404:
            return LakeError(f"there's no file at that path any more, so nothing happened while {doing}. Sync again to see what the lake holds now")
        if code == "PermanentRedirect" or status in (301, 307):
            return LakeError("the bucket is in another region than the address says. Use the region's own address, such as https://s3.eu-central-1.amazonaws.com")
        return LakeError(f"the lake answered {status}{f' ({code})' if code else ''} while {doing}. Try again, and check the lake is working")

    def check(self) -> None:
        status, _, data = self._request("GET", None, [("list-type", "2"), ("max-keys", "1")] + ([("prefix", self.prefix)] if self.prefix else []))
        if status != 200:
            raise self._refused(status, data, "listing the bucket")

    def listing(self, limit: int | None) -> tuple[list[dict], set[str]]:
        """Every object under the prefix, from ListObjectsV2, a thousand at a time."""
        files: list[dict] = []
        folders: set[str] = set()
        token: str | None = None
        while True:
            query = [("list-type", "2"), ("fetch-owner", "true"), ("max-keys", "1000")]
            if self.prefix:
                query.append(("prefix", self.prefix))
            if token:
                query.append(("continuation-token", token))
            status, _, data = self._request("GET", None, query)
            if status != 200:
                raise self._refused(status, data, "listing the bucket")
            root = _xml(data)
            for item in _all(root, "Contents"):
                key = _text(item, "Key") or ""
                if not key.startswith(self.prefix):
                    continue
                path = key[len(self.prefix):]
                # A name that starts with a dot is a program's own, as in the other file stores.
                if not path or any(part.startswith(".") for part in path.split("/")):
                    continue
                if path.endswith("/"):
                    if path.rstrip("/"):
                        folders.add(path.rstrip("/"))
                    continue
                files.append({
                    "path": path,
                    "size": int(_text(item, "Size") or 0),
                    "modified": _moment(_text(item, "LastModified")),
                    "etag": (_text(item, "ETag") or "").strip('"') or None,
                    "owner": _owner(item),
                })
                if limit is not None and len(files) >= limit:
                    return files, folders
            token = _text(root, "NextContinuationToken")
            if (_text(root, "IsTruncated") or "").lower() != "true" or not token:
                return files, folders

    def fetch(self, path: str) -> tuple[bytes, dict]:
        status, headers, data = self._request("GET", self.prefix + path, most=MOST_BYTES)
        if status != 200:
            raise self._refused(status, data, "opening the file")
        return data, {"kind": headers.get("content-type"), "etag": (headers.get("etag") or "").strip('"') or None}

    def _exists(self, path: str) -> bool:
        status, _, data = self._request("HEAD", self.prefix + path)
        if status == 200:
            return True
        if status == 404:
            return False
        raise self._refused(status, data, "looking for the file")

    def _delete(self, path: str) -> None:
        status, _, data = self._request("DELETE", self.prefix + path)
        if status not in (200, 204):
            raise self._refused(status, data, "deleting the file")

    def create(self, path: str, data: bytes | str, content_type: str | None = None) -> str:
        if self._exists(path):
            raise LakeError(ALREADY_THERE)
        payload = data.encode("utf-8") if isinstance(data, str) else bytes(data)
        self.changing = True
        status, _, body = self._request("PUT", self.prefix + path, headers={"content-type": content_type or kind_of(path), "if-none-match": "*"}, body=payload)
        if status == 412:
            raise LakeError(ALREADY_THERE)
        if status not in (200, 201):
            raise self._refused(status, body, "uploading the file")
        return path

    def relocate(self, path: str, target: str) -> str:
        here, there = self._exists(path), self._exists(target)
        if not here and there:
            # An earlier attempt got this far: it's moved.
            return target
        if not here:
            raise LakeError(GONE)
        if there:
            raise LakeError(ALREADY_THERE)
        self.changing = True
        copy_from = "/" + quote(f"{self.bucket}/{self.prefix}{path}", safe="/~")
        status, _, data = self._request("PUT", self.prefix + target, headers={"x-amz-copy-source": copy_from})
        # A copy can fail after its 200, with the error in the body.
        if status != 200 or _code_of(data):
            raise self._refused(status, data, "copying the file")
        try:
            self._delete(path)
        except LakeError as e:
            raise Unanswered(f"the file was copied to its new path, but the old one wasn't deleted: {e}") from None
        return target

    def remove(self, path: str) -> None:
        if not self._exists(path):
            return
        self.changing = True
        self._delete(path)


def _region_of(host: str) -> str:
    """AWS's region from its host, such as s3.eu-central-1.amazonaws.com. Other stores take any region."""
    found = re.search(r"s3[.-]([a-z]{2}-[a-z]+-[0-9])\.amazonaws\.com$", host)
    return found.group(1) if found else "us-east-1"


def _code_of(data: bytes) -> str | None:
    if not data or b"<Error" not in data[:4096]:
        return None
    try:
        code = _text(_xml(data), "Code")
    except LakeError:
        return None
    return code if code and re.fullmatch(r"[A-Za-z]{1,64}", code) else None


def _owner(item: ElementTree.Element) -> str | None:
    owner = item.find("Owner")
    if owner is None:
        return None
    return _text(owner, "DisplayName") or _text(owner, "ID")
