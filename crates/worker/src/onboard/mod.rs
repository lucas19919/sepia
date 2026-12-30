//! Onboarding: a connection and a goal become a reviewed model. The profiler reads the sources on this machine, a model
//! drafts types and bindings until they compile and a trial load works, and a person reviews them part by part. What's
//! new or changed and nobody reviewed is published at the highest level, and the rest stays as it's live.
//!
//! - this one: an onboarding as it's saved, the command line, and starting a change;
//! - `draft`: what a model drafts from, and only what it may see of it;
//! - `together`: what joins a change after it started, and putting a change on top of what was published since;
//! - `worked_out`: changes no model drafts: a rollback, a watch's rule, types added, and installing or removing an app;
//! - `apply`: the review, and publishing.

mod apply;
mod draft;
pub mod together;
mod tryout;
mod worked_out;

use crate::Problem;
use crate::profile;
use crate::source::Connectors;
use postgres::Client;
use sepia_ontology::{Inputs, compile_full, read_dir};
use sepia_schema::review::parts_of;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use apply::{approve, packet, publish, remove_samples, up_to_date};
use draft::{draft, run_profile, seed_without_values};
pub use draft::{compile_draft, try_draft};
use worked_out::{custom_pack, start_adding, start_adding_fields, start_editing_views, start_installing, start_rollback, start_uninstalling, start_updating, start_watch};

pub const USAGE: &str = "  sepia-worker onboard start NAME --goal TEXT --source NAME=CONNECTOR ... [--levels a,b,c]
  sepia-worker onboard start NAME --from LIVE_DIR --fix-run RUN | --fix-quarantine TYPE | --goal TEXT [--goal-level N] [--by PERSON]
  sepia-worker onboard start NAME --from LIVE_DIR --roll-back VERSION [--reason TEXT] [--by PERSON]
  sepia-worker onboard start NAME --from LIVE_DIR --watch JSON [--by PERSON]
  sepia-worker onboard start NAME --from LIVE_DIR --add-types YAML [--goal TEXT] [--by PERSON]
  sepia-worker onboard start NAME --from LIVE_DIR --add-fields JSON [--goal TEXT] [--by PERSON]
  sepia-worker onboard start NAME --from LIVE_DIR --install-app PACK_DIR [--joins JSON] [--by PERSON]
  sepia-worker onboard start NAME --from LIVE_DIR --install-custom-app APP [--joins JSON] [--by PERSON]
  sepia-worker onboard start NAME --from LIVE_DIR --update-app PACK_DIR | --update-custom-app APP [--joins JSON] [--by PERSON]
  sepia-worker onboard start NAME --from LIVE_DIR --uninstall-app APP [--by PERSON]
  sepia-worker onboard start NAME --from LIVE_DIR --edit-views APP --views JSON [--by PERSON]
  sepia-worker onboard try-app APP --from LIVE_DIR [--joins JSON]
  sepia-worker onboard profile NAME
  sepia-worker onboard endpoint NAME --endpoint NAME --url URL --model MODEL --runs inside|external --highest-level LEVEL [--compartments A,B] [--key-env VARIABLE]
  sepia-worker onboard draft NAME [--allow-samples --by PERSON]
  sepia-worker onboard join NAME --goal TEXT [--source NAME=CONNECTOR ...] [--from LIVE_DIR] [--by PERSON]
  sepia-worker onboard leave-out NAME
  sepia-worker onboard show NAME
  sepia-worker onboard approve NAME --by PERSON [--part PART ...] [--saw PART=HASH ...]
  sepia-worker onboard request-changes NAME --by PERSON --notes TEXT
  sepia-worker onboard up-to-date NAME --out DIR
  sepia-worker onboard publish NAME --by PERSON --out DIR [--replace] [--over VERSION]
  sepia-worker onboard abandon NAME
  each also takes --store CONNECTION [--work DIR] [--connectors DIR] [--python COMMAND]";

const DEFAULT_LEVELS: [&str; 4] = ["public", "internal", "confidential", "restricted"];

/// Where things are on this machine.
pub struct Place {
    pub store: String,
    pub work: PathBuf,
    pub connectors: Connectors,
}

/// One onboarding, as it's saved.
pub struct Onboarding {
    pub name: String,
    pub goal: String,
    pub levels: Vec<String>,
    pub sources: Vec<(String, String)>,
    pub state: String,
    pub profile: Value,
    /// Who let this run's model see values, if it wasn't cleared for them.
    pub samples_allowed_by: Option<String>,
    /// Whether a model that saw values has written any of the draft, which may then quote them.
    pub draft_saw_values: bool,
    pub ontology: String,
    pub bindings: String,
    /// The draft's version, while it compiles.
    pub version: Option<String>,
    /// What the last trial load found, while the draft hasn't changed since.
    pub trial: Value,
    pub summary: String,
    pub guesses: Value,
    pub notes: Option<String>,
    /// For a draft that starts from the live model: what it's for, the version it started from, and that model's
    /// parts. Null for one that starts from nothing.
    pub seed: Value,
    /// The tables to read of a source, when only some were ticked.
    pub tables: HashMap<String, Vec<String>>,
    /// What joined the change after it started (see `together`). Only written where it's changed, since others add to
    /// it while a draft runs.
    pub joined: Value,
    pub place: Place,
}

fn store_problem(e: impl std::fmt::Display) -> String {
    format!("The store said: {e}")
}

impl Onboarding {
    fn load(client: &mut Client, name: &str, place: Place) -> Result<Self, String> {
        let row = client
            .query_opt(
                "SELECT goal, levels, sources, state, profile, samples_allowed_by, ontology, bindings, version, trial, summary, guesses, notes, draft_saw_values, seed, joined FROM sepia.onboardings WHERE name = $1",
                &[&name],
            )
            .map_err(store_problem)?
            .ok_or_else(|| format!("There's no onboarding called `{name}`. Use `onboard start`."))?;
        let sources: Value = row.get(2);
        let mut job = Self {
            name: name.to_string(),
            goal: row.get(0),
            levels: row.get(1),
            sources: Vec::new(),
            tables: HashMap::new(),
            joined: row.get(15),
            state: row.get(3),
            profile: row.get::<_, Option<Value>>(4).unwrap_or(Value::Null),
            samples_allowed_by: row.get(5),
            ontology: row.get(6),
            bindings: row.get(7),
            version: row.get(8),
            trial: row.get::<_, Option<Value>>(9).unwrap_or(Value::Null),
            summary: row.get(10),
            guesses: row.get(11),
            notes: row.get(12),
            draft_saw_values: row.get(13),
            seed: row.get::<_, Option<Value>>(14).unwrap_or(Value::Null),
            place,
        };
        job.set_sources(&sources);
        Ok(job)
    }

    /// Its sources as the store keeps them, each with the tables to read when only some were ticked.
    pub fn sources_json(&self) -> Value {
        let one = |(name, connector): &(String, String)| match self.tables.get(name) {
            Some(tables) => json!({ "name": name, "connector": connector, "tables": tables }),
            None => json!({ "name": name, "connector": connector }),
        };
        Value::Array(self.sources.iter().map(one).collect())
    }

    pub fn set_sources(&mut self, sources: &Value) {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let list = || sources.as_array().into_iter().flatten();
        self.sources = list().map(|s| (text(&s["name"]), text(&s["connector"]))).collect();
        self.tables = list().filter_map(|s| Some((text(&s["name"]), s["tables"].as_array()?.iter().map(text).collect()))).collect();
    }

    /// What it's for, in every word it was asked in.
    pub fn whole_goal(&self) -> String {
        std::iter::once(self.goal.clone()).chain(together::goals(&self.joined)).collect::<Vec<_>>().join("\n")
    }

    /// Whether this draft started from the live model, to fix it or grow it.
    pub fn starts_from_live(&self) -> bool {
        !self.seed.is_null()
    }

    pub fn save(&self, client: &mut Client) -> Result<(), String> {
        client
            .execute(
                "UPDATE sepia.onboardings SET state = $2, profile = $3, samples_allowed_by = $4, ontology = $5, bindings = $6, version = $7, trial = $8, summary = $9, guesses = $10, notes = $11, draft_saw_values = $12, seed = $13, changed_at = now() WHERE name = $1",
                &[&self.name, &self.state, &self.profile, &self.samples_allowed_by, &self.ontology, &self.bindings, &self.version, &self.trial, &self.summary, &self.guesses, &self.notes, &self.draft_saw_values, &Some(&self.seed).filter(|s| !s.is_null())],
            )
            .map_err(store_problem)?;
        Ok(())
    }

    /// Takes in what working it out again over a later model wrote.
    fn read_again(&mut self, client: &mut Client) -> Result<(), String> {
        let row = client
            .query_one("SELECT ontology, bindings, version, trial, summary, seed, draft_saw_values, sources FROM sepia.onboardings WHERE name = $1", &[&self.name])
            .map_err(store_problem)?;
        self.ontology = row.get(0);
        self.bindings = row.get(1);
        self.version = row.get(2);
        self.trial = row.get::<_, Option<Value>>(3).unwrap_or(Value::Null);
        self.summary = row.get(4);
        self.seed = row.get::<_, Option<Value>>(5).unwrap_or(Value::Null);
        self.draft_saw_values = row.get(6);
        self.set_sources(&row.get(7));
        Ok(())
    }

    pub fn compiled_ok(&self) -> bool {
        self.version.is_some()
    }

    fn inputs(&self) -> Inputs {
        Inputs { ontology: self.ontology.clone(), bindings: Some(self.bindings.clone()).filter(|b| !b.trim().is_empty()), connectors: self.connectors() }
    }

    /// The live model's profiles of the systems its actions call, which a draft from it keeps as they are. A draft from
    /// nothing has none, because it can't call another system. They're in the order of their files' names, as reading the
    /// model's folder gives them, so the version a publish records is the version of the folder it writes.
    pub fn connectors(&self) -> Vec<(String, String)> {
        let mut connectors: Vec<(String, String)> = self.seed["connectors"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| Some((c[0].as_str()?.to_string(), c[1].as_str()?.to_string())))
            .collect();
        connectors.sort_by_key(|(system, _)| format!("{system}.yaml"));
        connectors
    }

    pub fn work(&self) -> PathBuf {
        self.place.work.join(&self.name)
    }

    /// Where the profiles a change reads its sources with are written, beside its samples. A change's name has no dot,
    /// so this is never another change's folder.
    pub fn profiles(&self) -> PathBuf {
        self.place.work.join(format!("{}.profiles", self.name))
    }
}

/// Problems no change to the model fixes: reaching or reading a source, and the store or the worker failing. A
/// connector's words can quote a source's login.
const NOT_THE_MODELS: [&str; 6] = ["source_unreachable", "discover_failed", "read_failed", "store_unreachable", "worker_failed", "cannot_read"];

struct Flags {
    positional: Vec<String>,
    values: HashMap<String, Vec<String>>,
    allow_samples: bool,
    replace: bool,
    /// Whether a change that's there already is worked out again, over a later model than it started from.
    again: bool,
}

impl Flags {
    fn parse(args: Vec<String>) -> Option<Self> {
        let mut flags = Flags { positional: Vec::new(), values: HashMap::new(), allow_samples: false, replace: false, again: false };
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            if arg == "--allow-samples" {
                flags.allow_samples = true;
            } else if arg == "--replace" {
                flags.replace = true;
            } else if let Some(name) = arg.strip_prefix("--") {
                flags.values.entry(name.to_string()).or_default().push(args.next()?);
            } else {
                flags.positional.push(arg);
            }
        }
        Some(flags)
    }

    fn one(&self, name: &str) -> Option<String> {
        self.values.get(name).and_then(|v| v.last()).cloned()
    }

    fn needed(&self, name: &str) -> Result<String, String> {
        self.one(name).ok_or_else(|| format!("This needs --{name}."))
    }
}

fn is_a_plain_name(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_lowercase()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// The sources given with `--source NAME=CONNECTOR`, each with the tables `--read NAME=schema.a,schema.b` says to
/// read of it, when only some are. Tables whose names hold a comma, or anything else a database allows, are given as a
/// JSON list, `--read NAME=["schema.a, b"]`, which is how Connect gives them.
fn given_sources(flags: &Flags) -> Result<Vec<Value>, String> {
    let mut sources = Vec::new();
    for given in flags.values.get("source").into_iter().flatten() {
        let Some((source, connector)) = given.split_once('=') else { return Err("A source is written NAME=CONNECTOR, such as erp=postgres.".to_string()) };
        if !is_a_plain_name(source) {
            return Err(format!("`{source}` isn't a plain name for a source."));
        }
        sources.push(json!({ "name": source, "connector": connector }));
    }
    for read in flags.values.get("read").into_iter().flatten() {
        let Some((source, tables)) = read.split_once('=') else { return Err("What to read is written NAME=schema.table,schema.table.".to_string()) };
        let Some(given) = sources.iter_mut().find(|s| s["name"] == source) else { return Err(format!("`--read {source}=...` names no source given with --source.")) };
        let tables: Vec<String> = match serde_json::from_str(tables) {
            Ok(listed) if tables.starts_with('[') => listed,
            _ => tables.split(',').map(str::trim).filter(|t| !t.is_empty()).map(str::to_string).collect(),
        };
        if tables.is_empty() {
            return Err(format!("Say which of `{source}`'s tables to read."));
        }
        given["tables"] = json!(tables);
    }
    Ok(sources)
}

fn start(client: &mut Client, name: &str, flags: &Flags) -> Result<Value, String> {
    if !is_a_plain_name(name) {
        return Err("A name is lowercase letters, digits and underscores, starting with a letter.".to_string());
    }
    if let Some(dir) = flags.one("from") {
        return start_from_live(client, name, flags, Path::new(&dir));
    }
    let goal = flags.needed("goal")?;
    let sources = given_sources(flags)?;
    if sources.is_empty() {
        return Err("This needs at least one --source.".to_string());
    }
    let levels: Vec<String> = match flags.one("levels") {
        Some(given) => given.split(',').map(|l| l.trim().to_string()).collect(),
        None => DEFAULT_LEVELS.iter().map(|l| l.to_string()).collect(),
    };
    if levels.len() < 2 || levels.iter().any(|l| !is_a_plain_name(l)) {
        return Err("Levels are at least two plain names, lowest first.".to_string());
    }
    let sources = Value::Array(sources);
    let added = client
        .execute(
            "INSERT INTO sepia.onboardings (name, goal, levels, sources, state) VALUES ($1, $2, $3, $4, 'connected') ON CONFLICT (name) DO NOTHING",
            &[&name, &goal, &levels, &sources],
        )
        .map_err(store_problem)?;
    if added == 0 {
        return Err(format!("There's already an onboarding called `{name}`."));
    }
    Ok(json!({ "name": name, "state": "connected", "levels": levels, "sources": sources }))
}

/// What a failed sync said, from the run the manager kept of it.
fn failed_sync(client: &mut Client, run: i64) -> Result<Vec<Value>, String> {
    let row = client
        .query_opt("SELECT kind, ok, result FROM sepia.pipeline_runs WHERE id = $1", &[&run])
        .map_err(store_problem)?
        .ok_or_else(|| format!("There's no run {run}."))?;
    let (kind, ok, result): (String, Option<bool>, Option<Value>) = (row.get(0), row.get(1), row.get(2));
    let errors = result.and_then(|r| r["errors"].as_array().cloned()).unwrap_or_default();
    // A sync that loaded the other sources still says which one failed, and that's fixed the same way.
    if kind != "sync" || (ok != Some(false) && errors.is_empty()) {
        return Err(format!("Run {run} isn't a sync that failed, so there's nothing to fix from it."));
    }
    if errors.is_empty() {
        return Err(format!("Run {run} didn't say what stopped it, so there's nothing to go on. Sync again, and fix from that run."));
    }
    if errors.iter().all(|e| NOT_THE_MODELS.contains(&e["code"].as_str().unwrap_or_default())) {
        return Err(format!("Run {run} stopped because a source couldn't be reached or read, or Sepia itself failed, and no change to the model fixes that. Check the source and the login in its environment variable, and sync again."));
    }
    Ok(errors)
}

/// The reasons one type's rows wait in quarantine, with how many rows each.
fn waiting(client: &mut Client, ty: &str) -> Result<Vec<Value>, String> {
    let rows = client
        .query(
            "SELECT r, count(*) FROM sepia.quarantine, jsonb_array_elements_text(reasons) AS r WHERE object_type = $1 AND resolved_sync IS NULL GROUP BY 1 ORDER BY 2 DESC, 1",
            &[&ty],
        )
        .map_err(store_problem)?;
    if rows.is_empty() {
        return Err(format!("No {ty} rows are waiting in quarantine, so there's nothing to fix."));
    }
    Ok(rows.iter().map(|r| json!({ "reason": r.get::<_, String>(0), "rows": r.get::<_, i64>(1) })).collect())
}

/// Whether a published model may quote values. Its review says, or the onboarding that wrote it does. A model written
/// some other way, such as by hand, might.
fn may_quote_values(client: &mut Client, review: &Value) -> bool {
    if let Some(said) = review["drafted_with_values"].as_bool() {
        return said;
    }
    let Some(onboarding) = review["onboarding"].as_str() else { return true };
    client
        .query_opt("SELECT draft_saw_values FROM sepia.onboardings WHERE name = $1", &[&onboarding])
        .ok()
        .flatten()
        .map(|r| r.get::<_, bool>(0))
        .unwrap_or(true)
}

/// Starts a draft from the live model, to fix what failed or to grow it for a new goal. The parts people approved for
/// the live model keep their approvals while they stay exactly as they are.
fn start_from_live(client: &mut Client, name: &str, flags: &Flags, dir: &Path) -> Result<Value, String> {
    let inputs = read_dir(dir).map_err(|e| format!("Can't read the live model in {}: {e}", dir.display()))?;
    let compiled = compile_full(&inputs).map_err(|_| format!("The live model in {} doesn't compile, so a draft can't start from it.", dir.display()))?;
    // Apps, native types, watches and rollbacks can start from an empty or native-only workspace with no bindings.yaml.
    let needs_bindings = flags.one("roll-back").is_none()
        && flags.one("watch").is_none()
        && flags.one("add-types").is_none()
        && flags.one("add-fields").is_none()
        && flags.one("install-app").is_none()
        && flags.one("install-custom-app").is_none()
        && flags.one("update-app").is_none()
        && flags.one("update-custom-app").is_none()
        && flags.one("uninstall-app").is_none()
        && flags.one("edit-views").is_none();
    let bindings = match inputs.bindings.clone().filter(|b| !b.trim().is_empty()) {
        Some(b) => b,
        // With a source of its own, growing a model that reads none is how it gets its first.
        None if !needs_bindings || (flags.one("goal").is_some() && flags.values.contains_key("source")) => "language: \"0.1\"\nsources: {}\nbindings: []\n".to_string(),
        None => return Err("The live model has no bindings, so a draft from it would load nothing.".to_string()),
    };
    let review: Value = std::fs::read_to_string(dir.join("review.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    if let Some(number) = flags.one("roll-back") {
        return start_rollback(client, name, flags, &compiled, &inputs, &bindings, &number);
    }
    if let Some(watch) = flags.one("watch") {
        return start_watch(client, name, flags, &compiled, &inputs, &bindings, &review, &watch);
    }
    if let Some(add) = flags.one("add-types") {
        return start_adding(client, name, flags, &compiled, &inputs, &bindings, &review, &add);
    }
    if let Some(add) = flags.one("add-fields") {
        return start_adding_fields(client, name, flags, &compiled, &inputs, &bindings, &review, &add);
    }
    if let Some(pack) = flags.one("install-app") {
        let dir = Path::new(&pack);
        let read = sepia_schema::apps::read_pack(dir)?;
        return start_installing(client, name, flags, &compiled, &inputs, &bindings, &review, read, dir.parent(), false);
    }
    if let Some(app) = flags.one("install-custom-app") {
        let pack = custom_pack(client, &app)?;
        return start_installing(client, name, flags, &compiled, &inputs, &bindings, &review, pack, None, true);
    }
    if let Some(pack) = flags.one("update-app") {
        let read = sepia_schema::apps::read_pack(Path::new(&pack))?;
        return start_updating(client, name, flags, &compiled, &inputs, &bindings, &review, read, false);
    }
    if let Some(app) = flags.one("update-custom-app") {
        let pack = custom_pack(client, &app)?;
        return start_updating(client, name, flags, &compiled, &inputs, &bindings, &review, pack, true);
    }
    if let Some(app) = flags.one("edit-views") {
        return start_editing_views(client, name, flags, &compiled, &inputs, &bindings, &review, &app);
    }
    if let Some(app) = flags.one("uninstall-app") {
        return start_uninstalling(client, name, flags, &compiled, &inputs, &bindings, &review, &app);
    }
    let live_goal = review["goal"].as_str().map(str::to_string);
    let (kind, goal, failed, wanted) = match (flags.one("fix-run"), flags.one("fix-quarantine"), flags.one("goal")) {
        (Some(run), None, None) => {
            let run: i64 = run.parse().map_err(|_| format!("`{run}` isn't a run's number."))?;
            let problems = failed_sync(client, run)?;
            ("fix", None, json!({ "sync_run": run, "problems": problems }), None)
        }
        (None, Some(ty), None) => {
            if !compiled.ontology.object_types.contains_key(&ty) {
                return Err(format!("The live model has no type `{ty}`."));
            }
            let reasons = waiting(client, &ty)?;
            ("fix", None, json!({ "quarantine": ty, "reasons": reasons }), None)
        }
        (None, None, Some(goal)) if !goal.trim().is_empty() => ("grow", Some(goal.trim().to_string()), Value::Null, Some(goal.trim().to_string())),
        _ => return Err("Say what the draft is for: --fix-run RUN for a sync that failed, --fix-quarantine TYPE for rows in quarantine, or --goal TEXT to grow the model.".to_string()),
    };
    // A fix keeps to what the live model is for. Growing it adds a goal, and can bring in more sources for it.
    let goal = goal.or_else(|| live_goal.clone()).unwrap_or_else(|| "Keep the live model loading what it should.".to_string());
    // A goal Sepia wrote from what others reported, such as a gap, keeps the level its words came from, so only a model
    // cleared for that drafts it.
    let wanted_level: Option<usize> = match flags.one("goal-level") {
        Some(level) if kind == "grow" => Some(level.parse().map_err(|_| format!("`{level}` isn't a level's number."))?),
        Some(_) => return Err("Only a goal in words keeps a level, with --goal-level.".to_string()),
        None => None,
    };
    let mut sources: Vec<Value> = compiled.bindings.iter().flat_map(|b| &b.sources).map(|(n, s)| json!({ "name": n, "connector": s.connector })).collect();
    let added = given_sources(flags)?;
    if !added.is_empty() && kind != "grow" {
        return Err("Only growing the model can bring in another source. A fix works with the sources the live model reads.".to_string());
    }
    for source in &added {
        if sources.iter().any(|s| s["name"] == source["name"]) {
            return Err(format!("The live model already reads a source called `{}`.", source["name"].as_str().unwrap_or_default()));
        }
    }
    sources.extend(added.iter().cloned());
    let parts: Map<String, Value> = parts_of(&inputs.ontology, &bindings)?.into_iter().map(|(part, hash)| (part, json!(hash))).collect();
    let seed = json!({
        "kind": kind,
        "version": compiled.version,
        "live_goal": live_goal,
        "wanted": wanted,
        "wanted_level": wanted_level,
        "failed": failed,
        "parts": parts,
        "ontology": inputs.ontology,
        "bindings": bindings,
        "connectors": inputs.connectors,
        "added_sources": added,
    });
    let levels = compiled.ontology.levels.clone();
    let sources = Value::Array(sources);
    let saw_values = may_quote_values(client, &review);
    let mut txn = client.transaction().map_err(store_problem)?;
    let added = txn
        .execute(
            "INSERT INTO sepia.onboardings (name, goal, levels, sources, state, ontology, bindings, seed, draft_saw_values, started_by) VALUES ($1, $2, $3, $4, 'connected', $5, $6, $7, $8, $9) ON CONFLICT (name) DO NOTHING",
            &[&name, &goal, &levels, &sources, &inputs.ontology, &bindings, &seed, &saw_values, &flags.one("by")],
        )
        .map_err(store_problem)?;
    if added == 0 {
        return Err(format!("There's already an onboarding called `{name}`."));
    }
    // What a person approved for the live model, by the hash of what they saw.
    let mut carried = 0;
    for entry in review["reviewed"].as_array().into_iter().flatten() {
        let (Some(part), Some(hash), Some(by)) = (entry["part"].as_str(), entry["hash"].as_str(), entry["by"].as_str()) else { continue };
        txn.execute(
            "INSERT INTO sepia.onboarding_reviews (name, part, hash, reviewed_by, carried_from) VALUES ($1, $2, $3, $4, $5) ON CONFLICT (name, part) DO NOTHING",
            &[&name, &part, &hash, &by, &compiled.version],
        )
        .map_err(store_problem)?;
        carried += 1;
    }
    txn.commit().map_err(store_problem)?;
    Ok(json!({ "name": name, "state": "connected", "kind": kind, "starts_from": compiled.version, "approvals_carried": carried, "levels": levels, "sources": sources }))
}

fn run(client: &mut Client, command: &str, name: &str, flags: &Flags, place: Place) -> Result<Value, String> {
    if command == "start" {
        return start(client, name, flags);
    }
    if command == "try-app" {
        return tryout::try_app(client, place, name, flags, Path::new(&flags.needed("from")?));
    }
    let mut job = Onboarding::load(client, name, place)?;
    let finished = job.state == "published" || job.state == "abandoned";
    if finished && !matches!(command, "show" | "abandon") {
        return Err(format!("This onboarding is {}.", job.state));
    }
    if job.seed["kind"] == "rollback" && matches!(command, "profile" | "draft" | "request-changes" | "join") {
        return Err("A rollback brings back a version as it was published, so there's nothing to draft or change. Abandon it, and describe the change you want instead.".to_string());
    }
    match command {
        "profile" => run_profile(client, &mut job),
        "endpoint" => {
            let endpoint = flags.needed("endpoint")?;
            let key_env = flags.one("key-env");
            // The compartments it may receive, such as `--compartments hr,finance`. The draft's aren't known yet, so
            // they're taken as named, and a value only reaches it once it holds every one the draft and the firm's
            // people have.
            let mut compartments: Vec<String> = flags.one("compartments").map(|c| c.split(',').map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect()).unwrap_or_default();
            compartments.sort();
            compartments.dedup();
            let new = sepia_gateway::NewEndpoint {
                name: &endpoint,
                url: &flags.needed("url")?,
                model: &flags.needed("model")?,
                runs: &flags.needed("runs")?,
                highest_level: &flags.needed("highest-level")?,
                compartments: &compartments,
                key_env: key_env.as_deref(),
                dimensions: None,
                closest_distance: None,
            };
            sepia_gateway::add(client, &job.levels, &new)?;
            sepia_gateway::assign(client, "modelling", &endpoint)?;
            Ok(json!({ "endpoint": endpoint, "job": "modelling" }))
        }
        "draft" => draft(client, &mut job, flags),
        "join" => together::join(client, &mut job, flags),
        "take-in" => together::take_in(client, &mut job, flags.one("from").as_deref().map(Path::new)),
        "leave-out" => together::leave_out(client, &mut job),
        "show" => packet(client, &job),
        "approve" => {
            let given = |flag: &str| flags.values.get(flag).cloned().unwrap_or_default();
            approve(client, &job, &flags.needed("by")?, &given("part"), &given("saw"))
        }
        "request-changes" => {
            if job.state != "drafted" {
                return Err(format!("There's no finished draft to change: this onboarding is `{}`.", job.state));
            }
            job.notes = Some(format!("{}: {}", flags.needed("by")?, flags.needed("notes")?));
            job.state = "changes_requested".to_string();
            job.save(client)?;
            Ok(json!({ "state": job.state, "next": "Run `onboard draft`, and the agent picks these up." }))
        }
        "up-to-date" => up_to_date(client, &mut job, Path::new(&flags.needed("out")?)),
        "publish" => publish(client, &mut job, &flags.needed("by")?, Path::new(&flags.needed("out")?), flags.replace, flags.one("over").as_deref()),
        "abandon" => {
            let removed = remove_samples(&job);
            job.profile = profile::without_values(&job.profile);
            job.seed = seed_without_values(&job);
            if job.state != "published" {
                job.state = "abandoned".to_string();
            }
            job.save(client)?;
            Ok(json!({ "state": job.state, "samples_removed": removed }))
        }
        _ => Err(format!("There's no command `{command}`.")),
    }
}

/// Runs one command. `None` means it couldn't be understood.
pub fn cli(mut args: Vec<String>) -> Option<Result<Value, Vec<Problem>>> {
    if args.is_empty() {
        return None;
    }
    let command = args.remove(0);
    let flags = Flags::parse(args)?;
    let name = flags.positional.first()?.clone();
    let store = flags.one("store").or_else(|| std::env::var("SEPIA_STORE").ok())?;
    crate::logins::use_store(&store);
    let python = flags.one("python").or_else(|| std::env::var("SEPIA_PYTHON").ok()).unwrap_or_else(|| "python".to_string());
    let place = Place {
        store: store.clone(),
        work: PathBuf::from(flags.one("work").or_else(|| std::env::var("SEPIA_DRAFTS_DIR").ok()).unwrap_or_else(|| "data/onboarding".to_string())),
        connectors: Connectors::new(python.split_whitespace().map(str::to_string).collect(), PathBuf::from(flags.one("connectors").unwrap_or_else(|| "connectors".to_string())), None),
    };
    let one = |code: &str, message: String, fix: &str| vec![Problem::new(code, &format!("onboard {command}"), message, fix)];
    let mut client = match sepia_schema::connect_store(&store) {
        Ok(client) => client,
        Err(e) => return Some(Err(one("store_unreachable", e.message().to_string(), e.fix()))),
    };
    if let Err(e) = client.batch_execute("SET TIME ZONE 'UTC';") {
        return Some(Err(one("store_failed", format!("The store failed: {e}"), "Check it's running.")));
    }
    if let Err(e) = sepia_schema::ensure_system_tables(&mut client) {
        return Some(Err(one("store_not_upgraded", e.message().to_string(), e.fix())));
    }
    Some(run(&mut client, &command, &name, &flags, place).map_err(|why| one("onboarding_refused", why, "Read the message.")))
}
