//! What an app means, read from the language. Language `0.2` says on an action what app.yaml
//! said beside the screens before: how long a run waits (`delay_seconds`), that it finalizes its record (`freeze`,
//! `sequence`, `render`, `archive_to`), and the page people outside open to run it (`public`). Sepia runs them exactly
//! as it ran them from app.yaml, so this reads them into the same entries an install recorded from app.yaml
//! (`documents`, `undo_windows` and `public`), and everything that reads those runs on unchanged.
//!
//! Each action's entries go on the record of the installed app the action's type came from, so a document finds the
//! templates its pack brought. An action of the model's own, which no app installed, goes on one more record for the
//! model, with no app (`app: ""`), no screens and no templates. What an app.yaml declared itself is kept as it is, so a
//! `0.1` pack, and a rollback to a version installed from one, runs as it always has.

use sepia_ontology::model::{Action, Ontology};
use serde_json::{Value, json};

/// The app an action's entries go on when no installed app's type it is.
pub const MODEL: &str = "";

/// Whether the model has an action saying anything this reads.
pub fn says_any(ont: &Ontology) -> bool {
    ont.object_types.values().flat_map(|t| t.actions.values()).any(|a| a.delay_seconds.is_some() || a.freeze.is_some() || a.public.is_some())
}

/// The document an action finalizing its record makes, as an app.yaml's `documents` entry has it.
fn document(ty: &str, name: &str, a: &Action) -> Option<Value> {
    let freeze = a.freeze.as_ref()?;
    let render = a.render.as_ref();
    let mut entry = json!({
        "type": ty,
        "finalize": name,
        "template": render.map(|r| r.template.clone()).unwrap_or_default(),
        "corrections": freeze.corrections,
        "parts": freeze.parts,
        "include": render.map(|r| r.include.clone()).unwrap_or_default(),
        "file": a.archive_to.is_some(),
    });
    if let Some(sequence) = &a.sequence {
        entry["number"] = json!(sequence.property);
        entry["sequence"] = json!(sequence.pattern);
    }
    if let Some(einvoice) = render.and_then(|r| r.einvoice.as_ref()) {
        entry["einvoice"] = json!({ "profile": einvoice.profile, "template": einvoice.template });
    }
    if let Some(file_name) = render.and_then(|r| r.file_name.clone()) {
        entry["file_name"] = json!(file_name);
    }
    Some(entry)
}

/// The page people outside open to run an action, as an app.yaml's `public` entry has it.
fn page(ty: &str, name: &str, a: &Action) -> Option<Value> {
    let p = a.public.as_ref()?;
    let mut entry = json!({ "name": p.name, "kind": p.kind, "type": ty, "label": p.label, "action": name });
    if let Some(summary) = &p.summary {
        entry["summary"] = json!(summary);
    }
    if p.kind == "sign" {
        entry["signer"] = json!({ "name": p.signer_name, "email": p.signer_email });
        entry["shows"] = json!(p.shows);
        entry["template"] = json!(p.template);
    } else {
        entry["fields"] = json!(p.fields.iter().map(|f| json!({ "param": f.param, "label": f.label })).collect::<Vec<_>>());
        entry["set"] = Value::Object(p.set.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
    }
    Some(entry)
}

fn push(record: &mut Value, key: &str, entry: Value, already: impl Fn(&Value) -> bool) {
    if !record[key].is_array() {
        record[key] = json!([]);
    }
    let list = record[key].as_array_mut().expect("a list");
    if !list.iter().any(already) {
        list.push(entry);
    }
}

/// Adds what the language says about the actions of the types in `types` to a record.
fn add(record: &mut Value, ont: &Ontology, types: &[String]) {
    for ty in types {
        let Some(t) = ont.object_types.get(ty) else { continue };
        for (name, a) in &t.actions {
            if let Some(entry) = document(ty, name, a) {
                push(record, "documents", entry, |d| d["type"] == ty.as_str());
            }
            if let Some(seconds) = a.delay_seconds {
                push(record, "undo_windows", json!({ "type": ty, "action": name, "delay_seconds": seconds }), |w| w["type"] == ty.as_str() && w["action"] == name.as_str());
            }
            if let Some(entry) = page(ty, name, a) {
                let page_name = entry["name"].clone();
                push(record, "public", entry, |p| p["name"] == page_name);
            }
        }
    }
}

/// The types an installed app's record says are its, under the names they took.
pub fn types_of(record: &Value) -> Vec<String> {
    let mut types: Vec<String> = record["types"].as_object().into_iter().flatten().filter_map(|(_, v)| v.as_str()).map(str::to_string).collect();
    types.sort();
    types.dedup();
    types
}

/// One installed app's record with what the language says about its types' actions added, as an install checks it.
pub fn of_record(record: &Value, ont: &Ontology) -> Value {
    let mut out = record.clone();
    add(&mut out, ont, &types_of(record));
    out
}

/// The records the installed apps keep, each with what the language says about its types' actions, and one more for
/// the model's own types, if their actions say any of it.
pub fn with_language(apps: Vec<Value>, ont: &Ontology) -> Vec<Value> {
    if !says_any(ont) {
        return apps;
    }
    let mut owned = std::collections::BTreeSet::new();
    let mut out: Vec<Value> = apps
        .iter()
        .map(|record| {
            let types = types_of(record);
            owned.extend(types.iter().cloned());
            of_record(record, ont)
        })
        .collect();
    let rest: Vec<String> = ont.object_types.keys().filter(|ty| !owned.contains(*ty)).cloned().collect();
    let mut model = json!({ "app": MODEL, "name": "", "types": {}, "entries": [], "agents": [], "templates": {} });
    add(&mut model, ont, &rest);
    if ["documents", "undo_windows", "public"].iter().any(|k| model[*k].as_array().is_some_and(|l| !l.is_empty())) {
        out.push(model);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODEL_0_2: &str = r#"
language: "0.2"
optional_capability: blob_store
object_types:
  Note:
    meaning: "A note."
    title: text
    properties:
      text: { type: string, meaning: "What it says." }
      number: { type: string, meaning: "Its number." }
    actions:
      file:
        meaning: "File it."
        use_when: "It's done."
        context: [text]
        effects:
          - set: { text: text }
        undo: irreversible
        freeze: { corrections: [remind] }
        sequence: { property: number, pattern: "N-{YYYY}-{000}" }
        render: { template: note.html, file_name: "note.pdf" }
        archive_to: blob_store
      remind:
        meaning: "Remind someone."
        use_when: "It needs reading."
        context: [text]
        effects:
          - set: { text: text }
        undo: irreversible
        delay_seconds: 60
    security:
      read: { level: internal }
      actions:
        file: { run: { level: internal }, eyes: 0 }
        remind: { run: { level: internal }, eyes: 0 }
"#;

    fn compiled() -> Ontology {
        let inputs = sepia_ontology::Inputs { ontology: format!("levels: [public, internal]\n{MODEL_0_2}"), bindings: None, connectors: Vec::new() };
        sepia_ontology::compile_full(&inputs).unwrap_or_else(|o| panic!("{:#?}", o.errors)).ontology
    }

    #[test]
    fn an_action_says_its_document_and_its_wait_as_app_yaml_did() {
        let ont = compiled();
        let app = json!({ "app": "notes", "types": { "Note": "Note" }, "templates": { "note.html": "<p>{{ record.text }}</p>" } });
        let records = with_language(vec![app.clone()], &ont);
        assert_eq!(records.len(), 1, "every type is the app's, so the model needs no record of its own");
        let specs = crate::documents::specs(&records);
        assert_eq!(specs.len(), 1);
        let spec = &specs[0];
        assert_eq!((spec.app.as_str(), spec.ty.as_str(), spec.finalize.as_str(), spec.template.as_str()), ("notes", "Note", "file", "note.html"));
        assert_eq!((spec.number.as_deref(), spec.sequence.as_deref(), spec.file, spec.file_name.as_deref()), (Some("number"), Some("N-{YYYY}-{000}"), true, Some("note.pdf")));
        assert_eq!(spec.corrections, ["remind"]);
        assert_eq!(crate::waits::delay_of(&records, "Note", "remind"), Some(60));
        assert_eq!(crate::documents::template(&records, "notes", "note.html"), Some("<p>{{ record.text }}</p>"));

        // What an app.yaml said itself stays, and the language adds nothing twice.
        let mut declared = app;
        declared["undo_windows"] = json!([{ "type": "Note", "action": "remind", "delay_seconds": 300 }]);
        let records = with_language(vec![declared], &ont);
        assert_eq!(crate::waits::windows(&records).len(), 1);
        assert_eq!(crate::waits::delay_of(&records, "Note", "remind"), Some(300));

        // With no app, the model's own actions go on a record of their own.
        let records = with_language(Vec::new(), &ont);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["app"], MODEL);
        assert_eq!(crate::waits::delay_of(&records, "Note", "remind"), Some(60));
    }
}
