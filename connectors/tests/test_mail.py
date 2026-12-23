"""Unit tests for the mail connector's threading (Email): what a message refers to, and a reply that
stays in its thread. Nothing here reaches a server."""

from __future__ import annotations

import base64
import json
import subprocess
import sys
import unittest
import urllib.request
from email.message import EmailMessage
from pathlib import Path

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


class OverSmtp(unittest.TestCase):
    """The same message through the fake SMTP server: CC in the header and the envelope, BCC in the envelope alone."""

    def setUp(self):
        self.fake = subprocess.Popen([sys.executable, str(FAKE)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        ports = json.loads(self.fake.stdout.readline())
        self.http = ports["http"]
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
