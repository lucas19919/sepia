"""Writes the files the import tests read: a firm's clients as an XLSX, written by openpyxl as a
spreadsheet saves one, and its contacts as a CSV split by semicolons in Windows-1252, as German Excel saves one. They're
kept in the repo, so the tests need neither openpyxl nor this script; run it again only to change them:

    python tests/fixtures/import/make.py

Nothing in them is about any business but the made-up firms they name.
"""

from pathlib import Path

import openpyxl

HERE = Path(__file__).parent

book = openpyxl.Workbook()
sheet = book.active
sheet.title = "Kunden"
sheet.append(["Firma", "E-Mail", "Straße", "PLZ", "Ort", "Land", "USt-IdNr."])
sheet.append(["Kessler Bau GmbH", "info@kessler-bau.example", "Hauptstraße 1", 80331, "München", "DE", "DE111111111"])
sheet.append(["Nordlicht Design", "hallo@nordlicht.example", "Hafenweg 3", 20457, "Hamburg", "DE", None])
# The same firm again, further down, as a list kept by hand often has it.
sheet.append(["kessler bau gmbh ", "info@kessler-bau.example", None, None, None, None, None])
# A firm the workspace already keeps.
sheet.append(["Acme", "ap@acme.example", None, None, None, None, None])
# A row with no name, which every client needs.
sheet.append([None, None, None, None, "Leipzig", "DE", None])
# A firm the workspace keeps above some readers.
sheet.append(["State Office", "desk@state.example", None, None, None, None, None])
notes = book.create_sheet("Notizen")
notes.append(["Stand"])
notes.append(["Aus dem alten System"])
book.save(HERE / "clients.xlsx")

rows = [
    "Name;Kunde;Rolle;E-Mail",
    "Jürgen Weiß;Kessler Bau GmbH;Geschäftsführer;jw@kessler-bau.example",
    "Anna Berg;Nordlicht Design;Marketing;anna@nordlicht.example",
    "Mia Lang;State Office;Referentin;mia@state.example",
    "Tom Roth;Unbekannt GmbH;Einkauf;tom@unbekannt.example",
]
(HERE / "contacts.csv").write_bytes(("\r\n".join(rows) + "\r\n").encode("cp1252"))
