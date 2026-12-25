"""The file-store (lake) connector: where a firm keeps its files: a sync lists it, and one file is read at a time.

A file store sits behind one `Backend` interface: list what it holds, fetch one file,
and create, move or rename, and remove a file. Currently supports S3-compatible object stores (AWS, MinIO, Wasabi,
Cloudflare R2, and others); WebDAV, SFTP, Google Drive and OneDrive backends live beside it. A firm's own NAS, on
Tailscale, WireGuard or its LAN, is reached over WebDAV or SFTP, and in production only once an admin has pinned its
host and port for the source (`base.reach`).

A sync lists the store and writes two tables, each a row per item, with no byte of any file in either:

    lake.files     path, name, folder, top, size, kind, extension, modified, owner, etag
    lake.folders   path, name, parent, top

`path` is where a file or folder is, below the login's folder, written with `/`, and it's each table's key. `folder` is
the folder a file is in, and `parent` the folder a folder is in, both empty at the top. `top` is the folder at the top
that a file or folder is under, so a model can raise everything in one folder, such as `top == 'finance'`.

A file's contents are fetched (`fetch`) when the outbox worker reads it for search, which can be turned off, and when
someone opens it through Sepia's guard: one file at a time and never more than 25 MB. Nothing here makes a link that reaches the store without Sepia, and nothing passes one on. Writes are
actions through the outbox: `upload`, `move`, `rename` and `delete`, each of one file.

The login, `SEPIA_SOURCE_<SOURCE>_DSN` or sealed in Build's Sources:

    https://s3.eu-central-1.amazonaws.com/acme-share?key=AKIA...&secret=...
    https://s3.eu-central-1.amazonaws.com/acme-share/clients?key=...&secret=...&region=eu-central-1
    https://acme-share.s3.eu-central-1.amazonaws.com?key=...&secret=...&style=virtual
    http://127.0.0.1:9000/share?key=...&secret=...        # this machine only, with SEPIA_ALLOW_LOCAL_SERVICES=1
    sftp://nas.tailnet.ts.net:22/share?user=...&password=...&host_key=SHA256:...    # the server's key, checked first

A login only goes to the host in it, over https. Requests don't follow redirects, so a reply can't send them anywhere
else. Nothing here says the login, the store's address or what a file holds: an error says what went wrong in Sepia's
own words, and what to fix, and never repeats what the store said, which can name a file.

The connector and the choice of backend are here. What every backend shares is in `common`, and each kind of store in
its own module: `s3`, `webdav`, `sftp`, and `drives` for Google Drive and OneDrive.
"""

from __future__ import annotations

import base64
import posixpath
from pathlib import Path

from ..base import Column, Connector, Entity
# What the rest of Sepia and the tests use from the lake, from wherever it now lives.
from .common import (  # noqa: F401
    MOST_BYTES, TABLES, Backend, LakeError, Unanswered, _as_lake_error, _top, check_name, check_path, kind_of, read_address,
)
from .drives import GoogleDrive, OneDrive
from .s3 import S3
from .sftp import SFTP, fingerprint_of, sftp_connect  # noqa: F401
from .webdav import WebDAV


def backend_of(dsn: str) -> "Backend":
    """The file store a login names: S3-compatible, WebDAV, Google Drive, or OneDrive."""
    address = read_address(dsn)
    backend = address.one("backend").lower()
    if address.scheme == "sftp" or backend == "sftp":
        if address.scheme != "sftp":
            raise LakeError("an SFTP login is the server's sftp:// address, such as sftp://nas.example:22/share?user=...&password=...&host_key=SHA256:...")
        return SFTP(address)
    if backend == "webdav" or (address.one("user") and address.one("password") and not backend):
        return WebDAV(address)
    if backend == "google_drive" or (not backend and address.host.endswith("googleapis.com") and (address.one("access_token") or address.one("refresh_token"))):
        return GoogleDrive(address)
    if backend == "onedrive" or (not backend and address.host.endswith("graph.microsoft.com") and (address.one("access_token") or address.one("refresh_token"))):
        return OneDrive(address)
    if backend == "s3" or address.one("key") or address.one("secret"):
        return S3(address)
    raise LakeError("the login names no supported file store: give an S3 bucket (?key=...&secret=...), WebDAV (?backend=webdav&user=...&password=...), Google Drive, or OneDrive login")


class Lake(Connector):
    def __init__(self, dsn: str, profile: dict | None = None):
        self.backend = backend_of(dsn)
        self._listed: tuple[list[dict], set[str]] | None = None
        self._totals: dict[str, int | None] = {}

    def _listing(self) -> tuple[list[dict], set[str]]:
        if self._listed is None:
            with _as_lake_error():
                self._listed = self.backend.listing(self.limit)
        return self._listed

    def _rows(self, table: str) -> list[dict]:
        files, folders = self._listing()
        if table == "files":
            out = []
            for item in files:
                path = item["path"]
                name = posixpath.basename(path)
                ext = posixpath.splitext(name)[1].lower().lstrip(".") or None
                out.append({
                    "path": path, "name": name, "folder": posixpath.dirname(path) or None, "top": _top(path), "size": item["size"],
                    "kind": item.get("kind") or kind_of(name), "extension": ext, "modified": item["modified"], "owner": item.get("owner"),
                    "etag": item.get("etag"),
                })
            return out
        every = set(folders)
        for item in files:
            parent = posixpath.dirname(item["path"])
            while parent:
                every.add(parent)
                parent = posixpath.dirname(parent)
        return [{"path": p, "name": posixpath.basename(p), "parent": posixpath.dirname(p) or None, "top": p.split("/", 1)[0]} for p in sorted(every)]

    def check(self) -> dict:
        with _as_lake_error():
            self.backend.check()
        # Sepia lists and opens; whether the login may write is only known when an action writes.
        return {"ok": True, "read_only": None, "tables": len(TABLES)}

    def discover(self) -> list[Entity]:
        return [Entity("lake", name, [Column(n, t, nullable) for n, t, nullable in columns], ["path"]) for name, columns in TABLES.items()]

    def read(self, schema: str, name: str, out: Path) -> int:
        if schema != "lake" or name not in TABLES:
            raise LakeError(f"{schema}.{name} isn't a table of the lake. It has lake.files and lake.folders")
        from ..base import arrow_type
        import pyarrow as pa
        import pyarrow.parquet as pq

        rows = self._rows(name)
        if self.limit is not None:
            rows = rows[: self.limit]
        columns = TABLES[name]
        table = pa.table({n: pa.array([r[n] for r in rows], arrow_type(t)) for n, t, _ in columns})
        out.parent.mkdir(parents=True, exist_ok=True)
        pq.write_table(table, out, compression="zstd")
        self._totals[name] = len(rows) if self.limit is None or len(rows) < self.limit else None
        return len(rows)

    def total(self, entity: Entity, rows: int) -> int | None:
        return self._totals.get(entity.name, super().total(entity, rows))

    # Opening one file, for Sepia's guard

    def stream(self, path: str) -> tuple[bytes, dict]:
        """One file's bytes, as Sepia opens it for someone the guard has let through. Never more than 25 MB."""
        path = check_path(path)
        with _as_lake_error():
            data, meta = self.backend.fetch(path)
        name = posixpath.basename(path)
        kind = (meta.get("kind") or "").split(";")[0].strip().lower()
        if not kind or kind in ("binary/octet-stream", "application/octet-stream"):
            kind = kind_of(name)
        return data, {"path": path, "name": name, "kind": kind, "size": len(data), "etag": meta.get("etag")}

    # Changing it, from the outbox

    def write(self, operation: str, params: dict, key: str) -> dict:
        self.backend.changing = False
        try:
            if operation == "upload":
                # Into a folder, by name, as Drive's action gives it, or at a path.
                if params.get("folder") is not None:
                    path = check_path(f"{str(params.get('folder')).strip('/')}/{check_name(params.get('name'), 'new file name')}")
                else:
                    path = check_path(params.get("path"))
                b64 = params.get("content_base64")
                if b64 is not None and str(b64).strip():
                    raw_b64 = str(b64).strip()
                    if len(raw_b64) > (MOST_BYTES * 4 // 3) + 64:
                        return {"outcome": "rejected", "message": "the file is larger than 25 MB, which is the most Sepia uploads"}
                    try:
                        payload = base64.b64decode(raw_b64, validate=True)
                    except ValueError:
                        return {"outcome": "rejected", "message": "the uploaded file bytes aren't valid base64"}
                    mime = str(params.get("mime_type") or "").strip() or kind_of(path)
                else:
                    payload = str(params.get("text") or "").encode("utf-8")
                    mime = str(params.get("mime_type") or "").strip() or kind_of(path)
                if len(payload) > MOST_BYTES:
                    return {"outcome": "rejected", "message": "the file is larger than 25 MB, which is the most Sepia uploads"}
                return {"outcome": "done", "result": {"path": self.backend.create(path, payload, mime)}}
            if operation in ("move", "rename"):
                path = check_path(params.get("path"))
                folder, name = posixpath.dirname(path), posixpath.basename(path)
                if operation == "rename":
                    name = check_name(params.get("name"), "new name")
                else:
                    folder = str(params.get("to") or "").strip().strip("/")
                    if folder:
                        check_path(folder, "folder it goes to")
                target = check_path(f"{folder}/{name}" if folder else name, "new path")
                if target == path:
                    return {"outcome": "done", "result": {"path": path}}
                return {"outcome": "done", "result": {"path": self.backend.relocate(path, target)}}
            if operation == "delete":
                path = check_path(params.get("path"))
                self.backend.remove(path)
                return {"outcome": "done", "result": {"path": path}}
            return {"outcome": "rejected", "message": f"the lake has no operation `{operation}`. It has upload, move, rename and delete"}
        except Unanswered as e:
            # Asked to change something and no answer came: only a person can tell whether it happened.
            return {"outcome": "unsure" if self.backend.changing else "rejected", "message": str(e)}
        except LakeError as e:
            # The lake said no, so nothing changed.
            return {"outcome": "rejected", "message": str(e)}
