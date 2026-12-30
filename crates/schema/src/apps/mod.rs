//! Apps: an app is a pack of types, written as any model's are, with an `app.yaml` that describes its screens.
//! Installing, updating and uninstalling one are changes to the live model, reviewed and published like any other. This
//! works out what each change is, and the worker drafts it. Nothing here knows any app or any business.
//!
//! A pack's type joins the firm's model in one of three ways:
//!
//! - **Added**, under its own name or another (`as`).
//! - **Linked** to one of the firm's types (`link`), with an action that sets the link.
//! - **Taking over** one of the firm's types (`take_over`): what the firm's type lacks is added, what both have stays
//!   the firm's, and its bindings go, so Sepia keeps its records from then on.
//!
//! When a type takes another name, the pack's names made from it follow, in links, expressions and views, and so do
//! those of an app that `needs` it. An update compares the pack as it was installed with the live model, so what the
//! pack changed comes in and what the firm changed stays (`update`).
//!
//! A pack can bring its own `bindings.yaml` and `connectors/`. A type a system fills can't take one of the firm's over,
//! since the source would write over what Sepia keeps. A system's login never comes from the pack.
//!
//! A pack for language `0.1` says its capabilities in `app.yaml` ([`MEANING_KEYS`]) rather than in `ontology.yaml`. It
//! still installs, so a rollback to an older version keeps working.
//!
//! One checker checks every pack, whoever wrote it. One a workspace or an AI wrote has three more gates
//! ([`custom_problems`]): no host or secret in a system's profile, a person's review before a new operation runs, and
//! no type less protected than the sources it reads.

use serde_norway::Value as Yaml;

mod catalog;
mod install;
mod manifest;
pub mod reference;
pub(crate) mod update;
mod views;

pub use catalog::*;
pub use install::*;
pub(crate) use install::rename_in;
pub use manifest::*;
pub use update::*;
pub use views::*;

fn text_of(y: &Yaml) -> Option<&str> {
    y.as_str()
}

fn get<'y>(y: &'y Yaml, key: &str) -> Option<&'y Yaml> {
    y.as_mapping().and_then(|m| m.get(key))
}

fn strings(y: Option<&Yaml>) -> Vec<String> {
    y.and_then(Yaml::as_sequence).into_iter().flatten().filter_map(text_of).map(str::to_string).collect()
}

/// A plain name: lower-case letters, digits and underscores, starting with a letter.
pub fn is_a_plain_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 40 && name.starts_with(|c: char| c.is_ascii_lowercase()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn is_a_type_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 60 && name.starts_with(|c: char| c.is_ascii_uppercase()) && name.chars().all(|c| c.is_ascii_alphanumeric())
}

/// A type's name as its records' members name it: `Opportunity` is `opportunity`, `PurchaseOrder` is `purchase_order`.
pub fn snake(ty: &str) -> String {
    let mut out = String::new();
    for (i, c) in ty.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// The plural of a plain name, as a pack names a list of records: `opportunity` is `opportunities`.
pub fn plural(name: &str) -> String {
    if let Some(stem) = name.strip_suffix('y').filter(|s| !s.ends_with(['a', 'e', 'o', 'u'])) {
        format!("{stem}ies")
    } else if name.ends_with('s') || name.ends_with('x') || name.ends_with("ch") || name.ends_with("sh") {
        format!("{name}es")
    } else {
        format!("{name}s")
    }
}

fn yaml_string(s: impl Into<String>) -> Yaml {
    Yaml::String(s.into())
}

#[cfg(test)]
mod tests;
