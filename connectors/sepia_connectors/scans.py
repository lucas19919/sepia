"""Finds the pages of a file that are only a picture of text, and draws them for a model to read.

A scan is a photograph of paper, so there's nothing in the file to take the words from. This says which pages those are
(`in_pdf`, `in_picture`), and draws them one after another as plain grey pictures (`draw`), which `sepia-worker` has read
by the model set for scans. Nothing here reads a word, and nothing leaves this machine.
"""

from __future__ import annotations

import io
from pathlib import Path

from .base import OwnError

# A page with more text than this says it itself, as a PDF made by a program or a scanner that reads does. One with less
# can still be a scan: a fax writes its number across the top of the picture.
MOST_TEXT = 100
# How much of a page a picture has to cover for the page to be one.
COVERS = 0.5
# How finely a page is drawn, in dots an inch, and the longest side of a picture, so a plan as large as a wall is drawn at
# a size that can still be read.
FINENESS = 200
LONGEST_SIDE = 3500
# A picture smaller than this is a logo or an icon, not a page: its shorter side, then its longer one, in dots.
SMALLEST = (500, 700)
# A picture that would unpack to more dots than this isn't opened.
MOST_DOTS = 120_000_000
# The kinds of picture read. Some phones write a photograph as MPO, which opens as a JPEG.
KINDS = {"JPEG": "image/jpeg", "MPO": "image/jpeg", "PNG": "image/png", "TIFF": "image/tiff", "WEBP": "image/webp", "BMP": "image/bmp"}


class ScanError(OwnError):
    """A scan that couldn't be drawn. Holds Sepia's own words, never what's on it."""


def _said(text: str) -> int:
    return sum(1 for c in text if not c.isspace())


def in_pdf(data: bytes, pages: list[str]) -> list[int]:
    """The pages of a PDF that are only a picture, by number from 1, given the text each has."""
    empty = [n for n, text in enumerate(pages) if _said(text) <= MOST_TEXT]
    if not empty:
        return []
    import pypdfium2
    from pypdfium2.raw import FPDF_PAGEOBJ_IMAGE

    found = []
    try:
        document = pypdfium2.PdfDocument(data)
    except pypdfium2.PdfiumError:
        # What's wrong with it is for whoever takes its text to say.
        return []
    try:
        for n in empty:
            if n >= len(document):
                break
            page = document[n]
            left, bottom, right, top = page.get_bbox()
            covered = 0.0
            for picture in page.get_objects(filter=[FPDF_PAGEOBJ_IMAGE], max_depth=4):
                x0, y0, x1, y1 = picture.get_bounds()
                covered += max(0.0, min(x1, right) - max(x0, left)) * max(0.0, min(y1, top) - max(y0, bottom))
            if covered >= COVERS * max(1.0, (right - left) * (top - bottom)):
                found.append(n + 1)
            page.close()
    except pypdfium2.PdfiumError:
        return found
    finally:
        document.close()
    return found


def _open(data: bytes):
    """A picture, opened but not unpacked, or nothing if it's no picture or one of a kind that's never a page."""
    from PIL import Image

    try:
        picture = Image.open(io.BytesIO(data), formats=[k for k in KINDS if k != "MPO"])
    except (OSError, SyntaxError, ValueError, Image.DecompressionBombError):
        return None
    return picture if picture.width * picture.height <= MOST_DOTS else None


def _too_large() -> type[Exception]:
    from PIL import Image

    return Image.DecompressionBombError


def _sides(picture) -> bool:
    return min(picture.size) >= SMALLEST[0] and max(picture.size) >= SMALLEST[1]


def in_picture(data: bytes) -> tuple[str, int] | None:
    """What kind of picture this is, and how many pages it has, or nothing if it isn't one that could be a page. A fax or a
    scanner can put several pages in one TIFF."""
    picture = _open(data)
    if picture is None or not _sides(picture):
        return None
    return KINDS[picture.format], max(1, getattr(picture, "n_frames", 1)) if picture.format == "TIFF" else 1


def _grey(picture):
    """A picture as the paper looks: turned as the camera held it, on white, and no larger than is read."""
    from PIL import Image, ImageOps

    picture = ImageOps.exif_transpose(picture)
    if "A" in picture.getbands() or "transparency" in picture.info:
        picture = picture.convert("RGBA")
        picture = Image.alpha_composite(Image.new("RGBA", picture.size, "white"), picture)
    picture = picture.convert("L")
    picture.thumbnail((LONGEST_SIDE, LONGEST_SIDE), Image.LANCZOS)
    return picture


def draw(path: Path, out_dir: Path, pages: list[int]) -> dict:
    """Draws these pages of a file into a folder, and says which each is. One the file hasn't got is left out."""
    data = Path(path).read_bytes()
    out_dir.mkdir(parents=True, exist_ok=True)
    drawn: list[dict] = []

    def keep(number: int, picture) -> None:
        name = f"{number}.png"
        _grey(picture).save(out_dir / name, compress_level=1)
        drawn.append({"page": number, "file": name})

    if found := in_picture(data):
        try:
            picture = _open(data)
            for number in pages:
                if 1 <= number <= found[1]:
                    picture.seek(number - 1)
                    keep(number, picture)
        except (OSError, EOFError, SyntaxError, ValueError, _too_large()) as e:
            raise ScanError("the picture is damaged, so it couldn't be read") from e
        return {"pages": drawn}

    import pypdfium2

    try:
        document = pypdfium2.PdfDocument(data)
        for number in [n for n in pages if 1 <= n <= len(document)]:
            page = document[number - 1]
            scale = min(FINENESS / 72, LONGEST_SIDE / max(1.0, *page.get_size()))
            keep(number, page.render(scale=scale, grayscale=True).to_pil())
            page.close()
        document.close()
    except pypdfium2.PdfiumError as e:
        raise ScanError("the PDF's pages couldn't be drawn") from e
    return {"pages": drawn}
