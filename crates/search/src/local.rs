//! The models kept on this machine: which there are, which are chosen, and how each wants to be asked. Each has a folder
//! of its own under `SEPIA_MODELS`, or under `SEPIA_SHIPPED_MODELS` where it came with Sepia's image. None is ever fetched
//! while Sepia runs, so what runs is exactly what `deploy/get_model.py` checked, or what a firm put there itself.
//!
//! Sepia knows the ones in `KNOWN`. A firm's own needs a `sepia.json` in its folder that says what it does:
//!
//! ```json
//! { "does": "search", "question": "query: ", "passage": "passage: " }
//! { "does": "rerank" }
//! { "does": "scans" }
//! ```
//!
//! `question` and `passage` are what goes before each, where the model was trained with that. How close a match has to be
//! is measured, unless `closest` says. One that reads scans is made as PP-OCR's are, with the files `scan` names.

use fastembed::TokenizerFiles;
use postgres::GenericClient;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// What a model does: turn text into vectors to search by meaning, say how well a passage answers a question, or read the
/// words on a scan.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Does {
    Search,
    Rerank,
    Scans,
}

impl Does {
    /// The job a model that does this is given, as `sepia.ai_jobs` names it.
    pub fn job(self) -> &'static str {
        match self {
            Does::Search => "embeddings",
            Does::Rerank => "reranking",
            Does::Scans => "scans",
        }
    }

    pub fn of_job(job: &str) -> Option<Self> {
        [Does::Search, Does::Rerank, Does::Scans].into_iter().find(|d| d.job() == job)
    }

    /// Whether Sepia goes on without a model that does this, so it can be off.
    fn optional(self) -> bool {
        self != Does::Search
    }
}

/// A model on this machine, whether or not its files are there.
#[derive(Debug, Clone, PartialEq)]
pub struct Local {
    pub name: String,
    pub does: Does,
    /// What goes before a question and before a passage, where the model was trained with that.
    pub question: String,
    pub passage: String,
    /// How close a match by meaning has to be, because each model has its own scale. None is measured.
    pub closest: Option<f64>,
    pub there: bool,
}

/// The models Sepia knows, the one it uses by itself first, for each thing they do, and how close a match has to be with
/// one for search. Where nothing is chosen, the first that's there is used, so an install without a reranker goes on
/// without one.
///
/// Of 76 test questions (`crates/engine/tests/retrieval.rs`), the right passage came first for 50 as search alone found
/// them, for 62 with the first reranker, in about a third of a second on a laptop, and for 68 with the second, in over two.
///
/// With the model for search, true matches on a few dozen checked titles came in at 0.56 or less, and unrelated ones at
/// 0.73 or more.
///
/// Of 159 names, numbers and amounts on 15 test scans, the first model for scans read 147, in about two seconds a page on a
/// laptop, and the second 145, in over four. All but one that either missed were on scans too coarse to read well.
const KNOWN: [(&str, Does, Option<f64>); 5] = [
    ("paraphrase-multilingual-MiniLM-L12-v2", Does::Search, Some(0.65)),
    ("mmarco-mMiniLMv2-L12-H384-v1", Does::Rerank, None),
    ("bge-reranker-v2-m3", Does::Rerank, None),
    ("PP-OCRv6-small", Does::Scans, None),
    ("PP-OCRv6-medium", Does::Scans, None),
];

/// How long the vectors of every search model Sepia knows are.
const LENGTH: usize = 384;

/// How long a model's vectors are, where Sepia knows without asking it.
pub(crate) fn length(name: &str) -> Option<usize> {
    KNOWN.iter().any(|(known, does, _)| *does == Does::Search && *known == name).then_some(LENGTH)
}

/// The folder the models are in.
fn models() -> PathBuf {
    std::env::var("SEPIA_MODELS").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("data/models"))
}

/// The folder of those that came with Sepia's image, which a firm's own folder comes before.
fn shipped() -> Option<PathBuf> {
    std::env::var("SEPIA_SHIPPED_MODELS").ok().filter(|dir| !dir.is_empty()).map(PathBuf::from)
}

/// Where a model's files are, if they are. A git worktree hasn't got its own copy, so where the folder hasn't the model
/// and it's in a worktree, the same folder in the main checkout is used if that has it.
pub(crate) fn folder(name: &str) -> Option<PathBuf> {
    let models = models();
    [Some(models.clone()), in_main_checkout(&models), shipped()].into_iter().flatten().map(|m| m.join(name)).find(|m| m.join("model.onnx").is_file())
}

/// The same folder in the main checkout, when `folder` is in a git worktree: the worktree's `.git` is a file that
/// says `gitdir: <main>/.git/worktrees/<name>`.
fn in_main_checkout(folder: &Path) -> Option<PathBuf> {
    let folder = std::path::absolute(folder).ok()?;
    let root = folder.ancestors().find(|a| a.join(".git").is_file())?;
    let pointer = std::fs::read_to_string(root.join(".git")).ok()?;
    let gitdir = PathBuf::from(pointer.trim().strip_prefix("gitdir:")?.trim());
    let worktrees = gitdir.parent()?;
    if worktrees.file_name()? != "worktrees" {
        return None;
    }
    Some(worktrees.parent()?.parent()?.join(folder.strip_prefix(root).ok()?))
}

impl Local {
    fn named(name: &str, does: Does) -> Self {
        Local { name: name.to_string(), does, question: String::new(), passage: String::new(), closest: None, there: false }
    }
}

/// What a firm's own model says of itself in its folder's `sepia.json`, if it says what it does.
fn described(name: &str, folder: &Path) -> Option<Local> {
    let said: Value = serde_json::from_str(&std::fs::read_to_string(folder.join("sepia.json")).ok()?).ok()?;
    let does = match said["does"].as_str()? {
        "search" => Does::Search,
        "rerank" => Does::Rerank,
        "scans" => Does::Scans,
        _ => return None,
    };
    let words = |key: &str| said[key].as_str().unwrap_or_default().to_string();
    Some(Local {
        name: name.to_string(),
        does,
        question: words("question"),
        passage: words("passage"),
        closest: said["closest"].as_f64(),
        there: true,
    })
}

/// Every model Sepia knows, there or not, and then the firm's own, by name.
pub fn all() -> Vec<Local> {
    let mut found: Vec<Local> = KNOWN
        .iter()
        .map(|(name, does, closest)| Local { closest: *closest, there: folder(name).is_some(), ..Local::named(name, *does) })
        .collect();
    let mut own: Vec<Local> = std::fs::read_dir(models())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| !KNOWN.iter().any(|(known, ..)| known == name))
        .filter_map(|name| described(&name, &folder(&name)?))
        .collect();
    own.sort_by(|a, b| a.name.cmp(&b.name));
    found.append(&mut own);
    found
}

/// The folder a model is in, or how to get it.
pub(crate) fn found(name: &str) -> Result<PathBuf, String> {
    folder(name).ok_or_else(|| {
        format!("The model `{name}` isn't in {}. Run `py -3 deploy/get_model.py {name}`, or set SEPIA_MODELS to a folder that has it, such as the main checkout's data/models.", models().display())
    })
}

/// What to say of a model that lacks one of its files.
pub(crate) fn lacks(name: &str, file: &str, dir: &Path) -> String {
    format!("The model `{name}` has no {file} in {}. Run `py -3 deploy/get_model.py {name}` again.", dir.display())
}

/// The files a model is read from: the model itself, and how its text is cut into tokens.
pub(crate) fn files(name: &str) -> Result<(PathBuf, TokenizerFiles), String> {
    let dir = found(name)?;
    let read = |file: &str| std::fs::read(dir.join(file)).map_err(|_| lacks(name, file, &dir));
    let tokens = TokenizerFiles {
        tokenizer_file: read("tokenizer.json")?,
        config_file: read("config.json")?,
        special_tokens_map_file: read("special_tokens_map.json")?,
        tokenizer_config_file: read("tokenizer_config.json")?,
    };
    Ok((dir.join("model.onnx"), tokens))
}

/// Where the models chosen on this machine are kept: `{"embeddings": NAME, "reranking": NAME or "off", "reads": 10,
/// "scans": NAME or "off"}`.
const SETTING: &str = "local_models";

/// What a job is given when nothing is to do it.
pub const OFF: &str = "off";

/// How many passages a reranker reads for one search, unless it's set. Its first ten hold nearly every right passage, and
/// each more takes as long again.
pub const READS: usize = 10;
pub const MOST_READS: usize = 50;

/// The models chosen on this machine.
#[derive(Debug, Clone, Default)]
pub struct Chosen {
    embeddings: Option<String>,
    reranking: Option<String>,
    scans: Option<String>,
    reads: Option<usize>,
}

/// What's chosen on this machine, or an error if the store can't say, so nothing runs on a guess.
pub fn chosen<C: GenericClient>(client: &mut C) -> Result<Chosen, String> {
    let row = client.query_opt("SELECT value FROM sepia.settings WHERE key = $1", &[&SETTING]).map_err(|e| e.to_string())?;
    let value: Value = row.map(|r| r.get(0)).unwrap_or_default();
    let named = |job: &str| value[job].as_str().map(str::to_string);
    Ok(Chosen { embeddings: named("embeddings"), reranking: named("reranking"), scans: named("scans"), reads: value["reads"].as_u64().map(|n| (n as usize).clamp(2, MOST_READS)) })
}

impl Chosen {
    pub fn reads(&self) -> usize {
        self.reads.unwrap_or(READS)
    }

    fn named(&self, does: Does) -> Option<&str> {
        match does {
            Does::Search => self.embeddings.as_deref(),
            Does::Rerank => self.reranking.as_deref(),
            Does::Scans => self.scans.as_deref(),
        }
    }

    /// The model on this machine that does this: the one chosen, or the first Sepia knows that's there. For search there's
    /// always one, so what's missing can be said. The others have none when they're off, or when nothing is there and
    /// nothing was chosen.
    pub fn local(&self, does: Does) -> Option<Local> {
        let named = self.named(does);
        let mut all: Vec<Local> = all().into_iter().filter(|m| m.does == does).collect();
        if let Some(name) = named {
            if name == OFF {
                return None;
            }
            // One that was chosen and has gone is still the one chosen, and running it says how to put it back.
            return Some(all.iter().position(|m| m.name == name).map(|i| all.swap_remove(i)).unwrap_or(Local::named(name, does)));
        }
        match all.iter().position(|m| m.there) {
            Some(first) => Some(all.swap_remove(first)),
            None if does.optional() => None,
            None => all.into_iter().next(),
        }
    }

    /// Whether somebody chose what does this, rather than Sepia.
    pub fn by_somebody(&self, does: Does) -> bool {
        self.named(does).is_some()
    }
}

/// What a model on this machine is given a job as, before its name.
const LOCAL: &str = "local:";

/// Gives a job a model: an endpoint by its name, or one on this machine as `local:NAME`, for what those do. `off` is none,
/// for reranking and scans. Scans are only read on this machine.
pub fn assign<C: GenericClient>(client: &mut C, job: &str, model: &str) -> Result<(), String> {
    let does = Does::of_job(job);
    if model != OFF && !model.starts_with(LOCAL) {
        if does == Some(Does::Scans) {
            return Err("Scans are read by a model on this machine. Choose one as local:NAME, or off.".to_string());
        }
        return sepia_gateway::assign(client, job, model);
    }
    let does = does.ok_or("Only search, reranking and reading scans use a model Sepia runs itself, or none.")?;
    if model == OFF && !does.optional() {
        return Err("Only reranking and reading scans can be off.".to_string());
    }
    choose(client, does, Some(model.strip_prefix(LOCAL).unwrap_or(model)))?;
    sepia_gateway::unassign(client, job)
}

/// Takes a job back to its default, which for what a model on this machine does is the one Sepia picks.
pub fn unassign<C: GenericClient>(client: &mut C, job: &str) -> Result<(), String> {
    if let Some(does) = Does::of_job(job) {
        choose(client, does, None)?;
    }
    sepia_gateway::unassign(client, job)
}

fn keep<C: GenericClient>(client: &mut C, key: &str, value: Value) -> Result<(), String> {
    client
        .execute("INSERT INTO sepia.settings (key, value) VALUES ($1, $2) ON CONFLICT (key) DO UPDATE SET value = sepia.settings.value || EXCLUDED.value", &[&SETTING, &json!({ key: value })])
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Chooses the model on this machine that does this, or `off` for none where it can be. `None` goes back to what Sepia
/// picks. An endpoint that has the job comes before this.
fn choose<C: GenericClient>(client: &mut C, does: Does, name: Option<&str>) -> Result<(), String> {
    if let Some(name) = name.filter(|n| !(does.optional() && *n == OFF)) {
        match all().into_iter().find(|m| m.does == does && m.name == name) {
            Some(model) if model.there => {}
            Some(_) => return Err(format!("`{name}` isn't on this machine yet. Run `py -3 deploy/get_model.py {name}`, then choose it.")),
            None => return Err(format!("There's no model called `{name}` on this machine that does this.")),
        }
    }
    keep(client, does.job(), json!(name))
}

/// Sets how many passages a reranker reads for one search.
pub fn set_reads<C: GenericClient>(client: &mut C, reads: usize) -> Result<(), String> {
    if !(2..=MOST_READS).contains(&reads) {
        return Err(format!("A reranker reads from 2 to {MOST_READS} passages for a search."));
    }
    keep(client, "reads", json!(reads))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worktree_finds_the_main_checkouts_models() {
        let base = std::env::temp_dir().join(format!("sepia-models-{}", std::process::id()));
        let main = base.join("main");
        let tree = main.join(".claude").join("worktrees").join("one");
        std::fs::create_dir_all(main.join(".git").join("worktrees").join("one")).unwrap();
        std::fs::create_dir_all(tree.join("data").join("models")).unwrap();
        std::fs::write(tree.join(".git"), format!("gitdir: {}\n", main.join(".git").join("worktrees").join("one").display())).unwrap();
        let found = in_main_checkout(&tree.join("data").join("models")).unwrap();
        assert_eq!(found, main.join("data").join("models"));
        // The main checkout itself, and a folder in no checkout, have nowhere else to look.
        assert_eq!(in_main_checkout(&main.join("data").join("models")), None);
        assert_eq!(in_main_checkout(&base.join("elsewhere")), None);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_firms_own_model_says_what_it_does() {
        let own = std::env::temp_dir().join(format!("sepia-own-model-{}", std::process::id()));
        std::fs::create_dir_all(&own).unwrap();
        let says = |text: &str| {
            std::fs::write(own.join("sepia.json"), text).unwrap();
            described("ours", &own)
        };
        let search = says(r#"{"does": "search", "question": "query: ", "closest": 0.3}"#).unwrap();
        assert_eq!((search.does, search.question.as_str(), search.passage.as_str(), search.closest), (Does::Search, "query: ", "", Some(0.3)));
        assert_eq!(says(r#"{"does": "rerank"}"#).unwrap().does, Does::Rerank);
        assert_eq!(says(r#"{"does": "scans"}"#).unwrap().does, Does::Scans);
        for wrong in [r#"{"does": "chat"}"#, "{}", "not json"] {
            assert_eq!(says(wrong), None, "{wrong}");
        }
        std::fs::remove_dir_all(&own).unwrap();
    }

    #[test]
    fn reranking_and_scans_can_be_off_and_what_was_chosen_stays_chosen() {
        let chosen = |embeddings: Option<&str>, off: Option<&str>| Chosen { embeddings: embeddings.map(str::to_string), reranking: off.map(str::to_string), scans: off.map(str::to_string), reads: None };
        assert_eq!(chosen(None, Some(OFF)).local(Does::Rerank), None);
        assert_eq!(chosen(None, Some(OFF)).local(Does::Scans), None);
        assert_eq!(chosen(None, None).reads(), READS);
        assert!(chosen(None, None).local(Does::Search).is_some(), "there's always one to name");
        let gone = chosen(Some("taken-away"), None).local(Does::Search).unwrap();
        assert!(gone.name == "taken-away" && !gone.there);
    }
}
