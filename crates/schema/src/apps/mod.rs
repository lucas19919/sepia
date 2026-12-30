//! Apps: a pack of types with an `app.yaml` that describes its screens. This works out the change that installs,
//! updates or uninstalls one. A pack's type is added, linked to one of the firm's (`link`) or takes it over
//! (`take_over`). One a system fills can't take over, since the source would write over what Sepia keeps.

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
