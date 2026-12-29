"""A fake SFTP server's session, in memory, standing in for paramiko's `SFTPClient` in the lake's SFTP tests: a folder
tree of files and folders, with a symbolic link that points out of it, and every call it was asked kept in `asked`.

A link among a path's folders is followed, as a server does, so `asked` says where a call ended up.

It answers as paramiko does: `FileNotFoundError` for a path that isn't there, `PermissionError` for one it may not
touch, and `OSError` for a file it won't replace.
"""

from __future__ import annotations

import io
import stat
from dataclasses import dataclass


@dataclass
class Attributes:
    filename: str
    st_mode: int
    st_size: int
    st_mtime: int


class _Handle(io.BytesIO):
    def __init__(self, server: "FakeSFTP", path: str, writing: bool):
        super().__init__(b"" if writing else server.files[path])
        self.server, self.path, self.writing = server, path, writing

    def close(self):
        if self.writing and not self.closed:
            self.server.files[self.path] = self.getvalue()
            self.server.times[self.path] = 1_766_000_000
        super().close()


class FakeSFTP:
    def __init__(self):
        self.files: dict[str, bytes] = {}
        self.times: dict[str, int] = {}
        self.folders: set[str] = {"/share"}
        self.links: dict[str, str] = {}
        self.forbidden: set[str] = set()
        self.asked: list[tuple[str, str]] = []

    def put(self, path: str, data: bytes):
        self.files[path] = data
        self.times[path] = 1_765_000_000
        parent = path.rsplit("/", 1)[0]
        while parent and parent not in self.folders:
            self.folders.add(parent)
            parent = parent.rsplit("/", 1)[0]

    def _at(self, call: str, path: str) -> str:
        """Where a path is once any link among its folders is followed."""
        for link, target in self.links.items():
            if path.startswith(f"{link}/"):
                path = target + path[len(link):]
        self.asked.append((call, path))
        if path in self.forbidden:
            raise PermissionError(13, "Permission denied")
        return path

    def lstat(self, path: str) -> Attributes:
        path = self._at("lstat", path)
        name = path.rsplit("/", 1)[-1]
        if path in self.links:
            return Attributes(name, stat.S_IFLNK | 0o777, 0, 0)
        if path in self.folders:
            return Attributes(name, stat.S_IFDIR | 0o755, 0, 0)
        if path in self.files:
            return Attributes(name, stat.S_IFREG | 0o644, len(self.files[path]), self.times[path])
        raise FileNotFoundError(2, "No such file")

    stat = lstat

    def listdir_attr(self, path: str) -> list[Attributes]:
        path = self._at("listdir_attr", path)
        if path not in self.folders:
            raise FileNotFoundError(2, "No such file")
        names = {p.rsplit("/", 1)[-1] for p in [*self.files, *self.folders, *self.links] if p.rsplit("/", 1)[0] == path and p != path}
        return [self.lstat(f"{path}/{n}") for n in sorted(names)]

    def open(self, path: str, mode: str = "r"):
        path = self._at("open", path)
        writing = "x" in mode or "w" in mode
        if writing:
            if path in self.files:
                raise OSError("Failure")
            if path.rsplit("/", 1)[0] not in self.folders:
                raise FileNotFoundError(2, "No such file")
            return _Handle(self, path, True)
        if path not in self.files:
            raise FileNotFoundError(2, "No such file")
        return _Handle(self, path, False)

    def mkdir(self, path: str):
        path = self._at("mkdir", path)
        self.folders.add(path)

    def rename(self, old: str, new: str):
        old, new = self._at("rename", old), self._at("rename", new)
        if new in self.files:
            raise OSError("Failure")
        if old not in self.files:
            raise FileNotFoundError(2, "No such file")
        self.files[new] = self.files.pop(old)
        self.times[new] = self.times.pop(old)

    def remove(self, path: str):
        path = self._at("remove", path)
        if path not in self.files:
            raise FileNotFoundError(2, "No such file")
        del self.files[path]
