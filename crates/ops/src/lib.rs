//! Operational subsystems separated from `sepia-engine`:
//! - `managed`: managed services (`ManagedService` / `Provisioner` trait for Stalwart mail, Garage S3, DNS)
//! - `backups`: encrypted multi-destination backups and restore verification (dispatched via `sepia.jobs`)
//! - `studio`: LoRA Fine-Tuning Studio (dataset export, training jobs via `sepia.jobs`, clearance-tiered routing)
//! - `datasets`: SFT / DPO training dataset exports

pub mod backups;
pub mod datasets;
pub mod managed;
pub mod studio;

use sepia_engine::ops_hooks::{self, OpsHooks};
use sepia_engine::{Actor, Engine};
use serde_json::{Value, json};

/// Registers `sepia-ops` hooks into `sepia-engine` (person-change reconciliation for managed mail,
/// backup destination sealing via Connect, and operational Build AI tools).
pub fn register() {
    ops_hooks::register(OpsHooks {
        person_changed: managed::mail::person_changed,
        seal_backup_destination: backups::seal_destination,
        build_tool,
    });
}

fn build_tool(
    engine: &mut Engine<'_>,
    actor: &Actor,
    person: &Actor,
    tool: &str,
    args: &Value,
    _drafting: Option<&str>,
) -> Option<Value> {
    Some(match tool {
        "managed_services" => managed::overview(engine, person),
        "turn_on_storage" => managed::turn_on(
            engine,
            person,
            "garage",
            &json!({ "name": "files", "capability": "blob_store", "settings": { "gigabytes": args["gigabytes"] } }),
        ),
        "backup_status" => backups::overview(engine, person),
        "add_backup_destination" => backups::here_by_ai(engine, person),
        "back_up_now" => backups::run_now(engine, person, &json!({ "do": "backup" })),
        "check_restore" => backups::run_now(engine, person, &json!({ "do": "check" })),
        "set_backup_retention" => backups::set(engine, person, args),
        "mail_server_status" => managed::mail::status(engine, actor),
        "check_mail_dns" => managed::mail::check_dns(engine, actor),
        "test_mail_server" => managed::mail::test(engine, actor),
        "set_shared_mailbox" => managed::mail::set_shared(engine, actor, args),
        "turn_on_mail_server" => managed::mail::turn_on(engine, actor, args),
        "set_mail_sending" => managed::mail::set_sending(engine, actor, &json!({ "relay": args["relay"] })),
        _ => return None,
    })
}
