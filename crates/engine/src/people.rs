//! People's names: "Ida Berg" beside the sign-in name `ida` Sepia knows her by. The first
//! admin gives theirs in setup, each person invited gives theirs as they accept, and in Settings each person may change
//! their own, and a manager anyone's. A person a directory provisions over SCIM shows the name it sent until they give
//! their own.
//!
//! A name goes only where the person's sign-in name already goes: to the person, to other people signed in as
//! themselves, who see colleagues' sign-in names on notes, decisions and work today, and to whoever may manage, whose
//! Settings list every account. Never to an agent, a service, a program with a person's token, or a model: `people` is
//! for Sepia's own screens, and only people may call it. It names only the accounts it's asked about, so nobody but a
//! manager can list everyone through it, and only people have names.

use crate::engine::{Call, Engine, Refusal};
use crate::tools::{Tool, optional_string};
use postgres::GenericClient;
use serde_json::{Map, Value, json};

/// The longest a name may be, in characters.
pub const LONGEST_NAME: usize = 80;
/// The most accounts one `people` call may ask about: more than any screen shows at once.
const MOST_ASKED: usize = 200;

/// A name as it's kept: trimmed, one space between words, and none when it's empty. Refused when it's longer than
/// [`LONGEST_NAME`] or holds a control character, such as a line break.
pub fn cleaned(raw: &str) -> Result<Option<String>, String> {
    if raw.chars().any(char::is_control) {
        return Err("A name is one line, without tabs or line breaks.".to_string());
    }
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.chars().count() > LONGEST_NAME {
        return Err(format!("A name is at most {LONGEST_NAME} characters. Shorten it, such as to a first and last name."));
    }
    Ok(Some(name).filter(|n| !n.is_empty()))
}

/// Keeps a person's name, or takes it away with `None`. Only a person's account takes one.
pub fn keep_in<C: GenericClient>(client: &mut C, id: &str, name: Option<&str>) -> Result<u64, postgres::Error> {
    client.execute("UPDATE sepia.actors SET display_name = $2 WHERE id = $1 AND kind = 'person'", &[&id, &name])
}

/// The names of these accounts, for those that are people with one: their own, else their directory's.
pub fn names_of<C: GenericClient>(client: &mut C, ids: &[String]) -> Result<Map<String, Value>, postgres::Error> {
    let rows = client.query(
        "SELECT a.id, COALESCE(NULLIF(a.display_name, ''), NULLIF(btrim(d.display_name), ''))
           FROM sepia.actors a LEFT JOIN sepia.directory_people d ON d.actor_id = a.id
          WHERE a.id = ANY($1) AND a.kind = 'person'",
        &[&ids],
    )?;
    Ok(rows.iter().filter_map(|r| Some((r.get::<_, String>(0), json!(r.get::<_, Option<String>>(1)?)))).collect())
}

/// One person's name, if they have one.
pub fn name_of<C: GenericClient>(client: &mut C, id: &str) -> Option<String> {
    names_of(client, &[id.to_string()]).ok()?.remove(id).and_then(|v| v.as_str().map(str::to_string))
}

/// Every person's name, for Settings, which only a manager reads.
pub fn every_name<C: GenericClient>(client: &mut C) -> Map<String, Value> {
    let ids: Vec<String> = client.query("SELECT id FROM sepia.actors WHERE kind = 'person'", &[]).map(|rows| rows.iter().map(|r| r.get(0)).collect()).unwrap_or_default();
    names_of(client, &ids).unwrap_or_default()
}

impl Engine<'_> {
    /// Only a person, signed in to Sepia's own screens as themselves: not an agent, a service, a model working for
    /// them, or a program with their token, over MCP, the bearer API or a chat.
    fn people_only(&self, call: &Call<'_>, what: &str) -> Result<(), Refusal> {
        if call.actor.kind == "person" && call.actor.via.is_none() && self.through().is_none() {
            return Ok(());
        }
        Err(Refusal::new("people_only", format!("Only a person signed in to Sepia as themselves {what}."), "Open Sepia and sign in as yourself."))
    }

    /// `people`: the names of the accounts asked about, by sign-in name, for those that are people with one.
    fn people(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        self.people_only(call, "reads people's names")?;
        let asked: Vec<String> = args["ids"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        if asked.len() > MOST_ASKED {
            return Err(Refusal::new("too_many", format!("Ask about at most {MOST_ASKED} people at once."), "Ask about the people on the screen."));
        }
        let names = names_of(&mut self.client, &asked)?;
        Ok(json!({ "people": names }))
    }

    /// `set_name`: a person's name, their own, or anyone's for whoever may manage. An empty name takes it away, and
    /// their sign-in name is shown again.
    fn set_name(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        self.people_only(call, "changes a name")?;
        let me = call.actor.id.clone();
        let person = optional_string(args, "person").map(str::to_string).unwrap_or_else(|| me.clone());
        if person != me && !crate::manager::may_manage(self, call.actor) {
            return Err(Refusal::new("only_your_own", "You may change only your own name.", "Ask whoever manages Sepia to change theirs."));
        }
        let name = cleaned(args["name"].as_str().unwrap_or_default()).map_err(|why| Refusal::new("bad_name", why, "Give the name the way people know them."))?;
        if keep_in(&mut self.client, &person, name.as_deref())? == 0 {
            return Err(Refusal::new("no_such_person", format!("There's no person called `{person}`."), "Check the sign-in name in Settings' People."));
        }
        Ok(json!({ "person": person, "name": name }))
    }
}

/// The tools this answers. Neither is listed: only Sepia's own screens call them.
pub(crate) const TOOLS: &[Tool] = &[Tool::unlisted("people", |e, c, a| e.people(c, a)), Tool::unlisted("set_name", |e, c, a| e.set_name(c, a))];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_kept_on_one_line_with_one_space_between_words() {
        assert_eq!(cleaned("  Ida   Berg ").unwrap().as_deref(), Some("Ida Berg"));
        assert_eq!(cleaned("   ").unwrap(), None);
        assert_eq!(cleaned("Zoë Müller-Lüdenscheidt").unwrap().as_deref(), Some("Zoë Müller-Lüdenscheidt"));
        assert!(cleaned("Ida\nBerg").is_err());
        assert!(cleaned(&"a".repeat(LONGEST_NAME + 1)).is_err());
        assert!(cleaned(&"ä".repeat(LONGEST_NAME)).is_ok());
    }
}
