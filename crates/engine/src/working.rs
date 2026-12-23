//! What Sepia is working on in the background, for the small sign in the app's frame: a model drafting a
//! change, a change's sources being read, a sync, a spreadsheet being read or drafted from, a dropped PDF being read,
//! and an import going row by row. One read, `working`, lists what the reader may see of it, through `Engine::call` and the guard like any other.
//!
//! - A change's runs (`sepia.pipeline_runs` about it) are shown to whoever Changes lists that change for: they look
//!   after the model, and some part of it is theirs to read. A sync is shown to whoever's job the data is, because a
//!   source can hold anything at any level. Neither shows a word of what the worker said, since that can quote a row
//!   or a login: a run that failed says so in Sepia's words, with where to fix it.
//! - A spreadsheet being read, drafted from or imported, or a PDF being read, is the person's own, held here while their request runs, so
//!   it's shown to them alone, and an import only while they may still read its type. An import's progress is real:
//!   how far through the file's rows it has run the type's create action.
//! - Nothing hidden is counted: a job the reader may not see is left out, not shown as withheld.
//! - Each job that starts or ends sends a `work` notice, with no data. A change's and a sync's go to everyone, who
//!   read `working` again; an import's, and its progress, only to its own person.

use crate::actors::Actor;
use crate::engine::{Call, Engine, Refusal};
use crate::tools::Tool;
use serde_json::{Value, json};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// How long a job that has ended is still listed, so the frame can say it's done, or that it failed.
pub const KEPT_MINUTES: i32 = 10;

/// The least time between two progress notices for one import, so a fast one isn't a notice a row.
const NOTICE_EVERY_MS: u64 = 1000;

/// A spreadsheet or a PDF the person's own request is working on now, or did a moment ago.
struct Held {
    id: u64,
    person: String,
    /// `file_read`, `file_draft`, `import` or `pdf_read`.
    kind: &'static str,
    ty: Option<String>,
    file: String,
    /// The import's own key, which each row's run carries as `import:<key>:<line>`.
    key: Option<String>,
    /// The file's rows, by their lines, for an import.
    lines: Vec<usize>,
    /// The line of the row it's running now.
    at: Option<usize>,
    started: u64,
    finished: Option<u64>,
    told: u64,
    ok: Option<bool>,
    outcome: Value,
    /// The model reading it, once one is.
    model: Option<String>,
}

static HELD: Mutex<Vec<Held>> = Mutex::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(1);

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn held() -> std::sync::MutexGuard<'static, Vec<Held>> {
    let mut held = HELD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let kept_from = now_ms().saturating_sub(KEPT_MINUTES as u64 * 60_000);
    held.retain(|h| h.finished.is_none_or(|f| f >= kept_from));
    held
}

/// The rows' lines of the file an import was given, or none if it can't be read: the import itself says why.
fn lines_of(args: &Value) -> Vec<usize> {
    let Some(content) = args.get("content_base64").and_then(Value::as_str) else { return Vec::new() };
    crate::import::read_file(args, content).map(|(_, t)| t.rows.iter().map(|(line, _)| *line).collect()).unwrap_or_default()
}

impl Engine<'_> {
    /// Holds a spreadsheet the person's `import` call is about to work on, if it's more than a dry run into a type:
    /// reading a file to plan it, drafting a type from it, or importing it. It's let go with [`Engine::let_go`].
    pub(crate) fn hold(&mut self, actor: &Actor, args: &Value) -> Option<u64> {
        args.get("content_base64").and_then(Value::as_str)?;
        let file = args.get("name").and_then(Value::as_str).unwrap_or("file").to_string();
        let ty = args.get("type").and_then(Value::as_str).map(str::to_string);
        let dry_run = args.get("dry_run").and_then(Value::as_bool).unwrap_or(true);
        let kind = if args.get("draft").and_then(Value::as_bool).unwrap_or(false) {
            "file_draft"
        } else if ty.is_none() {
            "file_read"
        } else if !dry_run {
            "import"
        } else {
            return None;
        };
        let lines = if kind == "import" { lines_of(args) } else { Vec::new() };
        let key = args.get("key").and_then(Value::as_str).filter(|_| kind == "import").map(str::to_string);
        let id = NEXT.fetch_add(1, Ordering::SeqCst);
        let started = now_ms();
        held().push(Held { id, person: actor.id.clone(), kind, ty, file, key, lines, at: None, started, finished: None, told: started, ok: None, outcome: Value::Null, model: None });
        self.notice_to(&actor.id, "work");
        Some(id)
    }

    /// Holds a PDF the person's `drop_file` call is about to read, or a type being drafted from one.
    pub(crate) fn hold_pdf(&mut self, actor: &Actor, args: &Value) -> Option<u64> {
        // One it already has is named by its row, and only to whoever dropped it.
        let file = match args.get("id").and_then(Value::as_i64) {
            Some(id) => self.rows("SELECT d.filename FROM sepia.dropped_files f JOIN sepia.documents d ON d.id = f.document_id WHERE f.id = $1 AND f.dropped_by = $2", &[&id, &actor.id]).ok()?.first()?.get(0),
            None => {
                args.get("content_base64").and_then(Value::as_str)?;
                crate::tools::attachments::clean_name(args.get("name").and_then(Value::as_str).unwrap_or("file"))
            }
        };
        let kind = if args.get("draft").and_then(Value::as_bool).unwrap_or(false) { "file_draft" } else { "pdf_read" };
        let id = NEXT.fetch_add(1, Ordering::SeqCst);
        let started = now_ms();
        held().push(Held { id, person: actor.id.clone(), kind, ty: None, file, key: None, lines: Vec::new(), at: None, started, finished: None, told: started, ok: None, outcome: Value::Null, model: None });
        self.notice_to(&actor.id, "work");
        Some(id)
    }

    /// Notes which model is reading a held PDF, once one is.
    pub(crate) fn reading_with(&mut self, id: u64, model: &str) {
        let mut person = None;
        if let Some(h) = held().iter_mut().find(|h| h.id == id) {
            h.model = Some(model.to_string());
            person = Some(h.person.clone());
        }
        if let Some(person) = person {
            self.notice_to(&person, "work");
        }
    }

    /// Lets go of a held spreadsheet once its call has answered, keeping what came of it for a few minutes.
    pub(crate) fn let_go(&mut self, id: u64, answer: &Value) {
        let mut person = None;
        if let Some(h) = held().iter_mut().find(|h| h.id == id) {
            h.finished = Some(now_ms());
            h.ok = Some(answer.get("error").is_none());
            h.outcome = match answer.get("error") {
                Some(_) => json!({ "problem": { "message": answer["message"], "fix": answer["fix"] } }),
                None if h.kind == "import" => json!({ "made": answer["done"], "waiting": answer["waiting"], "refused": answer["refused"] }),
                None => Value::Null,
            };
            person = Some(h.person.clone());
        }
        if let Some(person) = person {
            self.notice_to(&person, "work");
        }
    }

    /// Notes how far an import has got, from a row's run as the import makes it, and tells its person's screens now
    /// and then.
    pub(crate) fn import_row(&mut self, actor: &Actor, key: &str) {
        let Some((import, line)) = key.strip_prefix("import:").and_then(|k| k.rsplit_once(':')) else { return };
        let Ok(line) = line.parse::<usize>() else { return };
        let now = now_ms();
        let mut tell = false;
        if let Some(h) = held().iter_mut().find(|h| h.person == actor.id && h.finished.is_none() && h.key.as_deref() == Some(import)) {
            h.at = Some(line);
            if now.saturating_sub(h.told) >= NOTICE_EVERY_MS {
                h.told = now;
                tell = true;
            }
        }
        if tell {
            self.notice_to(&actor.id, "work");
        }
    }

    /// The model set for modelling, by its own name, if there is one: the AI a draft is written by.
    fn modelling_model(&mut self) -> Result<Option<String>, Refusal> {
        Ok(self
            .rows("SELECT e.model FROM sepia.ai_jobs j JOIN sepia.ai_endpoints e ON e.name = j.endpoint WHERE j.job = 'modelling'", &[])?
            .first()
            .map(|r| r.get(0)))
    }

    /// What's working in the background that the reader may see, and what ended in the last few minutes, the newest
    /// first. Each says what it is, how far along it is when that's known, when it started, which AI is working on
    /// it if one is, and what it's about, so the screen can link to where its result will be.
    pub(crate) fn working(&mut self, call: &mut Call<'_>, _args: &Value) -> Result<Value, Refusal> {
        let actor = call.actor;
        let mut jobs: Vec<Value> = Vec::new();
        let mut model: Option<Option<String>> = None;

        // The person's own spreadsheets and PDFs.
        let own: Vec<Value> = held()
            .iter()
            .filter(|h| h.person == actor.id)
            .map(|h| {
                let progress = match (h.kind, h.at) {
                    ("import", Some(at)) if !h.lines.is_empty() => json!({ "done": h.lines.partition_point(|l| *l < at), "of": h.lines.len() }),
                    ("import", None) if !h.lines.is_empty() => json!({ "done": 0, "of": h.lines.len() }),
                    _ => Value::Null,
                };
                json!({
                    "id": format!("file:{}", h.id),
                    "kind": h.kind,
                    "file": h.file,
                    "type": h.ty,
                    "progress": progress,
                    "started": h.started,
                    "finished": h.finished,
                    "ok": h.ok,
                    "outcome": h.outcome,
                    "model": h.model,
                })
            })
            .collect();
        for mut job in own {
            if let Some(ty) = job["type"].as_str()
                && !self.can_read_type(actor, ty)
            {
                call.withheld.push(format!("import:{ty}"));
                continue;
            }
            if job["kind"] == "file_draft" {
                let m = match &model {
                    Some(m) => m.clone(),
                    None => self.modelling_model()?,
                };
                model = Some(m.clone());
                job["model"] = json!(m);
            }
            jobs.push(job);
        }

        // The runs of changes and syncs.
        let runs = self.rows(
            "SELECT id, kind, about, (extract(epoch FROM started_at) * 1000)::bigint, (extract(epoch FROM finished_at) * 1000)::bigint, ok
               FROM sepia.pipeline_runs
              WHERE finished_at IS NULL OR finished_at > now() - make_interval(mins => $1)
              ORDER BY id",
            &[&KEPT_MINUTES],
        )?;
        let (mut data_job, mut model_job): (Option<bool>, Option<bool>) = (None, None);
        for r in &runs {
            let (id, kind, about, started, finished, ok): (i64, String, Option<String>, i64, Option<i64>, Option<bool>) = (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4), r.get(5));
            let mut job = json!({ "id": format!("run:{id}"), "started": started, "finished": finished, "ok": if finished.is_some() { json!(ok == Some(true)) } else { Value::Null } });
            match (kind.as_str(), about) {
                ("sync", None) => {
                    let theirs = match data_job {
                        Some(theirs) => theirs,
                        None => *data_job.insert(self.data_is_their_job(call)?),
                    };
                    if !theirs {
                        call.withheld.push(format!("run:{id}"));
                        continue;
                    }
                    job["kind"] = json!("sync");
                }
                ("profile" | "draft", Some(change)) => {
                    let theirs = match model_job {
                        Some(theirs) => theirs,
                        None => *model_job.insert(self.looks_after_the_model(call)?),
                    };
                    let title = if theirs { self.change_seen(call, &change)? } else { None };
                    let Some(title) = title else {
                        call.withheld.push(format!("run:{id}"));
                        continue;
                    };
                    job["kind"] = json!(if kind == "draft" { "draft" } else { "read" });
                    job["change"] = json!(change);
                    job["title"] = json!(title);
                    if kind == "draft" {
                        let m = match &model {
                            Some(m) => m.clone(),
                            None => self.modelling_model()?,
                        };
                        model = Some(m.clone());
                        job["model"] = json!(m);
                    }
                }
                _ => continue,
            }
            jobs.push(job);
        }

        // What's running first, then what ended, each the newest first: started later, or in the same moment, asked later.
        jobs.reverse();
        jobs.sort_by_key(|j| (j["finished"].is_number(), std::cmp::Reverse(j["started"].as_u64().unwrap_or(0))));
        let running = jobs.iter().filter(|j| j["finished"].is_null()).count();
        Ok(json!({ "jobs": jobs, "running": running, "kept_minutes": KEPT_MINUTES }))
    }
}

/// The tools this answers, as the toolkit runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[Tool::unlisted("working", |e, c, a| e.working(c, a))];
