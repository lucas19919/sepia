//! How the tools that act are described to whoever calls them.

use crate::tools::record_param;
use serde_json::{Value, json};

pub(super) fn flags_definition() -> Value {
    json!({
        "name": "flags",
        "description": "Lists open flags, most severe first, with `total` saying how many there are: what a rule or someone says needs looking at. Give a type, rule or severity to narrow it down. You only see flags you could read everything behind, so there may be others.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "type": { "type": "string" },
                "rule": { "type": "string" },
                "severity": { "type": "string", "enum": ["low", "medium", "high"] },
                "filter": { "type": "string", "description": "A condition on the flagged records, as `query` takes one. Needs `type`." },
                "counts": { "type": "boolean", "description": "Gives how many are open for each rule, instead of the flags." },
                "limit": { "type": "integer" },
                "offset": { "type": "integer" }
            }
        }
    })
}

pub(super) fn prepare_action_definition() -> Value {
    json!({
        "name": "prepare_action",
        "description": "Returns what you need to decide on an action: when it's the right thing to do, the values to read first, its parameters, how many eyes it needs, and whether it's allowed. Give params to check them too. Nothing changes.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "object": record_param(),
                "type": { "type": "string", "description": "Instead of `object`, for an action that creates a record." },
                "action": { "type": "string" },
                "params": { "type": "object" }
            },
            "required": ["action"]
        }
    })
}

pub(super) fn run_action_definition() -> Value {
    json!({
        "name": "run_action",
        "description": "Runs an action. It comes back `done`, `waiting` for a person to approve it, or `pending` while it's sent to another system, and a run id to check with `proposal`. Say why in `reason`, which people will read. `key` is any text you choose for this attempt: asking again with the same key gives the same run, so a retry can't do it twice. Give `on_behalf_of` if a person asked for this, because they can't then approve it.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "object": record_param(),
                "type": { "type": "string", "description": "Instead of `object`, for an action that creates a record." },
                "action": { "type": "string" },
                "params": { "type": "object", "description": "Money is written {\"amount\": 200, \"currency\": \"USD\"}, a date 2026-07-01, and a record Type/id." },
                "reason": { "type": "string" },
                "evidence": { "description": "What backs this up: records, values and where they came from." },
                "quotes": quotes_param(),
                "key": { "type": "string" },
                "on_behalf_of": { "type": "string" }
            },
            "required": ["action", "reason", "key"]
        }
    })
}

/// How an action is told where its inputs were read in a document, the same for `run_action` and a type's own tools.
pub(crate) fn quotes_param() -> Value {
    json!({
        "type": "object",
        "description": "For each input you read from a document, where: {\"input\": {\"cite\": \"Document/<id>#chunk.<n>\", \"text\": \"the passage's own words that hold the value\", \"confidence\": 0.9}}. A value a model read waits for a person to confirm it, unless its agent has earned room to run the action alone."
    })
}

pub(super) fn proposal_definition() -> Value {
    json!({
        "name": "proposal",
        "description": "Checks a run: whether it's waiting, approved, sent, done, rejected or unknown, and who decided. Give `withdraw: true` to take back something you proposed, until it's decided.",
        "inputSchema": { "type": "object", "properties": { "id": { "type": "integer" }, "withdraw": { "type": "boolean" } }, "required": ["id"] }
    })
}

pub(super) fn proposals_definition() -> Value {
    json!({
        "name": "proposals",
        "description": "Lists runs that need a person: those waiting for approval and those whose outcome is unknown. Give `state` for just one of them, and `type` for those on one type's records.",
        "inputSchema": { "type": "object", "properties": { "state": { "type": "string", "enum": ["waiting", "pending", "unknown"] }, "type": { "type": "string" } } }
    })
}

pub(super) fn undo_definition() -> Value {
    json!({
        "name": "undo",
        "description": "Reverses a run that's done, by running its undo action with the values saved when it ran. It's an ordinary action, so its limits and eyes apply.",
        "inputSchema": { "type": "object", "properties": { "id": { "type": "integer" }, "reason": { "type": "string" }, "key": { "type": "string" } }, "required": ["id", "reason", "key"] }
    })
}

pub(super) fn flag_definition() -> Value {
    json!({
        "name": "flag",
        "description": "Raises a flag on a record for someone to look at. It stays open until a person closes it, and only someone with your clearance can read it, because it may hold what you've read.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "object": record_param(),
                "severity": { "type": "string", "enum": ["low", "medium", "high"] },
                "message": { "type": "string" },
                "evidence": { "description": "What backs this up: records, values and where they came from." }
            },
            "required": ["object", "severity", "message"]
        }
    })
}

pub(super) fn decide_definition() -> Value {
    json!({
        "name": "decide",
        "description": "Approves or declines a proposal. You can't decide your own, one you asked for, or one from an agent that works for you. A proposal whose inputs were read from a document can be corrected instead: `correct` with `params` declines it and runs the action with your values, keeping where each was read.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "id": { "type": "integer" },
                "decision": { "type": "string", "enum": ["approve", "decline", "correct"] },
                "note": { "type": "string" },
                "params": { "type": "object", "description": "With `correct`: each input read from a document, as it should be." }
            },
            "required": ["id", "decision"]
        }
    })
}

pub(super) fn settle_definition() -> Value {
    json!({
        "name": "settle",
        "description": "Decides a run whose outcome is unknown, once you've checked the other system. `done` means it happened, so its local changes apply. `done_without_changes` means it happened, and its local changes can't or shouldn't apply. `not_done` means it didn't, so nothing changes and it can be tried again.",
        "inputSchema": {
            "type": "object",
            "properties": { "id": { "type": "integer" }, "outcome": { "type": "string", "enum": ["done", "done_without_changes", "not_done"] }, "result": { "type": "object" }, "note": { "type": "string" } },
            "required": ["id", "outcome"]
        }
    })
}

pub(super) fn stop_run_definition() -> Value {
    json!({
        "name": "stop_run",
        "description": "Stops a run that's waiting out its undo window, before it goes ahead, so nothing it would do happens. Whoever may run the action may stop it. The run then says who stopped it.",
        "inputSchema": { "type": "object", "properties": { "id": { "type": "integer" } }, "required": ["id"] }
    })
}

pub(super) fn close_flag_definition() -> Value {
    json!({
        "name": "close_flag",
        "description": "Closes a flag someone raised or a rejected call left. A flag from a rule closes by itself, when its condition stops being true.",
        "inputSchema": { "type": "object", "properties": { "id": { "type": "integer" }, "note": { "type": "string" } }, "required": ["id"] }
    })
}

pub(super) fn note_definition() -> Value {
    json!({
        "name": "note",
        "description": "Writes down something about a record for yourself, such as what you did, what you're waiting for, or what you found. Your notes on a record come back to you the next time you work on it, so write what you'd need to know then. Cite numbers with `facts`, as in give_answer.",
        "inputSchema": {
            "type": "object",
            "properties": { "object": { "type": "string", "description": "A record, written Type/id." }, "text": { "type": "string", "description": "At most 2000 characters." } },
            "required": ["object", "text"]
        }
    })
}

pub(super) fn check_again_definition() -> Value {
    json!({
        "name": "check_again",
        "description": "Comes back to a record later, such as to see whether a supplier answered. In that many days you'll be given the record again with `why` and your notes on it, whatever triggered you this time. Asking again for the same record moves the date.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "object": { "type": "string", "description": "A record, written Type/id." },
                "in_days": { "type": "number", "description": "How many days from now, from 0.01 to 90." },
                "why": { "type": "string", "description": "What to check then, in at most 500 characters." }
            },
            "required": ["object", "in_days", "why"]
        }
    })
}
