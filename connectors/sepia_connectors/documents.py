"""Extracts text and citation-indexed chunks from PDFs, Word, PowerPoint and Excel files, plain text, Markdown, HTML,
CSV, and JSON.

Used by both the connector CLI (`python -m sepia_connectors extract --path file.pdf`) and the mail
connector when turning email attachments into searchable, citeable document records. Every chunk
carries its 1-based page number and exact character offsets within that page so Sepia can cite
`Document/<id>#chunk.<n>` with exact page and excerpt provenance.
"""

from __future__ import annotations

import hashlib
import html
import io
import mimetypes
import re
from bisect import bisect_right
from pathlib import Path

from . import office, scans
from .base import OwnError
from .markup import without_elements, without_tags

# Cap on raw extracted bytes so a huge binary file can never stall a worker.
MAX_DOCUMENT_BYTES = 25 * 1024 * 1024
DEFAULT_CHUNK_CHARS = 900
DEFAULT_OVERLAP_CHARS = 120

_WS_LINE = re.compile(r"[ \t]+")
_MULTI_NL = re.compile(r"\n{3,}")
# The room between two cells of a table, on a page as it looks.
_GAP = re.compile(r" {2,}")
# How a table's cells are split on their line, and the most of its first row a passage further down it is given.
_CELL = " | "
MOST_COLUMNS_NAMED = 160
# A line that opens a section: Markdown's `#`, one that names itself, such as `§ 6 Verzug`, `Section 4.2 Delivery` or
# `TOP 3 Prices`, or one that only starts with a number, such as `3 Being ill`. `_sections` says when that last kind
# really is one, because an address and an invoice's lines start with a number too.
_MARKED = re.compile(r"^#{1,6}\s+\S.{0,90}$")
_NAMED = re.compile(
    r"^(?:§+|Art(?:icle|ikel|\.)|Section|Abschnitt|Chapter|Kapitel|TOP|Annex|Anlage)\s*(\d+)[a-z]?(?:\.\d+)*[.:)]?\s+[^\W\d_].{0,80}$"
)
_NUMBERED = re.compile(r"^(\d{1,2})((?:\.\d{1,2}){0,3})[.)]?\s+[^\W\d_][^\d]{1,60}$")


class DocumentError(OwnError):
    """Something about extracting a document. Holds Sepia's own words, never file contents."""


def clean_text(raw: str) -> str:
    """Normalizes extracted text for storage: removes NUL/control characters and trims noisy runs."""
    cleaned = "".join(c for c in raw if c in "\n\t" or (ord(c) >= 32 and ord(c) != 127))
    cleaned = cleaned.replace("\r\n", "\n").replace("\r", "\n")
    cleaned = _WS_LINE.sub(" ", cleaned)
    cleaned = "\n".join(line.strip() for line in cleaned.split("\n"))
    cleaned = _MULTI_NL.sub("\n\n", cleaned)
    return cleaned.strip()


def _strip_html(raw: str) -> str:
    return clean_text(html.unescape(without_tags(without_elements(raw, ("script", "style"), " "), "\n")))


def _with_rows(text: str, laid_out: str) -> str:
    """A page's text with each table row on one line, its cells split by ` | `.

    A PDF gives a table one cell a line, so a price loses what it's the price of. `laid_out` is the same page as it
    looks, where a row's cells stand beside each other with room between them. Only cells that follow one another in
    the text anyway are put on one line, so no word moves, and two columns of prose stay as they are.
    """
    lines = text.split("\n")
    out: list[str] = []
    at = 0
    for row in laid_out.split("\n"):
        cells = [cell for cell in (clean_text(c) for c in _GAP.split(row.strip())) if cell]
        if len(cells) < 2:
            continue
        found = next((n for n in range(at, len(lines) - len(cells) + 1) if lines[n : n + len(cells)] == cells), None)
        if found is not None:
            out += [*lines[at:found], _CELL.join(cells)]
            at = found + len(cells)
    return "\n".join([*out, *lines[at:]])


def _pdf_page(page) -> str:
    text = clean_text(page.extract_text() or "")
    try:
        return _with_rows(text, page.extract_text(extraction_mode="layout") or "")
    except Exception:
        # A font it can't lay out only loses the rows, never the text.
        return text


def extract_pdf_pages(data: bytes) -> list[str]:
    """Extracts one text string per PDF page using pypdf, falling back to PyMuPDF or pdfplumber."""
    try:
        from pypdf import PdfReader

        reader = PdfReader(io.BytesIO(data))
        return [_pdf_page(page) for page in reader.pages]
    except ImportError:
        pass
    except Exception as exc:
        # Fall back if pypdf chokes on an unusual PDF; otherwise surface a clean DocumentError.
        pypdf_err = exc
    else:
        pypdf_err = None

    try:
        import fitz  # type: ignore

        with fitz.open(stream=data, filetype="pdf") as doc:
            return [clean_text(page.get_text("text") or "") for page in doc]
    except ImportError:
        pass
    except Exception:
        pass

    try:
        import pdfplumber  # type: ignore

        with pdfplumber.open(io.BytesIO(data)) as pdf:
            return [clean_text(page.extract_text() or "") for page in pdf.pages]
    except ImportError:
        if pypdf_err is not None:
            raise DocumentError("could not extract text from PDF") from pypdf_err
        raise DocumentError("PDF extraction requires pypdf, PyMuPDF, or pdfplumber")
    except Exception as exc:
        raise DocumentError("could not extract text from PDF") from exc


def _split_page(text: str, max_chars: int, overlap: int) -> list[tuple[int, int, str]]:
    """Splits one page's text into deterministic overlapping spans on paragraph/sentence boundaries."""
    if not text:
        return []
    if len(text) <= max_chars:
        lead = len(text) - len(text.lstrip())
        return [(lead, len(text.rstrip()), text.strip())] if text.strip() else []

    spans: list[tuple[int, int, str]] = []
    start = 0
    total = len(text)
    step_back = max(0, min(overlap, max_chars // 3))

    while start < total:
        end = min(total, start + max_chars)
        if end < total:
            # Prefer a paragraph break, then newline, then sentence end, then whitespace.
            window = text[start:end]
            cut = -1
            for sep in ("\n\n", "\n", ". ", "! ", "? ", "; ", " "):
                pos = window.rfind(sep)
                if pos >= max_chars // 2:
                    cut = pos + (len(sep) if sep not in (" ", "\n", "\n\n") else 0)
                    break
            if cut > 0:
                end = start + cut
        piece = text[start:end].strip()
        if piece:
            # Find exact offsets of the trimmed slice inside `text[start:end]`.
            lead = len(text[start:end]) - len(text[start:end].lstrip())
            c_start = start + lead
            c_end = c_start + len(piece)
            spans.append((c_start, c_end, piece))
        if end >= total:
            break
        next_start = max(start + 1, end - step_back)
        # Advance next_start to a word boundary if it landed mid-word.
        if next_start < total and not text[next_start - 1].isspace():
            ws = text.find(" ", next_start, min(total, next_start + 40))
            if ws != -1:
                next_start = ws + 1
        # A table's row is never begun half way.
        row = text.rfind("\n", start, next_start) + 1
        if start < row < next_start:
            row_end = text.find("\n", row)
            if _CELL in text[row : row_end if row_end != -1 else total]:
                next_start = row
        start = next_start
    return spans


def _sections(text: str, last: int) -> tuple[list[tuple[int, int, str]], int]:
    """Where each section of a page starts and ends, and its heading. What comes before the first heading has none.

    `last` is the number of the section before this page, and the last one here comes back. A line that only starts
    with a number opens a section when it goes on from there, and the next line isn't numbered as well, as an invoice's
    are. So `14 Harbour Road` in an address isn't one.
    """
    starts: list[tuple[int, str]] = [(0, "")]
    lines = text.split("\n")
    at = 0
    for line, below in zip(lines, [*lines[1:], ""]):
        heading = _MARKED.match(line)
        if named := _NAMED.match(line):
            heading, last = named, int(named[1])
        elif (numbered := _NUMBERED.match(line)) and not _NUMBERED.match(below):
            goes_on = [last + 1, last] if numbered[2] else [last + 1]
            if int(numbered[1]) in goes_on:
                heading, last = numbered, int(numbered[1])
        if heading and not line.endswith((".", ",", ";")):
            starts.append((at, line.lstrip("# ").strip()))
        at += len(line) + 1
    ends = [start for start, _ in starts[1:]] + [len(text)]
    found = [(start, end, heading) for (start, heading), end in zip(starts, ends) if text[start:end].strip()]
    return found, last


def _columns_above(text: str) -> tuple[list[int], list[str]]:
    """Where each line of a page starts, and the first row of the table it's further down, or nothing if it isn't in
    one."""
    starts, columns = [], []
    at, first = 0, ""
    for line in text.split("\n"):
        starts.append(at)
        at += len(line) + 1
        if _CELL in line:
            columns.append(first)
            first = first or line[:MOST_COLUMNS_NAMED]
        else:
            columns.append("")
            first = ""
    return starts, columns


def chunk_pages(
    pages: list[str],
    *,
    max_chars: int = DEFAULT_CHUNK_CHARS,
    overlap: int = DEFAULT_OVERLAP_CHARS,
) -> list[dict]:
    """Turns per-page text into a flat ordered list of citeable chunks with 1-based page numbers.

    A chunk never runs over into the next section, and says which one it's in. A section that goes on over the page
    keeps its heading there. One that starts further down a table says the table's first row too, which names its columns.
    """
    chunks: list[dict] = []
    section, number = "", 0
    for page_num, page_text in enumerate(pages, start=1):
        sections, number = _sections(page_text, number)
        lines, columns = _columns_above(page_text)
        for start, end, heading in sections:
            section = heading or section
            for char_start, char_end, piece in _split_page(page_text[start:end], max_chars=max_chars, overlap=overlap):
                chunk = {
                    "chunk_index": len(chunks),
                    "page": page_num,
                    "char_start": start + char_start,
                    "char_end": start + char_end,
                    "text": piece,
                }
                named = [part for part in (section, columns[bisect_right(lines, start + char_start) - 1]) if part]
                if named:
                    chunk["section"] = ": ".join(named)
                chunks.append(chunk)
    return chunks


def guess_mime(filename: str, mime_type: str | None = None) -> str:
    if mime_type and mime_type != "application/octet-stream":
        return mime_type.split(";")[0].strip().lower()
    guessed, _ = mimetypes.guess_type(filename)
    if guessed:
        return guessed.lower()
    ext = Path(filename).suffix.lower()
    if ext == ".pdf":
        return "application/pdf"
    if ext in (".md", ".markdown"):
        return "text/markdown"
    if ext in (".txt", ".log", ".csv", ".tsv"):
        return "text/plain"
    if ext in (".html", ".htm"):
        return "text/html"
    if ext == ".json":
        return "application/json"
    return "application/octet-stream"


def _decoded(data: bytes) -> str:
    """A text file's words. Older Windows programs save them in their own encoding, where `ä` isn't what it is in UTF-8."""
    if data[:2] in (b"\xff\xfe", b"\xfe\xff"):
        return data.decode("utf-16", errors="replace")
    try:
        return data.decode("utf-8-sig")
    except UnicodeDecodeError:
        return data.decode("cp1252", errors="replace")


def extract_bytes(
    data: bytes,
    filename: str,
    mime_type: str | None = None,
    *,
    max_chars: int = DEFAULT_CHUNK_CHARS,
    overlap: int = DEFAULT_OVERLAP_CHARS,
    read: dict[int, str] | None = None,
) -> dict:
    """Extracts metadata and citation-indexed chunks from raw document bytes.

    `scans` in what comes back is the pages that are only a picture of text, by number, so they have nothing here until
    somebody reads them (`scans.pages_of`). `read` is what was read on such pages, and is their text.
    """
    if len(data) > MAX_DOCUMENT_BYTES:
        raise DocumentError(f"document exceeds the {MAX_DOCUMENT_BYTES // (1024 * 1024)} MB limit")

    resolved_mime = guess_mime(filename, mime_type)
    digest = hashlib.sha256(data).hexdigest()

    read = read or {}
    pictures: list[int] = []
    office_kind = office.kind_of(data)
    is_pdf = resolved_mime == "application/pdf" or filename.lower().endswith(".pdf") or data[:5] == b"%PDF-"
    if office_kind:
        resolved_mime = office.KINDS[office_kind]
        try:
            pages = [clean_text(page) for page in office.pages_of(data, office_kind)]
        except office.OfficeError as exc:
            raise DocumentError(str(exc)) from exc
    elif is_pdf:
        resolved_mime = "application/pdf"
        pages = extract_pdf_pages(data)
        pictures = scans.in_pdf(data, pages)
    elif found := scans.in_picture(data):
        resolved_mime, count = found
        pages, pictures = [""] * count, list(range(1, count + 1))
    elif resolved_mime == "text/html" or filename.lower().endswith((".html", ".htm")):
        text = _strip_html(_decoded(data))
        pages = [text] if text else [""]
    elif resolved_mime.startswith("text/") or resolved_mime in ("application/json", "application/xml") or filename.lower().endswith(
        (".txt", ".md", ".markdown", ".csv", ".tsv", ".json", ".xml")
    ):
        text = clean_text(_decoded(data))
        pages = [text] if text else [""]
    else:
        raise DocumentError(f"unsupported document type: {resolved_mime}")

    for number in pictures:
        pages[number - 1] = clean_text(read.get(number, "")) or pages[number - 1]
    chunks = chunk_pages(pages, max_chars=max_chars, overlap=overlap)
    title = Path(filename).stem.replace("_", " ").replace("-", " ").strip() or filename
    return {
        "filename": Path(filename).name,
        "mime_type": resolved_mime,
        "sha256": digest,
        "page_count": max(1, len(pages)),
        "byte_size": len(data),
        "title": title,
        "chunks": chunks,
        "scans": pictures,
    }


def extract_file(
    path: str | Path,
    *,
    max_chars: int = DEFAULT_CHUNK_CHARS,
    overlap: int = DEFAULT_OVERLAP_CHARS,
    read: dict[int, str] | None = None,
) -> dict:
    """Reads a file from disk and extracts its pages and citation-indexed chunks."""
    file_path = Path(path)
    if not file_path.is_file():
        raise DocumentError("document file does not exist")
    return extract_bytes(file_path.read_bytes(), file_path.name, max_chars=max_chars, overlap=overlap, read=read)
