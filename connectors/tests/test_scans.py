"""Finding the pages that are only a picture, and drawing them to be read. What reads them is `sepia_search::scan`."""

from __future__ import annotations

import base64
import io
import sys
import tempfile
import unittest
from email.message import EmailMessage
from pathlib import Path

from PIL import Image
from sepia_connectors.documents import DocumentError, extract_bytes
from sepia_connectors.mail_mime import read_message
from sepia_connectors.scans import LONGEST_SIDE, ScanError, draw

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests" / "fakes"))
from scan import page, scan  # noqa: E402

LETTER = ["A letter a program wrote, with words of its own on every line."] * 4


def _pdf(*pages: tuple[list[str], list[str]]) -> bytes:
    """A PDF whose pages each have a scan of some lines, and some text of their own, or either."""
    from reportlab.lib.pagesizes import A4
    from reportlab.lib.utils import ImageReader
    from reportlab.pdfgen.canvas import Canvas

    out = io.BytesIO()
    canvas = Canvas(out, A4)
    for scanned, typed in pages:
        if scanned:
            canvas.drawImage(ImageReader(page(scanned).convert("RGB")), 0, 0, *A4)
        for n, line in enumerate(typed):
            canvas.drawString(60, 780 - n * 16, line)
        canvas.showPage()
    canvas.save()
    return out.getvalue()


class Scans(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.dir = Path(folder.name)

    def drawn(self, data: bytes, pages: list[int]) -> list[int]:
        (self.dir / "file").write_bytes(data)
        return [p["page"] for p in draw(self.dir / "file", self.dir / "out", pages)["pages"]]

    def test_only_a_page_that_is_a_picture_is_a_scan(self):
        # A letter, a fax with its number across the top, a page left blank, and a scan with its words behind it.
        pdf = _pdf(([], LETTER), (["Order 4711"], ["FAX 0871 4471 p. 2"]), ([], ["left blank"]), (["Order 4711"], LETTER))
        said = extract_bytes(pdf, "orders.pdf")
        self.assertEqual((said["scans"], said["page_count"]), ([2], 4))
        self.assertEqual(extract_bytes(_pdf(([], LETTER)), "letter.pdf")["scans"], [])

    def test_what_is_read_on_a_scan_is_its_pages_text(self):
        pdf = _pdf(([], LETTER), (["Order 4711"], ["FAX 0871 4471 p. 2"]))
        said = extract_bytes(pdf, "orders.pdf", read={2: "Order 4711\nBolts | 24", 1: "never asked for"})
        self.assertEqual([c["text"] for c in said["chunks"] if c["page"] == 2], ["Order 4711\nBolts | 24"])
        self.assertNotIn("never asked for", str(said["chunks"]))
        # Nothing found on it leaves what the page said by itself.
        self.assertIn("FAX", str(extract_bytes(pdf, "orders.pdf", read={2: ""})["chunks"]))

    def test_a_picture_is_a_page_only_when_it_is_large_enough(self):
        said = extract_bytes(scan(["Receipt 12"], "png"), "receipt.png", "image/png")
        self.assertEqual((said["scans"], said["chunks"], said["mime_type"]), ([1], [], "image/png"))
        logo = io.BytesIO()
        Image.new("RGB", (240, 80), "red").save(logo, "PNG")
        for data in (logo.getvalue(), b"\x89PNG\r\n\x1a\n" + b"\0" * 100):
            with self.assertRaises(DocumentError):
                extract_bytes(data, "logo.png", "image/png")

    def test_a_fax_with_several_pages_in_one_picture(self):
        fax = io.BytesIO()
        page(["Page one"]).save(fax, "TIFF", save_all=True, append_images=[page(["Page two"])])
        self.assertEqual(extract_bytes(fax.getvalue(), "fax.tif")["scans"], [1, 2])
        self.assertEqual(self.drawn(fax.getvalue(), [2]), [2])

    def test_only_the_pages_asked_for_are_drawn_and_none_too_large(self):
        pdf = _pdf((["One"], []), (["Two"], []), (["Three"], []))
        self.assertEqual(self.drawn(pdf, [1, 3, 9]), [1, 3])
        with Image.open(self.dir / "out" / "3.png") as three:
            self.assertEqual(three.mode, "L")
        wall = io.BytesIO()
        Image.new("L", (9000, 3000), 255).save(wall, "PNG")
        self.assertEqual(self.drawn(wall.getvalue(), [1]), [1])
        with Image.open(self.dir / "out" / "1.png") as drawn:
            self.assertEqual(max(drawn.size), LONGEST_SIDE)

    def test_a_damaged_picture_says_so_and_nothing_else(self):
        with self.assertRaises(ScanError) as said:
            self.drawn(scan(["Secret plan"], "png")[:4000], [1])
        self.assertNotIn("Secret", str(said.exception))

    def test_a_scan_in_an_email_goes_along_until_it_is_read(self):
        message = EmailMessage()
        message["From"], message["To"], message["Subject"] = "ann@vogt.example", "hello@agency.example", "Invoice"
        message.set_content("Attached.")
        scanned, typed = scan(["Invoice 4711"]), _pdf(([], LETTER))
        for name, data in (("scan.pdf", scanned), ("letter.pdf", typed)):
            message.add_attachment(data, maintype="application", subtype="pdf", filename=name)
        first, second = read_message(bytes(message), "hello@agency.example")["extracted_attachments"]
        self.assertEqual((first["scans"], base64.b64decode(first["bytes"])), ([1], scanned))
        self.assertNotIn("bytes", second)


if __name__ == "__main__":
    unittest.main()
