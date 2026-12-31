//! What the engine knows of chats: the ceiling a channel is read under, the chats people are linked to, and Sepia's own
//! address in a link. `sepia-chat` posts to them.

use crate::actors::Actor;
use sepia_gateway::keys;
use sepia_ontology::check::Need;
use sepia_ontology::model::Ontology;
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// The most a ceiling may let through: a level, and the compartments it may hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ceiling {
    pub level: usize,
    pub compartments: BTreeSet<String>,
}

impl Ceiling {
    /// The lowest there is, for a workspace whose ceiling isn't set: the first level, and no compartments.
    pub fn lowest() -> Self {
        Self { level: 0, compartments: BTreeSet::new() }
    }

    /// A ceiling as settings give it, `{ "level": "internal", "compartments": ["finance"] }`, checked against the model.
    pub fn parse(ontology: &Ontology, given: &Value) -> Result<Self, String> {
        let levels = ontology.levels.join(", ");
        let Some(level) = given["level"].as_str() else {
            return Err(format!("A ceiling is a level and its compartments, such as {{ \"level\": \"internal\", \"compartments\": [] }}. The levels are {levels}."));
        };
        let level = ontology.levels.iter().position(|l| l == level).ok_or_else(|| format!("`{level}` isn't a level. The levels are {levels}."))?;
        let mut compartments = BTreeSet::new();
        match &given["compartments"] {
            Value::Null => {}
            Value::Array(items) => {
                for item in items {
                    let Some(name) = item.as_str() else { return Err("A ceiling's compartments are a list of their names.".to_string()) };
                    if !ontology.compartments.iter().any(|c| c == name) {
                        return Err(format!("`{name}` isn't a compartment. The compartments are {}.", ontology.compartments.join(", ")));
                    }
                    compartments.insert(name.to_string());
                }
            }
            _ => return Err("A ceiling's compartments are a list of their names.".to_string()),
        }
        Ok(Self { level, compartments })
    }

    pub fn to_json(&self, ontology: &Ontology) -> Value {
        json!({ "level": ontology.levels.get(self.level), "compartments": self.compartments })
    }

    /// The lower of two ceilings: the lower level, and only the compartments both hold.
    pub fn meet(&self, other: &Ceiling) -> Ceiling {
        Ceiling { level: self.level.min(other.level), compartments: self.compartments.intersection(&other.compartments).cloned().collect() }
    }

    /// Whether something needing this may go out under the ceiling.
    pub fn covers(&self, need: &Need) -> bool {
        self.as_need().covers(need)
    }

    /// Whether this ceiling is within another one.
    pub fn within(&self, other: &Ceiling) -> bool {
        other.covers(&self.as_need())
    }

    fn as_need(&self) -> Need {
        Need { level: self.level, compartments: self.compartments.clone() }
    }

    /// A person as a channel reads for them: their own clearance, capped at the ceiling.
    pub fn cap(&self, person: &Actor) -> Actor {
        let mut reader = person.clone();
        reader.clearance.level = reader.clearance.level.min(self.level);
        reader.clearance.compartments = reader.clearance.compartments.intersection(&self.compartments).cloned().collect();
        reader
    }

    /// The account a shared channel is read as: cleared for exactly this ceiling, and only ever reading. On the record
    /// it's `carrier:channel`, such as `slack:C012AB3CD`.
    pub fn reader(&self, carrier: &str, channel: &str) -> Actor {
        Actor { id: format!("{carrier}:{channel}"), kind: CHANNEL.to_string(), works_for: None, via: None, clearance: self.as_need() }
    }
}

/// The kind of the account a shared channel reads as.
pub const CHANNEL: &str = "channel";

/// Every chat a person has linked themselves to, by its carrier's name, such as `slack`, the one they linked last first.
pub fn linked(client: &mut postgres::Client, person: &str) -> Vec<String> {
    client
        .query(
            "SELECT provider FROM sepia.channel_links WHERE person = $1 AND confirmed AND linked_by = person ORDER BY linked_at DESC, provider",
            &[&person],
        )
        .map(|rows| rows.iter().map(|r| r.get(0)).collect())
        .unwrap_or_default()
}

/// The chat a person goes by, if they're linked to any: the one they chose, while they're still linked to it, and
/// otherwise the one they linked last.
pub fn linked_to(client: &mut postgres::Client, person: &str) -> Option<String> {
    let linked = linked(client, person);
    let chosen: Option<String> = client.query_opt("SELECT prefs->>'chat_carrier' FROM sepia.actors WHERE id = $1", &[&person]).ok().flatten().and_then(|r| r.get(0));
    chosen.filter(|c| linked.contains(c)).or_else(|| linked.into_iter().next())
}

/// Each chat, with the settings that name the keys it posts with.
const CHATS: [(&str, &[&str]); 3] = [("slack", &["bot_token_env"]), ("discord", &["bot_token_env"]), ("teams", &["app_id_env", "tenant_env", "client_secret_env"])];

/// The first chat the firm set up, with every key it posts with.
pub fn set_up(client: &mut postgres::Client) -> Option<&'static str> {
    CHATS.iter().find_map(|(chat, names)| {
        let kept: Value = client.query_opt("SELECT value FROM sepia.settings WHERE key = $1", &[chat]).ok().flatten()?.get(0);
        names.iter().all(|n| kept[*n].as_str().is_some_and(|slot| keys::given(client, slot, chat).is_some())).then_some(*chat)
    })
}

/// Whether this is fit to be Sepia's own address, put in links in messages: https, or this machine exactly.
pub fn sepia_address(url: &str) -> bool {
    sepia_gateway::hosts::parse(url).is_some_and(|a| a.https || sepia_gateway::hosts::is_local(&a.host))
}

/// A value as words. One the reader can't read is said to be withheld, and text an outsider may have written is
/// only ever text.
pub fn plain(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Object(m) if m.get("withheld") == Some(&json!(true)) => "(withheld)".to_string(),
        Value::Object(m) if m.contains_key("untrusted_text") => plain(&m["untrusted_text"]),
        Value::Object(m) if m.contains_key("amount") => format!("{} {}", plain(&m["amount"]), plain(&m["currency"])).trim().to_string(),
        Value::Object(m) if m.contains_key("first") => plain(&m["first"]),
        Value::Array(items) => items.iter().map(plain).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

fn part(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// An address in Sepia, each part escaped.
pub fn url(app_url: &str, parts: &[&str]) -> String {
    format!("{app_url}/{}", parts.iter().map(|p| part(p)).collect::<Vec<_>>().join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ceiling_caps_level_and_compartments_alike() {
        let low = Ceiling { level: 1, compartments: ["procurement".to_string()].into() };
        let high = Ceiling { level: 3, compartments: ["procurement".to_string(), "finance".to_string()].into() };
        assert_eq!(high.meet(&low), low);
        assert!(low.within(&high) && !high.within(&low));
        let dana = Actor { id: "dana".into(), kind: "person".into(), works_for: None, via: None, clearance: Need { level: 2, compartments: ["procurement".to_string(), "finance".to_string()].into() } };
        let capped = low.cap(&dana);
        assert_eq!((capped.clearance.level, capped.clearance.compartments.len()), (1, 1));
        let reader = low.reader("slack", "C1");
        assert_eq!((reader.id.as_str(), reader.kind.as_str(), reader.clearance.level), ("slack:C1", CHANNEL, 1));
    }
}
