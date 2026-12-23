//! How a message looks in Slack: a channel's [`Post`] as Block Kit. What it says is decided in `channels::posts`,
//! read through the guard as its reader, so this only lays it out. All text is escaped, so nothing in the data can
//! become a link or a mention in Slack.

use crate::channels::{Button, Does, Line, Part, Post, Span, Style};
use serde_json::{Value, json};

/// Slack's limit on one section's text is 3000 characters.
const LONGEST_SECTION: usize = 2900;
/// Slack's limit on a message's blocks is 50.
const MOST_BLOCKS: usize = 50;

pub fn escape(text: &str) -> String {
    let marked = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    unlink(&marked)
}

/// A zero-width space, which Slack shows as nothing but which stops it reading the text around it as a link.
const BREAK: char = '\u{200B}';

/// Slack makes a link of a bare address, such as `https://x.example/a`, `x.example` or `a@x.example`, so a record's
/// value could become a link to anywhere. Slack has no escape for that, so a zero-width space goes after the `:` of
/// `://` and after a dot that's followed by a letter, which is where a host's name breaks. A number such as `3.14` is
/// left as it is.
fn unlink(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 8);
    for (i, &c) in chars.iter().enumerate() {
        out.push(c);
        let next = chars.get(i + 1).copied();
        let after_word = i > 0 && chars[i - 1].is_alphanumeric();
        let scheme = c == ':' && next == Some('/') && chars.get(i + 2) == Some(&'/');
        let host = c == '.' && after_word && next.is_some_and(char::is_alphabetic);
        if scheme || host {
            out.push(BREAK);
        }
    }
    out
}

fn cut(text: &str, most: usize) -> String {
    crate::channels::posts::cut(text, most)
}

/// A line in Slack's markup.
fn line(spans: &Line) -> String {
    spans
        .iter()
        .map(|span| match span {
            Span::Text(t) => escape(t),
            Span::Strong(t) => format!("*{}*", escape(t.trim())),
            // A label can't hold `|` or `>`, which would end it early, so they're escaped or dropped.
            Span::Link { url, label } => format!("<{}|{}>", url.replace(['|', '<', '>', ' '], ""), escape(label).replace('|', "¦")),
            Span::Code(t) => format!("`{}`", escape(t).replace('`', "'")),
        })
        .collect()
}

fn section(text: &str) -> Value {
    json!({ "type": "section", "text": { "type": "mrkdwn", "text": cut(text, LONGEST_SECTION) } })
}

/// Text too long for one section, as several, split where a line ends if it can be.
fn sections(text: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let mut chunk = String::new();
    for l in text.split('\n') {
        if !chunk.is_empty() && chunk.len() + l.len() + 1 > LONGEST_SECTION {
            out.push(section(&chunk));
            chunk.clear();
        }
        if !chunk.is_empty() {
            chunk.push('\n');
        }
        chunk.push_str(l);
    }
    if !chunk.is_empty() {
        out.push(section(&chunk));
    }
    out
}

fn context(text: &str) -> Value {
    json!({ "type": "context", "elements": [{ "type": "mrkdwn", "text": cut(text, LONGEST_SECTION) }] })
}

fn button(b: &Button) -> Value {
    let mut out = json!({ "type": "button", "text": { "type": "plain_text", "text": cut(&b.label, 70) } });
    match &b.does {
        Does::Press(press) => {
            let (name, value) = press.named();
            out["action_id"] = json!(name);
            out["value"] = json!(value);
        }
        Does::Open(url) => {
            out["action_id"] = json!("open");
            out["url"] = json!(url);
        }
    }
    match b.style {
        Style::Primary => out["style"] = json!("primary"),
        Style::Danger => out["style"] = json!("danger"),
        Style::Plain => {}
    }
    out
}

/// A post as Slack's blocks, to `channel`.
pub fn encode(channel: &str, post: &Post) -> Value {
    let mut blocks = Vec::new();
    let mut items = 0;
    for part in &post.parts {
        match part {
            Part::Lines(lines) => blocks.extend(sections(&lines.iter().map(line).collect::<Vec<_>>().join("\n"))),
            Part::Quote(words) => blocks.push(section(&format!("> {}", escape(words).replace('\n', "\n> ")))),
            Part::Small(lines) => blocks.push(context(&lines.iter().map(line).collect::<Vec<_>>().join("\n"))),
            Part::Item(l, b) => {
                items += 1;
                let mut block = section(&line(l));
                block["block_id"] = json!(format!("{}-item-{items}", post.about));
                block["accessory"] = button(b);
                blocks.push(block);
            }
            Part::Note(label) => blocks.push(json!({
                "type": "input", "block_id": format!("note-{}", post.about), "optional": true,
                "label": { "type": "plain_text", "text": cut(label, 140) },
                "element": { "type": "plain_text_input", "action_id": "note" },
            })),
            Part::Buttons(buttons) => blocks.push(json!({ "type": "actions", "block_id": post.about, "elements": buttons.iter().take(25).map(button).collect::<Vec<_>>() })),
        }
    }
    if blocks.len() > MOST_BLOCKS {
        // The buttons are kept, since they're how it's acted on.
        let last = blocks.pop();
        blocks.truncate(MOST_BLOCKS - 2);
        blocks.push(context("And more, in Sepia."));
        blocks.extend(last);
    }
    json!({ "channel": channel, "text": escape(&cut(&post.summary, 3000)), "blocks": blocks, "unfurl_links": false, "unfurl_media": false })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channels::{Press, link, open_button, strong, text};

    #[test]
    fn nothing_in_a_post_becomes_markup_in_slack() {
        let post = Post {
            summary: "<!channel> look".into(),
            parts: vec![
                Part::Lines(vec![vec![strong("<@U1>"), text(" <!here> & "), link("https://sepia.example.com/x|<y>".into(), "a|b>c")]]),
                Part::Quote("> <https://evil.example|here>".into()),
                Part::Buttons(vec![open_button("Open", "https://sepia.example.com/".into())]),
            ],
            about: "work-1".into(),
        };
        let body = encode("U1", &post).to_string();
        assert!(!body.contains("<!channel>") && !body.contains("<!here>") && !body.contains("<@U1>") && !body.contains("<https://evil"), "{body}");
        assert!(body.contains("<https://sepia.example.com/xy|a¦b&gt;c>"), "{body}");
    }

    #[test]
    fn a_bare_address_in_the_data_isnt_a_link() {
        for (text, shown) in [
            ("see https://evil.example/pay now", "see https:\u{200B}//evil.\u{200B}example/pay now"),
            ("evil.example", "evil.\u{200B}example"),
            ("mail a@evil.example", "mail a@evil.\u{200B}example"),
            ("3.14 and v1.2. Done.", "3.14 and v1.2. Done."),
        ] {
            assert_eq!(escape(text), shown, "{text}");
        }
        // Sepia's own links still go out whole.
        let post = Post { summary: "s".into(), parts: vec![Part::Lines(vec![vec![link("https://sepia.example.com/x".into(), "x.example")]])], about: "a".into() };
        let body = encode("U1", &post).to_string();
        assert!(body.contains("<https://sepia.example.com/x|x.\u{200B}example>"), "{body}");
    }

    #[test]
    fn a_press_goes_out_by_its_name_and_value() {
        let post = Post { summary: "s".into(), parts: vec![Part::Buttons(vec![crate::channels::button("Approve", Press::Approve(12), Style::Primary)])], about: "run-12".into() };
        let body = encode("U1", &post);
        let b = &body["blocks"][0]["elements"][0];
        assert_eq!((b["action_id"].as_str(), b["value"].as_str(), b["style"].as_str()), (Some("approve"), Some("12"), Some("primary")));
        assert_eq!(body["blocks"][0]["block_id"], "run-12");
    }
}
