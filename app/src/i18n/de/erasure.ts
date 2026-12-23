// German for erasing a person under the GDPR, keeping what GoBD retains: the dossier's Erase, its preview, the
// decision in Decisions and the certificate.

const erasure: Record<string, string> = {
  // The dossier.
  "Erase personal data": "Personenbezogene Daten löschen",
  Erased: "Gelöscht",
  "Personal data erased on {date}.": "Personenbezogene Daten gelöscht am {date}.",
  "{records} kept by law until {date}.": "{records} gesetzlich aufbewahrt bis {date}.",
  "Erasure asked by {name} on {date}, waiting for another manager.": "Löschung angefragt von {name} am {date}, wartet auf eine weitere Führungskraft.",
  // The preview.
  "Erase {name}'s personal data": "Personenbezogene Daten von {name} löschen",
  "Asked by the person on": "Von der Person angefragt am",
  "How they asked": "Wie angefragt",
  "By email": "Per E-Mail",
  "By letter": "Per Brief",
  "In person": "Persönlich",
  "Through the public form": "Über das öffentliche Formular",
  "Ask for approval": "Freigabe anfragen",
  "In Decisions. Another manager approves it.": "In Entscheidungen. Eine weitere Führungskraft gibt sie frei.",
  "Blanked: the record stays, its personal fields don't, in every version": "Geleert: Der Datensatz bleibt, seine personenbezogenen Felder nicht, in jeder Version",
  "and {n} more": "und {n} weitere",
  version: "Version",
  versions: "Versionen",
  Deleted: "Gelöscht",
  Attachments: "Anhänge",
  file: "Datei",
  files: "Dateien",
  "Search entries": "Sucheinträge",
  "{n}, for the records above": "{n}, für die Datensätze oben",
  "indexed again blank": "leer neu indexiert",
  "{n} of these files were filed in the connected file store. Delete them there too.": "{n} dieser Dateien wurden im verbundenen Dateispeicher abgelegt. Löschen Sie sie dort ebenfalls.",
  "Kept by law: frozen under GoBD, 8 years under § 147 AO": "Gesetzlich aufbewahrt: nach GoBD festgeschrieben, 8 Jahre nach § 147 AO",
  "finalized {date}": "festgeschrieben {date}",
  "until {date}": "bis {date}",
  "Kept with their documents and the name and address they were issued to. Their payments stay too.":
    "Aufbewahrt mit ihren Dokumenten sowie Name und Anschrift, auf die sie ausgestellt wurden. Ihre Zahlungen bleiben ebenfalls.",
  "In other systems: Sepia reads these again from their source, so erase them there":
    "In anderen Systemen: Sepia liest diese erneut aus ihrer Quelle, löschen Sie sie also dort",
  "An erasure certificate is written to the audit log without personal values.":
    "Eine Löschbescheinigung wird ohne personenbezogene Werte im Audit-Log gespeichert.",
  // The decision.
  Erasure: "Löschung",
  "Erase what was kept by law": "Gesetzlich Aufbewahrtes löschen",
  "Retention ended {date}": "Aufbewahrung endete am {date}",
  "Asked by {name} · {date} · due by {due}": "Angefragt von {name} · {date} · fällig bis {due}",
  "The law no longer keeps these, so their documents and what they were issued to can go now.":
    "Das Gesetz verlangt keine Aufbewahrung mehr, ihre Dokumente und Empfängerangaben können jetzt gelöscht werden.",
  "They asked {how} on {date}. The law gives a month to answer.": "Die Anfrage kam {how} am {date}. Das Gesetz gibt einen Monat für die Antwort.",
  "Optional. Whoever asked reads it.": "Optional. Wer angefragt hat, liest sie.",
  "You asked for this, so another manager approves it.": "Sie haben dies angefragt, daher gibt eine weitere Führungskraft frei.",
  "Approve and erase": "Freigeben und löschen",
  "Erase now": "Jetzt löschen",
  "Declined. Nothing was erased.": "Abgelehnt. Nichts wurde gelöscht.",
  "Erased what was kept by law.": "Gesetzlich Aufbewahrtes gelöscht.",
  "Erased in one transaction.": "In einer Transaktion gelöscht.",
  "retention ended": "Aufbewahrung beendet",
  // The certificate.
  "Erasure certificate": "Löschbescheinigung",
  Blanked: "Geleert",
  attachment: "Anhang",
  attachments: "Anhänge",
  "search entry": "Sucheintrag",
  "search entries": "Sucheinträge",
  "Kept by law": "Gesetzlich aufbewahrt",
  "Erased too, once their retention ended, {date}": "Nach Ende der Aufbewahrung ebenfalls gelöscht, {date}",
  "{records}, until {date}": "{records}, bis {date}",
  "frozen record": "festgeschriebener Datensatz",
  "frozen records": "festgeschriebene Datensätze",
  "Audit entry": "Audit-Eintrag",
};

export default erasure;
