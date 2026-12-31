//! Reads the words on a page that's only a picture, with a model on this machine, so a scan never leaves it to be
//! read. The model's folder has `lines.onnx`, which finds the lines, `model.onnx`, which reads one, and `letters.yml`,
//! the letters it knows. What's read becomes passages of the document, at the document's own level.

use crate::local::{Does, chosen};
#[cfg(feature = "ocr")]
use crate::local::{found, lacks};
use crate::passages::{Piece, keep};
#[cfg(feature = "ocr")]
use image::RgbImage;
#[cfg(feature = "ocr")]
use oar_ocr::core::config::OrtSessionConfig;
#[cfg(feature = "ocr")]
use oar_ocr::core::inference::initialize_ort_environment;
#[cfg(feature = "ocr")]
use oar_ocr::domain::TextRegion;
#[cfg(feature = "ocr")]
use oar_ocr::oarocr::{OAROCR, OAROCRBuilder, PageOrientation, ReadingOrder};
#[cfg(feature = "ocr")]
use oar_ocr::predictors::TextDetectionConfig;
#[cfg(feature = "ocr")]
use oar_ocr::processors::LimitType;
#[cfg(feature = "ocr")]
use ort::environment::Environment;
use postgres::GenericClient;
use serde_json::Value;
#[cfg(feature = "ocr")]
use std::path::Path;

/// A line the model is less sure of than this isn't kept: it's a stain, a signature or a picture.
#[cfg(feature = "ocr")]
const SURE: f32 = 0.6;
/// The size a page is looked at to find its lines, as its longest side in dots.
#[cfg(feature = "ocr")]
const LOOKED_AT: u32 = 1600;
/// A gap between two parts of a row, in heights of the line, that makes them cells of a table rather than words.
#[cfg(feature = "ocr")]
const GAP: f32 = 1.0;
/// How the cells of a row are kept apart, as the connectors keep a table's.
#[cfg(feature = "ocr")]
const CELL: &str = " | ";
/// Fewer letters and digits than this on a page are no text: a house number in a photograph, or a logo.
#[cfg(feature = "ocr")]
const LEAST: usize = 10;

/// What runs every model on this machine. A process may have one, so the models that search and sort share the one the
/// models for scans start, whichever is loaded first.
#[cfg(feature = "ocr")]
pub(crate) fn runtime() -> Result<Environment, String> {
    initialize_ort_environment().map_err(|e| format!("The models on this machine couldn't be started: {e}"))
}

/// A model that reads scans, ready to read.
#[cfg(feature = "ocr")]
pub struct Reader {
    ocr: OAROCR,
    pub model: String,
}

#[cfg(feature = "ocr")]
impl Reader {
    /// Loads a model for scans. It uses half the machine's cores, since it runs beside everything else.
    pub fn open(name: &str) -> Result<Self, String> {
        let dir = found(name)?;
        let letters = std::fs::read_to_string(dir.join("letters.yml")).ok().map(|yml| letters(&yml)).filter(|l| !l.is_empty()).ok_or_else(|| lacks(name, "letters.yml", &dir))?;
        let lines = dir.join("lines.onnx");
        if !lines.is_file() {
            return Err(lacks(name, "lines.onnx", &dir));
        }
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2));
        // The settings the model was published with, and the page made smaller before its lines are looked for.
        let finding = TextDetectionConfig {
            score_threshold: 0.2,
            box_threshold: 0.45,
            unclip_ratio: 1.4,
            max_candidates: 3000,
            limit_side_len: Some(LOOKED_AT),
            limit_type: Some(LimitType::Max),
            max_side_len: Some(4000),
        };
        let ocr = OAROCRBuilder::new(lines, dir.join("model.onnx"), "")
            .character_dict_content(letters)
            .ort_session(OrtSessionConfig::new().with_intra_threads(threads))
            .text_detection_config(finding)
            .reading_order(ReadingOrder::TextColumns)
            .page_orientation(PageOrientation::RecognitionVote)
            .build()
            .map_err(|e| format!("The model `{name}` couldn't be loaded to read scans: {e}"))?;
        Ok(Self { ocr, model: name.to_string() })
    }

    /// What a drawn page says, a line for each of its rows, or nothing if there are no words on it.
    pub fn read(&self, page: &Path) -> Result<String, String> {
        let picture = image::open(page).map_err(|_| "The page couldn't be opened after it was drawn.".to_string())?.to_rgb8();
        self.read_picture(picture)
    }

    fn read_picture(&self, picture: RgbImage) -> Result<String, String> {
        let read = self.ocr.predict_with_rows(&[picture]).map_err(|_| "The model couldn't read the page.".to_string())?;
        let Some(read) = read.into_iter().next() else { return Ok(String::new()) };
        let text = rows(&read.page.text_regions, &read.row_ids);
        Ok(if text.chars().filter(|c| c.is_alphanumeric()).count() < LEAST { String::new() } else { text })
    }
}

/// The parts of a page put together: a line for each row, and a table's cells kept apart.
#[cfg(feature = "ocr")]
fn rows(parts: &[TextRegion], rows: &[usize]) -> String {
    let mut out = String::new();
    let mut last: Option<(usize, &TextRegion)> = None;
    for (part, row) in parts.iter().zip(rows) {
        let Some(text) = part.text.as_deref().map(str::trim).filter(|t| !t.is_empty() && part.confidence.is_some_and(|c| c >= SURE)) else { continue };
        if let Some((before, beside)) = last {
            out.push_str(if before != *row { "\n" } else if apart(beside, part) { CELL } else { " " });
        }
        out.push_str(text);
        last = Some((*row, part));
    }
    out
}

/// Whether there's room between two parts of a row, whichever way up the page was scanned.
#[cfg(feature = "ocr")]
fn apart(a: &TextRegion, b: &TextRegion) -> bool {
    let of = |r: &TextRegion| {
        let (w, h) = (r.bounding_box.x_max() - r.bounding_box.x_min(), r.bounding_box.y_max() - r.bounding_box.y_min());
        (r.bounding_box.x_min() + w / 2.0, r.bounding_box.y_min() + h / 2.0, w, h)
    };
    let ((ax, ay, aw, ah), (bx, by, bw, bh)) = (of(a), of(b));
    let upright = (ax - bx).abs() >= (ay - by).abs();
    let (between, height) = if upright { ((ax - bx).abs() - (aw + bw) / 2.0, ah.min(bh)) } else { ((ay - by).abs() - (ah + bh) / 2.0, aw.min(bw)) };
    between > GAP * height
}

/// The letters a model knows, one a line and in its order, from the list `character_dict` in its settings.
#[cfg(feature = "ocr")]
fn letters(yml: &str) -> String {
    let mut out = String::new();
    for line in yml.lines().skip_while(|l| l.trim() != "character_dict:").skip(1) {
        let Some(letter) = line.trim_start().strip_prefix("- ") else { break };
        let quoted = |mark: char| letter.len() >= 2 && letter.starts_with(mark) && letter.ends_with(mark);
        let letter = if quoted('\'') {
            letter[1..letter.len() - 1].replace("''", "'")
        } else if quoted('"') {
            serde_json::from_str(letter).unwrap_or_else(|_| letter.to_string())
        } else {
            letter.to_string()
        };
        out.push_str(&letter);
        out.push('\n');
    }
    out
}

/// The model that reads scans, if one is there and it isn't off.
pub fn model<C: GenericClient>(client: &mut C) -> Result<Option<String>, String> {
    Ok(chosen(client)?.local(Does::Scans).filter(|m| m.there).map(|m| m.name))
}

/// Keeps which of a document's pages are scans still to be read, from what the connectors said of it (`scans`, its
/// `sha256`, and `scans_read` once they are), and says whether any are. `bytes` is the file, where nothing else keeps it
/// until it's read. The same file again changes nothing, so what was read of it stays read.
pub fn note<C: GenericClient>(client: &mut C, document: &str, said: &Value, bytes: Option<&[u8]>) -> Result<bool, postgres::Error> {
    if said["scans"].as_array().is_none_or(Vec::is_empty) {
        client.execute("DELETE FROM sepia.jobs WHERE kind = 'scan' AND job_key = $1", &[&document])?;
        return Ok(false);
    }
    let state = if said["scans_read"] == true { "read" } else { "waiting" };
    let sha = said["sha256"].as_str().unwrap_or_default();
    let payload = serde_json::json!({ "document_id": document, "sha256": sha });
    let row = client.query_one(
        "INSERT INTO sepia.jobs (kind, lane, job_key, state, payload, bytes) VALUES ('scan', 'heavy', $1, $2, $3, $4)
         ON CONFLICT (kind, job_key) WHERE job_key IS NOT NULL DO UPDATE SET
           lane = 'heavy',
           payload = CASE WHEN sepia.jobs.payload->>'sha256' = EXCLUDED.payload->>'sha256' THEN sepia.jobs.payload ELSE EXCLUDED.payload END,
           state = CASE WHEN sepia.jobs.payload->>'sha256' = EXCLUDED.payload->>'sha256' AND EXCLUDED.state = 'waiting' THEN sepia.jobs.state ELSE EXCLUDED.state END,
           bytes = CASE WHEN sepia.jobs.payload->>'sha256' = EXCLUDED.payload->>'sha256' THEN sepia.jobs.bytes ELSE EXCLUDED.bytes END,
           attempts = CASE WHEN sepia.jobs.payload->>'sha256' = EXCLUDED.payload->>'sha256' THEN sepia.jobs.attempts ELSE 0 END,
           next_attempt = CASE WHEN sepia.jobs.payload->>'sha256' = EXCLUDED.payload->>'sha256' THEN sepia.jobs.next_attempt ELSE now() END,
           dead_lettered_at = CASE WHEN sepia.jobs.payload->>'sha256' = EXCLUDED.payload->>'sha256' THEN sepia.jobs.dead_lettered_at ELSE NULL END,
           updated_at = now()
         RETURNING state",
        &[&document, &state, &payload, &bytes],
    )?;
    Ok(row.get::<_, String>(0) == "waiting")
}

/// Whether a document's scanned pages have been read, of the same file, so its passages say more than the file does.
pub fn was_read<C: GenericClient>(client: &mut C, document: &str, sha256: &str) -> Result<bool, postgres::Error> {
    Ok(client.query_one("SELECT EXISTS (SELECT 1 FROM sepia.jobs WHERE kind = 'scan' AND job_key = $1 AND payload->>'sha256' = $2 AND state = 'read')", &[&document, &sha256])?.get(0))
}

/// Keeps what was read of a document's scans, unless the document has gone or is of another file by now.
pub fn keep_read<C: GenericClient>(client: &mut C, document: &str, sha256: &str, model: &str, pieces: &[Piece]) -> Result<bool, postgres::Error> {
    if client.query_opt("SELECT 1 FROM sepia.jobs WHERE kind = 'scan' AND job_key = $1 AND payload->>'sha256' = $2 AND state <> 'read' FOR UPDATE", &[&document, &sha256])?.is_none() {
        return Ok(false);
    }
    keep(client, document, pieces)?;
    client.execute(
        "UPDATE sepia.jobs
         SET state = 'read', bytes = NULL, payload = jsonb_set(payload, '{model}', to_jsonb($2::text)),
             attempts = 0, problem = NULL, claimed_by = NULL,
             duration_ms = CASE WHEN started_at IS NOT NULL THEN GREATEST(0, (extract(epoch FROM now() - started_at) * 1000)::int) ELSE duration_ms END,
             updated_at = now(), finished_at = now()
         WHERE kind = 'scan' AND job_key = $1",
        &[&document, &model],
    )?;
    Ok(true)
}

#[cfg(all(test, feature = "ocr"))]
mod tests {
    use super::*;
    use oar_ocr::processors::{BoundingBox, Point};

    fn part(text: &str, sure: f32, x: f32, y: f32, w: f32, h: f32) -> TextRegion {
        let corners = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
        let mut part = TextRegion::new(BoundingBox::new(corners.iter().map(|(x, y)| Point::new(*x, *y)).collect()));
        part.text = Some(text.into());
        part.confidence = Some(sure);
        part
    }

    #[test]
    fn a_rows_words_stay_together_and_its_cells_stay_apart() {
        let parts = [part("Kugellager", 0.9, 0.0, 0.0, 100.0, 20.0), part("6204", 0.9, 108.0, 0.0, 40.0, 20.0), part("92,40 €", 0.9, 400.0, 1.0, 60.0, 20.0), part("~x~", 0.3, 500.0, 0.0, 30.0, 20.0), part("Summe", 0.9, 0.0, 40.0, 50.0, 20.0)];
        assert_eq!(rows(&parts, &[0, 0, 0, 0, 1]), "Kugellager 6204 | 92,40 €\nSumme");
        // Sideways, a row runs down the page.
        let down = [part("Menge", 0.9, 0.0, 0.0, 20.0, 60.0), part("24", 0.9, 0.0, 200.0, 20.0, 30.0)];
        assert_eq!(rows(&down, &[0, 0]), "Menge | 24");
    }

    /// Search, sorting and scans load through two libraries, and a process has room for one runtime.
    #[test]
    fn every_model_loads_beside_one_that_reads_scans() {
        use crate::local::{Local, all};
        let there = |does: Does| -> Option<Local> { all().into_iter().find(|m| m.does == does && m.there) };
        let (Some(scans), Some(search), Some(rerank)) = (there(Does::Scans), there(Does::Search), there(Does::Rerank)) else {
            eprintln!("The models aren't all here, so this wasn't tested. Run `py -3 deploy/get_model.py`.");
            return;
        };
        Reader::open(&scans.name).unwrap();
        crate::embed::Embedder::Local(search).embed(&["A pump".to_string()]).0.unwrap();
        crate::rerank::Reranker::Local(rerank).score("Which pump?", &["A pump".to_string()]).0.unwrap();
    }

    #[test]
    fn a_models_letters_are_read_in_order() {
        assert_eq!(letters("PostProcess:\n  name: x\n  character_dict:\n  - '!'\n  - ''''\n  - \"\\\"\"\n  - ä\n  - '-'\nother: 1\n"), "!\n'\n\"\nä\n-\n");
        assert_eq!(letters("nothing: here"), "");
    }
}
