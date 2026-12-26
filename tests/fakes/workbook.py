"""Makes an Excel workbook as Excel itself writes one, part by part, for tests: nothing Sepia ships writes them.

`workbook({"Prices": [["sku", "price"], ["P-1", 1.5]]})` gives its bytes. A cell is text, a number, `True` or `False`, a
`date` or `datetime`, or `None` for an empty one. `hidden` names hidden sheets, `merged` gives a sheet's merged ranges,
and `tables` the range of a sheet that was made a table, with whether its last row is a totals row.

    py -3 tests/fakes/workbook.py FILE     # writes the sheets given as JSON on stdin; "2026-12-01" is a date there
"""

from __future__ import annotations

import io
import json
import re
import sys
import zipfile
from datetime import date, datetime
from xml.sax.saxutils import escape

S = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"'
KIND = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"


def _letters(n: int) -> str:
    out = ""
    while n >= 0:
        out = chr(65 + n % 26) + out
        n = n // 26 - 1
    return out


def _rels(targets: list[tuple[str, str, str]]) -> str:
    inside = "".join(f'<Relationship Id="{i}" Type="{KIND}/{kind}" Target="{target}"/>' for i, kind, target in targets)
    return f'<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{inside}</Relationships>'


def workbook(sheets: dict[str, list[list]], hidden=(), merged: dict | None = None, tables: dict | None = None) -> bytes:
    words: list[str] = []
    parts, listed, related = {}, [], []

    def cell(value, ref: str) -> str:
        if value is None:
            return ""
        if isinstance(value, bool):
            return f'<c r="{ref}" t="b"><v>{int(value)}</v></c>'
        if isinstance(value, (date, datetime)):
            when = value if isinstance(value, datetime) else datetime(value.year, value.month, value.day)
            since = when - datetime(1899, 12, 30)
            return f'<c r="{ref}" s="{2 if isinstance(value, datetime) else 1}"><v>{since.days + since.seconds / 86400}</v></c>'
        if isinstance(value, (int, float)):
            return f'<c r="{ref}"><v>{value!r}</v></c>'
        if value not in words:
            words.append(value)
        return f'<c r="{ref}" t="s"><v>{words.index(value)}</v></c>'

    for n, (name, rows) in enumerate(sheets.items(), 1):
        body = ""
        for r, row in enumerate(rows, 1):
            cells = "".join(cell(v, f"{_letters(c)}{r}") for c, v in enumerate(row))
            body += f'<row r="{r}">{cells}</row>' if cells else ""
        merges = "".join(f'<mergeCell ref="{ref}"/>' for ref in (merged or {}).get(name, []))
        extra = f"<mergeCells>{merges}</mergeCells>" if merges else ""
        if name in (tables or {}):
            ref, totals = tables[name]
            parts[f"xl/tables/table{n}.xml"] = f'<table {S} id="{n}" name="T{n}" displayName="T{n}" ref="{ref}"{" totalsRowCount=" + chr(34) + "1" + chr(34) if totals else ""}/>'
            parts[f"xl/worksheets/_rels/sheet{n}.xml.rels"] = _rels([("rId1", "table", f"../tables/table{n}.xml")])
            extra += '<tableParts count="1"><tablePart r:id="rId1"/></tableParts>'
        parts[f"xl/worksheets/sheet{n}.xml"] = f"<worksheet {S}><sheetData>{body}</sheetData>{extra}</worksheet>"
        state = ' state="hidden"' if name in hidden else ""
        listed.append(f'<sheet name="{escape(name, {chr(34): "&quot;"})}" sheetId="{n}"{state} r:id="rId{n}"/>')
        related.append((f"rId{n}", "worksheet", f"worksheets/sheet{n}.xml"))
    parts["xl/workbook.xml"] = f"<workbook {S}><sheets>{''.join(listed)}</sheets></workbook>"
    parts["xl/_rels/workbook.xml.rels"] = _rels([*related, ("rId90", "sharedStrings", "sharedStrings.xml"), ("rId91", "styles", "styles.xml")])
    parts["xl/sharedStrings.xml"] = f"<sst {S}>{''.join(f'<si><t xml:space={chr(34)}preserve{chr(34)}>{escape(w)}</t></si>' for w in words)}</sst>"
    parts["xl/styles.xml"] = f'<styleSheet {S}><cellXfs count="3"><xf numFmtId="0"/><xf numFmtId="14"/><xf numFmtId="22"/></cellXfs></styleSheet>'
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for name, text in parts.items():
            z.writestr(name, text)
    return out.getvalue()


if __name__ == "__main__":
    given = json.load(sys.stdin)
    dated = lambda v: date.fromisoformat(v) if isinstance(v, str) and re.fullmatch(r"\d{4}-\d{2}-\d{2}", v) else v  # noqa: E731
    with open(sys.argv[1], "wb") as f:
        f.write(workbook({name: [[dated(v) for v in row] for row in rows] for name, rows in given.items()}))
