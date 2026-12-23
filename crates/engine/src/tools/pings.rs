//! Pings, as tools: an agent asks a person about a piece of its work, the person reads what they've
//! been asked and answers, and each person reads and sets where and how often their notices come. Sending them is
//! `crate::pings`, which reads every one through these tools as its reader.
//!
//! - **A question** is about one piece of the agent's own open work, to one person who may read that work. Its text is
//!   what the agent's model wrote, held to the rules of an answer before it gets here: each number cited and put in as
//!   Sepia read it. Each fact it cites is read again as the person, and has to give them the same value, and a record
//!   the session read that the person can't read mustn't be named in it, by its title or its id. Otherwise it isn't
//!   asked. It names the records it's about, and every time it's read, as whoever reads it, the work, each record it
//!   names and each fact are checked again, so a ceiling lowered later, or a clearance taken away, hides it. A question
//!   that's hidden isn't counted. Its words keep the clearance they were written at, the session's, as a work item's
//!   title keeps its writer's: only someone cleared for that is asked, and anyone who isn't, then or later, has them
//!   withheld, wherever they're read.
//! - **An answer** is the person's own words, as text, never instructions to the agent. It goes on the work the
//!   question was about, as a note by the person at the clearance they answered at, and the agent is given that work
//!   again. Only the person asked may answer, once.
//! - **Notices** are a mention, a watch firing and a decision waiting past its due time. Each person chooses where
//!   each kind reaches them (their channel, email, or only in Sepia) and how often (at once, or in a digest). Only they
//!   set their own.
//! - **A language** is the one each person reads Sepia's own screens in, English or German, kept with them so it
//!   follows them to any device. Only they set their own. The model's own text and the engine's messages don't change.

use super::*;
use crate::actors::{self, Actor};
use sepia_ontology::check::Need;
use std::collections::BTreeSet;

const LONGEST_QUESTION: usize = 1500;
const LONGEST_ANSWER: usize = 2000;
/// How many questions one read lists, newest first.
const MOST_QUESTIONS: i64 = 50;
/// How many records a session read are looked at for names in a question.
const MOST_NAMES_LOOKED_AT: usize = 500;

/// The kinds of notice a person chooses for, the places one may go and how often.
pub const KINDS: [&str; 3] = ["mention", "watch", "past_due"];
pub const PLACES: [&str; 3] = ["channel", "email", "sepia"];
pub const OFTEN: [&str; 2] = ["now", "digest"];
/// The languages Sepia's own screens come in. English is the default.
pub const LANGUAGES: [&str; 2] = ["en", "de"];

/// The language a person chose for Sepia's own screens, or the workspace's if they haven't (set in the first-run setup),
/// or English if neither is set, or if it can't be read.
pub fn language(client: &mut postgres::Client, person: &str) -> String {
    client
        .query_opt("SELECT language FROM sepia.languages WHERE person = $1", &[&person])
        .ok()
        .flatten()
        .map(|row| row.get::<_, String>(0))
        .or_else(|| crate::setup::language(client))
        .filter(|l| LANGUAGES.contains(&l.as_str()))
        .unwrap_or_else(|| LANGUAGES[0].to_string())
}

fn people_only(call: &Call<'_>) -> Result<(), Refusal> {
    if call.actor.kind == "person" && call.actor.via.is_none() {
        return Ok(());
    }
    Err(Refusal::new("people_only", "Only a person is asked questions, answers them and chooses their notices.", "An agent asks a person with `ask_person`."))
}

fn int_arg(args: &Value, name: &str) -> Result<i64, Refusal> {
    args.get(name).and_then(Value::as_i64).ok_or_else(|| Refusal::new("missing_argument", format!("`{name}` is required, as a number."), format!("Give `{name}`.")))
}

fn no_question(id: i64) -> Refusal {
    Refusal::new("not_found", format!("There's no question {id} for you that you may read."), "Use `questions` to see what you've been asked.")
}

/// Every `Type/id` in a reply, for the records a session read.
fn objects_in(value: &Value, types: &BTreeSet<&str>, out: &mut BTreeSet<String>) {
    if out.len() >= MOST_NAMES_LOOKED_AT {
        return;
    }
    match value {
        Value::String(s) => {
            if let Some((ty, id)) = s.split_once('/')
                && types.contains(ty)
                && !id.is_empty()
                && !id.contains(['/', '#', ' '])
            {
                out.insert(s.clone());
            }
        }
        Value::Array(items) => items.iter().for_each(|v| objects_in(v, types, out)),
        Value::Object(map) => map.values().for_each(|v| objects_in(v, types, out)),
        _ => {}
    }
}

/// A value as words, for looking for a name in a question.
fn words_of(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Object(m) if m.contains_key("untrusted_text") => words_of(&m["untrusted_text"]),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// Whether `text` holds `name` as a whole word or more, ignoring case. Short names, such as a single letter, say too
/// little to look for.
fn names(text: &str, name: &str) -> bool {
    let name = name.trim().to_lowercase();
    if name.chars().count() < 3 {
        return false;
    }
    let text = text.to_lowercase();
    text.match_indices(&name).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + name.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

impl Engine<'_> {
    /// What a question's words need: the clearance they were written at. One from before that was kept needs the top
    /// level, since what it was written at isn't known.
    pub(crate) fn question_need(&self, level: Option<i32>, compartments: Option<Vec<String>>) -> Need {
        match level {
            Some(level) => Need { level: level.max(0) as usize, compartments: compartments.unwrap_or_default().into_iter().collect() },
            None => Need { level: self.compiled.ontology.levels.len().saturating_sub(1), compartments: Default::default() },
        }
    }

    /// Whether a fact, read again as `reader` by the call that gave it, gives them the same value.
    fn fact_reads_same(&mut self, reader: &Actor, fact: &Value) -> bool {
        let (Some(tool), Some(path)) = (fact["source"]["tool"].as_str(), fact["source"]["path"].as_str()) else { return false };
        if !crate::reason::READ_TOOLS.contains(&tool) {
            return false;
        }
        let mut as_them = Call::new(reader);
        match self.run_tool(&mut as_them, tool, &fact["source"]["args"]) {
            Ok(result) => result.pointer(path) == Some(&fact["value"]),
            Err(_) => false,
        }
    }

    /// Whether `reader` may be shown a question now: its work, each record it names, and each fact it cites.
    fn question_shown(&mut self, reader: &Actor, item: i64, named: &[String], facts: &Value) -> Result<bool, Refusal> {
        let mut as_them = Call::new(reader);
        if self.work(&mut as_them, &json!({ "id": item })).is_err() {
            return Ok(false);
        }
        for object in named {
            let Some((ty, id)) = object.split_once('/') else { return Ok(false) };
            if !self.may_read_record(reader, ty, id)? {
                return Ok(false);
            }
        }
        for fact in facts.as_array().into_iter().flatten() {
            if !self.fact_reads_same(reader, fact) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The records a question names: the work's own record, those its facts are about, and each record its session
    /// read whose title or id is in the text. A record the person may not read can't be named at all.
    fn named_in(&mut self, call: &mut Call<'_>, session: Option<i64>, person: &Actor, text: &str, object: &str, facts: &Value) -> Result<Vec<String>, Refusal> {
        let types: BTreeSet<&str> = self.compiled.ontology.object_types.keys().map(String::as_str).collect();
        let mut read = BTreeSet::new();
        if let Some(session) = session {
            for row in self.rows("SELECT result FROM sepia.session_steps WHERE session_id = $1 AND result IS NOT NULL ORDER BY n", &[&session])? {
                objects_in(&row.get::<_, Value>(0), &types, &mut read);
            }
        }
        let mut named = vec![object.to_string()];
        for fact in facts.as_array().into_iter().flatten() {
            for o in fact["source"]["objects"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                if !named.iter().any(|n| n == o) {
                    named.push(o.to_string());
                }
            }
        }
        for seen in read {
            if named.contains(&seen) {
                continue;
            }
            let Some((ty, id)) = seen.split_once('/') else { continue };
            let title = self.title_of(call, ty, id).map(|t| words_of(&t)).unwrap_or_default();
            if !(names(text, &title) || names(text, id)) {
                continue;
            }
            named.push(seen.clone());
        }
        for o in &named {
            let Some((ty, id)) = o.split_once('/') else { continue };
            if !self.may_read_record(person, ty, id)? {
                return Err(Refusal::new(
                    "not_for_them",
                    format!("The question names something {} may not read, so it wasn't asked.", person.id),
                    "Ask without naming it, or ask someone who may read it.",
                ));
            }
        }
        Ok(named)
    }

    /// An agent asks a person about a piece of its own open work. See the module's notes for what's checked.
    pub(super) fn ask_person(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let only = || Refusal::new("agent_only", "Only an internal agent asks a person this way.", "A person comments on the record and mentions whoever they want to ask.");
        if call.actor.kind != "agent" || self.rows("SELECT 1 FROM sepia.agents WHERE id = $1", &[&call.actor.id])?.is_empty() {
            return Err(only());
        }
        let session: Option<i64> = call.actor.via.as_deref().and_then(|v| v.strip_prefix("session:")).and_then(|n| n.parse().ok());
        let item = int_arg(args, "work")?;
        let asked = string_arg(args, "person")?.trim().to_ascii_lowercase();
        let text = string_arg(args, "question")?.trim().to_string();
        if text.chars().count() > LONGEST_QUESTION {
            return Err(Refusal::new("too_long", format!("A question is at most {LONGEST_QUESTION} characters."), "Ask it shorter."));
        }
        let found = self.work(call, &json!({ "id": item }))?;
        let open = ["open", "in_progress", "waiting"].contains(&found["state"].as_str().unwrap_or_default());
        if found["owner_kind"] != "agent" || found["owner"] != json!(call.actor.id) || !open {
            return Err(Refusal::new("not_yours", "You can only ask about a piece of work that's yours and still open.", "Use `work` with owner `me` to find yours."));
        }
        let object = found["object"].as_str().unwrap_or_default().to_string();
        // The same answer for someone who doesn't exist as for someone who can't read the work, so trying names says
        // nothing about who may read what.
        let cant = || {
            Refusal::new(
                "cant_ask",
                format!("Nobody called {asked} can read this piece of work, so they can't be asked about it."),
                "Ask whoever you work for, or hand_over to a person who may read it.",
            )
        };
        let person = match actors::current(&mut self.client, &self.compiled.ontology, &asked) {
            Ok(person) if person.kind == "person" => person,
            _ => return Err(cant()),
        };
        if self.work(&mut Call::new(&person), &json!({ "id": item })).is_err() {
            return Err(cant());
        }
        // The question's own words may hold anything the session read, so they keep its clearance, as a work item's
        // title keeps its writer's, and only someone cleared for that is asked. The same answer as above, so asking
        // says nothing about the person's clearance.
        let writer_level = call.actor.clearance.level as i32;
        let writer_compartments: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        if !person.clearance.covers(&call.actor.clearance) {
            return Err(cant());
        }
        if !self.rows("SELECT 1 FROM sepia.questions WHERE item_id = $1 AND state = 'asked'", &[&item])?.is_empty() {
            return Err(Refusal::new(
                "already_asked",
                "You already asked about this piece of work, and the answer hasn't come back. You'll be given the work again when it does.",
                "Note what you're waiting for, and finish.",
            ));
        }
        // What the loop read for it, never what the model said it read.
        let facts = args["evidence"]["facts"].clone();
        let facts = if facts.is_array() { facts } else { json!([]) };
        for fact in facts.as_array().into_iter().flatten() {
            if !self.fact_reads_same(&person, fact) {
                return Err(Refusal::new(
                    "not_for_them",
                    format!("[[{}]] is something {} may not read, so the question can't quote it, and it wasn't asked.", fact["id"], person.id),
                    "Ask without it, or ask someone who may read it.",
                ));
            }
        }
        let named = self.named_in(call, session, &person, &text, &object, &facts)?;
        let saw_values = !facts.as_array().is_none_or(Vec::is_empty) || named.len() > 1;
        // On the work's thread, it's read by whoever may read the work and is cleared for what the session wrote it at.
        let (level, held) = (writer_level, writer_compartments.clone());
        let row = self.rows(
            "INSERT INTO sepia.questions (item_id, agent, person, text, facts, names, draft_saw_values, session_id, writer_level, writer_compartments)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) RETURNING id",
            &[&item, &call.actor.id, &person.id, &text, &facts, &named, &saw_values, &session, &writer_level, &writer_compartments],
        )?;
        let question: i64 = row[0].get(0);
        self.rows(
            "INSERT INTO sepia.work_events (item_id, actor, kind, text, session_id, level, compartments) VALUES ($1, $2, 'note', $3, $4, $5, $6) RETURNING 1",
            &[&item, &call.actor.id, &format!("Asked {}: {text}", person.id), &session, &level, &held],
        )?;
        call.records.push(object);
        Ok(json!({
            "question": question,
            "asked": person.id,
            "work": item,
            "note": "They're asked where they are. You'll be given this piece of work again with their answer, so finish now.",
        }))
    }

    /// The questions agents have asked the person calling, newest first: `open` (the default), `answered` or `all`, or
    /// one by `id`. Each is read as they may read it now, and one they can't isn't listed or counted.
    pub(super) fn questions(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let state = optional_string(args, "state").unwrap_or("open");
        let filter = match state {
            "open" => "state = 'asked'",
            "answered" => "state = 'answered'",
            "all" => "true",
            _ => return Err(Refusal::new("bad_state", "`state` is open, answered or all.", "Leave it out for the questions still waiting.")),
        };
        let one = args.get("id").and_then(Value::as_i64);
        let rows = self.rows(
            &format!(
                "SELECT id, item_id, agent, text, facts, names, draft_saw_values, state, asked_at::text, place, answer, answer_level, answer_compartments, answered_at::text, answered_through,
                        writer_level, writer_compartments
                 FROM sepia.questions WHERE person = $1 AND ($2::bigint IS NULL OR id = $2) AND ({filter}) ORDER BY id DESC LIMIT {MOST_QUESTIONS}"
            ),
            &[&call.actor.id, &one],
        )?;
        let reader = call.actor.clone();
        let mut shown = Vec::new();
        for row in &rows {
            let (id, item, named, facts): (i64, i64, Vec<String>, Value) = (row.get(0), row.get(1), row.get(5), row.get(4));
            if !self.question_shown(&reader, item, &named, &facts)? {
                continue;
            }
            let work = self.work(call, &json!({ "id": item }))?;
            let object = work["object"].as_str().unwrap_or_default().to_string();
            call.records.push(object.clone());
            let text = if reader.clearance.covers(&self.question_need(row.get(15), row.get(16))) { json!(row.get::<_, String>(3)) } else { withheld() };
            let mut q = json!({
                "question": id,
                "work": item,
                "object": object,
                "record": work["record"],
                "about": work["title"],
                "agent": row.get::<_, String>(2),
                "text": text,
                "saw_values": row.get::<_, bool>(6),
                "state": row.get::<_, String>(7),
                "asked_at": row.get::<_, String>(8),
                "asked_in": row.get::<_, Option<String>>(9),
            });
            if let Some(answer) = row.get::<_, Option<String>>(10) {
                let need = Need { level: row.get::<_, Option<i32>>(11).unwrap_or(0).max(0) as usize, compartments: row.get::<_, Option<Vec<String>>>(12).unwrap_or_default().into_iter().collect() };
                q["answer"] = if reader.clearance.covers(&need) { untrusted(json!(answer)) } else { withheld() };
                q["answered_at"] = json!(row.get::<_, Option<String>>(13));
                q["answered_in"] = json!(row.get::<_, Option<String>>(14));
            }
            shown.push(q);
        }
        if let Some(id) = one
            && shown.is_empty()
        {
            return Err(no_question(id));
        }
        Ok(json!({ "questions": shown }))
    }

    /// The person asked answers, once. Their words go on the work the question was about, as theirs, and the agent is
    /// given that work again.
    pub(super) fn answer_question(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let id = int_arg(args, "question")?;
        let text = string_arg(args, "text")?.trim().to_string();
        if text.chars().count() > LONGEST_ANSWER {
            return Err(Refusal::new("too_long", format!("An answer is at most {LONGEST_ANSWER} characters."), "Write it shorter."));
        }
        let rows = self.rows("SELECT item_id, agent, person, state, names, facts FROM sepia.questions WHERE id = $1 FOR UPDATE", &[&id])?;
        let Some(row) = rows.first() else { return Err(no_question(id)) };
        let (item, agent, person, state, named, facts): (i64, String, String, String, Vec<String>, Value) = (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4), row.get(5));
        let reader = call.actor.clone();
        if person != reader.id || !self.question_shown(&reader, item, &named, &facts)? {
            return Err(no_question(id));
        }
        if state != "asked" {
            return Err(Refusal::new("already_answered", "This question has already been answered.", "Open the piece of work to see where it stands."));
        }
        let through = self.through().unwrap_or("sepia").to_string();
        // The answer is written to the agent, as a question to the copilot is written to its model, so it's kept where
        // both may read it: the lower of their clearances, and the compartments they share. The person is told the
        // agent reads it before they answer.
        let asker = actors::current(&mut self.client, &self.compiled.ontology, &agent).ok();
        let level = asker.as_ref().map_or(reader.clearance.level, |a| a.clearance.level.min(reader.clearance.level)) as i32;
        let held: Vec<String> = match &asker {
            Some(a) => reader.clearance.compartments.intersection(&a.clearance.compartments).cloned().collect(),
            None => reader.clearance.compartments.iter().cloned().collect(),
        };
        self.rows(
            "UPDATE sepia.questions SET state = 'answered', answer = $2, answer_level = $3, answer_compartments = $4, answered_through = $5, answered_at = now() WHERE id = $1 RETURNING 1",
            &[&id, &text, &level, &held, &through],
        )?;
        self.rows(
            "INSERT INTO sepia.work_events (item_id, actor, kind, text, level, compartments) VALUES ($1, $2, 'note', $3, $4, $5) RETURNING 1",
            &[&item, &reader.id, &text, &level, &held],
        )?;
        // The agent is given its work again, if it's still its own, with the answer.
        let object: String = self.rows("SELECT object FROM sepia.work_items WHERE id = $1", &[&item])?[0].get(0);
        self.rows(
            "INSERT INTO sepia.agent_work (agent, object, reason, item_id, why)
             SELECT $1, $2, 'work', $3, 'answered' FROM sepia.work_items w
             WHERE w.id = $3 AND w.owner_kind = 'agent' AND w.owner = $1 AND w.state IN ('open', 'in_progress', 'waiting')
               AND NOT EXISTS (SELECT 1 FROM sepia.agent_work a WHERE a.agent = $1 AND a.item_id = $3 AND a.state = 'due')
             RETURNING 1",
            &[&agent, &object, &item],
        )?;
        call.records.push(object.clone());
        Ok(json!({ "answered": id, "work": item, "object": object, "agent": agent }))
    }

    /// Where and how often each kind of notice reaches the person calling, and where it could.
    pub(super) fn notifications(&mut self, call: &mut Call<'_>, _args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let person = call.actor.id.clone();
        let channel = crate::channels::linked_to(&mut self.client, &person);
        let chats = crate::channels::linked(&mut self.client, &person);
        let email = self.rows("SELECT address FROM sepia.mail_people WHERE person = $1", &[&person])?.first().map(|r| r.get::<_, String>(0));
        let mail_set_up = !self.rows("SELECT 1 FROM sepia.settings WHERE key = 'mail'", &[])?.is_empty();
        // The chat the firm set up, so someone not linked yet is told which to link.
        let set_up = crate::channels::carriers(self).first().map(|c| c.shape().through.to_string());
        let mut choices = Vec::new();
        for kind in KINDS {
            let (place, often, chosen) = choice(&mut self.client, &person, kind, channel.is_some());
            choices.push(json!({ "kind": kind, "place": place, "often": often, "chosen": chosen }));
        }
        Ok(json!({
            "choices": choices,
            // Where they could be told: the chat they go by, if any, every chat they're linked to, which they may pick
            // from, and their address if mail is set up.
            "channel": channel,
            "chats": chats,
            "set_up": set_up,
            "email": if mail_set_up { json!(email) } else { Value::Null },
            "mail_set_up": mail_set_up,
        }))
    }

    /// Sets where and how often one kind of notice reaches the person calling, from `kind`, `place` and `often`, and
    /// with `chat`, which of the chats they're linked to is theirs. Only a person sets their own.
    pub(super) fn set_notifications(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        if optional_string(args, "person").is_some_and(|p| p != call.actor.id) {
            return Err(Refusal::new("only_your_own", "Only you set where and how often your own notices come.", "Ask them to set theirs in Settings."));
        }
        if let Some(chat) = optional_string(args, "chat") {
            let person = call.actor.id.clone();
            let chats = crate::channels::linked(&mut self.client, &person);
            if !chats.iter().any(|c| c == chat) {
                let fix = if chats.is_empty() { "Link a chat in Settings first.".to_string() } else { format!("Pick one you're linked to: {}.", chats.join(", ")) };
                return Err(Refusal::new("not_linked", format!("You aren't linked to `{chat}`, so it can't be your chat."), fix));
            }
            self.rows(
                "INSERT INTO sepia.chat_choices (person, carrier) VALUES ($1, $2)
                 ON CONFLICT (person) DO UPDATE SET carrier = EXCLUDED.carrier, set_at = now() RETURNING 1",
                &[&person, &chat],
            )?;
            if args.get("kind").is_none() {
                return self.notifications(call, args);
            }
        }
        let kind = string_arg(args, "kind")?;
        let place = string_arg(args, "place")?;
        let often = optional_string(args, "often").unwrap_or("now");
        if !KINDS.contains(&kind) {
            return Err(Refusal::new("bad_kind", format!("`kind` is one of {}.", KINDS.join(", ")), "Give one of those."));
        }
        if !PLACES.contains(&place) || !OFTEN.contains(&often) {
            return Err(Refusal::new("bad_choice", "`place` is channel, email or sepia, and `often` is now or digest.", "Give one of those."));
        }
        let person = call.actor.id.clone();
        if place == "channel" && crate::channels::linked_to(&mut self.client, &person).is_none() {
            return Err(Refusal::new("not_linked", "You aren't linked to a chat yet, so notices can't go there.", "Link it in Settings first, under the chat your firm set up."));
        }
        if place == "email" && self.rows("SELECT 1 FROM sepia.mail_people WHERE person = $1", &[&person])?.is_empty() {
            return Err(Refusal::new("no_address", "Sepia has no email address for you yet, so notices can't go there.", "Give your address in Settings, under Mail, first."));
        }
        self.rows(
            "INSERT INTO sepia.ping_choices (person, kind, place, often) VALUES ($1, $2, $3, $4)
             ON CONFLICT (person, kind) DO UPDATE SET place = EXCLUDED.place, often = EXCLUDED.often, set_at = now() RETURNING 1",
            &[&person, &kind, &place, &often],
        )?;
        self.notifications(call, args)
    }

    /// Sets the language the person calling reads Sepia's own screens in, from `language`. Only a person sets their own.
    pub(super) fn set_language(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if call.actor.kind != "person" || call.actor.via.is_some() {
            return Err(Refusal::new("people_only", "Only a person chooses the language Sepia's screens are in.", "Choose it in Settings, under Me."));
        }
        if optional_string(args, "person").is_some_and(|p| p != call.actor.id) {
            return Err(Refusal::new("only_your_own", "Only you choose the language your own screens are in.", "Ask them to choose theirs in Settings."));
        }
        let language = string_arg(args, "language")?;
        if !LANGUAGES.contains(&language) {
            return Err(Refusal::new("bad_language", format!("`language` is one of {}.", LANGUAGES.join(", ")), "Give en for English or de for German."));
        }
        let person = call.actor.id.clone();
        self.rows(
            "INSERT INTO sepia.languages (person, language) VALUES ($1, $2)
             ON CONFLICT (person) DO UPDATE SET language = EXCLUDED.language, set_at = now() RETURNING 1",
            &[&person, &language],
        )?;
        Ok(json!({ "language": language }))
    }
}

/// Where and how often a person wants one kind of notice, and whether they chose it. With no choice, it's their channel
/// at once if they're linked to one, and otherwise only in Sepia.
pub fn choice(client: &mut postgres::Client, person: &str, kind: &str, linked: bool) -> (String, String, bool) {
    let row = client.query_opt("SELECT place, often FROM sepia.ping_choices WHERE person = $1 AND kind = $2", &[&person, &kind]).ok().flatten();
    match row {
        Some(row) => (row.get(0), row.get(1), true),
        None if linked => ("channel".to_string(), "now".to_string(), false),
        None => ("sepia".to_string(), "now".to_string(), false),
    }
}

pub fn ask_definition() -> Value {
    json!({
        "name": "ask_person",
        "description": "Asks a person something about a piece of your own open work, when you need them to tell you or decide something before you can carry on. They're asked where they are, such as a direct message, or in Sepia's inbox. Their answer goes on the work as theirs, and you're given the work again with it, so finish after asking. The question may only name what they may read: cite numbers with `facts`, as in give_answer. One question at a time on a piece of work.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "work": { "type": "number", "description": "The piece of your work it's about, by its id." },
                "person": { "type": "string", "description": "Who to ask, by their id, such as whoever you work for." },
                "question": { "type": "string", "description": "What you need to know, in at most 1500 characters, with [[n]] where each number goes." }
            },
            "required": ["work", "person", "question"]
        }
    })
}


/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::listed("ask_person", Who::Agents, 30, ask_definition, |e, c, a| e.ask_person(c, a)),
    Tool::listed("questions", Who::People, 230, questions_definition, |e, c, a| e.questions(c, a)),
    Tool::listed("answer_question", Who::People, 240, answer_question_definition, |e, c, a| e.answer_question(c, a)),
    Tool::listed("notifications", Who::People, 250, notifications_definition, |e, c, a| e.notifications(c, a)),
    Tool::listed("set_notifications", Who::People, 260, set_notifications_definition, |e, c, a| e.set_notifications(c, a)),
    Tool::listed("set_language", Who::People, 270, set_language_definition, |e, c, a| e.set_language(c, a)),
];

fn questions_definition() -> Value {
    json!({
        "name": "questions",
        "description": "The questions agents have asked you about their work, newest first, each with the work and record it's about. `state` is open (the default), answered or all.",
        "inputSchema": { "type": "object", "properties": { "state": { "type": "string", "enum": ["open", "answered", "all"] }, "id": { "type": "number" } } }
    })
}

fn answer_question_definition() -> Value {
    json!({
        "name": "answer_question",
        "description": "Answers a question an agent asked you. Your answer goes on its piece of work as yours, and the agent carries on from it.",
        "inputSchema": { "type": "object", "properties": { "question": { "type": "number" }, "text": { "type": "string", "description": "Your answer, in at most 2000 characters." } }, "required": ["question", "text"] }
    })
}

fn notifications_definition() -> Value {
    json!({
        "name": "notifications",
        "description": "Where and how often a mention, a watch firing and a decision waiting past its due time reach you.",
        "inputSchema": { "type": "object", "properties": {} }
    })
}

fn set_notifications_definition() -> Value {
    json!({
        "name": "set_notifications",
        "description": "Sets where one kind of notice reaches you (`place`: channel, email or sepia) and how often (`often`: now or digest, once a day). `kind` is mention, watch or past_due. If you're linked to more than one chat, `chat` picks the one your notices and agents' questions go to, such as slack; it may be given alone.",
        "inputSchema": {
            "type": "object",
            "properties": { "kind": { "type": "string", "enum": ["mention", "watch", "past_due"] }, "place": { "type": "string", "enum": ["channel", "email", "sepia"] }, "often": { "type": "string", "enum": ["now", "digest"] }, "chat": { "type": "string", "enum": ["slack", "discord", "teams"] } }
        }
    })
}

fn set_language_definition() -> Value {
    json!({
        "name": "set_language",
        "description": "Sets the language Sepia's own screens are in for you: en for English or de for German. The model's own text, such as names and values, stays as the firm wrote it.",
        "inputSchema": { "type": "object", "properties": { "language": { "type": "string", "enum": ["en", "de"] } }, "required": ["language"] }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_found_only_as_a_whole_word() {
        assert!(names("Is Bolt Industries late?", "bolt industries"));
        assert!(names("Can you check PO-222?", "PO-222"));
        assert!(!names("Is the bolted joint fine?", "Bolt"));
        assert!(!names("Order A1 is late", "A1"), "two letters say too little");
    }
}
