"""Draws a page as a scanner would, for the tests: only a picture, with these lines on it.

    py -3 tests/fakes/scan.py pdf "Invoice 4711" "Total 790,87 EUR"     # a PDF of one scanned page, as base64
    py -3 tests/fakes/scan.py png "Invoice 4711"                        # the picture alone
"""

import base64
import io
import sys

from PIL import Image, ImageDraw, ImageFont


def page(lines: list[str]) -> Image.Image:
    """A sheet of A4 at 150 dots an inch, with a line of large type for each."""
    paper = Image.new("L", (1240, 1754), 250)
    pen = ImageDraw.Draw(paper)
    font = ImageFont.load_default(size=38)
    for n, line in enumerate(lines):
        pen.text((120, 160 + n * 80), line, fill=20, font=font)
    return paper


def scan(lines: list[str], kind: str = "pdf") -> bytes:
    out = io.BytesIO()
    if kind == "pdf":
        page(lines).save(out, "PDF", resolution=150)
    else:
        page(lines).save(out, kind.upper())
    return out.getvalue()


if __name__ == "__main__":
    print(base64.b64encode(scan(sys.argv[2:], sys.argv[1])).decode("ascii"))
