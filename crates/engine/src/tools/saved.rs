//! Saved work: what a person keeps, shares and exports, done one way for everything saved. Lists are kept here, with
//! `sepia.shares` and `sepia.pins`. A board is shared through the same `share` with `board`, its shares kept in
//! `sepia.shares` with kind `board`, and its charts exported through the same `export`. An investigation is another
//! kind, kept in `cases`, shared through the same `share` with `investigation` and exported by `export` as its case
//! report. A dossier is shared through the same `share` with `object`, and exported by `export` with `object`. A
//! board is exported whole by `export` with `board`, gets a weekly digest through `digest`, and is embedded through
//! `embed` (see `exports`).
//!
//! - A saved thing is kept as its question, never as what it gave, so whoever opens it reads it again through the
//!   guard at their own clearance. Sharing sends the question, not its rows.
//! - Its title is words its writer typed, so it shows as written only to a holder cleared for whoever wrote it, as a
//!   board's does. Anyone else is shown who it's from, which says nothing the writer saw.
//! - Its conditions show as written. A condition on something the holder can't read would show them what it says, so
//!   to them the whole thing is withheld: they see that it's there and whose it is, and nothing of what it asks.
//! - An export runs as the person exporting, says whose view it is and at what clearance, and is on the record, as
//!   every call is.
//! - Keeping, sharing, pinning and forgetting each change something, so they're calls that commit with their line in
//!   the audit log, and a model working for a person can't make them.

use super::explore::{people_only, set_definition};
use super::*;
use crate::actors::Actor;

const LONGEST_TITLE: usize = 120;
/// The most rows one export holds. A bigger list is exported in parts, narrowed.
const MOST_EXPORTED: i64 = 5_000;

/// The parts of a `query` a list keeps. Paging isn't one of them. `ui` is how the app built its conditions.
const KEPT: [&str; 10] = ["type", "fields", "filter", "sort", "descending", "via", "flagged", "text", "ids", "ui"];

fn no_such_list() -> Refusal {
    Refusal::new("not_found", "There's no such list, or it isn't shared with you.", "Use `lists` to see the lists you may open.")
}

fn list_id(args: &Value) -> Result<i64, Refusal> {
    args.get("list").and_then(Value::as_i64).ok_or_else(|| Refusal::new("missing_argument", "Say which list, with `list`.", "Give the list's id, from `lists`."))
}

/// One list as a person may see it, before it's checked against their clearance.
struct Stored {
    id: i64,
    title: String,
    /// Whose clearance the title is read at, stamped as a board's is.
    writer_level: i32,
    writer_compartments: Vec<String>,
    ty: String,
    spec: Value,
    owner: String,
    mine: bool,
    pinned: bool,
}

impl<'a> Engine<'a> {
    /// Whether a list's question asks about something this person can't read: its type, a condition, its sort, a flag
    /// rule, or a link it was followed along or a condition on the way. If so, it's withheld from them as a whole,
    /// because its conditions are shown as written.
    pub(crate) fn question_withheld(&self, actor: &Actor, spec: &Value) -> bool {
        let Some(ty) = spec["type"].as_str() else { return true };
        if !self.can_read_type(actor, ty) {
            return true;
        }
        let uses_hidden = |ty: &str, expression: Option<&str>| match expression.filter(|e| !e.trim().is_empty()) {
            None => false,
            Some(expression) => self.check(ty, expression).map(|c| !self.covers(actor, ty, &c.reads)).unwrap_or(true),
        };
        let rule_hidden = |ty: &str, rule: Option<&str>| match rule {
            None => false,
            Some(rule) => self.object_type(ty).and_then(|t| t.rules.get(rule)).is_none() || !actor.clearance.covers(&self.checker.member_need(ty, rule)),
        };
        if uses_hidden(ty, spec["filter"].as_str()) || uses_hidden(ty, spec["sort"].as_str()) || rule_hidden(ty, spec["flagged"].as_str()) {
            return true;
        }
        // The conditions as the app built them name their columns, which must be readable too.
        for row in spec["ui"]["rows"].as_array().into_iter().flatten() {
            if uses_hidden(ty, row["path"].as_str()) || row["path"].as_str().is_none() {
                return true;
            }
        }
        let mut via = spec.get("via").filter(|v| v.is_object());
        while let Some(hop) = via {
            let Some(from) = hop["type"].as_str() else { return true };
            let Some(link) = hop["link"].as_str() else { return true };
            if !self.can_read_type(actor, from) || !actor.clearance.covers(&self.checker.member_need(from, link)) {
                return true;
            }
            if uses_hidden(from, hop["filter"].as_str()) || rule_hidden(from, hop["flagged"].as_str()) {
                return true;
            }
            via = hop.get("via").filter(|v| v.is_object());
        }
        false
    }

    /// Whether a list's conditions name a record this person can't read, as a condition made by clicking how a link's
    /// values spread does, `supplier == record("Supplier/erp:2")`. Its conditions show as written, so to them it's
    /// withheld, the same as a condition on a property they can't read.
    pub(super) fn names_hidden_record(&mut self, call: &Call<'_>, spec: &Value) -> Result<bool, Refusal> {
        let mut named: Vec<String> = Vec::new();
        let mut add_from = |text: &str| {
            let mut rest = text;
            while let Some(at) = rest.find("record(\"") {
                let after = &rest[at + "record(\"".len()..];
                let Some(end) = after.find('"') else { break };
                named.push(after[..end].to_string());
                rest = &after[end..];
            }
        };
        let mut step = Some(spec);
        while let Some(hop) = step {
            add_from(hop["filter"].as_str().unwrap_or_default());
            step = hop.get("via").filter(|v| v.is_object());
        }
        add_from(spec["ui"]["cel"].as_str().unwrap_or_default());
        for row in spec["ui"]["rows"].as_array().into_iter().flatten() {
            if row["op"] == "is" {
                named.extend(row["value"].as_str().map(str::to_string));
            }
        }
        let level = call.actor.clearance.level as i32;
        for object in named {
            let Some((ty, id)) = object.split_once('/') else { return Ok(true) };
            if !self.can_read_type(call.actor, ty) {
                return Ok(true);
            }
            if self.rows(&format!("SELECT 1 FROM {} WHERE _id = $1 AND _level <= $2", table(ty)), &[&id, &level])?.is_empty() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Only the ids among `ids` of records of `ty` this person may read, in their order. A hidden one is dropped
    /// silently, so it looks exactly like one that's gone.
    fn readable_ids(&mut self, call: &Call<'_>, ty: &str, ids: &[Value]) -> Result<Vec<Value>, Refusal> {
        let asked: Vec<String> = ids.iter().filter_map(Value::as_str).map(str::to_string).collect();
        if asked.is_empty() || !self.can_read_type(call.actor, ty) {
            return Ok(Vec::new());
        }
        let level = call.actor.clearance.level as i32;
        let found: std::collections::HashSet<String> =
            self.rows(&format!("SELECT _id FROM {} WHERE _id = ANY($1) AND _level <= $2", table(ty)), &[&asked, &level])?.iter().map(|r| r.get(0)).collect();
        Ok(asked.into_iter().filter(|id| found.contains(id)).map(Value::String).collect())
    }

    /// A list's question as someone other than its owner may see it: every record it names by id, at the top and at
    /// each link it was followed along, cut down to those they may read. Otherwise the ids of records above them would
    /// show that those records exist, and how many of the list's records they can't see.
    fn without_hidden_ids(&mut self, call: &Call<'_>, query: &mut Value) -> Result<(), Refusal> {
        let ty = query["type"].as_str().unwrap_or_default().to_string();
        if let Some(ids) = query.get("ids").and_then(Value::as_array).cloned() {
            query["ids"] = Value::Array(self.readable_ids(call, &ty, &ids)?);
        }
        let mut step = query.get_mut("via").filter(|v| v.is_object());
        while let Some(hop) = step {
            let from = hop["type"].as_str().unwrap_or_default().to_string();
            if let Some(ids) = hop.get("ids").and_then(Value::as_array).cloned() {
                hop["ids"] = Value::Array(self.readable_ids(call, &from, &ids)?);
            }
            step = hop.get_mut("via").filter(|v| v.is_object());
        }
        Ok(())
    }

    /// The lists a person may open: their own, and those shared with them or a team they're in.
    fn stored_lists(&mut self, actor: &str, only: Option<i64>, pinned_only: bool) -> Result<Vec<Stored>, Refusal> {
        let rows = self.rows(
            "SELECT v.id, v.title, v.type, v.spec, v.owner, v.owner = $1,
                    EXISTS (SELECT 1 FROM sepia.pins p WHERE p.actor = $1 AND p.kind = 'list' AND p.item = v.id),
                    v.writer_level, v.writer_compartments
             FROM sepia.views v
             WHERE ($2::bigint IS NULL OR v.id = $2)
               AND (v.owner = $1 OR EXISTS (
                   SELECT 1 FROM sepia.shares s WHERE s.kind = 'list' AND s.item = v.id
                   AND (s.person = $1 OR s.team_id IN (SELECT team_id FROM sepia.team_members WHERE person = $1))))
             ORDER BY v.owner <> $1, v.title, v.id",
            &[&actor, &only],
        )?;
        let levels = self.compiled.ontology.levels.clone();
        let mut out = Vec::new();
        for r in rows.iter().filter(|r| !pinned_only || r.get::<_, bool>(6)) {
            let owner: String = r.get(4);
            let (writer_level, writer_compartments) = crate::dashboards::stamp(&mut self.client, &levels, &owner, r.get(7), r.get(8));
            out.push(Stored { id: r.get(0), title: r.get(1), writer_level, writer_compartments, ty: r.get(2), spec: r.get(3), owner, mine: r.get(5), pinned: r.get(6) });
        }
        Ok(out)
    }

    /// A list as this person reads it: withheld if its question asks about what they can't read, and otherwise its
    /// question, with any column they can't read left out and counted, and, if asked, how many records it holds for
    /// them now.
    fn shown_list(&mut self, call: &mut Call<'_>, stored: &Stored, count: bool) -> Result<Value, Refusal> {
        let base = json!({ "id": stored.id, "kind": "list", "owner": stored.owner, "mine": stored.mine, "pinned": stored.pinned });
        if self.question_withheld(call.actor, &stored.spec) || (!stored.mine && self.names_hidden_record(call, &stored.spec)?) {
            call.withheld.push(format!("list/{}", stored.id));
            let mut out = base;
            out["withheld"] = json!(true);
            return Ok(out);
        }
        let mut query = stored.spec.clone();
        if !stored.mine {
            self.without_hidden_ids(call, &mut query)?;
        }
        let mut hidden_columns = 0;
        if let Some(fields) = query.get_mut("fields").and_then(Value::as_array_mut) {
            let before = fields.len();
            fields.retain(|f| f.as_str().is_some_and(|f| self.check(&stored.ty, f).is_ok_and(|c| self.covers(call.actor, &stored.ty, &c.reads))));
            hidden_columns = before - fields.len();
        }
        let mut out = base;
        out["title"] = json!(self.list_title(call, stored));
        out["type"] = json!(stored.ty);
        out["query"] = query.clone();
        if hidden_columns > 0 {
            out["columns_you_cant_read"] = json!(hidden_columns);
        }
        if count {
            let mut counting = query;
            if let Some(q) = counting.as_object_mut() {
                q.remove("ui");
                q.remove("sort");
                q.remove("descending");
            }
            counting["fields"] = json!([]);
            counting["limit"] = json!(1);
            match self.query(call, &counting) {
                Ok(read) => out["total"] = read["total"].clone(),
                // A list that doesn't run for them, such as one on records since removed, says so rather than counting.
                Err(refusal) => out["problem"] = json!(refusal.message),
            }
        }
        Ok(out)
    }

    /// A list's title for this holder: as written if they're cleared for its writer, and otherwise who it's from.
    fn list_title(&self, call: &mut Call<'_>, stored: &Stored) -> String {
        let shown = crate::dashboards::board_title(call.actor, &stored.owner, stored.writer_level, &stored.writer_compartments, stored.title.clone());
        if shown != stored.title {
            call.withheld.push(format!("list/{}.title", stored.id));
        }
        shown
    }

    /// The person's lists and the ones shared with them, each read at their clearance, with how many records each
    /// holds for them when `counts` is true. `pinned` gives only those pinned to their Home.
    pub(super) fn lists(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let actor = call.actor.id.clone();
        let stored = self.stored_lists(&actor, None, args["pinned"].as_bool().unwrap_or(false))?;
        let count = args["counts"].as_bool().unwrap_or(false);
        let lists = stored.iter().map(|s| self.shown_list(call, s, count)).collect::<Result<Vec<Value>, Refusal>>()?;
        let mut out = json!({ "lists": lists, "counts_only_what_you_may_read": true });
        // The dossiers shared with them, each read again now: one they can't read isn't there, or counted.
        if !args["pinned"].as_bool().unwrap_or(false) {
            out["dossiers"] = json!(self.shared_dossiers(call)?);
        }
        Ok(out)
    }

    /// One list, to open: its question as this person reads it, and who it's shared with if it's theirs.
    pub(super) fn open_list(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let id = list_id(args)?;
        let actor = call.actor.id.clone();
        let stored = self.stored_lists(&actor, Some(id), false)?.into_iter().next().ok_or_else(no_such_list)?;
        let mut out = self.shown_list(call, &stored, false)?;
        if stored.mine {
            let shares = self.rows("SELECT id, person, team_id, shared_at::text FROM sepia.shares WHERE kind = 'list' AND item = $1 ORDER BY id", &[&id])?;
            out["shares"] = json!(shares
                .iter()
                .map(|r| json!({ "id": r.get::<_, i64>(0), "person": r.get::<_, Option<String>>(1), "team": r.get::<_, Option<String>>(2), "at": r.get::<_, String>(3) }))
                .collect::<Vec<_>>());
        }
        Ok(out)
    }

    /// Keeps a list as its question, once it runs for the person keeping it. `pin` pins it to their Home as well.
    pub(super) fn keep(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let title = args["title"].as_str().unwrap_or_default().trim().to_string();
        if title.is_empty() || title.chars().count() > LONGEST_TITLE {
            return Err(Refusal::new("bad_title", format!("A list needs a name of at most {LONGEST_TITLE} characters."), "Give it a shorter name."));
        }
        let given = args["query"].as_object().ok_or_else(|| Refusal::new("bad_list", "A list is a query: a type, and its columns, conditions and links.", "Give `query`."))?;
        let spec: Map<String, Value> = given.iter().filter(|(k, v)| KEPT.contains(&k.as_str()) && !v.is_null()).map(|(k, v)| (k.clone(), v.clone())).collect();
        let ty = spec.get("type").and_then(Value::as_str).map(str::to_string).ok_or_else(|| Refusal::new("bad_list", "A list needs a type.", "Give the type of its records."))?;
        if spec.get("ui").is_some_and(|ui| !ui.is_object() || ui.to_string().len() > 8_000) || Value::Object(spec.clone()).to_string().len() > 16_000 {
            return Err(Refusal::new("bad_list", "This list's conditions are too long to keep.", "Keep it with fewer conditions or fewer records named by id."));
        }
        let spec = Value::Object(spec);
        let mut tried = spec.clone();
        if let Some(run) = tried.as_object_mut() {
            run.remove("ui");
        }
        tried["limit"] = json!(1);
        if let Err(refusal) = self.query(call, &tried) {
            return Err(Refusal::new("doesnt_run", format!("This list can't be kept, because it doesn't run: {}", refusal.message), refusal.fix));
        }
        let actor = call.actor.id.clone();
        let (level, compartments) = (call.actor.clearance.level as i32, call.actor.clearance.compartments.iter().cloned().collect::<Vec<String>>());
        let row = self.client.query_one(
            "INSERT INTO sepia.views (owner, title, type, spec, writer_level, writer_compartments) VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
            &[&actor, &title, &ty, &spec, &level, &compartments],
        )?;
        let id: i64 = row.get(0);
        if args["pin"].as_bool().unwrap_or(false) {
            self.client.execute("INSERT INTO sepia.pins (actor, kind, item) VALUES ($1, 'list', $2)", &[&actor, &id])?;
        }
        Ok(json!({ "id": id, "kind": "list", "title": title, "type": ty, "query": spec }))
    }

    /// Shares a list with a person or a team, or stops sharing it with `remove`. Only its owner can. What's shared is
    /// the question, so each person reads it at their own clearance. `pin` pins it to their Home too, or to the Home
    /// of everyone in the team now. A board is shared the same way, with `board`, and may be shared so it can be
    /// changed, with `can_edit`.
    pub(super) fn share(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        if let Some(board) = args.get("board").filter(|b| !b.is_null()) {
            let which = board.as_i64().map(|b| b.to_string()).or_else(|| board.as_str().map(str::to_string)).unwrap_or_default();
            // A home board is never shared, and asking for it here would make one.
            if which.parse::<i64>().is_err() {
                return Err(Refusal::new("not_found", "There's no such board, or it isn't yours.", "Give the board's id. A home board is your own."));
            }
            let actor = call.actor.clone();
            let shared = crate::dashboards::share_checked(self, &actor, &which, args);
            return match shared["error"].as_str() {
                Some(code) => Err(Refusal::new(code, shared["message"].as_str().unwrap_or("The board couldn't be shared."), "Check the board is yours, and the person or team exists.")),
                None => Ok(shared),
            };
        }
        // A dossier is shared as its record's address, by anyone who may read the record, so each person it's shared
        // with reads it again.
        let (kind, id, object) = if let Some(given) = args.get("object").filter(|o| !o.is_null()) {
            let given = given.as_str().ok_or_else(|| Refusal::new("bad_object", "`object` is a record, written as Type/id.", "Give the record's address, such as Customer/erp:1."))?;
            let (ty, record) = self.visible(call, given)?;
            ("dossier", 0_i64, Some(format!("{ty}/{record}")))
        } else {
            ("list", list_id(args)?, None)
        };
        let actor = call.actor.id.clone();
        // A dossier's shares are each sharer's own: they see and stop only those they made.
        let by: Option<String> = object.as_ref().map(|_| actor.clone());
        let mine = match kind {
            "list" => !self.rows("SELECT 1 FROM sepia.views WHERE id = $1 AND owner = $2", &[&id, &actor])?.is_empty(),
            _ => true,
        };
        if !mine {
            return Err(Refusal::new("not_found", format!("There's no such {kind}, or it isn't yours."), format!("Only whoever owns the {kind} can share it.")));
        }
        if let Some(share) = args["remove"].as_i64() {
            let removed = self.client.execute(
                "DELETE FROM sepia.shares WHERE id = $1 AND kind = $3 AND item = $2 AND object IS NOT DISTINCT FROM $4 AND ($5::text IS NULL OR shared_by = $5)",
                &[&share, &id, &kind, &object, &by],
            )?;
            if removed == 0 {
                return Err(Refusal::new("not_found", "There's no such share.", "Use `list` to see who it's shared with."));
            }
            return Ok(json!({ "removed": share }));
        }
        let person = args["person"].as_str().map(str::trim).filter(|p| !p.is_empty()).map(str::to_string);
        let team = args["team"].as_str().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
        let (found, members): (bool, Vec<String>) = match (&person, &team) {
            (Some(p), None) if *p != actor => {
                let found = !self.rows("SELECT 1 FROM sepia.actors WHERE id = $1 AND kind = 'person' AND disabled_at IS NULL", &[p])?.is_empty();
                (found, if found { vec![p.clone()] } else { Vec::new() })
            }
            (None, Some(t)) => {
                let found = !self.rows("SELECT 1 FROM sepia.teams WHERE id = $1", &[t])?.is_empty();
                let members = self.rows("SELECT person FROM sepia.team_members WHERE team_id = $1 AND person <> $2 ORDER BY person", &[t, &actor])?;
                (found, members.iter().map(|r| r.get(0)).collect())
            }
            _ => (false, Vec::new()),
        };
        // A dossier with nobody named only says who the person has shared it with, for its dialog.
        let only_listing = kind == "dossier" && person.is_none() && team.is_none();
        if !found && !only_listing {
            return Err(Refusal::new("not_found", "There's no such person or team to share with.", "Give a person's or a team's id, as Settings lists them, and not your own."));
        }
        if !only_listing {
            let already = self.rows(
                "SELECT 1 FROM sepia.shares WHERE kind = $4 AND item = $1 AND COALESCE(person, '') = COALESCE($2, '') AND COALESCE(team_id, '') = COALESCE($3, '')
                 AND object IS NOT DISTINCT FROM $5 AND ($6::text IS NULL OR shared_by = $6)",
                &[&id, &person, &team, &kind, &object, &by],
            )?;
            if already.is_empty() {
                self.client.execute(
                    "INSERT INTO sepia.shares (kind, item, person, team_id, shared_by, object) VALUES ($5, $1, $2, $3, $4, $6)",
                    &[&id, &person, &team, &actor, &kind, &object],
                )?;
            }
        }
        if let Some(object) = &object {
            call.records.push(object.clone());
        }
        if kind == "list" && args["pin"].as_bool().unwrap_or(false) {
            for member in &members {
                self.client.execute(
                    "INSERT INTO sepia.pins (actor, kind, item) SELECT $1, 'list', $2 WHERE NOT EXISTS (SELECT 1 FROM sepia.pins WHERE actor = $1 AND kind = 'list' AND item = $2)",
                    &[member, &id],
                )?;
            }
        }
        let shares = self.rows(
            "SELECT id, person, team_id FROM sepia.shares WHERE kind = $2 AND item = $1 AND object IS NOT DISTINCT FROM $3 AND ($4::text IS NULL OR shared_by = $4) ORDER BY id",
            &[&id, &kind, &object, &by],
        )?;
        let named = match &object {
            Some(object) => json!(object),
            None => json!(id),
        };
        Ok(json!({
            kind: named,
            "shares": shares.iter().map(|r| json!({ "id": r.get::<_, i64>(0), "person": r.get::<_, Option<String>>(1), "team": r.get::<_, Option<String>>(2) })).collect::<Vec<_>>(),
        }))
    }

    /// Pins a list to the person's Home, or unpins it with `pinned: false`. Any list they may open can be pinned.
    pub(super) fn pin(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let id = list_id(args)?;
        let actor = call.actor.id.clone();
        if self.stored_lists(&actor, Some(id), false)?.is_empty() {
            return Err(no_such_list());
        }
        let pinned = args["pinned"].as_bool().unwrap_or(true);
        self.client.execute("DELETE FROM sepia.pins WHERE actor = $1 AND kind = 'list' AND item = $2", &[&actor, &id])?;
        if pinned {
            self.client.execute("INSERT INTO sepia.pins (actor, kind, item) VALUES ($1, 'list', $2)", &[&actor, &id])?;
        }
        Ok(json!({ "list": id, "pinned": pinned }))
    }

    /// Forgets one of the person's own lists, with its shares and pins. Everyone it was shared with loses it.
    pub(super) fn forget(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let id = list_id(args)?;
        let actor = call.actor.id.clone();
        if self.client.execute("DELETE FROM sepia.views WHERE id = $1 AND owner = $2", &[&id, &actor])? == 0 {
            return Err(Refusal::new("not_found", "There's no such list, or it isn't yours.", "Only a list's owner can forget it."));
        }
        self.client.execute("DELETE FROM sepia.shares WHERE kind = 'list' AND item = $1", &[&id])?;
        self.client.execute("DELETE FROM sepia.pins WHERE kind = 'list' AND item = $1", &[&id])?;
        Ok(json!({ "forgotten": id }))
    }

    /// Exports saved work as the person exporting sees it: a list's rows by `list`, a set's by `query`, or one chart of
    /// a board by `widget`. It's a read like any other, run at their clearance, and on the record. What comes back says
    /// whose view it is, so the file can say so too.
    pub(super) fn export(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let stamp = self.rows("SELECT to_char(now() AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')", &[])?;
        let at: String = stamp[0].get(0);
        let level = self.compiled.ontology.levels.get(call.actor.clearance.level).cloned().unwrap_or_default();
        let compartments: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let view = json!({ "by": call.actor.id, "level": level, "compartments": compartments, "at": at, "only_what_they_may_read": true });
        if args.get("board").is_some_and(|b| !b.is_null()) {
            return self.board_export(call, args, view);
        }
        if args.get("object").is_some_and(|o| !o.is_null()) {
            return self.dossier_export(call, args, view);
        }
        if args.get("widget").is_some_and(|w| !w.is_null()) {
            let mut exported = self.export_chart(call, args)?;
            exported["kind"] = json!("chart");
            exported["view"] = view;
            return Ok(exported);
        }
        let (title, query) = if args.get("list").is_some_and(|l| !l.is_null()) {
            people_only(call)?;
            let id = list_id(args)?;
            let actor = call.actor.id.clone();
            let stored = self.stored_lists(&actor, Some(id), false)?.into_iter().next().ok_or_else(no_such_list)?;
            let shown = self.shown_list(call, &stored, false)?;
            if shown["withheld"] == true {
                return Err(Refusal::new("withheld", "This list asks about something you can't read, so it's withheld from you.", "Ask its owner to share one without that condition."));
            }
            (shown["title"].as_str().map(str::to_string), shown["query"].clone())
        } else {
            let query = args.get("query").filter(|q| q.is_object()).ok_or_else(|| Refusal::new("missing_argument", "Say what to export: `list`, `query`, `widget`, `board`, `object` or `investigation`.", "Give one of them."))?;
            (None, query.clone())
        };
        let definition = set_definition(&query)?;
        let ty = definition["type"].as_str().unwrap_or_default().to_string();
        self.readable_type(call, &ty)?;
        let t = self.object_type(&ty).expect("checked above");
        let fields = Self::fields_arg(&query, t);
        let wheres = self.set_wheres(call, &ty, &definition)?;
        let rows = self.list(
            call,
            Listing {
                ty: &ty,
                wheres,
                filter: optional_string(&definition, "filter"),
                fields: fields.clone(),
                sort: optional_string(&query, "sort"),
                descending: query["descending"].as_bool().unwrap_or(false),
                limit: MOST_EXPORTED,
                offset: 0,
            },
        )?;
        let mut out = json!({ "kind": "list", "type": ty, "columns": fields, "view": view, "total": rows["total"], "records": rows["records"] });
        if let Some(title) = title {
            out["title"] = json!(title);
        }
        if rows["total"].as_i64().unwrap_or(0) > MOST_EXPORTED {
            out["more"] = json!(true);
        }
        Ok(out)
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("lists", |e, c, a| e.lists(c, a)),
    Tool::unlisted("list", |e, c, a| e.open_list(c, a)),
    Tool::unlisted("keep", |e, c, a| e.keep(c, a)),
    Tool::unlisted("share", |e, c, a| e.share(c, a)),
    Tool::unlisted("pin", |e, c, a| e.pin(c, a)),
    Tool::unlisted("forget", |e, c, a| e.forget(c, a)),
    Tool::unlisted("export", |e, c, a| e.export(c, a)),
];
