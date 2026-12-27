//! Reads what a folder's files say as Sepia does, for measuring: `scripts/read_nas.py` gives it each file's passages and
//! its scanned pages as pictures, one JSON line each, and gets back the text, what it labels, and the text as a vector.
//! A line with a vector already keeps it, and its `text` where it has one, so only the labels are worked out again.
//!
//! ```sh
//! SEPIA_MODELS=data/models cargo run --release -p sepia-engine --example read_folder -- IN.jsonl OUT.jsonl [SCAN_MODEL]
//! ```

use sepia_engine::import::{Reading, value_of};
use sepia_engine::paper;
use sepia_engine::sheets::Cell;
use serde_json::{Map, Value, json};
use std::io::{BufRead, Write};
use std::path::Path;
use std::time::Instant;

/// The papers whose values are measured, as a small model of a firm's own would have them.
const PAPERS: [(&str, &str, &str); 5] = [
    ("Invoice", "A bill for goods or work.", "[Rechnung, bill]"),
    ("Quote", "An offer to do work at a price.", "[Angebot, offer]"),
    ("OrderConfirmation", "An order that's been accepted.", "[Auftragsbestätigung]"),
    ("DeliveryNote", "What came with a delivery.", "[Lieferschein, packing list]"),
    ("Contract", "What two firms agreed in writing.", "[Vertrag, agreement]"),
];

fn ontology() -> String {
    let mut out = "language: \"0.2\"\nlevels: [internal, restricted]\nobject_types:\n".to_string();
    for (name, meaning, aliases) in PAPERS {
        out += &format!(
            r#"  {name}:
    meaning: "{meaning}"
    aliases: {aliases}
    title: number
    properties:
      number: {{ type: string, required: true, meaning: "Its number." }}
      issued_on: {{ type: date, meaning: "The day it was written." }}
      total: {{ type: money, meaning: "What it comes to with tax." }}
    actions:
      add:
        target: none
        meaning: "Add one."
        use_when: "There's a new one."
        context: []
        undo: irreversible
        params:
          number: {{ type: string, required: true, meaning: "Its number." }}
          issued_on: {{ type: date, meaning: "The day it was written." }}
          total: {{ type: money, meaning: "What it comes to with tax." }}
        effects:
          - create: {name}
            set: {{ number: params.number, issued_on: params.issued_on, total: params.total }}
    security:
      read: {{ level: internal }}
      actions:
        add: {{ run: {{ level: internal }}, eyes: 0 }}
"#
        );
    }
    out
}

/// How much of a file's start is turned into a vector, in characters: about what the model reads at once.
const START: usize = 600;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [from, to, rest @ ..] = args.as_slice() else { return Err("Give the file to read and the file to write.".into()) };
    let models = || -> Result<_, Box<dyn std::error::Error>> {
        let scans = sepia_search::scan::Reader::open(rest.first().map_or("PP-OCRv6-medium", String::as_str))?;
        let search = sepia_search::local::all().into_iter().find(|m| m.name.starts_with("paraphrase")).ok_or("The model for search isn't in SEPIA_MODELS.")?;
        Ok((scans, sepia_search::embed::Embedder::Local(search)))
    };
    let mut opened = None;
    let model = sepia_ontology::compile_full(&sepia_ontology::Inputs { ontology: ontology(), ..Default::default() }).map_err(|no| json!(no.errors).to_string())?.ontology;
    let types: Vec<(String, String)> = PAPERS.iter().map(|(name, ..)| (name.to_string(), "add".to_string())).collect();
    let mut out = std::io::BufWriter::new(std::fs::File::create(to)?);
    for line in std::io::BufReader::new(std::fs::File::open(from)?).lines() {
        let file: Value = serde_json::from_str(&line?)?;
        let known = file["vector"].is_array();
        if !known && opened.is_none() {
            opened = Some(models()?);
        }
        let mut pages: Vec<paper::Page> = match file["text"].as_str() {
            Some(text) => vec![paper::Page { number: 1, text: text.chars().collect() }],
            None => paper::pages(&paper::passages(&file["chunks"])),
        };
        let started = Instant::now();
        for scan in file["pictures"].as_array().into_iter().flatten() {
            let Some((scans, _)) = &opened else { break };
            let text = scans.read(Path::new(scan["file"].as_str().unwrap_or_default())).unwrap_or_default();
            let number = scan["page"].as_i64().unwrap_or(1) as i32;
            pages.retain(|p| p.number != number);
            pages.push(paper::Page { number, text: text.chars().collect() });
        }
        pages.sort_by_key(|p| p.number);
        let scanning = file["scan_ms"].as_u64().unwrap_or(started.elapsed().as_millis() as u64);
        let text = pages.iter().map(|p| p.text.iter().collect::<String>()).collect::<Vec<_>>().join("\n\n");
        let said = paper::labelled(&pages, &paper::knows(&model, &types));
        let labels: Vec<Value> = said.iter().map(|s| json!([s.label, s.value])).collect();
        // What each paper would take from it, and which its name or a heading says it is.
        let reading = Reading { decimal_comma: paper::decimal_comma(&pages), currency: Some("EUR"), ..Reading::default() };
        let name = file["path"].as_str().unwrap_or_default().rsplit('/').next().unwrap_or_default().to_string();
        let (mut fills, mut named, mut headed) = (Map::new(), Vec::new(), Vec::new());
        for (ty, action) in &types {
            let mut took = Map::new();
            for fill in paper::fills(&model, ty, action, &said, reading) {
                let kind = match fill.param.as_str() { "total" => "money", "issued_on" => "date", _ => "string" };
                let day = (kind == "date").then(|| paper::day_in_words(&fill.said.value)).flatten().map(Value::String);
                let value = day.or_else(|| value_of(&Cell::Text(fill.said.value.clone()), kind, &[], reading).ok().flatten());
                took.insert(fill.param.clone(), json!([fill.said.label, value]));
            }
            fills.insert(ty.clone(), Value::Object(took));
            let aliases = &model.object_types[ty].aliases;
            if sepia_engine::drop::named_for(&name, ty, aliases) {
                named.push(ty.clone());
            }
            if let Some(line) = paper::heading(&pages, ty, aliases) {
                headed.push(json!([ty, line]));
            }
        }
        let start: String = text.chars().take(START).collect();
        let vector = match &opened {
            _ if known => file["vector"].clone(),
            Some((_, embedder)) if !start.trim().is_empty() => json!(embedder.embed(&[start]).0?.remove(0)),
            _ => json!([]),
        };
        writeln!(out, "{}", json!({ "path": file["path"], "text": text, "labels": labels, "says": paper::says_it_is(&pages), "fills": fills, "named": named, "headed": headed, "vector": vector, "scan_ms": scanning, "pages": pages.len() }))?;
    }
    out.flush()?;
    Ok(())
}
