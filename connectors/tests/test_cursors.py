"""Reading by what changed and OAuth refresh, against the fakes in tests/fakes: Stripe's events
and `created[gte]`, Salesforce's `SystemModstamp`, Gmail's `historyId` and Microsoft 365's delta links. A second read
gets only what changed, a cursor the system no longer knows falls back to a whole read, a rotated refresh token comes
back for the worker to seal and never shows in an error or on stderr, and a busy system is asked again after a wait.

    cd connectors && py -3 -m unittest tests.test_cursors
"""

from __future__ import annotations

import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import threading
import unittest
import urllib.request
from http.server import ThreadingHTTPServer
from pathlib import Path
from unittest import mock

from sepia_connectors import base
from sepia_connectors.base import CursorExpired, OAuth, Unreachable, backoff
from sepia_connectors.gmail import Gmail
from sepia_connectors.m365 import M365
from sepia_connectors.mail import MailError
from sepia_connectors.rest import RestError
from sepia_connectors.salesforce import Salesforce
from sepia_connectors.stripe import Stripe, domain_of

FAKES = Path(__file__).resolve().parents[2] / "tests" / "fakes"
CONNECTORS = Path(__file__).resolve().parents[1]
PROFILE = {"connector": "mailbox", "type": "mail", "operations": {}}


def _load(name: str):
    spec = importlib.util.spec_from_file_location(f"fake_{name}_cursors", FAKES / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _post(port: int, path: str, body) -> dict:
    request = urllib.request.Request(f"http://127.0.0.1:{port}{path}", data=json.dumps(body).encode(), method="POST")
    with urllib.request.urlopen(request) as reply:
        return json.loads(reply.read() or b"{}")


def _get(port: int, path: str):
    with urllib.request.urlopen(f"http://127.0.0.1:{port}{path}") as reply:
        return json.loads(reply.read())


def _rows(out: Path) -> list[dict]:
    import pyarrow.parquet as pq

    return pq.read_table(out).to_pylist()


class Waits:
    """Stands in for `base.sleep`, keeping the waits rather than waiting."""

    def __enter__(self):
        self.waits: list[float] = []
        self.patch = mock.patch.object(base, "sleep", self.waits.append)
        self.patch.start()
        return self

    def __exit__(self, *exc):
        self.patch.stop()


class Fresh(unittest.TestCase):
    """Each test starts with no access token held from another, as a new process would, and may reach the fakes on this
    machine, as only a setting where Sepia runs allows."""

    def setUp(self):
        allowed = mock.patch.dict(os.environ, SEPIA_ALLOW_LOCAL_SERVICES="1")
        allowed.start()
        self.addCleanup(allowed.stop)
        base._ACCESS.clear()
        base._ROTATED.clear()
        self.folder = Path(tempfile.mkdtemp())

    def out(self, name: str = "t") -> Path:
        return self.folder / f"{name}.parquet"


class StripeChanges(Fresh):
    @classmethod
    def setUpClass(cls):
        cls.port = _load("apis").serve()["stripe"]

    def setUp(self):
        super().setUp()
        _post(self.port, "/_reset", {})
        _post(self.port, "/_put", {"customers": [
            {"id": "cus_1", "name": "Kessler Bau", "email": "Anna@Kessler-Bau.de", "created": 1767225601},
            {"id": "cus_2", "name": "Vogt Design", "email": "hi@vogt.example", "created": 1767225602},
            {"id": "cus_3", "name": "Brandt", "email": "not an address", "created": 1767225603},
        ]})
        self.stripe = Stripe(f"http://127.0.0.1:{self.port}?key=sk_test_fake")

    def test_a_second_read_gets_only_what_changed_and_an_expired_cursor_reads_whole(self):
        first = self.stripe.read_changes("v1", "customers", self.out(), "created", None)
        self.assertEqual((first.rows, first.whole, first.expired), (3, True, False))
        mark = json.loads(first.cursor)
        self.assertTrue(mark["event"].startswith("evt_"), first.cursor)
        self.assertEqual(mark["created"], 1767225603)
        domains = {r["id"]: r["email_domain"] for r in _rows(self.out())}
        self.assertEqual(domains, {"cus_1": "kessler-bau.de", "cus_2": "vogt.example", "cus_3": None})

        # Nothing changed: nothing is read, and the cursor stays.
        idle = self.stripe.read_changes("v1", "customers", self.out(), "created", first.cursor)
        self.assertEqual((idle.rows, idle.whole), (0, False))
        self.assertEqual(json.loads(idle.cursor)["event"], mark["event"])

        # One customer changes and another is added: only those two are read, each as it is now, and an invoice's
        # event isn't a customer's.
        urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:{self.port}/v1/customers/cus_2", data=b"email=billing%40vogt.example", method="POST",
                                                      headers={"Authorization": "Bearer sk_test_fake"})).read()
        urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:{self.port}/v1/customers", data=b"name=Neu&email=a%40neu.example", method="POST",
                                                      headers={"Authorization": "Bearer sk_test_fake"})).read()
        _post(self.port, "/_put", {"invoices": [{"id": "in_9", "customer": "cus_1"}]})
        second = self.stripe.read_changes("v1", "customers", self.out(), "created", idle.cursor)
        self.assertEqual((second.rows, second.whole, second.expired), (2, False, False))
        rows = _rows(self.out())
        self.assertEqual([r["name"] for r in rows], ["Vogt Design", "Neu"])
        self.assertEqual(rows[0]["email"], "billing@vogt.example")
        self.assertEqual(rows[0]["email_domain"], "vogt.example")
        self.assertNotEqual(json.loads(second.cursor)["event"], mark["event"])

        # Stripe keeps events for thirty days. Once the cursor's is gone, the table is read whole, and says so.
        _post(self.port, "/_forget_events", {})
        again = self.stripe.read_changes("v1", "customers", self.out(), "created", second.cursor)
        self.assertEqual((again.rows, again.whole, again.expired), (4, True, True))

        # A cursor this connector didn't write is treated as expired, too.
        odd = self.stripe.read_changes("v1", "customers", self.out(), "created", "evt_1; DROP")
        self.assertEqual((odd.rows, odd.whole, odd.expired), (4, True, True))

    def test_a_key_that_cant_read_events_reads_what_was_created_since(self):
        restricted = Stripe(f"http://127.0.0.1:{self.port}?key=rk_test_fake")
        first = restricted.read_changes("v1", "customers", self.out(), "created", None)
        self.assertEqual(json.loads(first.cursor), {"event": None, "created": 1767225603})
        _post(self.port, "/_put", {"customers": [{"id": "cus_4", "name": "Later", "created": 1767230000}]})
        second = restricted.read_changes("v1", "customers", self.out(), "created", first.cursor)
        # From the newest creation time on: the newest it had, read again, and the new one.
        self.assertEqual(sorted(r["id"] for r in _rows(self.out())), ["cus_3", "cus_4"])
        self.assertEqual(json.loads(second.cursor)["created"], 1767230000)

    def test_only_created_is_tracked(self):
        with self.assertRaises(RestError) as caught:
            self.stripe.read_changes("v1", "customers", self.out(), "balance", None)
        self.assertIn("created", str(caught.exception))

    def test_a_busy_stripe_is_asked_again_after_a_wait(self):
        _post(self.port, "/_busy", {"times": 2})
        with Waits() as waited:
            self.assertEqual(self.stripe.read("v1", "customers", self.out()), 3)
        # Stripe's fake asks for no wait at all with Retry-After: 0, and that's what's waited.
        self.assertEqual(waited.waits, [0.0, 0.0])
        self.assertEqual(_get(self.port, "/_seen")["turned_away"], 2)

    def test_domains(self):
        self.assertEqual(domain_of(" Ines@Example.CO.uk "), "example.co.uk")
        self.assertIsNone(domain_of("a@b@c.de"))
        self.assertIsNone(domain_of("a@localhost"))
        self.assertIsNone(domain_of(None))


class SalesforceChanges(Fresh):
    @classmethod
    def setUpClass(cls):
        cls.port = _load("apis").serve()["salesforce"]

    def setUp(self):
        super().setUp()
        _post(self.port, "/_reset", {})
        self.login = f"http://127.0.0.1:{self.port}?refresh_token=fake-refresh-token&client_id=fake-client&client_secret=fake-secret"
        for name in ("Ada", "Bea", "Cem"):
            urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:{self.port}/services/data/v60.0/sobjects/Contact", data=json.dumps({"LastName": name}).encode(),
                                                          method="POST", headers={"Authorization": "Bearer fake-access-token", "Content-Type": "application/json"})).read()

    def test_a_second_read_gets_only_what_changed_since_its_systemmodstamp(self):
        sf = Salesforce(self.login)
        first = sf.read_changes("sobjects", "Contact", self.out(), "SystemModstamp", None)
        self.assertEqual((first.rows, first.whole), (3, True))
        self.assertRegex(first.cursor, r"^2026-01-01T00:00:0\d\.000Z$")

        idle = sf.read_changes("sobjects", "Contact", self.out(), "SystemModstamp", first.cursor)
        self.assertEqual((idle.rows, idle.whole, idle.cursor), (0, False, first.cursor))

        contacts = {r["LastName"]: r["Id"] for r in self._whole(sf)}
        self.assertEqual(sf.write("set_contact_email", {"contact_id": contacts["Bea"], "email": "bea@example.com"}, "k1")["outcome"], "done")
        second = sf.read_changes("sobjects", "Contact", self.out(), "SystemModstamp", first.cursor)
        self.assertEqual((second.rows, second.whole), (1, False))
        self.assertEqual(_rows(self.out())[0]["Email"], "bea@example.com")
        self.assertGreater(second.cursor, first.cursor)

        # A cursor this connector didn't write reads the table whole.
        odd = sf.read_changes("sobjects", "Contact", self.out(), "SystemModstamp", "2026-01-01 OR Id != null")
        self.assertEqual((odd.rows, odd.whole, odd.expired), (3, True, True))
        with self.assertRaises(RestError):
            sf.read_changes("sobjects", "Contact", self.out(), "LastName", None)

    def _whole(self, sf) -> list[dict]:
        out = self.out("whole")
        sf.read("sobjects", "Contact", out)
        return _rows(out)

    def test_a_rotated_refresh_token_is_used_and_handed_on_and_an_expired_access_token_is_renewed(self):
        _post(self.port, "/_rotate", {"on": True})
        sf = Salesforce(self.login)
        self.assertEqual(sf.read("sobjects", "Contact", self.out()), 3)
        rotated = base.rotated()
        self.assertTrue(rotated and rotated.startswith("rotated-refresh-"), rotated)
        self.assertIsNone(base.rotated(), "it's handed on once")
        # The access token runs out: the rotated refresh token gets another, and the old one would be refused.
        _post(self.port, "/_expire_access", {})
        self.assertEqual(sf.read("sobjects", "Contact", self.out()), 3)
        self.assertEqual(_get(self.port, "/_seen")["exchanges"], 2)
        stale = Salesforce(self.login)
        with self.assertRaises(Exception) as caught:
            stale.check()
        for secret in _get(self.port, "/_seen")["every_refresh"] + ["fake-secret"]:
            self.assertNotIn(secret, str(caught.exception))


class ThroughTheCommandLine(Fresh):
    """As the worker runs a connector: the rotated token comes back in the answer, as `rotated`, and nowhere else, and
    a served process goes on with it."""

    @classmethod
    def setUpClass(cls):
        cls.port = _load("apis").serve()["salesforce"]

    def setUp(self):
        super().setUp()
        _post(self.port, "/_reset", {})
        _post(self.port, "/_rotate", {"on": True})
        self.env = {**os.environ, "PYTHONPATH": str(CONNECTORS),
                    "SEPIA_SOURCE_CRM_DSN": f"http://127.0.0.1:{self.port}?refresh_token=fake-refresh-token&client_id=fake-client&client_secret=fake-secret"}

    def secrets(self) -> list[str]:
        return _get(self.port, "/_seen")["every_refresh"] + ["fake-secret"]

    def test_a_served_process_hands_on_each_rotation_and_keeps_going(self):
        args = ["--connector", "salesforce", "--dsn-env", "SEPIA_SOURCE_CRM_DSN"]
        served = subprocess.Popen([sys.executable, "-m", "sepia_connectors", "serve"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                  text=True, env=self.env)

        told = []

        def ask(operation: str) -> tuple[dict, str]:
            served.stdin.write(json.dumps({"args": [operation, *args]}) + "\n")
            served.stdin.flush()
            while "code" not in (answer := json.loads(served.stdout.readline())):
                told.append(answer)
            return json.loads(answer["out"].splitlines()[-1]), answer["err"]

        try:
            first, err1 = ask("check")
            # The access token runs out: the process signs in again with the token the last exchange rotated in, which
            # is the only one the fake still takes, and hands on the next.
            _post(self.port, "/_expire_access", {})
            second, err2 = ask("check")
            third, err3 = ask("discover")
        finally:
            served.stdin.close()
            stderr = served.stderr.read()
            served.wait(timeout=60)
        self.assertTrue(first["ok"] and second["ok"] and third["ok"], (first, second, third))
        seen = _get(self.port, "/_seen")["every_refresh"]
        self.assertEqual(first["rotated"]["refresh_token"], seen[1])
        self.assertEqual(second["rotated"]["refresh_token"], seen[2])
        self.assertNotIn("rotated", third)
        # Each was handed on as it came too, in case the operation is ended before it answers.
        self.assertEqual([t["rotated"]["refresh_token"] for t in told if "rotated" in t], seen[1:3])
        for secret in self.secrets():
            for said in (err1, err2, err3, stderr, json.dumps(third)):
                self.assertNotIn(secret, said)

    def test_a_refused_refresh_says_so_without_the_token(self):
        self.env["SEPIA_SOURCE_CRM_DSN"] = f"http://127.0.0.1:{self.port}?refresh_token=stale-refresh-hunter2&client_id=fake-client&client_secret=fake-secret"
        done = subprocess.run([sys.executable, "-m", "sepia_connectors", "check", "--connector", "salesforce", "--dsn-env", "SEPIA_SOURCE_CRM_DSN"],
                              capture_output=True, text=True, env=self.env, timeout=60)
        answer = json.loads(done.stdout.splitlines()[-1])
        self.assertFalse(answer["ok"])
        self.assertIn("refused the refresh token", answer["error"])
        for secret in ("stale-refresh-hunter2", "fake-secret"):
            self.assertNotIn(secret, done.stdout + done.stderr)


class MailChanges(Fresh):
    @classmethod
    def setUpClass(cls):
        cls.had_local = os.environ.get("SEPIA_ALLOW_LOCAL_SERVICES")
        os.environ["SEPIA_ALLOW_LOCAL_SERVICES"] = "1"
        cls.servers, cls.mods, cls.ports = [], {}, {}
        for name in ("gmail", "m365"):
            module = _load(name)
            server = ThreadingHTTPServer(("127.0.0.1", 0), module.Handler)
            threading.Thread(target=server.serve_forever, daemon=True).start()
            cls.servers.append(server)
            cls.mods[name], cls.ports[name] = module, server.server_address[1]

    @classmethod
    def tearDownClass(cls):
        for server in cls.servers:
            server.shutdown()
        if cls.had_local is None:
            os.environ.pop("SEPIA_ALLOW_LOCAL_SERVICES", None)
        else:
            os.environ["SEPIA_ALLOW_LOCAL_SERVICES"] = cls.had_local

    def gmail(self) -> Gmail:
        mod = self.mods["gmail"]
        return Gmail(f"gmail://127.0.0.1:{self.ports['gmail']}?refresh_token={mod.REFRESH}&client_id={mod.CLIENT[0]}&client_secret={mod.CLIENT[1]}&from={mod.ADDRESS}", PROFILE)

    def m365(self) -> M365:
        mod = self.mods["m365"]
        return M365(f"m365://127.0.0.1:{self.ports['m365']}?refresh_token={mod.REFRESH}&client_id={mod.CLIENT[0]}&client_secret={mod.CLIENT[1]}&from={mod.ADDRESS}", PROFILE)

    def test_gmail_reads_every_page_of_history_and_starts_again_when_it_has_gone(self):
        mod = self.mods["gmail"]
        mod.reset()
        mod.add_message("a@client.example", mod.ADDRESS, "One", "1")
        mail = self.gmail()
        first = mail.inbox(after="2026-06-01")
        self.assertEqual(len(first["messages"]), 1)
        self.assertFalse(first["expired"])
        for n in range(5):
            mod.add_message("a@client.example", mod.ADDRESS, f"More {n}", "x")
        second = mail.inbox(since=first["cursor"])
        # Five new ones over three pages of history.
        self.assertEqual(sorted(m["subject"] for m in second["messages"]), [f"More {n}" for n in range(5)])
        self.assertFalse(second["expired"])
        self.assertEqual(len(mail.inbox(since=second["cursor"])["messages"]), 0)
        # Gmail lets the history go: the inbox is read again from the day before, and the answer says so.
        mod.forget_history()
        mod.add_message("a@client.example", mod.ADDRESS, "After", "y")
        third = mail.inbox(since=second["cursor"], after="2026-06-01")
        self.assertTrue(third["expired"])
        self.assertEqual(len(third["messages"]), 7)
        self.assertTrue(third["cursor"].startswith("gmail:h:"))

    def test_m365_reads_by_delta_link_page_by_page_and_starts_again_when_it_has_gone(self):
        mod = self.mods["m365"]
        mod.reset()
        for n in range(3):
            mod.add_message("a@client.example", mod.ADDRESS, f"Old {n}", "x", received="2026-06-01T10:00:00Z")
        mail = self.m365()
        with mock.patch("sepia_connectors.m365.MOST_READ", 2):
            first = mail.inbox(after="2026-06-01")
            self.assertEqual(len(first["messages"]), 2)
            self.assertTrue(first["more"])
            self.assertTrue(json.loads(first["cursor"][len("m365:b:"):])["inbox"].startswith("n:/v1.0/"), first["cursor"])
            rest = mail.inbox(since=first["cursor"])
        self.assertEqual([m["subject"] for m in rest["messages"]], ["Old 2"])
        self.assertFalse(rest["more"])
        place = json.loads(rest["cursor"][len("m365:b:"):])
        self.assertTrue(place["inbox"].startswith("d:/v1.0/") and place["sent"].startswith("d:/v1.0/"), rest["cursor"])
        self.assertNotIn("from", place)
        # Only what arrived since.
        mod.add_message("b@client.example", mod.ADDRESS, "New", "y", received="2026-06-02T09:00:00Z")
        second = mail.inbox(since=rest["cursor"])
        self.assertEqual([m["subject"] for m in second["messages"]], ["New"])
        self.assertFalse(second["expired"])
        # Graph forgets the delta link and answers 410: the inbox is read again from the day before.
        mod.forget_deltas()
        third = mail.inbox(since=second["cursor"], after="2026-06-01")
        self.assertTrue(third["expired"])
        self.assertEqual(len(third["messages"]), 4)
        # A cursor from before delta links starts a delta query from its time.
        older = mail.inbox(since="m365:t:2026-06-02T00:00:00Z")
        self.assertEqual([m["subject"] for m in older["messages"]], ["New"])

    def test_m365_never_follows_a_link_to_another_host(self):
        mod = self.mods["m365"]
        mod.reset()
        mod.add_message("a@client.example", mod.ADDRESS, "One", "1")
        mod.state["links_elsewhere"] = True
        with self.assertRaises(Exception) as caught:
            self.m365().inbox(after="2026-06-01")
        self.assertIn("isn't on its own server", str(caught.exception))
        # And a cursor naming another host isn't asked: the inbox is read again from the day.
        mod.state["links_elsewhere"] = False
        read = self.m365().inbox(since="m365:d:https://graph.evil.example/v1.0/x?$deltatoken=1", after="2026-06-01")
        self.assertTrue(read["expired"])

    def test_m365_rotates_its_refresh_token_and_both_back_off_while_busy(self):
        mod = self.mods["m365"]
        mod.reset()
        mod.desk.rotate = True
        mod.add_message("a@client.example", mod.ADDRESS, "One", "1")
        mail = self.m365()
        with Waits() as waited:
            mod.desk.busy_for(2)
            self.assertTrue(mail.check()["ok"])
        # No Retry-After: one second, then two, each with up to a quarter more.
        self.assertEqual(len(waited.waits), 2)
        self.assertTrue(1.0 <= waited.waits[0] <= 1.25 and 2.0 <= waited.waits[1] <= 2.5, waited.waits)
        rotated = base.rotated()
        self.assertEqual(rotated, mod.desk.refresh)
        # Expired access: the connector renews with the rotated token, which the fake now wants.
        mod.desk.expire_access()
        self.assertEqual(len(mail.inbox(after="2026-06-01")["messages"]), 1)
        self.assertEqual(mod.desk.exchanges, 2)

        # Busy for good: it stops after five tries, and says neither the address nor a token.
        gmail_mod = self.mods["gmail"]
        gmail_mod.reset()
        gmail = self.gmail()
        with Waits() as waited:
            gmail_mod.desk.busy_for(10, status=503)
            with self.assertRaises(MailError) as caught:
                gmail.check()
        self.assertEqual(len(waited.waits), base.ATTEMPTS - 1)
        for secret in (gmail_mod.REFRESH, gmail_mod.CLIENT[1], str(self.ports["gmail"])):
            self.assertNotIn(secret, str(caught.exception))

    def test_a_refused_refresh_never_quotes_it(self):
        mod = self.mods["gmail"]
        mod.reset()
        mail = Gmail(f"gmail://127.0.0.1:{self.ports['gmail']}?refresh_token=wrong-refresh-77&client_id={mod.CLIENT[0]}&client_secret={mod.CLIENT[1]}&from={mod.ADDRESS}", PROFILE)
        with self.assertRaises(MailError) as caught:
            mail.check()
        self.assertIn("refused the refresh token", str(caught.exception))
        self.assertNotIn("wrong-refresh-77", str(caught.exception))
        self.assertNotIn(mod.CLIENT[1], str(caught.exception))


class Backoff(unittest.TestCase):
    def test_waits_double_and_a_service_can_ask_for_its_own(self):
        self.assertTrue(1.0 <= backoff(0) <= 1.25)
        self.assertTrue(8.0 <= backoff(3) <= 10.0)
        self.assertEqual(backoff(10), base.LONGEST_WAIT)
        self.assertEqual(backoff(0, "7"), 7.0)
        self.assertEqual(backoff(0, "3600"), base.LONGEST_WAIT)
        self.assertTrue(1.0 <= backoff(0, "soon") <= 1.25)

    def test_a_cursor_that_expires_is_read_whole(self):
        class Source(base.Connector):
            def check(self):
                return {"ok": True}

            def discover(self):
                return []

            def read(self, schema, name, out):
                return 0

            def changes(self, schema, name, out, track, cursor):
                if cursor == "old":
                    raise CursorExpired("gone")
                return (5, "new") if cursor is None else (1, None)

        source = Source()
        self.assertEqual(source.read_changes("s", "t", Path("x"), "c", None), base.Changes(5, "new", whole=True))
        self.assertEqual(source.read_changes("s", "t", Path("x"), "c", "kept"), base.Changes(1, "kept", whole=False))
        self.assertEqual(source.read_changes("s", "t", Path("x"), "c", "old"), base.Changes(5, "new", whole=True, expired=True))

    def test_whole_tables_only(self):
        class Whole(base.Connector):
            def check(self):
                return {}

            def discover(self):
                return []

            def read(self, schema, name, out):
                return 0

        with self.assertRaises(base.OwnError) as caught:
            Whole().read_changes("s", "t", Path("x"), "c", None)
        self.assertIn("Remove `incremental`", str(caught.exception))

    def test_oauth_never_quotes_what_the_system_said(self):
        with mock.patch.object(base, "call", return_value=base.Reply(400, {}, b'{"error_description": "token r-secret-1 is bad"}')):
            with self.assertRaises(base.OwnError) as caught:
                OAuth("https://login.example/token", "id", "s-secret", "r-secret-1", "Example").token()
        self.assertNotIn("secret", str(caught.exception))
        self.assertIsInstance(Unreachable("x"), base.OwnError)


if __name__ == "__main__":
    unittest.main()
