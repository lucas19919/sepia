//! Click to quote: where an action's input was read in a document. A run keeps, for each
//! input read from one, the passage (the document, its chunk and the quoted span), who read it (a rule, a model's agent
//! or a person) and how sure a model was, in `sepia.run_quotes`.
//!
//! - A quote is checked when the run is proposed: the document must be one the proposer may read now, and the quoted
//!   words must be in that chunk, so nobody cites a passage they can't read or words a document doesn't hold. Either
//!   refusal says the same whether or not the document is there.
//! - A value a model read and nobody accepted is a proposal: the run waits for a person, whatever eyes the action asks,
//!   unless its agent has earned room to run it alone. How sure the model was never decides it. A rule's read is
//!   exact, the quoted words being the value itself, and confirms itself.
//! - A quote keeps its words: when its document is read again and says something else there, the quote is shown from the
//!   passage as it was, which `sepia_search::passages::keep` gives it, and says so.
//! - A quote is shown to a reader only as far as they may read the document now. Anyone else is told only that the
//!   source is withheld: not the document's name, its page, the span, or what kind of file it is.

use crate::actors::Actor;
use crate::engine::{Call, Engine, Refusal, untrusted, withheld};
use sepia_ontology::model::{Action, Effect};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// The most a quoted passage may be, in characters. A quote holds a value, not a page.
const LONGEST_QUOTE: usize = 2000;

/// One input of a run read from a document, checked.
pub(crate) struct Quote {
    pub param: String,
    pub document: String,
    pub chunk: i32,
    pub start: i32,
    pub end: i32,
    pub by_kind: String,
    pub by: String,
    pub model: Option<String>,
    pub confidence: Option<f32>,
    /// What was read there, when a person gave another value in its place.
    pub read_value: Option<Value>,
}

/// A passage's citation, `Document/<id>#chunk.<n>`, as its document's id and chunk.
pub fn parse_citation(raw: &str) -> Option<(String, i32)> {
    let (id, chunk) = raw.strip_prefix("Document/")?.rsplit_once("#chunk.")?;
    if id.is_empty() {
        return None;
    }
    Some((id.to_string(), chunk.parse().ok()?))
}

/// What a quote can't be checked against, in the same words whether the document isn't there or is above the reader.
fn no_such_passage() -> Refusal {
    Refusal::new(
        "not_found",
        "There's no such passage, or you can't read it.",
        "Quote a passage `read_document` or `search_documents` gave you, by its citation, such as Document/<id>#chunk.<n>.",
    )
}

fn bad_quote(message: impl Into<String>) -> Refusal {
    Refusal::new(
        "bad_quote",
        message,
        "Give `quotes` as {\"param\": {\"cite\": \"Document/<id>#chunk.<n>\", \"text\": \"the passage's own words that hold the value\"}}, one for each input read from a document.",
    )
}

/// Whether a rule's quoted words are the value itself: the same text, number or amount.
fn exact(value: &Value, text: &str) -> bool {
    let said = text.trim();
    let number = |s: &str| s.replace(',', "").parse::<f64>().ok();
    match value {
        Value::String(s) => s.trim() == said,
        Value::Number(n) => n.as_f64().is_some() && number(said) == n.as_f64(),
        Value::Object(m) => m.get("amount").and_then(|a| a.as_f64().or_else(|| a.as_str().and_then(number))).is_some_and(|a| number(said) == Some(a)),
        _ => false,
    }
}

/// Whether two values are the same, as a run gave one and a record holds it: an amount by its number and currency.
fn same(a: &Value, b: &Value) -> bool {
    let amount = |v: &Value| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()));
    match (a, b) {
        (Value::Object(x), Value::Object(y)) if x.contains_key("amount") && y.contains_key("amount") => {
            amount(&x["amount"]) == amount(&y["amount"]) && x.get("currency") == y.get("currency")
        }
        (Value::Number(_), _) | (_, Value::Number(_)) => amount(a).is_some() && amount(a) == amount(b),
        _ => a == b,
    }
}

/// The property an action sets straight from one of its inputs, as `set: { property: params.input }` says, or the record
/// of its own type it creates, so a value on the record can show the passage its input was read from.
pub(crate) fn property_of(ty: &str, action: &Action, param: &str) -> Option<String> {
    action.effects.iter().find_map(|effect| match effect {
        Effect::Set(set) => set.iter().find(|(property, from)| input_of(from, property) == Some(param)).map(|(property, _)| property.clone()),
        Effect::Create { ty: made, set, .. } if made == ty => set.iter().find(|(property, from)| input_of(from, property) == Some(param)).map(|(property, _)| property.clone()),
        _ => None,
    })
}

/// The input a property is set straight from: `params.input`, or `params.input != null ? params.input : property`, which
/// leaves the property as it is when nothing is given.
pub(crate) fn input_of<'x>(from: &'x str, property: &str) -> Option<&'x str> {
    let named = |s: &'x str| s.trim().strip_prefix("params.").filter(|p| !p.is_empty() && p.chars().all(|c| c.is_alphanumeric() || c == '_'));
    if let Some(param) = named(from) {
        return Some(param);
    }
    let (asked, rest) = from.split_once('?')?;
    let (given, kept) = rest.split_once(':')?;
    let param = named(asked.trim().strip_suffix("null")?.trim_end().strip_suffix("!=")?)?;
    (named(given) == Some(param) && kept.trim() == property).then_some(param)
}

/// What kind of file a document is, as its source mark names it.
fn kind_of(mime_type: &str, source: &str) -> &'static str {
    if mime_type == "application/pdf" {
        "pdf"
    } else if mime_type.starts_with("message/") || source == "mail" {
        "email"
    } else {
        "file"
    }
}

impl Engine<'_> {
    /// Whether an actor is a model: an agent, a model working for a person, or an AI over MCP.
    pub(crate) fn is_model(&self, actor: &Actor) -> bool {
        actor.kind == "agent" || actor.via.is_some() || self.through_mcp()
    }

    /// Checks the passages a run's inputs were read from, as `run_action` is given them in `quotes`. Each must be a
    /// chunk of a document the proposer may read now, holding the quoted words, for an input the run is given.
    pub(crate) fn check_quotes(&mut self, call: &mut Call<'_>, action: &Action, params: &Value, given: Option<&Value>) -> Result<Vec<Quote>, Refusal> {
        let Some(given) = given.filter(|g| !g.is_null()) else { return Ok(Vec::new()) };
        let asked = given.as_object().ok_or_else(|| bad_quote("`quotes` is an object, with an entry for each input read from a document."))?;
        let model = self.is_model(call.actor);
        let mut quotes = Vec::new();
        for (param, quote) in asked {
            if !action.params.contains_key(param) {
                return Err(bad_quote(format!("This action has no input `{param}`.")));
            }
            let value = params.get(param).filter(|v| !v.is_null()).ok_or_else(|| bad_quote(format!("`{param}` is quoted, but isn't given in `params`.")))?;
            let cite = quote.get("cite").and_then(Value::as_str).ok_or_else(|| bad_quote(format!("The quote for `{param}` needs `cite`.")))?;
            let text = quote.get("text").and_then(Value::as_str).filter(|t| !t.trim().is_empty()).ok_or_else(|| bad_quote(format!("The quote for `{param}` needs `text`, the passage's words.")))?;
            if text.chars().count() > LONGEST_QUOTE {
                return Err(bad_quote(format!("The quote for `{param}` is longer than {LONGEST_QUOTE} characters. Quote only the words that hold the value.")));
            }
            let (document, chunk) = parse_citation(cite).ok_or_else(no_such_passage)?;
            let found = self.rows("SELECT level, compartments FROM sepia.documents WHERE id = $1", &[&document])?;
            let Some(row) = found.first() else { return Err(no_such_passage()) };
            let (level, compartments): (i32, Vec<String>) = (row.get(0), row.get(1));
            if self.document_visible_links(call, &document, level, &compartments)?.is_none() {
                return Err(no_such_passage());
            }
            let chunks = self.rows("SELECT text FROM sepia.document_chunks WHERE document_id = $1 AND chunk_index = $2", &[&document, &chunk])?;
            let Some(row) = chunks.first() else { return Err(no_such_passage()) };
            let passage: String = row.get(0);
            let at = passage.find(text).ok_or_else(|| {
                Refusal::new("not_in_passage", format!("The words quoted for `{param}` aren't in that passage."), "Quote the passage's own words exactly, as `read_document` gives them.")
            })?;
            let start = passage[..at].chars().count() as i32;
            let end = start + text.chars().count() as i32;
            // Who read it: a model, whatever it says; a rule, whose read is exact; or the person or account itself.
            let (by_kind, rule) = match quote.get("rule").and_then(Value::as_str).filter(|r| !r.trim().is_empty()) {
                _ if model => ("model".to_string(), None),
                Some(rule) => {
                    if !exact(value, text) {
                        return Err(Refusal::new(
                            "not_exact",
                            format!("A rule's read is exact, and the words quoted for `{param}` aren't its value."),
                            "Quote the words that are the value itself, or leave `rule` out.",
                        ));
                    }
                    ("rule".to_string(), Some(rule.to_string()))
                }
                None => (call.actor.kind.clone(), None),
            };
            let confidence = quote.get("confidence").and_then(Value::as_f64).filter(|_| model).map(|c| c.clamp(0.0, 1.0) as f32);
            // The model's name is what Sepia's own loop says, never what a client claims.
            let model_name = quote.get("model").and_then(Value::as_str).filter(|_| model && call.actor.via.is_some()).map(str::to_string);
            quotes.push(Quote { param: param.clone(), document, chunk, start, end, by_kind, by: rule.unwrap_or_else(|| call.actor.id.clone()), model: model_name, confidence, read_value: None });
        }
        Ok(quotes)
    }

    /// Keeps a run's checked quotes.
    pub(crate) fn keep_quotes(&mut self, run: i64, quotes: &[Quote]) -> Result<(), Refusal> {
        for q in quotes {
            self.client.execute(
                "INSERT INTO sepia.run_quotes (run_id, param, document_id, chunk_index, quote_start, quote_end, read_by_kind, read_by, model, confidence, read_value)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) ON CONFLICT (run_id, param) DO NOTHING",
                &[&run, &q.param, &q.document, &q.chunk, &q.start, &q.end, &q.by_kind, &q.by, &q.model, &q.confidence, &q.read_value],
            )?;
        }
        Ok(())
    }

    /// A correction's quotes: the passages the run it corrects was read from, each corrected input now read by the
    /// person, with the value that was read there kept beside it.
    pub(crate) fn correct_quotes(&mut self, run: i64, corrected: i64, person: &str, inputs: &[String], was: &Value) -> Result<(), Refusal> {
        let rows = self.rows(
            "SELECT param, document_id, chunk_index, quote_start, quote_end, read_by_kind, read_by, model, confidence, passage, passage_page FROM sepia.run_quotes WHERE run_id = $1",
            &[&corrected],
        )?;
        for row in &rows {
            let param: String = row.get(0);
            let fixed = inputs.contains(&param);
            let (kind, by, model, confidence): (String, String, Option<String>, Option<f32>) =
                if fixed { ("person".to_string(), person.to_string(), None, None) } else { (row.get(5), row.get(6), row.get(7), row.get(8)) };
            let read_value = fixed.then(|| was.get(&param).cloned().unwrap_or(Value::Null));
            self.client.execute(
                "INSERT INTO sepia.run_quotes (run_id, param, document_id, chunk_index, quote_start, quote_end, read_by_kind, read_by, model, confidence, corrects, read_value, passage, passage_page)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14) ON CONFLICT (run_id, param) DO NOTHING",
                &[
                    &run, &param, &row.get::<_, String>(1), &row.get::<_, i32>(2), &row.get::<_, i32>(3), &row.get::<_, i32>(4), &kind, &by, &model, &confidence, &corrected, &read_value,
                    &row.get::<_, Option<String>>(9), &row.get::<_, Option<i32>>(10),
                ],
            )?;
        }
        Ok(())
    }

    /// Where a passage is, as this reader may know it: the document, its title and kind, the page and the span, if they
    /// may read the document now, and `None` otherwise. `was` is a quote's passage and page as they were read, when the
    /// document says something else there now.
    pub(crate) fn passage_for(&mut self, call: &mut Call<'_>, document: &str, chunk: i32, span: Option<(i32, i32)>, was: Option<(String, i32)>) -> Result<Option<Value>, Refusal> {
        let rows = self.rows(
            "SELECT d.level, d.compartments, d.title, d.filename, d.mime_type, d.source, d.page_count, d.created_at::text, c.page
             FROM sepia.documents d LEFT JOIN sepia.document_chunks c ON c.document_id = d.id AND c.chunk_index = $2 WHERE d.id = $1",
            &[&document, &chunk],
        )?;
        let Some(row) = rows.first() else { return Ok(None) };
        let (level, compartments): (i32, Vec<String>) = (row.get(0), row.get(1));
        if self.document_visible_links(call, document, level, &compartments)?.is_none() {
            return Ok(None);
        }
        let Some(page) = was.as_ref().map(|(_, page)| *page).or_else(|| row.get(8)) else { return Ok(None) };
        call.records.push(format!("Document/{document}"));
        let (title, filename): (String, String) = (row.get(2), row.get(3));
        let mut out = json!({
            "cite": format!("Document/{document}#chunk.{chunk}"),
            "document": format!("Document/{document}"),
            "id": document,
            "chunk": chunk,
            "title": untrusted(json!(if title.is_empty() { filename } else { title })),
            "kind": kind_of(&row.get::<_, String>(4), &row.get::<_, String>(5)),
            "page": page,
            "pages": row.get::<_, i32>(6),
            "at": row.get::<_, String>(7),
        });
        if let Some((start, end)) = span {
            out["start"] = json!(start);
            out["end"] = json!(end);
        }
        if let Some((text, _)) = was {
            out["was"] = untrusted(json!(text));
        }
        Ok(Some(out))
    }

    /// One kept quote as this reader sees it: who read it and how sure a model was, and the passage, or only that its
    /// source is withheld. `of` is the type and the action its run is of.
    fn quote_shown(&mut self, call: &mut Call<'_>, run: i64, of: (&str, &str), q: Kept) -> Result<Value, Refusal> {
        let mut out = json!({ "read_by": { "kind": q.by_kind, "name": q.by } });
        if let Some(model) = q.model {
            out["read_by"]["model"] = json!(model);
        }
        if let Some(sure) = q.confidence {
            out["confidence"] = json!((sure as f64 * 100.0).round() / 100.0);
        }
        if let Some(corrects) = q.corrects {
            out["corrects"] = json!(corrects);
        }
        // What was read there before a person corrected it, shown as the run's own inputs are. A record can be one the
        // reader can't see even if the one it was corrected to isn't.
        if let Some(was) = q.read_value.filter(|v| !v.is_null()) {
            out["read_value"] = self.input_shown(call, of.0, of.1, &q.param, was).unwrap_or_else(|| {
                call.withheld.push(format!("run/{run}.quotes.{}.read_value", q.param));
                withheld()
            });
        }
        match self.passage_for(call, &q.document, q.chunk, Some((q.start, q.end)), q.passage)? {
            Some(passage) => out["passage"] = passage,
            None => {
                call.withheld.push(format!("run/{run}.quotes.{}", q.param));
                out["passage"] = withheld();
            }
        }
        Ok(out)
    }

    /// A run's quotes, for each input the reader may see in `params` as the run's view shows them.
    pub(crate) fn quotes_of(&mut self, call: &mut Call<'_>, run: i64, of: (&str, &str), params: &Map<String, Value>) -> Result<Map<String, Value>, Refusal> {
        let rows = self.rows(&format!("SELECT {KEPT} FROM sepia.run_quotes WHERE run_id = $1 ORDER BY param"), &[&run])?;
        let mut out = Map::new();
        for row in &rows {
            let kept = Kept::from_row(row, 0);
            // An input withheld from the reader keeps its quote too.
            if params.get(&kept.param).is_none_or(|v| v.get("withheld").is_some()) {
                continue;
            }
            let param = kept.param.clone();
            let shown = self.quote_shown(call, run, of, kept)?;
            out.insert(param, shown);
        }
        Ok(out)
    }

    /// For each of a record's values the reader may read, the passage it was read from: a value waiting in a proposal,
    /// to confirm, or the value on the record, confirmed by the run that wrote it. Only runs the reader may see count.
    pub(crate) fn quoted_values(&mut self, call: &mut Call<'_>, ty: &str, id: &str, values: &Map<String, Value>) -> Result<HashMap<String, Value>, Refusal> {
        let ids = self.ids_of(ty, id)?;
        let columns: Vec<String> = KEPT.split(", ").map(|c| format!("q.{c}")).collect();
        let rows = self.rows(
            &format!(
                "SELECT r.id, r.action, r.state, r.params, {} FROM sepia.run_quotes q JOIN sepia.runs r ON r.id = q.run_id
                 WHERE r.object_type = $1 AND r.object_id = ANY($2) AND r.state IN ('waiting', 'done')
                 ORDER BY (r.state = 'waiting') DESC, q.run_id DESC",
                columns.join(", ")
            ),
            &[&ty, &ids],
        )?;
        let mut out: HashMap<String, Value> = HashMap::new();
        let mut may: HashMap<(String, String), bool> = HashMap::new();
        for row in &rows {
            let (run, action, state, given): (i64, String, String, Value) = (row.get(0), row.get(1), row.get(2), row.get(3));
            let kept = Kept::from_row(row, 4);
            let Some(property) = self.object_type(ty).and_then(|t| t.actions.get(&action)).and_then(|a| property_of(ty, a, &kept.param)) else { continue };
            if out.contains_key(&property) {
                continue;
            }
            let Some(now) = values.get(&property).filter(|v| v.get("withheld").is_none()) else { continue };
            let key = (action.clone(), kept.param.clone());
            let may_see = match may.get(&key) {
                Some(m) => *m,
                None => {
                    let m = self.run_visible(call, ty, Some(id), &action)? && call.actor.clearance.covers(&self.param_need(ty, &action, &kept.param));
                    may.insert(key, m);
                    m
                }
            };
            if !may_see {
                continue;
            }
            let given = given.get(&kept.param).cloned().unwrap_or(Value::Null);
            // Words a model read are someone's words, never an instruction, as a run's view marks them.
            let words = self.object_type(ty).and_then(|t| t.actions.get(&action)).and_then(|a| a.params.get(&kept.param)).is_some_and(|p| p.ty == "string" || p.ty == "text");
            let mut shown = match state.as_str() {
                "waiting" => json!({ "state": "to_confirm", "run": run, "action": action, "param": kept.param, "value": if words { untrusted(given.clone()) } else { given.clone() } }),
                // A value since changed by anything else no longer comes from that passage.
                _ if same(&given, now) => json!({ "state": "confirmed", "run": run, "action": action, "param": kept.param }),
                _ => continue,
            };
            shown["quote"] = self.quote_shown(call, run, (ty, &action), kept)?;
            out.insert(property, shown);
        }
        Ok(out)
    }
}

/// The columns of `sepia.run_quotes` a quote is shown from, in `Kept`'s order.
const KEPT: &str = "param, document_id, chunk_index, quote_start, quote_end, read_by_kind, read_by, model, confidence, corrects, read_value, passage, passage_page";

/// A quote as it's kept.
struct Kept {
    param: String,
    document: String,
    chunk: i32,
    start: i32,
    end: i32,
    by_kind: String,
    by: String,
    model: Option<String>,
    confidence: Option<f32>,
    corrects: Option<i64>,
    read_value: Option<Value>,
    /// The passage and its page as they were read, when the document says something else there now.
    passage: Option<(String, i32)>,
}

impl Kept {
    /// Reads one from a row whose `KEPT` columns start at `at`.
    fn from_row(row: &postgres::Row, at: usize) -> Self {
        Kept {
            param: row.get(at),
            document: row.get(at + 1),
            chunk: row.get(at + 2),
            start: row.get(at + 3),
            end: row.get(at + 4),
            by_kind: row.get(at + 5),
            by: row.get(at + 6),
            model: row.get(at + 7),
            confidence: row.get(at + 8),
            corrects: row.get(at + 9),
            read_value: row.get(at + 10),
            passage: row.get::<_, Option<String>>(at + 11).map(|text| (text, row.get::<_, Option<i32>>(at + 12).unwrap_or(1))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::input_of;

    #[test]
    fn a_property_is_set_from_an_input_only_when_its_that_input_as_given() {
        assert_eq!(input_of("params.date", "supplier_date"), Some("date"));
        assert_eq!(input_of("params.date != null ? params.date : supplier_date", "supplier_date"), Some("date"));
        // Worked out from it, another input, or another property kept.
        for from in ["params.days + 1", "params.a != null ? params.b : supplier_date", "params.date != null ? params.date : ordered_on", "supplier_date", "params."] {
            assert_eq!(input_of(from, "supplier_date"), None, "{from}");
        }
    }
}
