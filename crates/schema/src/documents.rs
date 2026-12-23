//! Documents that are finalized: what a pack's `app.yaml` says about the quotes, invoices or
//! contracts it keeps, and the numbers they're given. Nothing here knows any kind of document or any business: a pack
//! names its own types, actions and templates, and these are only the shapes and checks.
//!
//! Since language `0.2`, a pack says this on the action that finalizes, with `freeze`, `sequence`, `render` and
//! `archive_to`, and `crate::meaning` reads it into the same entries. A `0.1` pack declares them beside its screens,
//! in a `documents` block of `app.yaml`, which still installs:
//!
//! ```yaml
//! documents:
//!   - type: Invoice
//!     template: invoice.html          # in the pack's templates/ folder
//!     finalize: finalize              # the action whose run finalizes a record
//!     number: number                  # the string property the number is written to
//!     sequence: "RE-{YYYY}-{0000}"    # the run of numbers it takes the next of, without gaps
//!     corrections: [record_payment]   # the actions that still run on a finalized record
//!     parts: [lines]                  # the records that are frozen with it
//!     include: [client]               # what else the template reads
//!     einvoice: { profile: facturx-en16931, template: factur-x.xml }
//!     file: true                      # file the PDF in the firm's file store, as `file_to_drive` does
//! ```
//!
//! Finalizing takes the next number, writes it, freezes the record and its parts with the SHA-256 of what they hold,
//! and renders the template into a PDF kept with the record. After that, only its corrections run on it, and nothing
//! runs on its parts. An `exports` block declares a file made from finalized records as they were frozen, such as an
//! accountant's CSV, so each record in it holds what its document read:
//!
//! ```yaml
//! exports:
//!   - name: datev
//!     label: DATEV
//!     type: Invoice
//!     template: datev.csv
//!     file_name: EXTF_Buchungsstapel.csv
//! ```

use sepia_ontology::model::Ontology;
use serde_json::Value;
use serde_norway::Value as Yaml;
use std::collections::BTreeMap;

/// What a `documents` entry may have.
pub const DOCUMENT_KEYS: [&str; 11] = ["type", "template", "finalize", "number", "sequence", "corrections", "parts", "include", "einvoice", "file", "file_name"];
/// What an `exports` entry may have.
pub const EXPORT_KEYS: [&str; 5] = ["name", "label", "type", "template", "file_name"];
/// The e-invoices Sepia embeds in a PDF: Factur-X (ZUGFeRD) at the EN 16931 profile.
pub const EINVOICE_PROFILES: [&str; 1] = ["facturx-en16931"];
/// The most a template may weigh, and how many a pack may bring.
pub const LONGEST_TEMPLATE: usize = 256 * 1024;
pub const MOST_TEMPLATES: usize = 32;

fn get<'y>(y: &'y Yaml, key: &str) -> Option<&'y Yaml> {
    y.as_mapping().and_then(|m| m.get(key))
}

fn texts(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

/// A template's file name: lower-case letters, digits, dashes and underscores, then `.html`, `.xml`, `.csv` or `.txt`.
pub fn is_a_template_name(name: &str) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else { return false };
    !stem.is_empty() && stem.len() <= 60 && stem.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') && ["html", "xml", "csv", "txt"].contains(&ext)
}

/// What's wrong with one template a pack brings, by its file name and text, or `None` when it may be kept.
pub fn template_problem(name: &str, text: &str) -> Option<String> {
    if !is_a_template_name(name) {
        return Some(format!("templates/{name} isn't named as a template is: lower-case letters, digits, dashes and underscores, ending .html, .xml, .csv or .txt. Rename it."));
    }
    if text.len() > LONGEST_TEMPLATE {
        return Some(format!("The template {name} is larger than 256 KB. Keep pictures out of it: the firm's logo comes from Settings."));
    }
    None
}

/// A run of numbers, read from a pattern such as `RE-{YYYY}-{0000}`: `{YYYY}`, `{YY}` and `{MM}` are the year and month
/// a number is given in, and `{0000}` is the counter, as wide as it has zeros. The counter starts again whenever what's
/// around it changes, so `RE-{YYYY}-{0000}` starts at 1 each year.
#[derive(Debug, Clone, PartialEq)]
pub struct Sequence {
    /// The run this number is in: the pattern with its dates filled in and the counter left as `#`.
    pub scope: String,
    before: String,
    after: String,
    width: usize,
}

impl Sequence {
    /// The run a pattern gives in a year and month, or what's wrong with the pattern.
    pub fn at(pattern: &str, year: i32, month: u32) -> Result<Self, String> {
        let mut out = String::new();
        let mut counter: Option<(usize, usize)> = None;
        let mut rest = pattern;
        while let Some(open) = rest.find('{') {
            out.push_str(&rest[..open]);
            let Some(close) = rest[open..].find('}') else {
                return Err(format!("The sequence `{pattern}` opens a `{{` it doesn't close. Write it as `RE-{{YYYY}}-{{0000}}`."));
            };
            let token = &rest[open + 1..open + close];
            match token {
                "YYYY" => out.push_str(&format!("{year:04}")),
                "YY" => out.push_str(&format!("{:02}", year.rem_euclid(100))),
                "MM" => out.push_str(&format!("{month:02}")),
                zeros if !zeros.is_empty() && zeros.len() <= 12 && zeros.chars().all(|c| c == '0') => {
                    if counter.is_some() {
                        return Err(format!("The sequence `{pattern}` has two counters. Give it one, such as `{{0000}}`."));
                    }
                    counter = Some((out.len(), zeros.len()));
                }
                other => return Err(format!("The sequence `{pattern}` has `{{{other}}}`, which isn't something Sepia fills in. Use {{YYYY}}, {{YY}}, {{MM}} and one counter such as {{0000}}.")),
            }
            rest = &rest[open + close + 1..];
        }
        out.push_str(rest);
        let Some((at, width)) = counter else {
            return Err(format!("The sequence `{pattern}` has no counter, so every number would be the same. Add one, such as `{{0000}}`."));
        };
        let (before, after) = (out[..at].to_string(), out[at..].to_string());
        if before.len() + after.len() > 60 || out.chars().any(|c| c.is_control() || c == '/' || c == '\\') {
            return Err(format!("The sequence `{pattern}` makes numbers with a slash, a control character or more than 60 characters. Keep it short, with letters, digits and dashes."));
        }
        Ok(Self { scope: format!("{before}#{after}"), before, after, width })
    }

    /// The `n`th number of the run.
    pub fn number(&self, n: i64) -> String {
        format!("{}{:0width$}{}", self.before, n, self.after, width = self.width)
    }
}

/// One kind of document a pack finalizes, from an installed app's `documents`.
#[derive(Debug, Clone, Default)]
pub struct Spec {
    pub app: String,
    pub ty: String,
    pub template: String,
    pub finalize: String,
    pub number: Option<String>,
    pub sequence: Option<String>,
    pub corrections: Vec<String>,
    pub parts: Vec<String>,
    pub include: Vec<String>,
    /// The profile and the template of its e-invoice, if it has one.
    pub einvoice: Option<(String, String)>,
    pub file: bool,
    pub file_name: Option<String>,
}

impl Spec {
    /// What the template reads beside the record: its includes and its parts, once each.
    pub fn reads(&self) -> Vec<String> {
        let mut all = self.include.clone();
        for part in &self.parts {
            if !all.contains(part) {
                all.push(part.clone());
            }
        }
        all
    }
}

/// One file made from records, from an installed app's `exports`.
#[derive(Debug, Clone, Default)]
pub struct Export {
    pub app: String,
    pub name: String,
    pub label: String,
    pub ty: String,
    pub template: String,
    pub file_name: Option<String>,
}

/// The documents every installed app declares, from what their installs recorded.
pub fn specs(apps: &[Value]) -> Vec<Spec> {
    let mut out = Vec::new();
    for app in apps {
        for d in app["documents"].as_array().into_iter().flatten() {
            out.push(Spec {
                app: app["app"].as_str().unwrap_or_default().to_string(),
                ty: d["type"].as_str().unwrap_or_default().to_string(),
                template: d["template"].as_str().unwrap_or_default().to_string(),
                finalize: d["finalize"].as_str().unwrap_or_default().to_string(),
                number: d["number"].as_str().map(str::to_string),
                sequence: d["sequence"].as_str().map(str::to_string),
                corrections: texts(&d["corrections"]),
                parts: texts(&d["parts"]),
                include: texts(&d["include"]),
                einvoice: d["einvoice"]["profile"].as_str().map(|p| (p.to_string(), d["einvoice"]["template"].as_str().unwrap_or_default().to_string())),
                file: d["file"].as_bool().unwrap_or(false),
                file_name: d["file_name"].as_str().map(str::to_string),
            });
        }
    }
    out
}

/// The exports every installed app declares.
pub fn exports(apps: &[Value]) -> Vec<Export> {
    let mut out = Vec::new();
    for app in apps {
        for x in app["exports"].as_array().into_iter().flatten() {
            out.push(Export {
                app: app["app"].as_str().unwrap_or_default().to_string(),
                name: x["name"].as_str().unwrap_or_default().to_string(),
                label: x["label"].as_str().or(x["name"].as_str()).unwrap_or_default().to_string(),
                ty: x["type"].as_str().unwrap_or_default().to_string(),
                template: x["template"].as_str().unwrap_or_default().to_string(),
                file_name: x["file_name"].as_str().map(str::to_string),
            });
        }
    }
    out
}

/// A template an installed app brought, by its file name.
pub fn template<'a>(apps: &'a [Value], app: &str, name: &str) -> Option<&'a str> {
    apps.iter().find(|a| a["app"] == app).and_then(|a| a["templates"][name].as_str())
}

/// What's wrong with the shape of an app.yaml's `documents` and `exports`, whatever model it goes into.
pub fn check_shape(app: &Yaml) -> Vec<String> {
    let mut problems = Vec::new();
    if let Some(documents) = get(app, "documents") {
        let Some(list) = documents.as_sequence() else {
            return vec!["app.yaml's `documents` isn't a list. Give one entry for each type the app finalizes.".to_string()];
        };
        for (i, d) in list.iter().enumerate() {
            let called = get(d, "type").and_then(Yaml::as_str).map(|t| format!("the document `{t}`")).unwrap_or_else(|| format!("document {}", i + 1));
            for key in d.as_mapping().into_iter().flatten().filter_map(|(k, _)| k.as_str()) {
                if !DOCUMENT_KEYS.contains(&key) {
                    problems.push(format!("In app.yaml, {called} has `{key}`, which a document doesn't have. It may have {}.", DOCUMENT_KEYS.join(", ")));
                }
            }
            for key in ["type", "template", "finalize"] {
                if get(d, key).and_then(Yaml::as_str).is_none_or(|v| v.trim().is_empty()) {
                    problems.push(format!("In app.yaml, {called} has no `{key}`. Give its type, its template in templates/, and the action that finalizes it."));
                }
            }
            if let Some(template) = get(d, "template").and_then(Yaml::as_str).filter(|t| !is_a_template_name(t)) {
                problems.push(format!("In app.yaml, {called}'s template `{template}` isn't a template's name. Name a file in templates/, such as `invoice.html`."));
            }
            match (get(d, "number").and_then(Yaml::as_str), get(d, "sequence").and_then(Yaml::as_str)) {
                (Some(_), Some(pattern)) => {
                    if let Err(why) = Sequence::at(pattern, 2026, 1) {
                        problems.push(format!("In app.yaml, {called}: {why}"));
                    }
                }
                (None, None) => {}
                _ => problems.push(format!("In app.yaml, {called} gives only one of `number` and `sequence`. Give both: the property the number goes in, and its pattern, such as `RE-{{YYYY}}-{{0000}}`.")),
            }
            if let Some(einvoice) = get(d, "einvoice") {
                let profile = get(einvoice, "profile").and_then(Yaml::as_str).unwrap_or_default();
                if !EINVOICE_PROFILES.contains(&profile) {
                    problems.push(format!("In app.yaml, {called}'s e-invoice is `{profile}`, which Sepia doesn't make. Use `profile: {}`.", EINVOICE_PROFILES.join(", ")));
                }
                if !get(einvoice, "template").and_then(Yaml::as_str).is_some_and(is_a_template_name) {
                    problems.push(format!("In app.yaml, {called}'s e-invoice has no `template`. Name the XML template in templates/, such as `factur-x.xml`."));
                }
            }
            if get(d, "file").is_some_and(|f| f.as_bool().is_none()) {
                problems.push(format!("In app.yaml, {called}'s `file` isn't true or false."));
            }
        }
    }
    if let Some(exports) = get(app, "exports") {
        let Some(list) = exports.as_sequence() else {
            return vec!["app.yaml's `exports` isn't a list. Give one entry for each file the app makes.".to_string()];
        };
        for (i, x) in list.iter().enumerate() {
            let called = get(x, "name").and_then(Yaml::as_str).map(|n| format!("the export `{n}`")).unwrap_or_else(|| format!("export {}", i + 1));
            for key in x.as_mapping().into_iter().flatten().filter_map(|(k, _)| k.as_str()) {
                if !EXPORT_KEYS.contains(&key) {
                    problems.push(format!("In app.yaml, {called} has `{key}`, which an export doesn't have. It may have {}.", EXPORT_KEYS.join(", ")));
                }
            }
            if !get(x, "name").and_then(Yaml::as_str).is_some_and(crate::apps::is_a_plain_name) {
                problems.push(format!("In app.yaml, {called} has no plain `name`. Name it in lower-case letters, such as `datev`."));
            }
            if get(x, "type").and_then(Yaml::as_str).is_none() || !get(x, "template").and_then(Yaml::as_str).is_some_and(is_a_template_name) {
                problems.push(format!("In app.yaml, {called} needs a `type` and a `template` in templates/, such as `datev.csv`."));
            }
        }
    }
    // The pages people outside may open, which sign what these finalize.
    problems.extend(crate::public::check_shape(app));
    problems
}

/// Checks what an install recorded of an app's documents and exports against the model it goes into: each type,
/// action, property and link has to be there, and each template has to be one the pack brought. Each problem says how
/// to fix it.
pub fn check(record: &Value, ont: &Ontology) -> Vec<String> {
    let mut problems = Vec::new();
    let has_template = |name: &str| record["templates"].get(name).is_some_and(Value::is_string);
    let reaches = |ty: &str, name: &str| crate::apps::reach(ont, ty, name).ok();
    for spec in specs(std::slice::from_ref(record)) {
        let ty = &spec.ty;
        let Some(t) = ont.object_types.get(ty) else {
            problems.push(format!("The document `{ty}` is a type the model doesn't have. Name a type the app adds, in `type`."));
            continue;
        };
        if !has_template(&spec.template) {
            problems.push(format!("The document `{ty}` is rendered from `{}`, which isn't in the app's templates/ folder. Add it, or name the template that's there.", spec.template));
        }
        if let Some((_, xml)) = &spec.einvoice
            && !has_template(xml)
        {
            problems.push(format!("The document `{ty}`'s e-invoice is rendered from `{xml}`, which isn't in the app's templates/ folder. Add it."));
        }
        if !t.actions.contains_key(&spec.finalize) {
            problems.push(format!("The document `{ty}` is finalized by `{}`, which {ty} doesn't have as an action. Name the action that finalizes it.", spec.finalize));
        }
        for action in &spec.corrections {
            if !t.actions.contains_key(action) {
                problems.push(format!("The document `{ty}` lets `{action}` correct it, which {ty} doesn't have as an action. Take it out of `corrections`, or add the action."));
            }
        }
        if spec.corrections.contains(&spec.finalize) {
            problems.push(format!("The document `{ty}` lists its finalizing action among its corrections, so it could be finalized twice. Take `{}` out of `corrections`.", spec.finalize));
        }
        if let Some(number) = &spec.number {
            match t.properties.get(number) {
                Some(p) if p.ty == "string" => {}
                Some(p) => problems.push(format!("The document `{ty}`'s number goes in `{number}`, which is {}, not a string. Give a string property.", p.ty)),
                None => problems.push(format!("The document `{ty}`'s number goes in `{number}`, which {ty} doesn't have. Add it as a string property.")),
            }
        }
        let reads = spec.reads();
        for path in &reads {
            match reaches(ty, path) {
                // A path through a link, such as `corrects.lines`, reads what the link reaches, so that has to be read too.
                Some(crate::apps::Reached::Records { .. }) if path.matches('.').count() <= 1 => {
                    if let Some((first, _)) = path.split_once('.')
                        && !reads.iter().any(|r| r == first)
                    {
                        problems.push(format!("The document `{ty}` reads `{path}` but not `{first}`. Add `{first}` to its `include` too."));
                    }
                }
                _ => problems.push(format!("The document `{ty}` reads `{path}`, which isn't one of {ty}'s links, or one link of one. Name a link in `include` or `parts`, such as `client` or `corrects.lines`.")),
            }
        }
        for part in &spec.parts {
            if part.contains('.') || !matches!(reaches(ty, part), Some(crate::apps::Reached::Records { many: true, .. })) {
                problems.push(format!("The document `{ty}`'s part `{part}` isn't a list of records, such as its lines. A part is frozen with it, so name a link to many."));
            }
        }
    }
    for export in exports(std::slice::from_ref(record)) {
        if !ont.object_types.contains_key(&export.ty) {
            problems.push(format!("The export `{}` is of `{}`, which the model doesn't have. Name a type the app adds.", export.name, export.ty));
            continue;
        }
        if !has_template(&export.template) {
            problems.push(format!("The export `{}` is made from `{}`, which isn't in the app's templates/ folder. Add it.", export.name, export.template));
        }
    }
    problems.extend(crate::public::check(record, ont));
    problems
}

/// A template with the pack's names renamed as its types were installed, only inside `{{ }}` and `{% %}`, so what it
/// reads follows a renamed link and the words it shows stay as they were written.
pub fn rename_template(text: &str, names: &BTreeMap<String, String>) -> String {
    if names.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let next = ["{{", "{%"].iter().filter_map(|open| rest.find(open).map(|at| (at, *open))).min();
        let Some((at, open)) = next else {
            out.push_str(rest);
            break;
        };
        let close = if open == "{{" { "}}" } else { "%}" };
        out.push_str(&rest[..at + 2]);
        let inside = &rest[at + 2..];
        let Some(end) = inside.find(close) else {
            out.push_str(inside);
            break;
        };
        out.push_str(&crate::apps::rename_in(&inside[..end], names));
        out.push_str(close);
        rest = &inside[end + 2..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sequence_fills_in_its_dates_and_counts_within_them() {
        let s = Sequence::at("RE-{YYYY}-{0000}", 2026, 12).unwrap();
        assert_eq!(s.scope, "RE-2026-#");
        assert_eq!(s.number(7), "RE-2026-0007");
        assert_eq!(s.number(12345), "RE-2026-12345");
        let monthly = Sequence::at("{YY}{MM}-{000}", 2027, 3).unwrap();
        assert_eq!((monthly.scope.as_str(), monthly.number(1).as_str()), ("2703-#", "2703-001"));
        assert!(Sequence::at("RE-{YYYY}", 2026, 1).unwrap_err().contains("no counter"));
        assert!(Sequence::at("RE-{0000}-{00}", 2026, 1).unwrap_err().contains("two counters"));
        assert!(Sequence::at("RE-{DD}-{00}", 2026, 1).unwrap_err().contains("{DD}"));
        assert!(Sequence::at("RE/{00}", 2026, 1).is_err());
    }

    #[test]
    fn a_template_follows_renamed_links_only_where_it_reads_them() {
        let names: BTreeMap<String, String> = [("client", "customer"), ("Client", "Customer")].into_iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let text = "<p>Client: {{ doc.client.name }}</p>{% for l in doc.client.lines %}{{ 'client' }}{% endfor %}";
        assert_eq!(rename_template(text, &names), "<p>Client: {{ doc.customer.name }}</p>{% for l in doc.customer.lines %}{{ 'client' }}{% endfor %}");
    }

    #[test]
    fn a_documents_block_with_a_wrong_shape_says_what_to_fix() {
        let app: Yaml = serde_norway::from_str("documents:\n  - type: Invoice\n    template: Invoice.pdf\n    number: number\n    extra: 1\nexports:\n  - name: Datev\n").unwrap();
        let problems = check_shape(&app).join("\n");
        for said in ["has no `finalize`", "isn't a template's name", "only one of `number` and `sequence`", "has `extra`", "plain `name`", "needs a `type` and a `template`"] {
            assert!(problems.contains(said), "{said} isn't said: {problems}");
        }
    }
}
