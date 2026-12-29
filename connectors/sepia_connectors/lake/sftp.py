"""SFTP: a folder on a server such as a firm's NAS, reached only after its host key is checked."""

from __future__ import annotations

import base64
import datetime as dt
import hashlib
import hmac
import posixpath
import re
import stat

from ..base import reach, still_going
from .common import MOST_BYTES, TIMEOUT, ALREADY_THERE, GONE, LakeError, Unanswered, Address, _segments, Backend, MOST_ENTRIES, DEEPEST


def fingerprint_of(key: bytes) -> str:
    """A server's host key as OpenSSH prints it: `SHA256:` and the key's SHA-256 in base64, unpadded."""
    return "SHA256:" + base64.b64encode(hashlib.sha256(key).digest()).decode("ascii").rstrip("=")


def sftp_connect(host: str, port: int, user: str, password: str, host_key: str):
    """Opens an SFTP session with paramiko, to the address `reach` checked, after checking the server's host key is
    the one in the login, so the password never goes to a server that only claims the name. A test replaces this."""
    import socket

    import paramiko

    found = reach(host, port, "the SFTP server")
    target = str(found[0]) if found else host
    try:
        sock = socket.create_connection((target, port), timeout=TIMEOUT)
    except OSError:
        raise Unanswered("the SFTP server didn't answer. Check its host and port, and that it can be reached from Sepia's server") from None
    transport = paramiko.Transport(sock)
    try:
        transport.start_client(timeout=TIMEOUT)
        offered = fingerprint_of(transport.get_remote_server_key().asbytes())
        if not hmac.compare_digest(offered, host_key):
            raise LakeError("the SFTP server's host key isn't the one in the login, so nothing was sent to it. Check the host key with whoever runs the server")
        try:
            transport.auth_password(user, password)
        except paramiko.AuthenticationException:
            raise LakeError("the lake refused the login. Check the SFTP user and password") from None
        return paramiko.SFTPClient.from_transport(transport)
    except LakeError:
        transport.close()
        raise
    except (OSError, paramiko.SSHException, EOFError):
        transport.close()
        raise Unanswered("the SFTP server didn't answer. Check its host and port, and that it can be reached from Sepia's server") from None


class SFTP(Backend):
    """A folder on an SFTP server, such as a firm's NAS. Its host key is checked before the login is sent, a symbolic
    link is never followed out of the folder, and a file is never replaced."""

    def __init__(self, address: Address):
        self.address = address
        self.user = address.one("user")
        self.password = address.one("password")
        self.host_key = address.one("host_key")
        if not self.user or not self.password:
            raise LakeError("the SFTP login needs both user and password")
        if any(ord(c) < 32 for c in self.user + self.password):
            raise LakeError("the SFTP login holds characters it can't")
        if not re.fullmatch(r"SHA256:[A-Za-z0-9+/]{43}", self.host_key):
            raise LakeError(
                "the SFTP login needs the server's host key, as SHA256:..., which `ssh-keyscan HOST | ssh-keygen -lf -` or the NAS's SSH settings show. Check it with whoever runs the server"
            )
        parts = _segments(address.path, "folder")
        self.root = "/" + "/".join(parts) if parts else ""
        self._client = None

    def _sftp(self):
        if self._client is None:
            self._client = sftp_connect(self.address.host, self.address.port or 22, self.user, self.password, self.host_key)
        return self._client

    def _full(self, rel: str) -> str:
        rel = rel.strip("/")
        if not self.root:
            return rel or "."
        return f"{self.root}/{rel}" if rel else self.root

    def _ask(self, doing: str, work):
        """Runs one request, with what the server said kept out: a missing path is `None`, anything else is said in
        Sepia's words."""
        try:
            return work(self._sftp())
        except (LakeError, Unanswered):
            raise
        except FileNotFoundError:
            return None
        except PermissionError:
            raise LakeError(f"the lake refused the login while {doing}. Check the SFTP user may do this in the folder") from None
        except OSError:
            raise Unanswered(f"the SFTP server didn't answer while {doing}. Check it can be reached from Sepia's server") from None

    def check(self) -> None:
        found = self._ask("listing the folder", lambda c: c.stat(self._full("")))
        if found is None or not stat.S_ISDIR(found.st_mode or 0):
            raise LakeError("the folder in the login isn't there. Check its path after the host")

    def listing(self, limit: int | None) -> tuple[list[dict], set[str]]:
        files: list[dict] = []
        folders: set[str] = set()
        queue: list[tuple[str, int]] = [("", 0)]
        seen = 0
        while queue:
            still_going()
            folder, depth = queue.pop(0)
            entries = self._ask("listing the folder", lambda c: c.listdir_attr(self._full(folder))) or []
            for entry in sorted(entries, key=lambda e: e.filename):
                name = entry.filename
                # A name that starts with a dot is the server's or a program's own, as in the other file stores.
                if name.startswith(".") or "/" in name or not name.isprintable():
                    continue
                rel = f"{folder}/{name}" if folder else name
                mode = entry.st_mode or 0
                # A link could point anywhere on the server, so it isn't listed or followed.
                if stat.S_ISLNK(mode):
                    continue
                seen += 1
                if seen > MOST_ENTRIES:
                    raise LakeError(f"the SFTP folder holds more than {MOST_ENTRIES} files and folders")
                if stat.S_ISDIR(mode):
                    folders.add(rel)
                    if depth < DEEPEST:
                        queue.append((rel, depth + 1))
                elif stat.S_ISREG(mode):
                    modified = dt.datetime.fromtimestamp(entry.st_mtime, dt.timezone.utc).replace(tzinfo=None) if entry.st_mtime else None
                    files.append({"path": rel, "size": entry.st_size, "modified": modified, "owner": None, "etag": f"{entry.st_mtime}-{entry.st_size}"})
                    if limit is not None and len(files) >= limit:
                        return files, folders
        return files, folders

    def _no_links(self, path: str) -> None:
        """Refuses a path with a symbolic link among its folders. The server would follow it out of the folder the login
        names, to open or change a file somewhere else."""
        folder = ""
        for part in path.strip("/").split("/")[:-1]:
            folder = f"{folder}/{part}" if folder else part
            found = self._ask("looking for the folder", lambda c: c.lstat(self._full(folder)))
            if found is None:
                return
            if stat.S_ISLNK(found.st_mode or 0):
                raise LakeError("one of the folders in that path is a link, which Sepia never follows. Use the folder it points to, if it's in the login's folder")

    def fetch(self, path: str) -> tuple[bytes, dict]:
        self._no_links(path)
        full = self._full(path)

        def read(c):
            found = c.lstat(full)
            if not stat.S_ISREG(found.st_mode or 0):
                raise FileNotFoundError
            if (found.st_size or 0) > MOST_BYTES:
                raise LakeError(f"the file is larger than {MOST_BYTES // (1024 * 1024)} MB, which is the most Sepia opens")
            with c.open(full, "rb") as handle:
                data = handle.read(MOST_BYTES + 1)
            if len(data) > MOST_BYTES:
                raise LakeError(f"the file is larger than {MOST_BYTES // (1024 * 1024)} MB, which is the most Sepia opens")
            return data

        data = self._ask("opening the file", read)
        if data is None:
            raise LakeError(GONE)
        return data, {"kind": None, "etag": None}

    def _exists(self, path: str) -> bool:
        self._no_links(path)
        return self._ask("looking for the file", lambda c: c.lstat(self._full(path))) is not None

    def _ensure_dirs(self, folder: str) -> None:
        acc = ""
        for part in [p for p in folder.strip("/").split("/") if p]:
            acc = f"{acc}/{part}" if acc else part
            if self._ask("looking for the folder", lambda c: c.lstat(self._full(acc))) is None:
                self.changing = True
                self._ask("creating the folder", lambda c: c.mkdir(self._full(acc)))

    def create(self, path: str, data: bytes | str, content_type: str | None = None) -> str:
        if self._exists(path):
            raise LakeError(ALREADY_THERE)
        parent = posixpath.dirname(path)
        if parent:
            self._ensure_dirs(parent)
        payload = data.encode("utf-8") if isinstance(data, str) else bytes(data)
        self.changing = True

        def write(c):
            # `x`: the server refuses if a file appeared there meanwhile, so one is never replaced.
            with c.open(self._full(path), "xb") as handle:
                handle.write(payload)
            return True

        # If the server says no after this, whether the file was written isn't known, so it counts as unsure.
        self._ask("uploading the file", write)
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
        # SFTP's rename refuses a target that's there, so a file is never replaced.
        done = self._ask("moving the file", lambda c: c.rename(self._full(path), self._full(target)) or True)
        if done is None:
            raise LakeError(GONE)
        return target

    def remove(self, path: str) -> None:
        self._no_links(path)
        self.changing = True
        self._ask("deleting the file", lambda c: c.remove(self._full(path)))
