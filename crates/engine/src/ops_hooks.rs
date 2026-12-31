//! Hooks allowing operational subsystems (`sepia-ops`: managed services, backups) to plug into
//! `sepia-engine` without introducing a circular crate dependency.

use crate::Engine;
use crate::actors::Actor;
use serde_json::{Value, json};
use std::sync::OnceLock;

/// Callbacks registered by `sepia-ops` on startup (and lazily on first ops call in tests).
pub struct OpsHooks {
    pub person_changed: fn(&mut Engine<'_>, &Actor),
    pub seal_backup_destination: fn(&mut Engine<'_>, &Actor, &str, &str, &str, &Value, bool) -> Value,
    pub build_tool: fn(&mut Engine<'_>, &Actor, &Actor, &str, &Value, Option<&str>) -> Option<Value>,
}

static HOOKS: OnceLock<OpsHooks> = OnceLock::new();

/// Registers the operational subsystem hooks. Safe to call multiple times; subsequent calls are no-ops.
pub fn register(hooks: OpsHooks) {
    let _ = HOOKS.set(hooks);
}

pub(crate) fn person_changed(engine: &mut Engine<'_>, by: &Actor) {
    if let Some(hooks) = HOOKS.get() {
        (hooks.person_changed)(engine, by);
    }
}

pub(crate) fn seal_backup_destination(
    engine: &mut Engine<'_>,
    actor: &Actor,
    name: &str,
    kind: &str,
    label: &str,
    login: &Value,
    check: bool,
) -> Value {
    match HOOKS.get() {
        Some(hooks) => (hooks.seal_backup_destination)(engine, actor, name, kind, label, login, check),
        None => json!({
            "error": "not_available",
            "message": "Backups aren't wired into this process.",
            "fix": "Start Sepia through sepia-http (or call sepia_ops::register())."
        }),
    }
}

pub(crate) fn build_tool(
    engine: &mut Engine<'_>,
    actor: &Actor,
    person: &Actor,
    tool: &str,
    args: &Value,
    drafting: Option<&str>,
) -> Option<Value> {
    HOOKS.get().and_then(|hooks| (hooks.build_tool)(engine, actor, person, tool, args, drafting))
}

/// Pure clearance check for whether an actor may open a managed mailbox.
pub fn may_open_mailbox(
    actor: &Actor,
    role: Option<&str>,
    kind: &str,
    owner: Option<&str>,
    level: i32,
    roles: &[String],
    shared_with: &[String],
) -> bool {
    if (actor.clearance.level as i32) < level {
        return false;
    }
    match kind {
        "personal" => actor.kind == "person" && (owner == Some(actor.id.as_str()) || shared_with.contains(&actor.id)),
        "shared" => roles.is_empty() || role.is_some_and(|r| roles.iter().any(|x| x == r)),
        _ => false,
    }
}
