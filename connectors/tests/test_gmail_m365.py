"""Tests for Gmail and Microsoft 365 mail connectors against local fakes."""

from __future__ import annotations

import importlib.util
import json
import os
import threading
import unittest
from datetime import datetime, timedelta, timezone
from http.server import ThreadingHTTPServer
from pathlib import Path
from unittest import mock

from sepia_connectors import base, gmail, m365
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
        self.assertEqual((mod.sent[0]["subject"], mod.sent[0]["message_id"]), ("Intro", "<k2@agency.example>"))

        with self.assertRaises(MailError):
            M365("m365s://evil.example?access_token=abc&from=a@b.example", PROFILE)
        bad = M365(f"m365://127.0.0.1:{self.ports['m365']}?access_token=wrong-ms-99&from={mod.ADDRESS}", PROFILE)
        with self.assertRaises(MailError) as ctx:
            bad.check()
        self.assertNotIn("wrong-ms-99", str(ctx.exception))

    def test_a_message_too_big_to_read_is_left_for_a_person_and_the_rest_are_read(self):
        for name, connector, extra in (("gmail", gmail, {"thread_id": "th"}), ("m365", m365, {"conv_id": "th"})):
            mod = self.mods[name]
            mod.reset()
            for subject, text in (("Photos", "x" * 20000), ("Hours", "When?")):
                mod.add_message("client@acme.example", mod.ADDRESS, subject, text, **extra)
            mail = {"gmail": Gmail, "m365": M365}[name](f"{name}://127.0.0.1:{self.ports[name]}?access_token={mod.TOKEN}&from={mod.ADDRESS}", PROFILE)
            with mock.patch.object(connector, "LONGEST_MESSAGE", 5000):
                read = mail.inbox(after="2026-06-01")
            self.assertEqual(sorted(m["subject"] for m in read["messages"]), ["", "Hours"], name)
            left = next(m for m in read["messages"] if not m["subject"])
            self.assertEqual((left["unreadable"], left["own"]), ("Unreadable", False))
            self.assertTrue(left["key"].startswith(f"{name}-"))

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
        self.assertEqual((m365.sent[0]["cc"], m365.sent[0]["bcc"]), ("cto@beta.example", "boss@agency.example"))
        self.assertNotIn("boss@agency.example", m365.sent[0]["raw"])
        refused = mail.write("compose", {**params, "bcc": "nobody"}, "k6")
        self.assertEqual(refused["outcome"], "rejected")
        self.assertIn("`bcc`", refused["message"])
        self.assertNotIn(m365.TOKEN, refused["message"])


class OutlookTest(unittest.TestCase):
    """What the firm sent from Outlook and its calendar, read with what came in."""

    @classmethod
    def setUpClass(cls):
        cls.patch = mock.patch.dict(os.environ, {"SEPIA_ALLOW_LOCAL_SERVICES": "1"})
        cls.patch.start()
        spec = importlib.util.spec_from_file_location("fake_outlook", Path(__file__).resolve().parents[2] / "tests" / "fakes" / "m365.py")
        cls.fake = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.fake)
        cls.port = cls.fake.serve()["http"]

    @classmethod
    def tearDownClass(cls):
        cls.patch.stop()

    def setUp(self):
        self.fake.reset()
        self.mail = M365(f"m365://127.0.0.1:{self.port}?access_token={self.fake.TOKEN}&from={self.fake.ADDRESS}", PROFILE)

    def test_sent_items_are_read_once_the_inbox_is_and_each_only_once(self):
        fake = self.fake
        for n in range(3):
            fake.add_message("a@client.example", fake.ADDRESS, f"In {n}", "x", conv_id=f"c{n}", received=f"2026-06-0{n + 1}T10:00:00Z")
        fake.add_message(fake.ADDRESS, "a@client.example", "Out", "From Outlook.", conv_id="c0", received="2026-06-02T08:00:00Z")
        fake.add_message(fake.ADDRESS, "a@client.example", "Too old", "x", conv_id="c0", received="2026-05-01T08:00:00Z")
        with mock.patch("sepia_connectors.m365.MOST_READ", 2):
            first = self.mail.inbox(after="2026-06-01")
            self.assertEqual(([m["subject"] for m in first["messages"]], first["more"]), (["In 0", "In 1"], True))
            # The day it started from is kept until Sent Items is reached.
            second = self.mail.inbox(since=first["cursor"])
        self.assertEqual([(m["subject"], m["own"]) for m in second["messages"]], [("In 2", False), ("Out", True)])
        self.assertFalse(second["more"])
        self.assertEqual(self.mail.inbox(since=second["cursor"])["messages"], [])
        # A cursor from before Sent Items was read goes on in the inbox, and starts Sent Items a week back.
        old = "m365:" + json.loads(second["cursor"][len("m365:b:"):])["inbox"]
        self.assertEqual(self.mail.inbox(since=old)["messages"], [])
        # A failure in Sent Items doesn't hold up what came in, and it's read from where it was after that.
        fake.state["no_sent"] = True
        fake.add_message("a@client.example", fake.ADDRESS, "In 3", "x", conv_id="c3", received="2026-06-05T10:00:00Z")
        fake.add_message(fake.ADDRESS, "a@client.example", "Out 2", "x", conv_id="c3", received="2026-06-05T11:00:00Z")
        with mock.patch.object(base, "sleep", lambda seconds: None):
            third = self.mail.inbox(since=second["cursor"])
        self.assertEqual([m["subject"] for m in third["messages"]], ["In 3"])
        self.assertIn("Microsoft 365", third["sent_problem"])
        fake.state["no_sent"] = False
        self.assertEqual([m["subject"] for m in self.mail.inbox(since=third["cursor"])["messages"]], ["Out 2"])

    def test_an_answer_comes_with_the_firms_own_message_however_old(self):
        fake = self.fake
        fake.add_message(fake.ADDRESS, "a@client.example", "Offer", "Our offer.", conv_id="it's one", received="2026-01-10T08:00:00Z", message_id="<o1@agency.example>")
        fake.add_message(fake.ADDRESS, "b@client.example", "Other", "x", conv_id="c2", received="2026-01-10T08:00:00Z")
        fake.add_message("a@client.example", fake.ADDRESS, "Re: Offer", "Yes please.", conv_id="it's one", received="2026-06-01T10:00:00Z", in_reply_to="<o1@agency.example>")
        read = self.mail.inbox(after="2026-06-01")
        self.assertEqual([(m["subject"], m["own"], m["thread"]) for m in read["messages"]], [("Offer", True, "it's one"), ("Re: Offer", False, "it's one")])

    def test_a_reply_goes_whole_and_is_known_again_even_with_an_id_of_exchanges_own(self):
        fake = self.fake
        for renames in (False, True):
            with self.subTest(renames=renames):
                fake.reset()
                fake.state["renames"] = renames
                fake.add_message("a@client.example", fake.ADDRESS, "Roof", "How much?", received="2026-06-01T10:00:00Z", message_id="<a1@client.example>")
                read = self.mail.inbox(after="2026-06-01")
                done = self.mail.write("reply", {"to": "a@client.example", "subject": "Roof", "text": "Grüße: 12.000 €.", "in_reply_to": "a1@client.example"}, "run-7-x")
                self.assertEqual((done["outcome"], done["result"]["message_id"]), ("done", "<run-7-x@agency.example>"), done)
                [went] = fake.sent
                self.assertEqual((went["in_reply_to"], went["text"].strip()), ("<a1@client.example>", "Grüße: 12.000 €."))
                self.assertEqual(went["message_id"].startswith("<RENAMED"), renames)
                back = self.mail.inbox(since=read["cursor"])
                self.assertEqual([(m["message_id"], m["own"], m["thread"]) for m in back["messages"]], [("run-7-x@agency.example", True, "c1")])
                # They answer the id they were given, and it still answers what Sepia sent.
                fake.add_message("a@client.example", fake.ADDRESS, "Re: Roof", "Fine.", received="2026-06-03T10:00:00Z", in_reply_to=went["message_id"])
                [answer] = [m for m in self.mail.inbox(since=back["cursor"])["messages"] if not m["own"]]
                self.assertEqual((answer["answers"], "run-7-x@agency.example" in answer["refers_to"]), (["run-7-x"], True))

    def test_nobody_outside_can_pass_a_message_off_as_sepias(self):
        fake = self.fake
        raw = b"From: a@client.example\r\nTo: hello@agency.example\r\nSubject: Hi\r\nMessage-ID: <x1@client.example>\r\nX-Sepia-Message-ID: <run-9-x@agency.example>\r\n\r\nHello"
        fake.keep(raw, "inbox", "c9", "2026-06-01T10:00:00Z")
        [message] = self.mail.inbox(after="2026-06-01")["messages"]
        self.assertEqual((message["message_id"], message["own"], message["answers"]), ("x1@client.example", False, []))

    def test_the_calendar_gives_meetings_as_they_stand_and_never_a_private_one(self):
        at = lambda days, hour: {"dateTime": (datetime.now(timezone.utc) + timedelta(days=days)).strftime(f"%Y-%m-%dT{hour:02d}:00:00.0000000"), "timeZone": "UTC"}  # noqa: E731
        person = lambda address, response: {"type": "required", "status": {"response": response}, "emailAddress": {"name": address.split("@")[0].title(), "address": address}}  # noqa: E731
        event = lambda key, days, **more: {"id": key, "iCalUId": f"uid-{key}", "type": "singleInstance", "subject": key.title(), "start": at(days, 9), "end": at(days, 10), "location": {"displayName": ""}, "isCancelled": False, "sensitivity": "normal", **more}  # noqa: E731
        for given in (
            event("visit", 3, location={"displayName": "Their roof"}, organizer=person("hello@agency.example", "organizer"), attendees=[person("jana@client.example", "tentativelyAccepted"), person("kim@client.example", "none")]),
            event("call", 1, onlineMeeting={"joinUrl": "https://teams.example/j/1"}),
            event("weekly-1", 2, type="occurrence", iCalUId="uid-weekly", originalStart=at(2, 9)["dateTime"]),
            event("weekly-2", 9, type="exception", iCalUId="uid-weekly", originalStart=at(8, 9)["dateTime"]),
            event("doctor", 4, sensitivity="private"),
            event("off", 5, isCancelled=True),
            event("far", 200),
        ):
            self.fake.events[given["id"]] = given
        read = self.mail.inbox(after="2026-06-01")
        self.assertEqual([e["title"] for e in read["events"]], ["Call", "Weekly-1", "Visit", "Weekly-2"])
        call, first, visit, moved = read["events"]
        self.assertEqual(call["location"], "https://teams.example/j/1")
        self.assertEqual((visit["location"], visit["organizer"], visit["account"], visit["starts_at"][10:]), ("Their roof", "hello@agency.example", "hello@agency.example", "T09:00:00Z"))
        self.assertEqual([(a["email"], a["status"]) for a in visit["attendees"]], [("jana@client.example", "tentative"), ("kim@client.example", "needs-action")])
        self.assertEqual((first["uid"], moved["uid"]), (f"uid-weekly#{at(2, 9)['dateTime'][:19]}Z", f"uid-weekly#{at(8, 9)['dateTime'][:19]}Z"))
        self.assertEqual(read["calendars"][0]["account"], "hello@agency.example")
        self.assertNotIn("Doctor", str(read))
        # It isn't read again with the next mail, but only after a while.
        again = self.mail.inbox(since=read["cursor"])
        self.assertNotIn("events", again)
        place = json.loads(again["cursor"][len("m365:b:"):])
        self.assertIn("events", self.mail.inbox(since="m365:b:" + json.dumps({**place, "calendar": "2026-01-01T00:00:00Z"})))

    def test_without_the_permission_for_the_calendar_mail_is_still_read_and_it_says_so(self):
        self.fake.state["no_calendar"] = True
        self.fake.add_message("a@client.example", self.fake.ADDRESS, "One", "1")
        read = self.mail.inbox(after="2026-06-01")
        self.assertEqual(len(read["messages"]), 1)
        self.assertIn("Calendars.Read", read["calendar_problem"])
        self.assertFalse("events" in read or "calendars" in read)


if __name__ == "__main__":
    unittest.main()
