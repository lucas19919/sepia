"""Unit tests for the semantic document extractor and chunker."""

from __future__ import annotations

import io
import unittest

from sepia_connectors.documents import DocumentError, chunk_pages, extract_bytes


def _make_pdf(pages: list[str]) -> bytes:
    """A PDF with one page for each text, written by ReportLab."""
    from reportlab.pdfgen.canvas import Canvas

    out = io.BytesIO()
    canvas = Canvas(out)
    for text in pages:
        canvas.drawString(72, 720, text)
        canvas.showPage()
    canvas.save()
    return out.getvalue()


class DocumentExtractionTests(unittest.TestCase):
    def test_extracts_multipage_pdf_with_page_numbers(self):
        pdf = _make_pdf(
            [
                "Invoice 501325 for Fels Logistik GmbH. Total open balance due 5 December.",
                "Page two terms: payment within 30 days net. Reference PO-4001.",
            ]
        )
        result = extract_bytes(pdf, "invoice_501325.pdf")
        self.assertEqual(result["mime_type"], "application/pdf")
        self.assertEqual(result["page_count"], 2)
        self.assertEqual(result["filename"], "invoice_501325.pdf")
        self.assertEqual(len(result["sha256"]), 64)
        self.assertGreaterEqual(len(result["chunks"]), 2)
        self.assertEqual(result["chunks"][0]["page"], 1)
        self.assertIn("501325", result["chunks"][0]["text"])
        self.assertEqual(result["chunks"][1]["page"], 2)
        self.assertIn("PO-4001", result["chunks"][1]["text"])

    def test_chunks_long_text_with_valid_offsets_and_overlap(self):
        long_text = "\n\n".join(
            f"Paragraph {i}: Supplier G & K Bicycle Corp confirmed delivery of Sport-100 Helmet on 18 December."
            for i in range(25)
        )
        chunks = chunk_pages([long_text], max_chars=400, overlap=80)
        self.assertGreater(len(chunks), 3)
        for idx, chunk in enumerate(chunks):
            self.assertEqual(chunk["chunk_index"], idx)
            self.assertEqual(chunk["page"], 1)
            self.assertEqual(long_text[chunk["char_start"] : chunk["char_end"]], chunk["text"])

    def test_strips_html_scripts_and_tags(self):
        raw = b"<html><head><style>body{color:red}</style><script>alert(1)</script></head><body><h1>Delivery Note</h1><p>Batch 42 shipped.</p></body></html>"
        result = extract_bytes(raw, "notice.html")
        self.assertEqual(result["mime_type"], "text/html")
        self.assertEqual(len(result["chunks"]), 1)
        self.assertIn("Delivery Note", result["chunks"][0]["text"])
        self.assertIn("Batch 42 shipped.", result["chunks"][0]["text"])
        self.assertNotIn("alert(1)", result["chunks"][0]["text"])

    def test_rejects_unsupported_binary(self):
        with self.assertRaises(DocumentError):
            extract_bytes(b"\x89PNG\r\n\x1a\nfake", "photo.png")

    def test_mail_reply_extracts_pdf_attachment(self):
        from email.message import EmailMessage
        from sepia_connectors.mail import Mail

        mail = Mail(
            "smtp://u:p@127.0.0.1:2525?from=buyer@sepia.example&security=none",
            {"operations": {}},
        )
        msg = EmailMessage()
        msg["From"] = "vendor@supplier.example"
        msg["To"] = "buyer@sepia.example"
        msg["Subject"] = "Re: Order 4001"
        msg["In-Reply-To"] = "<run-42@sepia.example>"
        msg.set_content("Attached is our confirmed delivery schedule.")
        pdf = _make_pdf(["Confirmed delivery for PO-4001: 18 December 2026."])
        msg.add_attachment(pdf, maintype="application", subtype="pdf", filename="schedule_4001.pdf")

        parsed = mail.reply(msg.as_bytes())
        self.assertEqual(parsed["attachments"], 1)
        self.assertEqual(len(parsed["extracted_attachments"]), 1)
        att = parsed["extracted_attachments"][0]
        self.assertEqual(att["filename"], "schedule_4001.pdf")
        self.assertIn("PO-4001", att["chunks"][0]["text"])


if __name__ == "__main__":
    unittest.main()
