// German for the first-run setup: its questions, Building and the welcome, Home's card for what was left for
// later, an invite's page, and the guide.

const setup: Record<string, string> = {
  // The frame and its steps.
  "Your account": "Ihr Konto",
  "Your firm": "Ihre Firma",
  "AI models": "KI-Modelle",
  "Your data": "Ihre Daten",
  "Apps and systems": "Apps und Systeme",
  "Setting up Sepia": "Sepia einrichten",
  Later: "Später",
  Continue: "Weiter",
  "Open Sepia": "Sepia öffnen",

  // Step 1: the first admin.
  "Setup code": "Einrichtungscode",
  "Printed in Sepia's log when it started.": "Steht im Log von Sepia, seit es gestartet ist.",

  // Step 2: the firm.
  "What's your firm called?": "Wie heißt Ihre Firma?",
  "your firm": "Ihrer Firma",

  // Step 3: models.
  "Connect AI models": "KI-Modelle verbinden",
  "Pick your models": "Modelle auswählen",
  "Your AI models": "Ihre KI-Modelle",
  "Models added": "Hinzugefügte Modelle",
  Providers: "Anbieter",
  "Zen and Go": "Zen und Go",
  "On this server": "Auf diesem Server",
  "Any other": "Andere",
  "OpenAI-compatible": "OpenAI-kompatibel",
  Plan: "Tarif",
  "Sealed, and never shown again.": "Versiegelt und nie wieder angezeigt.",
  "A key can't be sealed here yet: set SEPIA_SECRETS_KEY where Sepia runs to 64 hex digits, such as from openssl rand -hex 32, and restart Sepia.":
    "Ein Schlüssel kann hier noch nicht versiegelt werden: Setzen Sie SEPIA_SECRETS_KEY dort, wo Sepia läuft, auf 64 Hex-Ziffern, etwa aus openssl rand -hex 32, und starten Sie Sepia neu.",
  "Check key": "Schlüssel prüfen",
  "Answers and agents": "Antworten und Agenten",
  "Drafting your model": "Ihr Modell entwerfen",
  "{model} · recommended": "{model} · empfohlen",
  "None from {provider}": "Keines von {provider}",
  "Trying it…": "Wird getestet …",
  Works: "Funktioniert",
  "Not added": "Nicht hinzugefügt",
  "Pick another model, or": "Wählen Sie ein anderes Modell oder",
  "try again": "versuchen Sie es erneut",
  "May read": "Darf lesen",
  "What they may read": "Was sie lesen dürfen",
  Everything: "Alles",
  "Add another": "Weiteres hinzufügen",

  // Where the data lives, and signing in to each.
  "Where does {firm}'s data live?": "Wo liegen die Daten von {firm}?",
  "Search {n} systems": "{n} Systeme durchsuchen",
  "All {n}": "Alle {n}",
  "No system called that. Add it later in Build.": "Kein System mit diesem Namen. Fügen Sie es später unter Aufbau hinzu.",
  "Drop spreadsheets or PDFs": "Tabellen oder PDFs ablegen",
  "Drop spreadsheets or PDFs here.": "Tabellen oder PDFs hier ablegen.",
  "Read at the end": "Wird am Ende gelesen",
  "{pdfs} to review": "{pdfs} zu prüfen",
  "Add more": "Weitere hinzufügen",
  "Remove all": "Alle entfernen",
  "Only spreadsheets and PDFs can be dropped here.": "Hier lassen sich nur Tabellen und PDFs ablegen.",
  "{name} is larger than 25 MB, the most Sepia takes. Split it into smaller files.": "{name} ist größer als 25 MB, das Höchste, was Sepia annimmt. Teilen Sie die Datei in kleinere auf.",
  Uploads: "Uploads",
  "All uploads": "Alle Uploads",
  "Sign in to each": "Bei jedem anmelden",
  "Finish signing in in the other tab.": "Schließen Sie die Anmeldung im anderen Tab ab.",
  "Your browser blocked the new tab. Allow it for this page, then try again.": "Ihr Browser hat den neuen Tab blockiert. Erlauben Sie ihn für diese Seite und versuchen Sie es noch einmal.",
  "Signed in. You can close this tab.": "Angemeldet. Sie können diesen Tab schließen.",
  "Publishing…": "Wird veröffentlicht…",
  "To sign in to": "Anzumelden bei",
  "Signed in: {n} tables.": "Angemeldet: {n} Tabellen.",
  "Signed in: 1 table.": "Angemeldet: 1 Tabelle.",
  "Signed in. {app} reads it once it's installed.": "Angemeldet. {app} liest es, sobald es installiert ist.",
  "Skip this one": "Dieses überspringen",
  "+ Another database here": "+ Weitere Datenbank hier",

  // Step 5: apps and systems.
  "Needs {what}": "Braucht {what}",
  "Systems Sepia sets up for you": "Systeme, die Sepia für Sie einrichtet",
  "Not on this server": "Nicht auf diesem Server",
  "Your domain": "Ihre Domain",
  "Mail is sent and received at it, such as firm.example.": "Mail wird darüber gesendet und empfangen, etwa firma.example.",

  // Building, and the welcome.
  "Building {name}": "{name} wird aufgebaut",
  "Installing {app}": "{app} wird installiert",
  "{app} waits in Build": "{app} wartet unter Aufbau",
  "Setting up Backups": "Backups wird eingerichtet",
  "Set Backups' recovery key": "Wiederherstellungsschlüssel für Backups festlegen",
  "Backups waits in Build": "Backups wartet unter Aufbau",
  "Setting up Mail & Calendar": "Mail & Kalender wird eingerichtet",
  "Set the DNS records for {domain}": "DNS-Einträge für {domain} setzen",
  "Setting up Cloud storage": "Cloud-Speicher wird eingerichtet",
  "Cloud storage:": "Cloud-Speicher:",
  "Choose another": "Andere wählen",
  "Importing {file}": "{file} wird importiert",
  "{file}: {n} rows weren't made": "{file}: {n} Zeilen wurden nicht angelegt",
  "{file} needs a look": "{file} braucht einen Blick",
  "Reading {names}": "{names} wird gelesen",
  "Drafting your model stopped. See why in Build.": "Der Entwurf Ihres Modells wurde angehalten. Warum, steht unter Aufbau.",
  "Your model": "Ihr Modell",
  Finishing: "Wird abgeschlossen",
  "Don't wait": "Nicht warten",
  types: "Typen",
  records: "Datensätze",
  systems: "Systeme",
  "Review your model": "Ihr Modell prüfen",
  "Your question": "Ihre Frage",

  // Home's card, for what was left for later.
  "Finish setting up": "Einrichtung abschließen",

  // An invite's page.
  "The two passwords aren't the same.": "Die beiden Passwörter sind nicht gleich.",
  "Welcome to Sepia": "Willkommen bei Sepia",
  "Welcome to {workspace}": "Willkommen bei {workspace}",
  "The same again": "Noch einmal",
  "Set password and sign in": "Passwort setzen und anmelden",

  // The guide.
  Guide: "Anleitung",
  "Where your data comes in and your model is kept. Connect a system or drop a spreadsheet, and Sepia drafts the types it holds. Every change to the model waits there until someone reviews it, and nothing goes live before.":
    "Hier kommen Ihre Daten herein, und hier liegt Ihr Modell. Verbinden Sie ein System oder legen Sie eine Tabelle ab, und Sepia entwirft die Typen darin. Jede Änderung am Modell wartet dort, bis jemand sie prüft, und vorher geht nichts live.",
  "Ask anything about your data, from any page, with Ask at the top or Ctrl J. Answers say which records they came from, and only use what you may see.":
    "Fragen Sie auf jeder Seite alles zu Ihren Daten, mit Fragen oben oder Strg J. Antworten nennen die Datensätze, aus denen sie stammen, und nutzen nur, was Sie sehen dürfen.",
  "Ready-made ways of working, such as billing or a CRM, installed from Build's Apps. Each one brings its types, its screens and the actions people take in it.":
    "Fertige Arbeitsweisen, etwa Rechnungen oder ein CRM, installiert unter Aufbau → Apps. Jede bringt ihre Typen, ihre Ansichten und die Aktionen mit, die Menschen darin ausführen.",
  "Everything waiting for a person: an approval, a data problem with its fix drafted, a signal a rule raised. Decide it there, and it's on the record.":
    "Alles, was auf einen Menschen wartet: eine Freigabe, ein Datenproblem mit entworfener Lösung, ein Signal einer Regel. Dort entscheiden Sie, und es wird festgehalten.",
  // People's names, and setup's new words.
  "What's your name?": "Wie heißen Sie?",
  "Nice to meet you, {name}": "Hallo {name}",
  "Drop to add": "Zum Hinzufügen loslassen",
  "Welcome, {name}": "Willkommen, {name}",
  "Join {workspace}": "{workspace} beitreten",
  "You sign in as {name}.": "Sie melden sich als {name} an.",
  "{names} installed": "{names} installiert",
  "Continue to Sepia": "Weiter zu Sepia",
};

export default setup;
