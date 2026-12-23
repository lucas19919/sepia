//! Undo windows on a real pack: CRM gives logging an interaction on an opportunity five minutes, as
//! `delay_seconds` in the language since P39, which Sepia reads as it read app.yaml's `undo_windows` before. Installed on two samples, maritime as it
//! is and crm with its Opportunity installed as Deal, a run of it waits, shows its countdown to whoever may run it, goes
//! ahead when its time is up, and can be stopped until then. Nothing here knows either sample's business. Needs the
//! containers from `docker compose up` in `deploy/`.
//!
//! Fiona is a senior, and logs each interaction. On maritime Clara, at internal, may log one too, and stops it; on crm
//! a deal is with a customer in the sales compartment, which Clara isn't in, so Rosa, who manages Sepia, stops it.
//! Paul is at public, and sees none of it on either.

use crate::apps::{CRM_CUSTOMERS, World, made, run};
use sepia_engine::{Actor, Engine, waits};
use serde_json::{Value, json};

fn soon(e: &mut Engine<'_>, who: &Actor) -> Vec<i64> {
    let decisions = e.call(who, "decisions", &json!({}));
    decisions["going_ahead_soon"].as_array().unwrap_or_else(|| panic!("{decisions}")).iter().map(|r| r["run"].as_i64().unwrap()).collect()
}

/// Logs an interaction on a new opportunity of type `ty`, twice, stops one as `stopper`, lets the other go ahead, and
/// checks what each reader sees: `stopper` and Fiona see it, and everyone in `hidden_from` sees nothing of it.
fn a_logged_interaction_waits_and_can_be_stopped(w: &World, ty: &str, client: Value, stopper: &str, hidden_from: &[&str]) {
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (fiona, other) = (w.person(&mut e, "fiona"), w.person(&mut e, stopper));
    let mut params = json!({ "name": "Harbour survey" });
    params.as_object_mut().unwrap().extend(client.as_object().unwrap().clone());
    let created = run(&mut e, &fiona, json!({ "type": ty }), "new", params, "opp-1");
    let opportunity = made(&created);
    let interactions = w.count("SELECT count(*) FROM objects.\"Interaction\"");

    // Logging one waits five minutes, with a countdown, and nothing is written yet.
    let logged = |e: &mut Engine<'_>, key: &str| run(e, &fiona, json!({ "object": opportunity }), "log_interaction", json!({ "kind": "call", "summary": "Agreed the survey dates." }), key);
    let first = logged(&mut e, "log-1");
    assert_eq!(first["state"], "scheduled", "{first}");
    assert!((295..=300).contains(&first["seconds_left"].as_i64().unwrap()), "{first}");
    let id = first["run"].as_i64().unwrap();
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Interaction\""), interactions);

    // Both who may run it see it going ahead soon; whoever can't read the record sees nothing, and can't stop it.
    assert_eq!(soon(&mut e, &fiona), [id]);
    assert_eq!(soon(&mut e, &other), [id]);
    for hidden in hidden_from {
        let them = w.person(&mut e, hidden);
        assert_eq!(soon(&mut e, &them), Vec::<i64>::new(), "{hidden} sees it");
        assert_eq!(e.call(&them, "stop_run", &json!({ "id": id })), e.call(&them, "stop_run", &json!({ "id": 99_999 })));
    }

    // The other person stops it: nothing is written, and it says who did, on the record and to Fiona.
    let stopped = e.call(&other, "stop_run", &json!({ "id": id }));
    assert_eq!((stopped["state"].as_str(), stopped["stopped_by"].as_str()), (Some("stopped"), Some(stopper)), "{stopped}");
    w.client().execute("UPDATE sepia.runs SET goes_at = now() - interval '1 second' WHERE id = $1", &[&id]).unwrap();
    waits::go_ahead_due(&mut e);
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Interaction\""), interactions);
    let history = e.call(&fiona, "read", &json!({ "object": opportunity }))["history"].to_string();
    assert!(history.contains(&format!("\"stopped_by\":\"{stopper}\"")), "{history}");

    // Logged again, and left, it goes ahead when its time is up, as Fiona.
    let again = logged(&mut e, "log-2")["run"].as_i64().unwrap();
    w.client().execute("UPDATE sepia.runs SET goes_at = now() - interval '1 second' WHERE id = $1", &[&again]).unwrap();
    let went = waits::go_ahead_due(&mut e);
    assert_eq!(went["went"][0]["state"], "done", "{went}");
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Interaction\""), interactions + 1);
    assert_eq!(e.call(&other, "proposal", &json!({ "id": again }))["state"], "done");
    assert_eq!(soon(&mut e, &fiona), Vec::<i64>::new());
}

#[test]
fn on_maritime_crms_logged_interaction_waits_out_its_window() {
    let w = World::new("samples/maritime/model", "");
    w.change(json!({ "install_app": "crm" }));
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    let client = made(&run(&mut e, &fiona, json!({ "type": "Client" }), "new", json!({ "name": "Kestrel Shipping" }), "client-1"));
    drop(e);
    a_logged_interaction_waits_and_can_be_stopped(&w, "Opportunity", json!({ "client": client }), "clara", &["paul"]);
}

#[test]
fn on_crm_the_window_follows_opportunity_installed_as_deal() {
    let w = World::new("samples/crm", CRM_CUSTOMERS);
    w.change(json!({ "install_app": "crm", "joins": { "Client": { "take_over": "Customer" }, "Opportunity": { "as": "Deal" } } }));
    // crm's own Opportunity has no window: only the app's, under the name it took.
    let live = w.live_model();
    let review: Value = w.client().query_one("SELECT review FROM sepia.model_releases ORDER BY number DESC LIMIT 1", &[]).unwrap().get(0);
    let windows = sepia_schema::waits::windows(&sepia_schema::meaning::with_language(sepia_schema::apps::installed(&review), &live.ontology));
    assert_eq!(windows.iter().map(|w| (w.ty.as_str(), w.action.as_str(), w.delay_seconds)).collect::<Vec<_>>(), [("Deal", "log_interaction", 300)]);
    assert!(live.ontology.object_types.contains_key("Opportunity"));
    a_logged_interaction_waits_and_can_be_stopped(&w, "Deal", json!({ "customer": "Customer/crm:001A" }), "rosa", &["clara", "paul"]);
}
