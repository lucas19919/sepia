// German for the first-run setup: its questions, Building and the welcome, Home's card for what was left for
// later, an invite's page, and the guide.

const setup: Record<string, string> = {
  // The frame and its steps.
  "Your account": "Ihr Konto",
  "Your firm": "Ihre Firma",
  "AI models": "KI-Modelle",
  "Your data": "Ihre Daten",
  "Setting up Sepia": "Sepia einrichten",
  Continue: "Weiter",
  "Open Sepia": "Sepia öffnen",

  // The first admin.
  "Setup code": "Einrichtungscode",
  "Printed in Sepia's log when it started.": "Steht im Log von Sepia, seit es gestartet ist.",

  // The firm.

  // Its AI.
  Providers: "Anbieter",
  "A key can't be sealed here yet: set SEPIA_SECRETS_KEY where Sepia runs to 64 hex digits, such as from openssl rand -hex 32, and restart Sepia.":
    "Ein Schlüssel kann hier noch nicht versiegelt werden: Setzen Sie SEPIA_SECRETS_KEY dort, wo Sepia läuft, auf 64 Hex-Ziffern, etwa aus openssl rand -hex 32, und starten Sie Sepia neu.",
  Everything: "Alles",

  // Where the data lives, and signing in to a system.
  "Search {n} systems": "{n} Systeme durchsuchen",
  "No system called that. Add it later in Build.": "Kein System mit diesem Namen. Fügen Sie es später unter Aufbau hinzu.",
  "Drop spreadsheets or PDFs here.": "Tabellen oder PDFs hier ablegen.",
  "Read at the end": "Wird am Ende gelesen",
  "{pdfs} to review": "{pdfs} zu prüfen",
  "Add more": "Weitere hinzufügen",
  "Only spreadsheets and PDFs can be dropped here.": "Hier lassen sich nur Tabellen und PDFs ablegen.",
  "{name} is larger than 25 MB, the most Sepia takes. Split it into smaller files.": "{name} ist größer als 25 MB, das Höchste, was Sepia annimmt. Teilen Sie die Datei in kleinere auf.",
  Uploads: "Uploads",
  "All uploads": "Alle Uploads",
  "Finish signing in in the other tab.": "Schließen Sie die Anmeldung im anderen Tab ab.",
  "Your browser blocked the new tab. Allow it for this page, then try again.": "Ihr Browser hat den neuen Tab blockiert. Erlauben Sie ihn für diese Seite und versuchen Sie es noch einmal.",
  "Signed in. You can close this tab.": "Angemeldet. Sie können diesen Tab schließen.",
  "Publishing…": "Wird veröffentlicht…",

  // Apps.
  "Your domain": "Ihre Domain",

  // Reading what was given.
  "{app} waits in Build": "{app} wartet unter Aufbau",
  "Choose another": "Andere wählen",
  "{file}: {n} rows weren't made": "{file}: {n} Zeilen wurden nicht angelegt",
  "{file} needs a look": "{file} braucht einen Blick",
  "Reading {names}": "{names} wird gelesen",
  "Drafting your model stopped. See why in Build.": "Der Entwurf Ihres Modells wurde angehalten. Warum, steht unter Aufbau.",
  "Your model": "Ihr Modell",
  systems: "Systeme",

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
  // Names, and the words of each step.
  "What's your name?": "Wie heißen Sie?",
  "Drop to add": "Zum Hinzufügen loslassen",
  "Join {workspace}": "{workspace} beitreten",
  "You sign in as {name}.": "Sie melden sich als {name} an.",
  "Reading your website": "Ihre Website wird gelesen",
  "Your firm's name": "Name Ihrer Firma",
  "Your website": "Ihre Website",
  "Use a website": "Website angeben",
  "Step {n} of {all}": "Schritt {n} von {all}",
  "The first one, which manages Sepia.": "Das erste, es verwaltet Sepia.",
  "Your first name is what you sign in with.": "Sie melden sich mit Ihrem Vornamen an.",
  "So Sepia knows what you do.": "Damit Sepia weiß, was Sie machen.",
  "Own server": "Eigener Server",
  "It reads your files and answers your questions.": "Sie liest Ihre Dateien und beantwortet Ihre Fragen.",
  "Connected: {names}": "Verbunden: {names}",
  "Usually {address}.": "Meist {address}.",
  "{provider} key": "{provider}-Schlüssel",
  "If it needs one.": "Falls er nötig ist.",
  "Drop files, or connect a system.": "Dateien ablegen oder ein System verbinden.",
  "Sepia only reads what this login may see.": "Sepia liest nur, was dieser Zugang sehen darf.",
  "Your business": "Ihr Geschäft",
  "Each gets a link that works once.": "Jeder bekommt einen Link, der einmal gilt.",
  "No website": "Keine Website",
  "tables": "Tabellen",
  "Remove files": "Dateien entfernen",
  "Drop your files": "Dateien hier ablegen",
  "Spreadsheets, PDFs and scans": "Tabellen, PDFs und Scans",
  "Your team": "Ihr Team",
  "It has no model that can answer. Try another provider.": "Hier gibt es kein Modell, das antworten kann. Versuchen Sie einen anderen Anbieter.",
  "Use another": "Andere verwenden",
  "Trying it": "Wird getestet",
  "Get a key": "Schlüssel holen",
  "Working out what it holds": "Inhalt wird eingeordnet",
  "Reading your data": "Ihre Daten werden gelesen",
  "Your files are in": "Ihre Dateien sind da",
  "Some of it needs a look": "Einiges braucht einen Blick",
  "Change something": "Etwas ändern",
  "May see": "Darf sehen",
  "What you do": "Was Sie machen",
  "In a sentence or two, for your AI to know": "In ein, zwei Sätzen, damit Ihre KI es weiß",
  "Your AI": "Ihre KI",
};

export default setup;
