//! `sepia-worker eval run` replays an agent on one of its eval sets, as the engine does when someone
//! presses Run on the agent's Evaluations: in a dry run, at what the agent and its model may read, with nothing written
//! and nothing put in the outbox. It goes through `Engine::call` as the person named with `--as`, so the guard checks
//! they may run it and the run is on the audit log as theirs, exactly as from the app.
//!
//! `sepia-worker eval show` prints the agent's Evaluations as that person may read them: its sets, its runs scored
//! over the cases they may read, and the latest run's cases.

use crate::Problem;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub const USAGE: &str = "  sepia-worker eval run MODEL_DIR --store CONNECTION --as PERSON --agent AGENT --set SET [--endpoint ENDPOINT]
  sepia-worker eval show MODEL_DIR --store CONNECTION --as PERSON --agent AGENT [--run RUN]
  replays an agent on an eval set in a dry run, nothing written and nothing in the outbox, and scores it";

fn problem(code: &str, path: &str, message: impl Into<String>, fix: impl Into<String>) -> Vec<Problem> {
    vec![Problem::new(code, path, message, fix)]
}

/// Runs `eval ...`, or gives `None` when it isn't asked for right, for the usage to be printed.
pub fn cli(args: Vec<String>) -> Option<Result<Value, Vec<Problem>>> {
    let mut words = args.into_iter();
    let command = words.next()?;
    if command != "run" && command != "show" {
        return None;
    }
    let model = PathBuf::from(words.next()?);
    let (mut store, mut person, mut agent, mut set, mut endpoint, mut run) = (None, None, None, None, None, None);
    while let Some(flag) = words.next() {
        let value = words.next()?;
        match flag.as_str() {
            "--store" => store = Some(value),
            "--as" => person = Some(value),
            "--agent" => agent = Some(value),
            "--set" => set = Some(value),
            "--endpoint" => endpoint = Some(value),
            "--run" => run = Some(value),
            _ => return None,
        }
    }
    let (store, person, agent) = (store?, person?, agent?);
    let mut asked = json!({ "agent": agent });
    if command == "run" {
        let Ok(set) = set?.parse::<i64>() else {
            return Some(Err(problem("bad_set", "--set", "`--set` is an eval set's number.", "Give the number its Evaluations show, or `eval show` prints.")));
        };
        asked["set"] = json!(set);
        if let Some(endpoint) = endpoint {
            asked["endpoint"] = json!(endpoint);
        }
    } else if let Some(run) = run {
        let Ok(run) = run.parse::<i64>() else {
            return Some(Err(problem("bad_run", "--run", "`--run` is a run's number.", "Give the number `eval show` prints for it.")));
        };
        asked["run"] = json!(run);
    }
    Some(call(&model, &store, &person, if command == "run" { "run_agent_eval" } else { "agent_evals" }, &asked))
}

/// One call through the engine's guard, as a person.
fn call(model: &Path, store: &str, person: &str, tool: &str, args: &Value) -> Result<Value, Vec<Problem>> {
    let inputs = sepia_ontology::read_dir(model).map_err(|e| problem("cannot_read", &model.display().to_string(), format!("Can't read the model: {e}"), "Point at the live model's folder."))?;
    let compiled = sepia_ontology::compile_full(&inputs).map_err(|_| problem("model_broken", "MODEL_DIR", "The model doesn't compile, so nothing was run.", "Fix the model in Build, then run it again."))?;
    let mut client = postgres::Client::connect(store, postgres::NoTls).map_err(|_| problem("no_store", "--store", "The store couldn't be reached.", "Check the connection given with --store, and that the store is up."))?;
    let actor = sepia_engine::actors::current(&mut client, &compiled.ontology, person)
        .map_err(|_| problem("no_person", "--as", format!("There's no account called `{person}` that can be used."), "Give the id of a person in Settings → People."))?;
    if actor.kind != "person" {
        return Err(problem("people_only", "--as", "An agent is evaluated by a person.", "Give the id of the person it works for, or of someone who may manage."));
    }
    let mut engine = sepia_engine::Engine::open(&compiled, store).map_err(|_| problem("no_store", "--store", "The engine couldn't open the store.", "Check the store is the one this model was synced into."))?;
    let answer = engine.call(&actor, tool, args);
    match answer["error"].as_str() {
        Some(code) => Err(problem(code, tool, answer["message"].as_str().unwrap_or("It was refused."), answer["fix"].as_str().unwrap_or("Read the message, and try again."))),
        None => Ok(answer),
    }
}
