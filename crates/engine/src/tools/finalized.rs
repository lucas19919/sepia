//! Documents that are finalized: quotes, invoices and contracts that get a number without gaps, are
//! frozen once they're final, and keep the PDF they were frozen with. Nothing here knows any kind of document or any
//! business: an installed app's `documents` say which type, action, property, sequence and template, and these are
//! three primitives any pack can use.
//!
//! - **`next_sequence`**: the next number of a run such as `RE-{YYYY}-{0000}`, taken in the transaction that finalizes
//!   its record by locking and moving on its row of `sepia.sequences`. Two finalized at once wait for each other, and
//!   one that's refused gives its number back by rolling back, so there's never a gap. A draft takes none.
//! - **Freezing**: once the app's finalizing action is done, the record and its parts (such as its lines) are frozen in
//!   `sepia.frozen_records`, with `frozen_at` and the SHA-256 of a snapshot of everything its document shows. From then
//!   on [`Engine::frozen_guard`] refuses every action on it but the corrections its app names, such as recording a
//!   payment or issuing a credit note, and every action at all on its parts.
//! - **Rendering**: the snapshot, with the firm's profile from Settings, fills the app's template, which the worker
//!   renders into a PDF/A-3 with an e-invoice inside if the app asks for one (`sepia_connectors/render.py`). Its bytes are
//!   kept like an attachment's, on the record, at the level and compartments of everything it shows, and filed into
//!   the firm's file store if the app says so (`file_to_drive`). The language's effects are closed in its compiler, so
//!   none of this is an effect: it's declared in `app.yaml`, which Sepia reads itself.
//!
//! The guard: a document shows a record's values, so only someone who may read every one of them finalizes it, and a
//! value they can't read stops it rather than being left out. Its PDF is kept at the highest level of anything it
//! shows, so someone who may open the record but not, say, its prices, doesn't get the PDF either.

use super::*;
use sepia_actions::{Acting, Target};
use sepia_ontology::check::Need;
use sepia_ontology::model::Effect;
use sepia_schema::documents::{Sequence, Spec};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

/// The source the documents of finalized records are kept under, and how their ids begin.
const FINALIZED: &str = "finalized";
/// The most records an export reads.
const MOST_EXPORTED: i64 = 5000;

fn frozen_refusal(number: Option<&str>, at: &str, corrections: &[String]) -> Refusal {
    let what = number.map(|n| format!(" as {n}")).unwrap_or_default();
    let fix = if corrections.is_empty() { "Nothing changes it any more.".to_string() } else { format!("Only {} still apply to it.", corrections.join(", ")) };
    Refusal::new("frozen", format!("This record was finalized{what} on {at}, so it can't be changed."), format!("{fix} A finalized record stays as it was frozen, so correct it with one of those, such as a credit note."))
}

/// A value as a snapshot keeps it, with its keys in order, so the same record always hashes the same.
fn canonical(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys.iter().map(|k| format!("{}:{}", Value::String((*k).clone()), canonical(&map[*k]))).collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(items) => format!("[{}]", items.iter().map(canonical).collect::<Vec<_>>().join(",")),
        other => other.to_string(),
    }
}

/// Whether a value read for the snapshot is one the reader may not see.
fn is_withheld(value: &Value) -> bool {
    value.get("withheld").is_some()
}

impl<'a> Engine<'a> {
    /// The document an installed app declares for a type, if one does.
    pub(crate) fn document_spec(&mut self, ty: &str) -> Result<Option<(Spec, Vec<Value>)>, Refusal> {
        let apps = self.installed_apps()?;
        let spec = sepia_schema::documents::specs(&apps).into_iter().find(|s| s.ty == ty);
        Ok(spec.map(|s| (s, apps)))
    }

    /// Refuses an action on a frozen record, unless it's one of the corrections its app names. Nothing runs on a part
    /// of a frozen record, such as one of its lines. It's checked when an action is asked for and again before it's
    /// done, so one approved after its record was finalized doesn't go through.
    pub(crate) fn frozen_guard(&mut self, ty: &str, id: &str, action: &str) -> Result<(), Refusal> {
        let rows = self.rows(
            "SELECT number, to_char(frozen_at, 'YYYY-MM-DD'), part_of_type, part_of_id FROM sepia.frozen_records WHERE object_type = $1 AND object_id = $2",
            &[&ty, &id],
        )?;
        let Some(row) = rows.first() else { return Ok(()) };
        let (number, at, part_of_type, part_of_id): (Option<String>, String, Option<String>, Option<String>) = (row.get(0), row.get(1), row.get(2), row.get(3));
        if let (Some(parent_type), Some(_)) = (part_of_type, part_of_id) {
            return Err(Refusal::new(
                "frozen",
                format!("This is part of a {parent_type} that was finalized on {at}, so it can't be changed."),
                "A finalized document stays as it was frozen, with its parts. Correct the document itself, such as with a credit note.",
            ));
        }
        let corrections = self.document_spec(ty)?.map(|(s, _)| s.corrections).unwrap_or_default();
        if corrections.iter().any(|c| c == action) {
            return Ok(());
        }
        Err(frozen_refusal(number.as_deref(), &at, &corrections))
    }

    /// The next number of a sequence such as `RE-{YYYY}-{0000}`, in the year and month the store says it is. It's
    /// taken in the caller's transaction: its row stays locked until that ends, and rolling back gives it back.
    pub fn next_sequence(&mut self, pattern: &str) -> Result<String, Refusal> {
        let now = self.rows("SELECT extract(year FROM now())::int, extract(month FROM now())::int", &[])?;
        let (year, month): (i32, i32) = (now[0].get(0), now[0].get(1));
        let sequence = Sequence::at(pattern, year, month as u32).map_err(|why| Refusal::new("bad_sequence", why, "Fix the sequence in the app's app.yaml."))?;
        // Another finalize of the same sequence holds its row until it's rendered and committed, so this waits its
        // turn, for up to two minutes rather than the usual thirty seconds: the queue is what keeps the numbers gapless.
        self.client.batch_execute("SET LOCAL statement_timeout = '120s'")?;
        let row = self.rows(
            "INSERT INTO sepia.sequences (scope, pattern, last) VALUES ($1, $2, 1)
             ON CONFLICT (scope) DO UPDATE SET last = sepia.sequences.last + 1, updated_at = now()
             RETURNING last",
            &[&sequence.scope, &pattern],
        );
        self.client.batch_execute("SET LOCAL statement_timeout = '30s'")?;
        let row = row.map_err(|refused| match refused.code.as_str() {
            "too_slow" => Refusal::new(
                "busy",
                "Other documents of the same kind are being finalized, and this waited two minutes for its number, so nothing was finalized.",
                "Try again in a minute.",
            ),
            _ => refused,
        })?;
        Ok(sequence.number(row[0].get(0)))
    }

    /// What a record holds, read at the actor's clearance for its document: every property and every function of one
    /// record, as `select_one` reads them. Anything withheld stops it, since the document would show it. Says what's
    /// read, and the clearance it takes to read all of it.
    fn snapshot_record(&mut self, call: &mut Call<'_>, ty: &str, id: &str, need: &mut Need) -> Result<Map<String, Value>, Refusal> {
        let t = self.object_type(ty).ok_or_else(Refusal::not_found)?;
        let object = format!("{ty}/{id}");
        let mut names: Vec<String> = t.properties.keys().cloned().collect();
        names.extend(t.functions.iter().filter(|(_, f)| f.over != "set").map(|(n, _)| n.clone()));
        let mut columns = Vec::new();
        for name in &names {
            columns.push(self.field(call, ty, name)?);
        }
        let read = self.select_one(call, ty, id, &object, &columns).map_err(|_| holds_what_you_cant_read())?;
        if read.values().any(is_withheld) {
            return Err(holds_what_you_cant_read());
        }
        let level = self.rows(&format!("SELECT _level FROM {} WHERE _id = $1", table(ty)), &[&id])?.first().map(|r| r.get::<_, i32>(0) as usize).unwrap_or(0);
        let read_need = self.checker.read_need(ty);
        need.level = need.level.max(level).max(read_need.level);
        need.compartments.extend(read_need.compartments.iter().cloned());
        for name in &names {
            let member = self.checker.member_need(ty, name);
            need.level = need.level.max(member.level);
            need.compartments.extend(member.compartments.iter().cloned());
        }
        let mut out = Map::new();
        out.insert("type".into(), json!(ty));
        out.insert("id".into(), json!(id));
        out.insert("object".into(), json!(object));
        out.extend(read);
        Ok(out)
    }

    /// The records one link of a record reaches, by type, whoever may read them: a link it declares, or one another type
    /// declares to it. Reading each is guarded afterwards, so one the actor can't read stops the document. The link's
    /// own security goes into `need`, so the document is kept no lower than it, and a finalizer who can't read the link
    /// can't finalize it.
    fn linked_ids(&mut self, ty: &str, id: &str, link: &str, need: &mut Need) -> Result<(String, Vec<String>, bool), Refusal> {
        let ontology = &self.compiled.ontology;
        if let Some(l) = ontology.object_types.get(ty).and_then(|t| t.links.get(link)) {
            let to = l.to.clone();
            let many = l.cardinality == "many";
            widen(need, &self.checker.member_need(ty, link));
            let ids = self.rows("SELECT to_id FROM sepia.links WHERE from_type = $1 AND link = $2 AND from_id = $3 ORDER BY to_id", &[&ty, &link, &id])?.iter().map(|r| r.get::<_, String>(0)).collect();
            return Ok((to, ids, many));
        }
        let declared = ontology.object_types.iter().find_map(|(from, t)| t.links.iter().find(|(_, l)| l.to == ty && l.inverse == link).map(|(name, l)| (from.clone(), name.clone(), l.inverse_cardinality != "one")));
        let Some((from, name, many)) = declared else {
            return Err(Refusal::new("bad_document", format!("{ty} has no link `{link}` for its document to read."), "Fix the app's app.yaml, then install it again."));
        };
        widen(need, &self.checker.member_need(&from, &name));
        let ids = self.rows("SELECT from_id FROM sepia.links WHERE from_type = $1 AND link = $2 AND to_id = $3 ORDER BY from_id", &[&from, &name, &id])?.iter().map(|r| r.get::<_, String>(0)).collect();
        Ok((from, ids, many))
    }

    /// Everything a record's document shows: the record, and what its app's document reads beside it, such as its
    /// client and its lines, each read whole. Says the snapshot, the clearance it takes, and the parts it holds.
    fn snapshot(&mut self, call: &mut Call<'_>, spec: &Spec, ty: &str, id: &str) -> Result<(Value, Need, Vec<(String, String)>), Refusal> {
        let mut need = Need { level: 0, compartments: BTreeSet::new() };
        let mut doc = self.snapshot_record(call, ty, id, &mut need)?;
        let mut parts = Vec::new();
        let reads = spec.reads();
        // Links of the record first, then links of what they reached, such as a credit note's invoice's lines.
        for path in reads.iter().filter(|p| !p.contains('.')) {
            let (to, ids, many) = self.linked_ids(ty, id, path, &mut need)?;
            let mut records = Vec::new();
            for linked in &ids {
                records.push(Value::Object(self.snapshot_record(call, &to, linked, &mut need)?));
                if spec.parts.contains(path) {
                    parts.push((to.clone(), linked.clone()));
                }
            }
            doc.insert(path.clone(), if many { Value::Array(records) } else { records.into_iter().next().unwrap_or(Value::Null) });
        }
        for path in reads.iter().filter(|p| p.contains('.')) {
            let (first, rest) = path.split_once('.').expect("it has a dot");
            let holders: Vec<Value> = match doc.get(first) {
                Some(Value::Array(items)) => items.clone(),
                Some(Value::Object(one)) => vec![Value::Object(one.clone())],
                _ => Vec::new(),
            };
            let mut filled = Vec::new();
            for mut holder in holders {
                let (hty, hid) = (holder["type"].as_str().unwrap_or_default().to_string(), holder["id"].as_str().unwrap_or_default().to_string());
                let (to, ids, many) = self.linked_ids(&hty, &hid, rest, &mut need)?;
                let mut records = Vec::new();
                for linked in &ids {
                    records.push(Value::Object(self.snapshot_record(call, &to, linked, &mut need)?));
                }
                holder[rest] = if many { Value::Array(records) } else { records.into_iter().next().unwrap_or(Value::Null) };
                filled.push(holder);
            }
            match doc.get_mut(first) {
                Some(Value::Array(items)) => *items = filled,
                Some(slot @ Value::Object(_)) => *slot = filled.into_iter().next().unwrap_or(Value::Null),
                _ => {}
            }
        }
        Ok((Value::Object(doc), need, parts))
    }

    /// The firm's profile, as Settings keep it and templates read it, with its logo.
    pub(crate) fn firm_profile(&mut self) -> Result<Value, Refusal> {
        let rows = self.rows("SELECT value FROM sepia.settings WHERE key = $1", &[&crate::firm::KEY])?;
        Ok(rows.first().map(|r| r.get::<_, Value>(0)).unwrap_or_else(|| json!({})))
    }

    /// Renders a template through the worker: a PDF into a file, or text. Says what the worker said.
    pub(super) fn render(&self, request: &Value) -> Result<(Value, Option<Vec<u8>>), Refusal> {
        let Some(worker) = self.worker.clone() else {
            return Err(Refusal::new(
                "cant_render",
                "Sepia can't make the document here, because its worker isn't running, so nothing was finalized.",
                "Run Sepia with its worker (sepia-worker beside sepia-engine) and Python, then try again.",
            ));
        };
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let file = std::env::temp_dir().join(format!("sepia-render-{}-{stamp}.pdf", std::process::id()));
        let said = worker.render_document(&file, request);
        let bytes = std::fs::read(&file).ok();
        let _ = std::fs::remove_file(&file);
        if said["ok"] != true {
            let first = &said["errors"][0];
            return Err(Refusal::new(
                "cant_render",
                format!("The document couldn't be made, so nothing was finalized. {}", first["message"].as_str().unwrap_or("The worker didn't say why.")),
                first["fix"].as_str().unwrap_or("Check the app's template, then try again."),
            ));
        }
        Ok((said, bytes))
    }

    /// Finalizes a record once its app's finalizing action is done, in the same transaction: its number, its snapshot
    /// and hash, its PDF kept on it, it and its parts frozen, and its PDF filed if the app says so. Anything refused
    /// rolls all of it back with the action, number and all.
    pub(crate) fn finalize_if_due(&mut self, call: &mut Call<'_>, ty: &str, id: Option<&str>, action: &str, run: i64) -> Result<Option<Value>, Refusal> {
        let Some(id) = id else { return Ok(None) };
        let Some((spec, apps)) = self.document_spec(ty)? else { return Ok(None) };
        if spec.finalize != action {
            return Ok(None);
        }
        let object = format!("{ty}/{id}");
        // The number first, so the snapshot and the document hold it.
        let number = match (&spec.number, &spec.sequence) {
            (Some(property), Some(pattern)) => {
                let number = self.next_sequence(pattern)?;
                let t = self.object_type(ty).expect("its app was checked against the model");
                let a = t.actions.get(action).expect("its app was checked against the model");
                let acting = Acting::new(self.compiled, &self.checker);
                let values = acting.bind(a, &json!({})).map_err(|p| self.refusal_of(p))?;
                let target = Target { ty, id: Some(id), name: action, action: a, values };
                let set = Effect::Set([(property.clone(), format!("'{number}'"))].into_iter().collect());
                acting.apply(&mut self.client, &target, &[set], run).map_err(|p| self.refusal_of(p))?;
                Some(number)
            }
            _ => None,
        };
        let (doc, need, parts) = self.snapshot(call, &spec, ty, id)?;
        if !call.actor.clearance.covers(&need) {
            return Err(holds_what_you_cant_read());
        }
        let frozen_sha = format!("{:x}", Sha256::digest(canonical(&doc).as_bytes()));
        let frozen_at: String = self.rows("SELECT to_char(now() AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')", &[])?[0].get(0);
        let firm = self.firm_profile()?;
        let template = sepia_schema::documents::template(&apps, &spec.app, &spec.template)
            .ok_or_else(|| Refusal::new("bad_document", format!("The app's template {} isn't there.", spec.template), "Install the app again with its templates/ folder."))?
            .to_string();
        let einvoice = match &spec.einvoice {
            Some((profile, xml)) => {
                let text = sepia_schema::documents::template(&apps, &spec.app, xml).ok_or_else(|| Refusal::new("bad_document", format!("The app's template {xml} isn't there."), "Install the app again with its templates/ folder."))?;
                json!({ "profile": profile, "template": text })
            }
            None => Value::Null,
        };
        let title_text = self.title_of(call, ty, id).ok().and_then(|t| t.as_str().map(str::to_string).or_else(|| t["untrusted_text"].as_str().map(str::to_string))).unwrap_or_default();
        let title = [number.clone().unwrap_or_default(), title_text].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" ");
        let request = json!({
            "kind": "pdf",
            "template": template,
            "context": { "doc": doc, "firm": firm, "frozen_at": frozen_at, "today": &frozen_at[..10] },
            "title": if title.is_empty() { object.clone() } else { title.clone() },
            "created": frozen_at,
            "einvoice": einvoice,
        });
        let (said, bytes) = self.render(&request)?;
        let bytes = bytes.ok_or_else(|| Refusal::new("cant_render", "The document was made, but its file couldn't be read back, so nothing was finalized.", "Check the disk where Sepia runs has room, then try again."))?;
        let pdf_sha = format!("{:x}", Sha256::digest(&bytes));

        // The PDF is kept like a file put on the record, at the level of everything it shows.
        let doc_id = format!("{FINALIZED}:{}", &format!("{:x}", Sha256::digest(object.as_bytes()))[..24]);
        let file_name = spec
            .file_name
            .as_deref()
            .map(|pattern| pattern.replace("{number}", number.as_deref().unwrap_or(id)).replace("{type}", ty))
            .unwrap_or_else(|| format!("{}.pdf", number.as_deref().unwrap_or(id)));
        let level_name = self.compiled.ontology.levels.get(need.level).cloned().unwrap_or_default();
        let text = said["text"].as_str().unwrap_or_default();
        let chunks: Vec<Value> = text
            .chars()
            .collect::<Vec<_>>()
            .chunks(900)
            .enumerate()
            .map(|(i, c)| json!({ "chunk_index": i, "page": 1, "text": c.iter().collect::<String>() }))
            .filter(|c| !c["text"].as_str().unwrap_or_default().trim().is_empty())
            .collect();
        self.keep_document(
            call,
            &json!({
                "id": doc_id,
                "source": FINALIZED,
                "filename": file_name,
                "mime_type": "application/pdf",
                "title": if title.is_empty() { file_name.clone() } else { title.clone() },
                "sha256": pdf_sha,
                "page_count": said["page_count"],
                "byte_size": bytes.len(),
                "level": level_name,
                "compartments": need.compartments.iter().collect::<Vec<_>>(),
                "chunks": chunks,
                "links": [{ "object": object, "role": FINALIZED }],
                "metadata": { "finalized_by": call.actor.id, "frozen_sha256": frozen_sha, "einvoice": said.get("einvoice") },
            }),
            false,
        )?;
        self.client.execute("INSERT INTO sepia.attachment_files (document_id, bytes) VALUES ($1, $2)", &[&doc_id, &bytes])?;
        self.client.execute(
            "INSERT INTO sepia.frozen_records (object_type, object_id, number, frozen_at, frozen_by, run_id, frozen_sha256, snapshot, document_id, document_sha256)
             VALUES ($1, $2, $3, $4::text::timestamptz, $5, $6, $7, $8, $9, $10)",
            &[&ty, &id, &number, &frozen_at, &call.actor.id, &run, &frozen_sha, &doc, &doc_id, &pdf_sha],
        )?;
        for (part_type, part_id) in &parts {
            self.client.execute(
                "INSERT INTO sepia.frozen_records (object_type, object_id, part_of_type, part_of_id, number, frozen_at, frozen_by, run_id, frozen_sha256)
                 VALUES ($1, $2, $3, $4, $5, $6::text::timestamptz, $7, $8, $9)",
                &[part_type, part_id, &ty, &id, &number, &frozen_at, &call.actor.id, &run, &frozen_sha],
            )?;
        }
        let filing = if spec.file { self.file_to_drive(call, &doc_id, ty, id, &file_name)? } else { Value::Null };
        call.records.push(format!("Document/{doc_id}"));
        Ok(Some(json!({
            "number": number,
            "frozen_at": frozen_at,
            "frozen_sha256": frozen_sha,
            "document": format!("Document/{doc_id}"),
            "file_name": file_name,
            "document_sha256": pdf_sha,
            "level": level_name,
            "parts": parts.len(),
            "einvoice": said.get("einvoice"),
            "filing": filing,
        })))
    }

    pub(super) fn refusal_of(&self, problem: sepia_actions::Problem) -> Refusal {
        match problem {
            sepia_actions::Problem::Store(error) => Refusal::from(error),
            sepia_actions::Problem::Refused { code, message, fix, .. } => Refusal::new(&code, message, fix),
        }
    }

    /// Whether a record is finalized, and with what, as far as the actor may know: when, its number if they may read
    /// it, and its document and hash only if they may read the document. A record they can't read is refused as one
    /// that isn't there.
    pub(super) fn finalized(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let object = format!("{ty}/{id}");
        call.records.push(object.clone());
        let rows = self.rows(
            "SELECT f.number, to_char(f.frozen_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'), f.frozen_sha256, f.document_id, f.document_sha256, f.part_of_type, f.part_of_id, d.level, d.compartments
             FROM sepia.frozen_records f LEFT JOIN sepia.documents d ON d.id = f.document_id
             WHERE f.object_type = $1 AND f.object_id = $2",
            &[&ty, &id],
        )?;
        let spec = self.document_spec(ty)?.map(|(s, _)| s);
        let Some(row) = rows.first() else {
            return Ok(json!({ "object": object, "frozen": false, "finalizes": spec.map(|s| s.finalize) }));
        };
        let mut out = json!({ "object": object, "frozen": true, "frozen_at": row.get::<_, String>(1) });
        if let (Some(pt), Some(pid)) = (row.get::<_, Option<String>>(5), row.get::<_, Option<String>>(6)) {
            // A line may be read by someone who may not read what it's part of, who isn't told which that is.
            let whole = format!("{pt}/{pid}");
            if self.visible(call, &whole).is_ok() {
                call.records.push(whole.clone());
                out["part_of"] = json!(whole);
            } else {
                call.withheld.push(format!("{object}#part_of"));
                out["part_of"] = withheld();
            }
            return Ok(out);
        }
        let number_readable = spec.as_ref().and_then(|s| s.number.as_ref()).is_some_and(|p| call.actor.clearance.covers(&self.checker.member_need(ty, p)));
        if number_readable {
            out["number"] = json!(row.get::<_, Option<String>>(0));
        }
        out["corrections"] = json!(spec.map(|s| s.corrections).unwrap_or_default());
        if let (Some(doc), Some(level), Some(compartments)) = (row.get::<_, Option<String>>(3), row.get::<_, Option<i32>>(7), row.get::<_, Option<Vec<String>>>(8))
            && self.document_visible_links(call, &doc, level, &compartments)?.is_some()
        {
            out["document"] = json!(format!("Document/{doc}"));
            out["frozen_sha256"] = json!(row.get::<_, String>(2));
            out["document_sha256"] = json!(row.get::<_, Option<String>>(4));
            call.records.push(format!("Document/{doc}"));
        }
        Ok(out)
    }

    /// An installed app's export (`exports` in its app.yaml), such as an accountant's CSV: the records of its type
    /// finalized from `from` to `to`, as they were frozen, rendered by its template. Only a record whose document the
    /// actor may read goes in, and nothing says how many didn't, so it's the export as they see it, as every export is.
    pub(super) fn document_export(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let name = string_arg(args, "export")?;
        let apps = self.installed_apps()?;
        let unknown = || Refusal::new("unknown_export", format!("There's no export `{name}` that you can make."), "Use `apps` to see the exports of the apps installed.");
        let export = sepia_schema::documents::exports(&apps).into_iter().find(|x| x.name == name && optional_string(args, "app").is_none_or(|a| a == x.app)).ok_or_else(unknown)?;
        if !self.can_read_type(call.actor, &export.ty) {
            return Err(unknown());
        }
        let day = |key: &str| -> Result<String, Refusal> {
            let given = string_arg(args, key)?;
            let ok = given.len() == 10 && given.chars().enumerate().all(|(i, c)| if i == 4 || i == 7 { c == '-' } else { c.is_ascii_digit() });
            if ok { Ok(given.to_string()) } else { Err(Refusal::new("bad_date", format!("`{key}` isn't a day."), "Give it as YYYY-MM-DD.")) }
        };
        let (from, to) = (day("from")?, day("to")?);
        let rows = self.rows(
            "SELECT f.object_id, f.snapshot, f.document_id, d.level, d.compartments
             FROM sepia.frozen_records f JOIN sepia.documents d ON d.id = f.document_id
             WHERE f.object_type = $1 AND f.part_of_id IS NULL AND f.snapshot IS NOT NULL
               AND f.frozen_at >= $2::text::date AND f.frozen_at < $3::text::date + 1
             ORDER BY f.frozen_at, f.object_id
             LIMIT $4",
            &[&export.ty, &from, &to, &MOST_EXPORTED],
        )?;
        let mut records = Vec::new();
        for row in rows {
            let (id, snapshot, doc, level, compartments): (String, Value, String, i32, Vec<String>) = (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4));
            // Its record has to be one the actor may read now, and its document too.
            if self.visible(call, &format!("{}/{id}", export.ty)).is_err() || self.document_visible_links(call, &doc, level, &compartments)?.is_none() {
                continue;
            }
            call.records.push(format!("{}/{id}", export.ty));
            records.push(snapshot);
        }
        let template = sepia_schema::documents::template(&apps, &export.app, &export.template).ok_or_else(unknown)?.to_string();
        let created: String = self.rows("SELECT to_char(now() AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')", &[])?[0].get(0);
        let format = export.template.rsplit_once('.').map(|(_, e)| e.to_string()).unwrap_or_else(|| "txt".to_string());
        let request = json!({
            "kind": "text",
            "format": format,
            "template": template,
            "context": { "records": records, "firm": self.firm_profile()?, "period": { "from": from, "to": to }, "created": created },
        });
        let (said, _) = self.render(&request)?;
        let file_name = export.file_name.clone().unwrap_or_else(|| export.template.clone());
        let mime = match format.as_str() {
            "csv" => "text/csv",
            "xml" => "application/xml",
            "html" => "text/html",
            _ => "text/plain",
        };
        Ok(json!({
            "export": export.name,
            "label": export.label,
            "file_name": file_name,
            "mime_type": mime,
            "count": records.len(),
            "from": from,
            "to": to,
            "as_seen_by": call.actor.id,
            "text": said["text"],
        }))
    }
}

fn holds_what_you_cant_read() -> Refusal {
    Refusal::new(
        "not_cleared",
        "This document would show values you can't read, so you can't finalize it.",
        "Ask someone cleared for everything on it, such as its prices, to finalize it.",
    )
}

/// Raises what a document needs to cover what one more of its parts needs.
fn widen(need: &mut Need, more: &Need) {
    need.level = need.level.max(more.level);
    need.compartments.extend(more.compartments.iter().cloned());
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("finalized", |e, c, a| e.finalized(c, a)),
    Tool::unlisted("document_export", |e, c, a| e.document_export(c, a)),
];
