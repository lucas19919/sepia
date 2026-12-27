//! Apps: an app is a pack of types, written as any model's `object_types` are, and an
//! `app.yaml` beside it that describes its screens. Installing one is a change to the live model, reviewed and published
//! like any other: this works out what that change is, and the worker drafts it. Uninstalling is a change too, worked
//! out from what the install recorded. Nothing here knows any app or any business: CRM is a pack in `samples/apps`.
//!
//! A pack's type joins the firm's model in one of three ways, chosen as it installs:
//!
//! - **Added**, under its own name or another one (`as`), when the model has no type of that name.
//! - **Linked** to one of the firm's types (`link`): it gets a link to that type and an action that sets it, so each
//!   record shows the other.
//! - **Taking over** one of the firm's types (`take_over`): the pack's type becomes that type. What the pack's type has
//!   and the firm's doesn't is added to it, what both have stays the firm's, and its bindings go, so Sepia keeps its
//!   records from then on and a sync no longer writes them. The rows the store holds are where Sepia starts.
//!
//! When a pack's type takes another name, the pack's own names that come from it follow: Opportunity installed as
//! Deal turns the pack's `opportunity` and `opportunities` into `deal` and `deals`, in its links, expressions and views.
//! The same goes for the types of an app it `needs`: Email names CRM's `Client`, and where CRM's Client took over the
//! firm's `Customer`, Email's link to it is installed as `customer`, to `Customer`.
//!
//! An installed app is updated to its pack's newer version by a change too: the model with the app as it was installed is
//! compared with the live one, so what the app changed comes in and what the firm changed itself stays (`update`).
//!
//! Most packs' types are Sepia's own. A pack whose types a system fills, such as Files from a data lake, also holds a
//! `bindings.yaml` with its `sources` and `bindings`, and the profile of each source it reads in `connectors/`. Installing
//! adds them to the model's, and uninstalling takes out what it added. Such a type can be linked to the firm's types,
//! but can't take one over, because a source would write over what Sepia keeps. A pack may also bring, in `connectors/`,
//! the profile of a system its actions only call, with no bindings, such as Email's mailbox: it's added and taken out
//! the same way. A system's login comes from where Sepia runs or is sealed in Sepia, as any system's does, never from
//! the pack.
//!
//! A `thread` view lists a type whose records the mailbox fills, one thread each, so its type has to be the language's
//! standard `Threadable`, which says what the worker writes. A `files` view over a type that says it's a `FileItem` or
//! a `FileContainer` has to fit that too.
//!
//! Since language `0.2`, a pack says what it means in its ontology.yaml: the capabilities it needs
//! (`needs_capability`, `optional_capability`, and any it declares under `capabilities`), and on its actions how long
//! they wait, what they finalize and the pages people outside open. Its app.yaml is only how its screens are laid out.
//! A `0.1` pack still says those in app.yaml (see [`MEANING_KEYS`]), and installs as it always has, so a rollback to a
//! version installed from one, and a workspace's pack saved before, keep working.
//!
//! Every pack is its files, by path, whether Sepia ships it in a folder or a workspace or an AI wrote it
//! ([`pack_from_files`]), and one checker checks them all. A pack a workspace or an AI writes may do all a built-in one
//! does, behind three gates ([`custom_problems`]): a system's profile it brings holds no host and no secret, and each of
//! its operations the model didn't have runs only once a person has reviewed it; its `transforms.yaml` fills no type less
//! protected than the sources it reads, unless a step releases what it makes (`transforms::below_floor`); and its
//! templates are filled in the worker's sandbox, can't reach another file, and an e-invoice's XML is checked against its
//! schema as a built-in one's is.
//!
//! An `overview` view is an app's numbers and queues on one tab: `widgets` from the dashboards' vocabulary, each a
//! measure, a list of records or the open flags, as wide as a board's widgets are, the `period` it's read over first, and
//! `quick_actions` that make a record, written `Type.action`. Everything a widget names is a plain name of the model,
//! checked here as a table's columns are, so it follows a renamed type as they do.

use serde_norway::Value as Yaml;

mod catalog;
mod install;
mod manifest;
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
