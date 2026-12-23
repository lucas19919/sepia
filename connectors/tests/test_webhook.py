"""The webhook connector against the fake service in tests/fakes/webhook.py: a call goes only to the
login's one host, follows no redirect, never reaches this machine, a private network or a cloud's metadata service
unless the operator allows local services, can't be moved by a name that answers differently a second time, carries
its idempotency key so a retry is done once, and never says the token.

    cd connectors && py -3 -m unittest tests.test_webhook
"""

from __future__ import annotations

import importlib.util
import json
import os
import unittest
import urllib.request
from pathlib import Path
from unittest import mock

from sepia_connectors import webhook
from sepia_connectors.webhook import Webhook, WebhookError, kind_of

FAKE = Path(__file__).resolve().parents[2] / "tests" / "fakes" / "webhook.py"
PROFILE = {
    "operations": {
        "promote": {
            "params": {"preview_id": {}, "rights_confirmed": {}},
            "returns": {"url": {}},
            "idempotent": True,
            "webhook": {"method": "POST", "path": "/previews/{preview_id}/promote"},
        },
        "sneaky": {"webhook": {"method": "POST", "path": "//elsewhere.example/steal"}},
        "climb": {"webhook": {"method": "POST", "path": "/a/../../admin"}},
        "read": {"webhook": {"method": "GET", "path": "/previews"}},
    }
}


def _fake():
    spec = importlib.util.spec_from_file_location("fake_webhook", FAKE)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _get(port: int, path: str):
    with urllib.request.urlopen(f"http://127.0.0.1:{port}{path}") as r:
        return json.loads(r.read())


def _post(port: int, path: str, body: dict):
    request = urllib.request.Request(f"http://127.0.0.1:{port}{path}", data=json.dumps(body).encode(), method="POST")
    with urllib.request.urlopen(request) as r:
        return json.loads(r.read())


class Local(unittest.TestCase):
    """Against the fake on this machine, which needs SEPIA_ALLOW_LOCAL_SERVICES=1, as every service there does."""

    @classmethod
    def setUpClass(cls):
        cls.fake = _fake()
        cls.server, _ = cls.fake.serve()
        cls.port = cls.server.server_port
        cls.hmac_server, _ = cls.fake.serve(auth="hmac")
        cls.other, _ = cls.fake.serve()

    @classmethod
    def tearDownClass(cls):
        for s in (cls.server, cls.hmac_server, cls.other):
            s.shutdown()

    def setUp(self):
        for s in (self.server, self.hmac_server, self.other):
            _post(s.server_port, "/_reset", {})
        self.env = mock.patch.dict(os.environ, {"SEPIA_ALLOW_LOCAL_SERVICES": "1"})
        self.env.start()

    def tearDown(self):
        self.env.stop()

    def hook(self, port=None, auth="bearer") -> Webhook:
        return Webhook(f"http://127.0.0.1:{port or self.port}/api?auth={auth}&token={self.fake.TOKEN}", PROFILE)

    def test_a_call_goes_to_the_pinned_host_with_its_key_and_keeps_only_what_it_declares(self):
        said = self.hook().write("promote", {"preview_id": "pv 7/1", "rights_confirmed": True}, "run-41-attempt")
        self.assertEqual(said, {"outcome": "done", "result": {"url": "https://live.example/api/previews/pv%207%2F1/promote"}})
        seen = _get(self.port, "/_seen")
        self.assertEqual(len(seen), 1)
        self.assertEqual(seen[0]["path"], "/api/previews/pv%207%2F1/promote", "a parameter can't add to the path")
        self.assertEqual(seen[0]["key"], "run-41-attempt")
        self.assertEqual(seen[0]["body"], {"rights_confirmed": True})
        self.assertTrue(seen[0]["signed_in"])
        self.assertNotIn("secret_note", json.dumps(said), "only what `returns` declares is kept")

    def test_hmac_signs_each_call_and_never_sends_the_token(self):
        said = self.hook(self.hmac_server.server_port, "hmac").write("promote", {"preview_id": "p1", "rights_confirmed": True}, "k-1")
        self.assertEqual(said["outcome"], "done", said)
        self.assertTrue(_get(self.hmac_server.server_port, "/_seen")[0]["signed_in"])
        # A bearer token is refused there, and the refusal doesn't quote it.
        refused = self.hook(self.hmac_server.server_port, "bearer").write("promote", {"preview_id": "p1", "rights_confirmed": True}, "k-2")
        self.assertEqual(refused["outcome"], "rejected")
        self.assertNotIn(self.fake.TOKEN, json.dumps(refused))

    def test_a_retry_with_the_same_key_is_done_once(self):
        _post(self.port, "/_fail", {"mode": "drop_after", "times": 1})
        first = self.hook().write("promote", {"preview_id": "p2", "rights_confirmed": True}, "run-7")
        self.assertEqual(first["outcome"], "unsure", "a dropped connection may have worked")
        again = self.hook().write("promote", {"preview_id": "p2", "rights_confirmed": True}, "run-7")
        self.assertEqual(again["outcome"], "done", again)
        self.assertEqual([s["key"] for s in _get(self.port, "/_seen")], ["run-7", "run-7"])
        self.assertEqual(len(_get(self.port, "/_applied")), 1, "the service did it once")

    def test_a_redirect_is_never_followed(self):
        _post(self.port, "/_fail", {"mode": "redirect", "times": 1, "to": f"http://127.0.0.1:{self.other.server_port}"})
        said = self.hook().write("promote", {"preview_id": "p3", "rights_confirmed": True}, "k-3")
        self.assertEqual(said["outcome"], "rejected")
        self.assertIn("redirect", said["message"])
        self.assertEqual(_get(self.other.server_port, "/_seen"), [], "nothing reached the host it pointed at")

    def test_a_path_that_names_another_host_or_climbs_out_or_only_reads_is_refused(self):
        for operation in ("sneaky", "climb", "read", "missing"):
            said = self.hook().write(operation, {}, "k")
            self.assertEqual(said["outcome"], "rejected", operation)
        self.assertEqual(_get(self.port, "/_seen"), [])
        self.assertEqual(self.hook().write("promote", {"rights_confirmed": True}, "k")["outcome"], "rejected", "a path part can't be empty")

    def test_a_parameter_cant_climb_to_another_endpoint_on_the_host(self):
        # `/previews/{preview_id}/promote` with `..` would be `/previews/../promote`, somewhere else, with the token.
        #
        for climbing in ("..", "."):
            said = self.hook().write("promote", {"preview_id": climbing, "rights_confirmed": True}, "k-climb")
            self.assertEqual(said["outcome"], "rejected", climbing)
        self.assertEqual(_get(self.port, "/_seen"), [], "nothing was sent")
        # A value that only holds dots among other characters stays one part, as before.
        self.assertEqual(self.hook().write("promote", {"preview_id": "v1..2", "rights_confirmed": True}, "k-dots")["outcome"], "done")

    def test_this_machine_needs_local_services_allowed(self):
        with mock.patch.dict(os.environ, {"SEPIA_ALLOW_LOCAL_SERVICES": ""}):
            with self.assertRaises(WebhookError):
                self.hook()
        self.assertEqual(_get(self.port, "/_seen"), [])


class Remote(unittest.TestCase):
    """For a host that isn't this machine: a name server stands in, and nothing leaves."""

    def hook(self, address="https://hooks.example.com/base") -> Webhook:
        return Webhook(f"{address}?auth=bearer&token=whk_live_secret_0001", PROFILE)

    def write(self, addresses: list[str], env: str = ""):
        with mock.patch.dict(os.environ, {"SEPIA_ALLOW_LOCAL_SERVICES": env}), mock.patch.object(webhook, "resolve", return_value=addresses):
            with mock.patch.object(webhook._PinnedHttps, "connect", side_effect=AssertionError("it tried to connect")):
                return self.hook().write("promote", {"preview_id": "p", "rights_confirmed": True}, "k")

    def test_addresses_inside_the_firm_or_a_cloud_are_refused_before_anything_is_sent(self):
        for addresses in (["127.0.0.1"], ["10.0.0.5"], ["192.168.1.20"], ["172.16.4.4"], ["100.64.1.1"], ["::1"], ["fd12::1"], ["::ffff:10.0.0.1"]):
            said = self.write(addresses)
            self.assertEqual(said["outcome"], "rejected", addresses)
            self.assertIn("SEPIA_ALLOW_LOCAL_SERVICES", said["message"])
        for addresses in (["169.254.169.254"], ["100.100.100.200"], ["fe80::1"], ["0.0.0.0"], ["224.0.0.1"], ["fd00:ec2::254"]):
            said = self.write(addresses, env="1")
            self.assertEqual(said["outcome"], "rejected", addresses)
            self.assertIn("metadata", said["message"], "never, even with local services allowed")

    def test_a_name_with_one_inside_address_among_public_ones_is_refused(self):
        said = self.write(["93.184.216.34", "10.1.2.3"])
        self.assertEqual(said["outcome"], "rejected")

    def test_dns_rebinding_cant_move_a_call_once_its_address_is_checked(self):
        # The name answers with a public address when checked, and with this machine afterwards. The request goes to the
        # address that was checked, and the name is looked up once.
        answers = iter([["93.184.216.34"], ["127.0.0.1"], ["127.0.0.1"]])
        reached = []

        def connect(conn):
            reached.append((conn.address, conn.host, conn.port))
            raise ConnectionRefusedError("stopped here")

        with mock.patch.object(webhook, "resolve", side_effect=lambda h, p: next(answers)), mock.patch.object(webhook._PinnedHttps, "connect", connect):
            said = self.hook().write("promote", {"preview_id": "p", "rights_confirmed": True}, "k")
        self.assertEqual(reached, [("93.184.216.34", "hooks.example.com", 443)])
        self.assertEqual(said["outcome"], "unsure")
        self.assertEqual(next(answers), ["127.0.0.1"], "the name was looked up only once")

    def test_a_login_is_checked_and_never_quoted(self):
        for bad in (
            "ftp://hooks.example.com?token=x",
            "https://user:pw@hooks.example.com?token=x",
            "https://metadata.google.internal?token=x",
            "http://hooks.example.com?token=x",
            "https://hooks.example.com/a/../b?token=x",
            "https://hooks.example.com?auth=basic&token=x",
            "https://hooks.example.com?token=has space",
        ):
            with self.assertRaises(WebhookError, msg=bad) as caught:
                Webhook(bad, PROFILE)
            self.assertNotIn("hooks.example.com", str(caught.exception))
        with mock.patch.object(webhook, "resolve", return_value=["10.0.0.9"]):
            with self.assertRaises(WebhookError) as caught:
                self.hook().check()
        self.assertNotIn("whk_live_secret_0001", str(caught.exception))

    def test_the_kinds_of_address(self):
        self.assertEqual(kind_of("93.184.216.34"), "public")
        self.assertEqual(kind_of("2606:2800:220:1::"), "public")
        self.assertEqual(kind_of("10.0.0.1"), "local")
        self.assertEqual(kind_of("169.254.169.254"), "never")


if __name__ == "__main__":
    unittest.main()
