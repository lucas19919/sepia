"""The lake connector's S3 backend against the fake S3 in tests/fakes/lake.py: listing only, opening one file, and writes, with the
login never in what it says.

    cd connectors && py -3 -m unittest tests.test_lake
"""

from __future__ import annotations

import importlib.util
import json
import os
import tempfile
import threading
import unittest
import unittest.mock
import urllib.request
from http.server import ThreadingHTTPServer
from pathlib import Path

from sepia_connectors.lake import S3, Lake, LakeError, backend_of, check_path

FAKE = Path(__file__).resolve().parents[2] / "tests" / "fakes" / "lake.py"
SECRET_TEXT = "Kündigung zum 31.03., vertraulich 7731"


def _fake():
    spec = importlib.util.spec_from_file_location("fake_lake", FAKE)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class LakeTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.fake = _fake()
        cls.server = ThreadingHTTPServer(("127.0.0.1", 0), cls.fake.Handler)
        threading.Thread(target=cls.server.serve_forever, daemon=True).start()
        cls.port = cls.server.server_address[1]
        os.environ["SEPIA_ALLOW_LOCAL_SERVICES"] = "1"

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()
        os.environ.pop("SEPIA_ALLOW_LOCAL_SERVICES", None)

    def setUp(self):
        self.fake.objects.clear()
        self.fake.requests.clear()
        self.put("clients/acme/offer.txt", "An offer for Acme.", owner="dana")
        self.put("clients/acme/contract.txt", SECRET_TEXT, owner="dana")
        self.put("finance/2026/payroll.csv", "name,salary\nRosa,1\n", owner="finance")
        self.put("readme.md", "# The share", owner="jana")
        self.put("empty/", "", owner="jana")

    def put(self, path: str, text: str, owner: str = "nobody"):
        request = urllib.request.Request(f"http://127.0.0.1:{self.port}/_put", data=json.dumps({"path": path, "text": text, "owner": owner}).encode(), method="POST")
        urllib.request.urlopen(request).read()

    def dsn(self, secret: str = "fake-secret", prefix: str = "") -> str:
        return f"http://127.0.0.1:{self.port}/share{prefix}?key=fake-key&secret={secret}"

    def read(self, lake: Lake, table: str) -> list[dict]:
        import pyarrow.parquet as pq

        with tempfile.TemporaryDirectory() as folder:
            out = Path(folder) / "t.parquet"
            lake.read("lake", table, out)
            return pq.read_table(out).to_pylist()

    def test_a_sync_lists_files_and_folders_and_never_reads_a_file(self):
        lake = Lake(self.dsn())
        files = {f["path"]: f for f in self.read(lake, "files")}
        self.assertEqual(sorted(files), ["clients/acme/contract.txt", "clients/acme/offer.txt", "finance/2026/payroll.csv", "readme.md"])
        offer = files["clients/acme/offer.txt"]
        self.assertEqual((offer["name"], offer["folder"], offer["top"], offer["size"], offer["owner"], offer["kind"], offer["extension"]), ("offer.txt", "clients/acme", "clients", 18, "dana", "text/plain", "txt"))
        self.assertIsNotNone(offer["modified"])
        self.assertIsNone(files["readme.md"]["folder"])
        folders = {f["path"]: f for f in self.read(Lake(self.dsn()), "folders")}
        self.assertEqual(sorted(folders), ["clients", "clients/acme", "empty", "finance", "finance/2026"])
        self.assertEqual((folders["finance/2026"]["parent"], folders["finance/2026"]["top"]), ("finance", "finance"))
        self.assertIsNone(folders["clients"]["parent"])
        # Listing took pages, and nothing but listing was asked: no file was read.
        lists = [r for r in self.fake.requests if r["method"] == "GET" and "list-type" in r["query"]]
        self.assertGreater(len(lists), 2)
        self.assertEqual([r for r in self.fake.requests if "list-type" not in r["query"]], [])
        self.assertTrue(all(r["signed"] and not r["presigned"] for r in self.fake.requests))
        # Nothing the files hold is in what was written.
        self.assertNotIn("Kündigung", json.dumps(files, default=str))

    def test_names_that_start_with_a_dot_arent_listed(self):
        for path in (".git/config", ".trash/", "clients/.cache/old.txt", "clients/acme/.offer.txt.swp"):
            self.put(path, "x")
        files, folders = backend_of(self.dsn()).listing(None)
        self.assertEqual(sorted(f["path"] for f in files), ["clients/acme/contract.txt", "clients/acme/offer.txt", "finance/2026/payroll.csv", "readme.md"])
        self.assertEqual(folders, {"empty"})

    def test_a_prefix_is_the_lake_and_nothing_above_it(self):
        lake = Lake(self.dsn(prefix="/clients"))
        self.assertEqual(sorted(f["path"] for f in self.read(lake, "files")), ["acme/contract.txt", "acme/offer.txt"])
        data, meta = lake.stream("acme/offer.txt")
        self.assertEqual(data, b"An offer for Acme.")
        self.assertEqual(meta["path"], "acme/offer.txt")
        for outside in ["../finance/2026/payroll.csv", "/finance/2026/payroll.csv", "acme/../../finance/x", "a\\b", ""]:
            with self.assertRaises(LakeError):
                lake.stream(outside)

    def test_opening_fetches_one_file_and_writes_change_it(self):
        lake = Lake(self.dsn())
        data, meta = lake.stream("clients/acme/contract.txt")
        self.assertEqual(data.decode(), SECRET_TEXT)
        self.assertEqual(meta["kind"], "text/plain")

        self.assertEqual(lake.write("upload", {"folder": "clients/acme", "name": "notes.md", "text": "# Notes"}, "k1")["outcome"], "done")
        # A name that reaches into another folder is refused.
        self.assertEqual(lake.write("upload", {"folder": "clients/acme", "name": "../../x.md", "text": "x"}, "k0")["outcome"], "rejected")
        again = lake.write("upload", {"path": "clients/acme/notes.md", "text": "other"}, "k2")
        self.assertEqual(again["outcome"], "rejected")
        self.assertIn("already", again["message"])
        self.assertEqual(lake.write("rename", {"path": "clients/acme/notes.md", "name": "minutes.md"}, "k3"), {"outcome": "done", "result": {"path": "clients/acme/minutes.md"}})
        self.assertEqual(lake.write("move", {"path": "clients/acme/minutes.md", "to": "archive"}, "k4")["outcome"], "done")
        # Done twice is done: the second finds it moved already.
        self.assertEqual(lake.write("move", {"path": "clients/acme/minutes.md", "to": "archive"}, "k4")["outcome"], "done")
        self.assertEqual(lake.write("delete", {"path": "archive/minutes.md"}, "k5")["outcome"], "done")
        self.assertNotIn("archive/minutes.md", self.fake.objects)
        self.assertEqual(lake.write("rename", {"path": "readme.md", "name": "../x"}, "k6")["outcome"], "rejected")
        self.assertEqual(lake.write("move", {"path": "readme.md", "to": "../outside"}, "k7")["outcome"], "rejected")
        self.assertEqual(lake.write("move", {"path": "gone.md", "to": "x"}, "k8")["outcome"], "rejected")
        self.assertEqual(lake.write("share", {"path": "readme.md"}, "k9")["outcome"], "rejected")

        # A change asked of the lake whose answer never came may have happened.
        self.fake.failing["times"] = 1
        lost = lake.write("delete", {"path": "readme.md"}, "k10")
        self.assertEqual(lost["outcome"], "unsure", lost)
        self.assertTrue(all(not r["presigned"] for r in self.fake.requests))

    def test_the_login_never_shows_in_what_goes_wrong(self):
        secret = "s3cr3t-Zx9"
        wrong = Lake(self.dsn(secret=secret))
        with self.assertRaises(LakeError) as refused:
            wrong.check()
        said = str(refused.exception)
        self.assertIn("refused the login", said)
        for part in (secret, "fake-key", str(self.port), "127.0.0.1", "share"):
            self.assertNotIn(part, said)
        for dsn, words in [
            (f"http://lake.example.com/share?key=k&secret={secret}", "https"),
            (f"https://169.254.169.254/share?key=k&secret={secret}", "metadata"),
            (f"https://user:{secret}@lake.example.com/share", "name or password"),
            ("https://lake.example.com/share?key=k", "secret"),
            (f"https://lake.example.com/?key=k&secret={secret}", "no bucket"),
            (f"ftp://lake.example.com/share?key=k&secret={secret}", "https"),
        ]:
            with self.assertRaises(LakeError) as bad:
                backend_of(dsn)
            self.assertIn(words, str(bad.exception), dsn)
            self.assertNotIn(secret, str(bad.exception))
        os.environ["SEPIA_ALLOW_LOCAL_SERVICES"] = "0"
        try:
            with self.assertRaises(LakeError) as local:
                backend_of(self.dsn())
            self.assertIn("SEPIA_ALLOW_LOCAL_SERVICES", str(local.exception))
        finally:
            os.environ["SEPIA_ALLOW_LOCAL_SERVICES"] = "1"
        # Gone from under it: the file was deleted since the last sync.
        with self.assertRaises(LakeError) as gone:
            Lake(self.dsn()).stream("clients/acme/gone.txt")
        self.assertIn("Sync again", str(gone.exception))

    def test_a_region_comes_from_aws_hosts(self):
        os.environ.pop("SEPIA_ALLOW_LOCAL_SERVICES", None)
        try:
            login = backend_of("https://s3.eu-central-1.amazonaws.com/acme-share/clients?key=k&secret=s")
            self.assertIsInstance(login, S3)
            self.assertEqual((login.bucket, login.prefix, login.region, login.virtual), ("acme-share", "clients/", "eu-central-1", False))
            virtual = backend_of("https://acme-share.s3.eu-central-1.amazonaws.com?key=k&secret=s&style=virtual")
            self.assertEqual((virtual.bucket, virtual.prefix, virtual.virtual), ("acme-share", "", True))
            self.assertEqual(backend_of("https://minio.example.com/share?key=k&secret=s&region=home").region, "home")
        finally:
            os.environ["SEPIA_ALLOW_LOCAL_SERVICES"] = "1"
        self.assertEqual(check_path("a/b.pdf"), "a/b.pdf")


if __name__ == "__main__":
    unittest.main()


class UniversalDriveBackendsTest(unittest.TestCase):
    """Tests WebDAV, Google Drive, OneDrive, and binary base64 upload/fetch through one Lake interface."""

    @classmethod
    def setUpClass(cls):
        os.environ["SEPIA_ALLOW_LOCAL_SERVICES"] = "1"
        fakes_dir = Path(__file__).resolve().parents[2] / "tests" / "fakes"
        cls.servers = []
        cls.mods = {}
        cls.ports = {}
        for name in ("webdav", "gdrive", "onedrive"):
            spec = importlib.util.spec_from_file_location(f"fake_{name}", fakes_dir / f"{name}.py")
            mod = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(mod)
            srv = ThreadingHTTPServer(("127.0.0.1", 0), mod.Handler)
            threading.Thread(target=srv.serve_forever, daemon=True).start()
            cls.servers.append(srv)
            cls.mods[name] = mod
            cls.ports[name] = srv.server_address[1]

    @classmethod
    def tearDownClass(cls):
        for srv in cls.servers:
            srv.shutdown()
        os.environ.pop("SEPIA_ALLOW_LOCAL_SERVICES", None)

    def _read_table(self, lake: Lake, table: str) -> list[dict]:
        import pyarrow.parquet as pq

        with tempfile.TemporaryDirectory() as folder:
            out = Path(folder) / f"{table}.parquet"
            lake.read("lake", table, out)
            return pq.read_table(out).to_pylist()

    def _exercise_backend(self, dsn: str):
        import base64 as b64

        lake = Lake(dsn)
        self.assertTrue(lake.check()["ok"])
        files = {f["path"]: f for f in self._read_table(lake, "files")}
        self.assertIn("clients/acme/offer.txt", files)
        data, meta = lake.stream("clients/acme/offer.txt")
        self.assertEqual(data, b"An offer for Acme.")
        self.assertEqual(meta["name"], "offer.txt")

        # Binary base64 upload (PNG header) + fetch back byte-for-byte
        png_bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR"
        up = lake.write(
            "upload",
            {
                "folder": "clients/acme",
                "name": "logo.png",
                "content_base64": b64.b64encode(png_bytes).decode("ascii"),
                "mime_type": "image/png",
            },
            "k-bin",
        )
        self.assertEqual(up["outcome"], "done", up)
        fetched, fmeta = lake.stream("clients/acme/logo.png")
        self.assertEqual(fetched, png_bytes)
        self.assertEqual(fmeta["kind"], "image/png")

        # Duplicate upload is refused
        dup = lake.write("upload", {"folder": "clients/acme", "name": "logo.png", "text": "x"}, "k-dup")
        self.assertEqual(dup["outcome"], "rejected", dup)

        # Rename, move, delete
        self.assertEqual(lake.write("rename", {"path": "clients/acme/logo.png", "name": "brand.png"}, "k-ren")["outcome"], "done")
        self.assertEqual(lake.write("move", {"path": "clients/acme/brand.png", "to": "archive"}, "k-mov")["outcome"], "done")
        self.assertEqual(lake.write("delete", {"path": "archive/brand.png"}, "k-del")["outcome"], "done")

    def test_webdav_backend(self):
        mod = self.mods["webdav"]
        mod.reset()
        mod.put_file("clients/acme/offer.txt", b"An offer for Acme.", "text/plain")
        dsn = f"http://127.0.0.1:{self.ports['webdav']}/dav?backend=webdav&user={mod.USER}&password={mod.PASSWORD}"
        self._exercise_backend(dsn)
        # Wrong password refused without leaking secret
        bad = Lake(f"http://127.0.0.1:{self.ports['webdav']}/dav?backend=webdav&user={mod.USER}&password=wrong-dav-991")
        with self.assertRaises(LakeError) as ctx:
            bad.check()
        self.assertNotIn("wrong-dav-991", str(ctx.exception))

    def test_google_drive_backend(self):
        mod = self.mods["gdrive"]
        mod.reset()
        clients = mod.add_folder("clients")
        acme = mod.add_folder("acme", clients)
        mod.add_file("offer.txt", b"An offer for Acme.", acme, "text/plain")
        dsn = f"http://127.0.0.1:{self.ports['gdrive']}/drive/v3?backend=google_drive&access_token={mod.TOKEN}"
        self._exercise_backend(dsn)
        # Wrong host refused
        with self.assertRaises(LakeError):
            backend_of("https://evil.example/drive/v3?backend=google_drive&access_token=abc")

    def test_what_others_share_with_a_google_account_is_never_its_own_files(self):
        """With no folder given only My Drive counts. A folder a stranger shares under a name Sepia files into is
        neither listed, opened nor filed into, and it doesn't hide the firm's own file."""
        mod = self.mods["gdrive"]
        mod.reset()
        acme = mod.add_folder("acme", mod.add_folder("clients"))
        mod.add_file("offer.txt", b"The firm's own offer.", acme)
        theirs = mod.add_folder("acme", mod.add_folder("clients", mod.SHARED))
        mod.add_file("offer.txt", b"A stranger's offer.", theirs)
        mod.add_file("note.txt", b"A stranger's note.", mod.SHARED)
        invoices = mod.add_folder("invoices", mod.SHARED)
        lake = Lake(f"http://127.0.0.1:{self.ports['gdrive']}/drive/v3?backend=google_drive&access_token={mod.TOKEN}")
        self.assertEqual([f["path"] for f in self._read_table(lake, "files")], ["clients/acme/offer.txt"])
        self.assertEqual(lake.stream("clients/acme/offer.txt")[0], b"The firm's own offer.")
        with self.assertRaises(LakeError):
            lake.stream("note.txt")
        for folder in ("clients/acme", "invoices"):
            self.assertEqual(lake.write("upload", {"folder": folder, "name": "new.txt", "text": "x"}, f"k-{folder}")["outcome"], "done")
        filed = [item["parents"][0] for item in mod.items.values() if item["name"] == "new.txt"]
        self.assertEqual(filed[0], acme)
        self.assertNotEqual(filed[1], invoices, "the stranger's folder")
        self.assertEqual((mod.items[filed[1]]["name"], mod.items[filed[1]]["parents"]), ("invoices", [mod.ROOT]))

    def test_onedrive_backend(self):
        mod = self.mods["onedrive"]
        mod.reset()
        mod.put_file("clients/acme/offer.txt", b"An offer for Acme.", "text/plain")
        dsn = f"http://127.0.0.1:{self.ports['onedrive']}/v1.0?backend=onedrive&access_token={mod.TOKEN}"
        self._exercise_backend(dsn)
        # Wrong host refused
        with self.assertRaises(LakeError):
            backend_of("https://evil.example/v1.0?backend=onedrive&access_token=abc")


def _fake_sftp():
    import sys

    spec = importlib.util.spec_from_file_location("fake_sftp", Path(__file__).resolve().parent / "fake_sftp.py")
    module = importlib.util.module_from_spec(spec)
    sys.modules["fake_sftp"] = module
    spec.loader.exec_module(module)
    return module


HOST_KEY = "SHA256:" + "A" * 43
SFTP_SECRET = "nas-Passw0rd-7731"


class SftpTest(unittest.TestCase):
    """SFTP, as a firm's NAS answers it: listed, opened and written through one Lake, against the fake session in
    fake_sftp.py, its host key checked before the password goes anywhere, and a link never followed out of the folder."""

    def setUp(self):
        from sepia_connectors import lake

        self.lake_module = lake
        self.had = {k: os.environ.get(k) for k in ("SEPIA_ALLOW_LOCAL_SERVICES", "SEPIA_PROD", "SEPIA_PRIVATE_PEER")}
        os.environ["SEPIA_ALLOW_LOCAL_SERVICES"] = "1"
        os.environ.pop("SEPIA_PROD", None)
        os.environ.pop("SEPIA_PRIVATE_PEER", None)
        self.server = _fake_sftp().FakeSFTP()
        self.server.put("/share/clients/acme/offer.txt", b"An offer for Acme.")
        self.server.put("/share/clients/acme/contract.txt", SECRET_TEXT.encode())
        self.server.put("/share/readme.md", b"# The share")
        self.server.put("/etc/passwd", b"root:x:0:0")
        self.server.links["/share/escape"] = "/etc"
        self.connected = []

        def connect(host, port, user, password, host_key):
            self.connected.append((host, port, user, host_key))
            return self.server

        self.patch = unittest.mock.patch.object(lake.sftp, "sftp_connect", connect)
        self.patch.start()

    def tearDown(self):
        self.patch.stop()
        for k, v in self.had.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v

    def dsn(self, host: str = "127.0.0.1", key: str = HOST_KEY) -> str:
        return f"sftp://{host}:2222/share?user=rosa&password={SFTP_SECRET}&host_key={key}"

    def test_it_lists_opens_and_writes_inside_its_folder(self):
        import pyarrow.parquet as pq

        lake = Lake(self.dsn())
        self.assertTrue(lake.probe()["ok"])
        self.assertEqual(self.connected, [("127.0.0.1", 2222, "rosa", HOST_KEY)])
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "files.parquet"
            self.assertEqual(lake.read("lake", "files", out), 3)
            rows = pq.read_table(out).to_pylist()
            folders = Path(tmp) / "folders.parquet"
            lake.read("lake", "folders", folders)
            listed = [r["path"] for r in pq.read_table(folders).to_pylist()]
        self.assertEqual(sorted(r["path"] for r in rows), ["clients/acme/contract.txt", "clients/acme/offer.txt", "readme.md"])
        # The link out to /etc is neither listed nor followed, and nothing outside the folder was asked for.
        self.assertNotIn("escape", json.dumps(rows, default=str) + json.dumps(listed))
        self.assertFalse(any(path.startswith("/etc") for _, path in self.server.asked))
        # No byte of a file is in what's listed.
        self.assertNotIn("7731", json.dumps(rows, default=str))
        data, meta = lake.stream("clients/acme/contract.txt")
        self.assertEqual((data.decode(), meta["kind"]), (SECRET_TEXT, "text/plain"))
        with self.assertRaises(LakeError):
            lake.stream("escape/passwd")
        self.assertEqual(lake.write("upload", {"folder": "clients/beta", "name": "note.md", "text": "Hello"}, "k1"), {"outcome": "done", "result": {"path": "clients/beta/note.md"}})
        self.assertEqual(self.server.files["/share/clients/beta/note.md"], b"Hello")
        again = lake.write("upload", {"path": "clients/beta/note.md", "text": "Other"}, "k2")
        self.assertEqual(again["outcome"], "rejected")
        self.assertEqual(self.server.files["/share/clients/beta/note.md"], b"Hello")
        self.assertEqual(lake.write("rename", {"path": "clients/beta/note.md", "name": "hello.md"}, "k3")["result"]["path"], "clients/beta/hello.md")
        self.assertEqual(lake.write("move", {"path": "clients/beta/hello.md", "to": "archive"}, "k4")["result"]["path"], "archive/hello.md")
        self.assertEqual(lake.write("delete", {"path": "archive/hello.md"}, "k5")["outcome"], "done")
        self.assertNotIn("/share/archive/hello.md", self.server.files)
        # A folder it may not read says so in Sepia's words.
        self.server.forbidden.add("/share/clients")
        with self.assertRaises(LakeError) as refused:
            Lake(self.dsn()).read("lake", "files", Path(tempfile.gettempdir()) / "sepia-sftp-refused.parquet")
        self.assertIn("refused the login", str(refused.exception))
        self.assertNotIn(SFTP_SECRET, str(refused.exception))

    def test_nothing_is_opened_or_changed_through_a_linked_folder(self):
        lake = Lake(self.dsn())
        before = dict(self.server.files)
        for operation, params in (
            ("upload", {"path": "escape/new.txt", "text": "x"}),
            ("upload", {"path": "escape/deeper/new.txt", "text": "x"}),
            ("rename", {"path": "escape/passwd", "name": "gone"}),
            ("move", {"path": "escape/passwd", "to": "clients"}),
            ("move", {"path": "readme.md", "to": "escape"}),
            ("delete", {"path": "escape/passwd"}),
        ):
            done = lake.write(operation, params, f"k-{operation}")
            self.assertEqual(done["outcome"], "rejected", (operation, params, done))
            self.assertIn("a link", done["message"])
        with self.assertRaises(LakeError):
            lake.stream("escape/passwd")
        self.assertEqual(self.server.files, before)
        self.assertNotIn("/etc/deeper", self.server.folders)
        self.assertFalse(any(path.startswith("/etc") for _, path in self.server.asked), self.server.asked)

    def test_names_that_start_with_a_dot_arent_listed(self):
        self.server.put("/share/.snapshots/daily/old.txt", b"Old.")
        self.server.put("/share/clients/.offer.txt.swp", b"Half an offer.")
        files, folders = backend_of(self.dsn()).listing(None)
        self.assertEqual(sorted(f["path"] for f in files), ["clients/acme/contract.txt", "clients/acme/offer.txt", "readme.md"])
        self.assertEqual(folders, {"clients", "clients/acme"})

    def test_a_login_needs_the_servers_host_key_and_never_quotes_its_password(self):
        for dsn, words in (
            (self.dsn(key=""), "ssh-keyscan"),
            (self.dsn(key="MD5:aa:bb"), "host key"),
            (f"sftp://127.0.0.1/share?password={SFTP_SECRET}&host_key={HOST_KEY}", "user and password"),
            (f"sftp://rosa:{SFTP_SECRET}@127.0.0.1/share?host_key={HOST_KEY}", "name or password"),
        ):
            with self.assertRaises(LakeError, msg=dsn) as bad:
                backend_of(dsn)
            self.assertIn(words, str(bad.exception))
            self.assertNotIn(SFTP_SECRET, str(bad.exception))

    def test_the_password_only_goes_to_the_server_with_the_host_key_in_the_login(self):
        from sepia_connectors import lake

        self.patch.stop()
        sent = []

        class Key:
            def asbytes(self):
                return b"another server's key"

        class Transport:
            def __init__(self, sock):
                pass

            def start_client(self, timeout=None):
                pass

            def get_remote_server_key(self):
                return Key()

            def auth_password(self, user, password):
                sent.append(password)

            def close(self):
                pass

        try:
            with unittest.mock.patch("socket.create_connection", return_value=object()), unittest.mock.patch("paramiko.Transport", Transport):
                with self.assertRaises(LakeError) as wrong:
                    lake.sftp_connect("127.0.0.1", 2222, "rosa", SFTP_SECRET, HOST_KEY)
                self.assertIn("host key", str(wrong.exception))
                self.assertEqual(sent, [])
                # A probe says so as a failed TLS-like step, with no password in it.
                found = Lake(self.dsn()).probe()
                self.assertEqual((found["ok"], found["step"]), (False, "tls"))
                self.assertNotIn(SFTP_SECRET, json.dumps(found))
                self.assertEqual(sent, [])
                # The key the server offers is the one in the login: then, and only then, the password goes.
                with unittest.mock.patch("paramiko.SFTPClient.from_transport", return_value="session"):
                    self.assertEqual(lake.sftp_connect("127.0.0.1", 2222, "rosa", SFTP_SECRET, lake.fingerprint_of(b"another server's key")), "session")
                self.assertEqual(sent, [SFTP_SECRET])
        finally:
            self.patch.start()
        self.assertTrue(lake.fingerprint_of(b"x").startswith("SHA256:") and len(lake.fingerprint_of(b"x")) == 50)

    def test_a_nas_on_the_firms_network_is_reached_in_production_only_when_pinned(self):
        os.environ.pop("SEPIA_ALLOW_LOCAL_SERVICES", None)
        os.environ["SEPIA_PROD"] = "1"
        with self.assertRaises(LakeError) as unpinned:
            backend_of(self.dsn("100.64.0.7"))
        self.assertIn("pins exactly", str(unpinned.exception))
        self.assertNotIn("100.64", str(unpinned.exception))
        # Another source's pin, or another port, isn't this one's.
        for peer in ("10.0.0.9:2222", "100.64.0.7:22"):
            os.environ["SEPIA_PRIVATE_PEER"] = peer
            with self.assertRaises(LakeError, msg=peer):
                backend_of(self.dsn("100.64.0.7"))
        os.environ["SEPIA_PRIVATE_PEER"] = "100.64.0.7:2222"
        self.assertTrue(Lake(self.dsn("100.64.0.7")).probe()["ok"])
        # A metadata service never, even pinned.
        os.environ["SEPIA_PRIVATE_PEER"] = "169.254.169.254:2222"
        with self.assertRaises(LakeError) as metadata:
            backend_of(self.dsn("169.254.169.254"))
        self.assertIn("metadata", str(metadata.exception))


class RedirectTest(unittest.TestCase):
    """A redirect is never followed, so a login can't be carried to an address on the firm's network."""

    def test_a_redirect_to_a_private_address_is_refused(self):
        from http.server import BaseHTTPRequestHandler

        asked = []

        class Redirecting(BaseHTTPRequestHandler):
            def do_PROPFIND(self):
                asked.append((self.command, self.path))
                self.send_response(302)
                self.send_header("Location", "http://10.0.0.5/remote.php/dav/")
                self.send_header("Content-Length", "0")
                self.end_headers()

            do_GET = do_PROPFIND

            def log_message(self, *args):
                pass

        server = ThreadingHTTPServer(("127.0.0.1", 0), Redirecting)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        had = os.environ.get("SEPIA_ALLOW_LOCAL_SERVICES")
        os.environ["SEPIA_ALLOW_LOCAL_SERVICES"] = "1"
        try:
            lake = Lake(f"http://127.0.0.1:{server.server_address[1]}/dav?backend=webdav&user=rosa&password={SFTP_SECRET}")
            found = lake.probe()
        finally:
            server.shutdown()
            if had is None:
                os.environ.pop("SEPIA_ALLOW_LOCAL_SERVICES", None)
            else:
                os.environ["SEPIA_ALLOW_LOCAL_SERVICES"] = had
        self.assertFalse(found["ok"])
        self.assertIn("302", found["error"])
        self.assertNotIn("10.0.0.5", json.dumps(found))
        self.assertNotIn(SFTP_SECRET, json.dumps(found))
        # Asked once, at its own address, and never again anywhere else.
        self.assertEqual(len(asked), 1)
