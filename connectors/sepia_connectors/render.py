"""Renders a pack's document templates: a finalized record into a PDF/A-3 with its e-invoice inside,
or an export into a text file such as an accountant's CSV.

Nothing here knows a business. A pack's template says what a document shows and, for an e-invoice, what its XML
holds; this fills the template with what the engine gives it and lays the result out. The template is a pack's file,
which a workspace may have written, so it's filled in Jinja's sandbox, it can't read files or reach the network, and a
picture comes only from the firm's logo in Settings.

A template is HTML of a small kind, laid out with ReportLab: `h1` to `h3`, `p`, `div`, `table` with `tr`, `th` and `td`,
`ul` with `li`, `hr`, `br`, `b`, `strong`, `i`, `em`, `span` and `img src="firm:logo"`. Classes set the look:
`right`, `center`, `muted`, `small`, `big`, `bold`, `num` (a number, set right), `lines` (a table with rules and a
header), `plain` (a table without), `total` (a row set apart with a rule), `spacer` and `page-break`. A `footer`
element is put at the foot of every page. Its fonts are DejaVu's ancestor Bitstream Vera, which ReportLab ships, so
every glyph is embedded, as PDF/A asks.

The PDF is PDF/A-3b: its fonts are embedded, it has an sRGB output intent and XMP metadata saying what it is, and an
e-invoice's XML is attached as `factur-x.xml`, its relation said, with Factur-X's own XMP. The XML is checked before
it's attached: against the EN 16931 schema of Factur-X when it's installed beside Sepia (`SEPIA_FACTURX_XSD`, or
`schemas/facturx/` in this package), and always against the rules of EN 16931 that sum and name things, which
`check_en16931` lists.
"""

from __future__ import annotations

import base64
import hashlib
import html
import io
import json
import os
import re
import struct
from datetime import date, datetime, timezone
from decimal import ROUND_HALF_UP, Decimal, InvalidOperation
from pathlib import Path

PACKAGE = Path(__file__).resolve().parent
# The most a rendered document may weigh, the same as anything Sepia keeps on a record.
MOST_BYTES = 25 * 1024 * 1024
# The most pages a document may run to, so a template that loops by mistake stops.
MOST_PAGES = 200
FACTURX_NAME = "factur-x.xml"
EN16931 = "urn:cen.eu:en16931:2017"
NS = {
    "rsm": "urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100",
    "ram": "urn:un:unece:uncefact:data:standard:ReusableAggregateBusinessInformationEntity:100",
    "udt": "urn:un:unece:uncefact:data:standard:UnqualifiedDataType:100",
    "qdt": "urn:un:unece:uncefact:data:standard:QualifiedDataType:100",
}


class RenderError(Exception):
    """A template or what it was given isn't right. Its words are Sepia's own, so they hold nothing from a record."""

    def __init__(self, message: str, fix: str):
        super().__init__(message)
        self.fix = fix


# --- Filling a template -------------------------------------------------------------------------------------------


def _decimal(value) -> Decimal:
    """A number, from what a record holds: a number, a string, or money as `{amount, currency}`."""
    if isinstance(value, dict):
        value = value.get("amount")
    if value is None or value == "":
        return Decimal(0)
    if isinstance(value, bool):
        return Decimal(int(value))
    try:
        return Decimal(str(value))
    except InvalidOperation:
        return Decimal(0)


def _amount(value, places: int = 2) -> str:
    """A number as e-invoices and CSVs write it: `1234.50`."""
    quantum = Decimal(1).scaleb(-places)
    return str(_decimal(value).quantize(quantum, rounding=ROUND_HALF_UP))


def _quantity(value) -> str:
    """A quantity with no more places than it needs: `10`, `2.5`."""
    d = _decimal(value).quantize(Decimal("0.0001"), rounding=ROUND_HALF_UP).normalize()
    text = format(d, "f")
    return text if text not in ("-0", "") else "0"


def _grouped(value, places: int = 2) -> str:
    """A number as German writes it: `1.234,50`."""
    text = _amount(value, places)
    sign = "-" if text.startswith("-") else ""
    whole, _, part = text.lstrip("-").partition(".")
    groups = []
    while len(whole) > 3:
        groups.insert(0, whole[-3:])
        whole = whole[:-3]
    groups.insert(0, whole)
    return sign + ".".join(groups) + ("," + part if part else "")


def _currency_sign(code: str | None) -> str:
    return {"EUR": "€", "USD": "$", "GBP": "£", "CHF": "CHF"}.get((code or "EUR").upper(), (code or "").upper())


def _de_money(value, currency: str | None = None) -> str:
    """Money as a German document shows it: `1.234,50 €`."""
    if isinstance(value, dict):
        currency = currency or value.get("currency")
    return f"{_grouped(value)} {_currency_sign(currency or 'EUR')}"


def _day(value) -> date | None:
    if isinstance(value, (date, datetime)):
        return value if isinstance(value, date) and not isinstance(value, datetime) else value.date()
    if isinstance(value, str) and re.match(r"^\d{4}-\d{2}-\d{2}", value):
        try:
            return date.fromisoformat(value[:10])
        except ValueError:
            return None
    return None


def _de_date(value) -> str:
    day = _day(value)
    return day.strftime("%d.%m.%Y") if day else ""


def _ymd(value) -> str:
    day = _day(value)
    return day.strftime("%Y%m%d") if day else ""


def _ddmm(value) -> str:
    day = _day(value)
    return day.strftime("%d%m") if day else ""


def _add_days(value, days) -> str:
    from datetime import timedelta

    day = _day(value)
    return (day + timedelta(days=int(_decimal(days)))).isoformat() if day else ""


def _csv(value) -> str:
    """One field of a CSV written with semicolons: quoted, with its quotes doubled and its lines joined. Text that a
    spreadsheet would run as a formula, starting `=`, `+`, `-` or `@`, gets a `'` in front, so a client named
    `=HYPERLINK(...)` stays a name. Amounts go through `amount`, never this."""
    text = "" if value is None else str(value)
    text = " ".join(text.split())
    if text[:1] in ("=", "+", "-", "@"):
        text = "'" + text
    return '"' + text.replace('"', '""') + '"'


# Countries as people write them, to the codes e-invoices take. A pack's template may give a code itself instead.
COUNTRIES = {
    "deutschland": "DE", "germany": "DE", "österreich": "AT", "oesterreich": "AT", "austria": "AT", "schweiz": "CH",
    "switzerland": "CH", "frankreich": "FR", "france": "FR", "niederlande": "NL", "netherlands": "NL", "italien": "IT",
    "italy": "IT", "spanien": "ES", "spain": "ES", "belgien": "BE", "belgium": "BE", "luxemburg": "LU",
    "luxembourg": "LU", "dänemark": "DK", "denmark": "DK", "polen": "PL", "poland": "PL", "tschechien": "CZ",
    "czechia": "CZ", "schweden": "SE", "sweden": "SE", "vereinigtes königreich": "GB", "united kingdom": "GB",
    "uk": "GB", "usa": "US", "united states": "US", "vereinigte staaten": "US",
}


def _country_code(value, default: str = "") -> str:
    text = str(value or "").strip()
    if re.fullmatch(r"[A-Za-z]{2}", text):
        return text.upper()
    return COUNTRIES.get(text.lower(), default)


def _plain(value):
    """What the engine marks as text from outside, `{"untrusted_text": ...}`, as the text itself: here it's only shown."""
    if isinstance(value, dict):
        if set(value) == {"untrusted_text"}:
            return value["untrusted_text"]
        return {k: _plain(v) for k, v in value.items()}
    if isinstance(value, list):
        return [_plain(v) for v in value]
    return value


def environment(kind: str):
    """Jinja's sandbox, with the filters a document needs. HTML and XML are escaped as they're filled."""
    from jinja2 import ChainableUndefined
    from jinja2.sandbox import ImmutableSandboxedEnvironment

    env = ImmutableSandboxedEnvironment(autoescape=kind in ("html", "xml"), undefined=ChainableUndefined, trim_blocks=True, lstrip_blocks=True)
    env.filters.update(
        dec=_decimal,
        amount=_amount,
        quantity=_quantity,
        grouped=_grouped,
        de_money=_de_money,
        de_date=_de_date,
        ymd=_ymd,
        ddmm=_ddmm,
        add_days=_add_days,
        csv=_csv,
        country_code=_country_code,
        currency_sign=_currency_sign,
    )
    env.globals.update(dec=_decimal)
    return env


def fill(template: str, context: dict, kind: str) -> str:
    from jinja2 import TemplateError

    try:
        return environment(kind).from_string(template).render(**_plain(context))
    except TemplateError as e:
        line = getattr(e, "lineno", None)
        where = f" on line {line}" if line else ""
        raise RenderError(f"The template couldn't be filled{where}: {type(e).__name__}.", "Fix the template in the pack's templates/ folder, then finalize again.") from None


# --- Laying out HTML ----------------------------------------------------------------------------------------------

FONT, BOLD, ITALIC, BOLD_ITALIC = "SepiaSans", "SepiaSans-Bold", "SepiaSans-Italic", "SepiaSans-BoldItalic"
INK = (0.13, 0.13, 0.13)
MUTED = (0.42, 0.42, 0.42)
RULE = (0.80, 0.80, 0.80)
HEADER_FILL = (0.95, 0.95, 0.95)


def _fonts():
    import reportlab
    from reportlab import rl_config
    from reportlab.pdfbase import pdfmetrics
    from reportlab.pdfbase.ttfonts import TTFont

    if FONT not in pdfmetrics.getRegisteredFontNames():
        folder = Path(reportlab.__file__).resolve().parent / "fonts"
        for name, file in ((FONT, "Vera.ttf"), (BOLD, "VeraBd.ttf"), (ITALIC, "VeraIt.ttf"), (BOLD_ITALIC, "VeraBI.ttf")):
            pdfmetrics.registerFont(TTFont(name, str(folder / file)))
        pdfmetrics.registerFontFamily(FONT, normal=FONT, bold=BOLD, italic=ITALIC, boldItalic=BOLD_ITALIC)
    # Nothing falls back to a font that isn't embedded, and the same input always makes the same bytes.
    rl_config.canvas_basefontname = FONT
    rl_config.invariant = 1


def _styles():
    from reportlab.lib.enums import TA_CENTER, TA_LEFT, TA_RIGHT
    from reportlab.lib.colors import Color
    from reportlab.lib.styles import ParagraphStyle

    ink, muted = Color(*INK), Color(*MUTED)
    base = ParagraphStyle("p", fontName=FONT, fontSize=9.5, leading=13, textColor=ink, alignment=TA_LEFT, spaceAfter=4)
    return {
        "p": base,
        "h1": ParagraphStyle("h1", parent=base, fontName=BOLD, fontSize=17, leading=21, spaceBefore=6, spaceAfter=8),
        "h2": ParagraphStyle("h2", parent=base, fontName=BOLD, fontSize=12.5, leading=16, spaceBefore=8, spaceAfter=5),
        "h3": ParagraphStyle("h3", parent=base, fontName=BOLD, fontSize=10.5, leading=14, spaceBefore=6, spaceAfter=3),
        "cell": ParagraphStyle("cell", parent=base, spaceAfter=0),
        "footer": ParagraphStyle("footer", parent=base, fontSize=7.5, leading=9.5, textColor=muted, alignment=TA_CENTER, spaceAfter=0),
        "align": {"right": TA_RIGHT, "center": TA_CENTER, "num": TA_RIGHT},
        "muted": muted,
    }


def _classes(el) -> set[str]:
    return set((el.get("class") or "").split())


def _style_for(styles, base, classes: set[str], name: str):
    from reportlab.lib.styles import ParagraphStyle

    changes = {}
    for c, alignment in styles["align"].items():
        if c in classes:
            changes["alignment"] = alignment
    if "muted" in classes:
        changes["textColor"] = styles["muted"]
    if "small" in classes:
        changes.update(fontSize=base.fontSize * 0.85, leading=base.leading * 0.85)
    if "big" in classes:
        changes.update(fontSize=base.fontSize * 1.25, leading=base.leading * 1.25)
    if "bold" in classes or "total" in classes:
        changes["fontName"] = BOLD
    return ParagraphStyle(name, parent=base, **changes) if changes else base


def _inline(el) -> str:
    """An element's text and inline markup, as ReportLab's paragraphs take it, with the text escaped."""
    out = [html.escape(el.text or "", quote=False)]
    for child in el:
        tag = child.tag if isinstance(child.tag, str) else ""
        inner = _inline(child)
        if tag in ("b", "strong"):
            out.append(f"<b>{inner}</b>")
        elif tag in ("i", "em"):
            out.append(f"<i>{inner}</i>")
        elif tag == "br":
            out.append("<br/>")
        elif tag == "span" and "muted" in _classes(child):
            out.append(f'<font color="#6b6b6b">{inner}</font>')
        elif tag:
            out.append(inner)
        out.append(html.escape(child.tail or "", quote=False))
    return re.sub(r"[ \t\r\n]+", " ", "".join(out)).strip()


def _logo(firm: dict, el):
    from reportlab.platypus import Image

    data = firm.get("logo_base64")
    if not data:
        return None
    try:
        raw = base64.b64decode(data, validate=True)
    except ValueError:
        return None
    width = _points(el.get("width")) or 120
    from reportlab.lib.utils import ImageReader

    reader = ImageReader(io.BytesIO(raw))
    w, h = reader.getSize()
    image = Image(io.BytesIO(raw), width=width, height=width * h / w if w else width)
    image.hAlign = "RIGHT" if "right" in _classes(el) else ("CENTER" if "center" in _classes(el) else "LEFT")
    return image


def _points(value) -> float | None:
    if not value:
        return None
    m = re.fullmatch(r"\s*(\d+(?:\.\d+)?)\s*(mm|pt|px)?\s*", str(value))
    if not m:
        return None
    number, unit = float(m.group(1)), m.group(2) or "pt"
    return number * 72 / 25.4 if unit == "mm" else number * 0.75 if unit == "px" else number


def _table(el, styles, firm, width):
    from reportlab.lib.colors import Color
    from reportlab.platypus import Table, TableStyle

    rows, header_rows, total_rows, widths = [], [], [], None
    trs = [tr for tr in el.iter("tr")]
    for tr in trs:
        cells = []
        for cell in tr:
            if cell.tag not in ("td", "th"):
                continue
            classes = _classes(cell) | _classes(tr)
            base = _style_for(styles, styles["cell"], classes | ({"bold"} if cell.tag == "th" else set()), "cell")
            blocky = any(isinstance(c.tag, str) and c.tag in ("p", "div", "table", "img", "ul", "ol", "h1", "h2", "h3", "hr") for c in cell)
            if blocky:
                cells.append(_blocks(cell, styles, firm, width))
            else:
                from reportlab.platypus import Paragraph

                cells.append(Paragraph(_inline(cell), base))
        if not cells:
            continue
        if any(c.tag == "th" for c in tr if isinstance(c.tag, str)) or tr.getparent().tag == "thead":
            header_rows.append(len(rows))
        if "total" in _classes(tr):
            total_rows.append(len(rows))
        rows.append(cells)
    if not rows:
        return None
    columns = max(len(r) for r in rows)
    for r in rows:
        r.extend([""] * (columns - len(r)))
    first = trs[0] if trs else None
    given = [_percent(c.get("width")) for c in first if isinstance(c.tag, str)] if first is not None else []
    if given and any(given):
        known = sum(g for g in given if g)
        rest = [g for g in given if not g]
        share = max(0.0, 1.0 - known) / len(rest) if rest else 0
        widths = [width * (g or share) for g in given] + [width * share] * (columns - len(given))
    table = Table(rows, colWidths=widths or [width / columns] * columns, repeatRows=len(header_rows) if header_rows == list(range(len(header_rows))) else 0, hAlign="LEFT")
    classes = _classes(el)
    # An empty cell is set in the table's own font, so it's named too: no font is left that isn't embedded.
    commands = [("FONTNAME", (0, 0), (-1, -1), FONT), ("VALIGN", (0, 0), (-1, -1), "TOP"), ("LEFTPADDING", (0, 0), (-1, -1), 4 if "plain" not in classes else 0), ("RIGHTPADDING", (0, 0), (-1, -1), 4), ("TOPPADDING", (0, 0), (-1, -1), 3), ("BOTTOMPADDING", (0, 0), (-1, -1), 3)]
    if "lines" in classes:
        for i in header_rows:
            commands += [("BACKGROUND", (0, i), (-1, i), Color(*HEADER_FILL)), ("LINEBELOW", (0, i), (-1, i), 0.8, Color(*INK))]
        commands.append(("LINEBELOW", (0, max(header_rows, default=-1) + 1), (-1, -1), 0.4, Color(*RULE)))
    for i in total_rows:
        commands.append(("LINEABOVE", (0, i), (-1, i), 0.8, Color(*INK)))
    table.setStyle(TableStyle(commands))
    return table


def _percent(value) -> float | None:
    m = re.fullmatch(r"\s*(\d+(?:\.\d+)?)\s*%\s*", str(value or ""))
    return float(m.group(1)) / 100 if m else None


def _blocks(el, styles, firm, width) -> list:
    """The flowables of an element's children, in order. Loose text becomes a paragraph."""
    from reportlab.lib.colors import Color
    from reportlab.platypus import HRFlowable, PageBreak, Paragraph, Spacer

    out = []
    loose = [html.escape(el.text or "", quote=False)] if (el.text or "").strip() else []

    def flush():
        text = re.sub(r"\s+", " ", "".join(loose)).strip()
        if text:
            out.append(Paragraph(text, _style_for(styles, styles["p"], _classes(el), "p")))
        loose.clear()

    for child in el:
        tag = child.tag if isinstance(child.tag, str) else ""
        classes = _classes(child)
        if tag in ("b", "strong", "i", "em", "span", "br"):
            loose.append({"b": "<b>{}</b>", "strong": "<b>{}</b>", "i": "<i>{}</i>", "em": "<i>{}</i>", "span": "{}", "br": "<br/>{}"}[tag].format(_inline(child)))
            loose.append(html.escape(child.tail or "", quote=False))
            continue
        flush()
        if tag in ("h1", "h2", "h3"):
            out.append(Paragraph(_inline(child), _style_for(styles, styles[tag], classes, tag)))
        elif tag == "p":
            out.append(Paragraph(_inline(child), _style_for(styles, styles["p"], classes, "p")))
        elif tag == "table":
            table = _table(child, styles, firm, width)
            if table is not None:
                out.append(table)
                out.append(Spacer(1, 6))
        elif tag in ("ul", "ol"):
            for i, li in enumerate(child.iter("li"), start=1):
                mark = "•" if tag == "ul" else f"{i}."
                out.append(Paragraph(f"{mark} {_inline(li)}", _style_for(styles, styles["p"], classes | _classes(li), "li")))
        elif tag == "hr":
            out.append(HRFlowable(width="100%", thickness=0.6, color=Color(*RULE), spaceBefore=4, spaceAfter=6))
        elif tag == "img":
            if child.get("src") == "firm:logo":
                image = _logo(firm, child)
                if image is not None:
                    out.append(image)
        elif tag == "div" and "spacer" in classes:
            out.append(Spacer(1, _points(child.get("data-height")) or 18))
        elif tag == "div" and "page-break" in classes:
            out.append(PageBreak())
        elif tag in ("div", "section", "article", "main", "header", "tbody", "thead"):
            if list(child) and any(isinstance(c.tag, str) and c.tag not in ("b", "strong", "i", "em", "span", "br") for c in child):
                out.extend(_blocks(child, styles, firm, width))
            else:
                text = _inline(child)
                if text:
                    out.append(Paragraph(text, _style_for(styles, styles["p"], classes, "div")))
        if (child.tail or "").strip():
            loose.append(html.escape(child.tail, quote=False))
    flush()
    return out


def layout(markup: str, firm: dict, title: str, author: str, creation: datetime) -> tuple[bytes, int, str]:
    """Lays a filled template out on A4 pages. Says the PDF's bytes, how many pages it has, and its text."""
    import lxml.html
    from reportlab.lib.pagesizes import A4
    from reportlab.lib.units import mm
    from reportlab.platypus import Paragraph, SimpleDocTemplate

    _fonts()
    styles = _styles()
    try:
        root = lxml.html.document_fromstring(markup or "<p></p>")
    except Exception:
        raise RenderError("The template doesn't make HTML that can be read.", "Check the template's tags are closed, then finalize again.") from None
    for bad in root.xpath("//script|//style|//link|//iframe|//object|//embed"):
        bad.getparent().remove(bad)
    body = root.find("body") if root.find("body") is not None else root
    footers = body.findall(".//footer")
    footer_text = " · ".join(_inline(f) for f in footers if _inline(f))
    for f in footers:
        f.getparent().remove(f)
    margin = 18 * mm
    out = io.BytesIO()
    doc = SimpleDocTemplate(out, pagesize=A4, leftMargin=margin, rightMargin=margin, topMargin=16 * mm, bottomMargin=24 * mm, title=title, author=author, creator="Sepia", producer="Sepia", subject=title)
    width = A4[0] - 2 * margin
    story = _blocks(body, styles, firm, width) or [Paragraph("", styles["p"])]
    pages = {"count": 0}

    def page(canvas, document):
        pages["count"] += 1
        if pages["count"] > MOST_PAGES:
            raise RenderError(f"The document would be longer than {MOST_PAGES} pages.", "Check the template doesn't repeat itself, then finalize again.")
        canvas.saveState()
        if footer_text:
            para = Paragraph(footer_text, styles["footer"])
            _, h = para.wrap(width, 30 * mm)
            para.drawOn(canvas, margin, 10 * mm + max(0, 9 * mm - h))
        canvas.setFont(FONT, 7.5)
        canvas.setFillColorRGB(*MUTED)
        canvas.drawRightString(A4[0] - margin, 6 * mm, f"{document.page}")
        canvas.restoreState()

    try:
        doc.build(story, onFirstPage=page, onLaterPages=page)
    except RenderError:
        raise
    except Exception as e:
        raise RenderError(f"The document couldn't be laid out ({type(e).__name__}).", "Check the template's tables have the same number of cells in each row, then finalize again.") from None
    text = re.sub(r"\s+", " ", " ".join(t for t in body.itertext())).strip()
    if footer_text:
        text = f"{text} {html.unescape(re.sub('<[^>]+>', ' ', footer_text))}".strip()
    return out.getvalue(), pages["count"], text


# --- PDF/A-3 and Factur-X ------------------------------------------------------------------------------------------


def _pdf_date(moment: datetime) -> str:
    return moment.astimezone(timezone.utc).strftime("D:%Y%m%d%H%M%SZ")


def _xmp_date(moment: datetime) -> str:
    return moment.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def _xml_text(value: str) -> str:
    return html.escape(value or "", quote=True)


def xmp(title: str, author: str, creation: datetime, facturx: bool) -> bytes:
    """The PDF's XMP metadata: what PDF/A-3b asks for, the same as its document information, and Factur-X's own."""
    created = _xmp_date(creation)
    extension = ""
    facturx_description = ""
    if facturx:
        extension = """
  <rdf:Description rdf:about="" xmlns:pdfaExtension="http://www.aiim.org/pdfa/ns/extension/" xmlns:pdfaSchema="http://www.aiim.org/pdfa/ns/schema#" xmlns:pdfaProperty="http://www.aiim.org/pdfa/ns/property#">
   <pdfaExtension:schemas>
    <rdf:Bag>
     <rdf:li rdf:parseType="Resource">
      <pdfaSchema:schema>Factur-X PDFA Extension Schema</pdfaSchema:schema>
      <pdfaSchema:namespaceURI>urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#</pdfaSchema:namespaceURI>
      <pdfaSchema:prefix>fx</pdfaSchema:prefix>
      <pdfaSchema:property>
       <rdf:Seq>
        <rdf:li rdf:parseType="Resource"><pdfaProperty:name>DocumentFileName</pdfaProperty:name><pdfaProperty:valueType>Text</pdfaProperty:valueType><pdfaProperty:category>external</pdfaProperty:category><pdfaProperty:description>The name of the embedded XML document</pdfaProperty:description></rdf:li>
        <rdf:li rdf:parseType="Resource"><pdfaProperty:name>DocumentType</pdfaProperty:name><pdfaProperty:valueType>Text</pdfaProperty:valueType><pdfaProperty:category>external</pdfaProperty:category><pdfaProperty:description>The type of the hybrid document in capital letters, e.g. INVOICE or ORDER</pdfaProperty:description></rdf:li>
        <rdf:li rdf:parseType="Resource"><pdfaProperty:name>Version</pdfaProperty:name><pdfaProperty:valueType>Text</pdfaProperty:valueType><pdfaProperty:category>external</pdfaProperty:category><pdfaProperty:description>The actual version of the standard applying to the embedded XML document</pdfaProperty:description></rdf:li>
        <rdf:li rdf:parseType="Resource"><pdfaProperty:name>ConformanceLevel</pdfaProperty:name><pdfaProperty:valueType>Text</pdfaProperty:valueType><pdfaProperty:category>external</pdfaProperty:category><pdfaProperty:description>The conformance level of the embedded XML document</pdfaProperty:description></rdf:li>
       </rdf:Seq>
      </pdfaSchema:property>
     </rdf:li>
    </rdf:Bag>
   </pdfaExtension:schemas>
  </rdf:Description>"""
        facturx_description = f"""
  <rdf:Description rdf:about="" xmlns:fx="urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#">
   <fx:DocumentType>INVOICE</fx:DocumentType>
   <fx:DocumentFileName>{FACTURX_NAME}</fx:DocumentFileName>
   <fx:Version>1.0</fx:Version>
   <fx:ConformanceLevel>EN 16931</fx:ConformanceLevel>
  </rdf:Description>"""
    text = f"""<?xpacket begin="﻿" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:pdfaid="http://www.aiim.org/pdfa/ns/id/">
   <pdfaid:part>3</pdfaid:part>
   <pdfaid:conformance>B</pdfaid:conformance>
  </rdf:Description>
  <rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/">
   <dc:format>application/pdf</dc:format>
   <dc:title><rdf:Alt><rdf:li xml:lang="x-default">{_xml_text(title)}</rdf:li></rdf:Alt></dc:title>
   <dc:creator><rdf:Seq><rdf:li>{_xml_text(author)}</rdf:li></rdf:Seq></dc:creator>
   <dc:description><rdf:Alt><rdf:li xml:lang="x-default">{_xml_text(title)}</rdf:li></rdf:Alt></dc:description>
  </rdf:Description>
  <rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/">
   <xmp:CreatorTool>Sepia</xmp:CreatorTool>
   <xmp:CreateDate>{created}</xmp:CreateDate>
   <xmp:ModifyDate>{created}</xmp:ModifyDate>
   <xmp:MetadataDate>{created}</xmp:MetadataDate>
  </rdf:Description>
  <rdf:Description rdf:about="" xmlns:pdf="http://ns.adobe.com/pdf/1.3/">
   <pdf:Producer>Sepia</pdf:Producer>
  </rdf:Description>{extension}{facturx_description}
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"""
    return text.encode("utf-8")


def _srgb_profile() -> bytes:
    """An sRGB ICC profile, which Pillow's colour management makes, for the PDF/A output intent.

    Its header (bytes 24 to 36) holds the time it was made, to the second. That is set to a fixed date, so the same
    record renders the same bytes whenever it's rendered.
    """
    from PIL import ImageCms

    made = ImageCms.ImageCmsProfile(ImageCms.createProfile("sRGB")).tobytes()
    return made[:24] + struct.pack(">6H", 2000, 1, 1, 0, 0, 0) + made[36:]


def pdf_a3(pdf: bytes, title: str, author: str, creation: datetime, attachment: bytes | None) -> bytes:
    """Makes a PDF that ReportLab laid out PDF/A-3b, and attaches `factur-x.xml` if there's an e-invoice."""
    from pypdf import PdfReader, PdfWriter
    from pypdf.generic import ArrayObject, ByteStringObject, DecodedStreamObject, DictionaryObject, NameObject, NumberObject, TextStringObject

    writer = PdfWriter(clone_from=PdfReader(io.BytesIO(pdf)))
    writer.pdf_header = b"%PDF-1.7"
    stamp = _pdf_date(creation)
    writer.add_metadata({"/Title": title, "/Author": author, "/Subject": title, "/Creator": "Sepia", "/Producer": "Sepia", "/CreationDate": stamp, "/ModDate": stamp})
    info = writer._info.get_object() if writer._info is not None else None
    if info is not None and "/Keywords" in info:
        del info["/Keywords"]
    catalog = writer._root_object

    metadata = DecodedStreamObject()
    metadata.set_data(xmp(title, author, creation, attachment is not None))
    metadata.update({NameObject("/Type"): NameObject("/Metadata"), NameObject("/Subtype"): NameObject("/XML")})
    catalog[NameObject("/Metadata")] = writer._add_object(metadata)

    icc = DecodedStreamObject()
    icc.set_data(_srgb_profile())
    icc.update({NameObject("/N"): NumberObject(3)})
    intent = DictionaryObject({
        NameObject("/Type"): NameObject("/OutputIntent"),
        NameObject("/S"): NameObject("/GTS_PDFA1"),
        NameObject("/OutputConditionIdentifier"): TextStringObject("sRGB IEC61966-2.1"),
        NameObject("/Info"): TextStringObject("sRGB IEC61966-2.1"),
        NameObject("/DestOutputProfile"): writer._add_object(icc),
    })
    catalog[NameObject("/OutputIntents")] = ArrayObject([writer._add_object(intent)])

    if attachment is not None:
        embedded = DecodedStreamObject()
        embedded.set_data(attachment)
        embedded.update({
            NameObject("/Type"): NameObject("/EmbeddedFile"),
            NameObject("/Subtype"): NameObject("/text#2Fxml"),
            NameObject("/Params"): DictionaryObject({
                NameObject("/ModDate"): TextStringObject(stamp),
                NameObject("/Size"): NumberObject(len(attachment)),
                NameObject("/CheckSum"): ByteStringObject(hashlib.md5(attachment).digest()),
            }),
        })
        spec = DictionaryObject({
            NameObject("/Type"): NameObject("/Filespec"),
            NameObject("/F"): TextStringObject(FACTURX_NAME),
            NameObject("/UF"): TextStringObject(FACTURX_NAME),
            NameObject("/Desc"): TextStringObject("Factur-X e-invoice, EN 16931"),
            NameObject("/AFRelationship"): NameObject("/Alternative"),
            NameObject("/EF"): DictionaryObject({NameObject("/F"): writer._add_object(embedded), NameObject("/UF"): writer._add_object(embedded)}),
        })
        spec_ref = writer._add_object(spec)
        names = catalog.get("/Names")
        names = names.get_object() if names is not None else DictionaryObject()
        names[NameObject("/EmbeddedFiles")] = DictionaryObject({NameObject("/Names"): ArrayObject([TextStringObject(FACTURX_NAME), spec_ref])})
        catalog[NameObject("/Names")] = names
        catalog[NameObject("/AF")] = ArrayObject([spec_ref])

    # The file's ID comes from what it holds, so the same document always makes the same bytes.
    ident = hashlib.md5(pdf + (attachment or b"")).digest()
    writer._ID = ArrayObject([ByteStringObject(ident), ByteStringObject(ident)])
    out = io.BytesIO()
    writer.write(out)
    return out.getvalue()


def _xsd_path() -> Path | None:
    given = os.environ.get("SEPIA_FACTURX_XSD")
    if given and Path(given).is_file():
        return Path(given)
    return _main_xsd(PACKAGE / "schemas" / "facturx")


def _main_xsd(folder: Path) -> Path | None:
    """The schema's main file in a folder of Factur-X's schemas, `Factur-X_EN16931.xsd`, which brings in the others.
    The other EN 16931 files are its parts, and checking against one of them alone fails every invoice."""
    if not folder.is_dir():
        return None
    found = sorted(folder.glob("**/*EN16931*.xsd"))
    main = [p for p in found if p.name.lower() == "factur-x_en16931.xsd"]
    return (main or found or [None])[0]


def parse_xml(xml: bytes):
    from lxml import etree

    parser = etree.XMLParser(resolve_entities=False, no_network=True, huge_tree=False, remove_blank_text=False)
    try:
        return etree.fromstring(xml, parser)
    except etree.XMLSyntaxError as e:
        raise RenderError(f"The e-invoice template doesn't make well-formed XML (line {e.lineno}).", "Fix the XML template in the pack's templates/ folder, then finalize again.") from None


def check_schema(xml: bytes) -> tuple[bool | None, list[str]]:
    """Checks the XML against Factur-X's EN 16931 schema, if it's here. `None` when it isn't."""
    path = _xsd_path()
    if path is None:
        return None, []
    from lxml import etree

    schema = etree.XMLSchema(etree.parse(str(path), etree.XMLParser(no_network=True, resolve_entities=False)))
    ok = schema.validate(parse_xml(xml))
    return ok, [_schema_problem(e) for e in schema.error_log][:20]


def _schema_problem(error) -> str:
    """Where the XML breaks the schema and how, without what's written there: lxml quotes the invoice's own values, and
    whoever finalizes one may not be cleared for all of them."""
    element = re.match(r"Element '(?:\{[^}]*\})?([\w.-]+)'", error.message)
    how = {
        "ENUMERATION": "isn't one of the values allowed there", "PATTERN": "isn't written the way it has to be", "DATATYPE": "isn't the kind of value it has to be",
        "COMPLEX": "isn't expected there, or lacks a part before it", "LENGTH": "is too long or too short", "ATTRIBUTE": "has an attribute that's wrong or missing",
    }
    said = next((words for kind, words in how.items() if kind in error.type_name), "breaks the schema")
    return f"Line {error.line}: {element.group(1) if element else 'something'} {said}."


def _one(node, path: str):
    found = node.xpath(path, namespaces=NS)
    return found[0] if found else None


def _text(node, path: str) -> str:
    found = _one(node, path)
    if found is None:
        return ""
    return (found if isinstance(found, str) else (found.text or "")).strip()


def check_en16931(xml: bytes) -> list[str]:
    """The rules of EN 16931 that say what an invoice must name and how its sums add up, as a CII invoice holds them.
    This isn't every rule of the standard's Schematron: it's the ones a template can get wrong by mistake."""
    root = parse_xml(xml)
    problems = []
    if root.tag != f"{{{NS['rsm']}}}CrossIndustryInvoice":
        return ["The XML isn't a Cross Industry Invoice (rsm:CrossIndustryInvoice)."]
    required = {
        "specification it follows (BT-24)": "rsm:ExchangedDocumentContext/ram:GuidelineSpecifiedDocumentContextParameter/ram:ID",
        "invoice number (BT-1)": "rsm:ExchangedDocument/ram:ID",
        "type code (BT-3)": "rsm:ExchangedDocument/ram:TypeCode",
        "issue date (BT-2)": "rsm:ExchangedDocument/ram:IssueDateTime/udt:DateTimeString",
        "currency (BT-5)": "rsm:SupplyChainTradeTransaction/ram:ApplicableHeaderTradeSettlement/ram:InvoiceCurrencyCode",
        "seller's name (BT-27)": "rsm:SupplyChainTradeTransaction/ram:ApplicableHeaderTradeAgreement/ram:SellerTradeParty/ram:Name",
        "seller's country (BT-40)": "rsm:SupplyChainTradeTransaction/ram:ApplicableHeaderTradeAgreement/ram:SellerTradeParty/ram:PostalTradeAddress/ram:CountryID",
        "buyer's name (BT-44)": "rsm:SupplyChainTradeTransaction/ram:ApplicableHeaderTradeAgreement/ram:BuyerTradeParty/ram:Name",
        "buyer's country (BT-55)": "rsm:SupplyChainTradeTransaction/ram:ApplicableHeaderTradeAgreement/ram:BuyerTradeParty/ram:PostalTradeAddress/ram:CountryID",
    }
    for what, path in required.items():
        if not _text(root, path):
            problems.append(f"It has no {what}.")
    if _text(root, required["specification it follows (BT-24)"]) not in ("", EN16931):
        problems.append(f"Its specification (BT-24) isn't {EN16931}, the EN 16931 profile.")
    if _text(root, required["type code (BT-3)"]) not in ("", "380", "381", "384", "389", "751", "326"):
        problems.append("Its type code (BT-3) isn't one of an invoice's, such as 380, or a credit note's, 381.")
    for what, path in (("seller's", "SellerTradeParty"), ("buyer's", "BuyerTradeParty")):
        code = _text(root, f"rsm:SupplyChainTradeTransaction/ram:ApplicableHeaderTradeAgreement/ram:{path}/ram:PostalTradeAddress/ram:CountryID")
        if code and not re.fullmatch(r"[A-Z]{2}", code):
            problems.append(f"The {what} country isn't a two-letter code, such as DE.")
    seller = _one(root, "rsm:SupplyChainTradeTransaction/ram:ApplicableHeaderTradeAgreement/ram:SellerTradeParty")
    if seller is not None and not seller.xpath("ram:SpecifiedTaxRegistration/ram:ID[normalize-space()]", namespaces=NS):
        problems.append("The seller has neither a VAT number nor a tax number (BT-31 or BT-32), which a VAT category needs (BR-S-2, BR-E-2).")
    lines = root.xpath("rsm:SupplyChainTradeTransaction/ram:IncludedSupplyChainTradeLineItem", namespaces=NS)
    if not lines:
        problems.append("It has no lines (BG-25).")
    line_sum = Decimal(0)
    for i, line in enumerate(lines, start=1):
        net = _decimal(_text(line, "ram:SpecifiedLineTradeSettlement/ram:SpecifiedTradeSettlementLineMonetarySummation/ram:LineTotalAmount"))
        price = _decimal(_text(line, "ram:SpecifiedLineTradeAgreement/ram:NetPriceProductTradePrice/ram:ChargeAmount"))
        quantity = _decimal(_text(line, "ram:SpecifiedLineTradeDelivery/ram:BilledQuantity"))
        base = _decimal(_text(line, "ram:SpecifiedLineTradeAgreement/ram:NetPriceProductTradePrice/ram:BasisQuantity") or 1)
        if not _text(line, "ram:SpecifiedTradeProduct/ram:Name"):
            problems.append(f"Line {i} has no name (BT-153).")
        if not _text(line, "ram:SpecifiedLineTradeSettlement/ram:ApplicableTradeTax/ram:CategoryCode"):
            problems.append(f"Line {i} has no VAT category (BT-151).")
        expected = (price / (base or 1) * quantity).quantize(Decimal("0.01"), rounding=ROUND_HALF_UP)
        if expected != net:
            problems.append(f"Line {i}'s net amount (BT-131) isn't its quantity times its price.")
        line_sum += net
    totals = "rsm:SupplyChainTradeTransaction/ram:ApplicableHeaderTradeSettlement/ram:SpecifiedTradeSettlementHeaderMonetarySummation/"
    line_total = _decimal(_text(root, totals + "ram:LineTotalAmount"))
    allowances = _decimal(_text(root, totals + "ram:AllowanceTotalAmount"))
    charges = _decimal(_text(root, totals + "ram:ChargeTotalAmount"))
    basis = _decimal(_text(root, totals + "ram:TaxBasisTotalAmount"))
    tax = _decimal(_text(root, totals + "ram:TaxTotalAmount"))
    grand = _decimal(_text(root, totals + "ram:GrandTotalAmount"))
    prepaid = _decimal(_text(root, totals + "ram:TotalPrepaidAmount"))
    due = _decimal(_text(root, totals + "ram:DuePayableAmount"))
    if line_total != line_sum:
        problems.append("The sum of its lines (BT-106) isn't what its lines add up to (BR-CO-10).")
    if basis != line_total - allowances + charges:
        problems.append("Its total without VAT (BT-109) isn't its lines less allowances plus charges (BR-CO-13).")
    if grand != basis + tax:
        problems.append("Its total with VAT (BT-112) isn't its total without VAT plus its VAT (BR-CO-15).")
    if due != grand - prepaid:
        problems.append("The amount due (BT-115) isn't its total with VAT less what's been paid (BR-CO-16).")
    breakdown = root.xpath("rsm:SupplyChainTradeTransaction/ram:ApplicableHeaderTradeSettlement/ram:ApplicableTradeTax", namespaces=NS)
    if not breakdown:
        problems.append("It has no VAT breakdown (BG-23).")
    basis_sum, tax_sum = Decimal(0), Decimal(0)
    for group in breakdown:
        category = _text(group, "ram:CategoryCode")
        rate = _decimal(_text(group, "ram:RateApplicablePercent"))
        amount = _decimal(_text(group, "ram:BasisAmount"))
        calculated = _decimal(_text(group, "ram:CalculatedAmount"))
        basis_sum += amount
        tax_sum += calculated
        if (amount * rate / 100).quantize(Decimal("0.01"), rounding=ROUND_HALF_UP) != calculated:
            problems.append(f"The VAT of category {category or '?'} (BT-117) isn't its basis times its rate (BR-CO-17).")
        if category in ("E", "AE", "K", "G", "O") and rate != 0:
            problems.append(f"Category {category} is exempt, so its rate has to be 0.")
        if category in ("E", "AE", "K", "G") and not (_text(group, "ram:ExemptionReason") or _text(group, "ram:ExemptionReasonCode")):
            problems.append(f"Category {category} needs the reason it's exempt (BT-120 or BT-121), such as § 19 UStG (BR-E-10).")
    if breakdown and basis_sum != basis:
        problems.append("The VAT breakdown's bases (BT-116) don't add up to the total without VAT (BT-109).")
    if breakdown and tax_sum != tax:
        problems.append("The VAT breakdown's amounts (BT-117) don't add up to the total VAT (BT-110).")
    return problems


def einvoice(xml_text: str) -> tuple[bytes, dict]:
    """The e-invoice's XML as it's attached, and how it was checked. Refused if it breaks a rule."""
    xml = xml_text.strip().encode("utf-8")
    problems = check_en16931(xml)
    valid, schema_problems = check_schema(xml)
    if valid is False:
        problems = schema_problems + problems
    if problems:
        raise RenderError("The e-invoice isn't valid: " + " ".join(problems[:8]), "Fix what it says in the firm's profile, the record or the pack's XML template, then finalize again.")
    return xml, {"profile": "facturx-en16931", "rules_checked": True, "schema_checked": valid is True, "file_name": FACTURX_NAME}


# --- The command -------------------------------------------------------------------------------------------------


def _after(before: bytes, pdf: bytes) -> tuple[bytes, int]:
    """A PDF's pages after another's, such as a signature's protocol page after the document it signs, and how many
    pages came before."""
    from pypdf import PdfReader, PdfWriter

    first = PdfReader(io.BytesIO(before))
    writer = PdfWriter()
    for page in first.pages:
        writer.add_page(page)
    for page in PdfReader(io.BytesIO(pdf)).pages:
        writer.add_page(page)
    out = io.BytesIO()
    writer.write(out)
    return out.getvalue(), len(first.pages)


def render(request: dict, out: Path) -> dict:
    """Renders one request: `{"kind": "pdf" | "text", "template", "context", "title", "created", "einvoice": {...}}`.
    A PDF is written to `out`; text comes back as the result's `text`. A PDF given as `before_base64`, such as the
    document a signature's protocol page is for, keeps its pages, unchanged, before the rendered ones."""
    kind = request.get("kind", "pdf")
    template = request.get("template")
    if not isinstance(template, str) or not template.strip():
        raise RenderError("There's no template to render.", "Name a template in the pack's templates/ folder.")
    context = request.get("context") or {}
    if kind == "text":
        text = fill(template, context, request.get("format", "txt"))
        if len(text.encode("utf-8")) > MOST_BYTES:
            raise RenderError("The export is larger than 25 MB.", "Export a shorter period.")
        return {"ok": True, "text": text}
    title = str(request.get("title") or "Document")[:200]
    firm = context.get("firm") or {}
    author = str(firm.get("legal_name") or "")[:200]
    try:
        creation = datetime.fromisoformat(str(request.get("created")).replace("Z", "+00:00"))
        if creation.tzinfo is None:
            creation = creation.replace(tzinfo=timezone.utc)
    except ValueError:
        creation = datetime.now(timezone.utc).replace(microsecond=0)
    attachment, checked = None, None
    if request.get("einvoice"):
        xml_template = (request["einvoice"] or {}).get("template")
        if not xml_template:
            raise RenderError("The e-invoice has no XML template.", "Add the XML template to the pack's templates/ folder.")
        attachment, checked = einvoice(fill(xml_template, context, "xml"))
    markup = fill(template, context, "html")
    laid_out, pages, text = layout(markup, firm, title, author, creation)
    if request.get("before_base64"):
        try:
            before = base64.b64decode(str(request["before_base64"]), validate=True)
        except (ValueError, TypeError):
            raise RenderError("The document to put first couldn't be read.", "Give it as base64.") from None
        laid_out, earlier = _after(before, laid_out)
        pages += earlier
    pdf = pdf_a3(laid_out, title, author, creation, attachment)
    if len(pdf) > MOST_BYTES:
        raise RenderError("The document is larger than 25 MB.", "Make the firm's logo smaller in Settings.")
    out.write_bytes(pdf)
    result = {"ok": True, "sha256": hashlib.sha256(pdf).hexdigest(), "byte_size": len(pdf), "page_count": pages, "text": text[:200_000]}
    if checked:
        result["einvoice"] = checked
    return result


def main(out: Path) -> int:
    """Reads the request on stdin, renders it, and prints one line of JSON."""
    import sys

    try:
        request = json.loads(sys.stdin.read() or "{}")
        result = render(request, out)
    except RenderError as e:
        result = {"ok": False, "errors": [{"message": str(e), "fix": e.fix}]}
    except ImportError as e:
        result = {"ok": False, "errors": [{"message": f"Python lacks {e.name}, which renders documents.", "fix": "Install the connectors' requirements (connectors/requirements.txt) where Sepia runs."}]}
    except Exception as e:  # The engine says what went wrong, so every failure reaches it as JSON, without a record's values.
        result = {"ok": False, "errors": [{"message": f"The document couldn't be rendered ({type(e).__name__}).", "fix": "Check the template, then finalize again."}]}
    print(json.dumps(result))
    return 0 if result.get("ok") else 1
