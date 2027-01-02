//! Every number a model writes cites the read it came from. It writes `[[1]]` and names the tool result under `facts`,
//! and Sepia reads the value from that result, so what the model typed never reaches anyone as a number. All of a
//! model's words go through `ground`.

use crate::engine::Engine;
use crate::tools;
use sepia_ontology::infer::Ty;
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

/// The text a person, or the agent itself later, reads in what an acting tool was given, held to the same rules as
/// an answer.
fn written_fields(tool: &str) -> &'static [&'static str] {
    match tool {
        "flag" => &["message"],
        "note" => &["text"],
        "check_again" => &["why"],
        "open_work" => &["title", "note"],
        "update_work" | "hand_over" => &["note"],
        "ask_person" => &["question"],
        "report_gap" => &["what", "why"],
        _ => &["reason"],
    }
}

/// The text parameters of the action a `run_action` names, whose words a person or another system will read.
fn text_params(engine: &Engine<'_>, args: &Value) -> Vec<String> {
    let ty = args["object"].as_str().and_then(|o| o.split_once('/')).map(|(t, _)| t).or_else(|| args["type"].as_str()).unwrap_or_default();
    let Some(action) = args["action"].as_str().and_then(|a| engine.compiled.ontology.object_types.get(ty)?.actions.get(a)) else { return Vec::new() };
    action.params.iter().filter(|(_, p)| p.ty == "text").map(|(name, _)| name.clone()).collect()
}

/// One tool call a session has made, which an answer can cite.
pub(crate) struct Made {
    pub(crate) reference: String,
    pub(crate) tool: String,
    pub(crate) args: Value,
    pub(crate) result: Value,
    /// When it was made, as the store keeps it, if it has a time.
    pub(crate) at: Option<String>,
}

/// Number words a model might use to get round the rule. It can't catch everything, but it doesn't have to: a number
/// written any other way still reaches nobody as a fact, because only cited values carry a source.
fn is_number_word(word: &str) -> bool {
    const WHOLE: [&str; 46] = [
        "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen", "twenty", "thirty",
        "forty", "fifty", "sixty", "seventy", "eighty", "ninety", "dozen", "half", "twice", "double", "triple", "percent", "zwei", "drei", "vier", "fünf", "sechs", "sieben", "acht", "neun", "elf", "zwölf", "dutzend", "hälfte",
        "doppelt", "prozent",
    ];
    const INSIDE: [&str; 5] = ["hundred", "thousand", "million", "billion", "tausend"];
    const ENDING: [&str; 10] = ["zehn", "zwanzig", "dreißig", "dreissig", "vierzig", "fünfzig", "sechzig", "siebzig", "achtzig", "neunzig"];
    let word = word.to_lowercase();
    WHOLE.contains(&word.as_str()) || INSIDE.iter().any(|w| word.contains(w)) || word.contains("hundert") || word.contains("milliard") || ENDING.iter().any(|w| word.ends_with(w))
}

/// What can't sit right against a value, because it would change what the value says: `[[1]]k` is a thousand times
/// more than what's cited, and `[[1]][[2]]` is neither of them.
fn changes_a_value(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '$' | '€' | '£' | '¥' | '%')
}

/// The text with its placeholders taken out, the ids they name, and any stuck to something that would change them.
fn placeholders(text: &str) -> (String, Vec<i64>, Vec<String>) {
    let (mut rest, mut plain, mut ids, mut stuck) = (text, String::new(), Vec::new(), Vec::new());
    let mut before: Option<char> = None;
    while let Some(start) = rest.find("[[") {
        let head = &rest[..start];
        plain.push_str(head);
        before = head.chars().last().or(before);
        let after = &rest[start + 2..];
        // Only the plain way of writing a number counts, or `[[042]]` could pass here and not be replaced.
        let parsed = after.find("]]").and_then(|end| after[..end].parse::<i64>().ok().filter(|id| id.to_string() == after[..end]).map(|id| (end, id)));
        match parsed {
            Some((end, id)) => {
                let next = &after[end + 2..];
                if before.is_some_and(changes_a_value) || next.starts_with("[[") || next.chars().next().is_some_and(changes_a_value) {
                    stuck.push(format!("[[{id}]]"));
                }
                ids.push(id);
                plain.push(' ');
                rest = next;
                before = Some(' ');
            }
            None => {
                plain.push_str("[[");
                rest = after;
                before = Some('[');
            }
        }
    }
    plain.push_str(rest);
    (plain, ids, stuck)
}

/// What in this text is a number nothing backs up.
fn unbacked(plain: &str) -> Vec<String> {
    let mut found = Vec::new();
    for word in plain.split(|c: char| c.is_whitespace()) {
        let clean = word.trim_matches(|c: char| !c.is_alphanumeric());
        if clean.chars().any(char::is_numeric) {
            found.push(clean.to_string());
            continue;
        }
        for part in clean.split(|c: char| !c.is_alphabetic()) {
            if is_number_word(part) {
                found.push(part.to_string());
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

/// A value as it reads in a sentence. Lists and anything withheld can't be cited as one number.
fn shown(value: &Value) -> Result<(String, bool), String> {
    Ok(match value {
        Value::Null => return Err("that value is empty, so there's nothing to cite. Say it has no value".to_string()),
        Value::Number(n) => (n.to_string(), false),
        Value::Bool(b) => (if *b { "yes" } else { "no" }.to_string(), false),
        Value::String(s) => (s.clone(), false),
        Value::Object(o) if o.get("withheld") == Some(&json!(true)) => return Err("that value is withheld, because you aren't allowed to know it. Say so instead".to_string()),
        Value::Object(o) if o.contains_key("untrusted_text") => (shown(&o["untrusted_text"])?.0, true),
        Value::Object(o) if o.contains_key("amount") && o.contains_key("currency") => {
            let amount = o["amount"].as_number().map(ToString::to_string).ok_or("that amount isn't a number")?;
            (format!("{amount} {}", o["currency"].as_str().unwrap_or_default()), false)
        }
        _ => return Err("that's a list or a whole record, not one value. Point at one value inside it".to_string()),
    })
}

/// The most a quote in an answer may be, in characters: a sentence or two, never a page.
const LONGEST_QUOTE: usize = 400;

/// Where words stand in a text, as byte offsets, with any run of spaces or line breaks in it read as one. They have to
/// stand on their own there: `30` isn't in `1,300`, `30%` or `2027-01-30`.
pub(crate) fn span_of(text: &str, words: &str) -> Option<(usize, usize)> {
    let asked: Vec<&str> = words.split_whitespace().collect();
    let first = *asked.first()?;
    text.match_indices(first).map(|(at, _)| at).find_map(|start| {
        let mut end = start + first.len();
        for word in &asked[1..] {
            let rest = &text[end..];
            let gap = rest.len() - rest.trim_start().len();
            if gap == 0 || !rest[gap..].starts_with(word) {
                return None;
            }
            end += gap + word.len();
        }
        (!cut_short(text, start, end)).then_some((start, end))
    })
}

/// Whether what stands right beside these words belongs to them, so leaving it out changes what they say.
fn cut_short(text: &str, start: usize, end: usize) -> bool {
    let joins = |c: char| matches!(c, '.' | ',' | '-' | '/' | ':' | '\'' | '’') || c.is_whitespace();
    let (mut before, mut after, quoted) = (text[..start].chars().rev(), text[end..].chars(), &text[start..end]);
    let (number_first, number_last) = (quoted.starts_with(|c: char| c.is_ascii_digit()), quoted.ends_with(|c: char| c.is_ascii_digit()));
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    let cut_before = before.next().is_some_and(|c| changes_a_value(c) || (number_first && ((matches!(c, '-' | '−')) || (joins(c) && digit(before.next())))));
    let cut_after = after.next().is_some_and(|c| changes_a_value(c) || (number_last && joins(c) && digit(after.next())));
    cut_before || cut_after
}

/// The words a model quotes out of a longer text Sepia read, as they stand there.
pub(crate) fn quoted(value: &Value, words: &str) -> Result<String, String> {
    let text = value.as_str().or_else(|| value["untrusted_text"].as_str()).ok_or("`quote` is for words inside a text. Leave it out to cite the value itself")?;
    if words.chars().count() > LONGEST_QUOTE {
        return Err(format!("that quote is longer than {LONGEST_QUOTE} characters. Quote only the words that matter"));
    }
    let (start, end) = span_of(text, words).ok_or("those words aren't in that text as you wrote them. Copy them exactly, with the whole number, date or amount")?;
    Ok(text[start..end].split_whitespace().collect::<Vec<_>>().join(" "))
}

/// A part of a JSON pointer as it was before it was escaped.
fn unescaped(part: &str) -> String {
    part.replace("~1", "/").replace("~0", "~")
}

/// The expression a field or group was worked out from, if the path points at one, and what type it runs on.
fn expression_behind(made: &Made, parts: &[&str]) -> Option<(String, String)> {
    match (made.tool.as_str(), parts) {
        ("query" | "linked", ["records", _, "fields", field]) => Some((made.result["type"].as_str()?.to_string(), unescaped(field))),
        ("metric", ["groups", _, "group" | "title"]) => Some((made.args["name"].as_str()?.split('.').next()?.to_string(), made.args["group_by"].as_str()?.to_string())),
        _ => None,
    }
}

/// Whether a model could have written this value itself. What's cited has to be something Sepia read, not its own
/// words coming back: a literal in `fields` would come back looking like a result, a refusal repeats what it was
/// sent, and a run or a raised flag says what the model told it to say.
fn why_not_citable(engine: &Engine<'_>, made: &Made, parts: &[&str]) -> Option<String> {
    if made.result.get("error").is_some() {
        return Some("that reply was a refusal, not a result".to_string());
    }
    let first = parts.first().copied().unwrap_or_default();
    let what_it_said = || Some("that's something written by whoever raised or proposed it, not a value read from a record".to_string());
    match made.tool.as_str() {
        "run_action" | "undo" | "proposal" | "flag" | "note" | "check_again" | "open_work" | "update_work" | "hand_over" if !["run", "flag", "state", "action", "object", "severity", "noted", "work", "due_at"].contains(&first) => return what_it_said(),
        "proposals" if !matches!(parts.get(2).copied(), Some("run" | "state" | "action" | "object")) => return what_it_said(),
        "open" if first == "proposals" => return what_it_said(),
        "work" if parts.iter().any(|p| matches!(*p, "title" | "thread" | "outcome" | "evidence")) => return what_it_said(),
        "open" | "flags" if first == "flags" && matches!(parts.get(2).copied(), Some("message" | "evidence")) => return what_it_said(),
        "prepare_action" if !["context", "object", "eyes", "allowed_now"].contains(&first) => return what_it_said(),
        // In a semantic object, what's in its history and signals was written by someone, apart from the values that
        // changed and when.
        "read" if first == "history" && !matches!(parts.last().copied(), Some("from" | "to" | "at")) => return what_it_said(),
        "read" if first == "signals" && parts.iter().any(|p| matches!(*p, "message" | "evidence")) => return what_it_said(),
        // On Sepia's own things, a reason or a note is someone's words too.
        "read" if first == "values" && made.result.pointer(&format!("/values/values/{}/written", parts.get(2).copied().unwrap_or_default())) == Some(&json!(true)) => return what_it_said(),
        _ => {}
    }
    if let Some((ty, expression)) = expression_behind(made, parts) {
        if let Some(citable) = tools::own_citable(&ty, &expression) {
            return citable.err();
        }
        match engine.check(&ty, &expression) {
            Ok(checked) if checked.reads.is_empty() => return Some(format!("`{expression}` reads nothing from the data, so it's your own value coming back")),
            Ok(_) => {}
            Err(_) => return Some(format!("`{expression}` can't be read back")),
        }
    }
    None
}

/// The query that lists the records a number ran over, so whoever reads it can go and look. A metric's own filter
/// can count fewer of them than this lists.
fn records_behind(engine: &Engine<'_>, made: &Made, parts: &[&str]) -> Option<Value> {
    match made.tool.as_str() {
        "metric" => {
            let ty = made.args["name"].as_str()?.split('.').next()?;
            let mut filter = made.args["filter"].as_str().map(|f| format!("({f})"));
            if let (["groups", index, ..], Some(group_by)) = (parts, made.args["group_by"].as_str()) {
                let group = &made.result["groups"][index.parse::<usize>().ok()?]["group"];
                // Sepia's own types say what each of their values holds.
                let kind = match tools::own_type(ty) {
                    Some(_) => match tools::own_kind(ty, group_by) {
                        Some("timestamp") | None => return None,
                        Some("date") => Ty::Date,
                        Some(_) => Ty::Str,
                    },
                    None => engine.check(ty, group_by).ok()?.ty,
                };
                let value = match (group, &kind) {
                    (Value::Null, _) => "null".to_string(),
                    (Value::String(s), Ty::Rec(_)) => format!("record({})", json!(s)),
                    (Value::String(s), Ty::Date) => format!("date({})", json!(s)),
                    // A time as it comes back can't be written back exactly, so there's no link rather than a wrong one.
                    (_, Ty::Timestamp) => return None,
                    (Value::Object(o), _) if o.contains_key("untrusted_text") => o["untrusted_text"].to_string(),
                    (Value::Object(_) | Value::Array(_), _) => return None,
                    (other, _) => other.to_string(),
                };
                let wanted = format!("({group_by}) == {value}");
                filter = Some(match filter {
                    Some(f) => format!("{f} && {wanted}"),
                    None => wanted,
                });
            }
            let mut args = json!({ "type": ty });
            if let Some(filter) = filter {
                args["filter"] = json!(filter);
            }
            Some(json!({ "tool": "query", "args": args }))
        }
        "query" | "linked" => {
            let mut args = made.args.clone();
            if let Some(map) = args.as_object_mut() {
                map.remove("limit");
                map.remove("offset");
            }
            Some(json!({ "tool": made.tool, "args": args }))
        }
        _ => None,
    }
}

/// The records a value was read from, as far as its place in the result says.
fn objects_behind(made: &Made, parts: &[&str]) -> Vec<String> {
    let in_list = |list: &str, field: &str| -> Option<String> {
        let [first, index, ..] = parts else { return None };
        if *first != list {
            return None;
        }
        made.result[list][index.parse::<usize>().ok()?][field].as_str().map(str::to_string)
    };
    let found = in_list("records", "object").or_else(|| in_list("results", "object")).or_else(|| in_list("flags", "object")).or_else(|| in_list("groups", "group").filter(|g| g.contains('/')));
    if let Some(object) = found {
        return vec![object];
    }
    made.result["object"].as_str().or_else(|| made.args["object"].as_str()).map(|o| vec![o.to_string()]).unwrap_or_default()
}

/// Works out one cited value from the result it names, and where it came from.
fn resolve(engine: &Engine<'_>, calls: &[Made], fact: &Value) -> Result<(i64, Value), String> {
    let id = fact["id"].as_i64().ok_or("every fact needs an `id`, the number in its [[n]]")?;
    let reference = fact["call"].as_str().ok_or(format!("fact {id} needs a `call`, the reference on a tool's reply"))?;
    let path = fact["path"].as_str().ok_or(format!("fact {id} needs a `path`, a JSON pointer into that reply's `result`"))?;
    let made = calls.iter().find(|m| m.reference == reference).ok_or(format!("fact {id} names `{reference}`, and no tool reply has that reference"))?;
    let parts: Vec<&str> = path.split('/').skip(1).collect();
    if let Some(why) = why_not_citable(engine, made, &parts) {
        return Err(format!("fact {id}: you can't cite that, because {why}"));
    }
    let value = made.result.pointer(path).ok_or(format!("fact {id}: `{path}` isn't anything in {reference}'s result"))?;
    let (mut text, untrusted) = shown(value).map_err(|why| format!("fact {id}: {why}"))?;
    let words = match fact["quote"].as_str().filter(|q| !q.trim().is_empty()) {
        Some(asked) => Some(quoted(value, asked).map_err(|why| format!("fact {id}: {why}"))?),
        None => None,
    };
    let mut source = json!({ "call": reference, "tool": made.tool, "args": made.args, "path": path, "objects": objects_behind(made, &parts) });
    if let Some(behind) = records_behind(engine, made, &parts) {
        source["records_behind"] = behind;
    }
    if let Some((_, expression)) = expression_behind(made, &parts)
        && !expression.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.')
    {
        source["worked_out_as"] = json!(expression);
    }
    if made.result["counts_only_what_you_may_read"] == true {
        source["counts_only_what_you_may_read"] = json!(true);
    }
    // A number from a semantic object points at the part it was read from.
    if made.tool == "read"
        && let Some(part) = part_of(&made.result, &parts)
    {
        source["part"] = json!(part);
    }
    // One from a document points at the passage it was read in, which a reader cleared for the document can open.
    if matches!(made.tool.as_str(), "read_document" | "search_documents" | "search" | "open_file")
        && let Some(part) = part_of(&made.result, &parts).filter(|p| crate::quotes::parse_citation(p).is_some())
    {
        source["part"] = json!(part);
    }
    let mut value = value.clone();
    if let Some(words) = words {
        text = format!("“{words}”");
        // Only what's quoted is kept with the answer, and the rest is read again by whoever opens it.
        value = json!(words);
        source["words"] = json!(words);
    }
    let mut out = json!({ "id": id, "value": value, "shown": text, "source": source });
    if untrusted {
        out["untrusted"] = json!(true);
    }
    Ok((id, out))
}

/// The id of the innermost part or item of a semantic object that holds the value at this path.
fn part_of(result: &Value, parts: &[&str]) -> Option<String> {
    (0..=parts.len()).rev().find_map(|n| {
        let pointer: String = parts[..n].iter().map(|p| format!("/{p}")).collect();
        result.pointer(&pointer)?.get("part")?.as_str().map(str::to_string)
    })
}

/// The parts of semantic objects a session has read, as their ids, which is what an action's evidence names.
pub(crate) fn parts_read(calls: &[Made]) -> Vec<String> {
    let mut read = Vec::new();
    for made in calls.iter().filter(|m| m.tool == "read" && m.result.get("error").is_none()) {
        for part in tools::PARTS {
            if let Some(id) = made.result[part]["part"].as_str()
                && !read.iter().any(|r| r == id)
            {
                read.push(id.to_string());
            }
        }
    }
    read
}

/// The threads a session read with `thread`.
pub(crate) fn threads_read(calls: &[Made]) -> Vec<String> {
    let mut read: Vec<String> = Vec::new();
    for made in calls.iter().filter(|m| m.tool == "thread" && m.result.get("error").is_none()) {
        if let Some(object) = made.result["object"].as_str()
            && !read.iter().any(|r| r == object)
        {
            read.push(object.to_string());
        }
    }
    read
}

/// When a session last read each record as a semantic object.
pub(crate) fn read_at(calls: &[Made]) -> Map<String, Value> {
    let mut at = Map::new();
    for made in calls.iter().filter(|m| m.tool == "read" && m.result.get("error").is_none()) {
        if let (Some(object), Some(when)) = (made.result["object"].as_str(), &made.at) {
            at.insert(object.to_string(), json!(when));
        }
    }
    at
}

/// Puts cited values into text, or says what's wrong with it, for the model to fix.
pub(crate) fn ground(engine: &Engine<'_>, text: &str, facts: Option<&Value>, calls: &[Made]) -> Result<(String, Vec<Value>), String> {
    let (plain, ids, stuck) = placeholders(text);
    let typed = unbacked(&plain);
    if !typed.is_empty() {
        return Err(format!("These are numbers you wrote yourself: {}. Write each as [[n]] and cite the tool result it comes from under `facts`, or leave it out. If it's in a record's name, cite that name too.", typed.join(", ")));
    }
    if !stuck.is_empty() {
        return Err(format!("{} sits right against something that would change what it says. Leave a space around each [[n]], and cite the whole value, because an amount comes with its currency.", stuck.join(", ")));
    }
    let mut resolved = Vec::new();
    for fact in facts.and_then(Value::as_array).into_iter().flatten() {
        // A fact this text doesn't use can't hold it up, so it doesn't need to be citable either.
        if fact["id"].as_i64().is_some_and(|id| !ids.contains(&id)) {
            continue;
        }
        resolved.push(resolve(engine, calls, fact)?);
    }
    let wanted: BTreeSet<i64> = ids.iter().copied().collect();
    if let Some(missing) = wanted.iter().find(|id| !resolved.iter().any(|(fact, _)| fact == *id)) {
        return Err(format!("Your text has [[{missing}]], and `facts` doesn't say where it comes from."));
    }
    let mut rendered = text.to_string();
    for (id, fact) in &resolved {
        rendered = rendered.replace(&format!("[[{id}]]"), fact["shown"].as_str().unwrap_or_default());
    }
    Ok((rendered, resolved.into_iter().map(|(_, fact)| fact).collect()))
}

/// Holds what a model wrote for a person to read, in an acting tool's arguments, to the rules of an answer: each field
/// a person reads (`written_fields`), and for `run_action` each text parameter of its action, has its cited values put
/// in, and gives back every fact it cited. What a model typed as a number itself is refused, with what to fix.
pub(crate) fn ground_written(engine: &Engine<'_>, tool: &str, args: &mut Value, calls: &[Made]) -> Result<Vec<Value>, String> {
    let mut facts = Vec::new();
    for (n, field) in written_fields(tool).iter().enumerate() {
        // The first is what the tool is for, so it's checked even when it's missing, and refused by the tool.
        if n > 0 && !args[*field].is_string() {
            continue;
        }
        let text = args[*field].as_str().unwrap_or_default().to_string();
        let (rendered, cited) = ground(engine, &text, args.get("facts"), calls)?;
        args[*field] = json!(rendered);
        facts.extend(cited);
    }
    // Text an action takes, such as a line in a reminder, can leave the firm, so its numbers are cited the same way,
    // and what goes out holds the values Sepia read, never the ones the model typed.
    if tool == "run_action" {
        for param in text_params(engine, args) {
            let Some(text) = args["params"][&param].as_str().map(str::to_string) else { continue };
            let (rendered, cited) = ground(engine, &text, args.get("facts"), calls).map_err(|why| format!("In `{param}`: {why}"))?;
            args["params"][&param] = json!(rendered);
            facts.extend(cited);
        }
    }
    Ok(facts)
}

#[cfg(test)]
mod tests {
    use super::span_of;

    #[test]
    fn a_quote_is_found_as_it_stands_and_never_cut_out_of_a_number() {
        let text = "Payment is due\n within 30 days, at most 1,200.50 EUR, by 2027-01-14 (5% off).";
        let found = |words: &str| span_of(text, words).map(|(start, end)| &text[start..end]);
        assert_eq!(found("due within 30 days"), Some("due\n within 30 days"));
        assert_eq!(found("30"), Some("30"));
        assert_eq!(found("1,200.50 EUR"), Some("1,200.50 EUR"));
        assert_eq!(found("2027-01-14"), Some("2027-01-14"));
        for cut in ["200.50 EUR", "1,200", "200", "50 EUR", "2027", "01-14", "5", "day", "due within 60 days", "", "  "] {
            assert_eq!(found(cut), None, "{cut}");
        }
    }
}
