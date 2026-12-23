//! Language 0.2: what an app means is in the language. Every sample, as a `0.1`
//! model, compiles unchanged, and as `0.2`. The seven packs are `0.2`: their ontology.yaml says what app.yaml said
//! before (documents, public pages, undo windows and the systems they need), and Sepia reads it into exactly what it
//! read from app.yaml, so it runs as it did. The `0.1` packs Sepia shipped before, kept in `tests/packs_0_1`, still
//! install, for rollbacks and for a workspace's packs saved before. Email's threads and Drive's files are the
//! language's standard interfaces.

use sepia_ontology::{Inputs, compile_full, read_dir};
use sepia_schema::apps::{self, Installed, MEANING_KEYS, Pack, check_pack, check_views, install_with, read_pack};
use sepia_schema::{documents, meaning, public, waits};
use serde_json::{Value, json};
use serde_norway::Value as Yaml;
use std::path::{Path, PathBuf};

const SAMPLES: [&str; 4] = ["adventureworks", "crm", "maritime/model", "unseen/model"];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A sample as a `0.1` model: as it is, or, for one that names its types' icons (a `0.2` word, since the frame of
/// 2026-12-19), with those left out and its language put back, so these tests still read a `0.1` model.
fn sample(name: &str) -> Inputs {
    let mut inputs = read_dir(&repo().join("samples").join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    if inputs.ontology.starts_with("language: \"0.2\"") {
        let lines: Vec<&str> = inputs.ontology.lines().filter(|l| !l.trim_start().starts_with("icon: ")).collect();
        inputs.ontology = lines.join("\n").replacen("language: \"0.2\"", "language: \"0.1\"", 1);
    }
    inputs
}

#[test]
fn every_sample_compiles_as_it_is() {
    for name in SAMPLES {
        let inputs = read_dir(&repo().join("samples").join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        compile_full(&inputs).unwrap_or_else(|o| panic!("{name} doesn't compile: {:#?}", o.errors));
    }
}

/// A pack Sepia ships, or with `old`, the `0.1` one it shipped before.
fn pack_in(name: &str, old: bool) -> Pack {
    let dir = if old { Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/packs_0_1").join(name) } else { repo().join("samples/apps").join(name) };
    read_pack(&dir).unwrap_or_else(|e| panic!("{name}: {e}"))
}

#[test]
fn every_sample_compiles_as_it_did_and_as_0_2() {
    for name in SAMPLES {
        let inputs = sample(name);
        let compiled = compile_full(&inputs).unwrap_or_else(|o| panic!("{name} doesn't compile: {:#?}", o.errors));
        assert_eq!(compiled.ontology.language, "0.1", "{name}");
        // A 0.1 model reads as it always has: nothing 0.2 adds is in it.
        assert!(compiled.model.get("needs_capability").is_none(), "{name}");
        for (ty, t) in compiled.model["object_types"].as_object().unwrap() {
            for (action, a) in t["actions"].as_object().unwrap() {
                for key in ["delay_seconds", "freeze", "sequence", "render", "archive_to", "public", "deletes"] {
                    assert!(a.get(key).is_none(), "{name}'s {ty}.{action} has `{key}`");
                }
            }
        }
        // Everything a 0.1 model says means the same in 0.2.
        let as_0_2 = Inputs { ontology: inputs.ontology.replacen("language: \"0.1\"", "language: \"0.2\"", 1), ..inputs.clone() };
        let again = compile_full(&as_0_2).unwrap_or_else(|o| panic!("{name} as 0.2 doesn't compile: {:#?}", o.errors));
        assert_eq!(again.ontology.language, "0.2");
    }
}

/// The joins CRM installs with on a sample, and those a pack with its own `Invoice` takes where the sample has one.
fn joins(sample: &str, pack: &str) -> Value {
    match (sample, pack) {
        ("crm", "crm") => json!({ "Client": { "take_over": "Customer" }, "Opportunity": { "as": "Deal" } }),
        ("crm", "billing" | "projects") => json!({ "Invoice": { "as": "AppInvoice" } }),
        _ => json!({}),
    }
}

/// Installs a pack into a sample as the worker would, after CRM where it needs it, and compiles the result.
fn installed(sample_name: &str, name: &str, old: bool) -> (sepia_ontology::Compiled, Installed) {
    let live = sample(sample_name);
    let mut connectors = live.connectors.clone();
    let (ontology, bindings, needed) = if name == "crm" {
        (live.ontology.clone(), live.bindings.clone().unwrap_or_default(), Vec::new())
    } else {
        let (_, crm) = installed(sample_name, "crm", old);
        connectors = crm.connectors.clone();
        (crm.ontology, crm.bindings, vec![crm.record])
    };
    let p = pack_in(name, old);
    let done = install_with(&ontology, &bindings, &connectors, &p, &joins(sample_name, name), &needed).unwrap_or_else(|e| panic!("{name} doesn't install on {sample_name}: {e}"));
    let compiled = compile_full(&Inputs { ontology: done.ontology.clone(), bindings: Some(done.bindings.clone()), connectors: done.connectors.clone() })
        .unwrap_or_else(|o| panic!("{name} on {sample_name} doesn't compile: {:#?}", o.errors));
    (compiled, done)
}

const PACKS: [&str; 8] = ["crm", "billing", "drive", "email", "projects", "subscriptions", "web_delivery", "backups"];

#[test]
fn every_pack_is_0_2_and_its_app_yaml_only_lays_out_its_screens() {
    for name in PACKS {
        let p = pack_in(name, false);
        assert!(p.is_0_2(), "{name} is a 0.2 pack");
        assert_eq!(check_pack(&p), Vec::<String>::new(), "{name}'s app.yaml");
        for key in MEANING_KEYS {
            assert!(p.app.get(key).is_none(), "{name}'s app.yaml still says `{key}`, which the language says now");
        }
        // Every pack passes the gates a pack a workspace or an AI wrote passes: one checker for all.
        assert_eq!(apps::custom_problems(&p, ""), Vec::<String>::new(), "{name}");
        for sample_name in ["maritime/model", "crm"] {
            let (compiled, done) = installed(sample_name, name, false);
            assert_eq!(compiled.ontology.language, "0.2", "{name} raises {sample_name} to 0.2");
            assert_eq!(apps::installed_problems(&done, &compiled), Vec::<String>::new(), "{name} on {sample_name}");
        }
    }
}

/// What the `0.1` pack's app.yaml said, and what the `0.2` pack's language says, read as Sepia runs them.
/// Only the app's own, in a stable order, since Sepia finds each by its type and action.
fn meant(sample_name: &str, name: &str, old: bool) -> (Vec<String>, Vec<String>, Vec<String>) {
    let (compiled, done) = installed(sample_name, name, old);
    let records: Vec<Value> = meaning::with_language(vec![done.record], &compiled.ontology).into_iter().filter(|r| r["app"] == name).collect();
    let sorted = |mut v: Vec<String>| {
        v.sort();
        v
    };
    (
        sorted(documents::specs(&records).iter().map(|s| format!("{s:?}")).collect()),
        sorted(waits::windows(&records).iter().map(|w| format!("{w:?}")).collect()),
        sorted(public::pages(&records).iter().map(|p| format!("{p:?}")).collect()),
    )
}

#[test]
fn what_the_language_says_is_what_app_yaml_said() {
    let mut said = (0, 0, 0);
    for sample_name in ["maritime/model", "crm"] {
        for name in ["crm", "billing", "email"] {
            let (now, before) = (meant(sample_name, name, false), meant(sample_name, name, true));
            if name != "email" {
                assert_eq!(now, before, "{name} on {sample_name}");
                continue;
            }
            // Email holds all it held, and a message it sends waits 2 minutes, which the 0.1 pack didn't say.
            assert_eq!((&now.0, &now.2), (&before.0, &before.2), "email on {sample_name}");
            let added: Vec<&String> = now.1.iter().filter(|w| !before.1.contains(w)).collect();
            assert!(before.1.iter().all(|w| now.1.contains(w)), "email on {sample_name} lost a window: {now:?}");
            for action in ["forward", "send_email", "send_reply"] {
                assert!(added.iter().any(|w| w.contains(&format!("action: \"{action}\", delay_seconds: 120"))), "{action}: {added:?}");
            }
            assert_eq!(added.len(), 3, "{added:?}");
        }
        for name in PACKS {
            let (compiled, done) = installed(sample_name, name, false);
            let records: Vec<Value> = meaning::with_language(vec![done.record], &compiled.ontology).into_iter().filter(|r| r["app"] == name).collect();
            said.0 += documents::specs(&records).len();
            said.1 += waits::windows(&records).len();
            said.2 += public::pages(&records).len();
        }
    }
    // On both samples: Billing finalizes three kinds of document and signs one, CRM has a request form, CRM has an undo
    // window, and Email four: closing a thread, and each of its three ways of sending.
    assert_eq!(said, (6, 10, 4), "documents, undo windows and public pages said in 0.2");
}

#[test]
fn a_0_1_pack_and_its_app_yaml_still_install() {
    for sample_name in ["maritime/model", "crm"] {
        for name in ["crm", "billing", "email"] {
            let p = pack_in(name, true);
            assert!(!p.is_0_2());
            assert_eq!(check_pack(&p), Vec::<String>::new(), "{name}");
            let (compiled, done) = installed(sample_name, name, true);
            assert_eq!(compiled.ontology.language, "0.1", "a 0.1 pack leaves {sample_name} as it was");
            assert_eq!(apps::installed_problems(&done, &compiled), Vec::<String>::new(), "{name} on {sample_name}");
            // What it needs, said in app.yaml, is the capability that says it now.
            let (needs, optional) = p.capabilities();
            match name {
                "crm" => assert_eq!((needs, optional), (vec![], vec!["crm".to_string()])),
                "email" => assert_eq!((needs, optional), (vec!["mailbox".to_string()], vec![])),
                _ => assert_eq!((needs, optional), (vec![], vec![])),
            }
        }
    }
    // A 0.2 pack can't say in app.yaml what the language says, and is told where to say it.
    let mut p = pack_in("email", false);
    p.app.as_mapping_mut().unwrap().insert("undo_windows".into(), serde_norway::from_str("[{ type: Email, action: close, delay_seconds: 60 }]").unwrap());
    let problems = check_pack(&p);
    assert!(problems.iter().any(|m| m.contains("`delay_seconds` on the action")), "{problems:?}");
}

#[test]
fn a_thread_is_the_languages_threadable_and_a_file_its_file_item() {
    let (interfaces, capabilities) = sepia_ontology::load::standard();
    assert_eq!(apps::thread_states(), interfaces["Threadable"].properties["state"].values);
    assert_eq!(capabilities["mailbox"].fills, ["Threadable"]);
    assert_eq!(capabilities["blob_store"].fills, ["FileItem", "FileContainer"]);
    for sample_name in ["maritime/model", "crm"] {
        let (compiled, _) = installed(sample_name, "email", false);
        assert!(apps::is_a_thread(&compiled.ontology, "Email"), "{:?}", apps::thread_problems(&compiled.ontology, "Email"));
        // The 0.1 Email is a thread by its shape, as it always was.
        let (compiled, _) = installed(sample_name, "email", true);
        assert!(apps::is_a_thread(&compiled.ontology, "Email"), "{:?}", apps::thread_problems(&compiled.ontology, "Email"));
        let (compiled, _) = installed(sample_name, "drive", false);
        assert_eq!(apps::interface_problems(&compiled.ontology, "File", "FileItem"), Vec::<String>::new());
        assert_eq!(apps::interface_problems(&compiled.ontology, "Folder", "FileContainer"), Vec::<String>::new());
        // A type that isn't one says what it's missing, each with its fix.
        let missing = apps::thread_problems(&compiled.ontology, "File");
        assert!(missing.iter().any(|m| m.contains("no `subject`")), "{missing:?}");
    }
    // A thread view over a type missing what the mailbox fills is refused, naming what's missing.
    let (compiled, done) = installed("maritime/model", "email", false);
    let mut model: Yaml = serde_norway::from_str(&done.ontology).unwrap();
    model["object_types"]["Email"]["properties"].as_mapping_mut().unwrap().remove("last_message_id");
    let refused = compile_full(&Inputs { ontology: serde_norway::to_string(&model).unwrap(), bindings: Some(done.bindings.clone()), connectors: done.connectors.clone() }).unwrap_err();
    let missing = refused.errors.iter().find(|d| d.code == "interface_member_missing").expect("last_message_id is missing");
    assert!(missing.message.contains("last_message_id") && !missing.fix.is_empty(), "{missing:?}");
    let views: Yaml = serde_norway::from_str("name: Mail\nicon: mail\nentries:\n  - { name: threads, view: thread, type: Folder }\n").unwrap();
    let (drive, _) = installed("maritime/model", "drive", false);
    let problems = check_views(&views, &drive.ontology);
    assert!(problems.iter().any(|p| p.contains("Threadable") && p.contains("no `subject`")), "{problems:?}");
    assert!(compiled.ontology.object_types["Email"].implements.iter().any(|i| i.interface == "Threadable"));
}

#[test]
fn capabilities_join_the_model_and_leave_with_the_app() {
    // Drive goes in after CRM, and needs a file store.
    let (compiled, drive) = installed("maritime/model", "drive", false);
    let (_, crm) = installed("maritime/model", "crm", false);
    assert_eq!(compiled.ontology.needs_capability, ["blob_store"]);
    assert!(compiled.profiles["lake"].meets.iter().any(|m| m == "blob_store"));
    // Billing may file in a file store, which Drive needs already, so it stays needed.
    let both = install_with(&drive.ontology, &drive.bindings, &drive.connectors, &pack_in("billing", false), &json!({}), &[crm.record.clone()]).unwrap();
    let compiled = compile_full(&Inputs { ontology: both.ontology.clone(), bindings: Some(both.bindings.clone()), connectors: both.connectors.clone() }).unwrap();
    assert_eq!(compiled.ontology.needs_capability, ["blob_store"]);
    assert_eq!(compiled.ontology.optional_capability, ["crm"]);
    // Taking Drive out leaves the file store as one Billing may use, since its documents are filed in one.
    let without = apps::uninstall(&both.ontology, &drive.record).unwrap();
    let bindings = apps::uninstall_bindings(&both.bindings, &drive.record).unwrap();
    let connectors = apps::uninstall_connectors(&both.connectors, &drive.record, &bindings);
    let compiled = compile_full(&Inputs { ontology: without, bindings: Some(bindings), connectors }).unwrap_or_else(|o| panic!("{:#?}", o.errors));
    assert!(compiled.ontology.needs_capability.is_empty());
    assert!(compiled.ontology.optional_capability.contains(&"blob_store".to_string()) && compiled.ontology.optional_capability.contains(&"crm".to_string()));
    // CRM's own capability goes with it.
    let without = apps::uninstall(&crm.ontology, &crm.record).unwrap();
    assert!(!without.contains("capabilities:") && !without.contains("- crm"), "{without}");
}
