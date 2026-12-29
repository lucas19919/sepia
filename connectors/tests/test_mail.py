"""Unit tests for the mail connector's threading (Email): what a message refers to, and a reply that
stays in its thread. Nothing here reaches a server."""

from __future__ import annotations

import base64
import json
import os
import subprocess
import sys
import tempfile
import time
import unittest
import urllib.request
from email.message import EmailMessage
from pathlib import Path
from unittest import mock

from sepia_connectors import base, mail as mail_module
from sepia_connectors.documents import extract_bytes
from sepia_connectors.jmap import Jmap
from sepia_connectors.mail import Mail, MailError
from sepia_connectors.mail_mime import LONGEST_HTML, body_text, files_of

FAKE = Path(__file__).resolve().parents[2] / "tests" / "fakes" / "mail.py"

LOGIN = "smtp://sepia:secret-password@127.0.0.1:2525?security=none&from=hello%40agency.example&imap=1430&imap_security=none"
PROFILE = {
    "operations": {
        "reply": {"params": {"to": {}, "subject": {}, "text": {}, "in_reply_to": {}, "cc": {}, "bcc": {}}},
        "send": {"params": {"to": {}, "subject": {}, "text": {}}},
    }
}


class Threading(unittest.TestCase):
    def setUp(self):
        self.mail = Mail(LOGIN, PROFILE)

    def test_a_message_gives_every_id_it_refers_to_and_who_it_went_to(self):
        raw = (
            "From: Ann Vogt <ann@vogt.example>\r\n"
            "To: Hello <hello@agency.example>, other@agency.example\r\n"
            "Cc: Bob <bob@vogt.example>\r\n"
            "Subject: Re: Our website\r\n"
            "Message-ID: <three@vogt.example>\r\n"
            "In-Reply-To: <two@agency.example>\r\n"
            "References: <one@vogt.example> <two@agency.example>\r\n"
            "\r\n"
            "Thanks, that works.\r\n"
        ).encode()
        read = self.mail.reply(raw)
        self.assertEqual(read["message_id"], "three@vogt.example")
        self.assertEqual(read["refers_to"], ["two@agency.example", "one@vogt.example"])
        # Only the firm's own ids can be Sepia's, as before.
        self.assertEqual(read["answers"], ["two"])
        self.assertEqual(read["to"], ["hello@agency.example", "other@agency.example", "bob@vogt.example"])
        self.assertEqual(read["from"], "ann@vogt.example")

    def test_a_reply_answers_its_message_and_keeps_the_thread(self):
        message = self.mail.compose("reply", {"to": "ann@vogt.example", "subject": "Our website", "text": "Gladly.", "in_reply_to": "three@vogt.example"}, "sepia-7-abc")
        self.assertEqual(message["Subject"], "Re: Our website")
        self.assertEqual(message["In-Reply-To"], "<three@vogt.example>")
        self.assertEqual(message["References"], "<three@vogt.example>")
        again = self.mail.compose("reply", {"to": "ann@vogt.example", "subject": "RE: Our website", "text": "Gladly.", "in_reply_to": "<three@vogt.example>"}, "sepia-7-abd")
        self.assertEqual(again["Subject"], "RE: Our website")

    def test_an_id_that_could_add_a_header_is_refused(self):
        with self.assertRaises(MailError):
            self.mail.compose("reply", {"to": "ann@vogt.example", "subject": "Hi", "text": "x", "in_reply_to": "a@b\r\nBcc: all@x.example"}, "sepia-7-abe")

    def test_an_operation_without_in_reply_to_sends_as_before(self):
        message = self.mail.compose("send", {"to": "ann@vogt.example", "subject": "Digest", "text": "x", "in_reply_to": "three@vogt.example"}, "sepia-8-abc")
        self.assertEqual(message["Subject"], "Digest")
        self.assertIsNone(message["In-Reply-To"])

    def test_the_imap_host_can_differ_and_never_goes_unencrypted_off_this_machine(self):
        self.assertEqual(Mail(LOGIN + "&imap_host=127.0.0.1", PROFILE).imap_host, "127.0.0.1")
        with self.assertRaises(MailError) as refused:
            Mail(LOGIN + "&imap_host=imap.agency.example", PROFILE)
        self.assertNotIn("secret-password", str(refused.exception))



class Files(unittest.TestCase):
    """A finalized record's document goes with a message, and nothing in a file's name or type can add to it."""

    def setUp(self):
        self.mail = Mail(LOGIN, PROFILE)

    def test_a_document_goes_with_the_message_and_its_text_stays_the_body(self):
        pdf = b"%PDF-1.7\n%fake\n"
        given = {"filename": "RE-2026-0001.pdf", "mime_type": "application/pdf", "content_base64": base64.b64encode(pdf).decode()}
        message = self.mail.compose("send", {"to": "ann@vogt.example", "subject": "Invoice", "text": "Attached.", "attachments": [given]}, "sepia-9-abc")
        self.assertEqual(files_of(message), [("RE-2026-0001.pdf", "application/pdf", pdf)])
        self.assertEqual(body_text(message).strip(), "Attached.")

    def test_a_name_or_type_that_could_add_a_header_is_refused(self):
        bad = [
            {"filename": "a.pdf\r\nBcc: all@x.example", "mime_type": "application/pdf", "content_base64": ""},
            {"filename": "a.pdf", "mime_type": "application/pdf; name=x", "content_base64": ""},
            {"filename": "a.pdf", "mime_type": "application/pdf", "content_base64": "not base64!"},
        ]
        for item in bad:
            with self.assertRaises(MailError):
                self.mail.compose("send", {"to": "ann@vogt.example", "subject": "x", "text": "x", "attachments": [item]}, "sepia-9-abd")


class WhatAMessageGives(unittest.TestCase):
    """Beside its text, a message read gives its Cc alone, its HTML as it came, and every file it carries."""

    def setUp(self):
        self.mail = Mail(LOGIN, PROFILE)

    def test_cc_html_and_every_file(self):
        message = EmailMessage()
        message["From"] = "Ann Vogt <ann@vogt.example>"
        message["To"] = "hello@agency.example"
        message["Cc"] = "Bob <Bob@Vogt.example>, carla@vogt.example"
        message["Subject"] = "Plans"
        message["Message-ID"] = "<p1@vogt.example>"
        message.set_content("See the plans.")
        message.add_alternative("<p>See the <b>plans</b> &mdash; caf\u00e9.</p>", subtype="html", cte="quoted-printable")
        message.add_attachment(b"%PDF-1.4\n%nothing\n", maintype="application", subtype="pdf", filename="plan.pdf")
        message.add_attachment(b"\x89PNG\r\n\x1a\n" + b"\0" * 100, maintype="image", subtype="png", filename="photo.png")
        read = self.mail.reply(bytes(message))
        self.assertEqual(read["cc"], ["bob@vogt.example", "carla@vogt.example"])
        self.assertEqual(read["to"], ["hello@agency.example", "bob@vogt.example", "carla@vogt.example"], "`to` still holds To and Cc")
        self.assertEqual(read["html"].strip(), "<p>See the <b>plans</b> &mdash; caf\u00e9.</p>")
        self.assertEqual(read["text"], "See the plans.")
        self.assertEqual(read["files"], [
            {"name": "plan.pdf", "type": "application/pdf", "size": 18},
            {"name": "photo.png", "type": "image/png", "size": 108},
        ])
        self.assertEqual(read["attachments"], 2)
        self.assertNotIn("photo.png", [a.get("filename") for a in read["extracted_attachments"]], "the image isn't text, yet it's still listed")

    def test_plain_mail_has_no_html_and_a_long_html_part_is_cut(self):
        plain = self.mail.reply(b"From: a@vogt.example\r\nTo: hello@agency.example\r\nSubject: Hi\r\n\r\nHello.\r\n")
        self.assertIsNone(plain["html"])
        self.assertEqual((plain["cc"], plain["files"]), ([], []))
        long = EmailMessage()
        long["From"], long["To"], long["Subject"] = "a@vogt.example", "hello@agency.example", "Long"
        long.set_content("<p>" + "x" * (LONGEST_HTML + 5000) + "</p>", subtype="html")
        self.assertEqual(len(self.mail.reply(bytes(long))["html"]), LONGEST_HTML)
        broken = self.mail.reply(b"\xff\xfe not a message")
        self.assertIn("files", broken)

    def html(self, body: str) -> dict:
        return self.mail.reply(b"From: a@vogt.example\r\nTo: hello@agency.example\r\nContent-Type: text/html; charset=utf-8\r\n\r\n" + body.encode())

    def test_html_gives_its_words_without_what_it_quotes_or_runs(self):
        read = self.html(
            "<HEAD><title>T</title><style>p > b { color: red }</style></HEAD><p>Yes, <b>that</b> works&mdash;thanks.</p>"
            "<script>if (1 < 2) alert('no')</Script>Monday<br>or Tuesday, 3 &lt; 4<blockquote type=cite><p>Would it work?</p></blockquote><p>Ann</p>"
        )
        self.assertEqual(read["text"], "Yes, that works\u2014thanks.\n Monday\nor Tuesday, 3 < 4\nAnn")
        self.assertTrue(read["quoted"])
        self.assertFalse(read["truncated"])
        # An element that's never closed takes nothing with it.
        self.assertEqual(self.html("<style>One<blockquote>Two<script>Three")["text"], "OneTwoThree")

    def test_tags_that_are_never_closed_dont_hold_up_the_mailbox(self):
        """A megabyte of them took minutes, while everything else Sepia sends waited."""
        for unit in ("<style>", "<blockquote ", "<", "<script><head><p ", "On a wrote:<br>&gt; b<br>"):
            began = time.perf_counter()
            read = self.html(unit * (1_000_000 // len(unit)))
            self.assertLess(time.perf_counter() - began, 5, unit)
            self.assertNotIn("unreadable", read, unit)
        # A page sent as a file is read by the same rules.
        for unit in ("<script>", "<"):
            began = time.perf_counter()
            extract_bytes((unit * (300_000 // len(unit))).encode(), "page.html")
            self.assertLess(time.perf_counter() - began, 5, unit)

    def test_a_body_too_long_to_look_through_says_it_was_cut(self):
        long = "<p>Yes.</p>" + "<i></i>" * LONGEST_HTML + "<p>But no.</p>"
        read = self.html(long)
        self.assertEqual((read["text"], read["truncated"]), ("Yes.", True))
        # Not when what's past the cut is the message it answers.
        self.assertFalse(self.html("<p>Yes.</p><p>On Monday Ann wrote:</p>" + "<i>Earlier.</i>" * LONGEST_HTML)["truncated"])

    def test_at_most_twenty_files_are_listed(self):
        message = EmailMessage()
        message["From"], message["To"], message["Subject"] = "a@vogt.example", "hello@agency.example", "Many"
        message.set_content("Files.")
        for n in range(25):
            message.add_attachment(b"x" * n, maintype="application", subtype="octet-stream", filename=f"f{n}.bin")
        read = self.mail.reply(bytes(message))
        self.assertEqual(len(read["files"]), 20)
        self.assertEqual(read["attachments"], 25)
        self.assertEqual(read["files"][3], {"name": "f3.bin", "type": "application/octet-stream", "size": 3})


class Copies(unittest.TestCase):
    """CC goes in the Cc header, BCC only in the envelope, and each address is checked as `to` is."""

    def setUp(self):
        self.mail = Mail(LOGIN, PROFILE)

    def test_cc_is_a_header_and_bcc_never_is(self):
        message = self.mail.compose("reply", {"to": "ann@vogt.example", "subject": "Plans", "text": "Sure.", "cc": "bob@vogt.example, carla@vogt.example", "bcc": ["boss@agency.example"]}, "sepia-10-a")
        self.assertEqual(message["Cc"], "bob@vogt.example, carla@vogt.example")
        self.assertIsNone(message["Bcc"])
        self.assertNotIn("boss@agency.example", message.as_string())
        self.assertEqual(self.mail.copies("reply", {"to": "ann@vogt.example", "cc": "ann@vogt.example; bob@vogt.example", "bcc": "bob@vogt.example,,boss@agency.example"}), (["bob@vogt.example"], ["boss@agency.example"]))
        self.assertIsNone(self.mail.compose("reply", {"to": "ann@vogt.example", "subject": "x", "text": "x", "cc": ""}, "sepia-10-b")["Cc"])

    def test_a_bad_address_is_refused_by_its_field_and_place(self):
        for field, value in (("cc", "bob@vogt.example, not an address"), ("bcc", "x@y.example\r\nBcc: all@x.example"), ("cc", [3])):
            with self.assertRaises(MailError) as caught:
                self.mail.compose("reply", {"to": "ann@vogt.example", "subject": "x", "text": "x", field: value}, "sepia-11-a")
            said = str(caught.exception)
            self.assertIn(f"`{field}`", said)
            self.assertNotIn("all@x.example", said)
            self.assertNotIn("not an address", said)
        with self.assertRaises(MailError) as caught:
            self.mail.compose("reply", {"to": "ann@vogt.example", "subject": "x", "text": "x", "cc": ",".join(f"p{n}@vogt.example" for n in range(51))}, "sepia-11-b")
        self.assertIn("more than 50", str(caught.exception))

    def test_an_operation_that_doesnt_declare_copies_refuses_them(self):
        with self.assertRaises(MailError) as caught:
            self.mail.compose("send", {"to": "ann@vogt.example", "subject": "x", "text": "x", "bcc": "boss@agency.example"}, "sepia-12-a")
        self.assertIn("doesn't take `bcc`", str(caught.exception))
        self.assertEqual(self.mail.write("send", {"to": "ann@vogt.example", "subject": "x", "text": "x", "cc": "b@vogt.example"}, "sepia-12-b")["outcome"], "rejected")


class OnAPrivateNetwork(unittest.TestCase):
    """In production a mail server on a private network is reached only at the host and port pinned for the source, as a
    database is. Nothing here reaches a server: what would be connected to is kept instead."""

    def setUp(self):
        self.reached = []

        def refuses(host, port, **_):
            self.reached.append((host, port))
            raise ConnectionRefusedError

        # The names of a firm's own network, as its own name server gives them.
        def looked_up(host, port, **_):
            address = {"mail.firm.example": "10.0.0.5", "stalwart": "172.18.0.5", "mail.example.com": "93.184.216.34", "here.example": "127.0.0.1"}[host]
            return [(2, 1, 6, "", (address, port))]

        kept = {k: v for k, v in os.environ.items() if k not in ("SEPIA_PROD", "SEPIA_PRIVATE_PEER", "SEPIA_ALLOW_LOCAL_SERVICES")}
        for patched in (
            mock.patch.dict(os.environ, kept, clear=True),
            mock.patch.object(mail_module.smtplib, "SMTP", refuses),
            mock.patch.object(mail_module.imaplib, "IMAP4_SSL", refuses),
            mock.patch.object(mail_module, "ATTEMPTS", 1),
            mock.patch("socket.getaddrinfo", looked_up),
        ):
            patched.start()
            self.addCleanup(patched.stop)

    def login(self, host: str, extra: str = "") -> str:
        return f"smtp://sepia:secret-password@{host}?from=hello%40agency.example{extra}"

    def send(self, host: str) -> str:
        sent = Mail(self.login(host), PROFILE).write("reply", {"to": "ann@vogt.example", "subject": "Hi", "text": "Hi."}, "sepia-15-a")
        self.assertEqual(sent["outcome"], "rejected")
        self.assertNotIn("secret-password", sent["message"])
        return sent["message"]

    def test_sending_needs_the_pin_in_production(self):
        os.environ["SEPIA_PROD"] = "1"
        for host in ("mail.firm.example:587", "10.0.0.5:587", "mail.firm.example:465"):
            self.assertIn("only once an admin pins exactly that host and port", self.send(host))
        os.environ["SEPIA_PRIVATE_PEER"] = "mail.firm.example:587"
        self.assertIn("only once an admin pins", self.send("mail.firm.example:25"))
        self.assertEqual(self.reached, [])
        self.send("mail.firm.example:587")
        self.send("mail.example.com:587")
        self.assertEqual(self.reached, [("mail.firm.example", 587), ("mail.example.com", 587)], "the pinned one, and one on the internet")

    def test_reading_needs_the_pin_in_production(self):
        os.environ["SEPIA_PROD"] = "1"
        mailbox = Mail(self.login("mail.example.com:587", "&imap=993&imap_host=mail.firm.example"), PROFILE)
        with self.assertRaisesRegex(MailError, "the IMAP server's address is on a private network"):
            mailbox.inbox()
        self.assertEqual(self.reached, [])
        os.environ["SEPIA_PRIVATE_PEER"] = "mail.firm.example:993"
        with self.assertRaisesRegex(MailError, "couldn't be reached"):
            mailbox.inbox()
        self.assertEqual(self.reached, [("mail.firm.example", 993)])

    def test_a_server_pinned_for_sending_is_read_too(self):
        os.environ["SEPIA_PROD"] = "1"
        os.environ["SEPIA_PRIVATE_PEER"] = "mail.firm.example:587"
        with self.assertRaisesRegex(MailError, "couldn't be reached"):
            Mail(self.login("mail.firm.example:587", "&imap=993"), PROFILE).inbox()
        self.assertEqual(self.reached, [("mail.firm.example", 993)])
        for extra in ("&imap=8443", "&imap=993&imap_host=10.0.0.5"):
            with self.assertRaisesRegex(MailError, "the IMAP server's address is on a private network"):
                Mail(self.login("mail.firm.example:587", extra), PROFILE).inbox()
        self.assertEqual(len(self.reached), 1, "another port, and another name, aren't pinned")

    def test_jmap_needs_the_pin_in_production_and_the_managed_servers_own_works(self):
        os.environ["SEPIA_PROD"] = "1"
        firms, managed = "jmaps://u:secret-password@mail.firm.example?from=a%40b.example", "jmap://sepia-master:s@stalwart:8080?master=1&from=a%40b.example"
        for login in (firms, managed):
            with self.assertRaises(MailError) as caught:
                Jmap(login, PROFILE)
            self.assertNotIn("secret-password", str(caught.exception))
        for login, pin in ((firms, "mail.firm.example:443"), (managed, "stalwart:8080")):
            os.environ["SEPIA_PRIVATE_PEER"] = pin
            self.assertEqual(f"{Jmap(login, PROFILE).host}:{Jmap(login, PROFILE).port}", pin)
        self.assertEqual(Jmap("jmaps://u:p@mail.example.com?from=a%40b.example", PROFILE).port, 443)

    def test_this_machines_own_is_only_for_development(self):
        here = "smtp://sepia:secret-password@127.0.0.1:2525?security=none&from=hello%40agency.example"
        sent = lambda login: Mail(login, PROFILE).write("reply", {"to": "ann@vogt.example", "subject": "Hi", "text": "Hi."}, "sepia-15-b")  # noqa: E731
        sent(here)
        self.send("mail.firm.example:587")
        self.assertEqual(self.reached, [("127.0.0.1", 2525), ("mail.firm.example", 587)])
        # A name that only points here says so, and works where local services are allowed.
        self.assertIn("SEPIA_ALLOW_LOCAL_SERVICES", self.send("here.example:587"))
        os.environ["SEPIA_ALLOW_LOCAL_SERVICES"] = "1"
        self.send("here.example:587")
        self.assertEqual(self.reached[2:], [("here.example", 587)])
        # Production never sets that, so there nothing on this machine is reached.
        os.environ.pop("SEPIA_ALLOW_LOCAL_SERVICES")
        os.environ["SEPIA_PROD"] = "1"
        self.assertIn("on this machine", sent(here)["message"])
        with self.assertRaises(MailError):
            Jmap("jmap://u:p@127.0.0.1:8080?from=a%40b.example", PROFILE)
        self.assertEqual(len(self.reached), 3)


class OneBadMessage(unittest.TestCase):
    """A message that can't be read never stops the ones after it, and the worker hears which one a read stopped on."""

    class Folder:
        """An IMAP folder of three messages, whose second the server won't give."""

        def select(self, *_, **__):
            return "OK", []

        def response(self, name):
            return name, [b"7" if name == "UIDVALIDITY" else b"4"]

        def uid(self, command, *asked):
            if command == "SEARCH":
                return "OK", [b"1 2 3"]
            if asked[0] == "2":
                return "NO", [b"secret-password can't read it"]
            return "OK", [(b"", f"From: ann@vogt.example\r\nSubject: Number {asked[0]}\r\n\r\nHi.\r\n".encode())]

        def logout(self):
            pass

        close = logout

    def setUp(self):
        self.heard = []
        base.telling(self.heard.append)
        self.addCleanup(base.telling, None)
        patched = mock.patch.object(Mail, "_imap", lambda _: self.Folder())
        patched.start()
        self.addCleanup(patched.stop)

    def test_the_worker_hears_which_message_a_read_stopped_on_and_can_have_it_passed_over(self):
        mailbox = Mail(LOGIN, PROFILE)
        with self.assertRaisesRegex(MailError, "didn't give a message it listed") as caught:
            mailbox.inbox("7:0")
        self.assertNotIn("secret-password", str(caught.exception))
        self.assertEqual(self.heard, [{"at": "7:1"}, {"at": None}, {"at": "7:2"}], "the second was never done")
        mailbox.pass_over = {"7:2"}
        read = mailbox.inbox("7:0")
        self.assertEqual([m["subject"] for m in read["messages"]], ["Number 1", "", "Number 3"])
        self.assertEqual((read["last"], read["messages"][1]["uid"]), (3, 2))
        self.assertEqual(read["messages"][1]["text"], "Sepia couldn't read this message. Open it in its mailbox.")
        self.assertIn("unreadable", read["messages"][1])

    def test_an_error_nobody_foresaw_in_one_message_is_only_its_own(self):
        mailbox = Mail(LOGIN, PROFILE)
        self.assertEqual(mailbox.one("a", lambda: json.loads("{"))["unreadable"], "JSONDecodeError")
        with self.assertRaises(ConnectionResetError):
            mailbox.one("a", mock.Mock(side_effect=ConnectionResetError))


class OverSmtp(unittest.TestCase):
    """The same message through the fake SMTP server: CC in the header and the envelope, BCC in the envelope alone."""

    def setUp(self):
        self.fake = subprocess.Popen([sys.executable, str(FAKE)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        ports = json.loads(self.fake.stdout.readline())
        self.http, self.imap = ports["http"], ports["imap"]
        self.login = f"smtp://sepia:mail-test-password@127.0.0.1:{ports['smtp']}?security=none&from=hello%40agency.example"

    def tearDown(self):
        self.fake.stdin.close()
        self.fake.wait(10)
        self.fake.stdout.close()

    def control(self, method: str, path: str, body=None):
        data = json.dumps(body).encode() if body is not None else None
        with urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:{self.http}{path}", data=data, method=method), timeout=10) as answer:
            return json.loads(answer.read())

    def test_cc_goes_in_the_header_and_bcc_only_in_the_envelope(self):
        params = {"to": "ann@vogt.example", "subject": "Plans", "text": "Here they are.", "cc": "bob@vogt.example", "bcc": "boss@agency.example, files@agency.example"}
        done = Mail(self.login, PROFILE).write("reply", params, "sepia-13-a")
        self.assertEqual(done["outcome"], "done", done)
        sent = self.control("GET", "/_sent")
        self.assertEqual(len(sent), 1)
        self.assertEqual(sent[0]["to"], ["ann@vogt.example", "bob@vogt.example", "boss@agency.example", "files@agency.example"])
        self.assertEqual(sent[0]["cc"], ["bob@vogt.example"])
        self.assertEqual(sent[0]["bcc"], ["boss@agency.example", "files@agency.example"])
        self.assertEqual(sent[0]["header_bcc"], "")
        self.assertEqual(sent[0]["header_to"], "ann@vogt.example")

    def test_the_worker_can_have_a_message_passed_over(self):
        for n in (1, 2):
            self.control("POST", "/_receive", {"from": "ann@vogt.example", "to": "hello@agency.example", "subject": f"Number {n}", "text": "Hi."})
        with tempfile.TemporaryDirectory() as folder:
            profile = Path(folder) / "mail.yaml"
            profile.write_text(json.dumps(PROFILE), encoding="utf-8")
            args = ["read_changes", "--connector", "mail", "--dsn-env", "POST_DSN", "--profile", str(profile)]
            env = {**os.environ, "PYTHONPATH": str(Path(__file__).resolve().parents[1]), "POST_DSN": f"{self.login}&imap={self.imap}&imap_security=none"}
            served = subprocess.Popen([sys.executable, "-m", "sepia_connectors", "serve"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env)

            def ask(*more: str) -> list:
                served.stdin.write(json.dumps({"args": [*args, *more]}) + "\n")
                served.stdin.flush()
                said = [json.loads(served.stdout.readline())]
                while "code" not in said[-1]:
                    said.append(json.loads(served.stdout.readline()))
                return said

            *told, answer = ask()
            self.assertEqual([m["subject"] for m in json.loads(answer["out"])["messages"]], ["Number 1", "Number 2"])
            first, second = [t["at"] for t in told if t.get("at")]
            self.assertEqual(told, [{"at": first}, {"at": None}, {"at": second}, {"at": None}])
            *told, answer = ask("--pass-over", json.dumps([first]))
            self.assertEqual([m["subject"] for m in json.loads(answer["out"])["messages"]], ["", "Number 2"])
            self.assertEqual(told, [{"at": second}, {"at": None}])
            served.stdin.close()
            served.wait(30)
            served.stdout.close()

    def test_a_refused_copy_sends_nothing_and_the_error_quotes_nothing(self):
        self.control("POST", "/_fail", {"mode": "refuse_recipient", "times": 1})
        refused = Mail(self.login, PROFILE).write("reply", {"to": "ann@vogt.example", "subject": "x", "text": "x", "bcc": "boss@agency.example"}, "sepia-14-a")
        self.assertEqual(refused["outcome"], "rejected", refused)
        self.assertEqual(self.control("GET", "/_sent"), [])
        wrong = self.login.replace("mail-test-password", "not-the-password-5512")
        rejected = Mail(wrong, PROFILE).write("reply", {"to": "ann@vogt.example", "subject": "x", "text": "x", "cc": "bob@vogt.example", "bcc": "boss@agency.example"}, "sepia-14-b")
        self.assertEqual(rejected["outcome"], "rejected")
        for said in (json.dumps(refused), json.dumps(rejected)):
            self.assertNotIn("not-the-password-5512", said)
            self.assertNotIn("mail-test-password", said)
            self.assertNotIn("boss@agency.example", said)


if __name__ == "__main__":
    unittest.main()
