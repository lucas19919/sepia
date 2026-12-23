// German for inline child grids: a record's parts as a grid on its dossier and in the dialog that makes it.

const parts: Record<string, string> = {
  // The grid.
  "Add a row": "Zeile hinzufügen",
  Subtotal: "Zwischensumme",
  "Not saved": "Nicht gespeichert",
  "Remove row": "Zeile entfernen",
  "Includes rows not saved yet": "Mit Zeilen, die noch nicht gespeichert sind",
  "Showing the first 500 rows.": "Die ersten 500 Zeilen.",
  "Tab next · Enter save row · Esc undo row": "Tab weiter · Enter Zeile speichern · Esc Zeile zurücksetzen",
  "Tab next · Enter new row": "Tab weiter · Enter neue Zeile",
  "Finalized as {number} on {date}. Its {rows} are frozen.": "Am {date} als {number} abgeschlossen. Die {rows} sind eingefroren.",
  "Finalized on {date}. Its {rows} are frozen.": "Am {date} abgeschlossen. Die {rows} sind eingefroren.",
  "None yet.": "Noch keine.",
  // Saving a row, each by its own action.
  "Saved in its grid.": "In der Tabelle gespeichert.",
  "Saved.": "Gespeichert.",
  "Added.": "Hinzugefügt.",
  "Removed. It stays on the history.": "Entfernt. Im Verlauf bleibt sie erhalten.",
  // The dialog that makes a record with its rows.
  "Making it…": "Wird angelegt …",
  "Saving {n} rows…": "{n} Zeilen werden gespeichert …",
  "Made with {saved} of {n} rows. Fix row {row}, then add the rest.": "Mit {saved} von {n} Zeilen angelegt. Zeile {row} korrigieren, dann den Rest hinzufügen.",
  "Add the rest": "Rest hinzufügen",
  "Made, without its rows.": "Angelegt, ohne seine Zeilen.",
  "Waiting for approval. Add its rows once it's made.": "Wartet auf Freigabe. Die Zeilen kommen hinzu, sobald es angelegt ist.",
};

export default parts;
