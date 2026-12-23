"""Tests for Gmail and Microsoft 365 mail connectors against local fakes."""

from __future__ import annotations

import importlib.util
import json
import os
import threading
import unittest
from http.server import ThreadingHTTPServer
from pathlib import Path

from sepia_connectors.gmail import Gmail
from sepia_connectors.m365 import M365
from sepia_connectors.mail import MailError

PROFILE = {
    "connector": "mailbox",
    "type": "mail",
    "operations": {
        "reply": {"params": {"to": {"type": "string"}, "subject": {"type": "string"}, "text": {"type": "text"}, "in_reply_to": {"type": "string", "required": False}}},
        "compose": {"params": {"to": {"type": "string"}, "subject": {"type": "string"}, "text": {"type": "text"}, "cc": {"type": "string", "required": False}, "bcc": {"type": "string", "required": False}}},
    },
}


class GmailAndM365Test(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.had_local = os.environ.get("SEPIA_ALLOW_LOCAL_SERVICES")
        os.environ["SEPIA_ALLOW_LOCAL_SERVICES"] = "1"
        fakes_dir = Path(__file__).resolve().parents[2] / "tests" / "fakes"
        cls.servers = []
        cls.mods = {}
        cls.ports = {}
        for name in ("gmail", "m365"):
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
        # Left set, it would let the next suite's connectors reach this machine, as the webhook's must not.
        if cls.had_local is None:
            os.environ.pop("SEPIA_ALLOW_LOCAL_SERVICES", None)
        else:
            os.environ["SEPIA_ALLOW_LOCAL_SERVICES"] = cls.had_local

    def test_gmail_read_incremental_and_send(self):
        mod = self.mods["gmail"]
        mod.reset()
        mod.add_message("client@acme.example", mod.ADDRESS, "Website redesign", "Can we meet Tuesday?", thread_id="th1")
        dsn = f"gmail://127.0.0.1:{self.ports['gmail']}?access_token={mod.TOKEN}&from={mod.ADDRESS}"
        mail = Gmail(dsn, PROFILE)
        self.assertTrue(mail.check()["ok"])

        first = mail.inbox(after="2026-06-01")
        self.assertEqual(len(first["messages"]), 1)
        self.assertEqual(first["messages"][0]["from"], "client@acme.example")
        self.assertEqual(first["messages"][0]["thread"], "th1")
        self.assertFalse(first["messages"][0]["own"])

        # Incremental read via historyId sees only newly arrived message
        mod.add_message(mod.ADDRESS, "client@acme.example", "Re: Website redesign", "Tuesday at 10 works.", thread_id="th1")
        second = mail.inbox(since=first["cursor"])
        self.assertEqual(len(second["messages"]), 1)
        self.assertTrue(second["messages"][0]["own"])

        # Compose & send
        sent = mail.write("compose", {"to": "lead@beta.example", "subject": "Proposal", "text": "Here is our proposal."}, "k1")
        self.assertEqual(sent["outcome"], "done", sent)
        self.assertEqual(len(mod.sent), 1)
        self.assertIn("Here is our proposal.", mod.sent[0]["raw"])

        # Host pinning & secret safety
        with self.assertRaises(MailError):
            Gmail("gmails://evil.example?access_token=abc&from=a@b.example", PROFILE)
        bad = Gmail(f"gmail://127.0.0.1:{self.ports['gmail']}?access_token=wrong-gm-99&from={mod.ADDRESS}", PROFILE)
        with self.assertRaises(MailError) as ctx:
            bad.check()
        self.assertNotIn("wrong-gm-99", str(ctx.exception))

    def test_m365_read_incremental_and_send(self):
        mod = self.mods["m365"]
        mod.reset()
        mod.add_message("client@acme.example", mod.ADDRESS, "Retainer", "Ready to sign.", conv_id="cv1", received="2026-06-01T10:00:00Z")
        dsn = f"m365://127.0.0.1:{self.ports['m365']}?access_token={mod.TOKEN}&from={mod.ADDRESS}"
        mail = M365(dsn, PROFILE)
        self.assertTrue(mail.check()["ok"])

        first = mail.inbox(after="2026-06-01")
        self.assertEqual(len(first["messages"]), 1)
        self.assertEqual(first["messages"][0]["thread"], "cv1")
        self.assertFalse(first["messages"][0]["own"])

        mod.add_message(mod.ADDRESS, "client@acme.example", "Re: Retainer", "Sending contract now.", conv_id="cv1", received="2026-06-01T11:00:00Z")
        second = mail.inbox(since=first["cursor"])
        self.assertEqual(len(second["messages"]), 1)
        self.assertTrue(second["messages"][0]["own"])

        sent = mail.write("compose", {"to": "lead@beta.example", "subject": "Intro", "text": "Nice to meet you."}, "k2")
        self.assertEqual(sent["outcome"], "done", sent)
        self.assertEqual(len(mod.sent), 1)
        self.assertEqual(mod.sent[0]["message"]["subject"], "Intro")

        with self.assertRaises(MailError):
            M365("m365s://evil.example?access_token=abc&from=a@b.example", PROFILE)
        bad = M365(f"m365://127.0.0.1:{self.ports['m365']}?access_token=wrong-ms-99&from={mod.ADDRESS}", PROFILE)
        with self.assertRaises(MailError) as ctx:
            bad.check()
        self.assertNotIn("wrong-ms-99", str(ctx.exception))

    def test_gmail_and_m365_send_cc_and_bcc_by_their_own_fields(self):
        params = {"to": "lead@beta.example", "subject": "Proposal", "text": "Attached.", "cc": "cto@beta.example", "bcc": "boss@agency.example"}
        gmail = self.mods["gmail"]
        gmail.reset()
        mail = Gmail(f"gmail://127.0.0.1:{self.ports['gmail']}?access_token={gmail.TOKEN}&from={gmail.ADDRESS}", PROFILE)
        self.assertEqual(mail.write("compose", params, "k3")["outcome"], "done")
        from email import message_from_string, policy

        sent = message_from_string(gmail.sent[0]["raw"], policy=policy.default)
        self.assertEqual(str(sent["Cc"]), "cto@beta.example")
        # Gmail is given BCC as a header, sends to it, and takes it out of the message everyone gets.
        self.assertEqual(str(sent["Bcc"]), "boss@agency.example")
        bad = mail.write("compose", {**params, "cc": "cto@beta.example, not-an-address"}, "k4")
        self.assertEqual(bad["outcome"], "rejected")
        self.assertIn("`cc`", bad["message"])
        self.assertNotIn(gmail.TOKEN, bad["message"])
        self.assertEqual(len(gmail.sent), 1)

        m365 = self.mods["m365"]
        m365.reset()
        mail = M365(f"m365://127.0.0.1:{self.ports['m365']}?access_token={m365.TOKEN}&from={m365.ADDRESS}", PROFILE)
        self.assertEqual(mail.write("compose", params, "k5")["outcome"], "done")
        message = m365.sent[0]["message"]
        self.assertEqual(message["ccRecipients"], [{"emailAddress": {"address": "cto@beta.example"}}])
        self.assertEqual(message["bccRecipients"], [{"emailAddress": {"address": "boss@agency.example"}}])
        self.assertNotIn("boss@agency.example", json.dumps(message.get("internetMessageHeaders") or []))
        refused = mail.write("compose", {**params, "bcc": "nobody"}, "k6")
        self.assertEqual(refused["outcome"], "rejected")
        self.assertIn("`bcc`", refused["message"])
        self.assertNotIn(m365.TOKEN, refused["message"])
