//! The toolkit's list of tools, as models and MCP clients are shown it, kept as a snapshot: every tool's name,
//! description and input schema, who it's listed for, and every name the engine answers. Each tool is registered
//! beside its handler, so this is what says moving one didn't change what anyone sees or can call. Needs no store.

use sepia_engine::{tools, toolset};
use serde_json::{Value, json};
use std::path::Path;

fn names(list: &Value) -> Vec<String> {
    list.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
}

/// Everything a caller can tell about the toolkit without a store.
fn toolkit() -> Value {
    json!({
        "definitions": tools::definitions(),
        "agent_definitions": tools::agent_definitions(),
        "for_person": tools::definitions_for("person"),
        "listed": {
            "agent": names(&tools::definitions_for("agent")),
            "service": names(&tools::definitions_for("service")),
            "channel": names(&tools::definitions_for("channel")),
            "public": names(&tools::definitions_for("public")),
        },
        "core": toolset::CORE,
        "eyes_only": toolset::EYES_ONLY,
        "instructions": tools::INSTRUCTIONS,
        "dispatched": tools::dispatched(),
    })
}

#[test]
fn every_tool_is_listed_and_answered_as_the_snapshot_says() {
    let kept = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("snapshots").join("toolkit.json");
    let now = serde_json::to_string_pretty(&toolkit()).unwrap() + "\n";
    if std::env::var("SEPIA_TOOLKIT_SNAPSHOT").is_ok_and(|v| v == "update") {
        std::fs::write(&kept, &now).unwrap();
        return;
    }
    let before = std::fs::read_to_string(&kept).unwrap_or_default().replace("\r\n", "\n");
    if before != now {
        let (before, now): (Value, Value) = (serde_json::from_str(&before).unwrap_or(Value::Null), serde_json::from_str(&now).unwrap());
        for part in ["definitions", "agent_definitions", "for_person", "listed", "core", "eyes_only", "instructions", "dispatched"] {
            assert_eq!(before[part], now[part], "the toolkit's `{part}` isn't what the snapshot keeps");
        }
        panic!(
            "The toolkit isn't what tests/snapshots/toolkit.json keeps. If the change is meant, run this test with SEPIA_TOOLKIT_SNAPSHOT=update and commit the snapshot."
        );
    }
}

#[test]
fn a_tool_is_listed_once_and_every_listed_tool_is_answered() {
    let dispatched = tools::dispatched();
    for (surface, list) in [("everyone", tools::definitions()), ("agents", tools::agent_definitions()), ("people", tools::definitions_for("person"))] {
        let listed = names(&list);
        for (i, name) in listed.iter().enumerate() {
            assert!(!listed[..i].contains(name), "`{name}` is listed twice for {surface}");
            // decide_batch and import are many calls each, so `Engine::call` runs them itself.
            assert!(dispatched.contains(&name.as_str()) || ["decide_batch", "import"].contains(&name.as_str()), "`{name}` is listed for {surface} but nothing answers it");
        }
    }
}
