"""Reads the text of Word, PowerPoint and Excel files, for `documents`, and Excel's sheets as tables, for `files`.
A heading comes out as Markdown's `#`, and a table's row as one line, its cells split by ` | `. A file can't make this
fetch or expand anything: no entity is resolved, what it unpacks to is capped, and macros are never read.
"""

from __future__ import annotations

import io
import posixpath
import re
import zipfile
from dataclasses import dataclass
from datetime import datetime, timedelta

from .base import OwnError

# The most one part, and all the parts read of a file, may unpack to.
MOST_PART = 50 * 1024 * 1024
MOST_ALL = 150 * 1024 * 1024
# The most characters read of one file. A spreadsheet can hold far more than anyone would search as text.
MOST_CHARS = 4_000_000
# The most cells held of one workbook, with the empty ones a value far from the others leaves between, which the file
# itself doesn't hold and no cap on what it unpacks to limits.
MOST_CELLS = 10_000_000
# What a list or a section starts with, before its words.
_LISTED = re.compile(r"\W+|(?:§+ ?|[^\W\d_]+\.? )?\d+(?:\.\d+)*[a-z]?[.:)]?|[a-zA-Z][.)]")
# The most columns a sheet is read across, the most rows a merged cell is written on, and how far down a sheet its
# headings are looked for.
MOST_COLUMNS = 500
MOST_MERGED = 10_000
HEADING_ROWS = 100
# A cell that holds a figure or a date rather than words, and a range such as `A3:F20`.
_FIGURE = re.compile(r"[-+]?[0-9][0-9.,]*%?|[0-9]{4}-[0-9]{2}-[0-9]{2}.*|true|false")
_RANGE = re.compile(r"([A-Z]{1,3})([0-9]{1,7})(?::([A-Z]{1,3})([0-9]{1,7}))?")

_W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
_A = "{http://schemas.openxmlformats.org/drawingml/2006/main}"
_P = "{http://schemas.openxmlformats.org/presentationml/2006/main}"
_S = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
_R = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}"
_V = "{urn:schemas-microsoft-com:vml}"
_LABEL = "{http://schemas.openxmlformats.org/officeDocument/2006/custom-properties}property"
_REL = "{http://schemas.openxmlformats.org/package/2006/relationships}"
_FALLBACK = "{http://schemas.openxmlformats.org/markup-compatibility/2006}Fallback"

# Excel's own number formats that show a date or a time.
_DATES = {14, 15, 16, 17, 22, 27, 28, 29, 30, 31, 36, 50, 51, 52, 53, 54, 55, 56, 57, 58}

KINDS = {
    "docx": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    "pptx": "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    "xlsx": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
}
_MAIN = {"docx": "word/document.xml", "pptx": "ppt/presentation.xml", "xlsx": "xl/workbook.xml"}


class OfficeError(OwnError):
    """Why an Office file couldn't be read. Holds Sepia's own words, never the file's."""


def _whole(text: str | None) -> bool:
    """Whether `int` takes an attribute: `isdigit` alone also says yes to a `²`, and `int` refuses thousands of digits."""
    return text is not None and text.isascii() and text.isdigit() and len(text) < 10


class _Parts:
    """A file's parts, each parsed once it's asked for, within the caps."""

    def __init__(self, data: bytes):
        try:
            self.zip = zipfile.ZipFile(io.BytesIO(data))
        except (zipfile.BadZipFile, ValueError, OSError) as exc:
            raise OfficeError("the Office file is damaged and can't be opened") from exc
        self.names = set(self.zip.namelist())
        self.left = MOST_ALL
        self.cells = MOST_CELLS

    def hold(self, cells: int) -> None:
        """Counts cells about to be held, and stops at the most one workbook may have."""
        self.cells -= cells
        if self.cells < 0:
            raise OfficeError(
                f"the workbook's sheets reach over more than {MOST_CELLS:,} cells, counting the empty ones, which is more than Sepia reads. "
                "Clear any cell far to the right of the table, or split the workbook"
            )

    def xml(self, name: str):
        """A part's root element, or None if the file has no such part."""
        from lxml import etree

        if name not in self.names:
            return None
        most = min(MOST_PART, self.left)
        try:
            with self.zip.open(name) as part:
                raw = part.read(most + 1)
        except (zipfile.BadZipFile, RuntimeError, NotImplementedError, EOFError, OSError, ValueError) as exc:
            # A part locked with a password raises RuntimeError.
            raise OfficeError("the Office file is damaged or locked with a password") from exc
        except Exception as exc:  # zlib's own error isn't an OSError
            raise OfficeError("the Office file is damaged and can't be opened") from exc
        if len(raw) > most:
            raise OfficeError("the Office file unpacks to more than Sepia reads")
        self.left -= len(raw)
        parser = etree.XMLParser(resolve_entities=False, no_network=True, load_dtd=False, huge_tree=False, remove_comments=True, remove_pis=True)
        try:
            root = etree.fromstring(raw, parser)
        except etree.XMLSyntaxError as exc:
            raise OfficeError("the Office file is damaged and can't be read") from exc
        if root.getroottree().docinfo.doctype:
            raise OfficeError("the Office file declares a document type, which no Office file needs, so it isn't read")
        return root

    def related(self, name: str) -> dict[str, tuple[str, str]]:
        """What a part points to inside the file: each relation's kind and the part it names, by its id."""
        folder, base = posixpath.split(name)
        root = self.xml(posixpath.join(folder, "_rels", f"{base}.rels"))
        out = {}
        for rel in root.iter(f"{_REL}Relationship") if root is not None else ():
            if rel.get("TargetMode") == "External":
                continue
            target = rel.get("Target", "")
            path = target.lstrip("/") if target.startswith("/") else posixpath.normpath(posixpath.join(folder, target))
            out[rel.get("Id", "")] = (rel.get("Type", "").rsplit("/", 1)[-1], path)
        return out


def kind_of(data: bytes) -> str | None:
    """`docx`, `pptx` or `xlsx` for a file that is one, whatever its name says."""
    if data[:4] != b"PK\x03\x04":
        return None
    try:
        names = set(zipfile.ZipFile(io.BytesIO(data)).namelist())
    except (zipfile.BadZipFile, ValueError, OSError):
        return None
    return next((kind for kind, main in _MAIN.items() if main in names), None)


def pages_of(data: bytes, kind: str) -> list[str]:
    """The file's pages as text, in order."""
    parts = _Parts(data)
    pages = {"docx": _word, "pptx": _powerpoint, "xlsx": _excel}[kind](parts) or [""]
    if labels := _labels(parts):
        pages[0] = "\n".join([*labels, pages[0]])
    return pages


def _labels(parts: _Parts) -> list[str]:
    """The sensitivity labels Office shows above the file, such as `Confidential`, by the names their firm gave them."""
    root = parts.xml("docProps/custom.xml")
    found = (root if root is not None else [])
    named = ("".join(p.itertext()).strip() for p in found if p.tag == _LABEL and re.fullmatch(r"MSIP_Label_.+_Name", p.get("name", "")))
    return list(dict.fromkeys(filter(None, named)))


def _row(cells: list[str]) -> str:
    """A table's row as one line. One with nothing in it is empty."""
    cells = [" ".join(c.split()) for c in cells]
    while cells and not cells[-1]:
        cells.pop()
    return " | ".join(cells) if any(cells) else ""


# Word


def _tabbed(line: str) -> str:
    """A line whose tabs stand between columns, as a letter's `Datum` and its day do, as a table's row. One after a
    number, such as `§ 6` or `3.`, only sets the words after it in."""
    parts = [" ".join(p.split()) for p in line.split("\t")]
    parts = [p for p in parts if p]
    start = parts[0] if parts and _LISTED.fullmatch(parts[0]) else ""
    return " ".join(p for p in (start, _row(parts[1:] if start else parts)) if p)


def _headings(parts: _Parts) -> dict[str, int]:
    """The styles that are headings, whatever language Word named them in, by the outline level each has."""
    root = parts.xml("word/styles.xml")
    if root is None:
        return {}
    level, based = {}, {}
    for style in root.iter(f"{_W}style"):
        name = style.get(f"{_W}styleId", "")
        outline = style.find(f"{_W}pPr/{_W}outlineLvl")
        if outline is not None and _whole(outline.get(f"{_W}val")):
            level[name] = int(outline.get(f"{_W}val"))
        parent = style.find(f"{_W}basedOn")
        if parent is not None:
            based[name] = parent.get(f"{_W}val", "")
        named = style.find(f"{_W}name")
        if named is not None and (named.get(f"{_W}val") or "").lower() == "title":
            level[name] = 0
    found = {}
    for name in {*level, *based}:
        at, seen = name, set()
        while at not in level and at in based and at not in seen:
            seen.add(at)
            at = based[at]
        # Outline level 9 is Word's for body text.
        if level.get(at, 9) < 6:
            found[name] = level[at]
    return found


class _Word:
    """Word's text as it's walked: the pages so far, each a list of lines."""

    def __init__(self, headings: dict[str, int]):
        self.headings = headings
        self.pages: list[list[str]] = [[]]

    def words(self, element, breaks: bool = True) -> str:
        """A paragraph's or a cell's text. A page break in a paragraph starts a page once the paragraph is done."""
        out: list[str] = []
        self.broke = False
        stack = [iter(element)]
        while stack:
            child = next(stack[-1], None)
            if child is None:
                stack.pop()
                continue
            tag = child.tag
            if tag == f"{_W}t":
                out.append(child.text or "")
            elif tag == f"{_W}tab":
                out.append("\t")
            elif tag == f"{_W}noBreakHyphen":
                out.append("-")
            elif tag == f"{_W}lastRenderedPageBreak" or (tag == f"{_W}br" and child.get(f"{_W}type") == "page"):
                # One before the paragraph's first words is where the page before it ended.
                if breaks and not "".join(out).strip():
                    self.new_page()
                elif breaks:
                    self.broke = True
            elif tag in (f"{_W}br", f"{_W}cr"):
                out.append("\n")
            elif tag in (f"{_W}pPr", f"{_W}rPr", f"{_W}del", f"{_W}moveFrom", _FALLBACK):
                # Settings, words that were deleted, and a drawing's second copy for an older Word.
                continue
            else:
                if tag == f"{_W}p" and out:
                    out.append("\n")
                stack.append(iter(child))
        return "".join(out)

    def new_page(self) -> None:
        if any(line.strip() for line in self.pages[-1]):
            self.pages.append([])

    def paragraph(self, p) -> None:
        text = self.words(p).strip()
        broke = self.broke
        if text:
            style = p.find(f"{_W}pPr/{_W}pStyle")
            own = p.find(f"{_W}pPr/{_W}outlineLvl")
            level = self.headings.get(style.get(f"{_W}val", "")) if style is not None else None
            if own is not None and _whole(own.get(f"{_W}val")):
                level = int(own.get(f"{_W}val")) if int(own.get(f"{_W}val")) < 6 else None
            heading = level is not None and "\n" not in text and len(text) <= 90
            self.pages[-1].append(f"{'#' * (level + 1)} {' '.join(text.split())}" if heading else "\n".join(map(_tabbed, text.split("\n"))))
        if broke:
            self.new_page()

    def table(self, table) -> None:
        for row in table.iter(f"{_W}tr"):
            # A table inside a cell is part of that cell's words, not rows of its own.
            if next(row.iterancestors(f"{_W}tbl"), None) is not table:
                continue
            cells = [self.words(cell, breaks=False) for cell in row.iter(f"{_W}tc") if next(cell.iterancestors(f"{_W}tr"), None) is row]
            if line := _row(cells):
                self.pages[-1].append(line)

    def blocks(self, parent) -> None:
        for child in parent:
            if child.tag == f"{_W}p":
                self.paragraph(child)
            elif child.tag == f"{_W}tbl":
                self.table(child)
            elif child.tag in (f"{_W}sdt", f"{_W}sdtContent", f"{_W}ins", f"{_W}customXml", f"{_W}smartTag"):
                self.blocks(child)


def _word(parts: _Parts) -> list[str]:
    root = parts.xml(_MAIN["docx"])
    body = root.find(f"{_W}body")
    if body is None:
        return []
    headings = _headings(parts)
    word = _Word(headings)
    word.blocks(body)
    pages = [lines for lines in word.pages if any(line.strip() for line in lines)] or [[]]
    # What stands at the top and the foot of every page, with any watermark, is read once.
    top: dict[str, None] = {}
    foot: dict[str, None] = {}
    for kind, path in parts.related(_MAIN["docx"]).values():
        found = parts.xml(path) if kind in ("header", "footer") else None
        if found is None:
            continue
        said = _Word(headings)
        said.blocks(found)
        lines = [line for page in said.pages for line in page] + [mark.get("string", "").strip() for mark in found.iter(f"{_V}textpath")]
        (top if kind == "header" else foot).update(dict.fromkeys(filter(None, lines)))
    pages[0] = [*top, *pages[0]]
    pages[-1] = [*pages[-1], *foot]
    return ["\n".join(lines) for lines in pages if lines]


# PowerPoint


def _said(element) -> list[str]:
    """The lines of a shape's words, each paragraph one."""
    lines = []
    for p in element.iter(f"{_A}p"):
        line = "".join((t.text or "") if t.tag == f"{_A}t" else " " for t in p.iter(f"{_A}t", f"{_A}br"))
        if line.strip():
            lines.append(" ".join(line.split()))
    return lines


def _slide(root, notes: bool = False) -> list[str]:
    lines = []
    for shape in root.iter(f"{_P}sp", f"{_P}graphicFrame"):
        if next(shape.iterancestors(_FALLBACK), None) is not None:
            continue
        placeholder = shape.find(f"{_P}nvSpPr/{_P}nvPr/{_P}ph")
        kind = placeholder.get("type", "body") if placeholder is not None else ""
        if kind in ("sldNum", "dt", "ftr", "hdr") or (notes and kind != "body"):
            continue
        table = next(shape.iter(f"{_A}tbl"), None)
        if table is not None:
            lines += filter(None, (_row([" ".join(_said(cell)) for cell in row.iter(f"{_A}tc")]) for row in table.iter(f"{_A}tr")))
            continue
        said = _said(shape)
        if said and kind in ("title", "ctrTitle"):
            title = " ".join(said)
            lines.insert(0, f"# {title}" if len(title) <= 90 else title)
        else:
            lines += said
    return lines


def _standing(root, drawn: bool) -> list[str]:
    """What's written on every slide: its footer, or with `drawn`, the words a layout or a master draws itself."""
    lines = []
    for shape in root.iter(f"{_P}sp"):
        placeholder = shape.find(f"{_P}nvSpPr/{_P}nvPr/{_P}ph")
        if placeholder is None if drawn else placeholder is not None and placeholder.get("type") in ("ftr", "hdr"):
            lines += _said(shape)
    return lines


def _powerpoint(parts: _Parts) -> list[str]:
    main = _MAIN["pptx"]
    root, related = parts.xml(main), parts.related(main)
    pages = []
    # Each layout and master is read once, and each line on every slide is said on the first that has it.
    read: set[str] = set()
    said: set[str] = set()
    for slide in root.iter(f"{_P}sldId"):
        _, path = related.get(slide.get(f"{_R}id", ""), ("", ""))
        found = parts.xml(path) if path else None
        lines = _slide(found) if found is not None else []
        standing = []
        if found is not None:
            standing += _standing(found, drawn=False)
            for kind, other in parts.related(path).values():
                if kind == "notesSlide" and (noted := parts.xml(other)) is not None:
                    lines += _slide(noted, notes=True)
                    standing += _standing(noted, drawn=False)
                elif kind == "slideLayout" and other not in read:
                    read.add(other)
                    masters = [at for k, at in parts.related(other).values() if k == "slideMaster" and at not in read]
                    read.update(masters)
                    standing += [line for at in (other, *masters) if (drawing := parts.xml(at)) is not None for line in _standing(drawing, drawn=True)]
        for line in standing:
            if line not in said:
                said.add(line)
                lines.append(line)
        # An empty slide keeps its place, so a page's number is its slide's.
        pages.append("\n".join(lines))
    return pages


# Excel


def _shows_a_date(code: str) -> bool:
    """Whether a number format of the firm's own shows a date: a day or a year outside quotes and brackets."""
    plain, skip = [], ""
    for c in code.lower():
        if skip:
            skip = "" if c == skip else skip
        elif c in '"[':
            skip = '"' if c == '"' else "]"
        else:
            plain.append(c)
    return any(c in "yd" for c in plain)


def _date_styles(parts: _Parts) -> set[int]:
    """The cell styles that show a number as a date."""
    root = parts.xml("xl/styles.xml")
    if root is None:
        return set()
    own = {int(f.get("numFmtId", "0")): f.get("formatCode", "") for f in root.iter(f"{_S}numFmt") if _whole(f.get("numFmtId"))}
    dated = _DATES | {i for i, code in own.items() if _shows_a_date(code)}
    cells = root.find(f"{_S}cellXfs")
    return {n for n, xf in enumerate(cells if cells is not None else ()) if _whole(xf.get("numFmtId", "0")) and int(xf.get("numFmtId", "0")) in dated}


def _number(raw: str, dated: bool, since: datetime) -> str:
    try:
        n = float(raw)
    except ValueError:
        return raw
    if dated and 0 < n < 2_958_466:
        at = since + timedelta(days=int(n), seconds=round((n % 1) * 86_400))
        return at.date().isoformat() if n % 1 == 0 else at.isoformat(sep=" ", timespec="minutes")
    # A sum such as 0.1 + 0.2 is kept with all its digits, and Excel shows fifteen.
    return str(int(n)) if n.is_integer() and abs(n) < 1e15 else f"{n:.15g}"


def _column(ref: str) -> int:
    """The column a cell such as `BC12` is in, from 0."""
    n = 0
    for c in ref:
        if not ("A" <= c <= "Z"):
            break
        n = n * 26 + ord(c) - 64
    return n - 1


def _workbook(parts: _Parts):
    """Each visible sheet, one at a time: its name, its part, and its rows as `(number, cells)`, each cell as text under
    its own column. A row with no cells isn't in the file, so its number is skipped."""
    main = _MAIN["xlsx"]
    root, related = parts.xml(main), parts.related(main)
    if root is None:
        return
    shared_root = parts.xml(next((path for kind, path in related.values() if kind == "sharedStrings"), "xl/sharedStrings.xml"))
    # A string's own runs, without the reading marks some languages add.
    words = lambda item: "".join(t.text or "" for t in item.iter(f"{_S}t") if next(t.iterancestors(f"{_S}rPh"), None) is None)  # noqa: E731
    shared = [words(item) for item in shared_root.iter(f"{_S}si")] if shared_root is not None else []
    dated = _date_styles(parts)
    book = root.find(f"{_S}workbookPr")
    # A workbook from an old Mac counts its days from 1904.
    since = datetime(1904, 1, 1) if book is not None and book.get("date1904") in ("1", "true") else datetime(1899, 12, 30)

    def rows_of(found):
        number = 0
        for row in found.iter(f"{_S}row"):
            number = int(row.get("r")) if _whole(row.get("r")) else number + 1
            cells: list[str] = []
            for cell in row.iter(f"{_S}c"):
                kind, value = cell.get("t", "n"), cell.find(f"{_S}v")
                raw = value.text or "" if value is not None else ""
                if kind == "inlineStr":
                    text = words(cell)
                elif kind == "s":
                    text = shared[int(raw)] if _whole(raw) and int(raw) < len(shared) else ""
                elif kind == "b":
                    text = {"1": "true", "0": "false"}.get(raw, "")
                elif kind == "e" or not raw:
                    text = ""
                elif kind == "n":
                    style = cell.get("s", "0")
                    text = _number(raw, _whole(style) and int(style) in dated, since)
                else:
                    text = raw
                at = _column(cell.get("r", ""))
                # Cells with nothing in them aren't in the file. A gap is kept, so a value stays under its heading.
                gap = at - len(cells) if len(cells) < at < MOST_COLUMNS else 0
                parts.hold(gap + 1)
                cells += [""] * gap
                cells.append(text)
            yield number, cells

    for sheet in root.iter(f"{_S}sheet"):
        kind, path = related.get(sheet.get(f"{_R}id", ""), ("", ""))
        found = parts.xml(path) if kind == "worksheet" and sheet.get("state", "visible") == "visible" else None
        if found is not None:
            yield sheet.get("name", ""), path, found, rows_of(found)


def _excel(parts: _Parts) -> list[str]:
    pages, left = [], MOST_CHARS
    for name, _, _, rows in _workbook(parts):
        lines = [f"# {name}"]
        for _, cells in rows:
            if line := _row(cells):
                lines.append(line)
                left -= len(line)
            if left < 0:
                break
        if len(lines) > 1:
            pages.append("\n".join(lines))
        if left < 0:
            break
    return pages


# A sheet as a table


@dataclass
class Sheet:
    """A sheet's table: its headings, its rows as text, one value a heading, and the row of the sheet each is on."""

    name: str
    columns: list[str]
    rows: list[list[str]]
    places: list[int]


def _span(ref: str) -> tuple[int, int, int, int] | None:
    """A range such as `A3:F20`: its first column and row, and its last."""
    match = _RANGE.fullmatch(ref or "")
    if not match:
        return None
    left, top, right, bottom = match.groups()
    return _column(left), int(top), _column(right or left), int(bottom or top)


def _table_on(parts: _Parts, path: str) -> tuple[int, int, int, int] | None:
    """The range a sheet was given as a table in Excel, without its totals row: the first, if it has several."""
    spans = []
    for kind, part in parts.related(path).values():
        root = parts.xml(part) if kind == "table" else None
        span = _span(root.get("ref", "")) if root is not None and root.get("headerRowCount", "1") != "0" else None
        if span:
            totals = root.get("totalsRowCount", "0")
            left, top, right, bottom = span
            spans.append((left, top, right, bottom - (int(totals) if _whole(totals) else 0)))
    return min(spans, key=lambda s: (s[1], s[0])) if spans else None


def _heading_row(rows: list[tuple[int, list[str]]]) -> int:
    """Which row names the columns: the first that fills more than half of the widest row and is mostly words. What's
    above it, such as a title or who the list is from, isn't part of the table. With no such row, the first."""
    filled = lambda cells: [c for c in cells if c.strip()]  # noqa: E731
    seen = rows[:HEADING_ROWS]
    widest = max((len(filled(cells)) for _, cells in seen), default=0)
    for n, (_, cells) in enumerate(seen):
        named = filled(cells)
        if len(named) * 2 > widest and sum(not _FIGURE.fullmatch(c.strip()) for c in named) * 2 >= len(named):
            return n
    return 0


def sheets_of(data: bytes, only: str | None = None, heading: int | None = None) -> list[Sheet]:
    """Each visible sheet that holds a table, in order. A sheet with a table made in Excel is read as that table, without
    its totals row. Otherwise its headings are found, or are on the row `heading`. A cell merged over several rows is
    on each of them. With `only`, just that sheet."""
    parts, out = _Parts(data), []
    if _MAIN["xlsx"] not in parts.names:
        raise OfficeError("the file isn't an Excel workbook")
    for name, path, found, all_rows in _workbook(parts):
        if only is not None and name != only:
            continue
        rows = [(n, cells) for n, cells in all_rows if any(c.strip() for c in cells)]
        by_number = dict(rows)
        for merge in found.iter(f"{_S}mergeCell"):
            span = _span(merge.get("ref", ""))
            if not span or span[3] == span[1]:
                continue
            left, top, _, bottom = span
            value = by_number.get(top, [])[left:left + 1]
            if not value or not value[0]:
                continue
            last = min(bottom, top + MOST_MERGED)
            parts.hold(max(0, last - top))
            for n in range(top + 1, last + 1):
                if n in by_number:
                    cells = by_number[n]
                    gap = max(0, left + 1 - len(cells))
                    parts.hold(gap)
                    cells += [""] * gap
                    cells[left] = cells[left] or value[0]
        table = _table_on(parts, path) if heading is None else None
        if table:
            left, top, right, bottom = table
            rows = [(n, cells[left:right + 1]) for n, cells in rows if top <= n <= bottom]
            at = 0
        elif heading is not None:
            at = next((i for i, (n, _) in enumerate(rows) if n == heading), len(rows))
        else:
            at = _heading_row(rows)
        if at >= len(rows):
            continue
        headings, body = rows[at][1], [r for r in rows[at + 1:] if any(c.strip() for c in r[1])]
        # A column nobody named and nobody filled isn't one.
        used = sorted({i for cells in (headings, *(cells for _, cells in body)) for i, cell in enumerate(cells) if cell.strip()})
        parts.hold(len(used) * len(body))
        columns = unique_names([headings[i] if i < len(headings) else "" for i in used], used)
        filled = [[cells[i] if i < len(cells) else "" for i in used] for _, cells in body]
        if columns:
            out.append(Sheet(name, columns, filled, [n for n, _ in body]))
    return out


def unique_names(headings: list[str], places: list[int] | None = None) -> list[str]:
    """A name for each column: its heading on one line, `column_3` for one with none, and a number after one that's
    there twice."""
    names, seen = [], set()
    for i, raw in enumerate(headings):
        place = (places[i] if places else i) + 1
        name = " ".join(raw.split()) or f"column_{place}"
        while name in seen:
            name = f"{name}_{place}"
        seen.add(name)
        names.append(name)
    return names
