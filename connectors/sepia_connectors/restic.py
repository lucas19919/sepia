"""A backup destination: where Sepia's Backups sends its encrypted archives with restic, through
rclone, to an S3-compatible bucket, an SFTP server or a WebDAV folder. The engine makes, sends, checks and thins out
backups itself (crates/engine/src/backups); this connector reads what a destination keeps, as one table, `snapshots`,
with each backup's id, when it was made and its file's name, and never a byte of a backup.

The login is the JSON Backups seals for the destination: its backend (`s3`, `sftp` or `webdav`), where it is, and how
to sign in. Its restic password is the recovery key's public half, given as SEPIA_BACKUP_RECIPIENT, which isn't secret:
what's in a backup opens only with the key file's private half, which never reaches Sepia.

Nothing it says quotes the login or what restic said.
"""

import json
import os
import subprocess
import tempfile
from pathlib import Path

from .base import Column, Connector, Entity, OwnError


class ResticError(OwnError):
    pass


def _env(login: dict, password: str) -> tuple[dict, str]:
    """rclone's and restic's own variables for a destination, so nothing goes on a command line."""
    env = {"RCLONE_CONFIG_SEPIA_TYPE": login.get("backend", "")}
    backend = login.get("backend")
    if backend == "s3":
        env.update(
            RCLONE_CONFIG_SEPIA_PROVIDER="Other",
            RCLONE_CONFIG_SEPIA_ENDPOINT=login["endpoint"],
            RCLONE_CONFIG_SEPIA_REGION=login.get("region") or "us-east-1",
            RCLONE_CONFIG_SEPIA_ACCESS_KEY_ID=login["key"],
            RCLONE_CONFIG_SEPIA_SECRET_ACCESS_KEY=login["secret"],
            RCLONE_CONFIG_SEPIA_FORCE_PATH_STYLE="true",
        )
        path = login["bucket"] + (f"/{login['prefix']}" if login.get("prefix") else "")
    elif backend in ("sftp", "webdav"):
        obscured = subprocess.run(["rclone", "obscure", "-"], input=login["password"].encode(), capture_output=True, check=False)
        if obscured.returncode != 0:
            raise ResticError("rclone isn't installed where Sepia runs, so the destination can't be read")
        if backend == "sftp":
            env.update(RCLONE_CONFIG_SEPIA_HOST=login["host"], RCLONE_CONFIG_SEPIA_PORT=str(login["port"]), RCLONE_CONFIG_SEPIA_USER=login["user"])
            path = login.get("path") or ""
        else:
            env.update(RCLONE_CONFIG_SEPIA_URL=login["url"], RCLONE_CONFIG_SEPIA_VENDOR="other", RCLONE_CONFIG_SEPIA_USER=login["user"])
            path = ""
        env["RCLONE_CONFIG_SEPIA_PASS"] = obscured.stdout.decode().strip()
    else:
        raise ResticError("the login isn't one Backups sealed: add the destination again in Backups")
    env.update(RESTIC_REPOSITORY=f"rclone:sepia:{path}", RESTIC_PASSWORD=password)
    return env, path


class Restic(Connector):
    def __init__(self, dsn: str):
        try:
            self.login = json.loads(dsn)
        except ValueError:
            raise ResticError("the login isn't one Backups sealed: add the destination again in Backups") from None
        if not isinstance(self.login, dict):
            raise ResticError("the login isn't one Backups sealed: add the destination again in Backups")
        self.password = os.environ.get("SEPIA_BACKUP_RECIPIENT", "")

    def _restic(self, *args: str) -> bytes:
        env, _ = _env(self.login, self.password)
        with tempfile.TemporaryDirectory() as cache:
            try:
                done = subprocess.run(["restic", *args, "--cache-dir", cache], env={**os.environ, **env}, capture_output=True, check=False, timeout=600)
            except FileNotFoundError:
                raise ResticError("restic isn't installed where Sepia runs, so the destination can't be read") from None
            except subprocess.TimeoutExpired:
                raise ResticError("the destination didn't answer in time") from None
        if done.returncode != 0:
            raise ResticError("the destination couldn't be read with its login: check it in Backups")
        return done.stdout

    def check(self) -> dict:
        self._restic("cat", "config")
        return {"ok": True, "read_only": True}

    def discover(self) -> list[Entity]:
        return [
            Entity(
                schema="restic",
                name="snapshots",
                columns=[Column("id", "text", False), Column("time", "timestamp", False), Column("file", "text", True)],
                keys=["id"],
            )
        ]

    def read(self, schema: str, name: str, out: Path) -> int:
        if (schema, name) != ("restic", "snapshots"):
            raise LookupError(f"a destination has only restic.snapshots, not {schema}.{name}")
        said = json.loads(self._restic("snapshots", "--json", "--tag", "sepia") or b"[]")
        rows = [{"id": s.get("id"), "time": s.get("time"), "file": (s.get("paths") or [None])[0]} for s in said]
        import pyarrow as pa
        import pyarrow.parquet as pq

        pq.write_table(pa.Table.from_pylist(rows, schema=pa.schema([("id", pa.string()), ("time", pa.string()), ("file", pa.string())])), out)
        return len(rows)
