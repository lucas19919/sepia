//! How a message looks in Discord: a channel's [`Post`] as embeds and buttons. What it says is decided in
//! `channels::posts`, read through the guard as its reader, so this only lays it out. All text is escaped, and every
//! message says it mentions nobody, so nothing in the data can become a link, a mention or a heading in Discord.
//!
//! Discord has no place to type inside a message. So a post with a place for a note gives each of its buttons that
//! changes something a custom id starting `n/`, and pressing one opens a box for the note first (`discord::modal`).

use crate::channels::{Button, Does, Line, Part, Post, Span, Style};
use serde_json::{Value, json};

/// Discord's limit on an embed's description is 4096 characters.
const LONGEST_DESCRIPTION: usize = 4000;
/// Discord's limits on a message: 10 embeds, 6000 characters across them, and 5 rows of 5 buttons.
const MOST_EMBEDS: usize = 10;
const MOST_TEXT: usize = 5600;
const MOST_ROWS: usize = 5;
const PER_ROW: usize = 5;
/// Discord's limit on a button's custom id.
const LONGEST_ID: usize = 100;
/// The prefix of a button that asks for a note before it's pressed.
pub const ASKS_NOTE: &str = "n/";

/// Text as Discord shows it, never as markup. Every character Discord's markdown reads is escaped, `:` too so an
/// address isn't made a link, and what would start a heading, a list or small print at the start of a line.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let start = out.len();
        for c in line.chars() {
            if matches!(c, '\\' | '*' | '_' | '~' | '`' | '|' | '>' | '<' | '[' | ']' | '(' | ')' | '@' | ':' | '#') {
                out.push('\\');
            }
            out.push(c);
        }
        // A line starting `-`, `+` or `1.` would be a list, so its first mark is escaped too.
        let rest = &out[start..];
        let lead = rest.len() - rest.trim_start().len();
        let first = rest[lead..].chars().next();
        if matches!(first, Some('-' | '+')) {
            out.insert(start + lead, '\\');
        } else if let Some(dot) = rest[lead..].find(|c: char| !c.is_ascii_digit()).filter(|&d| d > 0 && rest[lead + d..].starts_with('.')) {
            out.insert(start + lead + dot, '\\');
        }
    }
    out
}

fn cut(text: &str, most: usize) -> String {
    crate::channels::posts::cut(text, most)
}

/// A line in Discord's markup.
fn line(spans: &Line) -> String {
    spans
        .iter()
        .map(|span| match span {
            Span::Text(t) => escape(t),
            Span::Strong(t) => format!("**{}**", escape(t.trim())),
            // An address can't hold what would end it early, so that's dropped.
            Span::Link { url, label } => format!("[{}]({})", escape(label), url.replace(['(', ')', '<', '>', ' ', '[', ']'], "")),
            // Nothing is read as markup inside a code span, so only its own mark is changed.
            Span::Code(t) => format!("`{}`", t.replace('`', "'").replace('\n', " ")),
        })
        .collect()
}

fn small(text: &str) -> String {
    text.split('\n').map(|l| format!("-# {l}")).collect::<Vec<_>>().join("\n")
}

/// A button, or nothing if its press can't fit in Discord's custom id.
fn button(b: &Button, label: &str, asks_note: bool) -> Option<Value> {
    let label = cut(label, 78);
    match &b.does {
        Does::Press(press) => {
            let (name, value) = press.named();
            let id = if asks_note && press.changes() { format!("{ASKS_NOTE}{name}:{value}") } else { format!("{name}:{value}") };
            if id.len() > LONGEST_ID {
                return None;
            }
            let style = match b.style {
                Style::Primary => 1,
                Style::Plain => 2,
                Style::Danger => 4,
            };
            Some(json!({ "type": 2, "style": style, "label": label, "custom_id": id }))
        }
        Does::Open(url) if url.len() <= 512 => Some(json!({ "type": 2, "style": 5, "label": label, "url": url })),
        Does::Open(_) => None,
    }
}

fn rows(buttons: Vec<Value>) -> Vec<Value> {
    buttons.chunks(PER_ROW).map(|row| json!({ "type": 1, "components": row })).collect()
}

/// Text too long for one embed, as several, split where a line ends if it can be, and ended early with a line saying
/// so if it's too long for a message.
fn embeds(text: &str) -> Vec<Value> {
    let mut chunks: Vec<String> = Vec::new();
    let mut chunk = String::new();
    let mut total = 0;
    let mut cut_short = false;
    for l in text.split('\n') {
        let l = cut(l, LONGEST_DESCRIPTION - 10);
        if total + l.len() + 1 > MOST_TEXT {
            cut_short = true;
            break;
        }
        if !chunk.is_empty() && chunk.len() + l.len() + 1 > LONGEST_DESCRIPTION {
            if chunks.len() + 1 >= MOST_EMBEDS {
                cut_short = true;
                break;
            }
            chunks.push(std::mem::take(&mut chunk));
        }
        if !chunk.is_empty() {
            chunk.push('\n');
        }
        total += l.len() + 1;
        chunk.push_str(&l);
    }
    if cut_short {
        chunk.push_str("\n-# And more, in Sepia.");
    }
    if !chunk.is_empty() {
        chunks.push(chunk);
    }
    chunks.into_iter().map(|d| json!({ "description": d })).collect()
}

/// A post as a Discord message body, for a new message or an edit of one.
pub fn encode(post: &Post) -> Value {
    let asks_note = post.parts.iter().any(|p| matches!(p, Part::Note(_)));
    let mut text: Vec<String> = Vec::new();
    let mut items = Vec::new();
    let mut actions: Vec<Vec<Value>> = Vec::new();
    for part in &post.parts {
        match part {
            Part::Lines(lines) => text.extend(lines.iter().map(line)),
            Part::Quote(words) => text.push(words.split('\n').map(|l| format!("> {}", escape(l))).collect::<Vec<_>>().join("\n")),
            Part::Small(lines) => text.push(small(&lines.iter().map(line).collect::<Vec<_>>().join("\n"))),
            Part::Item(l, b) => {
                let n = items.len() + 1;
                text.push(format!("**{n}\\.** {}", line(l)));
                items.extend(button(b, &format!("{n}. {}", b.label), asks_note));
            }
            // The place for a note is a box that opens from the buttons (see above).
            Part::Note(_) => {}
            Part::Buttons(buttons) => actions.push(buttons.iter().filter_map(|b| button(b, &b.label, asks_note)).take(PER_ROW * MOST_ROWS).collect()),
        }
    }
    // The buttons that act come first, since they're how it's acted on; the items' buttons get the rows left.
    let mut components: Vec<Value> = actions.into_iter().filter(|a| !a.is_empty()).flat_map(rows).collect();
    components.truncate(MOST_ROWS);
    let room = MOST_ROWS - components.len();
    let mut item_rows = rows(items);
    item_rows.truncate(room);
    item_rows.extend(components);
    let mut embeds = embeds(&text.join("\n"));
    if embeds.is_empty() {
        embeds = vec![json!({ "description": escape(&cut(&post.summary, 2000)) })];
    }
    json!({ "embeds": embeds, "components": item_rows, "allowed_mentions": { "parse": [] } })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channels::{Press, link, open_button, strong, text};

    #[test]
    fn nothing_in_a_post_becomes_markup_in_discord() {
        let post = Post {
            summary: "@everyone look".into(),
            parts: vec![
                Part::Lines(vec![vec![strong("<@123>"), text(" @everyone & **bold** see https://evil.example "), link("https://sepia.example.com/x)(y".into(), "a](b")]]),
                Part::Lines(vec![vec![text("# heading")], vec![text("- list")], vec![text("12. numbered")]]),
                Part::Quote("[here](https://evil.example)".into()),
                Part::Buttons(vec![open_button("Open", "https://sepia.example.com/".into())]),
            ],
            about: "work-1".into(),
        };
        let body = encode(&post);
        let d = body["embeds"][0]["description"].as_str().unwrap();
        assert!(d.contains("**\\<\\@123\\>**") && d.contains("\\@everyone") && d.contains("\\*\\*bold\\*\\*") && d.contains("https\\://evil"), "{d}");
        assert!(d.contains("[a\\]\\(b](https://sepia.example.com/xy)") && d.contains("> \\[here\\]\\(https\\://evil.example\\)"), "{d}");
        assert!(d.contains("\n\\# heading\n\\- list\n12\\. numbered"), "{d}");
        assert_eq!(body["allowed_mentions"], json!({ "parse": [] }));
    }

    #[test]
    fn a_press_goes_out_by_its_name_and_value_and_asks_for_the_note_when_there_is_one() {
        let buttons = Part::Buttons(vec![crate::channels::button("Approve", Press::Approve(12), Style::Primary), open_button("Open in Sepia", "https://sepia.example.com/".into())]);
        let plain = encode(&Post { summary: "s".into(), parts: vec![buttons.clone()], about: "run-12".into() });
        let b = &plain["components"][0]["components"][0];
        assert_eq!((b["custom_id"].as_str(), b["style"].as_i64()), (Some("approve:12"), Some(1)));
        assert_eq!(plain["components"][0]["components"][1]["style"], 5);
        let noted = encode(&Post { summary: "s".into(), parts: vec![Part::Note("Note".into()), buttons], about: "run-12".into() });
        assert_eq!(noted["components"][0]["components"][0]["custom_id"], "n/approve:12");
        // A button that only shows something never asks.
        let item = Part::Item(vec![text("PO-111")], crate::channels::button("Open", Press::Decision(12), Style::Plain));
        let queue = encode(&Post { summary: "s".into(), parts: vec![Part::Note("Note".into()), item], about: "queue".into() });
        assert_eq!(queue["components"][0]["components"][0]["custom_id"], "open_decision:12");
        assert_eq!(queue["components"][0]["components"][0]["label"], "1. Open");
    }
}
