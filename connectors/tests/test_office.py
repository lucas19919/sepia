"""Word, PowerPoint and Excel files as `documents` reads them, each made here part by part, and files made to do harm."""

import io
import unittest
import zipfile

from sepia_connectors import office
from sepia_connectors.documents import DocumentError, extract_bytes

W = 'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"'
S = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"'
P = (
    'xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" '
    'xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"'
)
KIND = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/"


def packed(parts: dict[str, str]) -> bytes:
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for name, text in parts.items():
            z.writestr(name, text)
    return out.getvalue()


def rels(*targets: tuple[str, str, str]) -> str:
    inside = "".join(f'<Relationship Id="{i}" Type="{KIND}{kind}" Target="{target}"/>' for i, kind, target in targets)
    return f'<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{inside}</Relationships>'


def para(text: str, style: str = "") -> str:
    chosen = f'<w:pPr><w:pStyle w:val="{style}"/></w:pPr>' if style else ""
    return f"<w:p>{chosen}<w:r><w:t>{text}</w:t></w:r></w:p>"


def word(body: str) -> bytes:
    # German Word names its heading style `berschrift1`, and says what it is only by its outline level.
    styles = f'<w:styles {W}><w:style w:styleId="berschrift1"><w:name w:val="heading 1"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style><w:style w:styleId="Eigene"><w:basedOn w:val="berschrift1"/></w:style></w:styles>'
    return packed({"word/document.xml": f"<w:document {W}><w:body>{body}</w:body></w:document>", "word/styles.xml": styles})


class OfficeTest(unittest.TestCase):
    def test_a_word_file_keeps_its_headings_tables_and_pages(self):
        row = lambda *cells: "<w:tr>" + "".join(f"<w:tc>{para(c)}</w:tc>" for c in cells) + "</w:tr>"  # noqa: E731
        doc = extract_bytes(
            word(
                para("Lieferung", "berschrift1")
                + para("Wir liefern in drei Wochen.")
                + f"<w:tbl>{row('Teil', 'Preis')}{row('Kegelrad', '12,50')}</w:tbl>"
                + '<w:p><w:r><w:lastRenderedPageBreak/><w:t>Auf Seite zwei.</w:t></w:r></w:p>'
                + para("Haftung", "Eigene")
                + "<w:p><w:r><w:t>Wir haften </w:t></w:r><w:del><w:r><w:delText>nicht </w:delText></w:r></w:del><w:ins><w:r><w:t>voll.</w:t></w:r></w:ins></w:p>"
            ),
            "Angebot.docx",
        )
        self.assertEqual(doc["mime_type"], office.KINDS["docx"])
        self.assertEqual(doc["page_count"], 2)
        self.assertEqual(
            [(c["page"], c["section"], c["text"]) for c in doc["chunks"]],
            [
                (1, "Lieferung", "# Lieferung\nWir liefern in drei Wochen.\nTeil | Preis\nKegelrad | 12,50"),
                (2, "Lieferung", "Auf Seite zwei."),
                (2, "Haftung", "# Haftung\nWir haften voll."),
            ],
        )

    def test_a_presentation_is_a_page_for_each_slide_in_the_order_shown(self):
        slide = lambda title, text: (  # noqa: E731
            f'<p:sld {P}><p:cSld><p:spTree><p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>{title}</a:t></a:r></a:p></p:txBody></p:sp>'
            f"<p:sp><p:nvSpPr><p:nvPr/></p:nvSpPr><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"
        )
        doc = extract_bytes(
            packed({
                "ppt/presentation.xml": f'<p:presentation {P}><p:sldIdLst><p:sldId id="1" r:id="b"/><p:sldId id="2" r:id="a"/></p:sldIdLst></p:presentation>',
                "ppt/_rels/presentation.xml.rels": rels(("a", "slide", "slides/slide1.xml"), ("b", "slide", "slides/slide2.xml")),
                "ppt/slides/slide1.xml": slide("Ausblick", "Mehr Aufträge"),
                "ppt/slides/slide2.xml": slide("Rückblick", "Ein gutes Jahr"),
            }),
            "Jahr.pptx",
        )
        self.assertEqual([(c["page"], c["text"]) for c in doc["chunks"]], [(1, "# Rückblick\nEin gutes Jahr"), (2, "# Ausblick\nMehr Aufträge")])

    def test_a_workbook_is_a_page_for_each_sheet_with_its_rows_whole(self):
        doc = extract_bytes(
            packed({
                "xl/workbook.xml": f'<workbook {S}><sheets><sheet name="Preise" sheetId="1" r:id="a"/><sheet name="Intern" sheetId="2" state="hidden" r:id="b"/></sheets></workbook>',
                "xl/_rels/workbook.xml.rels": rels(("a", "worksheet", "worksheets/sheet1.xml"), ("b", "worksheet", "worksheets/sheet2.xml"), ("c", "sharedStrings", "sharedStrings.xml")),
                "xl/sharedStrings.xml": f"<sst {S}><si><t>Teil</t></si><si><t>Gültig ab</t></si></sst>",
                "xl/styles.xml": f'<styleSheet {S}><numFmts><numFmt numFmtId="164" formatCode="dd.mm.yyyy"/><numFmt numFmtId="165" formatCode="0.00 &quot;per day&quot;"/></numFmts><cellXfs><xf numFmtId="0"/><xf numFmtId="164"/><xf numFmtId="165"/></cellXfs></styleSheet>',
                "xl/worksheets/sheet1.xml": f'<worksheet {S}><sheetData><row><c r="A1" t="s"><v>0</v></c><c r="C1" t="s"><v>1</v></c></row><row><c r="A2" t="inlineStr"><is><t>KR-118</t></is></c><c r="B2" s="2"><v>12.5</v></c><c r="C2" s="1"><v>46388</v></c></row></sheetData></worksheet>',
                "xl/worksheets/sheet2.xml": f'<worksheet {S}><sheetData><row><c r="A1"><v>7</v></c></row></sheetData></worksheet>',
            }),
            "Preise.xlsx",
        )
        self.assertEqual([c["text"] for c in doc["chunks"]], ["# Preise\nTeil | | Gültig ab\nKR-118 | 12.5 | 2027-01-01"])

    def test_a_letters_tabs_are_columns_and_a_lists_only_set_it_in(self):
        tabbed = lambda *parts: "<w:p>" + "<w:r><w:tab/></w:r>".join(f"<w:r><w:t>{p}</w:t></w:r>" for p in parts) + "</w:p>"  # noqa: E731
        doc = extract_bytes(
            word(tabbed("Autohaus Pfleiderich", "", "Angebots-Nr.", "AN-24-036") + tabbed("", "Datum", "05.12.2024") + tabbed("§ 6", "Verzug") + tabbed("1.", "Stahl", "12,50") + tabbed("•", "Lieferung frei")),
            "Angebot.docx",
        )
        self.assertEqual(
            "\n".join(c["text"] for c in doc["chunks"]),
            "Autohaus Pfleiderich | Angebots-Nr. | AN-24-036\nDatum | 05.12.2024\n§ 6 Verzug\n1. Stahl | 12,50\n• Lieferung frei",
        )

    def test_what_stands_on_every_page_or_slide_and_its_label_are_read_once(self):
        label = (
            '<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/custom-properties" xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes">'
            '<property name="MSIP_Label_1f-2_Name"><vt:lpwstr>Restricted</vt:lpwstr></property><property name="MSIP_Label_1f-2_SiteId"><vt:lpwstr>77-88</vt:lpwstr></property></Properties>'
        )
        watermark = '<w:p><w:r><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml"><v:textpath string="VERTRAULICH"/></v:shape></w:pict></w:r></w:p>'
        letter = extract_bytes(
            packed({
                "word/document.xml": f"<w:document {W}><w:body>{para('Wir bestellen zehn Lager.')}</w:body></w:document>",
                "word/_rels/document.xml.rels": rels(("a", "header", "header1.xml"), ("b", "header", "header2.xml"), ("c", "footer", "footer1.xml")),
                "word/header1.xml": f"<w:hdr {W}>{para('Kaiser GmbH')}{watermark}</w:hdr>",
                "word/header2.xml": f"<w:hdr {W}>{para('Kaiser GmbH')}</w:hdr>",
                "word/footer1.xml": f"<w:ftr {W}>{para('Nur intern')}</w:ftr>",
                "docProps/custom.xml": label,
            }),
            "Brief.docx",
        )
        self.assertEqual([c["text"] for c in letter["chunks"]], ["Restricted\nKaiser GmbH\nVERTRAULICH\nWir bestellen zehn Lager.\nNur intern"])

        shape = lambda text, ph="": f"<p:sp><p:nvSpPr><p:nvPr>{ph}</p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>"  # noqa: E731
        drawn = lambda tag, *shapes: f"<p:{tag} {P}><p:cSld><p:spTree>{''.join(shapes)}</p:spTree></p:cSld></p:{tag}>"  # noqa: E731
        slides = extract_bytes(
            packed({
                "ppt/presentation.xml": f'<p:presentation {P}><p:sldIdLst><p:sldId id="1" r:id="a"/><p:sldId id="2" r:id="b"/></p:sldIdLst></p:presentation>',
                "ppt/_rels/presentation.xml.rels": rels(("a", "slide", "slides/slide1.xml"), ("b", "slide", "slides/slide2.xml")),
                "ppt/slides/slide1.xml": drawn("sld", shape("Umsatz"), shape("Nur intern", '<p:ph type="ftr"/>')),
                "ppt/slides/slide2.xml": drawn("sld", shape("Ausblick"), shape("Nur intern", '<p:ph type="ftr"/>')),
                "ppt/slides/_rels/slide1.xml.rels": rels(("a", "slideLayout", "../slideLayouts/slideLayout1.xml")),
                "ppt/slides/_rels/slide2.xml.rels": rels(("a", "slideLayout", "../slideLayouts/slideLayout1.xml")),
                "ppt/slideLayouts/slideLayout1.xml": drawn("sldLayout", shape("Titel bearbeiten", '<p:ph type="title"/>')),
                "ppt/slideLayouts/_rels/slideLayout1.xml.rels": rels(("a", "slideMaster", "../slideMasters/slideMaster1.xml")),
                "ppt/slideMasters/slideMaster1.xml": drawn("sldMaster", shape("Streng vertraulich")),
            }),
            "Jahr.pptx",
        )
        self.assertEqual([c["text"] for c in slides["chunks"]], ["Umsatz\nNur intern\nStreng vertraulich", "Ausblick"])

    def test_a_file_made_to_do_harm_is_refused_in_sepias_own_words(self):
        entity = f'<!DOCTYPE d [<!ENTITY a SYSTEM "file:///etc/passwd">]><w:document {W}><w:body>{para("&a;SECRET")}</w:body></w:document>'
        broken = f"<w:document {W}><w:body>SECRET"
        for data in (packed({"word/document.xml": entity}), packed({"word/document.xml": broken}), word(para("SECRET"))[:-40]):
            with self.assertRaises(DocumentError) as caught:
                extract_bytes(data, "x.docx")
            self.assertNotIn("SECRET", str(caught.exception))
            self.assertNotIn("passwd", str(caught.exception))
        most, office.MOST_PART = office.MOST_PART, 1000
        try:
            with self.assertRaisesRegex(DocumentError, "unpacks to more"):
                extract_bytes(word(para("a" * 5000)), "big.docx")
        finally:
            office.MOST_PART = most

    def test_a_zip_that_isnt_an_office_file_has_no_text(self):
        with self.assertRaises(DocumentError):
            extract_bytes(packed({"notes.txt": "hello"}), "archive.zip")


if __name__ == "__main__":
    unittest.main()
