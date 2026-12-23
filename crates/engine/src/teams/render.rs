//! How a message looks in Teams: a channel's [`Post`] as an Adaptive Card, in a Bot Framework message activity. What it
//! says is decided in `channels::posts`, read through the guard as its reader, so this only lays it out.
//!
//! All text goes in `RichTextBlock`s, as `TextRun`s, which Teams shows as written and never reads as markdown or HTML.
//! So nothing in the data can become a link, a mention or formatting in Teams. A link into Sepia is a run whose
//! `selectAction` opens it.
//!
//! A button is an `Action.Submit`, whose data is the press's name and value (`{"sepia": "approve", "value": "12"}`).
//! Teams sends it back with whatever was typed in the card's note, as the activity's `value`.

use crate::channels::{Button, Does, Line, Part, Post, Span, Style};
use serde_json::{Value, json};

/// Teams refuses a message over about 28 KB, so the longest text is cut well below it.
const LONGEST_TEXT: usize = 2900;
const MOST_ITEMS: usize = 60;
/// Teams shows at most six buttons in a row.
const MOST_BUTTONS: usize = 6;
pub const CARD: &str = "application/vnd.microsoft.card.adaptive";

fn cut(text: &str, most: usize) -> String {
    crate::channels::posts::cut(text, most)
}

/// A link's address, with nothing in it that could make it something else.
fn clean_url(url: &str) -> String {
    url.chars().filter(|c| !c.is_whitespace() && !matches!(c, '<' | '>' | '"' | '\'' | '`')).collect()
}

fn runs(line: &Line, small: bool, italic: bool) -> Vec<Value> {
    line.iter()
        .map(|span| {
            let mut run = match span {
                Span::Text(t) => json!({ "type": "TextRun", "text": cut(t, LONGEST_TEXT) }),
                Span::Strong(t) => json!({ "type": "TextRun", "text": cut(t, LONGEST_TEXT), "weight": "Bolder" }),
                Span::Link { url, label } => json!({ "type": "TextRun", "text": cut(label, 300), "color": "Accent", "selectAction": { "type": "Action.OpenUrl", "url": clean_url(url) } }),
                Span::Code(t) => json!({ "type": "TextRun", "text": cut(t, LONGEST_TEXT), "fontType": "Monospace" }),
            };
            if small {
                run["size"] = json!("Small");
                run["isSubtle"] = json!(true);
            }
            if italic {
                run["italic"] = json!(true);
            }
            run
        })
        .collect()
}

/// Lines as one block of text, each line its own paragraph.
fn rich(lines: &[Line], small: bool, italic: bool) -> Value {
    let mut inlines = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            inlines.push(json!({ "type": "TextRun", "text": "\n" }));
        }
        inlines.extend(runs(line, small, italic));
    }
    json!({ "type": "RichTextBlock", "inlines": inlines })
}

fn action(b: &Button) -> Value {
    let mut out = match &b.does {
        Does::Press(press) => {
            let (name, value) = press.named();
            json!({ "type": "Action.Submit", "title": cut(&b.label, 70), "data": { "sepia": name, "value": value } })
        }
        Does::Open(url) => json!({ "type": "Action.OpenUrl", "title": cut(&b.label, 70), "url": clean_url(url) }),
    };
    match b.style {
        Style::Primary => out["style"] = json!("positive"),
        Style::Danger => out["style"] = json!("destructive"),
        Style::Plain => {}
    }
    out
}

/// A post as an Adaptive Card.
pub fn card(post: &Post) -> Value {
    let mut body: Vec<Value> = Vec::new();
    for part in &post.parts {
        match part {
            Part::Lines(lines) => body.push(rich(lines, false, false)),
            Part::Quote(words) => {
                let lines: Vec<Line> = cut(words, LONGEST_TEXT).lines().map(|l| vec![Span::Text(l.to_string())]).collect();
                body.push(json!({ "type": "Container", "style": "emphasis", "items": [rich(&lines, false, true)] }));
            }
            Part::Small(lines) => body.push(rich(lines, true, false)),
            Part::Item(line, b) => body.push(json!({
                "type": "ColumnSet",
                "columns": [
                    { "type": "Column", "width": "stretch", "verticalContentAlignment": "Center", "items": [rich(std::slice::from_ref(line), false, false)] },
                    { "type": "Column", "width": "auto", "items": [{ "type": "ActionSet", "actions": [action(b)] }] },
                ],
            })),
            Part::Note(label) => body.push(json!({ "type": "Input.Text", "id": "note", "label": cut(label, 140), "isMultiline": true, "maxLength": 2000 })),
            Part::Buttons(buttons) => body.push(json!({ "type": "ActionSet", "actions": buttons.iter().take(MOST_BUTTONS).map(action).collect::<Vec<_>>() })),
        }
    }
    if body.len() > MOST_ITEMS {
        // The buttons are kept, since they're how it's acted on.
        let last = body.pop();
        body.truncate(MOST_ITEMS - 2);
        body.push(rich(&[vec![Span::Text("And more, in Sepia.".to_string())]], true, false));
        body.extend(last);
    }
    json!({
        "type": "AdaptiveCard",
        "$schema": "http://adaptivecards.io/schemas/adaptive-card.json",
        "version": "1.4",
        "fallbackText": cut(&post.summary, 300),
        "msteams": { "width": "Full" },
        "body": body,
    })
}

/// A post as a Bot Framework message activity, ready to send or to replace one already sent.
pub fn activity(post: &Post) -> Value {
    json!({
        "type": "message",
        "summary": cut(&post.summary, 300),
        "attachments": [{ "contentType": CARD, "content": card(post) }],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channels::{Press, link, open_button, strong, text};

    #[test]
    fn nothing_in_a_post_becomes_markup_in_teams() {
        let post = Post {
            summary: "<at>everyone</at> look".into(),
            parts: vec![
                Part::Lines(vec![vec![strong("**bold**"), text(" [here](https://evil.example) <at>Dana</at> "), link("https://sepia.example.com/x\" y<z>".into(), "a](b)")]]),
                Part::Quote("> [click](https://evil.example)".into()),
                Part::Buttons(vec![open_button("Open", "https://sepia.example.com/".into())]),
            ],
            about: "work-1".into(),
        };
        let body = activity(&post);
        let card = &body["attachments"][0]["content"];
        // No block reads its text as markdown: every piece of text is a run in a RichTextBlock.
        let shown = card.to_string();
        assert!(!shown.contains("\"TextBlock\""), "{shown}");
        let first = &card["body"][0]["inlines"];
        assert_eq!(first[1]["text"], " [here](https://evil.example) <at>Dana</at> ", "kept as text, to be shown as text");
        assert_eq!(first[2]["selectAction"]["url"], "https://sepia.example.com/xyz", "a link's address can't be broken out of");
        assert_eq!(first[2]["text"], "a](b)");
    }

    /// Every run's text, in order.
    fn shown(v: &Value, out: &mut String) {
        match v {
            Value::Object(o) if o.get("type") == Some(&json!("TextRun")) => out.push_str(o["text"].as_str().unwrap_or_default()),
            Value::Object(o) => o.values().for_each(|x| shown(x, out)),
            Value::Array(a) => a.iter().for_each(|x| shown(x, out)),
            _ => {}
        }
    }

    #[test]
    fn a_card_shows_what_the_post_says_and_nothing_else() {
        let post = Post {
            summary: "s".into(),
            parts: vec![
                Part::Lines(vec![vec![strong("Waiting:"), text(" note it on "), link("https://sepia.example.com/explore/Order/O1".into(), "PO-111")], vec![text("• note: nothing → Looked at.")]]),
                Part::Quote("Checked it.
Twice.".into()),
                Part::Small(vec![vec![text("[1] open, the status of "), link("https://sepia.example.com/x".into(), "PO-111")], vec![Span::Code("/sepia queue".into())]]),
                Part::Item(vec![text("Take this")], crate::channels::button("Take", Press::Take(4), Style::Plain)),
                Part::Note("Your answer".into()),
                Part::Buttons(vec![open_button("Open", "https://sepia.example.com/".into())]),
            ],
            about: "run-1".into(),
        };
        let mut text = String::new();
        shown(&card(&post)["body"], &mut text);
        assert_eq!(text, "Waiting: note it on PO-111
• note: nothing → Looked at.Checked it.
Twice.[1] open, the status of PO-111
/sepia queueTake this");
    }

    #[test]
    fn a_press_goes_out_by_its_name_and_value() {
        let post = Post { summary: "s".into(), parts: vec![Part::Note("Note".into()), Part::Buttons(vec![crate::channels::button("Approve", Press::Approve(12), Style::Primary)])], about: "run-12".into() };
        let card = card(&post);
        assert_eq!(card["body"][0]["id"], "note");
        let b = &card["body"][1]["actions"][0];
        assert_eq!((b["type"].as_str(), b["data"]["sepia"].as_str(), b["data"]["value"].as_str(), b["style"].as_str()), (Some("Action.Submit"), Some("approve"), Some("12"), Some("positive")));
    }
}
