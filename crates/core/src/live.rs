//! The model the server answers with. A sync that loads a new version of the model's folder moves the server to it,
//! without a restart. Until the store has been synced with it, the server keeps the one it has, because the store's
//! levels were worked out with that one.

use postgres::GenericClient;
use sepia_ontology::{Compiled, compile_full, read_dir};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

/// Reads and compiles the model in a folder.
pub fn load(dir: &Path) -> Result<Compiled, String> {
    let inputs = read_dir(dir).map_err(|e| e.to_string())?;
    compile_full(&inputs).map_err(|outcome| {
        let first = outcome.errors.first().map(|e| format!("{}: {}", e.path, e.message)).unwrap_or_default();
        format!("The model in {} doesn't compile. {first}", dir.display())
    })
}

/// The model an empty workspace starts with: no types, and the levels a model from nothing is drafted with, so the first
/// one published from Build's Connect means the same by each level.
const EMPTY_MODEL: &str = "# An empty workspace, with no types yet. Connect a source in Build to draft the first model.
language: \"0.1\"
levels: [public, internal, confidential, restricted]
object_types: {}
";

/// Starts an empty workspace in a folder that's missing or holds nothing, so a new install needs no terminal step. Says
/// whether it did. A folder that holds something already is left as it is, and loading it says what's wrong.
pub fn start_empty(dir: &Path) -> Result<bool, String> {
    let holds_something = std::fs::read_dir(dir).map(|mut entries| entries.next().is_some()).unwrap_or(false);
    if holds_something {
        return Ok(false);
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("Can't make the model's folder {}: {e}. Check Sepia may write there, or give a folder it may.", dir.display()))?;
    // Written beside it, then moved in place, so a start that stops halfway never leaves half a model.
    let building = dir.join(".ontology.yaml.new");
    std::fs::write(&building, EMPTY_MODEL).and_then(|_| std::fs::rename(&building, dir.join("ontology.yaml"))).map_err(|e| {
        let _ = std::fs::remove_file(&building);
        format!("Can't write an empty model into {}: {e}. Check Sepia may write there, or give a folder it may.", dir.display())
    })?;
    Ok(true)
}

/// Whether a model is an empty workspace: no types, so nothing to read yet.
pub fn is_empty(compiled: &Compiled) -> bool {
    compiled.ontology.object_types.is_empty()
}

pub struct Live {
    /// Where the model is published. Without one, as in tests, it never changes.
    pub dir: Option<PathBuf>,
    current: RwLock<Arc<Compiled>>,
    /// The store's version last looked for in the folder and not found there, so it isn't compiled again each time.
    tried: Mutex<Option<String>>,
}

impl Live {
    pub fn new(dir: Option<PathBuf>, compiled: Compiled) -> Self {
        Self { dir, current: RwLock::new(Arc::new(compiled)), tried: Mutex::new(None) }
    }

    pub fn current(&self) -> Arc<Compiled> {
        self.current.read().map(|c| c.clone()).unwrap_or_else(|poisoned| poisoned.into_inner().clone())
    }

    /// Moves to the folder's model if the store's last sync loaded it, and says whether the store answered, so a request
    /// finds out in the same trip that its connection still works.
    pub fn catch_up<C: GenericClient>(&self, client: &mut C) -> bool {
        let Ok(synced) = client.query_typed_opt("SELECT version FROM sepia.syncs ORDER BY id DESC LIMIT 1", &[]) else { return false };
        if let (Some(dir), Some(row)) = (&self.dir, synced) {
            self.move_to(dir, row.get(0));
        }
        true
    }

    /// Moves directly to `latest` when a `LISTEN/NOTIFY` model-sync event arrives, without polling `sepia.syncs`.
    pub fn notify_version(&self, latest: String) {
        if let Some(dir) = &self.dir {
            self.move_to(dir, latest);
        }
    }

    fn move_to(&self, dir: &Path, latest: String) {
        if latest == self.current().version {
            return;
        }
        let Ok(mut tried) = self.tried.lock() else { return };
        if tried.as_deref() == Some(latest.as_str()) {
            return;
        }
        *tried = Some(latest.clone());
        if let Some(compiled) = load(dir).ok().filter(|c| c.version == latest)
            && let Ok(mut current) = self.current.write()
        {
            eprintln!("sepia: now answering with model {latest}");
            *current = Arc::new(compiled);
        }
    }
}
