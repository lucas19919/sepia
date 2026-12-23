"""Extracts text and citation-indexed chunks from PDFs, plain text, Markdown, HTML, CSV, and JSON.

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
from pathlib import Path

from .base import OwnError

# Cap on raw extracted bytes so a huge binary file can never stall a worker.
MAX_DOCUMENT_BYTES = 25 * 1024 * 1024
DEFAULT_CHUNK_CHARS = 900
DEFAULT_OVERLAP_CHARS = 120

_HTML_TAG = re.compile(r"<[^>]+>")
_HTML_SKIP = re.compile(r"<(script|style)\b[^>]*>.*?</\1>", re.IGNORECASE | re.DOTALL)
_WS_LINE = re.compile(r"[ \t]+")
_MULTI_NL = re.compile(r"\n{3,}")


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
    no_scripts = _HTML_SKIP.sub(" ", raw)
    no_tags = _HTML_TAG.sub("\n", no_scripts)
    return clean_text(html.unescape(no_tags))


def _extract_pdf_pages(data: bytes) -> list[str]:
    """Extracts one text string per PDF page using pypdf, falling back to PyMuPDF or pdfplumber."""
    try:
        from pypdf import PdfReader

        reader = PdfReader(io.BytesIO(data))
        return [clean_text(page.extract_text() or "") for page in reader.pages]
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
        return [(0, len(text), text)]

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
        start = next_start
    return spans


def chunk_pages(
    pages: list[str],
    *,
    max_chars: int = DEFAULT_CHUNK_CHARS,
    overlap: int = DEFAULT_OVERLAP_CHARS,
) -> list[dict]:
    """Turns per-page text into a flat ordered list of citeable chunks with 1-based page numbers."""
    chunks: list[dict] = []
    idx = 0
    for page_num, page_text in enumerate(pages, start=1):
        for char_start, char_end, piece in _split_page(page_text, max_chars=max_chars, overlap=overlap):
            chunks.append(
                {
                    "chunk_index": idx,
                    "page": page_num,
                    "char_start": char_start,
                    "char_end": char_end,
                    "text": piece,
                }
            )
            idx += 1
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


def extract_bytes(
    data: bytes,
    filename: str,
    mime_type: str | None = None,
    *,
    max_chars: int = DEFAULT_CHUNK_CHARS,
    overlap: int = DEFAULT_OVERLAP_CHARS,
) -> dict:
    """Extracts metadata and citation-indexed chunks from raw document bytes."""
    if len(data) > MAX_DOCUMENT_BYTES:
        raise DocumentError(f"document exceeds the {MAX_DOCUMENT_BYTES // (1024 * 1024)} MB limit")

    resolved_mime = guess_mime(filename, mime_type)
    digest = hashlib.sha256(data).hexdigest()

    is_pdf = resolved_mime == "application/pdf" or filename.lower().endswith(".pdf") or data[:5] == b"%PDF-"
    if is_pdf:
        resolved_mime = "application/pdf"
        pages = _extract_pdf_pages(data)
    elif resolved_mime == "text/html" or filename.lower().endswith((".html", ".htm")):
        text = _strip_html(data.decode("utf-8", errors="replace"))
        pages = [text] if text else [""]
    elif resolved_mime.startswith("text/") or resolved_mime in ("application/json", "application/xml") or filename.lower().endswith(
        (".txt", ".md", ".markdown", ".csv", ".tsv", ".json", ".xml")
    ):
        text = clean_text(data.decode("utf-8", errors="replace"))
        pages = [text] if text else [""]
    else:
        raise DocumentError(f"unsupported document type: {resolved_mime}")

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
    }


def extract_file(
    path: str | Path,
    *,
    max_chars: int = DEFAULT_CHUNK_CHARS,
    overlap: int = DEFAULT_OVERLAP_CHARS,
) -> dict:
    """Reads a file from disk and extracts its pages and citation-indexed chunks."""
    file_path = Path(path)
    if not file_path.is_file():
        raise DocumentError("document file does not exist")
    return extract_bytes(file_path.read_bytes(), file_path.name, max_chars=max_chars, overlap=overlap)
