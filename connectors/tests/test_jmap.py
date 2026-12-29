"""The mail connector over JMAP (Email), as Stalwart speaks it, against the fake in tests/fakes/jmap.py:
reading the Inbox and Sent into threads, reading on from the account's state, sending an approved reply with
EmailSubmission, and the login going nowhere but the server's own host, nor into any message."""

from __future__ import annotations

import json
import subprocess
import sys
import unittest
import urllib.request
from pathlib import Path
from unittest import mock

from sepia_connectors import jmap as jmap_module
from sepia_connectors.__main__ import open_connector
from sepia_connectors.jmap import Jmap
from sepia_connectors.mail import Mail, MailError

FAKE = Path(__file__).resolve().parents[2] / "tests" / "fakes" / "jmap.py"
PROFILE = {"operations": {"reply": {"params": {"to": {}, "subject": {}, "text": {}, "in_reply_to": {}, "cc": {}, "bcc": {}}}}}


class FakeServer:
    def setUp(self):
        self.fake = subprocess.Popen([sys.executable, str(FAKE)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.port = json.loads(self.fake.stdout.readline())["http"]
        self.login = f"jmap://sepia:mail-test-password@127.0.0.1:{self.port}?from=hello%40agency.example"

    def tearDown(self):
        self.fake.stdin.close()
        self.fake.wait(10)
        self.fake.stdout.close()

    def control(self, method: str, path: str, body=None):
        data = json.dumps(body).encode() if body is not None else None
        request = urllib.request.Request(f"http://127.0.0.1:{self.port}{path}", data=data, method=method)
        with urllib.request.urlopen(request, timeout=10) as answer:
            return json.loads(answer.read())

    def receive(self, **message):
        return self.control("POST", "/_receive", message)

    def jmap(self, login=None) -> Jmap:
        return Jmap(login or self.login, PROFILE)


class Stalwart(FakeServer, unittest.TestCase):

    def test_a_jmaps_login_opens_the_jmap_side_and_an_smtp_one_the_imap_side(self):
        with_profile = Path(__file__).with_name("_profile.json")
        with_profile.write_text(json.dumps(PROFILE))
        try:
            self.assertIsInstance(open_connector("mail", self.login, profile=str(with_profile)), Jmap)
            smtp = open_connector("mail", "smtp://u:p@127.0.0.1:25?security=none&from=a%40b.example", profile=str(with_profile))
            self.assertIs(type(smtp), Mail)
        finally:
            with_profile.unlink()

    def test_the_first_read_takes_inbox_and_sent_as_threads_and_the_next_reads_only_what_changed(self):
        ours = self.receive(**{"from": "hello@agency.example", "to": "ann@vogt.example", "mailbox": "sent", "subject": "Your website", "text": "Here's the plan.", "message_id": "<o1@agency.example>"})
        first = self.receive(**{"from": "Ann Vogt <ann@vogt.example>", "subject": "Re: Your website", "text": "Looks good.", "message_id": "<a1@vogt.example>", "in_reply_to": "<o1@agency.example>"})
        # Threaded by the server alone: it names nothing, but the server put it in Ann's thread.
        loose = self.receive(**{"from": "ann@vogt.example", "subject": "Your website", "text": "One more thing.", "message_id": "<a2@vogt.example>", "thread_of": "<a1@vogt.example>"})
        self.receive(**{"from": "hello@agency.example", "to": "x@other.example", "mailbox": "sent", "subject": "Newsletter", "text": "News."})
        read = self.jmap().inbox(None, "2020-01-01")
        self.assertTrue(read["cursor"].startswith("jmap:s:"), read)
        self.assertFalse(read["more"])
        by_id = {m["message_id"]: m for m in read["messages"]}
        self.assertEqual(by_id["o1@agency.example"]["own"], True)
        self.assertEqual(by_id["a1@vogt.example"]["own"], False)
        self.assertEqual(by_id["a1@vogt.example"]["thread"], ours["threadId"])
        self.assertEqual(by_id["a2@vogt.example"]["thread"], first["threadId"])
        self.assertEqual(loose["threadId"], first["threadId"])
        self.assertEqual(by_id["a1@vogt.example"]["text"], "Looks good.")
        self.assertEqual(by_id["a1@vogt.example"]["refers_to"], ["o1@agency.example"])
        self.assertEqual(by_id["a1@vogt.example"]["answers"], ["o1"], "an id on our own domain can be Sepia's")
        self.assertTrue(all(m["key"].startswith("jmap-") for m in read["messages"]))

        # The next read asks only what changed since.
        self.receive(**{"from": "ann@vogt.example", "subject": "Re: Your website", "text": "Thanks!", "message_id": "<a3@vogt.example>", "in_reply_to": "<a2@vogt.example>"})
        again = self.jmap().inbox(read["cursor"])
        self.assertEqual([m["message_id"] for m in again["messages"]], ["a3@vogt.example"])
        self.assertEqual(again["messages"][0]["thread"], first["threadId"])
        calls = [c for r in self.control("GET", "/_requests") for c in r["calls"]]
        self.assertIn("Email/changes", calls)
        self.assertIn("Thread/get", calls)
        self.assertNotIn("EmailSubmission/set", calls, "reading never sends")
        self.assertEqual(self.jmap().inbox(again["cursor"])["messages"], [])

    def test_a_state_the_server_cant_read_on_from_starts_again_and_a_big_inbox_is_read_in_pages(self):
        for n in range(53):
            self.receive(**{"from": f"p{n}@outside.example", "subject": f"Hello {n}", "text": "Hi.", "message_id": f"<m{n}@outside.example>"})
        first = self.jmap().inbox(None, "2020-01-01")
        self.assertTrue(first["more"] and first["cursor"].startswith("jmap:q:"), first["cursor"])
        self.assertEqual(len(first["messages"]), 50)
        rest = self.jmap().inbox(first["cursor"])
        self.assertEqual(len(rest["messages"]), 3)
        self.assertFalse(rest["more"])
        self.control("POST", "/_fail", {"mode": "changes"})
        restarted = self.jmap().inbox(rest["cursor"])
        self.assertTrue(restarted["cursor"].startswith("jmap:"), restarted)

    def test_a_message_too_big_to_read_is_left_for_a_person_and_the_rest_are_read(self):
        big = self.receive(**{"from": "ann@vogt.example", "subject": "Photos", "text": "x" * 9000, "message_id": "<a1@vogt.example>"})
        self.receive(**{"from": "ann@vogt.example", "subject": "Hours", "text": "When?", "message_id": "<a2@vogt.example>"})
        with mock.patch.object(jmap_module, "LONGEST_MESSAGE", 5000):
            read = self.jmap().inbox(None, "2020-01-01")
        self.assertEqual(sorted(m["subject"] for m in read["messages"]), ["", "Hours"])
        left = next(m for m in read["messages"] if not m["subject"])
        self.assertEqual((left["unreadable"], left["thread"], left["own"]), ("Unreadable", big["threadId"], False))
        self.assertTrue(left["key"].startswith("jmap-"))

    def test_an_approved_reply_is_submitted_in_its_thread_and_moved_to_sent(self):
        first = self.receive(**{"from": "ann@vogt.example", "subject": "Opening hours", "text": "When?", "message_id": "<a1@vogt.example>"})
        done = self.jmap().write("reply", {"to": "ann@vogt.example", "subject": "Opening hours", "text": "At nine.", "in_reply_to": "a1@vogt.example"}, "sepia-7-abc")
        self.assertEqual(done["outcome"], "done", done)
        self.assertEqual(done["result"]["message_id"], "<sepia-7-abc@agency.example>")
        self.assertEqual(done["result"]["thread"], first["threadId"])
        sent = self.control("GET", "/_sent")
        self.assertEqual(len(sent), 1)
        self.assertEqual((sent[0]["to"], sent[0]["subject"], sent[0]["in_reply_to"]), (["ann@vogt.example"], "Re: Opening hours", "<a1@vogt.example>"))
        self.assertEqual(sent[0]["text"].strip(), "At nine.")
        # It's in Sent now, so the next read gives it as the account's own, in the thread.
        read = self.jmap().inbox(None, "2020-01-01")
        ours = next(m for m in read["messages"] if m["message_id"] == "sepia-7-abc@agency.example")
        self.assertEqual((ours["own"], ours["thread"]), (True, first["threadId"]))

    def test_a_refused_submission_is_rejected_and_one_with_no_answer_is_unsure(self):
        params = {"to": "ann@vogt.example", "subject": "Hi", "text": "Hello."}
        self.control("POST", "/_fail", {"mode": "submission"})
        refused = self.jmap().write("reply", params, "sepia-1-a")
        self.assertEqual(refused["outcome"], "rejected", refused)
        self.assertIn("forbiddenFrom", refused["message"])
        self.assertNotIn("hello@agency.example", refused["message"], "nothing the server said is passed on")
        self.assertEqual(self.control("GET", "/_sent"), [])
        self.control("POST", "/_fail", {"mode": "drop"})
        unsure = self.jmap().write("reply", params, "sepia-2-a")
        self.assertEqual(unsure["outcome"], "unsure", unsure)

    def test_the_login_goes_only_to_the_servers_own_host_and_never_into_a_message(self):
        self.control("POST", "/_session", {"api_host": "localhost"})
        with self.assertRaises(MailError) as caught:
            self.jmap().inbox(None, "2020-01-01")
        self.assertIn("another host", str(caught.exception))
        refused = self.jmap().write("reply", {"to": "ann@vogt.example", "subject": "Hi", "text": "Hello."}, "sepia-3-a")
        self.assertEqual(refused["outcome"], "rejected")
        hosts = {r["host"] for r in self.control("GET", "/_requests")}
        self.assertTrue(all(h.startswith("127.0.0.1") for h in hosts), hosts)
        self.control("POST", "/_session", {"api_host": None})

        wrong = self.login.replace("mail-test-password", "not-the-password-4471")
        with self.assertRaises(MailError) as caught:
            self.jmap(wrong).inbox()
        self.assertIn("refused the login", str(caught.exception))
        self.assertNotIn("not-the-password-4471", str(caught.exception))
        rejected = self.jmap(wrong).write("reply", {"to": "ann@vogt.example", "subject": "Hi", "text": "Hello."}, "sepia-4-a")
        self.assertNotIn("not-the-password-4471", json.dumps(rejected))
        # Plain HTTP only on this machine, and an API key goes as a bearer token.
        with self.assertRaises(MailError) as caught:
            Jmap("jmap://sepia:secret-word-9@mail.example.com?from=a%40b.example", PROFILE)
        self.assertNotIn("secret-word-9", str(caught.exception))
        key = f"jmap://:jmap-test-api-key@127.0.0.1:{self.port}?from=hello%40agency.example"
        self.assertEqual(self.jmap(key).check()["ok"], True)

    def test_sends_a_message_with_pdf_attachment(self):
        import base64
        pdf = b"%PDF-1.4\n%fake-invoice\n"
        out = self.jmap().write(
            "reply",
            {
                "to": "client@example.org",
                "subject": "Invoice RE-2026-0001",
                "text": "Please find your invoice attached.",
                "attachments": [{"filename": "RE-2026-0001.pdf", "mime_type": "application/pdf", "content_base64": base64.b64encode(pdf).decode()}],
            },
            "attach-1",
        )
        self.assertEqual(out["outcome"], "done", out)
        sent = [m for m in self.control("GET", "/_sent") if m["subject"] == "Invoice RE-2026-0001"]
        self.assertEqual(len(sent), 1)
        self.assertEqual(len(sent[0]["attachments"]), 1)
        att = sent[0]["attachments"][0]
        self.assertEqual(att["name"], "RE-2026-0001.pdf")
        self.assertEqual(att["type"], "application/pdf")
        self.assertEqual(base64.b64decode(att["base64"]), pdf)


class NeverToAMetadataService(unittest.TestCase):
    """A mailbox's login is never sent to a cloud's metadata service, over JMAP or IMAP and SMTP, whatever the login
    names it as. Nothing is sent to find out, so this needs no server."""

    def test_a_login_naming_a_metadata_service_is_refused_before_anything_is_sent(self):
        for login in (
            "jmaps://sepia:secret-word-9@169.254.169.254?from=a%40b.example",
            "jmaps://sepia:secret-word-9@metadata.google.internal?from=a%40b.example",
            "jmaps://sepia:secret-word-9@[::ffff:169.254.169.254]?from=a%40b.example",
            "smtp://sepia:secret-word-9@169.254.169.254:587?from=a%40b.example",
            "smtp://sepia:secret-word-9@mail.example.com:587?from=a%40b.example&imap=993&imap_host=169.254.169.254",
        ):
            with self.assertRaises(MailError, msg=login) as caught:
                (Jmap if login.startswith("jmap") else Mail)(login, PROFILE)
            self.assertIn("metadata service", str(caught.exception), login)
            self.assertNotIn("secret-word-9", str(caught.exception))


if __name__ == "__main__":
    unittest.main()


class SeveralMailboxes(FakeServer, unittest.TestCase):
    """The mail server Sepia runs: each of its mailboxes read as Stalwart's master user, each message saying
    which, push from each mailbox's event source, and a reply sent from the `from` mailbox alone."""

    def setUp(self):
        super().setUp()
        self.master = f"jmap://sepia-master:master-test-secret@127.0.0.1:{self.port}?master=1&from=info%40agency.example"

    def many(self, *accounts) -> Jmap:
        jmap = Jmap(self.master, PROFILE)
        jmap.accounts = list(accounts)
        return jmap

    def test_each_mailbox_is_read_as_itself_and_each_message_says_which(self):
        self.receive(**{"account": "info@agency.example", "from": "ann@vogt.example", "subject": "Quote", "text": "A quote, please.", "message_id": "<q1@vogt.example>"})
        self.receive(**{"account": "anna@agency.example", "from": "ben@kunde.example", "subject": "Lunch", "text": "Tuesday?", "message_id": "<l1@kunde.example>"})
        read = self.many("info@agency.example", "anna@agency.example").inbox(None, "2020-01-01")
        by_id = {m["message_id"]: m for m in read["messages"]}
        self.assertEqual(by_id["q1@vogt.example"]["mailbox"], "info@agency.example")
        self.assertEqual(by_id["l1@kunde.example"]["mailbox"], "anna@agency.example")
        self.assertEqual(len({m["key"] for m in read["messages"]}), 2, "keys stay apart across mailboxes")
        self.assertTrue(read["cursor"].startswith("jmap:m:"))
        # Each mailbox reads on from its own place, and one only one of them names isn't read.
        self.receive(**{"account": "anna@agency.example", "from": "ben@kunde.example", "subject": "Re: Lunch", "text": "Or Wednesday.", "message_id": "<l2@kunde.example>", "in_reply_to": "<l1@kunde.example>"})
        again = self.many("info@agency.example", "anna@agency.example").inbox(read["cursor"])
        self.assertEqual([(m["message_id"], m["mailbox"]) for m in again["messages"]], [("l2@kunde.example", "anna@agency.example")])
        only = self.many("info@agency.example").inbox(None, "2020-01-01")
        self.assertEqual({m["mailbox"] for m in only["messages"]}, {"info@agency.example"})
        # Every request signed in as the mailbox it read, and the master secret is in no message.
        mailboxes = {r["mailbox"] for r in self.control("GET", "/_requests") if r["path"].startswith("/jmap")}
        self.assertEqual(mailboxes, {"info@agency.example", "anna@agency.example"})
        self.assertNotIn("master-test-secret", json.dumps(read) + json.dumps(again))

    def test_a_reply_goes_from_the_from_mailbox(self):
        self.receive(**{"account": "anna@agency.example", "from": "ben@kunde.example", "subject": "Lunch", "text": "Tuesday?", "message_id": "<l1@kunde.example>"})
        jmap = self.many("info@agency.example", "anna@agency.example")
        jmap.inbox(None, "2020-01-01")
        done = jmap.write("reply", {"to": "ann@vogt.example", "subject": "Re: Quote", "text": "Attached.", "in_reply_to": "<q1@vogt.example>"}, "k1")
        self.assertEqual(done["outcome"], "done", done)
        self.assertEqual(self.control("GET", "/_sent")[0]["from"], "info@agency.example")

    def test_watch_says_when_a_mailbox_changes(self):
        import threading
        import time as clock

        jmap = self.many("info@agency.example", "anna@agency.example")

        def later():
            clock.sleep(1.0)
            self.receive(**{"account": "anna@agency.example", "from": "ben@kunde.example", "subject": "Ping", "text": "Hi.", "message_id": "<p1@kunde.example>"})

        threading.Thread(target=later, daemon=True).start()
        began = clock.monotonic()
        said = jmap.watch()
        self.assertEqual(said, {"changed": True, "mailboxes": ["anna@agency.example"]})
        # The other mailbox's stream stays quiet for ten seconds, and nobody waits for it.
        self.assertLess(clock.monotonic() - began, 8)

    def test_plain_http_goes_only_to_this_machine_or_the_pinned_host(self):
        import os

        with self.assertRaises(MailError):
            Jmap("jmap://sepia-master:s@stalwart:8080?master=1&from=info%40agency.example", PROFILE)
        os.environ["SEPIA_PRIVATE_PEER"] = "stalwart:8080"
        try:
            self.assertTrue(Jmap("jmap://sepia-master:s@stalwart:8080?master=1&from=info%40agency.example", PROFILE).master)
            with self.assertRaises(MailError):
                Jmap("jmap://sepia-master:s@stalwart:9090?master=1&from=info%40agency.example", PROFILE)
        finally:
            del os.environ["SEPIA_PRIVATE_PEER"]


def _in_days(days: int, hour: int, zone: str):
    """A local start `days` from now at `hour` in `zone`, as JSCalendar writes it, and the same moment in UTC."""
    from datetime import datetime, timedelta, timezone
    from zoneinfo import ZoneInfo

    local = (datetime.now(ZoneInfo(zone)) + timedelta(days=days)).replace(hour=hour, minute=0, second=0, microsecond=0, tzinfo=None)
    return local.isoformat(), local.replace(tzinfo=ZoneInfo(zone)).astimezone(timezone.utc)


def _z(when) -> str:
    return when.strftime("%Y-%m-%dT%H:%M:%SZ")


class CopiesAndWhatAMessageGives(FakeServer, unittest.TestCase):
    """CC in the message and BCC only in the submission's envelope, and a message read giving its Cc and files."""

    def test_cc_is_on_the_message_and_bcc_only_in_the_envelope(self):
        params = {"to": "ann@vogt.example", "subject": "Plans", "text": "Here.", "cc": "bob@vogt.example", "bcc": ["boss@agency.example"]}
        done = self.jmap().write("reply", params, "sepia-20-a")
        self.assertEqual(done["outcome"], "done", done)
        sent = self.control("GET", "/_sent")[0]
        self.assertEqual(sent["to"], ["ann@vogt.example", "bob@vogt.example", "boss@agency.example"])
        self.assertEqual(sent["cc"], ["bob@vogt.example"])
        self.assertEqual(sent["bcc"], ["boss@agency.example"])
        self.assertEqual(sent["header_bcc"], [])
        bad = self.jmap().write("reply", {**params, "bcc": "boss@agency.example, nope"}, "sepia-20-b")
        self.assertEqual(bad["outcome"], "rejected")
        self.assertIn("`bcc`", bad["message"])
        self.assertEqual(len(self.control("GET", "/_sent")), 1, "a bad address sends nothing")

    def test_a_message_read_gives_its_cc_and_every_file(self):
        self.receive(**{"from": "ann@vogt.example", "cc": "Bob@vogt.example", "subject": "Files", "text": "Two files.", "message_id": "<f1@vogt.example>", "attachments": [{"name": "a.txt", "type": "text/plain", "text": "hello"}, {"name": "b.csv", "type": "text/csv", "text": "x,y"}]})
        read = self.jmap().inbox(None, "2020-01-01")
        message = next(m for m in read["messages"] if m["message_id"] == "f1@vogt.example")
        self.assertEqual(message["cc"], ["bob@vogt.example"])
        self.assertIsNone(message["html"])
        self.assertEqual([(f["name"], f["type"], f["size"]) for f in message["files"]], [("a.txt", "text/plain", 5), ("b.csv", "text/csv", 3)])


class MeetingsAndContacts(FakeServer, unittest.TestCase):
    """Each mailbox's events and contact cards come with its mail, their times in UTC, and a server that fails
    at them loses only them."""

    def setUp(self):
        super().setUp()
        self.master = f"jmap://sepia-master:master-test-secret@127.0.0.1:{self.port}?master=1&from=info%40agency.example"

    def many(self, *accounts) -> Jmap:
        jmap = Jmap(self.master, PROFILE)
        jmap.accounts = list(accounts)
        return jmap

    def event(self, **event):
        return self.control("POST", "/_event", event)

    def card(self, **card):
        return self.control("POST", "/_card", card)

    def test_events_and_cards_of_two_mailboxes_with_times_in_utc(self):
        berlin, berlin_utc = _in_days(3, 10, "Europe/Berlin")
        york, york_utc = _in_days(-5, 9, "America/New_York")
        from datetime import timedelta

        self.event(account="info@agency.example", uid="kickoff-1", title="Kickoff", start=berlin, timeZone="Europe/Berlin", duration="PT1H30M",
                   locations={"l1": {"name": "Office, room 2"}},
                   participants={
                       "p1": {"name": "Info", "email": "info@agency.example", "roles": {"owner": True, "attendee": True}, "participationStatus": "accepted"},
                       "p2": {"name": "Ann Vogt", "sendTo": {"imip": "mailto:Ann@Vogt.example"}, "roles": {"attendee": True}, "participationStatus": "tentative"},
                       "p3": {"name": "Bob", "email": "bob@vogt.example", "roles": {"attendee": True}, "participationStatus": "delegated"},
                   })
        self.event(account="anna@agency.example", uid="review-2", title="Review", start=york, timeZone="America/New_York", duration="P1D",
                   utcStart=_z(york_utc), utcEnd=_z(york_utc + timedelta(hours=2)), replyTo={"imip": "mailto:ben@kunde.example"})
        far, _ = _in_days(200, 9, "Europe/Berlin")
        self.event(account="info@agency.example", uid="far-3", title="Too far", start=far, timeZone="Europe/Berlin", duration="PT1H")
        self.event(account="info@agency.example", uid="off-4", title="Called off", start=berlin, timeZone="Europe/Berlin", duration="PT1H", status="cancelled")
        self.card(account="info@agency.example", uid="card-ann", name={"components": [{"kind": "given", "value": "Ann"}, {"kind": "surname", "value": "Vogt"}]},
                  emails={"e1": {"address": "Ann@Vogt.example"}, "e2": {"address": "ann.private@mail.example"}}, phones={"t1": {"number": "tel:+49 30 1234"}},
                  organizations={"o1": {"name": "Vogt GmbH"}})
        self.card(account="anna@agency.example", uid="card-ben", name={"full": "Ben Kunde"}, emails={"e1": {"address": "ben@kunde.example"}})
        self.card(account="anna@agency.example", uid="group-1", kind="group", name={"full": "Everyone"})
        self.receive(**{"account": "info@agency.example", "from": "ann@vogt.example", "subject": "Quote", "text": "Hi.", "message_id": "<q1@vogt.example>"})

        read = self.many("info@agency.example", "anna@agency.example").inbox(None, "2020-01-01")
        self.assertEqual([m["message_id"] for m in read["messages"]], ["q1@vogt.example"], "the mail is read as before")
        self.assertNotIn("calendar_problem", read)
        events = {e["uid"]: e for e in read["events"]}
        self.assertEqual(sorted(events), ["kickoff-1", "review-2"], "only the window, and nothing cancelled")
        # Which days of whose calendar were read whole, so a meeting that's gone from them is known to be.
        self.assertEqual([c["account"] for c in read["calendars"]], ["info@agency.example", "anna@agency.example"])
        self.assertTrue(all(c["from"] < e["starts_at"] < c["to"] for c in read["calendars"] for e in read["events"]), read["calendars"])
        self.assertEqual(events["kickoff-1"], {
            "uid": "kickoff-1", "account": "info@agency.example", "title": "Kickoff",
            "starts_at": _z(berlin_utc), "ends_at": _z(berlin_utc + timedelta(minutes=90)),
            "location": "Office, room 2", "organizer": "info@agency.example",
            "attendees": [
                {"email": "info@agency.example", "name": "Info", "status": "accepted"},
                {"email": "ann@vogt.example", "name": "Ann Vogt", "status": "tentative"},
                {"email": "bob@vogt.example", "name": "Bob", "status": "needs-action"},
            ],
        })
        # The server's own UTC times win over working them out, and the organizer can come from replyTo.
        self.assertEqual((events["review-2"]["account"], events["review-2"]["starts_at"], events["review-2"]["ends_at"]), ("anna@agency.example", _z(york_utc), _z(york_utc + timedelta(hours=2))))
        self.assertEqual(events["review-2"]["organizer"], "ben@kunde.example")
        cards = {c["uid"]: c for c in read["cards"]}
        self.assertEqual(sorted(cards), ["card-ann", "card-ben"], "a group isn't a contact")
        self.assertEqual(cards["card-ann"], {"uid": "card-ann", "account": "info@agency.example", "name": "Ann Vogt", "emails": ["ann@vogt.example", "ann.private@mail.example"], "phone": "+49 30 1234", "company": "Vogt GmbH"})
        self.assertEqual(cards["card-ben"], {"uid": "card-ben", "account": "anna@agency.example", "name": "Ben Kunde", "emails": ["ben@kunde.example"], "phone": None, "company": None})
        calls = [(r["mailbox"], c) for r in self.control("GET", "/_requests") for c in r["calls"]]
        self.assertIn(("anna@agency.example", "CalendarEvent/query"), calls)
        self.assertIn(("info@agency.example", "ContactCard/get"), calls)
        # A read that goes on from the last gives them again, since they're kept by uid.
        again = self.many("info@agency.example", "anna@agency.example").inbox(read["cursor"])
        self.assertEqual(len(again["events"]), 2)

    def test_an_event_that_isnt_public_is_never_read(self):
        start, _ = _in_days(2, 11, "Europe/Berlin")
        for uid, privacy in (("open-1", {}), ("open-2", {"privacy": "public"}), ("doctor-3", {"privacy": "private"}), ("offer-4", {"privacy": "secret"})):
            self.event(uid=uid, title=f"About {uid}", start=start, timeZone="Europe/Berlin", duration="PT1H", **privacy)
        # Whether or not the server works out UTC times, which are asked for on their own.
        for utc in (True, False):
            self.control("POST", "/_session", {"utc": utc})
            read = self.jmap().inbox(None, "2020-01-01")
            self.assertEqual(sorted(e["uid"] for e in read["events"]), ["open-1", "open-2"])
            self.assertNotIn("doctor", json.dumps(read))

    def test_a_single_mailbox_gets_them_too_and_the_server_working_out_utc_is_optional(self):
        berlin, berlin_utc = _in_days(1, 15, "Europe/Berlin")
        self.event(uid="call-1", title="Call", start=berlin, timeZone="Europe/Berlin", duration="PT30M")
        self.control("POST", "/_session", {"utc": False})
        read = self.jmap().inbox(None, "2020-01-01")
        self.assertEqual([(e["uid"], e["account"], e["starts_at"]) for e in read["events"]], [("call-1", "hello@agency.example", _z(berlin_utc))], "worked out from its start when the server won't")
        self.assertEqual(read["cards"], [])

    def test_only_the_first_page_carries_them_and_none_without_the_capability(self):
        for n in range(53):
            self.receive(**{"from": f"p{n}@outside.example", "subject": f"Hello {n}", "text": "Hi.", "message_id": f"<m{n}@outside.example>"})
        start, _ = _in_days(2, 11, "Europe/Berlin")
        self.event(uid="e1", title="One", start=start, timeZone="Europe/Berlin", duration="PT1H")
        first = self.jmap().inbox(None, "2020-01-01")
        self.assertTrue(first["more"])
        self.assertEqual(len(first["events"]), 1)
        rest = self.jmap().inbox(first["cursor"])
        self.assertNotIn("events", rest)
        self.assertNotIn("cards", rest)
        self.control("POST", "/_session", {"without": ["calendars", "contacts"]})
        bare = self.jmap().inbox(rest["cursor"])
        self.assertNotIn("events", bare)
        self.assertNotIn("cards", bare)
        calls = {c for r in self.control("GET", "/_requests") for c in r["calls"]}
        self.assertIn("CalendarEvent/get", calls)

    def test_a_calendar_error_leaves_the_mail_read_and_says_so_without_a_secret(self):
        start, _ = _in_days(2, 11, "Europe/Berlin")
        self.event(account="info@agency.example", uid="e1", title="One", start=start, timeZone="Europe/Berlin", duration="PT1H")
        self.card(account="info@agency.example", uid="c1", name={"full": "Ann"}, emails={"e": {"address": "ann@vogt.example"}})
        self.receive(**{"account": "info@agency.example", "from": "ann@vogt.example", "subject": "Quote", "text": "Hi.", "message_id": "<q1@vogt.example>"})
        self.control("POST", "/_fail", {"mode": "calendars"})
        read = self.many("info@agency.example").inbox(None, "2020-01-01")
        self.assertEqual([m["message_id"] for m in read["messages"]], ["q1@vogt.example"])
        self.assertEqual(read["events"], [])
        self.assertIn("serverFail", read["calendar_problem"])
        self.assertIn("no meetings were read", read["calendar_problem"])
        self.assertEqual([c["uid"] for c in read["cards"]], ["c1"], "contacts still come")
        self.assertNotIn("contacts_problem", read)
        self.control("POST", "/_fail", {"mode": "contacts"})
        single = self.jmap().inbox(None, "2020-01-01")
        self.assertIn("serverFail", single["contacts_problem"])
        said = json.dumps(read) + json.dumps(single)
        for secret in ("master-test-secret", "mail-test-password"):
            self.assertNotIn(secret, said)
