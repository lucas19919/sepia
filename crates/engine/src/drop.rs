//! One drop for spreadsheets: a CSV or an XLSX dropped anywhere in Sepia is read on
//! this machine, the way the profiler reads a source, and becomes records of a type that fits it, or of a new type
//! drafted from it.
//!
//! Reading a file works out each column's kind from its cells: a date, a number, money, yes or no, an email, one of a
//! few values, or text. It then says which of the types the person may import into fit the file, by the columns that
//! match their fields. Nothing is made, and the cells go only to the person who dropped the file.
//!
//! Drafting a new type is for someone who looks after the model (Build). Its fields are the file's columns with the
//! kinds read from them, its title the first column that names each row, and a column whose values are the titles of
//! another type's records is suggested as a link to it. Finding those is a read like any other: `query`, as the person,
//! so only records they may read are matched. If a model is set for drafting, it may then word the type and its fields
//! better, from the columns' names and shapes alone. It's sent values only when it's cleared for everything the
//! person is cleared for, since a dropped file can hold anything they know.
//!
//! The draft, once the person has looked at it and chosen who may read the type, becomes a change to the model that
//! only adds (`manager`'s `from_file`), approved and published through the same steps as any change. Who can read it
//! is written into the type itself before it's approved, so approving it is approving that too. New fields for a type
//! that's there are the same (`add_fields`), and are added to its create action too, so the import can fill them.

use crate::actors::Actor;
use crate::engine::{Engine, Refusal};
use crate::import::{Order, Reading, is_nothing, parse_number, read_date, squashed};
use crate::lexicon::{self, Part};
use crate::sheets::{Cell, Table};
use sepia_gateway::Purpose;
use sepia_ontology::check::Need;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// A column with at most this many different values, repeated, is one of a list.
const FEW_VALUES: usize = 12;

/// The longest a value of one of a list may be.
const LONGEST_CHOICE: usize = 40;

/// A value longer than this makes a column free text rather than a short value.
const LONGEST_SHORT: usize = 200;

/// How many examples of a column the person is shown.
const EXAMPLES: usize = 2;

/// The most different values of a column compared with other types' titles, and the most types they're compared with.
const MOST_LOOKED_UP: usize = 50;
const MOST_TYPES_COMPARED: usize = 40;

/// The kinds a field drafted from a file can be, as the ontology names them, and `email`, which is text found exactly.
pub const KINDS: [&str; 9] = ["string", "text", "email", "integer", "decimal", "money", "date", "boolean", "enum"];

/// How many digits make a number so long that a column of them says which one, such as a mobile phone's.
const LONG_NUMBER: usize = 10;

/// Names the ontology keeps for itself, or that an expression would read as something else.
const RESERVED: [&str; 10] = ["this", "params", "records", "result", "source_missing", "null", "true", "false", "in", "today"];

/// Words people use for yes and no, which make a column yes or no when every cell is one of them.
const YES_NO: [&str; 13] = ["true", "false", "yes", "no", "y", "n", "x", "ja", "nein", "j", "wahr", "falsch", "-"];

/// What one column holds, as the file's reader worked it out.
#[derive(Clone, Debug)]
pub struct Column {
    pub name: String,
    /// One of [`KINDS`], or `none` when every cell is empty.
    pub kind: String,
    /// How many rows have something in it, and how many different things.
    pub filled: usize,
    pub distinct: usize,
    /// A few of its values, for the person.
    pub examples: Vec<String>,
    /// Its values, in the order they're first met, when it has few of them.
    pub choices: Vec<String>,
    /// One of its days, when they could be read either way round, so the person says which comes first.
    pub either: Option<String>,
    /// What its cells say that stands for nothing, such as `N/A`, and is left empty.
    pub nothing: Vec<String>,
}

impl Column {
    /// As the person reads it.
    pub fn shown(&self) -> Value {
        json!({ "name": self.name, "kind": self.kind, "filled": self.filled, "distinct": self.distinct, "examples": self.examples, "choices": self.choices, "dates": self.either.as_deref().map(crate::import::both_ways), "nothing": self.nothing })
    }

    /// As a model reads it: its name and its shape, with nothing quoted from a cell.
    fn for_a_model(&self) -> Value {
        json!({ "column": self.name, "kind": self.kind, "filled": self.filled, "distinct": self.distinct })
    }
}

// --- What a file says, in its words -----------------------------------------------------------------------
//
// A firm's spreadsheet heads its columns in its own words, often German: `Firma`, `Telefon`, `Angelegt`. The type it goes
// into names its fields in the model's, English: `company`, `phone`, `got_on`. These lists say which words mean the same,
// for the columns, the file names and the values firms keep most. They know no business: they're the words any firm's
// export uses. Each entry is the English word Sepia names it by, its other English words, and its German ones, every
// word as `squashed` writes it.

type Words = (&'static str, &'static [&'static str], &'static [&'static str]);

/// What a column holds.
const FIELD_WORDS: &[Words] = &[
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
const NEAR_FIELDS: [(&str, &str); 2] = [("stage", "status"), ("notes", "description")];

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

fn english_of(words: &[Words], word: &str) -> Option<(&'static str, bool)> {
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
pub(crate) fn kind_named(word: &str) -> Option<&'static str> {
    english_of(TYPE_WORDS, word).map(|(key, _)| key)
}

/// The other words for the type a word names, in English and German.
pub(crate) fn other_names(word: &str) -> Vec<String> {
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
    // The same value, written another way: `On hold` is `on_hold`, and `München` is the `muenchen` a drafted list keeps.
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

/// What a file's name says it holds, as [`TYPE_WORDS`] names it: two or three words that say one thing together, such as
/// `clientes potenciales`, count as that and not as each.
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
fn neutral(text: &str) -> String {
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
const VALUES_SAID: &str = " Its values: ";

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

/// A name no type has yet: `Order` taken is `ImportedOrder`, as the type the file brings in, and only after that a number.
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

fn split_camel(ty: &str) -> String {
    let mut out = String::new();
    for (i, c) in ty.chars().enumerate() {
        if i > 0 && c.is_ascii_uppercase() {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

fn is_email(text: &str) -> bool {
    let Some((local, domain)) = text.split_once('@') else { return false };
    !local.is_empty() && !local.contains(char::is_whitespace) && domain.contains('.') && !domain.contains(['@', ' ']) && !domain.starts_with('.') && !domain.ends_with('.')
}

fn has_currency(text: &str) -> bool {
    crate::import::has_a_sign(text) || text.split_whitespace().any(|w| w.len() == 3 && w.chars().all(|c| c.is_ascii_uppercase()) && w.chars().all(|c| c.is_ascii_alphabetic()))
}

/// Whether a column's name says it holds days, so whole numbers in it are Excel's dates.
fn names_a_day(name: &str) -> bool {
    let n = name.to_lowercase();
    ["date", "datum", "_on", " on", "day", "tag", "termin", "deadline", "due", "geburt", "birth"].iter().any(|w| n.contains(w))
}

/// Whether text is a day read in an order, and not only a time or a number.
fn is_a_day(text: &str, order: Order) -> bool {
    !text.contains(':') && read_date(text, Some(order)).is_ok()
}

/// What a column's header says is a code rather than a count, in any of the languages the lists know.
fn names_codes(header: &str) -> bool {
    if let Some((key, whole)) = meant(header) {
        if matches!(key, "phone" | "fax" | "postcode" | "vat_id" | "customer_number") {
            return true;
        }
        if whole {
            return false;
        }
    }
    let words: Vec<String> = snake(header).split('_').filter(|w| !w.is_empty()).map(str::to_string).collect();
    let code = |w: &String| lexicon::is("identifier", w) || w.ends_with("nummer") || (w.len() > 4 && w.ends_with("nr"));
    // `Order number` and `Номер заказа`, and not `Number of guests`.
    words.last().is_some_and(code) || (words.len() > 1 && lexicon::key(&words[0]) == "nomer")
}

/// Whether a column's header says it holds the name of a person or a firm.
pub(crate) fn is_a_name(header: &str) -> bool {
    matches!(meant(header), Some(("name" | "first_name" | "last_name" | "company", _)))
}

/// What a column holds, from its cells and its name.
pub fn kind_of(name: &str, cells: &[&Cell], reading: Reading<'_>) -> String {
    let yes_or_no = |t: &str| YES_NO.contains(&t.to_lowercase().as_str()) || lexicon::is("yes", t) || lexicon::is("no", t);
    if cells.is_empty() {
        return "none".to_string();
    }
    let texts: Vec<String> = cells.iter().map(|c| c.text()).collect();
    let all = |f: &dyn Fn(&Cell, &str) -> bool| cells.iter().zip(&texts).all(|(c, t)| f(c, t));
    if all(&|c, t| matches!(c, Cell::Bool(_)) || (yes_or_no(t) && !t.chars().all(|d| d.is_ascii_digit()))) {
        return "boolean".to_string();
    }
    // Days, all in one order: a column with 11/14/2026 in it has the month first everywhere.
    if [Order::Day, Order::Month].into_iter().any(|order| all(&|c, t| !matches!(c, Cell::Number(_)) && !t.chars().all(|c| c.is_ascii_digit()) && is_a_day(t, order))) {
        return "date".to_string();
    }
    if names_a_day(name) && all(&|c, _| matches!(c, Cell::Number(n) if n.fract() == 0.0 && (1.0..80_000.0).contains(n))) {
        return "date".to_string();
    }
    if all(&|c, t| !matches!(c, Cell::Number(_)) && has_currency(t) && crate::import::value_of(c, "money", &[], reading).is_ok()) {
        return "money".to_string();
    }
    // A code written with a leading zero, such as a postcode, is text, or the zero would be lost. So are a number with a
    // plus, which is a phone's, and one too long to be kept exactly.
    let number = |c: &Cell, t: &str| -> Option<f64> {
        let plain = crate::text::plain_digits(t);
        match c {
            Cell::Number(n) => Some(*n),
            _ if plain.len() > 1 && plain.starts_with('0') && !t.starts_with("0.") && !t.starts_with("0,") => None,
            _ if t.starts_with('+') || t.chars().filter(char::is_ascii_digit).count() > 15 => None,
            _ => parse_number(t, reading.decimal_comma),
        }
    };
    if all(&|c, t| number(c, t).is_some()) {
        let whole = cells.iter().zip(&texts).all(|(c, t)| number(c, t).is_some_and(|n| n.fract() == 0.0 && n.abs() < 9e15));
        // Whole numbers that say which one, rather than how many, are text: a phone, a postcode, a customer's number.
        // So are long ones that are all as long as each other, whatever the header says it in, unless it says an amount.
        let long = |t: &String| crate::text::plain_digits(t).chars().filter(char::is_ascii_digit).count();
        let alike = long(&texts[0]) >= LONG_NUMBER && texts.iter().all(|t| long(t) == long(&texts[0]));
        if whole && (names_codes(name) || (alike && meant(name).is_none())) {
            return "string".to_string();
        }
        return if whole { "integer" } else { "decimal" }.to_string();
    }
    if all(&|_, t| is_email(t)) {
        return "email".to_string();
    }
    let distinct: BTreeSet<&str> = texts.iter().map(String::as_str).collect();
    let names: BTreeSet<String> = distinct.iter().map(|d| value_name(d)).collect();
    let fits_a_list = distinct.len() <= FEW_VALUES
        && cells.len() >= 4
        && distinct.len() * 2 <= cells.len()
        && texts.iter().all(|t| t.chars().count() <= LONGEST_CHOICE)
        && names.len() == distinct.len()
        && names.iter().all(|n| n.starts_with(|c: char| c.is_ascii_alphabetic()) && !RESERVED.contains(&n.as_str()));
    if fits_a_list {
        return "enum".to_string();
    }
    if texts.iter().any(|t| t.chars().count() > LONGEST_SHORT) {
        return "text".to_string();
    }
    "string".to_string()
}

/// Each column of a file, read.
pub fn profile(table: &Table, reading: Reading<'_>) -> Vec<Column> {
    table
        .headers
        .iter()
        .enumerate()
        .map(|(at, name)| {
            // Cells that stand for nothing, such as `N/A`, say nothing of the kind.
            let naming = is_a_name(name);
            let all: Vec<&Cell> = table.rows.iter().map(|(_, cells)| &cells[at]).filter(|c| !c.is_empty()).collect();
            let cells: Vec<&Cell> = all.iter().copied().filter(|c| !matches!(c, Cell::Text(t) if is_nothing(t, "string", naming))).collect();
            let mut seen: Vec<String> = Vec::new();
            let mut distinct = BTreeSet::new();
            for c in &cells {
                let t = c.text();
                if distinct.insert(t.clone()) && seen.len() <= FEW_VALUES {
                    seen.push(t);
                }
            }
            // Words such as `null` are left out too where what's left couldn't be text.
            let typed: Vec<&Cell> = all.iter().copied().filter(|c| !matches!(c, Cell::Text(t) if is_nothing(t, "integer", naming))).collect();
            let kind = match kind_of(name, &typed, reading).as_str() {
                "string" | "text" | "enum" | "email" | "none" => kind_of(name, &cells, reading),
                other => other.to_string(),
            };
            let few = distinct.len() <= FEW_VALUES;
            let either = match kind.as_str() {
                "date" => match crate::import::dates_in(cells.iter().filter_map(|c| if let Cell::Text(t) = c { Some(t.as_str()) } else { None })) {
                    crate::import::Dates::Either(example) => Some(example),
                    _ => None,
                },
                _ => None,
            };
            let mut nothing: Vec<String> = Vec::new();
            for c in &all {
                if let Cell::Text(t) = c
                    && is_nothing(t, &kind, naming)
                    && nothing.len() < EXAMPLES
                    && !nothing.contains(t)
                {
                    nothing.push(t.clone());
                }
            }
            Column {
                either,
                nothing,
                name: name.clone(),
                filled: cells.len(),
                distinct: distinct.len(),
                examples: seen.iter().take(EXAMPLES).cloned().collect(),
                choices: if few { seen } else { Vec::new() },
                kind,
            }
        })
        .collect()
}

/// A column's different values, as the file has them, up to `most`.
fn distinct_values(table: &Table, column: &str, most: usize) -> Vec<String> {
    let Some(at) = table.headers.iter().position(|h| h == column) else { return Vec::new() };
    let mut out: Vec<String> = Vec::new();
    for (_, cells) in &table.rows {
        let t = cells[at].text();
        if !t.is_empty() && !out.contains(&t) {
            out.push(t);
            if out.len() >= most {
                break;
            }
        }
    }
    out
}

/// A value as CEL writes it in single quotes.
pub(crate) fn quoted(text: &str) -> String {
    let mut out = String::from("'");
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

fn refused(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Refusal {
    Refusal::new(code, message, fix)
}

// --- Which column fills which field -----------------------------------------------------------------------

/// The kinds of field a cell can be read into.
const READ_INTO: [&str; 9] = ["string", "text", "enum", "integer", "decimal", "boolean", "date", "timestamp", "money"];

/// A field of a type a file's column may fill: a parameter of its create action, or a field the action doesn't take
/// yet, which a change can let it take (`new_fields`).
struct Slot<'a> {
    name: &'a str,
    ty: &'a str,
    record: bool,
    aliases: &'a [String],
    meaning: &'a str,
    values: &'a [String],
    taken: bool,
}

/// A column a file fills a field with.
#[derive(Clone, Debug, PartialEq)]
pub struct Fill {
    pub column: String,
    pub field: String,
    /// The create action takes it: false for a field it doesn't take yet.
    pub taken: bool,
}

/// Whether a column's cells can be read into a field of a kind.
fn kind_fits(column: &Column, ty: &str, record: bool) -> bool {
    match (column.kind.as_str(), ty) {
        ("none", _) => false,
        (_, "string" | "text") => true,
        (k, _) if record => matches!(k, "string" | "enum"),
        ("enum" | "string", "enum") => true,
        ("boolean", "boolean") => true,
        ("date", "date" | "timestamp") => true,
        ("integer", "integer" | "decimal" | "money") | ("decimal", "decimal" | "money") | ("money", "money") => true,
        _ => false,
    }
}

/// The fields of a type its create action makes, which a file's columns may fill.
fn slots<'a>(ontology: &'a sepia_ontology::model::Ontology, ty: &str, action: &str) -> Vec<Slot<'a>> {
    let Some(t) = ontology.object_types.get(ty) else { return Vec::new() };
    let Some(a) = t.actions.get(action) else { return Vec::new() };
    let none: &[String] = &[];
    let mut out: Vec<Slot<'a>> = a
        .params
        .iter()
        .map(|(p, def)| Slot {
            name: p,
            ty: &def.ty,
            record: ontology.object_types.contains_key(&def.ty),
            aliases: t.properties.get(p).map(|x| x.aliases.as_slice()).or_else(|| t.links.get(p).map(|l| l.aliases.as_slice())).unwrap_or(none),
            meaning: &def.meaning,
            values: &def.values,
            taken: true,
        })
        .collect();
    // A field the action sets from a parameter of another name is filled through that parameter.
    let set = a.effects.iter().find_map(|e| match e {
        sepia_ontology::model::Effect::Create { ty: made, set, .. } if made == ty => Some(set),
        _ => None,
    });
    for (p, def) in &t.properties {
        let from_params = set.and_then(|s| s.get(p)).is_some_and(|expr| expr.contains("params."));
        if a.params.contains_key(p) || from_params || !READ_INTO.contains(&def.ty.as_str()) {
            continue;
        }
        out.push(Slot { name: p, ty: &def.ty, record: false, aliases: &def.aliases, meaning: &def.meaning, values: &def.values, taken: false });
    }
    out
}

/// The most different values of a column whose meaning is looked for among a field's values.
const MOST_VALUES: usize = 50;

/// What each of a column's values means among a field's values, as [`value_meant`] finds it, or nothing.
pub(crate) fn value_map(table: &Table, column: &str, allowed: &[String]) -> BTreeMap<String, Option<String>> {
    distinct_values(table, column, MOST_VALUES).into_iter().filter(|v| allowed.contains(v) || !is_nothing(v, "enum", false)).map(|v| {
        let meant = value_meant(&v, allowed);
        (v, meant)
    }).collect()
}

/// What a model is asked, to fill what Sepia couldn't match in a file: the type, its fields no column fills, with the
/// values a list allows, and the columns that fill none, by their names and shapes. A column's name and a field's are
/// the model's words, not the firm's data. The values of the file's lists that mean none of a field's go only when
/// `may_see_values`, since a cell is the firm's data.
pub fn asked_to_fill(ty: &str, meaning: &str, fields: &[Value], columns: &[&Column], gaps: &BTreeMap<String, Vec<String>>, may_see_values: bool) -> Value {
    let mut asked = json!({ "type": ty, "meaning": meaning, "fields": fields, "columns": columns.iter().map(|c| c.for_a_model()).collect::<Vec<_>>() });
    if may_see_values && !gaps.is_empty() {
        asked["values"] = json!(gaps);
    }
    asked
}

/// What a file fills of a type, as Sepia and the model set for modelling matched it.
pub(crate) struct Matched {
    pub fills: Vec<Fill>,
    /// For each field of a list a column fills, what each of the column's values means among its values, or nothing.
    pub values: BTreeMap<String, BTreeMap<String, Option<String>>>,
}

/// How well a column fits a field, from 0 for not at all: its name exactly, or one of the field's aliases, or the same
/// thing in other words, or only a word of the field's meaning.
fn fit(column: &Column, slot: &Slot<'_>) -> u32 {
    let said = squashed(&column.name);
    if said == squashed(slot.name) {
        return 100;
    }
    if slot.aliases.iter().any(|a| squashed(a) == said) {
        return 95;
    }
    if !kind_fits(column, slot.ty, slot.record) {
        return 0;
    }
    let Some((key, whole)) = meant(&column.name) else { return 0 };
    let field_says = std::iter::once(slot.name).chain(slot.aliases.iter().map(String::as_str)).filter_map(meant).collect::<Vec<_>>();
    if let Some((_, field_whole)) = field_says.iter().find(|(k, _)| *k == key) {
        return if whole && *field_whole { 80 } else { 70 };
    }
    if field_says.iter().any(|(k, _)| NEAR_FIELDS.iter().any(|(a, b)| (*a == key && b == k) || (*b == key && a == k))) {
        return 60;
    }
    // A field whose name says nothing the lists know may say it in its meaning: "The firm the client is." for Firma.
    if !field_says.is_empty() {
        return 0;
    }
    let meaning: BTreeSet<&'static str> = snake(slot.meaning).split('_').filter_map(|w| english_of(FIELD_WORDS, w)).filter(|(_, english)| *english).map(|(k, _)| k).collect();
    if whole && meaning.contains(key) { 40 } else { 0 }
}

/// Which of a file's columns fill which fields of a type, as Sepia matches them without a model: by name, by the same
/// thing said in other words or another language, and by a field's aliases and meaning, each column to one field and
/// only to one whose kind its cells can be read into. A type's title that no column fills takes the column that names
/// a firm or a person, as `Firma` names a lead that's a firm.
pub fn fills(ontology: &sepia_ontology::model::Ontology, ty: &str, action: &str, columns: &[Column]) -> Vec<Fill> {
    let slots = slots(ontology, ty, action);
    let mut scored: Vec<(u32, usize, usize)> = Vec::new();
    for (c, column) in columns.iter().enumerate() {
        for (s, slot) in slots.iter().enumerate() {
            let score = fit(column, slot);
            if score > 0 {
                scored.push((score, c, s));
            }
        }
    }
    // The meaning alone only counts when it points one way.
    let by_meaning = |c: usize| scored.iter().filter(|(score, at, _)| *at == c && *score == 40).count();
    let ones: Vec<usize> = (0..columns.len()).filter(|c| by_meaning(*c) > 1).collect();
    scored.retain(|(score, c, _)| *score != 40 || !ones.contains(c));
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut by_column: BTreeMap<usize, usize> = BTreeMap::new();
    let mut by_slot: BTreeMap<usize, usize> = BTreeMap::new();
    for (_, c, s) in scored {
        if by_column.contains_key(&c) || by_slot.contains_key(&s) {
            continue;
        }
        by_column.insert(c, s);
        by_slot.insert(s, c);
    }
    if let Some(t) = ontology.object_types.get(ty) {
        let title = slots.iter().position(|s| s.name == t.title && s.ty == "string");
        let needed = title.is_some_and(|s| {
            let slot = &slots[s];
            if slot.taken { t.actions[action].params[slot.name].required } else { t.properties[slot.name].required }
        });
        if let Some(s) = title.filter(|s| needed && !by_slot.contains_key(s)) {
            let naming = columns.iter().position(|c| c.kind == "string" && matches!(meant(&c.name), Some(("company" | "name", true))));
            if let Some(c) = naming {
                if let Some(old) = by_column.insert(c, s) {
                    by_slot.remove(&old);
                }
                by_slot.insert(s, c);
            }
        }
    }
    by_column.into_iter().map(|(c, s)| Fill { column: columns[c].name.clone(), field: slots[s].name.to_string(), taken: slots[s].taken }).collect()
}

/// What a new field from a column is called: the model's words where the lists know the column's in English or German,
/// and the header as it's written otherwise.
fn label_for(column: &str) -> String {
    let name = clean_name(column);
    if name == field_name(column) && words(&name).to_lowercase() != column.trim().to_lowercase() { column.trim().to_string() } else { words(&name) }
}

/// A field for a column that fills none, as the person is offered it: its name in the model's words, and its kind.
pub fn offered(column: &Column) -> Value {
    json!({ "column": column.name, "label": label_for(&column.name), "kind": column.kind, "choices": column.choices })
}

impl Engine<'_> {
    /// The types a file fits among those the person may import into: each with its create action and how many of the
    /// file's columns fill its fields, as [`fills`] matches them, best first. A type fits when at least half of the
    /// columns match, or its title's and two more do, and at least two do unless the file has only one: a name and one
    /// other column in a file of many say nothing of what it holds, as a list of patients has a name and a price. A file
    /// named for a type, such as `leads_2026-12-21.csv`, `Interessenten.xlsx` or one of its aliases, fits it first, even
    /// when no column matches: the person says which column is which.
    pub(crate) fn fits(&self, importable: &[(String, String)], columns: &[Column], file: &str) -> Vec<Value> {
        let mut out: Vec<(usize, Value)> = Vec::new();
        for (ty, action_name) in importable {
            let t = &self.compiled.ontology.object_types[ty];
            let matched = fills(&self.compiled.ontology, ty, action_name, columns);
            let titled = matched.iter().any(|f| f.field == t.title);
            let by_name = named_for(file, ty, &t.aliases);
            let headers = columns;
            let enough = if headers.len() == 1 { matched.len() == 1 } else { matched.len() >= 2 && ((titled && matched.len() >= 3) || matched.len() * 2 >= headers.len()) };
            if enough || by_name {
                let score = matched.len() + if by_name { 1000 } else { 0 } + if titled { 1 } else { 0 };
                out.push((score, json!({ "type": ty, "action": action_name, "matched": matched.len() })));
            }
        }
        out.sort_by(|a, b| b.0.cmp(&a.0));
        out.into_iter().map(|(_, v)| v).collect()
    }

    /// The levels a person may give a type they make: none above their own, so they can read what they import.
    fn levels_for(&self, actor: &Actor) -> Vec<String> {
        self.compiled.ontology.levels.iter().take(actor.clearance.level + 1).cloned().collect()
    }

    /// Sepia's draft of a new type for a file, as the person dropping it may see it.
    /// `may_word` is whether the model set for drafting may be asked at all: a spreadsheet's column names may go to it, and
    /// a PDF's labels only when it's cleared for the document.
    pub(crate) fn draft_type(&mut self, actor: &Actor, file: &str, table: &Table, reading: Reading<'_>, may_word: bool) -> Result<Value, Refusal> {
        let columns = profile(table, reading);
        let ty = free_name(&type_name(file), |t| self.compiled.ontology.object_types.contains_key(t));
        let levels = self.levels_for(actor);
        let level = levels.get(1).or(levels.first()).cloned().unwrap_or_default();
        // The title: the first short text that's in every row, and unique if one is.
        let texts: Vec<&Column> = columns.iter().filter(|c| c.kind == "string").collect();
        let full = |c: &&&Column| c.filled == table.rows.len();
        let title = texts
            .iter()
            .find(|c| full(c) && c.distinct == c.filled)
            .or_else(|| texts.iter().find(|c| full(c)))
            .or_else(|| texts.first())
            .map(|c| c.name.clone());
        let mut fields: Vec<Value> = Vec::new();
        let mut taken = BTreeSet::new();
        for c in &columns {
            // In the model's words where the lists know the column's, and as the file has it where they don't.
            let clean = clean_name(&c.name);
            let mut name = if taken.contains(&clean) { field_name(&c.name) } else { clean };
            while !taken.insert(name.clone()) {
                name.push_str("_2");
            }
            let label = if name == field_name(&c.name) { c.name.trim().to_string() } else { words(&name) };
            fields.push(json!({
                "column": c.name,
                "name": name,
                "label": label,
                "kind": c.kind,
                "title": title.as_deref() == Some(c.name.as_str()),
                "meaning": "",
                "examples": c.examples,
                "choices": c.choices,
                "filled": c.filled,
            }));
        }
        let suggestions = self.suggested_links(actor, table, &columns, title.as_deref())?;
        let mut link_types: Vec<String> = self.compiled.ontology.object_types.keys().filter(|t| self.can_read_type(actor, t)).cloned().collect();
        link_types.sort();
        let mut draft = json!({
            "type": ty,
            // The file's own word for it, where the type's name can't be written in its letters.
            "label": Some(called(file)).filter(|c| !c.is_ascii() && pascal(c) == ty),
            "meaning": "",
            "level": level,
            "levels": levels,
            "fields": fields,
            "suggestions": suggestions,
            "link_types": link_types,
            "worded_by": "sepia",
        });
        if may_word {
            self.word_with_a_model(actor, &columns, &mut draft);
        }
        Ok(draft)
    }

    /// Links a file's columns suggest: a column named like a type the person may read, or one whose values are titles
    /// of that type's records, as `query` finds them for the person.
    fn suggested_links(&mut self, actor: &Actor, table: &Table, columns: &[Column], title: Option<&str>) -> Result<Vec<Value>, Refusal> {
        let readable: Vec<String> = self.compiled.ontology.object_types.keys().filter(|t| self.can_read_type(actor, t)).cloned().collect();
        let candidates: Vec<&Column> = columns.iter().filter(|c| matches!(c.kind.as_str(), "string" | "enum") && Some(c.name.as_str()) != title && c.distinct >= 1).collect();
        let mut out: Vec<Value> = Vec::new();
        let mut linked: BTreeSet<String> = BTreeSet::new();
        // By name: a column called `Client` or `client_id` names a Client.
        for c in &candidates {
            let said = squashed(&c.name);
            let said = said.trim_end_matches("id").trim_end_matches("name");
            let named = readable.iter().find(|ty| {
                let t = &self.compiled.ontology.object_types[*ty];
                squashed(ty) == said || t.aliases.iter().any(|a| squashed(a) == said)
            });
            if let Some(ty) = named {
                out.push(json!({ "column": c.name, "to": ty, "by": "name" }));
                linked.insert(c.name.clone());
            }
        }
        // By value: most of the column's values are the titles of another type's records, as the person may read them.
        let by_value: Vec<(&Column, Vec<String>)> = candidates
            .iter()
            .filter(|c| !linked.contains(&c.name) && c.distinct >= 2)
            .map(|c| (*c, distinct_values(table, &c.name, MOST_LOOKED_UP)))
            .collect();
        if by_value.is_empty() {
            return Ok(out);
        }
        let mut all: Vec<String> = by_value.iter().flat_map(|(_, v)| v.iter().cloned()).collect();
        all.sort();
        all.dedup();
        let list = all.iter().map(|v| quoted(v)).collect::<Vec<_>>().join(", ");
        let mut best: BTreeMap<String, (usize, String)> = BTreeMap::new();
        for ty in readable.iter().take(MOST_TYPES_COMPARED) {
            let t = &self.compiled.ontology.object_types[ty];
            if t.properties.get(&t.title).is_none_or(|p| p.ty != "string") {
                continue;
            }
            let title = t.title.clone();
            let found = self.call(actor, "query", &json!({ "type": ty, "filter": format!("{title} in [{list}]"), "fields": [title], "limit": 200 }));
            if found.get("error").is_some() {
                continue;
            }
            let titles: BTreeSet<String> = found["records"].as_array().into_iter().flatten().filter_map(|r| r["title"].as_str().map(str::to_string)).collect();
            for (c, values) in &by_value {
                let matched = values.iter().filter(|v| titles.contains(*v)).count();
                // Most of them, and at least two, so a column of a few common words doesn't look like a link.
                if matched >= 2 && matched * 10 >= values.len() * 6 && best.get(&c.name).is_none_or(|(m, _)| matched > *m) {
                    best.insert(c.name.clone(), (matched, ty.clone()));
                }
            }
        }
        for (column, (matched, ty)) in best {
            out.push(json!({ "column": column, "to": ty, "by": "values", "matched": matched }));
        }
        Ok(out)
    }

    /// What a file fills of a type its create action makes: the columns Sepia matches itself, then, if a model is set
    /// for modelling, what it adds where Sepia found nothing, and what each value of a list means among the field's.
    pub(crate) fn matched(&mut self, actor: &Actor, ty: &str, action: &str, table: &Table, columns: &[Column]) -> Matched {
        let compiled = self.compiled;
        let ontology = &compiled.ontology;
        let mut found = fills(ontology, ty, action, columns);
        let lists = |found: &[Fill]| -> BTreeMap<String, BTreeMap<String, Option<String>>> {
            let all = slots(ontology, ty, action);
            found
                .iter()
                .filter_map(|f| all.iter().find(|s| s.name == f.field && s.ty == "enum").map(|s| (f.field.clone(), value_map(table, &f.column, s.values))))
                .collect()
        };
        let mut values = lists(&found);
        let gaps: BTreeMap<String, Vec<String>> =
            values.iter().map(|(field, map)| (field.clone(), map.iter().filter(|(_, v)| v.is_none()).map(|(k, _)| k.clone()).collect::<Vec<_>>())).filter(|(_, left)| !left.is_empty()).collect();
        let (more, said) = self.fill_with_a_model(actor, ty, action, columns, &found, &gaps);
        if !more.is_empty() {
            found.extend(more);
            for (field, map) in lists(&found) {
                values.entry(field).or_insert(map);
            }
        }
        for (field, meant) in said {
            if let Some(map) = values.get_mut(&field) {
                for (value, to) in meant {
                    if let Some(slot) = map.get_mut(&value).filter(|now| now.is_none()) {
                        *slot = Some(to);
                    }
                }
            }
        }
        Matched { fills: found, values }
    }

    /// Asks the model set for modelling, if one is set, which of the types the person may import into a file is for,
    /// when neither its name nor its columns said, such as one in a language the lists don't know. It's sent
    /// the columns' names and those types' names, and nothing else whatever it's cleared for: no cell, no meaning, and
    /// not what the file is called. Only one of those types is ever taken from what it says, and the person sees the
    /// check before anything is made. A model that fails, or says none, changes nothing.
    pub(crate) fn type_with_a_model(&mut self, actor: &Actor, importable: &[(String, String)], columns: &[Column]) -> Option<Value> {
        let headers: Vec<&str> = columns.iter().filter(|c| c.filled > 0).map(|c| c.name.as_str()).collect();
        let types: BTreeSet<&str> = importable.iter().map(|(ty, _)| ty.as_str()).collect();
        if headers.is_empty() || types.is_empty() {
            return None;
        }
        let levels = self.compiled.ontology.levels.clone();
        let endpoint = sepia_gateway::for_job(&mut self.client, &levels, "modelling").ok().flatten()?;
        let messages = vec![
            json!({ "role": "system", "content": "You help a firm bring a spreadsheet into Sepia. You're given its columns' names, in any language, and the names of the types of record it could become. Say which one type each of its rows is, going by all the columns together, and say none when no type clearly is. Answer with JSON only: {\"type\": \"<one of the types>\"} or {\"type\": null}." }),
            json!({ "role": "user", "content": json!({ "columns": headers, "types": types }).to_string() }),
        ];
        let purpose = Purpose { job: "modelling".to_string(), actor_id: Some(actor.id.clone()), session_id: None, level_cap: Some(endpoint.highest_level as i32) };
        let key = format!("type\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}", actor.id, endpoint.name, endpoint.url, endpoint.model, json!(messages));
        let said = match worded(&key) {
            Some(said) => said,
            None => {
                let reply = crate::llm::chat(&mut self.client, &purpose, &endpoint, &messages, &[]).ok()?;
                let said = reply.content.as_deref().and_then(json_in)?;
                keep_worded(key, &said);
                said
            }
        };
        let (ty, action) = importable.iter().find(|(ty, _)| said["type"] == ty.as_str())?;
        Some(json!({ "type": ty, "action": action, "matched": 0, "by": "model" }))
    }

    /// Asks the model set for modelling, if one is set, which of the file's columns Sepia matched to nothing fill which
    /// of the fields nothing fills, and, only when it's cleared for all the person is, what the values of a list Sepia
    /// found no meaning for mean. What it says is checked: a column only to a field its cells can be read into, a
    /// value only to one the field allows. A model that fails or answers badly changes nothing.
    fn fill_with_a_model(&mut self, actor: &Actor, ty: &str, action: &str, columns: &[Column], found: &[Fill], gaps: &BTreeMap<String, Vec<String>>) -> (Vec<Fill>, BTreeMap<String, BTreeMap<String, String>>) {
        let nothing = (Vec::new(), BTreeMap::new());
        let compiled = self.compiled;
        let all = slots(&compiled.ontology, ty, action);
        let free: Vec<&Slot<'_>> = all.iter().filter(|s| !found.iter().any(|f| f.field == s.name)).collect();
        let left: Vec<&Column> = columns.iter().filter(|c| c.kind != "none" && c.filled > 0 && !found.iter().any(|f| f.column == c.name)).collect();
        let columns_to_ask = !free.is_empty() && !left.is_empty();
        if !columns_to_ask && gaps.is_empty() {
            return nothing;
        }
        let levels = compiled.ontology.levels.clone();
        let Ok(Some(endpoint)) = sepia_gateway::for_job(&mut self.client, &levels, "modelling") else { return nothing };
        let cleared = Need { level: endpoint.highest_level, compartments: endpoint.compartments.iter().cloned().collect() };
        let may_see_values = cleared.covers(&actor.clearance);
        if !columns_to_ask && !may_see_values {
            return nothing;
        }
        let fields: Vec<Value> = all
            .iter()
            .filter(|s| free.iter().any(|f| f.name == s.name) || gaps.contains_key(s.name))
            .map(|s| {
                let mut one = json!({ "field": s.name, "kind": if s.record { "record" } else { s.ty }, "meaning": s.meaning });
                if s.ty == "enum" {
                    one["values"] = json!(s.values);
                }
                one
            })
            .collect();
        let t = &compiled.ontology.object_types[ty];
        let no_columns: Vec<&Column> = Vec::new();
        let asked = asked_to_fill(ty, &t.meaning, &fields, if columns_to_ask { &left } else { &no_columns }, gaps, may_see_values);
        let messages = vec![
            json!({ "role": "system", "content": "You help a firm bring a spreadsheet into Sepia, as records of a type. Some of its columns weren't matched to the type's fields. Match a column to a field only when it holds the same thing, in any language, and leave it out when unsure. If you're given values from the file, say for each which of its field's values it means, and leave out any that mean none clearly. Answer with JSON only: {\"columns\": {\"<column>\": \"<field>\"}, \"values\": {\"<field>\": {\"<value from the file>\": \"<one of the field's values>\"}}}." }),
            json!({ "role": "user", "content": asked.to_string() }),
        ];
        let purpose = Purpose { job: "modelling".to_string(), actor_id: Some(actor.id.clone()), session_id: None, level_cap: Some(endpoint.highest_level as i32) };
        let key = format!("fill\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}", actor.id, endpoint.name, endpoint.url, endpoint.model, json!(messages));
        let said = match worded(&key) {
            Some(said) => said,
            None => {
                let Ok(reply) = crate::llm::chat(&mut self.client, &purpose, &endpoint, &messages, &[]) else { return nothing };
                let Some(said) = reply.content.as_deref().and_then(json_in) else { return nothing };
                keep_worded(key, &said);
                said
            }
        };
        let mut more: Vec<Fill> = Vec::new();
        if columns_to_ask {
            for (column, field) in said["columns"].as_object().into_iter().flatten() {
                let (Some(c), Some(field)) = (left.iter().find(|c| c.name == *column), field.as_str()) else { continue };
                let Some(slot) = free.iter().find(|s| s.name == field) else { continue };
                if kind_fits(c, slot.ty, slot.record) && !more.iter().any(|f| f.field == field || f.column == c.name) {
                    more.push(Fill { column: c.name.clone(), field: field.to_string(), taken: slot.taken });
                }
            }
        }
        let mut values: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        if may_see_values {
            for (field, meant) in said["values"].as_object().into_iter().flatten() {
                let (Some(asked), Some(slot)) = (gaps.get(field), all.iter().find(|s| s.name == field)) else { continue };
                for (value, to) in meant.as_object().into_iter().flatten() {
                    if let Some(to) = to.as_str().filter(|to| slot.values.iter().any(|v| v == to)).filter(|_| asked.contains(value)) {
                        values.entry(field.clone()).or_default().insert(value.clone(), to.to_string());
                    }
                }
            }
        }
        (more, values)
    }

    /// Asks the model set for drafting to word the type and its fields, if one is set. It's sent each column's name
    /// and shape, and values only when it's cleared for all the person is. What it says only replaces the words: the
    /// kinds, the links and who may read the type stay Sepia's, as the cells said them. A model that fails or answers
    /// badly changes nothing.
    fn word_with_a_model(&mut self, actor: &Actor, columns: &[Column], draft: &mut Value) {
        let levels = self.compiled.ontology.levels.clone();
        let Ok(Some(endpoint)) = sepia_gateway::for_job(&mut self.client, &levels, "modelling") else { return };
        let cleared = Need { level: endpoint.highest_level, compartments: endpoint.compartments.iter().cloned().collect() };
        let may_see_values = cleared.covers(&actor.clearance);
        let described: Vec<Value> = columns
            .iter()
            .filter(|c| c.kind != "none")
            .map(|c| {
                let mut one = c.for_a_model();
                if may_see_values {
                    one["examples"] = json!(c.examples);
                }
                one
            })
            .collect();
        let asked = json!({ "type": draft["type"], "columns": described });
        let messages = vec![
            json!({ "role": "system", "content": "You help a firm keep its records in Sepia. A spreadsheet's columns are becoming a new type of record. Say in plain English what one record of the type is, and what each column holds, each in one short sentence. Give each column a short label in words. Answer with JSON only: {\"meaning\": \"...\", \"fields\": {\"<column>\": {\"label\": \"...\", \"meaning\": \"...\"}}}." }),
            json!({ "role": "user", "content": asked.to_string() }),
        ];
        let purpose = Purpose { job: "modelling".to_string(), actor_id: Some(actor.id.clone()), session_id: None, level_cap: Some(endpoint.highest_level as i32) };
        let key = format!("{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}", actor.id, endpoint.name, endpoint.url, endpoint.model, json!(messages));
        let said = match worded(&key) {
            Some(said) => said,
            None => {
                let Ok(reply) = crate::llm::chat(&mut self.client, &purpose, &endpoint, &messages, &[]) else { return };
                let Some(said) = reply.content.as_deref().and_then(json_in) else { return };
                keep_worded(key, &said);
                said
            }
        };
        let plain = |v: &Value, most: usize| v.as_str().map(str::trim).filter(|s| !s.is_empty() && s.chars().count() <= most && !s.contains(['\n', '`'])).map(str::to_string);
        let mut worded = false;
        if let Some(meaning) = plain(&said["meaning"], 300) {
            draft["meaning"] = json!(meaning);
            worded = true;
        }
        for field in draft["fields"].as_array_mut().into_iter().flatten() {
            let column = field["column"].as_str().unwrap_or_default().to_string();
            let given = &said["fields"][&column];
            if let Some(meaning) = plain(&given["meaning"], 300) {
                field["meaning"] = json!(meaning);
                worded = true;
            }
            // A header in the firm's own language stays as they wrote it: only one the lists read as English, or a code,
            // is worded.
            let theirs = !column.is_ascii() || lexicon::find(Part::Fields, &column, true).is_some();
            if let Some(label) = plain(&given["label"], 60).filter(|l| !theirs && !field_name(l).is_empty()) {
                field["label"] = json!(label);
            }
        }
        if worded {
            draft["worded_by"] = json!("model");
        }
    }
}

/// How long the drafting model's wording of a file is kept: planning a file and then drafting its type ask the model the
/// same, and a hosted one can take half a minute to answer.
const WORDED_FOR: Duration = Duration::from_secs(600);

/// The most wordings kept at once.
const MOST_WORDED: usize = 16;

/// What the drafting model said, by who asked, which model, and exactly what it was sent. Only the same person sending
/// the same columns to the same model gets it back, so it says nothing they wouldn't have been told again.
static WORDED: Mutex<Vec<(Instant, String, Value)>> = Mutex::new(Vec::new());

fn worded(key: &str) -> Option<Value> {
    let mut kept = WORDED.lock().ok()?;
    kept.retain(|(at, _, _)| at.elapsed() < WORDED_FOR);
    kept.iter().find(|(_, k, _)| k == key).map(|(_, _, said)| said.clone())
}

fn keep_worded(key: String, said: &Value) {
    let Ok(mut kept) = WORDED.lock() else { return };
    kept.retain(|(at, k, _)| at.elapsed() < WORDED_FOR && *k != key);
    if kept.len() >= MOST_WORDED {
        kept.remove(0);
    }
    kept.push((Instant::now(), key, said.clone()));
}

/// The JSON object in a model's answer, which may come wrapped in words or a code fence.
pub(crate) fn json_in(text: &str) -> Option<Value> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    serde_json::from_str(text.get(start..=end)?).ok().filter(Value::is_object)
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

/// A field as the person left it in the draft: its column, its name in words, its kind, and for a link, its type.
struct Given {
    column: String,
    name: String,
    label: String,
    kind: String,
    to: Option<String>,
    choices: Vec<String>,
    meaning: Option<String>,
    title: bool,
    /// What people read, kept as the field's alias when its name can't say it.
    alias: Option<String>,
}

/// The aliases a type's members have, in lower case, since one may point at only one of them.
fn aliases_of(engine: &Engine<'_>, ty: &str) -> BTreeSet<String> {
    let Some(t) = engine.compiled.ontology.object_types.get(ty) else { return BTreeSet::new() };
    let members = t.properties.values().map(|p| &p.aliases).chain(t.links.values().map(|l| &l.aliases)).chain(t.functions.values().map(|f| &f.aliases));
    let rest = t.rules.values().map(|r| &r.aliases).chain(t.actions.values().map(|a| &a.aliases));
    members.chain(rest).flatten().map(|a| a.to_lowercase()).collect()
}

fn given_fields(fields: &Value, members: &BTreeSet<String>, mut aliases: BTreeSet<String>) -> Result<Vec<Given>, Refusal> {
    let list = fields.as_array().ok_or_else(|| refused("bad_fields", "Say which fields to add.", "Give `fields`, each with the `column` it comes from and its `kind`."))?;
    let mut taken = members.clone();
    let mut out = Vec::new();
    for f in list {
        let column = f["column"].as_str().unwrap_or_default().to_string();
        let kind = f["kind"].as_str().unwrap_or("string").to_string();
        if kind == "none" {
            continue;
        }
        if !KINDS.contains(&kind.as_str()) && kind != "link" {
            return Err(refused("bad_kind", format!("`{kind}` isn't a kind of field."), format!("Give one of: {}, or link.", KINDS.join(", "))));
        }
        let label = f["label"].as_str().map(str::trim).filter(|l| !l.is_empty()).unwrap_or(column.trim());
        let label = crate::text::clean(label);
        let mut name = field_name(&label);
        while !taken.insert(name.clone()) {
            name.push_str("_2");
        }
        let choices: Vec<String> = f["choices"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        if kind == "enum" && choices.iter().map(|c| value_name(c)).collect::<BTreeSet<_>>().len() != choices.len() {
            return Err(refused("bad_choices", format!("{label} is one of a list, but its values aren't."), "Make it text instead."));
        }
        if kind == "enum" && (choices.is_empty() || choices.iter().any(|c| !value_name(c).starts_with(|ch: char| ch.is_ascii_alphabetic()))) {
            return Err(refused("bad_choices", format!("{label} is one of a list, but its values can't be named."), "Make it text instead."));
        }
        let to = f["to"].as_str().map(str::to_string);
        if kind == "link" && to.is_none() {
            return Err(refused("bad_link", format!("Say which type {label} links to."), "Give `to`, a type you may read."));
        }
        let meaning = f["meaning"].as_str().map(str::trim).filter(|m| !m.is_empty() && m.chars().count() <= 300).map(str::to_string);
        let alias = Some(label.clone()).filter(|l| words(&name).to_lowercase() != l.to_lowercase() && aliases.insert(l.to_lowercase()));
        out.push(Given { column, name, label, kind, to, choices, meaning, title: f["title"].as_bool().unwrap_or(false), alias });
    }
    if out.is_empty() {
        return Err(refused("no_fields", "There's no field to add.", "Keep at least one of the file's columns."));
    }
    Ok(out)
}

/// A field's property, as the ontology writes it.
fn property(g: &Given, owner: &str) -> Value {
    let (ty, search) = match g.kind.as_str() {
        "email" => ("string", Some("exact")),
        other => (other, None),
    };
    let meaning = g.meaning.clone().unwrap_or_else(|| format!("The {}'s {}.", words(&snake(&split_camel(owner))).to_lowercase(), g.label.to_lowercase()));
    let mut p = json!({ "type": ty, "meaning": meaning });
    if let Some(alias) = &g.alias {
        p["aliases"] = json!([alias]);
    }
    if let Some(s) = search {
        p["search"] = json!(s);
    }
    if g.kind == "enum" {
        let values: Map<String, Value> = g.choices.iter().map(|c| (value_name(c), json!(format!("{c}.")))).collect();
        p["values"] = Value::Object(values);
        // The words people wrote, where the values' names can't say them.
        let said: Vec<String> = g.choices.iter().filter(|c| words(&value_name(c)).to_lowercase() != c.to_lowercase()).map(|c| format!("{c} ({})", value_name(c))).collect();
        if !said.is_empty() {
            p["meaning"] = json!(format!("{}{VALUES_SAID}{}.", p["meaning"].as_str().unwrap_or_default(), said.join(", ")));
        }
    }
    // What says who a person is, or how to reach them, is blanked when they're erased (GDPR), so it's marked.
    let about_a_person = |text: &str| {
        matches!(meant(text), Some(("email" | "phone" | "fax" | "birthday" | "address" | "street" | "first_name" | "last_name", _))) || ["phone", "telef", "mobil", "handy"].iter().any(|w| text.to_lowercase().contains(w))
    };
    let personal = g.kind == "email" || about_a_person(&g.label) || about_a_person(&g.column);
    if personal {
        p["personal"] = json!(true);
    }
    p
}

/// The same field as an action's parameter.
fn param(g: &Given, p: &Value, required: bool) -> Value {
    let mut out = json!({ "type": p["type"], "required": required, "meaning": p["meaning"] });
    if g.kind == "enum" {
        out["values"] = json!(g.choices.iter().map(|c| value_name(c)).collect::<Vec<_>>());
    }
    out
}

/// Every name a type's members use, which a new one mustn't, and the inverses other types' links give it.
fn members_of(engine: &Engine<'_>, ty: &str) -> BTreeSet<String> {
    let ontology = &engine.compiled.ontology;
    let mut out = BTreeSet::new();
    if let Some(t) = ontology.object_types.get(ty) {
        out.extend(t.properties.keys().cloned());
        out.extend(t.links.keys().cloned());
        out.extend(t.functions.keys().cloned());
        out.extend(t.rules.keys().cloned());
        out.extend(t.actions.keys().cloned());
    }
    for other in ontology.object_types.values() {
        out.extend(other.links.values().filter(|l| l.to == ty).map(|l| l.inverse.clone()));
    }
    out.extend(RESERVED.iter().map(|r| r.to_string()));
    out
}

/// A new type from a dropped file, as the person left Sepia's draft, written out for a change that adds it: its name,
/// its definition as `add_types` takes it, and which column fills each of its create action's parameters. Who may read
/// it is the level they chose, written into the type before anyone approves it.
pub fn new_type(engine: &Engine<'_>, actor: &Actor, given: &Value) -> Result<(String, String, Value), Refusal> {
    let typed = crate::text::clean(given["type"].as_str().unwrap_or_default().trim());
    let ty = pascal(&typed);
    if ty.is_empty() || !ty.starts_with(|c: char| c.is_ascii_alphabetic()) || ty.len() > 60 {
        return Err(refused("bad_type", "Give the new type a name in words, starting with a letter.", "Such as Lead."));
    }
    if engine.compiled.ontology.object_types.contains_key(&ty) || ty == "Document" {
        return Err(refused("type_exists", format!("There's already a type called {ty}."), format!("Give the new one another name, or bring the file into {ty}.")));
    }
    let levels = engine.levels_for(actor);
    let level = given["level"].as_str().unwrap_or_default();
    if !levels.iter().any(|l| l == level) {
        return Err(refused("bad_level", format!("`{level}` isn't a level you can give a type."), format!("Choose one of: {}.", levels.join(", "))));
    }
    let fields = given_fields(&given["fields"], &RESERVED.iter().map(|r| r.to_string()).collect(), BTreeSet::new())?;
    for g in fields.iter().filter(|g| g.kind == "link") {
        let to = g.to.as_deref().unwrap_or_default();
        if !engine.can_read_type(actor, to) {
            return Err(refused("unknown_type", format!("There's no type `{to}` that you can read."), "Link to a type you may read, or keep the column as text."));
        }
    }
    let title = fields
        .iter()
        .find(|g| g.title && matches!(g.kind.as_str(), "string" | "email"))
        .or_else(|| fields.iter().find(|g| g.kind == "string"))
        .or_else(|| fields.iter().find(|g| g.kind == "email"))
        .ok_or_else(|| refused("needs_a_title", "A new type needs a field of text that names each record, such as a name.", "Make one of its fields text."))?;
    // What people read, when the type's name can't say it: an alias, which no other type may have.
    let taken = |alias: &str| engine.compiled.model["catalog"].as_array().into_iter().flatten().any(|e| e["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(alias)) || e["aliases"].as_array().into_iter().flatten().any(|a| a.as_str().is_some_and(|a| a.to_lowercase() == alias.to_lowercase())));
    // A draft sent back as it came gives the name and its label apart.
    let label = crate::text::clean(given["label"].as_str().unwrap_or_default().trim());
    let typed = if typed.is_ascii() && type_label(&ty, std::slice::from_ref(&label)).is_some() { label } else { typed };
    let alias = Some(typed).filter(|t| !t.is_ascii() && !taken(t));
    let one = alias.clone().unwrap_or_else(|| words(&snake(&split_camel(&ty)))).to_lowercase();
    let meaning = given["meaning"].as_str().map(str::trim).filter(|m| !m.is_empty() && m.chars().count() <= 300).map(str::to_string).unwrap_or_else(|| format!("A {one} the firm keeps track of in Sepia."));

    let (mut properties, mut links, mut new_params, mut edit_params) = (Map::new(), Map::new(), Map::new(), Map::new());
    let (mut set, mut link_set, mut edit_set, mut columns) = (Map::new(), Map::new(), Map::new(), Map::new());
    for g in &fields {
        columns.insert(g.name.clone(), json!(g.column));
        if g.kind == "link" {
            let to = g.to.clone().unwrap_or_default();
            let taken = members_of(engine, &to);
            let mut inverse = snake(&plural_words(&ty));
            if taken.contains(&inverse) {
                inverse = format!("{inverse}_by_{}", g.name);
            }
            while taken.contains(&inverse) {
                inverse.push_str("_2");
            }
            let to_words = words(&snake(&split_camel(&to))).to_lowercase();
            let link_meaning = g.meaning.clone().unwrap_or_else(|| format!("The {to_words} the {one} names in {}.", g.label));
            let mut link = json!({ "to": to, "cardinality": "one", "inverse": inverse, "meaning": link_meaning });
            if let Some(alias) = &g.alias {
                link["aliases"] = json!([alias]);
            }
            links.insert(g.name.clone(), link);
            new_params.insert(g.name.clone(), json!({ "type": to, "required": false, "meaning": link_meaning }));
            link_set.insert(g.name.clone(), json!(format!("params.{}", g.name)));
            continue;
        }
        let mut p = property(g, &ty);
        let is_title = g.name == title.name;
        if is_title {
            p["required"] = json!(true);
            p["search"] = json!("semantic");
        }
        new_params.insert(g.name.clone(), param(g, &p, is_title));
        edit_params.insert(g.name.clone(), param(g, &p, false));
        set.insert(g.name.clone(), json!(format!("params.{}", g.name)));
        edit_set.insert(g.name.clone(), json!(format!("params.{n} != null ? params.{n} : {n}", n = g.name)));
        properties.insert(g.name.clone(), p);
    }
    let key_properties: Vec<String> = fields.iter().filter(|g| g.name != title.name && !matches!(g.kind.as_str(), "link" | "text")).take(4).map(|g| g.name.clone()).collect();
    let mut create = json!({ "create": ty, "set": set });
    if !link_set.is_empty() {
        create["link"] = Value::Object(link_set);
    }
    let mut definition = json!({
        "meaning": meaning,
        "title": title.name,
        "key_properties": key_properties,
        "properties": properties,
        "actions": {
            "new": {
                "meaning": format!("Start keeping track of a {one}."),
                "use_when": format!("There's a {one} to keep track of."),
                "context": [],
                "target": "none",
                "params": new_params,
                "effects": [create],
                "undo": "irreversible",
            },
            "edit": {
                "meaning": format!("Change a {one}. What isn't given stays as it is."),
                "use_when": format!("What we know about a {one} has changed."),
                "context": [title.name],
                "params": edit_params,
                "effects": [{ "set": edit_set }],
                "undo": "irreversible",
            },
        },
        "security": {
            "read": { "level": level },
            "actions": { "new": { "run": { "level": level }, "eyes": 0 }, "edit": { "run": { "level": level }, "eyes": 0 } },
        },
    });
    if let Some(alias) = alias {
        definition["aliases"] = json!([alias]);
    }
    if !links.is_empty() {
        definition["links"] = Value::Object(links);
    }
    // JSON is YAML too, so the change takes the type as it's written here.
    let add = json!({ ty.clone(): definition }).to_string();
    Ok((ty, add, Value::Object(columns)))
}

/// New fields for a type a file is going into, as the worker's `--add-fields` takes them: each a property of the type
/// and an optional parameter of its create action, which sets it, so importing can fill it. Only someone who may read
/// the type and run that action is let add them, and only kinds that hold a value, not links.
///
/// A field the type has already, but its create action doesn't take, such as a lead's stage, is given as `field` (PR
/// 132): the action takes it as an optional parameter, and sets it from it when it's given and as it did before when it
/// isn't, so a file can fill it and nothing else changes.
pub fn new_fields(engine: &Engine<'_>, actor: &Actor, given: &Value) -> Result<(String, Value, Value), Refusal> {
    let list = given["fields"].as_array().cloned().unwrap_or_default();
    let (had, fresh): (Vec<Value>, Vec<Value>) = list.into_iter().partition(|f| f.get("field").is_some_and(|x| !x.is_null()));
    if had.is_empty() {
        return add_new_fields(engine, actor, given);
    }
    let mut only_fresh = given.clone();
    only_fresh["fields"] = json!(fresh);
    let (ty, mut add, mut columns) = if fresh.is_empty() {
        let (ty, action) = may_add_fields(engine, actor, given)?;
        (ty.clone(), json!({ "type": ty, "action": action, "properties": {}, "params": {}, "set": {} }), json!({}))
    } else {
        add_new_fields(engine, actor, &only_fresh)?
    };
    let action_name = add["action"].as_str().unwrap_or_default().to_string();
    let t = &engine.compiled.ontology.object_types[&ty];
    let action = &t.actions[&action_name];
    let before = action.effects.iter().find_map(|e| match e {
        sepia_ontology::model::Effect::Create { ty: made, set, .. } if *made == ty => Some(set),
        _ => None,
    });
    for f in &had {
        let field = f["field"].as_str().unwrap_or_default();
        let column = f["column"].as_str().unwrap_or_default();
        let Some(p) = t.properties.get(field) else {
            return Err(refused("unknown_field", format!("{ty} has no field `{field}`."), "Give one of its fields, or add the column as a new field."));
        };
        if action.params.contains_key(field) {
            return Err(refused("already_taken", format!("`{action_name}` takes {field} already."), "Map the column to it, and import."));
        }
        if !READ_INTO.contains(&p.ty.as_str()) {
            return Err(refused("bad_kind", format!("{} can't be filled from a file.", words(field)), "Leave the column out, and fill it in Sepia afterwards."));
        }
        let mut param = json!({ "type": p.ty, "required": false, "meaning": p.meaning });
        if p.ty == "enum" {
            param["values"] = json!(p.values);
        }
        let set = match before.and_then(|s| s.get(field)) {
            Some(old) => format!("params.{field} != null ? params.{field} : ({old})"),
            None => format!("params.{field}"),
        };
        add["params"][field] = param;
        add["set"][field] = json!(set);
        columns[field] = json!(column);
    }
    Ok((ty, add, columns))
}

/// The type and its create action fields may be added for, if the person may add them.
fn may_add_fields(engine: &Engine<'_>, actor: &Actor, given: &Value) -> Result<(String, String), Refusal> {
    let ty = given["type"].as_str().unwrap_or_default().to_string();
    if !engine.can_read_type(actor, &ty) {
        return Err(refused("unknown_type", format!("There's no type `{ty}` that you can read."), "Give one of the types the import lists without a file."));
    }
    if !engine.owned.contains(&ty) {
        return Err(refused("not_owned", format!("{ty} is filled from a source, so fields can't be added to it from a file."), "Add the column to the source instead."));
    }
    let action = given["action"].as_str().unwrap_or_default().to_string();
    if !engine.importable(actor).iter().any(|(t, a)| *t == ty && *a == action) {
        return Err(refused("cant_make", format!("You can't make a {ty} with `{action}`, so fields can't be added to it."), "Give the type's create action that you may run."));
    }
    Ok((ty, action))
}

/// Fields the type doesn't have yet, from columns, as [`new_fields`] adds them.
fn add_new_fields(engine: &Engine<'_>, actor: &Actor, given: &Value) -> Result<(String, Value, Value), Refusal> {
    let (ty, action) = may_add_fields(engine, actor, given)?;
    let fields = given_fields(&given["fields"], &members_of(engine, &ty), aliases_of(engine, &ty))?;
    if fields.iter().any(|g| g.kind == "link") {
        return Err(refused("bad_kind", "A link can't be added from a file yet.", "Add it as text, or prompt a change for the link."));
    }
    let (mut properties, mut params, mut set, mut columns) = (Map::new(), Map::new(), Map::new(), Map::new());
    for g in &fields {
        let p = property(g, &ty);
        params.insert(g.name.clone(), param(g, &p, false));
        set.insert(g.name.clone(), json!(format!("params.{}", g.name)));
        properties.insert(g.name.clone(), p);
        columns.insert(g.name.clone(), json!(g.column));
    }
    let add = json!({ "type": ty, "action": action, "properties": properties, "params": params, "set": set });
    Ok((ty, add, Value::Object(columns)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_type_is_named_from_what_was_typed_or_the_files_name() {
        assert_eq!(pascal("open lead"), "OpenLead");
        assert_eq!(pascal("SalesLead"), "SalesLead");
        assert_eq!(pascal("  Kunden-Übersicht "), "KundenUebersicht");
        assert_eq!(type_name("kiln batches.csv"), "KilnBatch");
        assert_eq!(type_name("leads.xlsx"), "Lead");
        assert_eq!(type_name("addresses.csv"), "Address");
        assert_eq!(field_name("E-Mail"), "e_mail");
        // Dates, numbers, a copy's mark and an export's words say nothing of what a file holds.
        assert_eq!(type_name("leads_2026-12-21.csv"), "Lead");
        assert_eq!(type_name("Orders export (3).xlsx"), "Order");
        assert_eq!(type_name("kilnmj3k batches.csv"), "Kilnmj3kBatch", "a word with letters in it stays, numbers and all");
        assert_eq!(type_name("Kunden.xlsx"), "Customer", "a German word the lists know is the model's English one");
        assert_eq!(type_name("Kundenliste_final.xlsx"), "Customer");
        assert_eq!(type_name("2026-12-21.csv"), "Record");
        // A name a type has already is the type the file brings in, never a number while a word will do.
        assert_eq!(free_name("Order", |t| t == "Order"), "ImportedOrder");
        assert_eq!(free_name("Order", |t| t == "Order" || t == "ImportedOrder"), "ImportedOrder2");
        assert_eq!(free_name("Lead", |_| false), "Lead");
        assert_eq!(called("leads_2026-12-21.csv"), "Leads");
        assert_eq!(called("Orders export (3).xlsx"), "Orders");
    }

    #[test]
    fn names_are_ascii_and_people_read_the_words_they_wrote() {
        for (header, name) in [("Teléfono", "telefono"), ("Société", "societe"), ("Дата создания", "data_sozdaniya"), ("Größe", "groesse"), ("Şehir", "sehir"), ("Τηλέφωνο", "tilefono")] {
            assert_eq!(field_name(header), name);
        }
        // Chinese has no spelling, so its name is a neutral one, always the same for the same words.
        let company = field_name("公司");
        assert!(company.starts_with("field_") && company.is_ascii() && company == field_name("公司 ") && company != field_name("电话"), "{company}");
        assert_eq!(field_name("型号 A"), field_name("型号 a"), "never only the part that's in Latin letters");
        assert_ne!(field_name("型号 A"), "a");
        assert_eq!(label_of(&company, &["Firm".into(), "公司".into()]), Some("公司"));
        assert_eq!(label_of("telefono", &["Teléfono".into()]), Some("Teléfono"));
        assert_eq!(label_of("telefono_2", &["Teléfono".into()]), Some("Teléfono"));
        assert_eq!(label_of("phone", &["Teléfono".into()]), None, "another word for it isn't what it's called");
        assert_eq!(pascal("客户").len(), "Record".len() + 6);
        assert_eq!(pascal("Клиенты"), "Klienty");
        assert_eq!(pascal("Señal de tráfico"), "SenalDeTrafico");
        assert_eq!(type_label("Klienty", &["Клиенты".into()]), Some("Клиенты"));
        assert_eq!(type_label("SalesOrder", &["sales-order".into()]), None);
        assert_eq!((called("клиенты_2026.csv"), type_name("клиенты_2026.csv")), ("Клиенты".to_string(), "Klienty".to_string()));
        assert_eq!((called("客户.xlsx"), type_name("客户.xlsx")), ("客户".to_string(), pascal("客户")));
        let values = [value_name("Новый"), value_name("进行中"), value_name("Open")];
        let meaning = format!("The job's state. Its values: Новый ({}), 进行中 ({}).", values[0], values[1]);
        assert_eq!(value_labels(&meaning, &values), BTreeMap::from([(values[0].clone(), "Новый".to_string()), (values[1].clone(), "进行中".to_string())]));
    }

    #[test]
    fn long_numbers_phones_and_codes_are_text_and_counts_are_numbers() {
        let cell = |t: &str| Cell::Text(t.to_string());
        let kind = |name: &str, texts: &[&str]| {
            let cells: Vec<Cell> = texts.iter().map(|t| cell(t)).collect();
            kind_of(name, &cells.iter().collect::<Vec<_>>(), Reading::default())
        };
        assert_eq!(kind("Teléfono", &["+34600111222", "+34600111223"]), "string");
        assert_eq!(kind("Column 3", &["+34600111222", "+34600111223"]), "string");
        assert_eq!(kind("Телефон", &["79161234567", "79161234568"]), "string");
        assert_eq!(kind("Reference", &["12345678901234567890", "12345678901234567891"]), "string");
        assert_eq!(kind("Order number", &["1001", "1002"]), "string");
        assert_eq!(kind("Bestellnummer", &["1001", "1002"]), "string");
        assert_eq!(kind("Количество", &["10", "12"]), "integer");
        assert_eq!(kind("Employees", &["10", "12"]), "integer");
        assert_eq!(kind("When", &["11/03/2026", "11/14/2026"]), "date");
        assert_eq!(kind("Дата", &["3 ноября 2026", "14.11.2026"]), "date");
        assert_eq!(kind("状态", &["进行中", "完成", "进行中", "完成"]), "enum");
        // What stands for nothing doesn't change what a column is.
        let (_, columns) = read("a.csv", "Name,Amount,Joined\nAnn,10,2026-11-01\nBo,NA,-\nNull,N/A,0000-00-00\n");
        assert_eq!(columns.iter().map(|c| (c.kind.as_str(), c.filled)).collect::<Vec<_>>(), [("string", 3), ("integer", 2), ("date", 1)]);
    }

    #[test]
    fn a_leads_file_in_each_language_the_lists_know_goes_into_lead_by_its_columns() {
        let compiled = with_crm();
        for (file, header) in [
            ("clientes potenciales.csv", "Nombre completo;Empresa;Correo electrónico;Teléfono;Origen;Observaciones"),
            ("prospects.csv", "Nom complet;Société;Courriel;Téléphone;Provenance;Commentaires"),
            ("export.csv", "Nome e cognome;Ragione sociale;Indirizzo e-mail;Cellulare;Fonte;Osservazioni"),
            ("export.csv", "Nome completo;Razão social;Endereço de e-mail;Telemóvel;Origem;Observações"),
            ("export.csv", "Volledige naam;Bedrijfsnaam;E-mailadres;Telefoonnummer;Herkomst;Opmerkingen"),
            ("export.csv", "Imię i nazwisko;Nazwa firmy;Adres e-mail;Numer telefonu;Źródło;Uwagi"),
            ("лиды.csv", "ФИО;Компания;Электронная почта;Телефон;Источник;Комментарий"),
        ] {
            let (_, columns) = read(file, &format!("{header}\nAnn Lee;Acme;ann@acme.example;+34 600 111 222;Web;Hola\nBo Kim;Bolt;bo@bolt.example;+34 600 111 223;Web;\n"));
            let found = fills(&compiled.ontology, "Lead", "new", &columns);
            let got: Vec<&str> = found.iter().map(|f| f.field.as_str()).collect();
            assert_eq!(got, ["name", "company", "email", "phone", "source", "notes"], "{header}");
        }
        let lead = &compiled.ontology.object_types["Lead"].aliases;
        assert!(named_for("Clientes potenciales (2).xlsx", "Lead", lead) && named_for("лиды_2026.csv", "Lead", lead));
        let client = &compiled.ontology.object_types["Client"].aliases;
        assert!(!named_for("Clientes potenciales.xlsx", "Client", client) && named_for("Клиенты.xlsx", "Client", client));
        let stages: Vec<String> = compiled.ontology.object_types["Lead"].properties["stage"].values.clone();
        for (word, stage) in [("Nuevo", "new"), ("Contacté", "contacted"), ("Perso", "lost"), ("Новый", "new"), ("не интересно", "lost")] {
            assert_eq!(value_meant(word, &stages).as_deref(), Some(stage), "{word}");
        }
        assert_eq!(value_meant("no contactado", &stages), None, "not reached isn't reached");
    }

    #[test]
    fn a_new_field_that_says_who_a_person_is_is_marked_for_erasure_in_any_language() {
        for (label, personal) in [("Teléfono", true), ("Телефон", true), ("Date de naissance", true), ("Geburtstag", true), ("Dirección", true), ("Straße", true), ("Cognome", true), ("Phone 2", true), ("Prioridad", false), ("Betrag", false)] {
            let g = &given_fields(&json!([{ "column": label, "kind": "string" }]), &BTreeSet::new(), BTreeSet::new()).unwrap()[0];
            assert_eq!(property(g, "Lead")["personal"] == true, personal, "{label}");
        }
    }

    // The drop resolves into the right type. The tests compile CRM into a sample's model, as installing it
    // does, and match files against its types without a store: what Sepia finds without a model, and what a model may
    // be sent.

    use crate::sheets::Table;
    use std::path::Path;

    fn with_crm() -> sepia_ontology::Compiled {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let pack = sepia_schema::apps::read_pack(&repo.join("samples/apps/crm")).unwrap();
        let inputs = sepia_ontology::read_dir(&repo.join("samples/maritime/model")).unwrap();
        let installed = sepia_schema::apps::install(&inputs.ontology, inputs.bindings.as_deref().unwrap(), &pack, &json!({}), &[]).unwrap();
        sepia_ontology::compile_full(&sepia_ontology::Inputs { ontology: installed.ontology, bindings: Some(installed.bindings), connectors: inputs.connectors })
            .unwrap_or_else(|o| panic!("CRM in maritime doesn't compile: {:#?}", o.errors))
    }

    fn read(name: &str, csv: &str) -> (Table, Vec<Column>) {
        let table = crate::sheets::read(name, csv.as_bytes(), &crate::sheets::How::default()).unwrap();
        let reading = Reading { decimal_comma: table.delimiter == Some(';'), ..Reading::default() };
        let columns = profile(&table, reading);
        (table, columns)
    }

    fn filled(found: &[Fill]) -> Vec<(&str, &str, bool)> {
        found.iter().map(|f| (f.column.as_str(), f.field.as_str(), f.taken)).collect()
    }

    /// Leads as a German CRM exports them: German columns, split by semicolons, the stage and the source in the
    /// firm's words, dated as German Excel writes a day.
    const LEADS: &str = "\u{feff}Firma;Gewerk;Ort;Website;Telefon;E-Mail;Priorität;Stage;Tags;Quelle;Angelegt\r\n\
        Maler Sommer;Maler / Lackierer;Garching;www.sommer.example;089 1234567;info@sommer.example;hoch;neu;;eigenrecherche 01.12.2026 Paket A;01.12.2026\r\n\
        Huber Sanitär GmbH;Sanitär;München;www.huber.example;089 2345678;kontakt@huber.example;mittel;kein_interesse;;import;18.06.2026\r\n\
        Elektro Brandl;Elektriker;Freising;;08161 98765;;hoch;nicht_erreicht;;import;18.06.2026\r\n\
        Dachdeckerei Ott;Dachdecker;Erding;www.ott.example;08122 55555;ott@ott.example;niedrig;neu;warm;Empfehlung Nordhof (Mail an Jana, 2026-11-17);26.06.2026\r\n\
        Schreinerei Lang;Schreiner;Dachau;www.lang.example;08131 44444;lang@lang.example;hoch;rückruf;;website;03.07.2026\r\n\
        Malerbetrieb Kraus;Maler / Lackierer;München;;089 3456789;kraus@kraus.example;mittel;neu;;eigenrecherche;01.12.2026\r\n";

    #[test]
    fn german_leads_go_into_crms_lead_by_the_files_name_and_their_german_columns() {
        let compiled = with_crm();
        let ontology = &compiled.ontology;
        let file = "leads_2026-12-21.csv";
        let (table, columns) = read(file, LEADS);
        assert_eq!(columns.iter().find(|c| c.name == "Angelegt").unwrap().kind, "date");

        // The file's name is Lead's, and no other CRM type's.
        let lead = &ontology.object_types["Lead"];
        assert!(named_for(file, "Lead", &lead.aliases));
        for other in ["Client", "Contact", "Opportunity", "Interaction"] {
            assert!(!named_for(file, other, &ontology.object_types[other].aliases), "{other}");
        }
        assert!(named_for("Interessenten (3).xlsx", "Lead", &lead.aliases), "in German too");
        assert!(named_for("prospects-export.csv", "Lead", &lead.aliases), "and by its alias");

        // Each column fills the field that means the same. Firma names the lead, which is a firm, so it fills its name.
        // Stage and Angelegt fill fields Lead.new doesn't take yet: a change lets it take them.
        let found = fills(ontology, "Lead", "new", &columns);
        let mut got = filled(&found);
        got.sort();
        assert_eq!(
            got,
            vec![("Angelegt", "got_on", false), ("E-Mail", "email", true), ("Firma", "name", true), ("Quelle", "source", true), ("Stage", "stage", false), ("Telefon", "phone", true)],
        );
        // The rest are offered as new fields on Lead, named in the model's words.
        let rest: Vec<String> = columns.iter().filter(|c| !found.iter().any(|f| f.column == c.name)).map(|c| offered(c)["label"].as_str().unwrap().to_string()).collect();
        assert_eq!(rest, ["Trade", "City", "Website", "Priority", "Tags"]);

        // Its stages and sources mean Lead's values where that's plain, and nothing where it isn't, which is said.
        let stage = &lead.properties["stage"].values;
        let stages = value_map(&table, "Stage", stage);
        assert_eq!(stages["neu"].as_deref(), Some("new"));
        assert_eq!(stages["kein_interesse"].as_deref(), Some("lost"));
        assert_eq!(stages["nicht_erreicht"], None, "not reached isn't reached");
        assert_eq!(stages["rückruf"], None);
        let source = &lead.properties["source"].values;
        let sources = value_map(&table, "Quelle", source);
        assert_eq!(sources["eigenrecherche 01.12.2026 Paket A"].as_deref(), Some("outbound"));
        assert_eq!(sources["eigenrecherche"].as_deref(), Some("outbound"));
        assert_eq!(sources["Empfehlung Nordhof (Mail an Jana, 2026-11-17)"].as_deref(), Some("referral"));
        assert_eq!(sources["website"].as_deref(), Some("website"));
        assert_eq!(sources["import"], None);
        assert_eq!(value_meant("hoch", &["low".into(), "medium".into(), "high".into()]).as_deref(), Some("high"));
        assert_eq!(value_meant("München", &["muenchen".into(), "koeln".into()]).as_deref(), Some("muenchen"), "as a drafted list keeps it");
    }

    #[test]
    fn an_english_export_fills_lead_by_meaning_and_a_status_fills_its_stage() {
        let compiled = with_crm();
        let file = "Leads export (3).csv";
        let csv = "Full name,Company,Email address,Phone number,Lead source,Status,Created at,Comments\n\
            Ann Lee,Acme,ann@acme.example,+1 555 0100,Web,New,2026-11-02,Wants a quote\n\
            Bo Kim,Bolt,bo@bolt.example,+1 555 0101,Referral,Contacted,2026-11-03,\n\
            Cy Dorn,Dune,cy@dune.example,+1 555 0102,Trade fair,Lost,2026-11-04,Went elsewhere\n\
            Di Ross,Echo,di@echo.example,+1 555 0103,Web,Won,2026-11-05,\n";
        let (table, columns) = read(file, csv);
        assert_eq!(type_name(file), "Lead");
        assert!(named_for(file, "Lead", &compiled.ontology.object_types["Lead"].aliases));
        let found = fills(&compiled.ontology, "Lead", "new", &columns);
        let mut got = filled(&found);
        got.sort();
        assert_eq!(
            got,
            vec![
                ("Comments", "notes", true),
                ("Company", "company", true),
                ("Created at", "got_on", false),
                ("Email address", "email", true),
                ("Full name", "name", true),
                ("Lead source", "source", true),
                ("Phone number", "phone", true),
                ("Status", "stage", false),
            ],
        );
        let stages = value_map(&table, "Status", &compiled.ontology.object_types["Lead"].properties["stage"].values);
        assert_eq!((stages["New"].as_deref(), stages["Lost"].as_deref(), stages["Won"].as_deref()), (Some("new"), Some("lost"), None));
        let sources = value_map(&table, "Lead source", &compiled.ontology.object_types["Lead"].properties["source"].values);
        assert_eq!((sources["Web"].as_deref(), sources["Trade fair"].as_deref()), (Some("website"), Some("event")));
    }

    #[test]
    fn a_file_no_type_fits_is_a_new_type_named_as_one_of_its_records_with_clean_fields() {
        let compiled = with_crm();
        let ontology = &compiled.ontology;
        let file = "Bestellungen export (3).csv";
        let csv = "Bestellnummer;Kunde;Betrag;Datum;Bemerkung\nB-1;Acme;120,50;02.11.2026;eilig\nB-2;Bolt;80,25;03.11.2026;\n";
        let (_, columns) = read(file, csv);
        for ty in ["Lead", "Client", "Contact", "Opportunity", "Interaction"] {
            let t = &ontology.object_types[ty];
            assert!(!named_for(file, ty, &t.aliases), "{ty}");
            for (action, a) in &t.actions {
                if a.target == "none" {
                    assert!(fills(ontology, ty, action, &columns).len() < 2, "{ty}.{action} takes this file: {:?}", fills(ontology, ty, action, &columns));
                }
            }
        }
        // So it's drafted as a new type: one order, its fields in the model's words where the lists know them.
        assert_eq!(type_name(file), "Order");
        let named: Vec<String> = columns.iter().map(|c| clean_name(&c.name)).collect();
        assert_eq!(named, ["bestellnummer", "kunde", "amount", "datum", "notes"]);
    }

    #[test]
    fn a_model_not_cleared_for_the_person_is_sent_the_names_of_columns_and_fields_and_never_a_value() {
        let (table, columns) = read("leads_2026-12-21.csv", LEADS);
        let left: Vec<&Column> = columns.iter().filter(|c| ["Gewerk", "Tags"].contains(&c.name.as_str())).collect();
        let fields = vec![json!({ "field": "notes", "kind": "text", "meaning": "What we know about the lead." })];
        let gaps: BTreeMap<String, Vec<String>> = BTreeMap::from([("stage".to_string(), vec!["nicht_erreicht".to_string(), "rückruf".to_string()])]);
        let cells: Vec<String> = table.rows.iter().flat_map(|(_, cells)| cells.iter().map(Cell::text)).filter(|t| t.chars().count() > 2).collect();

        let uncleared = asked_to_fill("Lead", "Someone who might become a client.", &fields, &left, &gaps, false).to_string();
        assert!(uncleared.contains("Gewerk") && uncleared.contains("notes"), "{uncleared}");
        for cell in &cells {
            assert!(!uncleared.contains(cell.as_str()), "a cell reached a model that isn't cleared for it: {cell} in {uncleared}");
        }
        // Cleared for all the person is, it's sent the values Sepia found no meaning for, and only those.
        let cleared = asked_to_fill("Lead", "Someone who might become a client.", &fields, &left, &gaps, true).to_string();
        assert!(cleared.contains("nicht_erreicht") && !cleared.contains("Sommer"), "{cleared}");
    }
}
