// Documents dropped to become records: those that couldn't be read, and in Decisions, a file's values with its page.

const pdfs: Record<string, string> = {
  "Dropped files": "Abgelegte Dateien",
  "Doesn't fit a type": "Passt zu keinem Typ",
  "Draft a type from it": "Typ daraus entwerfen",
  "Create {type}": "{type} anlegen",
  "Read as {type}. {level}, like the file.": "Gelesen als {type}. {level}, wie die Datei.",
  "Check this": "Bitte prüfen",
  Needed: "Fehlt noch",
  "Not on the file": "Nicht in der Datei",
  "Not matched": "Nicht zugeordnet",
  "Changed by you.": "Von Ihnen geändert.",
  "Read word for word.": "Wort für Wort gelesen.",
  "Worked out from “{words}”.": "Abgeleitet aus „{words}“.",
  "Matched to a {type} you have.": "Einem vorhandenen Datensatz zugeordnet: {type}.",
  "“{words}” isn't the name of just one {type}. Choose it here.": "„{words}“ passt nicht zu genau einem Datensatz ({type}). Wählen Sie ihn hier.",
  "The page doesn't label it.": "Auf der Seite nicht beschriftet.",
  "{n}% sure.": "{n} % sicher.",
  "Make {type}": "{type} anlegen",
  "{type} made": "{type} angelegt",
  "Not read": "Nicht gelesen",
  "Sepia found no text in this file.": "Sepia hat in dieser Datei keinen Text gefunden.",
  "That's more than {n} files. Connect the folder as a source in Build, Data, or drop part of it.":
    "Das sind mehr als {n} Dateien. Verbinden Sie den Ordner als Quelle unter Aufbauen, Daten, oder legen Sie nur einen Teil ab.",
  "The model that reads documents may not see {compartments}, so nothing was sent to it.":
    "Das Modell, das Dokumente liest, darf {compartments} nicht sehen, deshalb wurde nichts dorthin gesendet.",
  "The model that reads documents can see up to {level}, so nothing was sent to it.":
    "Das Modell, das Dokumente liest, kann bis {level} sehen, deshalb wurde nichts dorthin gesendet.",
  "No model is set to read documents.": "Kein Modell ist für Dokumente eingestellt.",
  "The model didn't answer. Nothing was changed.": "Das Modell hat nicht geantwortet. Nichts wurde geändert.",
  "Choose a model": "Modell wählen",
  "Records from documents": "Datensätze aus Dokumenten",
  "From a document": "Aus einem Dokument",
  "Accept {n}": "{n} annehmen",
  "{n} accepted": "{n} angenommen",
  "{n} couldn't be accepted.": "{n} konnten nicht angenommen werden.",
  "record from a document": "Datensatz aus einem Dokument",
  "records from documents": "Datensätze aus Dokumenten",
};

export default pdfs;
