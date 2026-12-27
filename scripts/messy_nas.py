"""Makes a made-up firm's messy file server, for measuring how well Sepia sorts and reads one, with the answers beside it.

`py -3 scripts/messy_nas.py OUT` writes some 480 files to `OUT/files`, in German and English: invoices, quotes, delivery
notes, contracts and what else a metalworking firm keeps, as PDFs, scans, photos, Word, Excel and text, under names people
give files, with copies, versions and things that are no document at all. `OUT/answers.json` says what each one is. It's
the same every time. The firm, everybody it deals with and every number are invented.
"""

import io
import json
import random
import shutil
import sys
import zipfile
from datetime import date, timedelta
from pathlib import Path
from xml.sax.saxutils import escape

import openpyxl
import pypdfium2
from PIL import Image, ImageDraw, ImageFilter, ImageFont
from reportlab.lib.pagesizes import A4
from reportlab.pdfgen import canvas

rnd = random.Random(20261227)

FIRM = ("Tannrau Metallbau GmbH", "Am Sägewerk 4", "83999 Oberquell")
PEOPLE = ["Jana Brückl", "Tomasz Wierch", "Lena Obermoser", "Ferhat Aydogdu", "Marlies Hinterwald", "Ruben Castellano", "Ines Dorfer", "Paul Zwirner"]
CUSTOMERS = [
    ("Wohnbau Lerchental eG", "Lerchenweg 12, 83998 Lerchental"), ("Brauhaus Quellinger KG", "Marktplatz 3, 83999 Oberquell"),
    ("Gemeinde Hinterbruck", "Rathausgasse 1, 83997 Hinterbruck"), ("Dr. Almut Reisenbeck", "Sonnhang 7, 83998 Lerchental"),
    ("Hotel Seeblick Rottmoos GmbH", "Uferstr. 22, 83996 Rottmoos"), ("Kita Sonnenkäfer e.V.", "Gartenstr. 5, 83999 Oberquell"),
    ("Autohaus Pfleiderich", "Industriering 18, 83997 Hinterbruck"), ("Northgate Storage Ltd", "Unit 4, Harrow Quay, Millport ML9 4XX"),
    ("Familie Kowalczyk", "Birkenallee 31, 83999 Oberquell"), ("Zahnarztpraxis Vogelsang & Imhof", "Bahnhofstr. 9, 83996 Rottmoos"),
]
JOBS = ["Balkongeländer", "Carport", "Außentreppe", "Vordach", "Hoftor", "Fluchttreppe", "Handlauf", "Fahrradständer", "Stahlkonsole", "Zaunanlage", "Schaukelgerüst", "Mezzanine floor"]
SUPPLIERS = [
    ("Stahlhandel Grubmaier GmbH", "de"), ("Schrauben Oellinger", "de"), ("Verzinkerei Isenbach AG", "de"), ("Werkzeug Tresselt KG", "de"),
    ("Harrowby Alloys Ltd", "en"), ("Glas Mühlrieder", "de"), ("Brightwell Coatings Inc.", "en"), ("Baustoffe Ziegelbauer OHG", "de"),
]
GOODS = [("Flachstahl 40x5 S235JR", "m", 3.18), ("Vierkantrohr 50x50x3", "m", 9.47), ("Blech DC01 2,0 mm", "Tafel", 61.9), ("Sechskantschraube M12x60 A2", "St", 0.74), ("Feuerverzinken nach ISO 1461", "kg", 0.89),
         ("VSG 8 mm klar", "m²", 78.5), ("Trennscheibe 125x1,0", "St", 1.35), ("Pulverbeschichtung RAL 7016", "m²", 24.6), ("Edelstahlrohr 42,4x2", "m", 14.2), ("Schwerlastanker M10", "St", 2.95)]
GOODS_EN = [("Aluminium plate 6082-T6 10 mm", "pcs", 142.0), ("Extruded angle 50x50x5", "m", 11.3), ("Powder coat, matt black", "sqm", 27.5), ("Zinc primer 20 l", "pcs", 189.0), ("Aluminium tube 60x40x3", "m", 16.8)]
MONTHS = ["Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"]

FILES: Path
ANSWERS: list[dict] = []
TAKEN: set[str] = set()


def day(start=date(2022, 2, 1), end=date(2026, 11, 20)):
    d = start + timedelta(days=rnd.randrange((end - start).days))
    return d - timedelta(days=max(0, d.weekday() - 4))


def money(cents, lang="de"):
    text = f"{cents / 100:,.2f}"
    return text if lang == "en" else text.replace(",", "_").replace(".", ",").replace("_", ".")


def said(d, how):
    return {"de": f"{d.day:02}.{d.month:02}.{d.year}", "short": f"{d.day}.{d.month}.{d.year % 100:02}", "words": f"{d.day}. {MONTHS[d.month - 1]} {d.year}",
            "en": f"{d.day} {d:%B} {d.year}", "us": f"{d:%m/%d/%Y}", "iso": d.isoformat()}[how]


def lines_for(lang):
    out = []
    for name, unit, price in rnd.sample(GOODS_EN if lang == "en" else GOODS, rnd.randint(1, 5)):
        n = rnd.choice([1, 2, 4, 6, 10, 12, 25, 40, 100])
        out.append((name, n, unit, round(price * 100), round(price * 100) * n))
    return out


# Paper: a page is a list of things to draw, so the same words can be a PDF, a scan of it or a Word file.
class Paper:
    def __init__(self, font="Helvetica", size=10):
        self.pages, self.font, self.size = [[]], font, size

    def at(self, x, y, text, size=None, bold=False, right=False):
        self.pages[-1].append((x, y, str(text), size or self.size, bold, right))
        return self

    def rows(self, y, columns, rows, step=16):
        for row in rows:
            for (x, right), text in zip(columns, row):
                self.at(x, y, text, right=right)
            y += step
        return y

    def text(self, y, words, x=60, wide=88, step=14):
        for part in words.split("\n"):
            line = ""
            for word in part.split():
                if len(line) + len(word) > wide:
                    self.at(x, y, line)
                    y, line = y + step, ""
                line = f"{line} {word}".strip()
            self.at(x, y, line)
            y += step + (4 if part else 0)
            if y > 770:
                self.pages.append([])
                y = 70
        return y

    def pdf(self, locked=False):
        out = io.BytesIO()
        kw = {}
        if locked:
            from reportlab.lib.pdfencrypt import StandardEncryption
            kw["encrypt"] = StandardEncryption("nobody-knows", canPrint=0)
        c = canvas.Canvas(out, pagesize=A4, invariant=1, **kw)
        for page in self.pages:
            for x, y, text, size, bold, right in page:
                c.setFont(self.font + ("-Bold" if bold else ""), size)
                (c.drawRightString if right else c.drawString)(x, A4[1] - y, text)
            c.showPage()
        c.save()
        return out.getvalue()

    def words(self):
        """The page's lines, top to bottom, as a Word file or a text file has them."""
        out = []
        for page in self.pages:
            by_line = {}
            for x, y, text, *_ in page:
                by_line.setdefault(y, []).append((x, text))
            out += [[t for _, t in sorted(by_line[y])] for y in sorted(by_line)]
        return out


def scan(pdf, kind="pdf", bad=False, stamp=None):
    """The same pages as an office scanner makes them: a little crooked, grey, with specks, and sometimes a stamp."""
    pictures = []
    doc = pypdfium2.PdfDocument(pdf)
    for number in range(len(doc)):
        page = doc[number].render(scale=(110 if bad else 170) / 72).to_pil().convert("L")
        if stamp and number == 0:
            mark = Image.new("L", (page.width // 3, page.height // 14), 255)
            draw = ImageDraw.Draw(mark)
            draw.rectangle([3, 3, mark.width - 4, mark.height - 4], outline=90, width=4)
            draw.text((14, mark.height // 4), stamp, fill=90, font=ImageFont.load_default(size=mark.height // 3))
            mark = mark.rotate(rnd.uniform(-9, 9), expand=True, fillcolor=255)
            spot = (int(page.width * rnd.uniform(0.5, 0.62)), int(page.height * rnd.uniform(0.62, 0.8)))
            page.paste(Image.composite(mark, page.crop((*spot, spot[0] + mark.width, spot[1] + mark.height)), mark.point(lambda v: 255 if v < 200 else 0)), spot)
        page = page.rotate(rnd.uniform(-2.2, 2.2) if bad else rnd.uniform(-1.0, 1.0), fillcolor=250, resample=Image.BICUBIC)
        noise = Image.effect_noise(page.size, 30 if bad else 14)
        page = Image.blend(page, noise, 0.16 if bad else 0.06)
        if bad:
            page = page.filter(ImageFilter.GaussianBlur(0.6))
        pictures.append(page)
    out = io.BytesIO()
    if kind == "jpg":
        pictures[0].save(out, "JPEG", quality=45 if bad else 70)
    elif kind == "tif":
        pictures[0].save(out, "TIFF", compression="jpeg", save_all=True, append_images=pictures[1:])
    else:
        pictures[0].save(out, "PDF", resolution=110 if bad else 170, save_all=True, append_images=pictures[1:], quality=45 if bad else 70)
    return out.getvalue()


def word(paper):
    rows = "".join("<w:p>" + "<w:r><w:tab/></w:r>".join(f'<w:r><w:t xml:space="preserve">{escape(t)}</w:t></w:r>' for t in line) + "</w:p>" for line in paper.words())
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        def put(name, text):
            z.writestr(zipfile.ZipInfo(name, (2024, 1, 1, 0, 0, 0)), text)
        put("[Content_Types].xml", '<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>')
        put("_rels/.rels", '<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>')
        put("word/document.xml", f'<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{rows}</w:body></w:document>')
    return out.getvalue()


def sheet(name, rows):
    book = openpyxl.Workbook()
    page = book.active
    page.title = name
    for row in rows:
        page.append(row)
    out = io.BytesIO()
    book.save(out)
    return out.getvalue()


def keep(folder, name, data, kind, **answer):
    """Writes a file, under a free name, and its answer."""
    stem, dot, end = name.rpartition(".") if "." in name[1:] else (name, "", "")
    path, n = f"{folder}/{name}", 1
    while path.lower() in TAKEN:
        path, n = f"{folder}/{stem} ({n}){dot}{end}", n + 1
    TAKEN.add(path.lower())
    to = FILES / path
    to.parent.mkdir(parents=True, exist_ok=True)
    to.write_bytes(data)
    ANSWERS.append({"path": path, "kind": kind, **{k: v for k, v in answer.items() if v is not None}})
    return path


# Folders and names, as people leave them. A name says what a file is about two times in three.
def vague(d, end):
    return rnd.choice([f"scan{rnd.randrange(1, 9999):04}.{end}", f"SKM_C{d:%y%m%d}{rnd.randrange(10, 99)}.{end}", f"doc{d:%Y%m%d}.{end}", f"Unbenannt.{end}", f"{d:%Y-%m-%d}.{end}", f"Dokument{rnd.randrange(1, 30)}.{end}", f"IMG_{rnd.randrange(1000, 9999)}.{end}"])


def place(d, *choices):
    return rnd.choice([*choices, *choices, "_Ablage unsortiert", "Desktop Jana ALT", "Neuer Ordner (3)", "temp"])


def write(paper, d, clear, folders, kind, how=None, stamp=None, **answer):
    """One paper in the form `how` says: a PDF, a scan of some sort, or a Word file."""
    how = how or rnd.choices(["pdf", "docx", "scan", "bad", "jpg", "tif"], [50, 0, 28, 10, 8, 4])[0]
    if how == "pdf":
        data, end, reads = paper.pdf(), "pdf", "text"
    elif how == "docx":
        data, end, reads = word(paper), "docx", "text"
    else:
        end = how if how in ("jpg", "tif") else "pdf"
        data, reads = scan(paper.pdf(), end, how == "bad", stamp), "scan"
    named = rnd.random() < (0.72 if reads == "text" else 0.45)
    name = f"{rnd.choice(clear)}.{end}" if named else vague(d, end)
    path = keep(place(d, *folders), name, data, kind, reads=reads, how=how, named=named, day=d.isoformat(), **answer)
    return path, data


def head(p, lang, name, address="", right=False):
    p.at(320 if right else 60, 50, name, 15, True)
    if address:
        p.at(320 if right else 60, 66, address, 8)


# Eight suppliers, each with paper of its own: what they call things, where they put them and how they write a day.
def supplier_invoice(i):
    who = i % len(SUPPLIERS)
    name, lang = SUPPLIERS[who]
    d, items = day(), lines_for(lang)
    net = sum(row[4] for row in items)
    vat = 0 if who == 4 else round(net * (0.0 if lang == "en" else 0.19))
    total = net + vat
    p = Paper(["Helvetica", "Times-Roman", "Courier", "Helvetica"][who % 4].replace("Times-Roman", "Helvetica"), 10 if who != 2 else 9)
    due = d + timedelta(days=rnd.choice([10, 14, 30]))
    if who == 0:
        number = f"{d.year}-{rnd.randrange(10000, 99999)}"
        head(p, lang, name, "Industriestr. 88 · 83995 Kaltenried · USt-IdNr. DE000000018")
        p.at(60, 120, FIRM[0]).at(60, 134, FIRM[1]).at(60, 148, FIRM[2]).at(60, 200, "RECHNUNG", 16, True)
        p.rows(225, [(60, False), (190, False)], [("Rechnungsnummer:", number), ("Rechnungsdatum:", said(d, "de")), ("Kundennummer:", "104-882"), ("Fällig am:", said(due, "de"))])
        y = p.rows(310, [(60, False), (300, False), (370, False), (450, True), (535, True)], [("Bezeichnung", "Menge", "Einheit", "Einzelpreis", "Gesamt"), *[(a, b, c, money(e), money(f)) for a, b, c, e, f in items]])
        p.rows(y + 20, [(380, False), (535, True)], [("Nettobetrag", money(net)), ("zzgl. 19 % MwSt.", money(vat)), ("Rechnungsbetrag", money(total) + " EUR")])
    elif who == 1:
        number = f"RG{rnd.randrange(100000, 999999)}"
        head(p, lang, name, "Schrauben · Muttern · Befestigung", True)
        p.at(60, 110, f"{FIRM[0]}, {FIRM[1]}, {FIRM[2]}").at(60, 170, f"Rechnung Nr. {number}", 13, True).at(400, 170, f"vom {said(d, 'de')}")
        y = p.rows(220, [(60, False), (110, False), (440, True), (535, True)], [("Pos", "Artikel", "Preis", "Betrag"), *[(n, f"{b} {c} {a}", money(e), money(f)) for n, (a, b, c, e, f) in enumerate(items, 1)]])
        p.rows(y + 14, [(330, False), (535, True)], [("Summe netto", money(net)), ("MwSt 19%", money(vat)), ("Zu zahlen", "€ " + money(total))])
        p.text(y + 90, f"Zahlbar innerhalb von {(due - d).days} Tagen ohne Abzug. Bei Zahlung bitte Rechnungsnummer angeben.")
    elif who == 2:
        number = f"VZ-{d:%y}/{rnd.randrange(100, 999)}"
        head(p, lang, name, "Lohnverzinkung seit 1961")
        p.at(60, 120, "An").at(60, 134, FIRM[0]).at(60, 148, FIRM[2]).at(380, 120, "Beleg").at(460, 120, number).at(380, 134, "Datum").at(460, 134, said(d, "short")).at(380, 148, "Auftrag").at(460, 148, rnd.randrange(4000, 9999))
        p.at(60, 200, "Faktura", 14, True)
        y = p.rows(230, [(60, False), (300, False), (535, True)], [(a, f"{b} {c}", money(f)) for a, b, c, e, f in items])
        p.rows(y + 20, [(60, False), (535, True)], [("Warenwert", money(net)), ("Umsatzsteuer 19 v.H.", money(vat)), ("Endbetrag in Euro", money(total))])
    elif who == 3:
        number = str(rnd.randrange(8000000, 8999999))
        head(p, lang, name, "Werkzeuge und Maschinen")
        p.at(60, 130, "Rechnung / Invoice", 14, True)
        p.rows(160, [(60, False), (180, False), (300, False), (420, False)], [("Beleg-Nr.", "Belegdatum", "Kd.-Nr.", "Seite"), (number, said(d, "de"), "55017", "1 von 1")])
        y = p.rows(220, [(60, False), (330, False), (440, True), (535, True)], [("Artikel", "Menge", "EP", "GP"), *[(a, f"{b} {c}", money(e), money(f)) for a, b, c, e, f in items]])
        p.rows(y + 20, [(60, False), (180, False), (300, False), (535, True)], [("Netto", "MwSt. 19,00 %", "", "Brutto EUR"), (money(net), money(vat), "", money(total))])
    elif who == 4:
        number = f"INV-{rnd.randrange(20000, 29999)}"
        head(p, lang, name, "Foundry Lane, Harrowby HB2 7QQ, United Kingdom")
        p.at(430, 50, "INVOICE", 18, True).at(60, 120, "Bill to:", bold=True).at(60, 134, FIRM[0]).at(60, 148, FIRM[2] + ", Germany")
        p.rows(120, [(360, False), (460, False)], [("Invoice number", number), ("Invoice date", said(d, "en")), ("Due date", said(due, "en")), ("Your PO", f"B-{rnd.randrange(300, 999)}")])
        y = p.rows(230, [(60, False), (320, True), (430, True), (535, True)], [("Description", "Qty", "Unit price", "Amount"), *[(a, b, money(e, "en"), money(f, "en")) for a, b, c, e, f in items]])
        p.rows(y + 20, [(380, False), (535, True)], [("Subtotal", money(net, "en")), ("VAT (reverse charge)", "0.00"), ("Amount due", "GBP " + money(total, "en"))])
    elif who == 5:
        number = f"{rnd.randrange(100, 999)}/{d.year}"
        head(p, lang, name, "Glaserei und Fensterbau, Inh. K. Mühlrieder")
        p.at(400, 100, f"Kaltenried, den {said(d, 'words')}").at(60, 130, FIRM[0]).at(60, 160, f"Rechnung {number}", 12, True)
        y = p.text(200, "Sehr geehrte Damen und Herren,\nfür die ausgeführten Arbeiten erlauben wir uns, Ihnen zu berechnen:")
        y = p.rows(y + 10, [(60, False), (535, True)], [(f"{b} {c} {a}", money(f) + " €") for a, b, c, e, f in items])
        p.rows(y + 10, [(60, False), (535, True)], [("zuzüglich 19 % Mehrwertsteuer", money(vat) + " €"), ("Gesamtsumme", money(total) + " €")])
        p.text(y + 70, "Wir bitten um Überweisung auf das unten genannte Konto und danken für den Auftrag.")
    elif who == 6:
        number = f"BC{rnd.randrange(7000, 7999)}"
        head(p, lang, name, "2200 Orchard Mill Rd, Fallon Creek, OH")
        p.at(60, 110, "Tax Invoice", 15, True).at(60, 132, f"No. {number}    Date: {said(d, 'us')}    Terms: Net 30").at(60, 160, f"Sold to: {FIRM[0]}, Oberquell, Germany")
        y = p.rows(200, [(60, False), (390, True), (535, True)], [("Item", "Quantity", "Total"), *[(a, f"{b} {c}", f"${money(f, 'en')}") for a, b, c, e, f in items]])
        p.at(60, y + 24, f"TOTAL DUE: ${money(total, 'en')}", 12, True).at(60, y + 44, "Please remit payment within 30 days.")
    else:
        number = f"{d:%Y%m}{rnd.randrange(100, 999)}"
        head(p, lang, name, "Baustoffe · Mietpark · Container")
        p.at(60, 120, FIRM[0]).at(60, 134, FIRM[1]).at(60, 148, FIRM[2]).at(60, 190, f"Sammelrechnung {number} per {said(d, 'de')}", 12, True).at(60, 208, f"Ihre Kundennummer 2217, Ansprechpartner Herr Falk")
        y = p.rows(240, [(60, False), (160, False), (535, True)], [(f"LS {rnd.randrange(5000, 5999)}", f"{b} {c} {a}", money(f)) for a, b, c, e, f in items])
        p.rows(y + 16, [(330, False), (535, True)], [("Zwischensumme", money(net)), ("+ 19% USt", money(vat)), ("Gesamtbetrag brutto", money(total))])
    short = name.split()[1] if name.split()[0] in ("Stahlhandel", "Schrauben", "Verzinkerei", "Werkzeug", "Glas", "Baustoffe") else name.split()[0]
    clean = number.replace("/", "-")
    write(p, d, [f"Rechnung {short} {clean}", f"RE_{short}_{d:%Y-%m}", f"{d:%Y-%m-%d} {short} Rechnung", f"{short} {clean}", f"ER {clean} {short} bezahlt"],
          [f"Buchhaltung/{d.year}/Eingangsrechnungen", f"Einkauf/{short}", f"Buchhaltung/{d.year}/{d.month:02} {MONTHS[d.month - 1]}"], "supplier_invoice",
          stamp=rnd.choice([None, f"EINGEGANGEN {said(d + timedelta(days=2), 'de')}", "BEZAHLT", "GEBUCHT"]), lang=lang, number=number, total=total, currency={4: "GBP", 6: "USD"}.get(who, "EUR"), party=name)


# The firm's own paper, which changed once: in 2024 it got a new letterhead.
def own(kind, title, d, customer, number, label):
    p = Paper()
    new = d.year >= 2024
    head(p, "de", FIRM[0], f"{FIRM[1]} · {FIRM[2]}", new)
    p.at(60, 120, customer[0]).at(60, 134, customer[1])
    if new:
        p.at(60, 200, title, 16, True)
        p.rows(120, [(360, False), (460, False)], [(label, number), ("Datum", said(d, "de")), ("Bearbeiter", rnd.choice(PEOPLE))])
    else:
        p.at(60, 200, f"{title} Nr. {number}", 13, True).at(400, 200, f"Oberquell, {said(d, 'de')}")
    return p


def job_of():
    customer = rnd.choice(CUSTOMERS)
    return customer, rnd.choice(JOBS), day()


def surname(customer):
    return {"Wohnbau": "Lerchental", "Brauhaus": "Quellinger", "Gemeinde": "Hinterbruck", "Dr.": "Reisenbeck", "Hotel": "Seeblick", "Kita": "Sonnenkäfer", "Autohaus": "Pfleiderich", "Familie": "Kowalczyk", "Zahnarztpraxis": "Vogelsang"}.get(customer[0].split()[0], "Northgate")


def money_paper(kind, i):
    customer, job, d = job_of()
    number = {"own_invoice": f"{d.year}{i:03}", "quote": f"AN-{d:%y}-{i:03}", "order_confirmation": f"AB-{d:%y}-{i:03}"}[kind]
    title, label = {"own_invoice": ("Rechnung", "Rechnungs-Nr."), "quote": ("Angebot", "Angebots-Nr."), "order_confirmation": ("Auftragsbestätigung", "Auftrags-Nr.")}[kind]
    p = own(kind, title, d, customer, number, label)
    items = [(f"{job} nach Aufmaß fertigen", 1, "psch", rnd.randrange(90, 990) * 1000), *[(a, b, c, f) for a, b, c, _, f in lines_for("de")[:3]], ("Montage vor Ort", rnd.randint(4, 40), "Std", rnd.randrange(20, 240) * 1000)]
    net = sum(row[3] for row in items)
    total = net + round(net * 0.19)
    y = p.text(230, {"own_invoice": f"Bauvorhaben {job}, {customer[1]}\nFür die ausgeführten Leistungen stellen wir in Rechnung:", "quote": f"Vielen Dank für Ihre Anfrage. Für {job} bieten wir Ihnen freibleibend an:", "order_confirmation": f"Wir bedanken uns für Ihren Auftrag über {job} und bestätigen ihn wie folgt:"}[kind])
    y = p.rows(y + 10, [(60, False), (330, False), (535, True)], [("Leistung", "Menge", "Betrag"), *[(a, f"{b} {c}", money(f)) for a, b, c, f in items]])
    p.rows(y + 16, [(330, False), (535, True)], [("Netto", money(net)), ("19 % MwSt.", money(total - net)), ({"own_invoice": "Rechnungsbetrag", "quote": "Angebotssumme", "order_confirmation": "Auftragssumme"}[kind], money(total) + " EUR")])
    p.text(y + 90, {"own_invoice": "Zahlbar innerhalb von 14 Tagen ohne Abzug.", "quote": "An dieses Angebot halten wir uns 30 Tage gebunden.", "order_confirmation": f"Voraussichtlicher Liefertermin: {said(d + timedelta(days=42), 'de')}"}[kind])
    short = surname(customer)
    code = {"own_invoice": "RE", "quote": "AN", "order_confirmation": "AB"}[kind]
    folders = [f"Kunden/{short}/{job}", f"Kunden/{short}/{job}", f"Kunden/{short}", {"own_invoice": f"Buchhaltung/{d.year}/Ausgangsrechnungen", "quote": f"Angebote/{d.year}", "order_confirmation": f"Aufträge {d.year}"}[kind]]
    write(p, d, [f"{title} {number} {short}", f"{code} {number}", f"{short} {job} {title}", f"{number}_{short}_{job}".replace(" ", "_")], folders, kind, how=rnd.choices(["pdf", "docx", "scan"], [55, 35, 10])[0], lang="de", number=number, total=total, currency="EUR", party=customer[0], job=job)
    # A quote goes back and forth, so its versions stand beside it.
    if kind == "quote" and i % 3 == 0:
        first = ANSWERS[-1]
        for n in range(2, 2 + rnd.randint(1, 2)):
            q = own(kind, title, d + timedelta(days=9 * n), customer, number, label)
            lower = total - 10000 * n
            q.text(230, f"Vielen Dank für Ihre Anfrage. Für {job} bieten wir Ihnen in überarbeiteter Fassung an:")
            q.rows(300, [(60, False), (330, False), (535, True)], [("Leistung", "Menge", "Betrag"), *[(a, f"{b} {c}", money(f)) for a, b, c, f in items]])
            q.rows(420, [(330, False), (535, True)], [("Nachlass", f"-{money(8403 * n)}"), ("Angebotssumme", money(lower) + " EUR")])
            stem = first["path"].rsplit("/", 1)[1].rsplit(".", 1)[0]
            keep(first["path"].rsplit("/", 1)[0], f"{stem}{rnd.choice([f'_v{n}', f' V{n} final', ' NEU', f' überarb. {n}'])}.docx", word(q), kind, reads="text", how="docx", named=first["named"], day=(d + timedelta(days=9 * n)).isoformat(), lang="de", number=number, total=lower, currency="EUR", party=customer[0], job=job, version_of=first["path"])


def delivery_note(i):
    name, lang = SUPPLIERS[i % len(SUPPLIERS)]
    d, items = day(), lines_for(lang)
    p = Paper("Courier" if i % 3 == 0 else "Helvetica", 9 if i % 3 == 0 else 10)
    number = f"{'LS' if lang == 'de' else 'DN'}{rnd.randrange(10000, 99999)}"
    head(p, lang, name)
    if lang == "en":
        p.at(60, 100, rnd.choice(["DELIVERY NOTE", "PACKING LIST"]), 14, True).at(60, 124, f"Note no.: {number}").at(300, 124, f"Shipped: {said(d, 'en')}").at(60, 144, f"Ship to: {FIRM[0]}, {FIRM[1]}, {FIRM[2]}")
        y = p.rows(190, [(60, False), (400, True)], [("Goods", "Quantity"), *[(a, f"{b} {c}") for a, b, c, *_ in items]])
        p.text(y + 40, "Goods received in good condition: ______________________")
    else:
        p.at(60, 100, "Lieferschein", 14, True).at(60, 124, f"Lieferschein-Nr.: {number}").at(300, 124, f"Lieferdatum: {said(d, 'de')}").at(60, 144, f"Lieferanschrift: {FIRM[0]}, {FIRM[1]}")
        y = p.rows(190, [(60, False), (400, True)], [("Ware", "Menge"), *[(a, f"{b} {c}") for a, b, c, *_ in items]])
        p.text(y + 40, "Ware vollständig und unbeschädigt erhalten.\nUnterschrift Empfänger: ______________________")
    short = name.split()[1] if lang == "de" and name.split()[0] != "Glas" else name.split()[0]
    write(p, d, [f"Lieferschein {short} {number}", f"LS {number}", f"{short} LS {d:%d.%m}", f"Lieferung {short}"], [f"Einkauf/{short}", "Einkauf/Lieferscheine", f"Lager/Wareneingang {d.year}"], "delivery_note",
          how=rnd.choices(["pdf", "scan", "bad", "jpg"], [25, 45, 15, 15])[0], stamp=rnd.choice([None, f"EINGEGANGEN {said(d, 'de')}"]), lang=lang, number=number, party=name)


def contract(i):
    d = day()
    p = Paper()
    what = ["Werkvertrag", "Rahmenvertrag", "Mietvertrag über Gewerberäume", "Wartungsvertrag", "Service Agreement"][i % 5]
    other = rnd.choice(CUSTOMERS[:7] if i % 5 != 4 else CUSTOMERS[7:8])
    en = i % 5 == 4
    p.at(60, 70, what, 16, True)
    if en:
        p.text(110, f"This agreement is made on {said(d, 'en')} between {FIRM[0]} (the Contractor) and {other[0]}, {other[1]} (the Client).\n\n1. Scope\nThe Contractor shall inspect and maintain the mezzanine floors and handrails listed in Schedule A twice a year.\n\n2. Term\nThe agreement runs for two years and renews for one year at a time unless either party gives three months' notice in writing.\n\n3. Fees\nThe Client shall pay an annual fee of GBP {rnd.randint(2, 9)},400, invoiced in advance.\n\n4. Liability\nThe Contractor is liable for damage caused by its own negligence up to the annual fee.\n\n5. Governing law\nThis agreement is governed by the laws of England and Wales.\n\nSigned for the Contractor: ____________   Signed for the Client: ____________")
    else:
        p.text(110, f"zwischen\n{other[0]}, {other[1]}\n- nachfolgend Auftraggeber genannt -\nund\n{FIRM[0]}, {FIRM[1]}, {FIRM[2]}\n- nachfolgend Auftragnehmer genannt -\n\n§ 1 Vertragsgegenstand\nDer Auftragnehmer verpflichtet sich, die in Anlage 1 beschriebenen Leistungen nach den anerkannten Regeln der Technik zu erbringen.\n\n§ 2 Vergütung\nDie Vergütung beträgt pauschal {money(rnd.randrange(8, 90) * 100000)} Euro zuzüglich der gesetzlichen Umsatzsteuer.\n\n§ 3 Laufzeit und Kündigung\nDer Vertrag beginnt am {said(d, 'de')} und kann von beiden Seiten mit einer Frist von drei Monaten zum Jahresende schriftlich gekündigt werden.\n\n§ 4 Gewährleistung\nEs gelten die gesetzlichen Bestimmungen. Die Verjährungsfrist für Mängelansprüche beträgt fünf Jahre.\n\n§ 5 Haftung\nDer Auftragnehmer haftet für Vorsatz und grobe Fahrlässigkeit unbeschränkt.\n\n§ 6 Schlussbestimmungen\nÄnderungen und Ergänzungen dieses Vertrages bedürfen der Schriftform. Gerichtsstand ist Oberquell.\n\nOberquell, den {said(d, 'de')}\n\n____________________          ____________________\nAuftraggeber                    Auftragnehmer")
    short = surname(other)
    write(p, d, [f"{what} {short}", f"Vertrag {short} unterschrieben", f"{what.split()[0]}_{d.year}"], ["Verträge", f"Kunden/{short}"], "contract", how=rnd.choice(["pdf", "docx", "scan", "scan"]), lang="en" if en else "de", party=other[0])


def minutes(i):
    customer, job, d = job_of()
    there = rnd.sample(PEOPLE, 3)
    p = Paper()
    heading = ["Besprechungsprotokoll", "Baubesprechung", "Aktennotiz Ortstermin", "Protokoll Jour fixe"][i % 4]
    p.at(60, 60, f"{heading} {job} {surname(customer)}", 13, True)
    p.text(90, f"Datum: {said(d, 'de')}, {rnd.randint(8, 16)}:00 Uhr\nTeilnehmer: {', '.join(there)}, Bauherr\n\nTOP 1 Stand der Arbeiten\nDie Unterkonstruktion ist gestellt, die Verankerung hält laut Prüfung. Der Anstrich im unteren Bereich muss nachgebessert werden.\n\nTOP 2 Termine\n{rnd.choice(['Die Verzinkung kommt eine Woche später.', 'Montagebeginn bleibt wie geplant.', 'Das Glas ist noch nicht bestellt.'])} {there[0].split()[0]} klärt das bis {said(d + timedelta(days=5), 'short')}\n\nTOP 3 Offene Punkte\n- Zufahrt für den Kran mit der Gemeinde abstimmen\n- Muster RAL 7016 vorlegen\n- Statik nachreichen ({there[1].split()[0]})\n\nNächster Termin: {said(d + timedelta(days=14), 'de')}")
    how = rnd.choice(["pdf", "docx", "docx", "txt"])
    names = [f"Protokoll {d:%d.%m.%y}", f"Baubesprechung {surname(customer)}", f"Notiz {job}", f"BB {d:%Y%m%d}"]
    folders = [f"Kunden/{surname(customer)}/{job}", f"Kunden/{surname(customer)}/{job}/Schriftverkehr"]
    if how == "txt":
        named = rnd.random() < 0.7
        text = "\r\n".join("  ".join(line) for line in p.words())
        keep(place(d, *folders), f"{rnd.choice(names)}.txt" if named else vague(d, "txt"), text.encode("cp1252" if i % 2 else "utf-8"), "minutes", reads="text", how="txt", named=named, day=d.isoformat(), lang="de", party=customer[0], job=job)
    else:
        write(p, d, names, folders, "minutes", how=how, lang="de", party=customer[0], job=job)


def data_sheet(i):
    d = day()
    p = Paper()
    if i % 2:
        batch = rnd.randrange(100000, 999999)
        p.at(60, 60, "Abnahmeprüfzeugnis 3.1 nach EN 10204", 14, True)
        y = p.text(90, f"Hersteller: Walzwerk Kaltenried\nWerkstoff: S355J2+N   Schmelze: {batch}\nErzeugnis: Breitflachstahl 200x15")
        y = p.rows(y + 20, [(60, False), (180, False), (300, False), (420, False)], [("ReH N/mm²", "Rm N/mm²", "A5 %", "KV J"), (rnd.randint(355, 410), rnd.randint(480, 560), rnd.randint(22, 31), rnd.randint(40, 120))])
        y = p.rows(y + 20, [(60 + 80 * n, False) for n in range(6)], [("C %", "Si %", "Mn %", "P %", "S %", "Al %"), tuple(f"0,{rnd.randint(1, 160):03}" for _ in range(6))])
        p.text(y + 20, "Die gelieferten Erzeugnisse entsprechen den Anforderungen der Bestellung. Der Abnahmebeauftragte")
        names, lang = [f"Zeugnis 3.1 Schmelze {batch}", f"APZ {batch}", f"Werkszeugnis {d:%y}-{i}"], "de"
    else:
        p.at(60, 60, "Technical Data Sheet", 15, True).at(60, 80, f"HB-{rnd.randrange(100, 999)} Epoxy zinc primer", 11)
        y = p.text(110, "Description\nTwo-component epoxy primer with zinc phosphate for steel structures in corrosive environments.")
        y = p.rows(y + 10, [(60, False), (300, False)], [("Solids by volume", f"{rnd.randint(48, 66)} %"), ("Density", "1.42 kg/l"), ("Dry film thickness", "60 - 80 µm"), ("Touch dry at 20 °C", "2 hours"), ("Theoretical coverage", "7.9 m²/l"), ("Flash point", "27 °C")])
        p.text(y + 20, "Surface preparation: blast clean to Sa 2½. Store in a cool, dry place. The information given is based on laboratory tests and does not constitute a guarantee.")
        names, lang = ["TDS Epoxy primer", "Datenblatt Grundierung", f"Datasheet {i}"], "en"
    write(p, d, names, ["Technik/Datenblätter", "Technik/Zeugnisse", "Einkauf/Harrowby"], "data_sheet", how=rnd.choices(["pdf", "scan"], [75, 25])[0], lang=lang)


def drawing(i):
    customer, job, d = job_of()
    p = Paper("Courier", 8)
    for _ in range(14):
        p.at(rnd.randint(80, 500), rnd.randint(80, 600), rnd.choice([rnd.randrange(20, 4200), f"Ø{rnd.randint(8, 60)}", f"R{rnd.randint(3, 40)}", "a4", "M12", "FL 40x5", "Pos. 3"]))
    p.rows(700, [(330, False), (420, False)], [("Benennung", job), ("Zeichn.-Nr.", f"Z-{d:%y}{i:03}"), ("Maßstab", rnd.choice(["1:10", "1:20", "1:5"])), ("Gez.", f"{rnd.choice(PEOPLE).split()[1]} {said(d, 'short')}"), ("Freigabe", "")], 12)
    folder = [f"Kunden/{surname(customer)}/{job}", f"Technik/Zeichnungen/{d.year}"]
    write(p, d, [f"Z-{d:%y}{i:03} {job}", f"{job} Ansicht", f"{job}_Schnitt_A-A"], folder, "drawing", how=rnd.choices(["pdf", "scan"], [80, 20])[0], lang="de", job=job)
    if i % 2:
        keep(rnd.choice(folder), f"Z-{d:%y}{i:03} {job}.{rnd.choice(['dwg', 'step', 'dxf'])}", b"AC1032\0" + rnd.randbytes(4000), "drawing", reads="none", how="cad", named=True, day=d.isoformat(), job=job)


def staff(i):
    who, d = rnd.choice(PEOPLE), day()
    p = Paper()
    if i % 3 == 0:
        first, last = rnd.choice(["Miriam", "Jonas", "Agnieszka", "Bilal"]), rnd.choice(["Feldhuber", "Krainz", "Nowicka", "Tauber"])
        p.at(60, 60, "Lebenslauf", 16, True)
        p.text(90, f"{first} {last}\ngeboren am {said(d - timedelta(days=9000), 'de')}\n\nBerufserfahrung\n2019 - heute  Metallbauer, Schlosserei Untermoos\n2016 - 2019  Ausbildung zum Metallbauer Fachrichtung Konstruktionstechnik\n\nSchulbildung\n2010 - 2016  Realschule Kaltenried\n\nKenntnisse\nWIG- und MAG-Schweißen, Führerschein Klasse BE, Polnisch fließend")
        write(p, d, [f"Bewerbung {last}", f"CV_{last}", f"Lebenslauf {first} {last}"], ["Personal/Bewerbungen"], "application", how=rnd.choice(["pdf", "docx", "scan"]), lang="de")
    else:
        gross = rnd.randrange(2900, 4600) * 100
        p.at(60, 60, f"Entgeltabrechnung {MONTHS[d.month - 1]} {d.year}", 13, True)
        p.rows(90, [(60, False), (220, False)], [("Personalnummer", rnd.randrange(100, 140)), ("Mitarbeiter", who), ("Steuerklasse", rnd.choice(["1", "3", "4"])), ("Krankenkasse", "BKK Voralpen")])
        p.rows(180, [(60, False), (535, True)], [("Gehalt", money(gross)), ("Gesamtbrutto", money(gross)), ("Lohnsteuer", money(round(gross * 0.14))), ("Sozialversicherung AN", money(round(gross * 0.205))), ("Auszahlungsbetrag", money(round(gross * 0.655)))])
        write(p, d, [f"Lohnabrechnung {who.split()[1]} {d:%m-%Y}", f"Abrechnung {d:%Y-%m}", f"{who.split()[1]} Gehalt {MONTHS[d.month - 1]}"], ["Personal/Lohn", f"Personal/{who.split()[1]}"], "payslip", how=rnd.choice(["pdf", "pdf", "scan"]), lang="de")


def letter(i):
    d = day()
    p = Paper()
    if i % 2:
        name, _ = rnd.choice(SUPPLIERS[:4])
        level = rnd.choice(["Zahlungserinnerung", "1. Mahnung", "2. Mahnung"])
        head(p, "de", name)
        p.at(60, 120, FIRM[0]).at(420, 120, said(d, "de")).at(60, 170, level, 13, True)
        p.text(200, f"Sehr geehrte Damen und Herren,\nsicher haben Sie es nur übersehen: Unsere Rechnung {rnd.randrange(10000, 99999)} vom {said(d - timedelta(days=40), 'de')} über {money(rnd.randrange(5000, 90000))} EUR ist noch offen. Bitte überweisen Sie den Betrag bis zum {said(d + timedelta(days=7), 'de')}.\nSollte sich Ihre Zahlung mit diesem Schreiben überschnitten haben, betrachten Sie es bitte als gegenstandslos.\n\nMit freundlichen Grüßen\n{name}")
        write(p, d, [f"Mahnung {name.split()[-2]}", f"{level} {d:%d.%m.%Y}"], [f"Buchhaltung/{d.year}", "Schriftverkehr"], "reminder", lang="de", party=name)
    else:
        p.at(60, 60, rnd.choice(["Landratsamt Voralpen", "Finanzamt Oberquell", "Berufsgenossenschaft Metall Süd"]), 13, True).at(420, 120, said(d, "de"))
        p.text(170, f"Ihr Zeichen: TM/{d:%y}   Unser Zeichen: {rnd.randrange(100, 999)}-{rnd.randrange(10, 99)}\n\n{rnd.choice(['Bescheid über die Festsetzung von Vorauszahlungen', 'Baugenehmigung für die Errichtung einer Lagerhalle', 'Ankündigung einer Betriebsprüfung'])}\n\nSehr geehrte Damen und Herren,\nin der oben genannten Angelegenheit teilen wir Ihnen mit, dass die eingereichten Unterlagen vollständig sind. Rechtsbehelfsbelehrung: Gegen diesen Bescheid kann innerhalb eines Monats nach Bekanntgabe Widerspruch eingelegt werden.\n\nIm Auftrag\nWesthauser")
        write(p, d, [f"Schreiben Amt {d:%Y}", f"Bescheid {d:%d.%m.%Y}"], ["Schriftverkehr", "Behörden"], "authority_letter", how=rnd.choice(["pdf", "scan", "scan"]), lang="de")


def sheets(i):
    d = day()
    if i % 3:
        who = rnd.choice(PEOPLE)
        rows = [["Stundenzettel", who, f"KW {d.isocalendar().week}/{d.year}"], [], ["Datum", "Baustelle", "Von", "Bis", "Pause", "Stunden"]]
        for n in range(5):
            rows.append([d + timedelta(days=n), rnd.choice(JOBS), "07:00", "16:00", 0.75, 8.25])
        named = rnd.random() < 0.8
        keep(place(d, "Personal/Stundenzettel", f"Personal/{who.split()[1]}"), f"Stunden {who.split()[1]} KW{d.isocalendar().week}.xlsx" if named else f"Mappe{rnd.randint(1, 20)}.xlsx", sheet("Tabelle1", rows), "timesheet", reads="text", how="xlsx", named=named, day=d.isoformat(), lang="de")
    else:
        name, lang = rnd.choice(SUPPLIERS)
        head_row = ["Art.-Nr.", "Bezeichnung", "Einheit", "Listenpreis", "Rabatt"] if lang == "de" else ["SKU", "Description", "Unit", "List price", "Discount"]
        rows = [head_row, *[[f"{rnd.randrange(10000, 99999)}", a, c, round(e * rnd.uniform(0.9, 1.2), 2), f"{rnd.choice([5, 10, 15])}%"] for a, c, e in (GOODS if lang == "de" else GOODS_EN)]]
        named = rnd.random() < 0.8
        if i % 2:
            keep(place(d, "Einkauf", "Einkauf/Preislisten"), f"Preisliste {name.split()[0]} {d.year}.csv" if named else "export.csv", "\r\n".join(";".join(str(c) for c in row) for row in rows).encode("cp1252"), "price_list", reads="text", how="csv", named=named, day=d.isoformat(), lang=lang, party=name)
        else:
            keep(place(d, "Einkauf", "Einkauf/Preislisten"), f"Preise {name.split()[0]} {d.year}.xlsx" if named else f"Mappe{rnd.randint(1, 20)}.xlsx", sheet("Preise", rows), "price_list", reads="text", how="xlsx", named=named, day=d.isoformat(), lang=lang, party=name)


def photo(i):
    customer, job, d = job_of()
    picture = Image.effect_noise((480, 360), 60).resize((960, 720)).convert("RGB")
    draw = ImageDraw.Draw(picture)
    for _ in range(9):
        x, y = rnd.randrange(960), rnd.randrange(720)
        draw.rectangle([x, y, x + rnd.randrange(30, 500), y + rnd.randrange(10, 200)], fill=tuple(rnd.randrange(40, 220) for _ in range(3)))
    out = io.BytesIO()
    picture.save(out, "JPEG", quality=60)
    keep(place(d, f"Kunden/{surname(customer)}/{job}/Fotos", f"Kunden/{surname(customer)}/{job}"), rnd.choice([f"IMG_{rnd.randrange(1000, 9999)}.jpg", f"{d:%Y%m%d}_{rnd.randrange(100000, 235959)}.jpg", f"WhatsApp Image {d.isoformat()}.jpeg", f"DSC0{rnd.randrange(1000, 9999)}.JPG"]), out.getvalue(), "photo", reads="none", how="photo", named=False, day=d.isoformat(), job=job)


def not_documents():
    folders = sorted({a["path"].rsplit("/", 1)[0] for a in ANSWERS})
    for folder in rnd.sample(folders, 14):
        keep(folder, "Thumbs.db", b"\xd0\xcf\x11\xe0" + rnd.randbytes(900), "not_a_document", reads="none", how="system")
    for name, data in [(".DS_Store", b"\0\0\0\1Bud1" + bytes(200)), ("desktop.ini", b"[.ShellClassInfo]\r\nIconResource=C:\\WINDOWS\\System32\\SHELL32.dll,4\r\n"), ("~$gebot Carport.docx", b"\x06Jana" + bytes(150)), ("~WRL0003.tmp", rnd.randbytes(700)), ("Neues Textdokument.txt", b""), ("leer.pdf", b""), ("Setup_Scanner.exe", b"MZ" + rnd.randbytes(3000)), ("Backup 2023.zip", b"PK\x05\x06" + bytes(18)), (".~lock.Preise 2024.xlsx#", b",jana,PC-BUERO,;")]:
        keep(rnd.choice(folders), name, data, "not_a_document", reads="none", how="system")
    # Documents nothing opens: a PDF with a password, one cut off halfway, and Word from before 2007.
    p = Paper()
    p.at(60, 60, "Gesellschaftervertrag", 14, True)
    keep("Verträge", "Gesellschaftervertrag geschützt.pdf", p.pdf(True), "contract", reads="none", how="locked", named=True)
    keep("_Ablage unsortiert", "Rechnung Grubmaier kaputt.pdf", p.pdf()[:400], "supplier_invoice", reads="none", how="broken", named=True, party=SUPPLIERS[0][0])
    for n in (1, 2, 3):
        keep("Desktop Jana ALT", f"Angebot alt {n}.doc", b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1" + rnd.randbytes(5000), "quote", reads="none", how="old_word", named=True)


def copies():
    """What a file server gathers: the same file twice, under another name or elsewhere, and scans of what's there as a PDF."""
    whole = [a for a in ANSWERS if a["reads"] != "none" and a["kind"] != "photo"]
    for a in rnd.sample(whole, 34):
        folder, name = a["path"].rsplit("/", 1)
        stem, end = name.rsplit(".", 1)
        name = rnd.choice([f"Kopie von {name}", f"{stem} - Kopie.{end}", f"{stem} (1).{end}", f"{stem}_alt.{end}", name])
        folder = folder if name != a["path"].rsplit("/", 1)[1] and rnd.random() < 0.5 else rnd.choice(["Sicherung 2024/" + folder, "Desktop Jana ALT", "temp", "Für Steuerberater"])
        keep(folder, name, (FILES / a["path"]).read_bytes(), **{k: v for k, v in a.items() if k not in ("path", "version_of")}, same_as=a["path"])
    printed = [a for a in whole if a["how"] == "pdf" and a["kind"] in ("own_invoice", "quote", "order_confirmation", "supplier_invoice", "contract")]
    for a in rnd.sample(printed, 14):
        d = date.fromisoformat(a["day"])
        keep(rnd.choice(["_Ablage unsortiert", "Für Steuerberater", "Desktop Jana ALT"]), vague(d, "pdf"), scan((FILES / a["path"]).read_bytes(), stamp="UNTERSCHRIEBEN"), **{k: v for k, v in a.items() if k not in ("path", "version_of", "reads", "how", "named")}, reads="scan", how="scan", named=False, scan_of=a["path"])


def main(out):
    global FILES
    FILES = Path(out) / "files"
    if FILES.exists():
        if not (Path(out) / "answers.json").exists():
            sys.exit(f"{FILES} is there already and isn't one this made. Give another folder.")
        shutil.rmtree(FILES)
    for make, many in [(supplier_invoice, 72), (delivery_note, 40), (contract, 15), (minutes, 26), (data_sheet, 18), (drawing, 16), (staff, 20), (letter, 16), (sheets, 24), (photo, 40)]:
        for i in range(many):
            make(i)
    for kind, many in [("own_invoice", 40), ("quote", 36), ("order_confirmation", 24)]:
        for i in range(1, many + 1):
            money_paper(kind, i)
    copies()
    not_documents()
    (Path(out) / "answers.json").write_text(json.dumps(ANSWERS, ensure_ascii=False, indent=1), encoding="utf-8")
    kinds: dict[str, int] = {}
    for a in ANSWERS:
        kinds[a["kind"]] = kinds.get(a["kind"], 0) + 1
    print(len(ANSWERS), "files", dict(sorted(kinds.items(), key=lambda k: -k[1])))
    print({how: sum(a["reads"] == how for a in ANSWERS) for how in ("text", "scan", "none")}, "copies", sum("same_as" in a for a in ANSWERS), "scans of a PDF", sum("scan_of" in a for a in ANSWERS), "versions", sum("version_of" in a for a in ANSWERS))


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("Usage: py -3 scripts/messy_nas.py OUT")
    main(sys.argv[1])
