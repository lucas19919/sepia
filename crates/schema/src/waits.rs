//! Undo windows: actions a pack lets wait a while before they go ahead, so routine work, such as an
//! agent's reminder, needs no click but can still be stopped. Nothing here knows any action or any business: a pack
//! names its own types and actions, and these are only the shape and the checks.
//!
//! Since language `0.2`, an action says it with `delay_seconds`, which `crate::meaning` reads into the same
//! entries. A `0.1` pack declares it beside its screens, in an `undo_windows` block of `app.yaml`, which still installs:
//!
//! ```yaml
//! undo_windows:
//!   - type: Invoice
//!     action: send_reminder
//!     delay_seconds: 300
//! ```
//!
//! A run of that action that's cleared to go ahead on its own, because it needs no approval from whoever ran it, waits
//! that long first, and anyone who may run the action may stop it until then. One that needs approval still needs it,
//! and goes ahead once it has it.

use sepia_ontology::model::Ontology;
use serde_json::Value;
use serde_norway::Value as Yaml;

/// What an `undo_windows` entry may have.
pub const WINDOW_KEYS: [&str; 3] = ["type", "action", "delay_seconds"];
/// The shortest and longest a run may wait: long enough to stop it, and no longer than a day, since what it does was
/// worked out when it was asked for.
pub const SHORTEST_WAIT: i64 = 10;
pub const LONGEST_WAIT: i64 = 86_400;

/// One action an installed app lets wait, as its types were named when it installed.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub app: String,
    pub ty: String,
    pub action: String,
    pub delay_seconds: i64,
}

fn get<'y>(y: &'y Yaml, key: &str) -> Option<&'y Yaml> {
    y.as_mapping().and_then(|m| m.get(key))
}

/// The windows every installed app declares.
pub fn windows(apps: &[Value]) -> Vec<Window> {
    let mut out = Vec::new();
    for app in apps {
        for w in app["undo_windows"].as_array().into_iter().flatten() {
            out.push(Window {
                app: app["app"].as_str().unwrap_or_default().to_string(),
                ty: w["type"].as_str().unwrap_or_default().to_string(),
                action: w["action"].as_str().unwrap_or_default().to_string(),
                delay_seconds: w["delay_seconds"].as_i64().unwrap_or_default(),
            });
        }
    }
    out
}

/// How long a run of this action waits before it goes ahead, if an installed app gives it a window.
pub fn delay_of(apps: &[Value], ty: &str, action: &str) -> Option<i64> {
    windows(apps).into_iter().find(|w| w.ty == ty && w.action == action).map(|w| w.delay_seconds.clamp(SHORTEST_WAIT, LONGEST_WAIT))
}

/// Checks the block's shape in app.yaml, before anything is installed.
pub fn check_shape(app: &Yaml) -> Vec<String> {
    let Some(block) = get(app, "undo_windows") else { return Vec::new() };
    let Some(list) = block.as_sequence() else {
        return vec!["app.yaml's `undo_windows` isn't a list. Give one entry for each action that waits before it goes ahead, with its `type`, `action` and `delay_seconds`.".to_string()];
    };
    let mut problems = Vec::new();
    let mut seen = Vec::new();
    for (i, w) in list.iter().enumerate() {
        let (ty, action) = (get(w, "type").and_then(Yaml::as_str), get(w, "action").and_then(Yaml::as_str));
        let called = match (ty, action) {
            (Some(ty), Some(action)) => format!("the undo window on `{ty}.{action}`"),
            _ => format!("undo window {}", i + 1),
        };
        for key in w.as_mapping().into_iter().flatten().filter_map(|(k, _)| k.as_str()) {
            if !WINDOW_KEYS.contains(&key) {
                problems.push(format!("In app.yaml, {called} has `{key}`, which an undo window doesn't have. It may have {}.", WINDOW_KEYS.join(", ")));
            }
        }
        if ty.is_none_or(|t| t.trim().is_empty()) || action.is_none_or(|a| a.trim().is_empty()) {
            problems.push(format!("In app.yaml, {called} needs `type` and `action`: the type, and its action that waits."));
        }
        match get(w, "delay_seconds").and_then(Yaml::as_i64) {
            Some(n) if (SHORTEST_WAIT..=LONGEST_WAIT).contains(&n) => {}
            _ => problems.push(format!("In app.yaml, {called} needs `delay_seconds`: a whole number of seconds from {SHORTEST_WAIT} to {LONGEST_WAIT}, a day.")),
        }
        if let (Some(ty), Some(action)) = (ty, action) {
            if seen.contains(&(ty, action)) {
                problems.push(format!("In app.yaml, `{ty}.{action}` has two undo windows. Keep one."));
            }
            seen.push((ty, action));
        }
    }
    problems
}

/// Checks an installed app's windows against the model it installed into: each names one of the model's actions, and
/// not one that finalizes a document, which takes its number as it's run.
pub fn check(record: &Value, ont: &Ontology) -> Vec<String> {
    let finalizing: Vec<(String, String)> = crate::documents::specs(std::slice::from_ref(record)).into_iter().map(|s| (s.ty, s.finalize)).collect();
    let mut problems = Vec::new();
    for w in windows(std::slice::from_ref(record)) {
        let Some(t) = ont.object_types.get(&w.ty) else {
            problems.push(format!("The undo window on `{}.{}` names a type the model doesn't have. Name a type the app adds or the model has.", w.ty, w.action));
            continue;
        };
        if !t.actions.contains_key(&w.action) {
            problems.push(format!("The undo window on `{}.{}` names an action {} doesn't have. Name one of its actions.", w.ty, w.action, w.ty));
        }
        if finalizing.contains(&(w.ty.clone(), w.action.clone())) {
            problems.push(format!("`{}.{}` finalizes a document, which takes its number as it runs, so it can't wait. Take its undo window out.", w.ty, w.action));
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn yaml(text: &str) -> Yaml {
        serde_norway::from_str(text).unwrap()
    }

    #[test]
    fn a_window_needs_a_type_an_action_and_a_wait_of_up_to_a_day() {
        assert!(check_shape(&yaml("undo_windows:\n  - { type: Invoice, action: send_reminder, delay_seconds: 300 }\n")).is_empty());
        let problems = check_shape(&yaml("undo_windows:\n  - { type: Invoice, delay_seconds: 0, after: 3 }\n  - { type: A, action: b, delay_seconds: 90000 }\n  - { type: A, action: b, delay_seconds: 60 }\n"));
        assert!(problems.iter().any(|p| p.contains("`after`")), "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("needs `type` and `action`")), "{problems:?}");
        assert_eq!(problems.iter().filter(|p| p.contains("needs `delay_seconds`")).count(), 2, "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("two undo windows")), "{problems:?}");
        assert_eq!(check_shape(&yaml("undo_windows: 5\n")).len(), 1);
    }

    #[test]
    fn the_wait_is_the_installed_apps_and_never_past_a_day() {
        let apps = vec![json!({ "app": "crm", "undo_windows": [{ "type": "Lead", "action": "set_callback", "delay_seconds": 120 }] })];
        assert_eq!(delay_of(&apps, "Lead", "set_callback"), Some(120));
        assert_eq!(delay_of(&apps, "Lead", "edit"), None);
        assert_eq!(delay_of(&[json!({ "undo_windows": [{ "type": "A", "action": "b", "delay_seconds": 999_999 }] })], "A", "b"), Some(LONGEST_WAIT));
    }
}
