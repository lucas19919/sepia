"""Unit tests for the document renderer: a finalized record's PDF/A-3 with its Factur-X e-invoice,
the EN 16931 rules it's checked against, and an export's text. They render the billing sample's own templates, so a
template that breaks a rule fails here. The official XSD is checked only where it's installed (SEPIA_FACTURX_XSD)."""

from __future__ import annotations

import copy
import io
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from sepia_connectors import render as r

TEMPLATES = Path(__file__).resolve().parents[2] / "samples" / "apps" / "billing" / "templates"


def money(amount):
    return {"amount": amount, "currency": "EUR"}


FIRM = {
    "legal_name": "Studio Beispiel",
    "street": "Musterweg 5",
    "postcode": "10115",
    "city": "Berlin",
    "country": "DE",
    "tax_number": "12/345/67890",
    "vat_id": "DE123456789",
    "iban": "DE89370400440532013000",
    "bic": "COBADEFFXXX",
    "email": "office@studio.example",
    "default_tax_rate": 19,
    "payment_days": 14,
    "small_business": False,
}
DOC = {
    "type": "Invoice",
    "id": "inv-1",
    "number": "RE-2026-0001",
    "name": "Website",
    "kind": "invoice",
    "issued_on": "2026-12-13",
    "delivered_on": "2026-12-10",
    "due_on": "2026-12-27",
    "client": {"name": "Kunde GmbH", "street": "Hauptstraße 1", "postcode": "80331", "city": "München", "country": "Deutschland", "email": "ap@kunde.example"},
    "lines": [
        {"name": "Konzeption", "quantity": 12.5, "unit": "hour", "unit_price": money(95.0), "tax_rate": None, "position": 1},
        {"name": "Umsetzung", "quantity": 1, "unit": "flat", "unit_price": money(2400.0), "tax_rate": None, "position": 2},
    ],
}


def request(firm=None, doc=None):
    return {
        "kind": "pdf",
        "template": (TEMPLATES / "invoice.html").read_text(encoding="utf-8"),
        "context": {"doc": doc or DOC, "firm": firm or FIRM, "frozen_at": "2026-12-13T10:00:00Z", "today": "2026-12-13"},
        "title": "Rechnung RE-2026-0001",
        "created": "2026-12-13T10:00:00Z",
        "einvoice": {"profile": "facturx-en16931", "template": (TEMPLATES / "factur-x.xml").read_text(encoding="utf-8")},
    }


def rendered(req):
    with tempfile.TemporaryDirectory() as folder:
        out = Path(folder) / "out.pdf"
        result = r.render(req, out)
        return result, out.read_bytes()


class Invoice(unittest.TestCase):
    def test_an_invoice_is_a_pdf_a3_with_its_factur_x_inside(self):
        from pypdf import PdfReader

        result, pdf = rendered(request())
        self.assertTrue(result["ok"])
        self.assertTrue(pdf.startswith(b"%PDF-1.7"))
        self.assertEqual(result["einvoice"]["profile"], "facturx-en16931")
        self.assertTrue(result["einvoice"]["rules_checked"])
        reader = PdfReader(io.BytesIO(pdf))
        root = reader.trailer["/Root"]
        # The XML is attached as the invoice's alternative, and named as Factur-X names it.
        files = reader.attachments
        self.assertIn("factur-x.xml", files)
        xml = files["factur-x.xml"][0]
        self.assertIn(b"urn:cen.eu:en16931:2017", xml)
        self.assertIn(b"RE-2026-0001", xml)
        af = root["/AF"][0].get_object()
        self.assertEqual(af["/AFRelationship"], "/Alternative")
        # PDF/A-3b: its XMP says so, with the Factur-X schema, and it has an sRGB output intent.
        meta = root["/Metadata"].get_object().get_data()
        self.assertIn(b"<pdfaid:part>3</pdfaid:part>", meta)
        self.assertIn(b"<pdfaid:conformance>B</pdfaid:conformance>", meta)
        self.assertIn(b"<fx:ConformanceLevel>EN 16931</fx:ConformanceLevel>", meta)
        self.assertEqual(root["/OutputIntents"][0].get_object()["/S"], "/GTS_PDFA1")
        # Every font is embedded, which PDF/A requires.
        for page in reader.pages:
            for font in page["/Resources"]["/Font"].values():
                descriptor = font.get_object()["/FontDescriptor"].get_object()
                self.assertTrue(any(k in descriptor for k in ("/FontFile", "/FontFile2", "/FontFile3")))
        # The sums are on it: 12.5 × 95 + 2400 = 3587.50 net, 681.63 VAT, 4269.13 due.
        self.assertIn("4.269,13", result["text"])
        self.assertIn(b"<ram:DuePayableAmount>4269.13</ram:DuePayableAmount>", xml)

    def test_the_same_record_renders_the_same_bytes(self):
        first, a = rendered(request())
        second, b = rendered(request())
        self.assertEqual(a, b)
        self.assertEqual(first["sha256"], second["sha256"])

    def test_the_colour_profile_holds_no_clock(self):
        from sepia_connectors.render import _srgb_profile

        self.assertEqual(_srgb_profile()[24:36], bytes.fromhex("07d000010001000000000000"))

    def test_a_small_business_charges_no_vat_and_says_why(self):
        firm = dict(FIRM, small_business=True, vat_id="")
        result, pdf = rendered(request(firm=firm))
        self.assertIn("§ 19 UStG", result["text"])
        from pypdf import PdfReader

        xml = PdfReader(io.BytesIO(pdf)).attachments["factur-x.xml"][0]
        self.assertIn(b"<ram:CategoryCode>E</ram:CategoryCode>", xml)
        self.assertIn(b"<ram:TaxTotalAmount currencyID=\"EUR\">0.00</ram:TaxTotalAmount>", xml)
        self.assertEqual(r.check_en16931(xml), [])

    def test_an_invoice_that_breaks_a_rule_isnt_made(self):
        firm = dict(FIRM, vat_id="", tax_number="")
        with self.assertRaises(r.RenderError) as refused:
            rendered(request(firm=firm))
        self.assertIn("isn't valid", str(refused.exception))
        doc = copy.deepcopy(DOC)
        doc["client"]["name"] = ""
        with self.assertRaises(r.RenderError):
            rendered(request(doc=doc))

    def test_the_rules_catch_sums_that_dont_add_up(self):
        _, pdf = rendered(request())
        from pypdf import PdfReader

        xml = PdfReader(io.BytesIO(pdf)).attachments["factur-x.xml"][0]
        broken = xml.replace(b"<ram:DuePayableAmount>4269.13</ram:DuePayableAmount>", b"<ram:DuePayableAmount>4269.14</ram:DuePayableAmount>")
        self.assertTrue(r.check_en16931(broken))

    @unittest.skipUnless(r._xsd_path(), "The Factur-X XSD isn't installed here (SEPIA_FACTURX_XSD).")
    def test_the_xml_holds_to_the_official_schema(self):
        _, pdf = rendered(request())
        from pypdf import PdfReader

        xml = PdfReader(io.BytesIO(pdf)).attachments["factur-x.xml"][0]
        valid, problems = r.check_schema(xml)
        self.assertTrue(valid, problems)

    def test_a_schema_problem_says_where_and_how_but_not_what_is_written_there(self):
        schema = '<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema"><xs:element name="Name"><xs:simpleType><xs:restriction base="xs:string"><xs:enumeration value="A"/></xs:restriction></xs:simpleType></xs:element></xs:schema>'
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "small.xsd"
            path.write_text(schema, encoding="utf-8")
            with mock.patch.object(r, "_xsd_path", return_value=path):
                self.assertEqual(r.check_schema(b"<Name>A</Name>"), (True, []))
                valid, problems = r.check_schema(b"<Name>Kessler Bau, DE02 1203</Name>")
        self.assertFalse(valid)
        self.assertIn("Line 1: Name isn't one of the values allowed there.", problems)
        self.assertNotIn("Kessler", " ".join(problems))

    def test_the_schema_is_checked_against_its_main_file(self):
        # The official Factur-X schemas, as they unpack: the main file sorts after its parts, which alone fail every
        # invoice. Empty files with their names stand in for them.
        with tempfile.TemporaryDirectory() as folder:
            names = [
                "Factur-X_1.09_EN16931_urn_un_unece_uncefact_data_standard_QualifiedDataType_100.xsd",
                "Factur-X_1.09_EN16931_urn_un_unece_uncefact_data_standard_ReusableAggregateBusinessInformationEntity_100.xsd",
                "Factur-X_1.09_EN16931_urn_un_unece_uncefact_data_standard_UnqualifiedDataType_100.xsd",
                "Factur-X_EN16931.xsd",
            ]
            schemas = Path(folder) / "facturx-en16931"
            schemas.mkdir()
            for name in names:
                (schemas / name).touch()
            self.assertEqual(r._main_xsd(Path(folder)), schemas / "Factur-X_EN16931.xsd")
            self.assertIsNone(r._main_xsd(Path(folder) / "missing"))


class Templates(unittest.TestCase):
    def test_a_template_reads_nothing_but_what_it_is_given(self):
        # The sandbox: an attribute behind underscores is nothing, so nothing of Python's shows.
        self.assertEqual(r.fill("{{ ''.__class__.__mro__ }}", {}, "txt").strip(), "")
        self.assertEqual(r.fill("{{ doc.name }}", {"doc": {"name": {"untrusted_text": "<b>x</b>"}}}, "html"), "&lt;b&gt;x&lt;/b&gt;")

    def test_a_csv_field_never_starts_a_formula(self):
        # A client named like a formula stays a name in the accountant's export.
        for formula in ("=HYPERLINK(\"http://x.example\")", "+1+1", "-2+3", "@SUM(A1)"):
            self.assertTrue(r._csv(formula).startswith("\"'"), formula)
        self.assertEqual(r._csv("Acme GmbH"), '"Acme GmbH"')

    def test_an_export_is_text(self):
        records = [dict(DOC)]
        req = {
            "kind": "text",
            "format": "csv",
            "template": (TEMPLATES / "datev.csv").read_text(encoding="utf-8"),
            "context": {"records": records, "firm": dict(FIRM, datev_consultant="1234567", datev_client="12345"), "period": {"from": "2026-12-01", "to": "2026-12-31"}, "created": "2026-12-14T09:00:00Z"},
        }
        result = r.render(req, Path("unused.pdf"))
        lines = result["text"].splitlines()
        self.assertTrue(lines[0].startswith('"EXTF";700;21'))
        self.assertTrue(any("RE-2026-0001" in line for line in lines[2:]))


class Signature(unittest.TestCase):
    def test_a_protocol_page_comes_after_the_document_it_signs_whose_pages_stay_as_they_were(self):
        import base64

        from pypdf import PdfReader

        _, frozen = rendered(request())
        before = len(PdfReader(io.BytesIO(frozen)).pages)
        req = {
            "kind": "pdf",
            "template": (TEMPLATES / "signature.html").read_text(encoding="utf-8"),
            "context": {
                "doc": DOC,
                "firm": FIRM,
                "signature": {
                    "name": "Karla Kunde",
                    "address": "k•••@kunde.example",
                    "signed_at": "2026-12-14T15:42:07Z",
                    "file_name": "VT-2026-0007.pdf",
                    "document_sha256": "9f" * 32,
                    "from_sha256": "ab" * 32,
                    "events": [{"event": "sent", "at": "2026-12-14T11:05:00Z"}, {"event": "signed", "at": "2026-12-14T15:42:07Z"}],
                },
            },
            "title": "VT-2026-0007 signed",
            "created": "2026-12-14T15:42:07Z",
            "before_base64": base64.b64encode(frozen).decode(),
        }
        result, signed = rendered(req)
        pages = PdfReader(io.BytesIO(signed)).pages
        self.assertEqual(len(pages), before + 1)
        self.assertEqual(result["page_count"], before + 1)
        self.assertIn("Karla Kunde", pages[-1].extract_text())
        self.assertIn("4.269,13", pages[0].extract_text())
        with self.assertRaises(r.RenderError):
            rendered(dict(req, before_base64="not base64!"))


if __name__ == "__main__":
    unittest.main()
