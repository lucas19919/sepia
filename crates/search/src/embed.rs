//! Turns text into vectors, with the local model by default, or whichever endpoint AI setup gives this job. The
//! local model is read from a folder, and never fetched while Sepia runs, so what runs is exactly what
//! `deploy/get_model.py` checked.

use fastembed::{InitOptionsUserDefined, Pooling, QuantizationMode, TextEmbedding, TokenizerFiles, UserDefinedEmbeddingModel};
use postgres::GenericClient;
use sepia_gateway::{Endpoint, Exchange, Purpose};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// What vectors are built with, so changing it rebuilds them.
pub const MODEL: &str = "paraphrase-multilingual-MiniLM-L12-v2";

/// How many texts go to the model at once.
pub const BATCH: usize = 64;

/// How close a match by meaning has to be with the local model. On a few dozen checked pairs, true matches came in
/// at 0.56 or less, and unrelated ones at 0.73 or more.
pub const LOCAL_CLOSEST: f64 = 0.65;

/// How much further a passage may be than a title. A passage says more than the question does, so it's further from it:
/// on 42 questions about 41 documents, this lost none of the right passages, and most nonsense found nothing.
pub const PASSAGES_FURTHER: f64 = 0.15;

/// How long the local model's vectors are.
pub const LOCAL_LENGTH: i32 = 384;

/// Whatever is set to make this store's vectors.
pub enum Embedder {
    Local,
    Hosted(Endpoint),
}

impl Embedder {
    /// What the store is set to use, or an error if that can't be worked out, so nothing goes anywhere it shouldn't.
    pub fn for_store<C: GenericClient>(client: &mut C, levels: &[String]) -> Result<Self, String> {
        Ok(match sepia_gateway::for_job(client, levels, "embeddings")? {
            Some(endpoint) => Embedder::Hosted(endpoint),
            None => Embedder::Local,
        })
    }

    /// What vectors are marked as made with. Vectors can only be compared within one model.
    pub fn name(&self) -> String {
        match self {
            Embedder::Local => MODEL.to_string(),
            Embedder::Hosted(endpoint) => match endpoint.dimensions {
                Some(dimensions) => format!("{}/{}/{dimensions}", endpoint.name, endpoint.model),
                None => format!("{}/{}", endpoint.name, endpoint.model),
            },
        }
    }

    /// The highest level of text it may receive, if there's a limit. The local model stays on this machine.
    pub fn highest_level(&self) -> Option<usize> {
        match self {
            Embedder::Local => None,
            Embedder::Hosted(endpoint) => Some(endpoint.highest_level),
        }
    }

    /// The compartments of text it may receive, if there's a limit. A hosted endpoint has none unless a manager named
    /// them, so text in a compartment stays on this machine.
    pub fn compartments(&self) -> Option<&[String]> {
        match self {
            Embedder::Local => None,
            Embedder::Hosted(endpoint) => Some(&endpoint.compartments),
        }
    }

    pub fn closest(&self) -> f64 {
        match self {
            Embedder::Local => LOCAL_CLOSEST,
            Embedder::Hosted(endpoint) => endpoint.closest_distance.unwrap_or(LOCAL_CLOSEST),
        }
    }

    /// Embeds texts, and hands back what to put on the record if they left this machine.
    pub fn embed(&self, texts: &[String]) -> (Result<Vec<Vec<f32>>, String>, Option<Exchange>) {
        match self {
            Embedder::Local => (embed(texts), None),
            Embedder::Hosted(endpoint) => {
                let (vectors, exchange) = sepia_gateway::embed(endpoint, texts);
                (vectors, Some(exchange))
            }
        }
    }
}

/// What every embedding call goes on the record as, apart from who asked.
pub fn purpose() -> Purpose {
    Purpose { job: "embeddings".to_string(), ..Purpose::default() }
}

/// Where the model is: under `SEPIA_MODELS`, or `data/models`. A git worktree hasn't got its own copy, so where the
/// folder hasn't the model and it's in a worktree, the same folder in the main checkout is used if that has it.
fn folder() -> PathBuf {
    let models = std::env::var("SEPIA_MODELS").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("data/models"));
    let own = models.join(MODEL);
    if own.join("model.onnx").is_file() {
        return own;
    }
    in_main_checkout(&models).map(|m| m.join(MODEL)).filter(|m| m.join("model.onnx").is_file()).unwrap_or(own)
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

fn load() -> Result<Mutex<TextEmbedding>, String> {
    let dir = folder();
    let read = |name: &str| {
        std::fs::read(dir.join(name)).map_err(|_| format!("The embedding model isn't in {}. Run `py -3 deploy/get_model.py`, or set SEPIA_MODELS to a folder that has it, such as the main checkout's data/models.", dir.display()))
    };
    let files = TokenizerFiles {
        tokenizer_file: read("tokenizer.json")?,
        config_file: read("config.json")?,
        special_tokens_map_file: read("special_tokens_map.json")?,
        tokenizer_config_file: read("tokenizer_config.json")?,
    };
    let model = UserDefinedEmbeddingModel::new(read("model.onnx")?, files).with_pooling(Pooling::Mean).with_quantization(QuantizationMode::Dynamic);
    TextEmbedding::try_new_from_user_defined(model, InitOptionsUserDefined::new()).map(Mutex::new).map_err(|e| format!("The embedding model didn't load: {e}"))
}

static LOADED: OnceLock<Result<Mutex<TextEmbedding>, String>> = OnceLock::new();

/// Embeds texts, loading the model the first time. It takes a moment, so only what needs it asks.
pub fn embed(texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
    let model = LOADED.get_or_init(load).as_ref().map_err(Clone::clone)?;
    let mut model = model.lock().map_err(|_| "The embedding model stopped working.".to_string())?;
    model.embed(texts, Some(BATCH)).map_err(|e| format!("Embedding failed: {e}"))
}

/// A vector as pgvector reads it from text.
pub fn as_sql(vector: &[f32]) -> String {
    let parts: Vec<String> = vector.iter().map(f32::to_string).collect();
    format!("[{}]", parts.join(","))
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
}
