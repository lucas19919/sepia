//! Shared channels, kept one way for Slack, Teams and Discord: what everyone in one may be shown, the team whose new
//! work it gets, and whether it gets decisions waiting.

use super::Ceiling;
use sepia_engine::engine::Engine;
use sepia_ontology::model::Ontology;
use serde_json::{Value, json};

/// A shared channel Sepia posts to, as settings set it up.
#[derive(Debug, Clone)]
pub struct Shared {
    /// The carrier's id for it, such as Slack's C012AB3CD.
    pub id: String,
    /// What people call it, such as #buyers, for settings.
    pub name: String,
    /// Its ceiling, already under the workspace's.
    pub ceiling: Ceiling,
    /// The team whose new work it gets, if any.
    pub team: Option<String>,
    /// Whether it gets decisions waiting.
    pub decisions: bool,
}

/// The channels a carrier's setting keeps. One whose ceiling can't be read isn't posted to.
pub(crate) fn kept(ontology: &Ontology, setting: &Value, ceiling: &Ceiling) -> Vec<Shared> {
    let read = |c: &Value| {
        Some(Shared {
            id: c["id"].as_str()?.to_string(),
            name: c["name"].as_str().unwrap_or_default().to_string(),
            ceiling: Ceiling::parse(ontology, &c["ceiling"]).ok()?.meet(ceiling),
            team: c["team"].as_str().filter(|t| !t.is_empty()).map(str::to_string),
            decisions: c["decisions"].as_bool().unwrap_or(false),
        })
    };
    setting["channels"].as_array().into_iter().flatten().filter_map(read).collect()
}

/// Whose channels are being changed.
pub(crate) struct Carrier {
    /// The setting it's kept under, such as `slack`, and what people call it.
    pub key: &'static str,
    pub name: &'static str,
    /// What its ceiling is for, such as a workspace.
    pub whole: &'static str,
    pub longest_name: usize,
}

impl Carrier {
    /// Adds a channel, or changes the one with this id, which the carrier has checked: its name, its ceiling, which
    /// can't be above the whole's, its team, and whether it gets decisions waiting.
    pub fn set(&self, engine: &mut Engine<'_>, whole: &Ceiling, id: &str, given: &Value) -> Result<Value, String> {
        let name = given["name"].as_str().map(str::trim).unwrap_or_default();
        if name.chars().count() > self.longest_name {
            return Err(format!("A channel's name is at most {} characters.", self.longest_name));
        }
        let ontology = &engine.compiled.ontology;
        let ceiling = Ceiling::parse(ontology, &given["ceiling"]).map_err(|why| format!("Give the channel a `ceiling`: what everyone in it may be shown. {why}"))?;
        if !ceiling.within(whole) {
            return Err(format!(
                "A channel's ceiling can't be above the {0}'s, which is {1} with {2}. Lower the channel's, or raise the {0}'s first.",
                self.whole,
                ontology.levels.get(whole.level).cloned().unwrap_or_default(),
                if whole.compartments.is_empty() { "no compartments".to_string() } else { whole.compartments.iter().cloned().collect::<Vec<_>>().join(", ") },
            ));
        }
        let team = given["team"].as_str().map(str::trim).filter(|t| !t.is_empty());
        if let Some(team) = team
            && engine.client.query_opt("SELECT 1 FROM sepia.teams WHERE id = $1", &[&team]).map_err(|e| e.to_string())?.is_none()
        {
            return Err(format!("There's no team called `{team}`."));
        }
        let decisions = match &given["decisions"] {
            Value::Null => false,
            Value::Bool(b) => *b,
            _ => return Err("`decisions` is true or false.".to_string()),
        };
        let channel = json!({ "id": id, "name": name, "ceiling": ceiling.to_json(ontology), "team": team, "decisions": decisions });
        self.keep(engine, id, Some(&channel))?;
        Ok(json!({ "channel": channel }))
    }

    pub fn remove(&self, engine: &mut Engine<'_>, id: &str) -> Result<Value, String> {
        let found = self.keep(engine, id, None)?;
        Ok(json!({ "removed": id, "found": found }))
    }

    /// Keeps the carrier's channels with this one as it is now, or without it, and says whether it was there.
    fn keep(&self, engine: &mut Engine<'_>, id: &str, now: Option<&Value>) -> Result<bool, String> {
        let row = engine.client.query_opt("SELECT value FROM sepia.settings WHERE key = $1", &[&self.key]).map_err(|e| e.to_string())?;
        let mut stored: Value = row.ok_or_else(|| format!("{} isn't set up.", self.name))?.get(0);
        let mut channels = stored["channels"].as_array().cloned().unwrap_or_default();
        let before = channels.len();
        channels.retain(|c| c["id"] != json!(id));
        let found = channels.len() < before;
        channels.extend(now.cloned());
        stored["channels"] = json!(channels);
        engine.client.execute("UPDATE sepia.settings SET value = $2 WHERE key = $1", &[&self.key, &stored]).map_err(|e| e.to_string())?;
        Ok(found)
    }
}
