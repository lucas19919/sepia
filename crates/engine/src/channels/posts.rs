//! What a message says, whichever carrier posts it. Everything in one is read through the guard as its reader, by the
//! same tools the app uses: a person capped at the workspace's ceiling, or a shared channel as itself. So it holds
//! nothing they couldn't read in Sepia at that clearance. A value they can't read says so, and is never shown. Text
//! from the data is only ever text: each carrier escapes it as it renders.

use super::*;
use crate::engine::Engine;
use serde_json::{Value, json};

/// How many choices of one kind the queue lists, and how many in all, so a message stays readable.
const QUEUE_PER_KIND: usize = 5;
const QUEUE_MOST: usize = 15;

/// How many of a decision's changes, numbers and parts read are listed. The rest are in Sepia.
const MOST_LISTED: usize = 8;

/// The kinds of choice, as the queue heads them.
const HEADINGS: [(&str, &str); 9] = [
    ("approve", "To approve"),
    ("handle", "To handle"),
    ("settle", "Outcomes to settle"),
    ("differs", "Documents that say something else"),
    ("new_values", "New values from documents"),
    ("duplicate", "Possible duplicates"),
    ("match", "Possible matches"),
    ("model_change", "Changes to the model to review"),
    ("grant", "Access to grant"),
];

pub enum Notice {
    Assigned,
    Due,
    Late,
    /// A watch the reader made fired, and this is the work it opened for them.
    Watch,
    /// A decision waiting past its due time, as a ping.
    PastDue,
    /// Shown again after a button, or opened from the queue, with no heading of its own.
    Again,
}

pub fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_string();
    }
    format!("{}…", text.chars().take(most).collect::<String>())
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

/// The address of a record's page, from `Type/id`.
fn record_parts(object: &str) -> Vec<&str> {
    match object.split_once('/') {
        Some((ty, id)) => vec!["explore", ty, id],
        None => vec!["decisions"],
    }
}

fn record_link(app_url: &str, object: &str, label: &str) -> Span {
    link(url(app_url, &record_parts(object)), if label.is_empty() { object } else { label })
}

fn day(at: &Value) -> String {
    at.as_str().map(|a| a.chars().take(10).collect()).unwrap_or_default()
}

fn words(name: &str) -> String {
    name.replace('_', " ")
}

/// A piece of work, as its reader may see it, with what can be done about it. `None` if they can't see it.
pub fn work(engine: &mut Engine<'_>, setup: &Setup<'_>, reader: &Reader<'_>, id: i64, notice: Notice) -> Option<Post> {
    let actor = reader.actor();
    let item = engine.call_through(actor, setup.through, "work", &json!({ "id": id }));
    if item.get("error").is_some() {
        return None;
    }
    let object = item["object"].as_str().unwrap_or_default().to_string();
    let record = plain(&item["record"]);
    // A rule's work is named by what the rule means. Anyone else's by its title, as written, if they may read it.
    let what = match item["meaning"].as_str() {
        Some(meaning) => meaning.to_string(),
        None => plain(&item["title"]),
    };
    let heading = match notice {
        Notice::Assigned if item["owner_kind"] == "team" && reader.is_channel() => format!("New work for the team {}", plain(&item["owner"])),
        Notice::Assigned if item["owner_kind"] == "team" => format!("New work for your team {}", plain(&item["owner"])),
        Notice::Assigned => "New work for you".to_string(),
        Notice::Due => format!("Due {}", day(&item["due_at"])),
        Notice::Late => format!("Late, since {}", day(&item["due_at"])),
        Notice::Watch => "Your watch fired".to_string(),
        Notice::PastDue => format!("Waiting past its due time, since {}", day(&item["due_at"])),
        Notice::Again => String::new(),
    };
    let mut lines = Vec::new();
    if !heading.is_empty() {
        lines.push(vec![strong(heading.clone())]);
    }
    lines.push(vec![text(format!("{what} on ")), record_link(setup.app_url, &object, &record)]);
    let mut facts = vec![format!("State: {}", words(&plain(&item["state"])))];
    if let Some(owner) = item["owner"].as_str() {
        facts.push(format!("Owner: {} {owner}", plain(&item["owner_kind"])));
    }
    if !item["due_at"].is_null() {
        facts.push(format!("Due: {}", day(&item["due_at"])));
    }
    if let Some(severity) = item["severity"].as_str() {
        facts.push(format!("Severity: {severity}"));
    }
    let mut buttons = Vec::new();
    if ["open", "in_progress", "waiting"].contains(&item["state"].as_str().unwrap_or_default()) {
        let mine_in_progress = item["owner_kind"] == "person" && item["owner"] == json!(actor.id) && item["state"] == "in_progress";
        if !mine_in_progress {
            buttons.push(button("Take it", Press::Take(id), Style::Primary));
        }
        if item["state"] != "waiting" {
            buttons.push(button("Mark waiting", Press::Waiting(id), Style::Plain));
        }
    }
    buttons.push(open_button("Open in Sepia", url(setup.app_url, &record_parts(&object))));
    let display = if record.is_empty() { object.clone() } else { record };
    let summary = if heading.is_empty() { format!("{what} on {display}") } else { format!("{heading}: {what} on {display}") };
    Some(Post { summary, parts: vec![Part::Lines(lines), Part::Small(vec![vec![text(facts.join("  ·  "))]]), Part::Buttons(buttons)], about: format!("work-{id}") })
}

/// A value an effect writes, said as far as it can be before it happens.
fn after_words(after: &Value, system: Option<&str>) -> String {
    if after.get("when_done").is_some() {
        return "the time it's done".to_string();
    }
    if after.get("from_answer").is_some() {
        return match system {
            Some(system) => format!("what {system} answers"),
            None => "what comes back".to_string(),
        };
    }
    if after.get("worked_out").is_some() {
        return "worked out when it's done".to_string();
    }
    match plain(after) {
        s if s.is_empty() => "nothing".to_string(),
        s => cut(&s, 200),
    }
}

/// A decision, as its decision view reads for its reader: what changes, before and after, its cited why, and what it
/// bears on. With `only_to_decide`, `None` unless the reader is a person who may decide it now, or a channel that may
/// read it. `None` if the reader can't see it.
pub fn decision(engine: &mut Engine<'_>, setup: &Setup<'_>, reader: &Reader<'_>, id: i64, only_to_decide: bool) -> Option<Post> {
    let view = engine.call_through(reader.actor(), setup.through, "decision", &json!({ "id": id }));
    if view.get("error").is_some() {
        return None;
    }
    let run = &view["decision"];
    let waiting = run["state"] == "waiting";
    let you_can = view["impact"]["approvals"]["you_can_decide"] == true;
    let deciding = waiting && (you_can || reader.is_channel());
    if only_to_decide && !deciding {
        return None;
    }
    let app = setup.app_url;
    let action = words(&plain(&view["action"]["name"]));
    let object = view["record"]["object"].as_str().unwrap_or_default().to_string();
    let heading = match (deciding, reader.is_channel()) {
        (true, true) => "Waiting for a decision",
        (true, false) => "Waiting for your decision",
        _ => "A decision",
    };
    let mut first = vec![strong(format!("{heading}:")), text(format!(" {action}"))];
    if !object.is_empty() {
        first.push(text(" on "));
        first.push(record_link(app, &object, &plain(&view["record"]["title"])));
    } else if let Some(ty) = view["record"]["type"].as_str() {
        first.push(text(format!(", making a new {ty}")));
    }
    let mut by = vec![text(format!("Proposed by {} ({})", plain(&run["proposed_by"]), run["proposed_by_kind"].as_str().unwrap_or("someone")))];
    if let Some(agent) = view["agent"]["object"].as_str() {
        by = vec![text("Proposed by the agent "), record_link(app, agent, &plain(&view["agent"]["title"]))];
    }
    let mut head = vec![first];
    if let Some(meaning) = view["action"]["meaning"].as_str() {
        head.push(vec![text(meaning.to_string())]);
    }
    head.push(by);
    let mut parts = vec![Part::Lines(head)];

    // What changes, before and after.
    let proposed = &view["proposed"];
    let system = proposed["sends"][0]["system"].as_str();
    let mut changes: Vec<Line> = Vec::new();
    for change in proposed["changes"].as_array().into_iter().flatten() {
        if let Some(each) = change["each_of"].as_str() {
            let props: Vec<String> = change["properties"].as_array().into_iter().flatten().filter_map(Value::as_str).map(words).collect();
            changes.push(vec![text(format!("• for each of {}: sets {}", words(each), props.join(", ")))]);
            continue;
        }
        let property = words(change["property"].as_str().unwrap_or_default());
        let before = match plain(&change["before"]) {
            s if s.is_empty() => "nothing".to_string(),
            s => cut(&s, 200),
        };
        let when = if change["when"] == "once_done" { ", once it's done" } else { "" };
        changes.push(vec![text(format!("• {property}: {before} → {}{when}", after_words(&change["after"], system)))]);
    }
    for l in proposed["links"].as_array().into_iter().flatten() {
        let verb = if l["kind"] == "unlink" { "unlinks" } else { "links" };
        changes.push(vec![text(format!("• {verb} {} to {}", words(l["link"].as_str().unwrap_or_default()), after_words(&l["to"], system)))]);
    }
    for made in proposed["makes"].as_array().into_iter().flatten() {
        changes.push(vec![text(format!("• makes a new {}", plain(made)))]);
    }
    for send in proposed["sends"].as_array().into_iter().flatten() {
        let with: Vec<String> = send["with"].as_array().into_iter().flatten().take(MOST_LISTED).map(|w| format!("{}: {}", words(w["name"].as_str().unwrap_or_default()), cut(&plain(&w["value"]), 120))).collect();
        let with = if with.is_empty() { String::new() } else { format!(", with {}", with.join("; ")) };
        changes.push(vec![text(format!("• sends {} to {}{with}", words(send["operation"].as_str().unwrap_or_default()), plain(&send["system"])))]);
    }
    if !changes.is_empty() {
        changes.truncate(MOST_LISTED * 2);
        changes.insert(0, vec![strong("What changes")]);
        parts.push(Part::Lines(changes));
    }

    // Why, with each number it cites and where it was read.
    let why = &view["why"];
    parts.push(Part::Lines(vec![vec![strong("Why")]]));
    let reason = plain(&why["reason"]);
    if !reason.is_empty() {
        parts.push(Part::Quote(cut(&reason, 600)));
    }
    let mut cited: Vec<Line> = Vec::new();
    for fact in why["facts"].as_array().into_iter().flatten().take(MOST_LISTED) {
        let n = plain(&fact["id"]);
        if fact["withheld"] == true {
            cited.push(vec![text(format!("[{n}] (withheld)"))]);
            continue;
        }
        let shown = if fact["shown"].is_null() { plain(&fact["value"]) } else { plain(&fact["shown"]) };
        let mut line = vec![text(format!("[{n}] {}", cut(&shown, 120)))];
        let field = fact["field"].as_str().map(words);
        match (fact["about"]["object"].as_str(), field) {
            (Some(about), Some(field)) => {
                line.push(text(format!(", the {field} of ")));
                line.push(record_link(app, about, &plain(&fact["about"]["title"])));
            }
            (Some(about), None) => {
                line.push(text(", from "));
                line.push(record_link(app, about, &plain(&fact["about"]["title"])));
            }
            (None, _) => line.push(text(format!(", from `{}`", plain(&fact["tool"])))),
        }
        if fact["untrusted"] == true {
            line.push(text(" (written by someone outside the firm)"));
        }
        cited.push(line);
    }
    for read in why["read"].as_array().into_iter().flatten().take(MOST_LISTED) {
        let parts_read: Vec<String> = read["parts"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|p| !p.is_empty()).map(words).collect();
        let mut line = vec![text("Read "), record_link(app, read["object"].as_str().unwrap_or_default(), &plain(&read["title"]))];
        if !parts_read.is_empty() {
            line.push(text(format!(" ({})", parts_read.join(", "))));
        }
        if let Some(at) = read["read_at"].as_str() {
            line.push(text(format!(" at {}", at.chars().take(16).collect::<String>())));
        }
        cited.push(line);
    }
    if why["evidence"]["given"] == true {
        cited.push(vec![text("The reason is the proposer's own word. Sepia didn't read it for them.")]);
    } else if why["evidence"]["withheld"] == true {
        cited.push(vec![text("What it read is withheld from you.")]);
    } else if cited.is_empty() && why["facts"].is_null() {
        cited.push(vec![text("It cites no numbers.")]);
    }
    let signals: Vec<String> = why["signals"].as_array().into_iter().flatten().take(MOST_LISTED).map(|s| format!("{} {}", plain(&s["severity"]), words(&plain(if s["rule"].is_null() { &s["message"] } else { &s["rule"] })))).collect();
    if !signals.is_empty() {
        cited.push(vec![text(format!("Signals open on it: {}", signals.join(", ")))]);
    }
    if !cited.is_empty() {
        parts.push(Part::Small(cited));
    }

    // What it bears on, and who decides.
    let impact = &view["impact"];
    let mut facts = Vec::new();
    if !impact["amount"].is_null() {
        facts.push(format!("Amount: {}", plain(&impact["amount"])));
    }
    match impact["undo"].as_str() {
        Some("irreversible") => facts.push("It can't be undone".to_string()),
        Some(undo) => facts.push(format!("Undone by {}", words(undo))),
        None => {}
    }
    let approvals = &impact["approvals"];
    let approved = approvals["approved_by"].as_array().map(Vec::len).unwrap_or(0);
    facts.push(format!("Approvals: {approved} of {}", approvals["needed"].as_i64().unwrap_or(0)));
    if let Some(still) = approvals["still_needed"].as_i64() {
        facts.push(format!("still needed: {still}"));
    }
    facts.push(format!("State: {}", words(&plain(&run["state"]))));
    let mut small = vec![vec![text(facts.join("  ·  "))]];
    if !reader.is_channel()
        && waiting
        && let Some(why_not) = approvals["why_not"].as_str()
    {
        small.push(vec![text(why_not.to_string())]);
    }
    let similar = &view["before"]["similar"];
    if similar["looked_at"].as_i64().unwrap_or(0) > 0 {
        let outcomes: Vec<String> = similar["outcomes"].as_object().into_iter().flatten().filter(|(k, _)| ["approved", "declined", "withdrawn", "not_needed"].contains(&k.as_str())).map(|(k, n)| format!("{n} {}", words(k))).collect();
        small.push(vec![text(format!("Earlier, the same action: {}", outcomes.join(", ")))]);
    }
    let also = impact["also_open"].as_array().map(Vec::len).unwrap_or(0);
    if also > 0 {
        small.push(vec![text(format!("{also} more open on the same record"))]);
    }
    parts.push(Part::Small(small));

    let open = url(app, &["explore", "Decision", &id.to_string()]);
    if deciding && setup.decide_here {
        parts.push(Part::Note("Note (optional)".to_string()));
        parts.push(Part::Buttons(vec![button("Approve", Press::Approve(id), Style::Primary), button("Decline", Press::Decline(id), Style::Danger), open_button("Open in Sepia", open)]));
    } else if deciding {
        parts.push(Part::Small(vec![vec![text("Deciding here is turned off for this firm, so decide in Sepia.")]]));
        parts.push(Part::Buttons(vec![open_button("Decide in Sepia", open)]));
    } else {
        parts.push(Part::Buttons(vec![open_button("Open in Sepia", open)]));
    }
    Some(Post { summary: format!("{heading}: {action}"), parts, about: format!("run-{id}") })
}

/// One choice of the queue as a line, with what opens it.
fn choice_item(app: &str, choice: &Value) -> Part {
    let record = plain(&choice["record"]);
    let object = choice["object"].as_str().unwrap_or_default();
    let what = match choice["kind"].as_str() {
        Some("approve") | Some("settle") => choice["meaning"].as_str().map(str::to_string).unwrap_or_else(|| words(&plain(&choice["action"]))),
        _ => plain(&choice["title"]),
    };
    let mut line = vec![text(cut(&what, 160))];
    if !object.is_empty() {
        line.push(text(", on "));
        line.push(record_link(app, object, &cut(&record, 120)));
    }
    let mut notes = Vec::new();
    if choice["late"] == true {
        notes.push("late".to_string());
    } else if let Some(due) = choice["due_at"].as_str() {
        notes.push(format!("due {}", due.chars().take(10).collect::<String>()));
    }
    if let Some(severity) = choice["stake"]["severity"].as_str() {
        notes.push(format!("{severity} signal"));
    }
    if !choice["stake"]["amount"].is_null() {
        notes.push(plain(&choice["stake"]["amount"]));
    }
    if !notes.is_empty() {
        line.push(text(format!(" ({})", notes.join(", "))));
    }
    let opens = if let Some(run) = choice["opens"]["run"].as_i64() {
        button("Open", Press::Decision(run), Style::Plain)
    } else if let Some(item) = choice["opens"]["work"].as_i64() {
        button("Open", Press::Work(item), Style::Plain)
    } else {
        open_button("Open in Sepia", url(app, &["decisions"]))
    };
    Part::Item(line, opens)
}

/// A person's one queue: alike decisions as batches first, then each kind's most pressing, all as the reader may see
/// them. `None` if the queue can't be read.
pub fn queue(engine: &mut Engine<'_>, setup: &Setup<'_>, reader: &Actor) -> Option<Post> {
    let app = setup.app_url;
    let counts = engine.call_through(reader, setup.through, "decisions", &json!({ "limit": 0 }));
    if counts.get("error").is_some() {
        return None;
    }
    let total = counts["total"].as_u64().unwrap_or(0);
    if total == 0 {
        let post = Post::text("queue", "Nothing waits on your choice in Sepia. You're clear.");
        return Some(post);
    }
    let heading = if total == 1 { "One decision waits on you".to_string() } else { format!("{total} decisions wait on you") };
    let mut parts = vec![Part::Lines(vec![vec![strong(heading.clone()), text(", the most pressing first.")]])];
    let mut listed = 0;
    let batches = engine.call_through(reader, setup.through, "batches", &json!({}));
    let mut batched = std::collections::BTreeSet::new();
    for batch in batches["batches"].as_array().into_iter().flatten().take(3) {
        let key = batch["key"].as_str().unwrap_or_default().to_string();
        let what = batch["meaning"].as_str().map(str::to_string).unwrap_or_else(|| words(&plain(&batch["action"])));
        let totals: Vec<String> = batch["totals"].as_array().into_iter().flatten().map(plain).collect();
        let totals = if totals.is_empty() { String::new() } else { format!(", {} in all", totals.join(" and ")) };
        for m in batch["members"].as_array().into_iter().flatten() {
            if let Some(run) = m["run"].as_i64() {
                batched.insert(run);
            }
        }
        parts.push(Part::Item(vec![strong(format!("{} alike: ", plain(&batch["count"]))), text(format!("{what}{totals}"))], button("Open batch", Press::Batch(key), Style::Plain)));
        listed += 1;
    }
    for (kind, title) in HEADINGS {
        let count = counts["kinds"][kind].as_u64().unwrap_or(0);
        if count == 0 || listed >= QUEUE_MOST {
            continue;
        }
        let some = engine.call_through(reader, setup.through, "decisions", &json!({ "kind": kind, "limit": QUEUE_PER_KIND + batched.len() }));
        if some.get("error").is_some() {
            return None;
        }
        let choices: Vec<&Value> = some["choices"].as_array().into_iter().flatten().filter(|c| !c["opens"]["run"].as_i64().is_some_and(|r| batched.contains(&r))).collect();
        if choices.is_empty() {
            continue;
        }
        parts.push(Part::Lines(vec![vec![strong(format!("{title} ({count})"))]]));
        for choice in choices.iter().take(QUEUE_PER_KIND.min(QUEUE_MOST - listed)) {
            parts.push(choice_item(app, choice));
            listed += 1;
        }
    }
    parts.push(Part::Buttons(vec![open_button("Open Decisions", url(app, &["decisions"]))]));
    Some(Post { summary: heading, parts, about: "queue".to_string() })
}

/// A batch of alike decisions waiting on the reader: what they are, what's at stake in all, who proposed them, and the
/// few to check in full first. `None` if there's no such batch for them now.
pub fn batch(engine: &mut Engine<'_>, setup: &Setup<'_>, reader: &Actor, key: &str) -> Option<Post> {
    let app = setup.app_url;
    let read = engine.call_through(reader, setup.through, "batches", &json!({ "key": key }));
    let batch = read["batches"].as_array()?.first()?.clone();
    let what = batch["meaning"].as_str().map(str::to_string).unwrap_or_else(|| words(&plain(&batch["action"])));
    let count = batch["count"].as_u64().unwrap_or(0);
    let mut lines = vec![vec![strong(format!("{count} alike decisions:")), text(format!(" {what}"))]];
    let totals: Vec<String> = batch["totals"].as_array().into_iter().flatten().map(plain).collect();
    if !totals.is_empty() {
        lines.push(vec![text(format!("At stake in all: {}", totals.join(" and ")))]);
    }
    let from: Vec<String> = batch["from"].as_array().into_iter().flatten().map(|f| format!("{} ({}) {}", plain(&f["name"]), plain(&f["kind"]), plain(&f["count"]))).collect();
    lines.push(vec![text(format!("Proposed by {}", from.join(", ")))]);
    let mut parts = vec![Part::Lines(lines)];
    let mut small = Vec::new();
    match batch["undo"].as_str() {
        Some("irreversible") => small.push("They can't be undone".to_string()),
        Some(undo) => small.push(format!("Each is undone by {}", words(undo))),
        None => {}
    }
    if let Some(system) = batch["sends_to"].as_str() {
        small.push(format!("Each sends to {system}"));
    }
    if batch["need_more_eyes"].as_u64().unwrap_or(0) > 0 {
        small.push(format!("{} need someone else's approval too", plain(&batch["need_more_eyes"])));
    }
    if !small.is_empty() {
        parts.push(Part::Small(vec![vec![text(small.join("  ·  "))]]));
    }
    parts.push(Part::Lines(vec![vec![strong("Check these first")]]));
    let newest = batch["members"].as_array().into_iter().flatten().filter_map(|m| m["run"].as_i64()).max().unwrap_or(0);
    let samples: Vec<i64> = batch["samples"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
    for member in batch["members"].as_array().into_iter().flatten() {
        let Some(run) = member["run"].as_i64() else { continue };
        if !samples.contains(&run) {
            continue;
        }
        let object = member["object"].as_str().unwrap_or_default();
        let mut line = vec![record_link(app, object, &cut(&plain(&member["record"]), 120))];
        if !member["stake"]["amount"].is_null() {
            line.push(text(format!(" ({})", plain(&member["stake"]["amount"]))));
        }
        parts.push(Part::Item(line, button("Open", Press::Decision(run), Style::Plain)));
    }
    let open = url(app, &["decisions"]);
    if setup.decide_here {
        parts.push(Part::Small(vec![vec![text("Each is decided on its own, as if you'd decided it alone. One that can't go ahead doesn't hold up the rest.")]]));
        parts.push(Part::Note("Note for all of them (optional)".to_string()));
        parts.push(Part::Buttons(vec![
            button(&format!("Approve all {count}"), Press::ApproveBatch(key.to_string(), newest), Style::Primary),
            button("Decline all", Press::DeclineBatch(key.to_string(), newest), Style::Danger),
            open_button("Open in Sepia", open),
        ]));
    } else {
        parts.push(Part::Buttons(vec![open_button("Decide in Sepia", open)]));
    }
    Some(Post { summary: format!("{count} alike decisions: {what}"), parts, about: format!("batch-{}", key.trim_start_matches("batch:")) })
}

/// What a message showed, as it now stands for its reader, with what came of a press when there's something to say.
pub fn again(engine: &mut Engine<'_>, setup: &Setup<'_>, reader: &Reader<'_>, shown: &Shown, outcome: Option<&str>) -> Option<Post> {
    let post = match shown {
        Shown::Work(id) => work(engine, setup, reader, *id, Notice::Again)?,
        Shown::Decision(id) => decision(engine, setup, reader, *id, false)?,
        Shown::Batch(key) => match reader {
            Reader::Person(person) => batch(engine, setup, person, key).unwrap_or_else(|| Post::text("batch", "Nothing in this batch waits on you any more.")),
            Reader::Channel(_) => return None,
        },
        Shown::Question(id) => match reader {
            Reader::Person(person) => question(engine, setup, person, *id)?,
            Reader::Channel(_) => return None,
        },
    };
    Some(match outcome {
        Some(outcome) if !outcome.is_empty() => post.with_small(vec![text(outcome)]),
        _ => post,
    })
}

/// A person's work that's near due or late, in one message. `None` if there's none.
pub fn digest(engine: &mut Engine<'_>, setup: &Setup<'_>, reader: &Actor, person: &str, near_due_hours: i64) -> Option<Post> {
    let ids: Vec<i64> = engine
        .client
        .query(
            "SELECT id FROM sepia.work_items
             WHERE kind = 'item' AND state IN ('open', 'in_progress', 'waiting') AND due_at IS NOT NULL AND due_at < now() + make_interval(hours => $2::int)
               AND ((owner_kind = 'person' AND owner = $1) OR (owner_kind = 'team' AND owner IN (SELECT team_id FROM sepia.team_members WHERE person = $1)))",
            &[&person, &(near_due_hours as i32)],
        )
        .ok()?
        .iter()
        .map(|r| r.get(0))
        .collect();
    if ids.is_empty() {
        return None;
    }
    let listed = engine.call_through(reader, setup.through, "work", &json!({ "owner": "me", "state": "open", "limit": 200 }));
    let mut lines = Vec::new();
    for item in listed["work"].as_array().into_iter().flatten() {
        if !item["id"].as_i64().is_some_and(|id| ids.contains(&id)) {
            continue;
        }
        let object = item["object"].as_str().unwrap_or_default();
        let record = plain(&item["record"]);
        let what = item["meaning"].as_str().map(str::to_string).unwrap_or_else(|| plain(&item["title"]));
        let when = if item["overdue"] == true { format!("late, since {}", day(&item["due_at"])) } else { format!("due {}", day(&item["due_at"])) };
        lines.push(vec![text(format!("• {what} on ")), record_link(setup.app_url, object, &record), text(format!(": {when}"))]);
    }
    if lines.is_empty() {
        return None;
    }
    let n = lines.len();
    lines.truncate(40);
    let parts = vec![Part::Lines(vec![vec![strong("Your work that's due or late"), text(format!(" ({n})"))]]), Part::Lines(lines), Part::Buttons(vec![open_button("Open Decisions", url(setup.app_url, &["decisions"]))])];
    Some(Post { summary: format!("Your work that's due or late: {n}"), parts, about: "digest".to_string() })
}

/// The copilot's answer, with each number's sources as links into Sepia.
pub fn answer(app: &str, question: &str, answer: &Value, ceiling_note: Option<&str>) -> Post {
    if answer.get("error").is_some() || answer["state"] != "answered" {
        let why = plain(answer.get("message").unwrap_or(&answer["problem"]));
        return Post { summary: format!("Sepia couldn't answer: {why}"), parts: vec![Part::Quote(cut(question, 500)), Part::Lines(vec![vec![text(format!("Sepia couldn't answer this. {why}"))]])], about: "answer".to_string() };
    }
    let said = plain(&answer["text"]);
    let mut parts = vec![Part::Quote(cut(question, 500)), Part::Lines(vec![vec![text(said.clone())]])];
    let mut sources = vec![vec![text("Sources:")]];
    for fact in answer["facts"].as_array().into_iter().flatten().take(20) {
        let shown = if fact["shown"].is_null() { plain(&fact["value"]) } else { plain(&fact["shown"]) };
        let mut line = vec![text(format!("[{}] {shown} from ", plain(&fact["id"])))];
        let objects: Vec<&str> = fact["source"]["objects"].as_array().into_iter().flatten().filter_map(Value::as_str).take(5).collect();
        if objects.is_empty() {
            line.push(Span::Code(plain(&fact["source"]["tool"])));
        }
        for (i, o) in objects.iter().enumerate() {
            if i > 0 {
                line.push(text(", "));
            }
            line.push(record_link(app, o, o));
        }
        sources.push(line);
    }
    if sources.len() > 1 {
        parts.push(Part::Small(sources));
    }
    let mut notes = Vec::new();
    if answer["some_values_were_withheld"] == true {
        notes.push(vec![text("Some values were withheld from you, so this may leave things out.")]);
    }
    if let Some(level) = answer["capped_at"].as_str() {
        notes.push(vec![text(format!("The copilot's model only receives what's at most {level}, so it may know less than you."))]);
    }
    if let Some(note) = ceiling_note {
        notes.push(vec![text(note.to_string())]);
    }
    if let Some(session) = answer["session"].as_i64() {
        notes.push(vec![link(url(app, &["copilot", &session.to_string()]), "Open this conversation in Sepia")]);
    }
    if !notes.is_empty() {
        parts.push(Part::Small(notes));
    }
    Post { summary: cut(&said, 2900), parts, about: "answer".to_string() }
}

/// An agent's question to its reader, about a piece of its work, with a place for the answer and a button to send it.
/// Read through the guard as the reader: `None` if they may not be shown it now, at this carrier's ceiling. Once
/// answered, it shows the answer instead.
pub fn question(engine: &mut Engine<'_>, setup: &Setup<'_>, reader: &Actor, id: i64) -> Option<Post> {
    let read = engine.call_through(reader, setup.through, "questions", &json!({ "id": id, "state": "all" }));
    let q = read["questions"].as_array()?.first()?.clone();
    // Words written above what this place may carry stay in Sepia, where the person reads them as themselves.
    if q["text"]["withheld"] == true {
        return None;
    }
    let object = q["object"].as_str().unwrap_or_default().to_string();
    let agent = plain(&q["agent"]);
    let about = plain(&q["about"]);
    let mut lines = vec![vec![strong(format!("A question from the agent {agent}"))]];
    let mut on = vec![text(if about.is_empty() { "About its work on ".to_string() } else { format!("About {about}, on ") })];
    on.push(record_link(setup.app_url, &object, &plain(&q["record"])));
    lines.push(on);
    let mut parts = vec![Part::Lines(lines), Part::Quote(cut(&plain(&q["text"]), 1500))];
    let mut small = Vec::new();
    if q["saw_values"] == true {
        small.push(vec![text("Its numbers and names are as Sepia read them, and only what you may read.")]);
    }
    let open = open_button("Open in Sepia", url(setup.app_url, &record_parts(&object)));
    if q["state"] == "asked" {
        small.push(vec![text("Your answer goes on the agent's work as yours, and the agent reads it and carries on, so write only what it may read. You can also reply to this message.")]);
        parts.push(Part::Small(small));
        parts.push(Part::Note("Your answer".to_string()));
        parts.push(Part::Buttons(vec![button("Send answer", Press::Answer(id), Style::Primary), open]));
    } else {
        if !small.is_empty() {
            parts.push(Part::Small(small));
        }
        let answer = plain(&q["answer"]);
        parts.push(Part::Lines(vec![vec![strong("Your answer")]]));
        parts.push(Part::Quote(cut(&answer, 2000)));
        parts.push(Part::Buttons(vec![open]));
    }
    Some(Post { summary: format!("A question from the agent {agent}: {}", cut(&plain(&q["text"]), 200)), parts, about: format!("question-{id}") })
}

/// A comment that mentions its reader, as they may read it now. `None` if they can't.
pub fn mention(engine: &mut Engine<'_>, setup: &Setup<'_>, reader: &Actor, comment: i64) -> Option<Post> {
    let read = engine.call_through(reader, setup.through, "mentions", &json!({ "limit": 50 }));
    let m = read["mentions"].as_array()?.iter().find(|m| m["comment"].as_i64() == Some(comment))?.clone();
    let object = m["object"].as_str().unwrap_or_default().to_string();
    let by = plain(&m["by"]);
    let record = plain(&m["title"]);
    let parts = vec![
        Part::Lines(vec![vec![strong(format!("{by} mentioned you")), text(" on "), record_link(setup.app_url, &object, &record)]]),
        Part::Quote(cut(&plain(&m["text"]), 1000)),
        Part::Buttons(vec![open_button("Open in Sepia", url(setup.app_url, &record_parts(&object)))]),
    ];
    let display = if record.is_empty() { object.clone() } else { record };
    Some(Post { summary: format!("{by} mentioned you on {display}"), parts, about: format!("comment-{comment}") })
}

/// The day's notices in one message: a line for each, as its reader may read it now.
pub fn notices(setup: &Setup<'_>, each: &[Post]) -> Post {
    let n = each.len();
    let lines: Vec<Line> = each.iter().take(40).map(|p| vec![text(format!("• {}", p.summary))]).collect();
    let parts = vec![
        Part::Lines(vec![vec![strong("Your notices from Sepia"), text(format!(" ({n})"))]]),
        Part::Lines(lines),
        Part::Small(vec![vec![text("You get these once a day because you chose a digest in Sepia's Settings, under Notifications.")]]),
        Part::Buttons(vec![open_button("Open Sepia", format!("{}/", setup.app_url))]),
    ];
    Post { summary: format!("Your notices from Sepia: {n}"), parts, about: "notices".to_string() }
}
