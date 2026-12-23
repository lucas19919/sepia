//! Links for people outside: what a pack's `app.yaml` says about the pages a person without an account
//! may open. Nothing here knows a business: a pack names its own types and actions, and these are only the shapes and
//! the checks.
//!
//! Since language `0.2`, an action says its page with `public`, which `crate::meaning` reads into the same
//! entries. A `0.1` pack's app.yaml lists them in a `public` block, which still installs. A `sign` entry lets a finalized record be sent for signing: its link opens that one
//! record's page, which shows the values in `shows` and the document it was frozen with, and signing runs `action` on
//! it, an action that takes nothing. A `request` entry is a form anyone may fill in, whose `fields` are the parameters
//! of one of the app's actions that make a record, with `set` giving the rest:
//!
//! ```yaml
//! public:
//!   - name: signing
//!     kind: sign
//!     type: Contract
//!     label: "Send for signing"
//!     action: mark_signed                               # what signing runs on the record
//!     signer: { name: client.name, email: client.email }  # who it's sent to, read from the record
//!     shows: [name, number, starts_on, ends_on, total]  # what the page shows, as it was frozen
//!     template: signature.html                          # the protocol page added to the signed PDF
//!   - name: quote
//!     kind: request
//!     type: Lead
//!     action: new
//!     label: "Ask for a quote"
//!     summary: "Tell us what you need."
//!     fields:
//!       - { param: name, label: "Your name" }
//!       - { param: email, label: "Email" }
//!     set: { source: website }
//! ```
//!
//! A `sign` entry's type must be one the same app finalizes (`documents`), since what's signed is the frozen document.
//! A `request` entry's action must make a record, and every parameter it needs must be a field or set.

use sepia_ontology::model::Ontology;
use serde_json::{Map, Value};
use serde_norway::Value as Yaml;

/// What a `public` entry may have.
pub const PUBLIC_KEYS: [&str; 11] = ["name", "kind", "type", "label", "summary", "action", "signer", "shows", "template", "fields", "set"];
/// The kinds of page a link opens.
pub const KINDS: [&str; 2] = ["sign", "request"];
/// The most fields a request form may have.
pub const MOST_FIELDS: usize = 12;

fn get<'y>(y: &'y Yaml, key: &str) -> Option<&'y Yaml> {
    y.as_mapping().and_then(|m| m.get(key))
}

fn texts(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

/// One field of a request form: the action's parameter it fills, and the label the form shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Field {
    pub param: String,
    pub label: String,
}

/// One page an installed app lets people outside open, from its `public`.
#[derive(Debug, Clone, Default)]
pub struct Page {
    pub app: String,
    pub name: String,
    /// `sign` or `request`.
    pub kind: String,
    pub ty: String,
    pub label: String,
    pub summary: Option<String>,
    pub action: String,
    /// For `sign`: the paths of the signer's name and email address on the record.
    pub signer_name: Option<String>,
    pub signer_email: Option<String>,
    /// For `sign`: what the page shows of the record, as it was frozen.
    pub shows: Vec<String>,
    /// For `sign`: the template of the protocol page added to the signed document.
    pub template: Option<String>,
    /// For `request`: what the form asks, and what it sets itself.
    pub fields: Vec<Field>,
    pub set: Map<String, Value>,
}

/// The pages every installed app declares.
pub fn pages(apps: &[Value]) -> Vec<Page> {
    let mut out = Vec::new();
    for app in apps {
        for p in app["public"].as_array().into_iter().flatten() {
            out.push(Page {
                app: app["app"].as_str().unwrap_or_default().to_string(),
                name: p["name"].as_str().unwrap_or_default().to_string(),
                kind: p["kind"].as_str().unwrap_or_default().to_string(),
                ty: p["type"].as_str().unwrap_or_default().to_string(),
                label: p["label"].as_str().or(p["name"].as_str()).unwrap_or_default().to_string(),
                summary: p["summary"].as_str().map(str::to_string),
                action: p["action"].as_str().unwrap_or_default().to_string(),
                signer_name: p["signer"]["name"].as_str().map(str::to_string),
                signer_email: p["signer"]["email"].as_str().map(str::to_string),
                shows: texts(&p["shows"]),
                template: p["template"].as_str().map(str::to_string),
                fields: p["fields"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|f| {
                        let param = f["param"].as_str()?.to_string();
                        let label = f["label"].as_str().unwrap_or(&param).to_string();
                        Some(Field { param, label })
                    })
                    .collect(),
                set: p["set"].as_object().cloned().unwrap_or_default(),
            });
        }
    }
    out
}

/// What's wrong with the shape of an app.yaml's `public`, whatever model it goes into.
pub fn check_shape(app: &Yaml) -> Vec<String> {
    let Some(public) = get(app, "public") else { return Vec::new() };
    let Some(list) = public.as_sequence() else {
        return vec!["app.yaml's `public` isn't a list. Give one entry for each page people outside may open.".to_string()];
    };
    let mut problems = Vec::new();
    let mut names = std::collections::BTreeSet::new();
    for (i, p) in list.iter().enumerate() {
        let name = get(p, "name").and_then(Yaml::as_str).unwrap_or_default();
        let called = if name.is_empty() { format!("public page {}", i + 1) } else { format!("the public page `{name}`") };
        for key in p.as_mapping().into_iter().flatten().filter_map(|(k, _)| k.as_str()) {
            if !PUBLIC_KEYS.contains(&key) {
                problems.push(format!("In app.yaml, {called} has `{key}`, which a public page doesn't have. It may have {}.", PUBLIC_KEYS.join(", ")));
            }
        }
        if !crate::apps::is_a_plain_name(name) {
            problems.push(format!("In app.yaml, {called} has no plain `name`. Name it in lower-case letters, such as `signing`."));
        } else if !names.insert(name.to_string()) {
            problems.push(format!("app.yaml has two public pages called `{name}`. Give each its own name."));
        }
        let kind = get(p, "kind").and_then(Yaml::as_str).unwrap_or_default();
        if !KINDS.contains(&kind) {
            problems.push(format!("In app.yaml, {called} is of kind `{kind}`. Say `kind: sign` for a link to sign a finalized record, or `kind: request` for a request form."));
        }
        for key in ["type", "action", "label"] {
            if get(p, key).and_then(Yaml::as_str).is_none_or(|v| v.trim().is_empty()) {
                problems.push(format!("In app.yaml, {called} has no `{key}`. Give the type it's for, the action it runs, and the label people see."));
            }
        }
        if kind == "sign" {
            let signer = get(p, "signer");
            if signer.and_then(|s| get(s, "email")).and_then(Yaml::as_str).is_none() {
                problems.push(format!("In app.yaml, {called} has no `signer` with an `email`. Say where on the record the signer's address is, such as `signer: {{ name: client.name, email: client.email }}`."));
            }
            if get(p, "shows").and_then(Yaml::as_sequence).is_none_or(|s| s.is_empty()) {
                problems.push(format!("In app.yaml, {called} shows nothing. Give `shows`: the values its page shows, such as `[name, number]`."));
            }
            if !get(p, "template").and_then(Yaml::as_str).is_some_and(crate::documents::is_a_template_name) {
                problems.push(format!("In app.yaml, {called} has no `template` for its protocol page. Name an HTML template in templates/, such as `signature.html`."));
            }
            if get(p, "fields").is_some() || get(p, "set").is_some() {
                problems.push(format!("In app.yaml, {called} is for signing, which asks nothing. Take out `fields` and `set`."));
            }
        }
        if kind == "request" {
            let fields = get(p, "fields").and_then(Yaml::as_sequence);
            match fields {
                None => problems.push(format!("In app.yaml, {called} asks nothing. Give `fields`: the action's parameters it asks for, such as `- {{ param: name, label: \"Your name\" }}`.")),
                Some(list) if list.is_empty() || list.len() > MOST_FIELDS => {
                    problems.push(format!("In app.yaml, {called} has {} fields. Give between 1 and {MOST_FIELDS}.", list.len()))
                }
                Some(list) => {
                    for (j, f) in list.iter().enumerate() {
                        if get(f, "param").and_then(Yaml::as_str).is_none_or(|v| v.trim().is_empty()) {
                            problems.push(format!("In app.yaml, {called}'s field {} names no `param`. Name the action's parameter it fills.", j + 1));
                        }
                    }
                }
            }
            if get(p, "set").is_some_and(|s| s.as_mapping().is_none()) {
                problems.push(format!("In app.yaml, {called}'s `set` isn't a map. Give each parameter the form sets itself, such as `{{ source: website }}`."));
            }
            for key in ["signer", "shows", "template"] {
                if get(p, key).is_some() {
                    problems.push(format!("In app.yaml, {called} is a request form, which has no `{key}`. Take it out."));
                }
            }
        }
    }
    problems
}

/// Checks what an install recorded of an app's public pages against the model it goes into. Each problem says how to
/// fix it.
pub fn check(record: &Value, ont: &Ontology) -> Vec<String> {
    let mut problems = Vec::new();
    let finalized: Vec<String> = crate::documents::specs(std::slice::from_ref(record)).into_iter().map(|s| s.ty).collect();
    for page in pages(std::slice::from_ref(record)) {
        let called = format!("The public page `{}`", page.name);
        let Some(t) = ont.object_types.get(&page.ty) else {
            problems.push(format!("{called} is for `{}`, which the model doesn't have. Name a type the app adds.", page.ty));
            continue;
        };
        let Some(action) = t.actions.get(&page.action) else {
            problems.push(format!("{called} runs `{}`, which {} doesn't have as an action. Name one of its actions.", page.action, page.ty));
            continue;
        };
        if page.kind == "sign" {
            if !finalized.contains(&page.ty) {
                problems.push(format!("{called} signs a {}, which the app doesn't finalize, so there's no frozen document to sign. Add {} to its `documents`.", page.ty, page.ty));
            }
            if action.target == "none" || action.params.values().any(|p| p.required) {
                problems.push(format!("{called} runs `{}`, which has to work on the record and need no parameters, since a person outside gives none.", page.action));
            }
            for (what, path) in [("name", &page.signer_name), ("email", &page.signer_email)] {
                if let Some(path) = path
                    && !matches!(crate::apps::reach(ont, &page.ty, path), Ok(crate::apps::Reached::Value(_)))
                {
                    problems.push(format!("{called}'s signer's {what} is `{path}`, which isn't a value of {} or one of its links. Name one, such as `client.email`.", page.ty));
                }
            }
            for path in &page.shows {
                if path.contains('.') || !matches!(crate::apps::reach(ont, &page.ty, path), Ok(crate::apps::Reached::Value(_))) {
                    problems.push(format!("{called} shows `{path}`, which isn't one of {}'s own values. Name its properties or functions, such as `name`.", page.ty));
                }
            }
            if let Some(template) = &page.template
                && !record["templates"].get(template).is_some_and(Value::is_string)
            {
                problems.push(format!("{called}'s protocol page is rendered from `{template}`, which isn't in the app's templates/ folder. Add it."));
            }
        } else {
            if action.target != "none" {
                problems.push(format!("{called} runs `{}`, which works on a record. A request form makes one, so name an action with `target: none`.", page.action));
            }
            for field in &page.fields {
                match action.params.get(&field.param) {
                    // A record can't be picked by someone who can read none, so a form only asks for values.
                    Some(p) if ont.object_types.contains_key(&p.ty) => {
                        problems.push(format!("{called} asks for `{}`, which is a record. A person outside can't pick one, so set it, or leave it out.", field.param))
                    }
                    Some(_) => {}
                    None => problems.push(format!("{called} asks for `{}`, which `{}` doesn't take. Name one of its parameters.", field.param, page.action)),
                }
            }
            for name in page.set.keys() {
                if !action.params.contains_key(name) {
                    problems.push(format!("{called} sets `{name}`, which `{}` doesn't take. Name one of its parameters.", page.action));
                }
            }
            for (name, p) in &action.params {
                if p.required && !page.fields.iter().any(|f| &f.param == name) && !page.set.contains_key(name) {
                    problems.push(format!("{called} neither asks for nor sets `{name}`, which `{}` needs. Add it to `fields` or `set`.", page.action));
                }
            }
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yaml(text: &str) -> Yaml {
        serde_norway::from_str(text).unwrap()
    }

    #[test]
    fn a_public_block_says_what_is_wrong_with_its_shape() {
        let fine = yaml(
            "public:\n  - { name: signing, kind: sign, type: Contract, label: Sign, action: mark_signed, signer: { email: client.email }, shows: [name], template: signature.html }\n  - { name: quote, kind: request, type: Lead, label: Ask, action: new, fields: [{ param: name, label: Name }], set: { source: website } }\n",
        );
        assert!(check_shape(&fine).is_empty(), "{:?}", check_shape(&fine));
        let wrong = yaml("public:\n  - { name: Signing, kind: drawn, type: Contract, label: Sign, action: mark_signed, colour: red }\n  - { name: quote, kind: request, type: Lead, label: Ask, action: new, shows: [name] }\n");
        let said = check_shape(&wrong).join(" ");
        for expected in ["`colour`", "no plain `name`", "kind `drawn`", "asks nothing", "has no `shows`"] {
            assert!(said.contains(expected), "{expected} isn't in {said}");
        }
    }
}
