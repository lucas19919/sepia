//! Channels: where people already talk, as one shape. A carrier (Slack, Teams, Discord) only says how a message looks
//! there and how it gets there. What's in it, whom it's read as and what a button does are here.
//!
//! - **Ceilings.** What's posted leaves Sepia for another firm's servers, so a workspace has a ceiling: a level and
//!   compartments. A message to a person is read as them, capped at it ([`Ceiling::cap`]). A shared channel is an
//!   account of its own, never above the workspace's ceiling, that only reads ([`Ceiling::reader`]).
//! - **A [`Post`]** has every value read already through the guard as its reader. A carrier escapes what it shows, so a
//!   value never becomes a link or a mention.
//! - **A [`Press`]** runs as the linked person, capped at the ceiling, through `Engine::call`, like anything done in
//!   the app.
//! - **Sending** goes through a table that sends once, and checks the clearance a message was read at again.
//! - **An answer** to an agent's question is matched by the message it answers, never by who sent it ([`answer`]).

pub mod common;
pub mod posts;
pub mod shared;

use crate::actors::Actor;
use crate::engine::Engine;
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

/// Whom a message is for.
pub enum Reader<'r> {
    /// A person, by direct message, read as them capped at the workspace's ceiling.
    Person(&'r Actor),
    /// A shared channel, read as the channel itself.
    Channel(&'r Actor),
}

impl Reader<'_> {
    pub fn actor(&self) -> &Actor {
        match self {
            Reader::Person(a) | Reader::Channel(a) => a,
        }
    }

    pub fn is_channel(&self) -> bool {
        matches!(self, Reader::Channel(_))
    }
}

// What's posted

/// A piece of a line.
#[derive(Debug, Clone, PartialEq)]
pub enum Span {
    /// Text, shown as text and never as markup, whoever wrote it.
    Text(String),
    /// Text in bold.
    Strong(String),
    /// A link into Sepia, with its label shown as text.
    Link { url: String, label: String },
    /// A command or a code, as typed.
    Code(String),
}

pub type Line = Vec<Span>;

/// How a button looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Style {
    Plain,
    Primary,
    Danger,
}

/// What a button does.
#[derive(Debug, Clone, PartialEq)]
pub enum Does {
    Press(Press),
    /// Opens Sepia at this address.
    Open(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Button {
    pub label: String,
    pub does: Does,
    pub style: Style,
}

/// One part of a message, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    /// Lines of text.
    Lines(Vec<Line>),
    /// Words someone wrote, such as a reason or a question, shown as a quote and only ever as text.
    Quote(String),
    /// Small print.
    Small(Vec<Line>),
    /// One line with a button beside it, such as a choice in the queue.
    Item(Line, Button),
    /// A place to type a note, which goes with the next button pressed.
    Note(String),
    Buttons(Vec<Button>),
}

/// A message, as every carrier posts it.
#[derive(Debug, Clone, PartialEq)]
pub struct Post {
    /// The message in one line of plain text, for a notification.
    pub summary: String,
    pub parts: Vec<Part>,
    /// What it's about, such as `run-12` or `work-4`, so a carrier can name its pieces.
    pub about: String,
}

impl Post {
    /// A message of one line of text.
    pub fn text(about: &str, text: &str) -> Self {
        Self { summary: text.to_string(), parts: vec![Part::Lines(vec![vec![Span::Text(text.to_string())]])], about: about.to_string() }
    }

    /// Small print at the end, such as what came of a press.
    pub fn with_small(mut self, line: Line) -> Self {
        self.parts.push(Part::Small(vec![line]));
        self
    }
}

pub fn text(s: impl Into<String>) -> Span {
    Span::Text(s.into())
}

pub fn strong(s: impl Into<String>) -> Span {
    Span::Strong(s.into())
}

pub fn link(url: String, label: impl Into<String>) -> Span {
    Span::Link { url, label: label.into() }
}

pub fn button(label: &str, press: Press, style: Style) -> Button {
    Button { label: label.to_string(), does: Does::Press(press), style }
}

pub fn open_button(label: &str, url: String) -> Button {
    Button { label: label.to_string(), does: Does::Open(url), style: Style::Plain }
}

/// A button's press, as every carrier sends it back: a name and a value.
#[derive(Debug, Clone, PartialEq)]
pub enum Press {
    /// Take a piece of work.
    Take(i64),
    /// Mark a piece of work waiting.
    Waiting(i64),
    Approve(i64),
    Decline(i64),
    /// Show a decision's view.
    Decision(i64),
    /// Show a piece of work.
    Work(i64),
    /// Show a batch of alike decisions.
    Batch(String),
    /// Decide a batch, as far as the message showed it: the number of the newest run in it then goes with its key.
    ApproveBatch(String, i64),
    DeclineBatch(String, i64),
    /// Show the queue.
    Queue,
    /// Send what's typed in the note as the answer to an agent's question.
    Answer(i64),
}

impl Press {
    /// Its name and value, as a button carries them.
    pub fn named(&self) -> (&'static str, String) {
        match self {
            Press::Take(id) => ("take", id.to_string()),
            Press::Waiting(id) => ("waiting", id.to_string()),
            Press::Approve(id) => ("approve", id.to_string()),
            Press::Decline(id) => ("decline", id.to_string()),
            Press::Decision(id) => ("open_decision", id.to_string()),
            Press::Work(id) => ("open_work", id.to_string()),
            Press::Batch(key) => ("open_batch", key.clone()),
            Press::ApproveBatch(key, newest) => ("approve_batch", format!("{newest}:{key}")),
            Press::DeclineBatch(key, newest) => ("decline_batch", format!("{newest}:{key}")),
            Press::Queue => ("open_queue", String::new()),
            Press::Answer(id) => ("answer", id.to_string()),
        }
    }

    /// A press from its name and value. Anything else is nothing.
    pub fn from_named(name: &str, value: &str) -> Option<Press> {
        let id = || value.parse::<i64>().ok();
        let key_of = |key: &str| Some(key.to_string()).filter(|k| k.starts_with("batch:") && k.len() <= 300);
        // A button posted before it said which runs it covers has only the key. It covers none, so whoever presses it
        // is shown the batch as it is now.
        let covered = || match value.split_once(':').and_then(|(newest, key)| Some((key_of(key)?, newest.parse::<i64>().ok()?))) {
            Some(both) => Some(both),
            None => Some((key_of(value)?, 0)),
        };
        Some(match name {
            "take" => Press::Take(id()?),
            "waiting" => Press::Waiting(id()?),
            "approve" => Press::Approve(id()?),
            "decline" => Press::Decline(id()?),
            "open_decision" => Press::Decision(id()?),
            "open_work" => Press::Work(id()?),
            "open_batch" => Press::Batch(key_of(value)?),
            "approve_batch" => covered().map(|(key, newest)| Press::ApproveBatch(key, newest))?,
            "decline_batch" => covered().map(|(key, newest)| Press::DeclineBatch(key, newest))?,
            "open_queue" => Press::Queue,
            "answer" => Press::Answer(id()?),
            _ => return None,
        })
    }

    /// Whether it changes something, rather than only showing something.
    pub fn changes(&self) -> bool {
        matches!(self, Press::Take(_) | Press::Waiting(_) | Press::Approve(_) | Press::Decline(_) | Press::ApproveBatch(..) | Press::DeclineBatch(..) | Press::Answer(_))
    }

    /// Whether it decides something, which a firm may keep to the app.
    pub fn decides(&self) -> bool {
        matches!(self, Press::Approve(_) | Press::Decline(_) | Press::ApproveBatch(..) | Press::DeclineBatch(..))
    }
}

/// What a message shows, so it can be shown again as it now stands.
#[derive(Debug, Clone, PartialEq)]
pub enum Shown {
    Work(i64),
    Decision(i64),
    Batch(String),
    Question(i64),
}

impl Press {
    /// What a press changes, shown again after it.
    pub fn shown(&self) -> Option<Shown> {
        match self {
            Press::Take(id) | Press::Waiting(id) | Press::Work(id) => Some(Shown::Work(*id)),
            Press::Approve(id) | Press::Decline(id) | Press::Decision(id) => Some(Shown::Decision(*id)),
            Press::Batch(key) | Press::ApproveBatch(key, _) | Press::DeclineBatch(key, _) => Some(Shown::Batch(key.clone())),
            Press::Answer(id) => Some(Shown::Question(*id)),
            Press::Queue => None,
        }
    }
}

/// How a carrier is set up, as far as what's posted goes.
pub struct Setup<'s> {
    /// The carrier's name, which the audit log's `through` says.
    pub through: &'s str,
    /// Sepia's own address, for links.
    pub app_url: &'s str,
    /// Whether deciding from the channel counts as the person's eyes.
    pub decide_here: bool,
}

/// What a tool's answer means to whoever pressed the button.
fn said_of(answer: &Value, done: &str) -> String {
    match answer["message"].as_str().filter(|_| answer.get("error").is_some()) {
        Some(why) => format!("That didn't happen. {why}"),
        None => done.to_string(),
    }
}

/// A press that changes something, run as the linked person, capped at the workspace's ceiling, through the same
/// tools, guard and audit as the app. Returns what happened, in Sepia's own words.
pub fn press(engine: &mut Engine<'_>, setup: &Setup<'_>, person: &Actor, press: &Press, note: Option<String>) -> String {
    let through = setup.through;
    if press.decides() && !setup.decide_here {
        return format!("Deciding from {} is turned off, so nothing was decided. Decide in Sepia.", carrier_name(through));
    }
    match press {
        Press::Take(id) => take(engine, through, person, *id),
        Press::Answer(id) => answer(engine, setup, person, *id, note.as_deref().unwrap_or_default()),
        Press::Waiting(id) => said_of(&engine.call_through(person, through, "update_work", &json!({ "id": id, "state": "waiting" })), "You marked it waiting."),
        Press::Approve(id) | Press::Decline(id) => {
            let decision = if matches!(press, Press::Approve(_)) { "approve" } else { "decline" };
            let mut args = json!({ "id": id, "decision": decision });
            if let Some(note) = note {
                args["note"] = json!(note);
            }
            let done = if decision == "approve" { "You approved it." } else { "You declined it." };
            said_of(&engine.call_through(person, through, "decide", &args), done)
        }
        Press::ApproveBatch(key, newest) | Press::DeclineBatch(key, newest) => {
            let decision = if matches!(press, Press::ApproveBatch(..)) { "approve" } else { "decline" };
            // The batch as it stands now, for whoever pressed, less what came in after the message, which they were
            // never shown.
            let batch = engine.call_through(person, through, "batches", &json!({ "key": key }));
            if batch.get("error").is_some() {
                return said_of(&batch, "");
            }
            let waiting = batch["batches"][0]["members"].as_array().into_iter().flatten().filter_map(|m| m["run"].as_i64());
            let (ids, later): (Vec<i64>, Vec<i64>) = waiting.partition(|run| run <= newest);
            if ids.is_empty() {
                return "Nothing was decided, because everything waiting here now came in after this message. Look at it again, then decide.".to_string();
            }
            let mut args = json!({ "ids": ids, "decision": decision, "batch": key });
            if let Some(note) = note {
                args["note"] = json!(note);
            }
            let answer = engine.call_through(person, through, "decide_batch", &args);
            if answer.get("error").is_some() {
                return said_of(&answer, "");
            }
            let (decided, refused) = (answer["decided"].as_u64().unwrap_or(0), answer["refused"].as_u64().unwrap_or(0));
            let verb = if decision == "approve" { "approved" } else { "declined" };
            let mut said = format!("You {verb} {decided}, each on its own.");
            if refused > 0 {
                said.push_str(&format!(" {refused} didn't go ahead; open them in Sepia to see why."));
            }
            if !later.is_empty() {
                said.push_str(&format!(" {} more came in after this message, so you haven't decided {}.", later.len(), if later.len() == 1 { "that one" } else { "those" }));
            }
            said
        }
        _ => String::new(),
    }
}

/// An answer to an agent's question, run as the person asked, capped at the workspace's ceiling, through the same tool
/// and audit as answering in the app. The carrier has already found which question it answers, by the key of the
/// message it pressed or replied to. Returns what happened, in Sepia's own words.
pub fn answer(engine: &mut Engine<'_>, setup: &Setup<'_>, person: &Actor, question: i64, text: &str) -> String {
    if text.trim().is_empty() {
        return "Type your answer first, then send it.".to_string();
    }
    said_of(
        &engine.call_through(person, setup.through, "answer_question", &json!({ "question": question, "text": text })),
        "Your answer is on the work, as yours. The agent carries on from it.",
    )
}

/// The key a question is posted under, which an answer to it finds it by.
pub fn question_key(question: i64) -> String {
    format!("question-{question}")
}

/// The question a message's key says it asked, if it asked one.
pub fn question_of(key: &str) -> Option<i64> {
    key.strip_prefix("question-")?.parse().ok()
}

// Carriers

/// One place a channel carries Sepia's posts, such as Slack, as pings see it. Discord and Teams add only this.
pub trait Carrier {
    /// How it's set up, as far as what's posted goes.
    fn shape(&self) -> Setup<'_>;
    /// The workspace's ceiling, which a person is capped at here.
    fn ceiling(&self) -> &Ceiling;
    /// Where a person gets direct messages here, if they're linked: their user, as this carrier names them.
    fn address(&self, engine: &mut Engine<'_>, person: &str) -> Option<String>;
    /// Queues a post once, by its key, to a person read as `reader`. Returns whether it was new.
    fn queue(&self, engine: &mut Engine<'_>, key: &str, reader: &Actor, to: &str, kind: &str, post: &Post) -> bool;
    /// Whether something is already queued under this key.
    fn queued(&self, engine: &mut Engine<'_>, key: &str) -> bool;
    /// The hour, in UTC, after which a day's digest goes out.
    fn digest_hour(&self) -> i64;
    /// Posts what's waiting. Returns how many went out.
    fn deliver(&self, engine: &mut Engine<'_>) -> usize;
}

/// The carriers set up here, each able to post.
pub fn carriers(engine: &mut Engine<'_>) -> Vec<Box<dyn Carrier>> {
    let mut out: Vec<Box<dyn Carrier>> = Vec::new();
    if let Some(slack) = crate::slack::config(engine).filter(|c| c.can_post()) {
        out.push(Box::new(slack));
    }
    if let Some(discord) = crate::discord::config(engine).filter(|c| c.can_post()) {
        out.push(Box::new(discord));
    }
    if let Some(teams) = crate::teams::config(engine).filter(|c| c.can_post()) {
        out.push(Box::new(teams));
    }
    out
}

/// Every chat a person has linked themselves to, by its carrier's name, such as `slack`, the one they linked last first.
pub fn linked(client: &mut postgres::Client, person: &str) -> Vec<String> {
    client
        .query(
            "SELECT carrier FROM (
                 SELECT 'slack' AS carrier, linked_at FROM sepia.slack_links WHERE person = $1 AND linked_by = person
                 UNION ALL SELECT 'discord', linked_at FROM sepia.discord_links WHERE person = $1 AND linked_by = person
                 UNION ALL SELECT 'teams', linked_at FROM sepia.teams_links WHERE person = $1 AND linked_by = person
             ) l ORDER BY linked_at DESC, carrier",
            &[&person],
        )
        .map(|rows| rows.iter().map(|r| r.get(0)).collect())
        .unwrap_or_default()
}

/// The chat a person goes by, if they're linked to any: the one they chose, while they're still linked to it, and
/// otherwise the one they linked last.
pub fn linked_to(client: &mut postgres::Client, person: &str) -> Option<String> {
    let linked = linked(client, person);
    let chosen: Option<String> = client.query_opt("SELECT carrier FROM sepia.chat_choices WHERE person = $1", &[&person]).ok().flatten().map(|r| r.get(0));
    chosen.filter(|c| linked.contains(c)).or_else(|| linked.into_iter().next())
}

/// The carrier a person's notices and questions go by, with their address on it: the chat they go by, if it's set up
/// here, and otherwise the first set up here that they're linked to.
pub fn carrier_for<'c>(engine: &mut Engine<'_>, carriers: &'c [Box<dyn Carrier>], person: &str) -> Option<(&'c dyn Carrier, String)> {
    if let Some(wanted) = linked_to(&mut engine.client, person)
        && let Some(carrier) = carriers.iter().find(|c| c.shape().through == wanted)
        && let Some(to) = carrier.address(engine, person)
    {
        return Some((carrier.as_ref(), to));
    }
    carriers.iter().find_map(|c| c.address(engine, person).map(|to| (c.as_ref(), to)))
}

/// A post as plain text, for email: its lines in order, each link with its address, a quote marked as one, and buttons
/// that open Sepia as their addresses. Buttons that press something, and places to type, are left out.
pub fn plain_text(post: &Post) -> String {
    let line = |l: &Line| -> String {
        l.iter()
            .map(|s| match s {
                Span::Text(t) | Span::Strong(t) | Span::Code(t) => t.clone(),
                Span::Link { url, label } => format!("{label} ({url})"),
            })
            .collect()
    };
    let mut out = Vec::new();
    for part in &post.parts {
        match part {
            Part::Lines(lines) | Part::Small(lines) => out.extend(lines.iter().map(line)),
            Part::Quote(text) => out.extend(text.lines().map(|l| format!("> {l}"))),
            Part::Item(l, _) => out.push(format!("- {}", line(l))),
            Part::Note(_) => {}
            Part::Buttons(buttons) => {
                for b in buttons {
                    if let Does::Open(url) = &b.does {
                        out.push(format!("{}: {url}", b.label));
                    }
                }
            }
        }
    }
    out.join("\n")
}

fn carrier_name(through: &str) -> &str {
    match through {
        "slack" => "Slack",
        "discord" => "Discord",
        "teams" => "Teams",
        other => other,
    }
}

/// Taking work: it becomes the person's if it was their team's or nobody's, and then it's in progress.
fn take(engine: &mut Engine<'_>, through: &str, person: &Actor, id: i64) -> String {
    let item = engine.call_through(person, through, "work", &json!({ "id": id }));
    if item.get("error").is_some() {
        return said_of(&item, "");
    }
    if item["owner_kind"] != "person" || item["owner"] != json!(person.id) {
        let handed = engine.call_through(person, through, "hand_over", &json!({ "id": id, "owner_kind": "person", "owner": person.id, "note": format!("Taken in {}.", carrier_name(through)) }));
        if handed.get("error").is_some() {
            return said_of(&handed, "");
        }
    }
    said_of(&engine.call_through(person, through, "update_work", &json!({ "id": id, "state": "in_progress" })), "You took it. It's yours, in progress.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_reads_back_as_itself_and_nothing_else_does() {
        for press in [Press::Take(4), Press::Waiting(4), Press::Approve(12), Press::Decline(12), Press::Decision(12), Press::Work(4), Press::Batch("batch:Order.note_it".into()), Press::ApproveBatch("batch:Order.note_it".into(), 12), Press::DeclineBatch("batch:Order.note_it".into(), 12), Press::Queue, Press::Answer(7)] {
            let (name, value) = press.named();
            assert_eq!(Press::from_named(name, &value), Some(press));
        }
        assert_eq!(Press::from_named("approve", "twelve"), None);
        assert_eq!(Press::from_named("approve_batch", "Order.note_it"), None, "a batch is named by its key");
        assert_eq!(Press::from_named("approve_batch", "12:Order.note_it"), None, "a batch is named by its key");
        // One posted before a button said which runs it covers.
        assert_eq!(Press::from_named("approve_batch", "batch:Order.note_it"), Some(Press::ApproveBatch("batch:Order.note_it".into(), 0)));
        assert_eq!(Press::from_named("delete_everything", "1"), None);
    }

    #[test]
    fn a_question_is_found_by_its_key_and_nothing_else() {
        assert_eq!(question_of(&question_key(42)), Some(42));
        assert_eq!(question_of("approval-42-dana"), None);
        assert_eq!(question_of("question-42-x"), None);
    }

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

// Linking, and what a carrier may reach

/// Whether this is fit to be Sepia's own address, put in links in messages: https, or this machine exactly.
pub(crate) fn sepia_address(url: &str) -> bool {
    sepia_gateway::hosts::parse(url).is_some_and(|a| a.https || sepia_gateway::hosts::is_local(&a.host))
}

/// A line on the audit log for something done in a channel's name: linking from it, or a press or a code from
/// someone it can't name. `actor` is the person, if it's someone's, and their clearance goes with it.
pub(crate) fn audit_line(engine: &mut Engine<'_>, carrier: &str, actor: Option<&Actor>, what: &str, args: &Value, outcome: &str) -> bool {
    let (id, level, compartments) = match actor {
        Some(a) => (a.id.clone(), a.clearance.level as i32, a.clearance.compartments.iter().cloned().collect::<Vec<String>>()),
        None => ("unknown".to_string(), -1, Vec::new()),
    };
    let (version, tool) = (engine.compiled.version.clone(), format!("{carrier}.{what}"));
    let entry = crate::audit::Entry { actor_id: &id, level, compartments: &compartments, model_version: &version, tool: &tool, args, outcome, through: Some(carrier), ..Default::default() };
    engine.audit(&entry).is_ok()
}

/// Asks to link a person to an account on a carrier, for someone who may manage. Nothing is linked: it waits until the
/// person confirms it, by making a code in Sepia and sending it from that account, as linking yourself works. So no
/// one can link someone else to an account they hold, and act as them. A new ask replaces the person's last one.
pub(crate) fn ask_to_link(engine: &mut Engine<'_>, carrier: &str, person: &str, account: &str, team: &str, by: &str) -> Result<Value, String> {
    engine
        .client
        .execute(
            "INSERT INTO sepia.channel_link_requests (carrier, person, account, team, asked_by) VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (carrier, person) DO UPDATE SET account = $3, team = $4, asked_by = $5, asked_at = now()",
            &[&carrier, &person, &account, &team, &by],
        )
        .map_err(|e| e.to_string())?;
    Ok(json!({
        "asked": person, "account": account, "linked": false,
        "message": format!("Asked. {person} confirms it by making a code in Sepia, under Settings, and sending it from that account. Until then it isn't linked."),
    }))
}

/// The ask waiting for a person to confirm, if there is one: the account and who asked.
pub(crate) fn asked_of(engine: &mut Engine<'_>, carrier: &str, person: &str) -> Option<Value> {
    let row = engine
        .client
        .query_opt("SELECT account, asked_by, asked_at::text FROM sepia.channel_link_requests WHERE carrier = $1 AND person = $2", &[&carrier, &person])
        .ok()
        .flatten()?;
    Some(json!({ "account": row.get::<_, String>(0), "asked_by": row.get::<_, String>(1), "asked_at": row.get::<_, String>(2) }))
}

/// Every ask still waiting on a carrier, for settings.
pub(crate) fn asks(engine: &mut Engine<'_>, carrier: &str) -> Vec<Value> {
    engine
        .client
        .query("SELECT person, account, asked_by, asked_at::text FROM sepia.channel_link_requests WHERE carrier = $1 ORDER BY person", &[&carrier])
        .unwrap_or_default()
        .iter()
        .map(|r| json!({ "person": r.get::<_, String>(0), "account": r.get::<_, String>(1), "asked_by": r.get::<_, String>(2), "asked_at": r.get::<_, String>(3) }))
        .collect()
}

/// A person linked themselves with a code, which settles any ask for them. It goes on the record as them, with the
/// account and whoever had asked. Returns who had asked, if anyone did.
pub(crate) fn linked_with_code(engine: &mut Engine<'_>, carrier: &str, person: &str, account: &str) -> Option<String> {
    let asked = engine
        .client
        .query_opt("DELETE FROM sepia.channel_link_requests WHERE carrier = $1 AND person = $2 RETURNING account, asked_by", &[&carrier, &person])
        .ok()
        .flatten()
        .map(|r| (r.get::<_, String>(0), r.get::<_, String>(1)));
    let actor = crate::actors::current(&mut engine.client, &engine.compiled.ontology, person).ok();
    let args = json!({ "account": account, "asked_by": asked.as_ref().map(|a| &a.1), "confirms_ask": asked.as_ref().is_some_and(|a| a.0 == account) });
    audit_line(engine, carrier, actor.as_ref(), "linked_with_code", &args, "ok");
    asked.map(|a| a.1)
}

/// Drops any ask for a person, when they're unlinked.
pub(crate) fn drop_ask(engine: &mut Engine<'_>, carrier: &str, person: &str) {
    let _ = engine.client.execute("DELETE FROM sepia.channel_link_requests WHERE carrier = $1 AND person = $2", &[&carrier, &person]);
}

/// A settings change as the audit log keeps it. Where a variable's name goes, anything that isn't one Sepia may read
/// as a key may be the secret itself, pasted by mistake, so it isn't kept.
pub(crate) fn on_the_record(body: &Value, section: &str, fields: &[&str]) -> Value {
    let mut kept = body.clone();
    for k in fields {
        if let Some(given) = kept[section].get(*k).and_then(Value::as_str)
            && !sepia_gateway::keys::may_read(given.trim())
        {
            kept[section][*k] = json!("(not a key's variable, so not kept)");
        }
    }
    kept
}
