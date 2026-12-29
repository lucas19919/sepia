"""The backup destination connector: an SFTP server's password only goes to a server that shows the host key in the
login. ssh-keyscan, rclone and restic are stood in for, so nothing here reaches a server or needs them installed."""

from __future__ import annotations

import base64
import json
import subprocess
import unittest
from pathlib import Path
from unittest import mock

from sepia_connectors.lake.sftp import fingerprint_of
from sepia_connectors.restic import Restic, ResticError

SECRET = "backup-Passw0rd-5521"
KEY = b"\0\0\0\x0bssh-ed25519" + bytes(range(36))
OTHER = b"\0\0\0\x0bssh-ed25519" + bytes(36)
LOGIN = {"backend": "sftp", "host": "nas.example", "port": 2222, "path": "volume1/backups", "user": "backup", "password": SECRET, "host_key": fingerprint_of(KEY)}


class HostKey(unittest.TestCase):
    def setUp(self):
        self.shown = [KEY]
        self.ran: list[tuple[str, dict]] = []
        # What the known_hosts file rclone is given holds, read while restic runs.
        self.known = None
        patched = mock.patch("sepia_connectors.restic.subprocess.run", self.run_tool)
        patched.start()
        self.addCleanup(patched.stop)

    def run_tool(self, args, **given):
        env = given.get("env") or {}
        self.ran.append((args[0], env))
        out = b"[]"
        if args[0] == "ssh-keyscan":
            self.assertEqual(args[1:], ["-p", "2222", "nas.example"])
            lines = ["# nas.example:2222 SSH-2.0-OpenSSH_9.7", *(f"[nas.example]:2222 ssh-ed25519 {base64.b64encode(k).decode()}" for k in self.shown)]
            out = "\n".join(lines).encode()
        elif args[0] == "rclone":
            out = b"obscured"
        elif "RCLONE_CONFIG_SEPIA_KNOWN_HOSTS_FILE" in env:
            self.known = Path(env["RCLONE_CONFIG_SEPIA_KNOWN_HOSTS_FILE"]).read_text(encoding="utf-8")
        return subprocess.CompletedProcess(args, 0, out, b"")

    def refused(self, login: dict) -> str:
        with self.assertRaises(ResticError) as caught:
            Restic(json.dumps(login)).check()
        self.assertNotIn(SECRET, str(caught.exception))
        # The password went to nothing: not to rclone to hide it, nor to restic.
        self.assertNotIn("rclone", [name for name, _ in self.ran])
        self.assertNotIn("restic", [name for name, _ in self.ran])
        return str(caught.exception)

    def test_rclone_is_given_the_one_key_the_login_names(self):
        self.shown = [OTHER, KEY]
        self.assertTrue(Restic(json.dumps(LOGIN)).check()["ok"])
        self.assertEqual(self.known, f"[nas.example]:2222 ssh-ed25519 {base64.b64encode(KEY).decode()}\n")

    def test_a_server_that_shows_another_key_is_never_signed_in_to(self):
        for shown in ([OTHER], []):
            self.shown, self.ran = shown, []
            self.assertIn("host key", self.refused(LOGIN))

    def test_a_login_without_a_host_key_is_refused(self):
        for given in (None, "", "SHA256:short", "MD5:16:27:ac:a5"):
            self.ran = []
            self.assertIn("no host key", self.refused({**LOGIN, "host_key": given}))
            self.assertEqual(self.ran, [])

    def test_a_destination_that_isnt_sftp_needs_none(self):
        login = {"backend": "webdav", "url": "https://dav.example", "user": "backup", "password": SECRET}
        self.assertTrue(Restic(json.dumps(login)).check()["ok"])
        self.assertIsNone(self.known)
        self.assertNotIn("ssh-keyscan", [name for name, _ in self.ran])


if __name__ == "__main__":
    unittest.main()
