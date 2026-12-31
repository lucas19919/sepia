//! What a file's words mean, in the languages the lists know: its name, its columns' headings and the values under
//! them.

use super::*;
use crate::values::squashed;
use crate::lexicon::{self, Part};
use std::collections::{BTreeMap, BTreeSet};

// Words that mean the same as each other, in English and German: the English word Sepia names it by, its other English
// words, and its German ones, each as `squashed` writes it. They're the words any firm's export uses.

type Words = (&'static str, &'static [&'static str], &'static [&'static str]);

/// What a column holds.
pub const FIELD_WORDS: &[Words] = &[
    ("name", &["name", "fullname", "contactname", "contactperson", "person"], &["vollername", "kontaktname", "ansprechpartner", "ansprechperson", "kontaktperson"]),
    ("first_name", &["firstname", "givenname", "forename"], &["vorname"]),
    ("last_name", &["lastname", "surname", "familyname"], &["nachname", "familienname", "zuname"]),
    ("company", &["company", "companyname", "organisation", "organization", "org", "business", "businessname", "firm", "employer", "accountname"], &["firma", "firmenname", "unternehmen", "unternehmensname", "betrieb", "arbeitgeber"]),
    ("email", &["email", "emailaddress", "mail", "mailaddress"], &["emailadresse", "mailadresse"]),
    ("phone", &["phone", "phonenumber", "telephone", "tel", "mobile", "mobilephone", "cell", "cellphone"], &["telefon", "telefonnummer", "rufnummer", "mobil", "mobilnummer", "handy", "handynummer", "fon"]),
    ("fax", &["fax"], &["telefax"]),
    ("website", &["website", "web", "homepage", "url", "site", "webaddress"], &["webseite", "internetseite", "internetadresse"]),
    ("street", &["street", "streetaddress", "addressline", "addressline1"], &["strasse", "strasseundhausnummer", "strassehausnummer"]),
    ("address", &["address", "postaladdress"], &["adresse", "anschrift", "postanschrift"]),
    ("postcode", &["postcode", "zip", "zipcode", "postalcode"], &["plz", "postleitzahl"]),
    ("city", &["city", "town"], &["ort", "stadt", "wohnort"]),
    ("region", &["region", "state", "province", "county"], &["bundesland", "kanton", "landkreis"]),
    ("country", &["country", "countrycode"], &["land", "laendercode"]),
    ("vat_id", &["vatid", "vat", "vatnumber", "taxid", "taxnumber"], &["ustid", "ustidnr", "ustidnummer", "umsatzsteuerid", "steuernummer", "steuerid"]),
    ("source", &["source", "leadsource", "channel", "origin"], &["quelle", "herkunft", "kanal", "leadquelle"]),
    ("stage", &["stage", "phase", "pipelinestage", "dealstage", "leadstage"], &["stufe"]),
    ("status", &["status", "leadstatus"], &["zustand", "bearbeitungsstatus"]),
    ("owner", &["owner", "assignedto", "assignee", "salesrep", "rep", "accountowner", "leadowner", "responsible"], &["verantwortlich", "verantwortlicher", "zustaendig", "zustaendiger", "betreuer", "bearbeiter", "vertriebler"]),
    (
        "created",
        &["created", "createdat", "createdon", "creationdate", "createddate", "added", "dateadded", "received", "got", "entered", "since", "opened"],
        &["angelegt", "erstellt", "angelegtam", "erstelltam", "anlage", "anlagedatum", "erstellungsdatum", "hinzugefuegt", "eingang", "eingegangen", "erfasst", "erfasstam", "seit"],
    ),
    ("updated", &["updated", "updatedat", "modified", "lastmodified", "changed", "lastchanged"], &["geaendert", "aktualisiert", "zuletztgeaendert", "aenderungsdatum"]),
    ("callback", &["callback", "followup", "nextcontact", "recall", "nextcall"], &["rueckruf", "wiedervorlage", "nachfassen", "naechsterkontakt"]),
    ("due", &["due", "duedate", "deadline"], &["faellig", "faelligkeit", "frist"]),
    ("notes", &["notes", "note", "comment", "comments", "remark", "remarks"], &["notiz", "notizen", "bemerkung", "bemerkungen", "kommentar", "kommentare", "anmerkung", "anmerkungen", "hinweis", "hinweise"]),
    ("description", &["description", "details"], &["beschreibung"]),
    ("priority", &["priority", "prio"], &["prioritaet", "wichtigkeit", "dringlichkeit"]),
    ("tags", &["tags", "labels", "keywords"], &["schlagworte", "schlagwoerter", "stichworte", "stichwoerter"]),
    ("category", &["category"], &["kategorie", "art", "typ", "gruppe"]),
    ("trade", &["trade", "industry", "sector"], &["gewerk", "branche", "sektor", "handwerk"]),
    ("amount", &["amount", "total", "sum", "value", "net", "gross"], &["betrag", "summe", "gesamt", "gesamtbetrag", "wert", "netto", "brutto", "nettobetrag", "bruttobetrag"]),
    ("price", &["price", "unitprice"], &["preis", "einzelpreis", "stueckpreis"]),
    ("quantity", &["quantity", "qty", "units"], &["menge", "anzahl", "stueck", "stueckzahl"]),
    ("currency", &["currency"], &["waehrung"]),
    ("subject", &["subject"], &["betreff", "titel"]),
    ("birthday", &["birthday", "birthdate", "dateofbirth", "born"], &["geburtstag", "geburtsdatum"]),
    ("salutation", &["salutation"], &["anrede"]),
    ("role", &["role", "position", "jobtitle", "job"], &["rolle", "funktion", "stelle", "jobtitel"]),
    ("department", &["department"], &["abteilung"]),
    ("employees", &["employees", "headcount"], &["mitarbeiterzahl", "mitarbeiteranzahl", "beschaeftigte"]),
    ("revenue", &["revenue", "turnover"], &["umsatz", "jahresumsatz"]),
    ("customer_number", &["customernumber", "customerno", "customerid", "clientnumber", "accountnumber"], &["kundennummer", "kundennr", "kundenid"]),
];

/// Fields that are close, though not the same: a file's `Status` fills a type's `stage` when it has no status.
pub const NEAR_FIELDS: [(&str, &str); 2] = [("stage", "status"), ("notes", "description")];

/// What a file holds one of, as its name says it.
const TYPE_WORDS: &[Words] = &[
    ("lead", &["lead", "leads", "prospect", "prospects"], &["interessent", "interessenten"]),
    ("customer", &["customer", "customers", "client", "clients"], &["kunde", "kunden", "mandant", "mandanten", "auftraggeber"]),
    ("contact", &["contact", "contacts", "person", "people"], &["kontakt", "kontakte", "ansprechpartner", "personen"]),
    ("company", &["company", "companies", "account", "accounts", "organisation", "organisations", "organization", "organizations"], &["firma", "firmen", "unternehmen", "betriebe"]),
    ("order", &["order", "orders"], &["auftrag", "auftraege", "bestellung", "bestellungen"]),
    ("invoice", &["invoice", "invoices", "bill", "bills"], &["rechnung", "rechnungen"]),
    ("quote", &["quote", "quotes", "offer", "offers", "quotation", "quotations"], &["angebot", "angebote"]),
    ("contract", &["contract", "contracts", "agreement", "agreements"], &["vertrag", "vertraege"]),
    ("product", &["product", "products", "item", "items", "article", "articles"], &["produkt", "produkte", "artikel", "ware", "waren"]),
    ("supplier", &["supplier", "suppliers", "vendor", "vendors"], &["lieferant", "lieferanten"]),
    ("employee", &["employee", "employees", "staff"], &["mitarbeiter", "mitarbeiterinnen", "angestellte"]),
    ("project", &["project", "projects"], &["projekt", "projekte"]),
    ("task", &["task", "tasks", "todo", "todos"], &["aufgabe", "aufgaben"]),
    ("opportunity", &["opportunity", "opportunities", "deal", "deals"], &["chance", "chancen", "verkaufschance", "verkaufschancen"]),
    ("appointment", &["appointment", "appointments", "meeting", "meetings"], &["termin", "termine"]),
    ("payment", &["payment", "payments"], &["zahlung", "zahlungen"]),
    ("interaction", &["interaction", "interactions", "activity", "activities"], &["aktivitaet", "aktivitaeten"]),
];

/// The values of a list firms keep most, such as a stage, a source or a priority, in either language.
const VALUE_WORDS: &[(&str, &[&str])] = &[
    ("new", &["new", "neu", "unbearbeitet"]),
    ("open", &["open", "offen"]),
    ("contacted", &["contacted", "kontaktiert", "angesprochen", "inkontakt", "reached", "erreicht"]),
    ("qualified", &["qualified", "qualifiziert"]),
    ("lost", &["lost", "verloren", "keininteresse", "notinterested", "abgelehnt", "rejected", "declined", "absage", "abgesagt", "closedlost"]),
    ("won", &["won", "gewonnen", "closedwon"]),
    ("converted", &["converted", "konvertiert", "umgewandelt"]),
    ("closed", &["closed", "geschlossen", "erledigt", "done", "abgeschlossen", "fertig", "completed", "complete"]),
    ("in_progress", &["inprogress", "inbearbeitung", "laufend", "ongoing", "wip"]),
    ("on_hold", &["onhold", "pausiert", "paused", "wartend", "waiting"]),
    ("cancelled", &["cancelled", "canceled", "storniert", "abgebrochen", "annulliert"]),
    ("paid", &["paid", "bezahlt", "beglichen"]),
    ("unpaid", &["unpaid", "unbezahlt", "ausstehend", "outstanding"]),
    ("draft", &["draft", "entwurf"]),
    ("sent", &["sent", "gesendet", "versendet", "verschickt", "versandt"]),
    ("active", &["active", "aktiv"]),
    ("inactive", &["inactive", "inaktiv"]),
    ("high", &["high", "hoch", "wichtig"]),
    ("medium", &["medium", "mittel", "normal"]),
    ("low", &["low", "niedrig", "gering"]),
    ("urgent", &["urgent", "dringend", "kritisch", "critical"]),
    ("website", &["website", "webseite", "homepage", "web", "internet", "online", "webform", "kontaktformular"]),
    ("referral", &["referral", "empfehlung", "empfohlen", "weiterempfehlung", "recommendation"]),
    ("event", &["event", "messe", "veranstaltung", "konferenz", "conference", "fair"]),
    ("outbound", &["outbound", "coldcall", "kaltakquise", "akquise", "eigenrecherche", "recherche", "research"]),
    ("inbound", &["inbound"]),
    ("other", &["other", "sonstige", "sonstiges", "andere", "anderes", "misc", "diverse"]),
];

/// Words that turn a value into its opposite, so `nicht_erreicht` isn't taken for `erreicht`.
const NOT: [&str; 8] = ["nicht", "not", "kein", "keine", "no", "non", "ohne", "without"];

/// Words in a file's name that say nothing of what it holds, such as an export's.
const NOISE: [&str; 33] = [
    "export", "exported", "import", "copy", "kopie", "final", "latest", "data", "daten", "list", "liste", "report", "bericht", "backup", "sheet", "tabelle", "table", "file", "datei", "all",
    "alle", "from", "von", "vom", "stand", "current", "aktuell", "updated", "version", "draft", "entwurf", "of", "the",
];

/// Endings of a German compound that say nothing of what it holds: `Kundenliste` holds Kunden.
const NOISE_ENDINGS: [&str; 5] = ["liste", "uebersicht", "export", "daten", "tabelle"];

/// Words at a column's ends that say it holds a day or a time, as in `created_at` or `Angelegt am`.
const DAY_MARKS: [&str; 9] = ["on", "at", "am", "um", "date", "datum", "time", "zeit", "vom"];

/// What a word means in a list, English or German, or else in the other languages the lexicon knows. `whole` says it's
/// all there is, since some words count only alone.
fn known(part: Part, word: &str, whole: bool) -> Option<&'static str> {
    let words = if part == Part::Types { TYPE_WORDS } else { FIELD_WORDS };
    english_of(words, word).map(|(key, _)| key).or_else(|| lexicon::find(part, word, whole))
}

pub fn english_of(words: &[Words], word: &str) -> Option<(&'static str, bool)> {
    words.iter().find_map(|(key, english, german)| {
        if *key == word || squashed(key) == word || english.contains(&word) {
            Some((*key, true))
        } else if german.contains(&word) {
            Some((*key, false))
        } else {
            None
        }
    })
}

/// The type a word names, as [`TYPE_WORDS`] names it: `rechnung` is an invoice.
pub fn kind_named(word: &str) -> Option<&'static str> {
    english_of(TYPE_WORDS, word).map(|(key, _)| key)
}

/// The other words for the type a word names, in English and German.
pub fn other_names(word: &str) -> Vec<String> {
    let Some(key) = kind_named(word) else { return Vec::new() };
    let (_, english, german) = TYPE_WORDS.iter().find(|(k, _, _)| *k == key).expect("it was found by its key");
    std::iter::once(key).chain(english.iter().copied()).chain(german.iter().copied()).map(str::to_string).collect()
}

/// What a column or a field's name says it holds, as [`FIELD_WORDS`] names it, and whether the whole name says it
/// (`true`) or only one of its words (`false`).
pub fn meant(name: &str) -> Option<(&'static str, bool)> {
    // As it's written, day and all: `Fecha de creación`, `Date de naissance`.
    if let Some(key) = lexicon::find(Part::Fields, name, true) {
        return Some((key, true));
    }
    let mut words: Vec<String> = snake(name).split('_').filter(|w| !w.is_empty()).map(str::to_string).collect();
    while words.len() > 1 && words.last().is_some_and(|w| DAY_MARKS.contains(&w.as_str())) {
        words.pop();
    }
    while words.len() > 1 && words.first().is_some_and(|w| DAY_MARKS.contains(&w.as_str())) {
        words.remove(0);
    }
    if let Some(key) = known(Part::Fields, &words.concat(), true) {
        return Some((key, true));
    }
    let said: BTreeSet<&'static str> = words.iter().filter_map(|w| known(Part::Fields, w, false)).collect();
    (said.len() == 1).then(|| (*said.iter().next().expect("one"), false))
}

/// A field's name for a column, in the model's words: `Telefon` is `phone`, `E-Mail` is `email`, and a column no list
/// knows keeps its own, as [`field_name`] writes it.
pub fn clean_name(column: &str) -> String {
    let whole = squashed(&snake(column));
    match english_of(FIELD_WORDS, &whole) {
        Some((key, _)) => key.to_string(),
        None => field_name(column),
    }
}

/// The values of a list a file's value means, among those a field allows: the same value written another way, or the
/// same word in the other language, such as `neu` for `new`. Nothing when it isn't clear.
pub fn value_meant(text: &str, allowed: &[String]) -> Option<String> {
    let said = squashed(text);
    if said.is_empty() {
        return None;
    }
    // The same value, written another way: `On hold` is `on_hold`, and `München` is the `muenchen` a drafted list
    // keeps.
    let folded = squashed(&snake(text));
    if folded.is_empty() {
        let kept = value_name(text);
        return allowed.contains(&kept).then_some(kept);
    }
    if let Some(v) = allowed.iter().find(|v| squashed(v) == said || squashed(&snake(v)) == folded) {
        return Some(v.clone());
    }
    // A value drafted from a file in another script is kept by a name that stands for it.
    let kept = value_name(text);
    if allowed.contains(&kept) {
        return Some(kept);
    }
    let concept = |word: &str| VALUE_WORDS.iter().find(|(key, all)| squashed(key) == word || all.contains(&word)).map(|(key, _)| *key).or_else(|| lexicon::find(Part::Values, word, true));
    let only = |of: &BTreeSet<&str>| {
        let hits: Vec<&String> = allowed.iter().filter(|v| concept(&squashed(v)).is_some_and(|c| of.contains(c))).collect();
        (hits.len() == 1).then(|| hits[0].clone())
    };
    if let Some(c) = concept(&said) {
        return only(&BTreeSet::from([c]));
    }
    // One of its words, unless another turns it around: "Empfehlung Nordhof" is a referral, "nicht erreicht" isn't
    // reached.
    let words: Vec<String> = snake(text).split('_').filter(|w| !w.is_empty()).map(str::to_string).collect();
    if words.iter().any(|w| NOT.contains(&w.as_str()) || lexicon::is("not", w)) {
        return None;
    }
    let said: BTreeSet<&str> = words.iter().filter_map(|w| concept(w)).collect();
    if said.is_empty() { None } else { only(&said) }
}

/// The words of a file's name that say what it holds, each as the file has it and as [`snake`] writes it: without its
/// extension, dates, numbers, copies' marks or words an export adds. `leads_2026-12-21.csv` is "leads", and
/// `Orders export (3).xlsx` is "orders".
fn name_words(file: &str) -> Vec<(String, String)> {
    let stem = file.rsplit_once('.').map(|(s, ext)| if ext.len() <= 4 && !ext.contains(' ') { s } else { file }).unwrap_or(file);
    let stem = crate::text::clean(stem);
    let mut out = Vec::new();
    for given in stem.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        let mut word = snake(given);
        if given.chars().all(char::is_numeric) || NOISE.contains(&word.as_str()) || lexicon::is("noise", given) {
            continue;
        }
        let mut given = given.to_string();
        for end in NOISE_ENDINGS {
            if word.len() >= end.len() + 4 && word.ends_with(end) {
                word.truncate(word.len() - end.len());
                given = given.chars().take(given.chars().count().saturating_sub(if end == "uebersicht" && given.to_lowercase().ends_with("übersicht") { end.len() - 1 } else { end.len() })).collect();
            }
        }
        out.push((given, word));
    }
    out
}

/// A file's name as a person reads what it holds: `leads_2026-12-21.csv` is "Leads", and `клиенты.xlsx` is "Клиенты".
pub fn called(file: &str) -> String {
    let words: Vec<String> = name_words(file).into_iter().map(|(given, _)| given).collect();
    if words.is_empty() {
        return file.to_string();
    }
    capitalised(&words.join(" "))
}

fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// What a file's name says it holds, as [`TYPE_WORDS`] names it: two or three words that say one thing together, such
/// as `clientes potenciales`, count as that and not as each.
fn types_said(words: &[(String, String)]) -> BTreeSet<&'static str> {
    let mut out = BTreeSet::new();
    let mut at = 0;
    while at < words.len() {
        let mut took = 1;
        for n in (1..=3.min(words.len() - at)).rev() {
            let phrase: String = words[at..at + n].iter().map(|(given, _)| given.as_str()).collect();
            if let Some(key) = known(Part::Types, &squashed(&phrase), true) {
                out.insert(key);
                took = n;
                break;
            }
        }
        at += took;
    }
    out
}

/// Whether a file's name says it holds records of a type: its name, its plural or one of its aliases, in English or
/// German, whatever else the name has, such as a date or a copy's number.
pub fn named_for(file: &str, ty: &str, aliases: &[String]) -> bool {
    let words = name_words(file);
    if words.is_empty() {
        return false;
    }
    let mut said: BTreeSet<String> = types_said(&words).into_iter().map(str::to_string).collect();
    for (_, w) in words.iter().filter(|(_, w)| !w.is_empty()) {
        said.insert(w.clone());
        said.insert(singular(w));
        if let Some((key, _)) = english_of(TYPE_WORDS, w) {
            said.insert(key.to_string());
        }
    }
    let joined: String = words.iter().map(|(_, w)| w.as_str()).collect();
    said.insert(singular(&joined));
    said.insert(joined);
    said.remove("");
    let mut names: Vec<String> = vec![squashed(ty)];
    names.extend(aliases.iter().map(|a| squashed(a)));
    let given: String = words.iter().map(|(given, _)| given.to_lowercase()).collect();
    names.iter().any(|n| *n == given || said.contains(n) || said.contains(&singular(n)) || english_of(TYPE_WORDS, n).is_some_and(|(key, _)| said.contains(key)))
}

/// A name as the ontology writes a field or a value: lower case, with underscores, in Latin letters, so `Teléfono` is
/// `telefono` and `Дата создания` is `data_sozdaniya`. Letters that can't be written that way, such as Chinese, leave
/// nothing.
pub fn snake(text: &str) -> String {
    let out: String = crate::text::romanised(text.trim()).chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
    let parts: Vec<&str> = out.split('_').filter(|p| !p.is_empty()).collect();
    parts.join("_")
}

/// The end of a name for words that can't be written in Latin letters: always the same for the same words, so a file
/// brought in again finds what it made, and different for different ones. The person reads the words, never this.
pub fn neutral(text: &str) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(crate::text::compared(text).as_bytes()).iter().take(3).map(|b| format!("{b:02x}")).collect()
}

/// A field's name for a column: as [`snake`] writes it, and never one the ontology keeps for itself.
pub fn field_name(column: &str) -> String {
    if crate::text::cant_be_latin(column) {
        return format!("field_{}", neutral(column));
    }
    let name = snake(column);
    if name.is_empty() {
        return "field".to_string();
    }
    if name.starts_with(|c: char| c.is_ascii_digit()) {
        return format!("field_{name}");
    }
    if RESERVED.contains(&name.as_str()) {
        return format!("{name}_value");
    }
    name
}

/// The name a list keeps one of its values by: as [`snake`] writes it, or a neutral one where it can't be written so.
pub fn value_name(value: &str) -> String {
    if crate::text::cant_be_latin(value) { format!("value_{}", neutral(value)) } else { snake(value) }
}

/// What people read for a field, when its name can't say it: the header it came from, which the model keeps as an
/// alias. It's the alias that gives the field its name, so another alias is never taken for it.
pub fn label_of<'a>(name: &str, aliases: &'a [String]) -> Option<&'a str> {
    let base = name.trim_end_matches("_2");
    aliases.iter().find(|a| field_name(a) == base && words(name).to_lowercase() != a.to_lowercase()).map(String::as_str)
}

/// The same for a type, from the name its file or its maker gave it, in letters its own name can't have.
pub fn type_label<'a>(ty: &str, aliases: &'a [String]) -> Option<&'a str> {
    let base = ty.strip_prefix("Imported").unwrap_or(ty);
    aliases.iter().find(|a| !a.is_ascii() && [ty, base].contains(&pascal(a).as_str())).map(String::as_str)
}

/// Where a field's meaning says the words its values stand for, for people and agents to read them by.
pub const VALUES_SAID: &str = " Its values: ";

/// What people read for each value of a list whose name can't say it, as its field's meaning says: `Новый (novyy)`.
pub fn value_labels(meaning: &str, values: &[String]) -> BTreeMap<String, String> {
    let Some((_, said)) = meaning.rsplit_once(VALUES_SAID) else { return BTreeMap::new() };
    let mut out = BTreeMap::new();
    for one in said.trim_end_matches('.').split("), ") {
        if let Some((word, value)) = one.trim_end_matches(')').rsplit_once(" (")
            && values.iter().any(|v| v == value)
            && value_name(word) == value
        {
            out.insert(value.to_string(), word.to_string());
        }
    }
    out
}

/// A name in words, as a person reads it: `close_date` is "Close date".
pub fn words(name: &str) -> String {
    let spaced = name.replace('_', " ");
    let mut chars = spaced.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// A type's name from words, such as a file's: `leads.xlsx` and "open leads" are `Lead` and `OpenLead`. A plural's
/// last word loses its `s`, since a type names one of its records. Dates, numbers and the words an export adds are left
/// out, so `leads_2026-12-21.csv` and `Orders export (3).xlsx` are `Lead` and `Order`, and a German word the lists know
/// is the model's English one: `Kunden.xlsx` is `Customer`.
pub fn type_name(text: &str) -> String {
    let pieces: Vec<String> = name_words(text)
        .into_iter()
        .map(|(given, w)| match english_of(TYPE_WORDS, &w) {
            Some((key, false)) => key.to_string(),
            _ if crate::text::cant_be_latin(&given) => String::new(),
            _ => w,
        })
        .collect();
    // A name in a script that isn't written in Latin letters gets a neutral one, and people read the file's own.
    if pieces.iter().any(String::is_empty) {
        return pascal(&called(text));
    }
    let count = pieces.len();
    let mut out = String::new();
    for (i, piece) in pieces.into_iter().enumerate() {
        let one = if i + 1 == count { singular(&piece) } else { piece };
        let mut chars = one.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            out.extend(chars);
        }
    }
    match out.chars().next() {
        Some(c) if c.is_ascii_alphabetic() => out,
        Some(_) => format!("Record{out}"),
        None => "Record".to_string(),
    }
}

/// A name no type has yet: `Order` taken is `ImportedOrder`, as the type the file brings in, and only after that a
/// number.
pub fn free_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_string();
    }
    let imported = format!("Imported{base}");
    let mut ty = imported.clone();
    let mut n = 2;
    while taken(&ty) {
        ty = format!("{imported}{n}");
        n += 1;
    }
    ty
}

fn singular(word: &str) -> String {
    if word.len() > 4 && word.ends_with("ies") {
        return format!("{}y", &word[..word.len() - 3]);
    }
    // Batches, wishes, boxes and addresses lose their `es`.
    if word.len() > 4 && ["ches", "shes", "xes", "sses"].iter().any(|end| word.ends_with(end)) {
        return word[..word.len() - 2].to_string();
    }
    if word.len() > 3 && word.ends_with('s') && !word.ends_with("ss") && !word.ends_with("us") {
        return word[..word.len() - 1].to_string();
    }
    word.to_string()
}

/// A type's name in words, more than one: `Lead` is "leads".
pub fn plural_words(ty: &str) -> String {
    let w = words(&snake(&split_camel(ty))).to_lowercase();
    if w.ends_with('s') {
        w
    } else if w.ends_with('y') && !w.ends_with("ey") {
        format!("{}ies", &w[..w.len() - 1])
    } else {
        format!("{w}s")
    }
}

pub fn split_camel(ty: &str) -> String {
    let mut out = String::new();
    for (i, c) in ty.chars().enumerate() {
        if i > 0 && c.is_ascii_uppercase() {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// A type's name from what a person typed, as each word capitalized: "open lead" is `OpenLead`, and so is `OpenLead`.
/// Words that can't be written in Latin letters give a neutral name, and stay what people read (`type_label`).
pub fn pascal(text: &str) -> String {
    let text = crate::text::clean(text.trim());
    if crate::text::cant_be_latin(&text) {
        return format!("Record{}", neutral(&text));
    }
    // Each word starts with a capital, and the capitals typed inside one stay, so "sales lead" and "SalesLead" are both
    // `SalesLead`.
    let mut out = String::new();
    for word in text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        let mut starts = true;
        for c in word.chars() {
            let written = if c.is_ascii() { c.to_string() } else { crate::text::romanised(&c.to_string()) };
            let mut letters = written.chars().filter(char::is_ascii_alphanumeric);
            if (starts || (c.is_uppercase() && !c.is_ascii() && word.chars().any(char::is_lowercase)))
                && let Some(first) = letters.next()
            {
                out.push(first.to_ascii_uppercase());
                starts = false;
            }
            out.extend(letters);
        }
    }
    out
}
