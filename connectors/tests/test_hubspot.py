"""HubSpot's connector, against the fake in tests/fakes/hubspot.py: its login only goes to
api.hubapi.com, a metadata service is never reached, and no token is ever in an error; contacts, companies and deals are
read with their types and links; a second read searches only for what changed by `hs_lastmodifieddate`, past HubSpot's
10,000-result limit too; and a token signed in with OAuth is renewed, with a rotated one handed back to be sealed.

    cd connectors && py -3 -m unittest tests.test_hubspot
"""

from __future__ import annotations

import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import unittest
import urllib.request
from datetime import datetime
from pathlib import Path
from unittest import mock

from sepia_connectors import base, hubspot
from sepia_connectors.base import CursorExpired
from sepia_connectors.hubspot import HubSpot, HubSpotError

FAKES = Path(__file__).resolve().parents[2] / "tests" / "fakes"
CONNECTORS = Path(__file__).resolve().parents[1]


def _load(name: str):
    spec = importlib.util.spec_from_file_location(f"fake_{name}_hubspot", FAKES / f"{name}.py")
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


class Pinned(unittest.TestCase):
    """A login only goes to HubSpot's own address. Nothing here reaches anything: each is refused before it's sent."""

    def test_any_other_host_is_refused_without_the_token(self):
        token = "pat-na1-hunter2-secret"
        for address in (
            "https://evil.example", "https://api.hubapi.com.evil.example", "https://evilapi.hubapi.com", "http://api.hubapi.com",
            "https://api.hubapi.com:8443", "https://169.254.169.254", "https://metadata.google.internal", "https://[fe80::1]",
            "https://100.100.100.200", "https://0.0.0.0", "https://me:pw@api.hubapi.com", "https://api.hubapi.com/redirect", "ftp://api.hubapi.com",
        ):
            with self.subTest(address=address), mock.patch.dict(os.environ, {"SEPIA_ALLOW_LOCAL_SERVICES": "1"}):
                with self.assertRaises(HubSpotError) as caught:
                    HubSpot(f"{address}?token={token}")
                self.assertNotIn(token, str(caught.exception))
                self.assertNotIn("hunter2", str(caught.exception))

    def test_hubspots_own_address_and_a_bare_token_are_taken(self):
        self.assertEqual(HubSpot("pat-na1-abc").base, "https://api.hubapi.com")
        self.assertEqual(HubSpot("https://api.hubapi.com?token=pat-na1-abc").base, "https://api.hubapi.com")
        self.assertEqual(HubSpot("https://API.hubapi.com/?token=pat-na1-abc").base, "https://api.hubapi.com")

    def test_a_hubspot_on_this_machine_needs_local_services_allowed(self):
        with mock.patch.dict(os.environ, {"SEPIA_ALLOW_LOCAL_SERVICES": ""}):
            with self.assertRaises(HubSpotError) as caught:
                HubSpot("http://127.0.0.1:9?token=pat-local-secret")
            self.assertIn("SEPIA_ALLOW_LOCAL_SERVICES", str(caught.exception))
            self.assertNotIn("pat-local-secret", str(caught.exception))

    def test_a_token_that_could_carry_a_header_is_refused_unrepeated(self):
        with self.assertRaises(HubSpotError) as caught:
            HubSpot("https://api.hubapi.com?token=pat%0D%0AX-Evil:%20hunter2")
        self.assertNotIn("hunter2", str(caught.exception))
        with self.assertRaises(HubSpotError):
            HubSpot("https://api.hubapi.com?client_id=a")


class AgainstTheFake(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.port = _load("hubspot").serve()["hubspot"]
        cls.patch = mock.patch.dict(os.environ, {"SEPIA_ALLOW_LOCAL_SERVICES": "1"})
        cls.patch.start()

    @classmethod
    def tearDownClass(cls):
        cls.patch.stop()

    def setUp(self):
        _post(self.port, "/_reset", {})
        base._ACCESS.clear()
        base._ROTATED.clear()
        self.out = Path(tempfile.mkdtemp()) / "table.parquet"
        self.login = f"http://127.0.0.1:{self.port}?token=pat-fake-hubspot"

    def put(self, **records) -> dict:
        return _post(self.port, "/_put", records)

    def test_contacts_companies_and_deals_are_read_with_their_types_and_links(self):
        made = self.put(companies=[{"properties": {"name": "Kessler Bau", "domain": "kessler-bau.de", "numberofemployees": "12", "annualrevenue": "1500000.5", "country": "DE"}}])
        company = made["companies"][0]
        made = self.put(contacts=[{"properties": {"firstname": "Anna", "lastname": "Kessler", "email": "anna@kessler-bau.de", "associatedcompanyid": company}}])
        contact = made["contacts"][0]
        self.put(deals=[{"properties": {"dealname": "Roof", "amount": "12000.50", "dealstage": "contractsent", "closedate": "2026-03-01T00:00:00Z"}, "companies": [company], "contacts": [contact]},
                        {"properties": {"dealname": "Loose", "amount": ""}}])
        hs = HubSpot(self.login)
        self.assertEqual(hs.check(), {"ok": True})
        found = {e.name: e for e in hs.discover()}
        self.assertEqual(set(found), {"contacts", "companies", "deals"})
        self.assertEqual(found["deals"].keys, ["id"])
        self.assertIn("hs_lastmodifieddate", [c.name for c in found["deals"].columns])

        self.assertEqual(hs.read("crm", "companies", self.out), 1)
        [row] = _rows(self.out)
        self.assertEqual((row["name"], row["numberofemployees"], row["annualrevenue"]), ("Kessler Bau", 12, 1500000.5))
        self.assertEqual(hs.read("crm", "contacts", self.out), 1)
        self.assertEqual(_rows(self.out)[0]["company_id"], company)
        self.assertEqual(hs.read("crm", "deals", self.out), 2)
        roof, loose = sorted(_rows(self.out), key=lambda r: r["dealname"] != "Roof")
        self.assertEqual((roof["amount"], roof["company_id"], roof["contact_id"]), (12000.5, company, contact))
        self.assertEqual(roof["closedate"], datetime(2026, 3, 1))
        self.assertIsInstance(roof["hs_lastmodifieddate"], datetime)
        self.assertEqual((loose["amount"], loose["company_id"]), (None, None))
        with self.assertRaises(LookupError):
            hs.read("crm", "tickets", self.out)

    def test_a_second_read_searches_only_for_what_changed(self):
        ids = self.put(contacts=[{"properties": {"lastname": name}} for name in ("Ada", "Bea", "Cem")])["contacts"]
        hs = HubSpot(self.login)
        first = hs.read_changes("crm", "contacts", self.out, "hs_lastmodifieddate", None)
        self.assertEqual((first.rows, first.whole), (3, True))
        self.assertRegex(first.cursor, r"^2026-01-01T00:00:0\d\.000Z$")

        _post(self.port, "/_touch", {"object": "contacts", "id": ids[1], "properties": {"email": "bea@example.com"}})
        second = HubSpot(self.login).read_changes("crm", "contacts", self.out, "hs_lastmodifieddate", first.cursor)
        self.assertEqual((second.rows, second.whole), (1, False))
        self.assertEqual(_rows(self.out)[0]["email"], "bea@example.com")
        self.assertGreater(second.cursor, first.cursor)
        searched = _get(self.port, "/_seen")["searches"][-1]["body"]
        self.assertEqual(searched["filterGroups"][0]["filters"][0]["propertyName"], "lastmodifieddate")
        self.assertEqual(searched["filterGroups"][0]["filters"][0]["operator"], "GT")

        third = HubSpot(self.login).read_changes("crm", "contacts", self.out, "hs_lastmodifieddate", second.cursor)
        self.assertEqual((third.rows, third.cursor), (0, second.cursor))

    def test_a_change_past_the_search_limit_is_read_once(self):
        _post(self.port, "/_limit", {"limit": 4})
        ids = self.put(deals=[{"properties": {"dealname": "seed"}}])["deals"]
        cursor = HubSpot(self.login).read_changes("crm", "deals", self.out, "hs_lastmodifieddate", None).cursor
        names = [f"deal {n}" for n in range(7)]
        self.put(deals=[{"properties": {"dealname": n}} for n in names])
        _post(self.port, "/_touch", {"object": "deals", "id": ids[0], "properties": {"dealname": "seed again"}})
        with mock.patch.object(hubspot, "PAGE", 2), mock.patch.object(hubspot, "SEARCH_LIMIT", 4):
            changed = HubSpot(self.login).read_changes("crm", "deals", self.out, "hs_lastmodifieddate", cursor)
        self.assertEqual(changed.rows, 8)
        self.assertEqual(sorted(r["dealname"] for r in _rows(self.out)), sorted(names + ["seed again"]))
        operators = [s["body"]["filterGroups"][0]["filters"][0]["operator"] for s in _get(self.port, "/_seen")["searches"] if s["body"]["filterGroups"]]
        self.assertIn("GTE", operators, "the search started again from the newest change read")

    def test_a_cursor_it_didnt_write_reads_whole_and_another_column_is_refused(self):
        self.put(companies=[{"properties": {"name": "A"}}, {"properties": {"name": "B"}}])
        hs = HubSpot(self.login)
        expired = hs.read_changes("crm", "companies", self.out, "hs_lastmodifieddate", "2026-01-01; DROP")
        self.assertEqual((expired.rows, expired.whole, expired.expired), (2, True, True))
        with self.assertRaises(CursorExpired):
            hs.changes("crm", "companies", self.out, "hs_lastmodifieddate", "yesterday")
        with self.assertRaises(HubSpotError) as caught:
            hs.changes("crm", "companies", self.out, "createdate", None)
        self.assertIn("hs_lastmodifieddate", str(caught.exception))

    def test_a_refused_token_is_never_in_the_error(self):
        # The fake's refusal quotes what it was sent, as a server might.
        with self.assertRaises(HubSpotError) as caught:
            HubSpot(f"http://127.0.0.1:{self.port}?token=pat-wrong-hunter2").check()
        self.assertIn("refused the token", str(caught.exception))
        self.assertNotIn("hunter2", str(caught.exception))

    def test_a_busy_hubspot_is_asked_again(self):
        self.put(contacts=[{"properties": {"lastname": "Ada"}}])
        _post(self.port, "/_busy", {"times": 2, "status": 429, "retry_after": "1"})
        waits: list[float] = []
        with mock.patch.object(base, "sleep", waits.append):
            self.assertEqual(HubSpot(self.login).read("crm", "contacts", self.out), 1)
        self.assertEqual(waits, [1.0, 1.0])

    def test_oauth_renews_and_hands_back_a_rotated_refresh_token(self):
        self.put(contacts=[{"properties": {"lastname": "Ada"}}])
        _post(self.port, "/_rotate", {"on": True})
        login = f"http://127.0.0.1:{self.port}?refresh_token=hubspot-fake-refresh&client_id=hubspot-fake-client&client_secret=hubspot-fake-secret"
        self.assertEqual(HubSpot(login).read("crm", "contacts", self.out), 1)
        rotated = base.rotated()
        self.assertTrue(rotated and rotated.startswith("rotated-refresh-"), rotated)
        # The old refresh token no longer works, and saying so never repeats it.
        base._ACCESS.clear()
        with self.assertRaises(base.OwnError) as caught:
            HubSpot(login).check()
        self.assertIn("refused the refresh token", str(caught.exception))
        self.assertNotIn("hubspot-fake-refresh", str(caught.exception))
        self.assertNotIn("hubspot-fake-secret", str(caught.exception))

    def test_through_the_command_line_no_secret_is_printed(self):
        self.put(contacts=[{"properties": {"lastname": "Ada"}}])
        env = {**os.environ, "PYTHONPATH": str(CONNECTORS), "SEPIA_ALLOW_LOCAL_SERVICES": "1", "SEPIA_SOURCE_HS_DSN": self.login}
        args = [sys.executable, "-m", "sepia_connectors", "read", "--connector", "hubspot", "--dsn-env", "SEPIA_SOURCE_HS_DSN",
                "--entity", "crm.contacts", "--out", str(self.out), "--track", "hs_lastmodifieddate"]
        done = subprocess.run(args, capture_output=True, text=True, env=env, timeout=120)
        answer = json.loads(done.stdout.splitlines()[-1])
        self.assertTrue(answer["ok"], done.stdout + done.stderr)
        self.assertEqual((answer["rows"], answer["whole"]), (1, True))
        env["SEPIA_SOURCE_HS_DSN"] = f"https://169.254.169.254?token=pat-metadata-hunter2"
        done = subprocess.run(args, capture_output=True, text=True, env=env, timeout=120)
        answer = json.loads(done.stdout.splitlines()[-1])
        self.assertFalse(answer["ok"])
        self.assertIn("isn't HubSpot's own address", answer["error"])
        self.assertNotIn("hunter2", done.stdout + done.stderr)


if __name__ == "__main__":
    unittest.main()
