"""The contract every connector follows, and where a source's connector may reach.

    cd connectors && py -3 -m pytest tests/test_base.py
"""

from __future__ import annotations

import contextlib
import io
import json
import os
import socket
import ssl
import subprocess
import sys
import tempfile
import unittest
import urllib.error
from pathlib import Path
from unittest import mock

from sepia_connectors import base
from sepia_connectors.__main__ import CONNECTORS, _class, main
from sepia_connectors.base import VERBS, Connector, OwnError, reach, step_of

# The verbs each connector speaks, as the engine's registry (crates/core/src/connectors.rs) declares them. The
# worker's `connect` suite checks the registry against `verbs` too.
DECLARED = {
    "postgres": ["discover", "read_changes", "probe"],
    "stripe": ["discover", "read_changes", "write", "probe"],
    "salesforce": ["discover", "read_changes", "write", "probe"],
    "hubspot": ["discover", "read_changes", "probe"],
    "shopify": ["discover", "read_changes", "probe"],
    "jira": ["discover", "read_changes", "probe"],
    "mysql": ["discover", "read_changes", "probe"],
    "mssql": ["discover", "read_changes", "probe"],
    "snowflake": ["discover", "read_changes", "probe"],
    "rest": ["discover", "read_changes", "write", "probe"],
    "mail": ["discover", "read_changes", "write", "probe"],
    "files": ["discover", "read_changes", "probe"],
    "lake": ["discover", "read_changes", "stream", "write", "probe"],
    "webhook": ["discover", "read_changes", "write", "probe"],
    "restic": ["discover", "read_changes", "probe"],
}


@contextlib.contextmanager
def environment(**values):
    """Sets variables for one test and puts them back as they were."""
    had = {k: os.environ.get(k) for k in values}
    try:
        for k, v in values.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v
        yield
    finally:
        for k, v in had.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v


class Failing(Connector):
    """A connector whose check fails with the error it's given."""

    def __init__(self, error: Exception | None):
        self.error = error

    def check(self) -> dict:
        if self.error:
            raise self.error
        return {"ok": True, "read_only": True, "tables": 2}

    def discover(self):
        return []

    def read(self, schema, name, out):
        return 0


class Verbs(unittest.TestCase):
    def test_every_connector_speaks_the_verbs_its_manifest_declares(self):
        self.assertEqual(VERBS, ("discover", "read_changes", "stream", "watch", "write", "probe", "provision"))
        self.assertEqual(set(CONNECTORS), set(DECLARED))
        for name, spec in CONNECTORS.items():
            self.assertEqual(_class(*spec).verbs(), DECLARED[name], name)

    def test_the_verbs_command_says_them(self):
        printed = io.StringIO()
        with contextlib.redirect_stdout(printed):
            self.assertEqual(main(["verbs", "--connector", "lake"]), 0)
        said = json.loads(printed.getvalue())
        self.assertEqual((said["ok"], said["verbs"]), (True, DECLARED["lake"]))
        self.assertEqual(said["contract"]["verbs"], DECLARED["lake"])
        self.assertEqual(said["contract"]["incremental"], False)

    def test_watch_and_provision_are_declared_and_refused_until_something_runs_them(self):
        quiet = Failing(None)
        for verb, args in (("watch", ()), ("provision", ({},)), ("stream", ("a.txt",))):
            with self.assertRaises(OwnError, msg=verb):
                getattr(quiet, verb)(*args)


class Probe(unittest.TestCase):
    def test_a_probe_that_works_says_each_step(self):
        found = Failing(None).probe()
        self.assertTrue(found["ok"])
        self.assertEqual([s["step"] for s in found["steps"]], ["reach", "tls", "sign_in", "read", "write"])
        # A read-only login can't write, and says how to fix that.
        self.assertEqual(found["steps"][-1]["ok"], False)
        self.assertIn("may write", found["steps"][-1]["fix"])

    def test_a_probe_that_fails_says_which_step_and_a_plain_fix(self):
        for error, step in (
            (ConnectionRefusedError(111, "refused"), "reach"),
            (socket.gaierror(-2, "Name or service not known"), "reach"),
            (ssl.SSLCertVerificationError(1, "certificate verify failed"), "tls"),
            (OwnError("the lake refused the login (403) while listing the bucket"), "sign_in"),
            (OwnError("the lake's address is on a private network, and in production a source reaches one only once an admin pins exactly that host and port for it"), "reach"),
            (OwnError("the SFTP server's host key isn't the one in the login"), "tls"),
            (ValueError("a table it couldn't read"), "read"),
        ):
            found = Failing(error).probe()
            self.assertFalse(found["ok"], error)
            self.assertEqual((found["step"], step_of(error)), (step, step), error)
            self.assertEqual(found["fix"], base.FIXES[step])
            self.assertEqual(found["steps"][-1], {"step": step, "ok": False, "fix": base.FIXES[step]})
            self.assertTrue(all(s["ok"] for s in found["steps"][:-1]))

    def test_no_secret_reaches_a_probes_error(self):
        # A library's error that quotes the login says only its kind.
        secret = "hunter2-SECRET-9931"
        found = Failing(RuntimeError(f"could not sign in as rosa with password {secret}")).probe()
        self.assertNotIn(secret, json.dumps(found))
        self.assertEqual(found["error"], "RuntimeError")
        # Through the command line, against a lake that isn't there, the login's key and secret never come back.
        closed = socket.socket()
        closed.bind(("127.0.0.1", 0))
        port = closed.getsockname()[1]
        closed.close()
        with environment(SEPIA_ALLOW_LOCAL_SERVICES="1", PROBE_DSN=f"http://127.0.0.1:{port}/share?key=AKIA-{secret}&secret={secret}"):
            printed = io.StringIO()
            with contextlib.redirect_stdout(printed), mock.patch.object(base, "sleep"):
                self.assertEqual(main(["probe", "--connector", "lake", "--dsn-env", "PROBE_DSN"]), 1)
            said = json.loads(printed.getvalue())
            # `check` is the same probe.
            printed = io.StringIO()
            with contextlib.redirect_stdout(printed):
                main(["check", "--connector", "lake", "--dsn-env", "PROBE_DSN"])
        self.assertEqual((said["ok"], said["step"]), (False, "reach"))
        self.assertEqual(json.loads(printed.getvalue())["step"], "reach")
        self.assertNotIn(secret, json.dumps(said) + printed.getvalue())
        self.assertNotIn(str(port), said["fix"])


class Reach(unittest.TestCase):
    def test_a_metadata_service_is_never_reached_even_pinned(self):
        for production in ("1", "0"):
            with environment(SEPIA_PROD=production, SEPIA_PRIVATE_PEER="169.254.169.254:80", SEPIA_ALLOW_LOCAL_SERVICES="1"):
                for host in ("169.254.169.254", "metadata.google.internal", "100.100.100.200", "[fe80::1]", "::ffff:169.254.169.254",
                             # The same address as an IPv6 one that a network turns back into it.
                             "64:ff9b::a9fe:a9fe", "64:ff9b:1::a9fe:a9fe", "2002:a9fe:a9fe::1"):
                    with self.assertRaises(OwnError, msg=host) as refused:
                        reach(host, 80)
                    self.assertIn("metadata", str(refused.exception))

    def test_a_private_host_in_production_needs_its_own_pin(self):
        with environment(SEPIA_PROD="1", SEPIA_PRIVATE_PEER=None):
            for host in ("100.64.0.7", "10.0.0.5", "192.168.1.20", "fd12::7", "64:ff9b::a00:5", "2002:c0a8:114::1"):
                with self.assertRaises(OwnError, msg=host) as refused:
                    reach(host, 22)
                self.assertIn("pins exactly", str(refused.exception))
                self.assertNotIn(host, str(refused.exception))
        # Pinned for this source: that host and port, and no other.
        with environment(SEPIA_PROD="1", SEPIA_PRIVATE_PEER="100.64.0.7:22"):
            self.assertTrue(reach("100.64.0.7", 22))
            for host, port in (("100.64.0.7", 2222), ("100.64.0.8", 22), ("10.0.0.5", 22)):
                with self.assertRaises(OwnError, msg=f"{host}:{port}"):
                    reach(host, port)
        # Another source's pin is another source's: the worker only ever passes this source's own.
        with environment(SEPIA_PROD="1", SEPIA_PRIVATE_PEER="10.0.0.9:22"):
            with self.assertRaises(OwnError):
                reach("100.64.0.7", 22)
        # A name that resolves to a private address is held to the same rule.
        with environment(SEPIA_PROD="1", SEPIA_PRIVATE_PEER=None), mock.patch.object(socket, "getaddrinfo", return_value=[(0, 0, 0, "", ("100.64.0.7", 22))]):
            with self.assertRaises(OwnError):
                reach("nas.tailnet.ts.net", 22)
        with environment(SEPIA_PROD="1", SEPIA_PRIVATE_PEER="nas.tailnet.ts.net:22"), mock.patch.object(socket, "getaddrinfo", return_value=[(0, 0, 0, "", ("100.64.0.7", 22))]):
            self.assertTrue(reach("NAS.tailnet.ts.net", 22))

    def test_outside_production_the_firms_network_is_reached_as_before(self):
        with environment(SEPIA_PROD=None, SEPIA_PRIVATE_PEER=None, SEPIA_ALLOW_LOCAL_SERVICES=None):
            self.assertTrue(reach("10.0.0.5", 5432))
            self.assertTrue(reach("93.184.216.34", 443))
            with self.assertRaises(OwnError) as local:
                reach("127.0.0.1", 9000)
            self.assertIn("SEPIA_ALLOW_LOCAL_SERVICES", str(local.exception))
        with environment(SEPIA_ALLOW_LOCAL_SERVICES="1"):
            self.assertTrue(reach("localhost", 9000) is not None)

    def test_every_connector_that_asks_a_web_api_keeps_to_the_same_rule_on_this_machine(self):
        for connector, login in (("stripe", "http://localhost:9000?key=sk_test_x"), ("salesforce", "http://127.0.0.1:9000?access_token=x")):
            with self.subTest(connector=connector):
                with environment(SEPIA_ALLOW_LOCAL_SERVICES=None), self.assertRaises(OwnError) as refused:
                    _class(*CONNECTORS[connector])(login)
                self.assertIn("SEPIA_ALLOW_LOCAL_SERVICES", str(refused.exception))
                with environment(SEPIA_ALLOW_LOCAL_SERVICES="1"):
                    _class(*CONNECTORS[connector])(login)

    def test_only_web_addresses_are_opened(self):
        with tempfile.TemporaryDirectory() as folder:
            held = Path(folder) / "held.txt"
            held.write_text("nobody reads this", encoding="utf-8")
            for address in (held.as_uri(), "data:text/plain,hello", "ftp://127.0.0.1/held.txt"):
                with self.subTest(address=address), self.assertRaises(urllib.error.URLError):
                    base.OPENER.open(address, timeout=5)

    def test_rate_limiter_paces_burst_and_backoff_parses_http_date(self):
        waits = []
        with mock.patch.object(base, "sleep", side_effect=waits.append), mock.patch.object(base.time, "monotonic", return_value=100.0):
            lim = base.RateLimiter(rate_per_second=10.0, burst=2)
            self.assertEqual(lim.acquire(), 0.0)
            self.assertEqual(lim.acquire(), 0.0)
            # Third call exceeds burst of 2 and paces by 0.1s.
            self.assertAlmostEqual(lim.acquire(), 0.1, places=5)
            # The next waits behind it.
            self.assertAlmostEqual(lim.acquire(), 0.2, places=5)
        self.assertEqual(len(waits), 2)

        from datetime import datetime, timedelta, timezone
        future_hdr = base.email.utils.format_datetime(datetime.now(timezone.utc) + timedelta(seconds=12), usegmt=True)
        wait = base.backoff(0, future_hdr, longest_wait=60.0)
        self.assertTrue(5.0 <= wait <= 15.0, f"expected ~12s from HTTP-date Retry-After, got {wait}")
        self.assertEqual(base.backoff(0, "999", longest_wait=30.0), 30.0)

    def test_a_connectors_pace_carries_over_from_one_operation_to_the_next(self):
        from sepia_connectors.rest import Declared

        with mock.patch.dict(base._PACES, clear=True):
            first, second = (Declared("https://api.example/v1", {}) for _ in range(2))
            self.assertIs(first.limiter(), second.limiter())
            for call in (lambda c: c.write("add", {}, "k"), lambda c: list(c._records("things"))):
                connector = Declared("https://api.example/v1", {"rest": {"entities": {"things": {"path": "/things"}}}, "operations": {"add": {"rest": {"path": "/things"}}}})
                paced = mock.Mock(wraps=connector.limiter())
                with mock.patch.object(connector, "limiter", return_value=paced), mock.patch.object(base, "sleep"), mock.patch("urllib.request.OpenerDirector.open", side_effect=OSError):
                    try:
                        call(connector)
                    except base.OwnError:
                        pass
                self.assertTrue(paced.acquire.called)

    def test_every_connector_declares_contract(self):
        for name, spec in CONNECTORS.items():
            cls = _class(*spec)
            contract = cls.contract()
            self.assertEqual(contract["verbs"], cls.verbs(), name)
            self.assertIsInstance(contract["incremental"], bool, name)
            self.assertGreaterEqual(contract["max_attempts"], 1, name)


if __name__ == "__main__":
    unittest.main()


class Served(unittest.TestCase):
    """`serve`, as the worker keeps one process for a source: an operation's stdin comes with its request, the answer is
    what its own process would have printed, and a line that isn't a request ends the process without a word."""

    def setUp(self):
        env = {**os.environ, "PYTHONPATH": str(Path(__file__).resolve().parents[1]), "SEPIA_SOURCE_SERVED_DSN": "ftp://not-a-lake"}
        self.served = subprocess.Popen([sys.executable, "-m", "sepia_connectors", "serve"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                       stderr=subprocess.PIPE, text=True, env=env)

    def tearDown(self):
        if self.served.poll() is None:
            self.served.kill()
        self.served.communicate(timeout=60)

    def ask(self, args: list[str], given: str = "") -> dict:
        self.served.stdin.write(json.dumps({"args": args, "input": given}) + "\n")
        self.served.stdin.flush()
        return json.loads(self.served.stdout.readline())

    def test_a_write_reads_its_request_from_the_line_it_came_in(self):
        write = ["write", "--connector", "lake", "--dsn-env", "SEPIA_SOURCE_SERVED_DSN"]
        request = json.dumps({"operation": "delete", "params": {"path": "a.txt"}, "key": "k-1"})
        read = json.loads(self.ask(write, request)["out"].splitlines()[-1])
        self.assertEqual(read["outcome"], "rejected")
        self.assertIn("LakeError", read["message"], "the request was read, and the login refused")
        self.assertNotIn("not-a-lake", read["message"])
        unread = json.loads(self.ask(write)["out"].splitlines()[-1])
        self.assertIn("JSONDecodeError", unread["message"], "with nothing given, there was nothing to read")
        verbs = self.ask(["verbs", "--connector", "lake"])
        self.assertEqual(verbs["code"], 0)
        self.assertIn("stream", json.loads(verbs["out"])["verbs"])

    def test_an_operation_says_its_still_going_at_most_every_few_seconds(self):
        said = []
        self.addCleanup(base.telling, None)
        with mock.patch.object(base.time, "monotonic", return_value=100.0) as clock:
            base.telling(said.append)
            for clock.return_value, told in ((101.0, 0), (104.0, 0), (105.0, 1), (109.0, 1), (110.5, 2)):
                base.still_going()
                self.assertEqual(len(said), told, clock.return_value)
        # Each try at a web API is one, so a service that asks Sepia to wait isn't taken for one that hangs.
        base.telling(said.append)
        with mock.patch.object(base, "SAY_EVERY", 0), mock.patch.object(base, "sleep"), mock.patch.object(base.OPENER, "open", side_effect=ConnectionRefusedError):
            said.clear()
            with self.assertRaises(base.Unreachable):
                base.call("http://127.0.0.1:9/")
        self.assertEqual(said, [{}] * base.ATTEMPTS)

    def test_a_process_ends_once_it_answered_whatever_a_library_left_going(self):
        # What Python runs as it ends stands for Arrow's threads, which it could wait on forever.
        left = "import atexit, runpy, sys, time; atexit.register(time.sleep, 600); sys.argv[0] = 'sepia_connectors'; runpy.run_module('sepia_connectors', run_name='__main__')"
        env = {**os.environ, "PYTHONPATH": str(Path(__file__).resolve().parents[1])}
        done = subprocess.run([sys.executable, "-c", left, "verbs", "--connector", "lake"], capture_output=True, text=True, env=env, timeout=60)
        self.assertEqual((done.returncode, json.loads(done.stdout)["ok"]), (0, True), done.stderr)
        served = subprocess.run([sys.executable, "-c", left, "serve"], input="not a request\n", capture_output=True, text=True, env=env, timeout=60)
        self.assertEqual((served.returncode, served.stdout), (2, ""), served.stderr)

    def test_a_line_that_isnt_a_request_ends_the_process(self):
        self.served.stdin.write("not a request\n")
        self.served.stdin.flush()
        self.assertEqual(self.served.wait(timeout=60), 2)
        self.assertEqual(self.served.stdout.read(), "")
