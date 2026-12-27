//! People's comments on a record, and the colleagues they mention.
//!
//! - A comment sits on the record it's about, and shows in its history, so a person's timeline and an agent's
//!   semantic object both have it, with an id to cite, `Type/id#history.cN`.
//! - It's read at the record's level: anyone who may read the record reads its comments. A comment is its writer's
//!   own words, and the writer decides what to say in it. Someone who can't read the record isn't told it's there, not
//!   even as a count, so nothing they read moves when it's written. An agent or the copilot reads it as part of the
//!   record, at its capped clearance, marked as text people wrote.
//! - A mention is `@` and a person's id in the text. Each person mentioned has to be able to read the record, or the
//!   comment isn't written. The refusal is the same for someone who doesn't exist, so it says nothing about the record
//!   or the person.
//! - A mention reaches the person's Home, through `mentions`, which checks again, as they read it, that they may still
//!   read the record.
//! - Writing one changes something, so it commits with its line in the audit log, and only a person writes one: an
//!   agent keeps notes, and a model working for a person only reads.
//!
//! Agents in a record's notes:
//! - `@` and an agent's id mentions an agent, which wakes it with the record and the thread (`agents::round`). It has
//!   to be switched on, have a model, and be able to read the record within what the person asking may read, or the
//!   comment isn't written, with the same words as for someone who doesn't exist.
//! - It answers within what both it and the person who asked may read, and its answer is a comment of its own, with
//!   every number cited to the read it came from. It keeps what it was written at: only a reader cleared for all of
//!   that, person or model, reads its words and numbers, and anyone else sees it there, withheld.
//! - An agent only proposes: anything it would do goes through the action's approvals, as it does anywhere.

use super::*;
use crate::actors;
use sepia_ontology::check::Need;

const LONGEST_COMMENT: usize = 2000;
const MOST_MENTIONS: usize = 10;
/// How many of one person's questions an agent may have waiting, and how many one person may ask agents in a day.
const MOST_WAITING: i64 = 5;
const MOST_A_DAY: i64 = 50;
/// How many mentions Home lists unless asked for another number, and at most.
const MENTIONS_SHOWN: usize = 10;
const MOST_MENTIONS_SHOWN: usize = 50;
/// How many of a person's latest mentions are looked at, before those they can't read now are left out.
const MENTIONS_LOOKED_AT: i64 = 200;

fn people_only(call: &Call<'_>) -> Result<(), Refusal> {
    if call.actor.kind == "person" && call.actor.via.is_none() {
        return Ok(());
    }
    Err(Refusal::new("people_only", "Only a person comments on a record and is mentioned.", "An agent keeps notes on a record with `note` instead."))
}

/// The ids mentioned in a comment: each `@` at the start or after a space or punctuation, followed by an account's
/// name, in the order first written. A full stop or dash at the end belongs to the sentence, not the name.
pub(crate) fn mentioned(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<String> = Vec::new();
    for (at, c) in chars.iter().enumerate() {
        if *c != '@' || (at > 0 && (chars[at - 1].is_alphanumeric() || matches!(chars[at - 1], '_' | '.' | '-' | '@'))) {
            continue;
        }
        let name: String = chars[at + 1..].iter().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')).collect();
        let name = name.trim_end_matches(['.', '-']).to_ascii_lowercase();
        if !name.is_empty() && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

impl<'a> Engine<'a> {
    /// Whether someone may read a record: its type, and the record at their level.
    pub(super) fn may_read_record(&mut self, reader: &actors::Actor, ty: &str, id: &str) -> Result<bool, Refusal> {
        if !self.can_read_type(reader, ty) {
            return Ok(false);
        }
        let level = reader.clearance.level as i32;
        Ok(!self.rows(&format!("SELECT 1 FROM {} WHERE _id = $1 AND _level <= $2", table(ty)), &[&id, &level])?.is_empty())
    }

    /// Writes a comment on a record, as the person calling. Everyone it mentions must be able to read the record, or
    /// nothing is written.
    pub(super) fn comment(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let ty = ty.to_string();
        let object = format!("{ty}/{id}");
        let text = args["text"].as_str().unwrap_or_default().trim().to_string();
        if text.is_empty() || text.chars().count() > LONGEST_COMMENT {
            return Err(Refusal::new("bad_comment", format!("A comment is some text, at most {LONGEST_COMMENT} characters."), "Write it shorter."));
        }
        let names: Vec<String> = mentioned(&text).into_iter().filter(|n| *n != call.actor.id).collect();
        if names.len() > MOST_MENTIONS {
            return Err(Refusal::new("too_many_mentions", format!("A comment mentions at most {MOST_MENTIONS} people."), "Mention fewer, or share a list with a team instead."));
        }
        let mut agents = Vec::new();
        for name in &names {
            // The same answer for someone who doesn't exist as for someone who can't read the record, so trying names
            // says nothing about the record or who may read it.
            let refused = || {
                Refusal::new(
                    "cant_mention",
                    format!("Nobody called @{name} can read this record, so they wouldn't see your comment, and it wasn't saved."),
                    "Check the name, or mention someone who may read the record. Whoever manages access can give it to them in Settings.",
                )
            };
            let reader = match actors::current(&mut self.client, &self.compiled.ontology, name) {
                Ok(reader) if reader.kind == "person" || reader.kind == "agent" => reader,
                _ => return Err(refused()),
            };
            if reader.kind == "agent" {
                // An agent answers within what both it and the person asking may read, through its model.
                match self.answering_as(&reader, call.actor)? {
                    Some(answering) if self.may_read_record(&answering, &ty, &id)? => agents.push(reader.id.clone()),
                    _ => return Err(refused()),
                }
            } else if !self.may_read_record(&reader, &ty, &id)? {
                return Err(refused());
            }
        }
        for agent in &agents {
            self.may_ask_again(&call.actor.id, agent)?;
        }
        let row = self.client.query_one(
            "INSERT INTO sepia.comments (object, author, text, mentions) VALUES ($1, $2, $3, $4) RETURNING id, created_at::text",
            &[&object, &call.actor.id, &text, &names],
        )?;
        let comment: i64 = row.get(0);
        // Each agent mentioned has the record on its list, for this comment, to answer the person who wrote it.
        for agent in &agents {
            self.rows(
                "INSERT INTO sepia.agent_work (agent, object, reason, why, comment_id, asked_by) VALUES ($1, $2, 'changed', 'Mentioned in the notes', $3, $4) RETURNING id",
                &[agent, &object, &comment, &call.actor.id],
            )?;
        }
        call.records.push(object.clone());
        Ok(json!({ "comment": comment, "object": object, "part": format!("{object}#history.c{comment}"), "at": row.get::<_, String>(1), "mentions": names, "asked": agents }))
    }

    /// Refuses a question to an agent from someone who has asked as much as one person may: each costs its model's
    /// price, out of what the agent and the firm may spend this month, which everyone shares.
    fn may_ask_again(&mut self, asker: &str, agent: &str) -> Result<(), Refusal> {
        let row = self.client.query_one(
            "SELECT count(*) FILTER (WHERE agent = $2 AND state IN ('due', 'running')), count(*) FILTER (WHERE created_at > now() - interval '1 day')
             FROM sepia.agent_work WHERE asked_by = $1 AND comment_id IS NOT NULL",
            &[&asker, &agent],
        )?;
        let (waiting, today): (i64, i64) = (row.get(0), row.get(1));
        if waiting >= MOST_WAITING {
            return Err(Refusal::new("too_many_questions", format!("@{agent} still has {waiting} questions of yours to answer, so your comment wasn't saved."), "Wait for its answers, then ask again."));
        }
        if today >= MOST_A_DAY {
            return Err(Refusal::new("too_many_questions", format!("You've asked agents {today} questions in a day, the most one person may, so your comment wasn't saved."), "Ask again tomorrow, or write the comment without mentioning an agent."));
        }
        Ok(())
    }

    /// What an agent mentioned by `asker` answers within: what both may read, capped at what its model may receive.
    /// Nothing, if it isn't switched on or has no model, so it couldn't answer.
    pub(crate) fn answering_as(&mut self, agent: &actors::Actor, asker: &actors::Actor) -> Result<Option<actors::Actor>, Refusal> {
        if self.rows("SELECT 1 FROM sepia.agents WHERE id = $1 AND enabled", &[&agent.id])?.is_empty() {
            return Ok(None);
        }
        let levels = self.compiled.ontology.levels.clone();
        let Ok(Some(endpoint)) = sepia_gateway::for_job(&mut self.client, &levels, &format!("agent:{}", agent.id)) else { return Ok(None) };
        let mut answering = crate::reason::capped(agent, &endpoint, 0);
        answering.clearance.level = answering.clearance.level.min(asker.clearance.level);
        answering.clearance.compartments.retain(|c| asker.clearance.compartments.contains(c));
        answering.via = None;
        Ok(Some(answering))
    }

    /// Who may be mentioned in a record's notes, for the screen's `@` suggestions: the people who may read it, and the
    /// agents that could answer the person asking there. Only names, matching `prefix`, and only on a record the person
    /// may read.
    pub(super) fn mentionable(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let ty = ty.to_string();
        let prefix = args["prefix"].as_str().unwrap_or_default().trim().to_ascii_lowercase();
        let rows = self.rows(
            "SELECT x.id, x.kind FROM sepia.actors x LEFT JOIN sepia.agents a ON a.id = x.id
             WHERE x.disabled_at IS NULL AND x.id <> $1 AND (x.kind = 'person' OR (x.kind = 'agent' AND a.enabled)) AND x.id LIKE $2 || '%'
             ORDER BY x.kind DESC, x.id LIMIT 40",
            &[&call.actor.id, &prefix],
        )?;
        let mut out = Vec::new();
        for row in &rows {
            let (who, kind): (String, String) = (row.get(0), row.get(1));
            let Ok(actor) = actors::current(&mut self.client, &self.compiled.ontology, &who) else { continue };
            let reads = if kind == "agent" {
                match self.answering_as(&actor, call.actor)? {
                    Some(answering) => self.may_read_record(&answering, &ty, &id)?,
                    None => false,
                }
            } else {
                self.may_read_record(&actor, &ty, &id)?
            };
            if reads {
                out.push(json!({ "id": who, "kind": kind }));
            }
            if out.len() == 10 {
                break;
            }
        }
        Ok(json!({ "mentionable": out }))
    }

    /// One of the answer's cited numbers, for a reader cleared for all of what the answer was written at
    /// (`answer_for` shows nothing to anyone else).
    pub(crate) fn fact_for(&mut self, call: &mut Call<'_>, fact: &Value) -> Result<Value, Refusal> {
        // A number read in a document opens at its passage for a reader who may read the document now. Anyone else
        // gets nothing of it, not even the number, since it's the document's.
        let passage = match fact["source"]["part"].as_str().and_then(crate::quotes::parse_citation) {
            Some((document, chunk)) => match self.passage_for(call, &document, chunk, None, None)? {
                Some(passage) => Some(passage),
                None => {
                    call.withheld.push(format!("fact/{}", fact["id"]));
                    return Ok(json!({ "id": fact["id"], "withheld": true }));
                }
            },
            None => None,
        };
        let objects: Vec<String> = fact["source"]["objects"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        let about = match objects.first() {
            Some(o) => json!({ "object": o, "title": self.title_of_object(call, o) }),
            None => Value::Null,
        };
        let mut shown = json!({ "id": fact["id"], "shown": fact["shown"], "value": fact["value"], "tool": fact["source"]["tool"], "about": about, "read_at": fact["source"]["at"] });
        if let Some(part) = fact["source"]["part"].as_str() {
            shown["part"] = json!(part);
        }
        if let Some(passage) = passage {
            shown["passage"] = passage;
        }
        // The property it was read from, where the read was of a record's fields, so its source can say what it is.
        if let Some(field) = fact["source"]["path"].as_str().and_then(|p| p.rsplit_once("/fields/")).and_then(|(_, f)| f.split('/').next()) {
            shown["field"] = json!(field);
        }
        Ok(shown)
    }

    fn title_of_object(&mut self, call: &mut Call<'_>, object: &str) -> Value {
        match object.split_once('/') {
            Some((ty, id)) => self.title_of(call, ty, id).unwrap_or(Value::Null),
            None => Value::Null,
        }
    }

    /// An agent's answer in a record's notes, as the reader may read it: its words and numbers to a reader cleared for
    /// all of what the answer was written at, and nothing to anyone else, person or model. Its words are a model's,
    /// written from what it read at that clearance, so like a question an agent asks (`ask_person`) they keep it: a
    /// name or a phrase from above the reader would otherwise reach them, even with every number withheld.
    pub(crate) fn answer_for(&mut self, call: &mut Call<'_>, text: &str, facts: &Value, written: &Need) -> Result<Value, Refusal> {
        if !call.actor.clearance.covers(written) {
            call.withheld.push("answer".to_string());
            return Ok(json!({ "text": withheld(), "facts": [] }));
        }
        let mut shown = Vec::new();
        for fact in facts.as_array().into_iter().flatten() {
            shown.push(self.fact_for(call, fact)?);
        }
        Ok(json!({ "text": untrusted(json!(text)), "facts": shown }))
    }

    /// The comments that mention the person calling, newest first, for their Home. Each is checked again now: one on a
    /// record they can't read any more is left out and not counted.
    pub(super) fn mentions(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let most = args.get("limit").and_then(Value::as_u64).map(|n| n as usize).unwrap_or(MENTIONS_SHOWN).clamp(1, MOST_MENTIONS_SHOWN);
        let me = vec![call.actor.id.clone()];
        let rows = self.rows(
            &format!("SELECT id, object, author, text, created_at::text FROM sepia.comments WHERE mentions @> $1 ORDER BY id DESC LIMIT {MENTIONS_LOOKED_AT}"),
            &[&me],
        )?;
        let mut shown = Vec::new();
        for row in &rows {
            if shown.len() == most {
                break;
            }
            let written: String = row.get(1);
            let Ok((ty, id)) = self.visible(call, &written) else { continue };
            let ty = ty.to_string();
            let object = format!("{ty}/{id}");
            let title = self.title_of(call, &ty, &id)?;
            call.records.push(object.clone());
            let comment: i64 = row.get(0);
            shown.push(json!({
                "comment": comment,
                "part": format!("{object}#history.c{comment}"),
                "object": object,
                "title": title,
                "by": row.get::<_, String>(2),
                "text": untrusted(json!(row.get::<_, String>(3))),
                "at": row.get::<_, String>(4),
            }));
        }
        Ok(json!({ "mentions": shown }))
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::listed("comment", Who::People, 110, comment_definition, |e, c, a| e.comment(c, a)),
    Tool::listed("mentions", Who::People, 120, mentions_definition, |e, c, a| e.mentions(c, a)),
    Tool::unlisted("mentionable", |e, c, a| e.mentionable(c, a)),
];

fn comment_definition() -> Value {
    json!({
        "name": "comment",
        "description": "Comments on a record, as you, for colleagues to read on its timeline. Mention a colleague with @ and their id, as in @pat, and it reaches their Home. Everyone you mention must be able to read the record, or the comment isn't saved. Anyone who may read the record reads it.",
        "inputSchema": {
            "type": "object",
            "properties": { "object": { "type": "string", "description": "A record, written Type/id." }, "text": { "type": "string", "description": "At most 2000 characters." } },
            "required": ["object", "text"]
        }
    })
}

fn mentions_definition() -> Value {
    json!({
        "name": "mentions",
        "description": "Lists the comments that mention you, newest first, each with its record, on records you may still read.",
        "inputSchema": { "type": "object", "properties": { "limit": { "type": "integer", "description": "At most 50. Defaults to 10." } } }
    })
}

#[cfg(test)]
mod tests {
    use super::mentioned;

    #[test]
    fn a_mention_is_an_at_and_a_name_after_a_space_or_punctuation() {
        assert_eq!(mentioned("@pat, can you look? cc @sam_lee."), ["pat", "sam_lee"]);
        assert_eq!(mentioned("Mail pat@firm.example, not @Pat-"), ["pat"]);
        assert_eq!(mentioned("(@ana.b) and @ana.b again, @ alone"), ["ana.b"]);
        assert!(mentioned("no one here").is_empty());
    }
}
