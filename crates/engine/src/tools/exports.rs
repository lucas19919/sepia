//! Saved work for readers who never open Sepia: a board exported as the person exporting
//! reads it, a board's weekly digest, a board embedded in another page, and a dossier exported. Each is `export`, or
//! changes made through `digest`, `embed` and `share`, so it's one mechanism with lists and investigations.
//!
//! - **A board's export** (`export` with `board`) runs every widget again as the person exporting, at their clearance,
//!   through the same one rule a board does (`dashboards::withheld`): a widget withheld from them on the board is
//!   withheld in the export, and isn't run. What comes back says whose view it is, and the call is on the record. The
//!   app's printable page saves it as a PDF, as the case report does.
//! - **A board's digest** (`digest`) is a person who gets it each week. The mail round reads the board as each of them,
//!   through `export`, never as whoever set it up, so each gets their own numbers (see `mail::run_once`). Its owner may
//!   send it to anyone the board is shared with, and anyone may get one of a board they may open, or stop their own.
//! - **An embed** (`embed`) is a link with a secret, made by a board's owner for a level no higher than their own. The
//!   embed's route checks the secret and opens the board through `export` as whoever is signed in to Sepia in that
//!   browser, or, with nobody signed in, as the embed's own account: cleared for that level and no compartments, and
//!   only reading. The host page never says who's looking, because it could say anyone.
//! - **A dossier's export** (`export` with `object`) is the record read as the person exporting, every part of it, as
//!   the dossier reads it. A dossier is shared through `share` with `object`, as its address, so whoever opens it reads
//!   it again at their own clearance, as a shared list is.

use super::explore::people_only;
use super::*;
use crate::actors::Actor;
use crate::dashboards::{self, Written};
use sha2::{Digest, Sha256};

/// How long one widget's read may take in an export, as on a board.
const WIDGET_SECONDS: u64 = 20;

fn no_such_board() -> Refusal {
    Refusal::new("not_found", "There's no such board, or it isn't shared with you.", "Check the board's number with whoever shared it.")
}

fn board_id(args: &Value) -> Result<i64, Refusal> {
    args.get("board")
        .and_then(|b| b.as_i64().or_else(|| b.as_str().and_then(|s| s.parse().ok())))
        .ok_or_else(|| Refusal::new("missing_argument", "Say which board, with `board`, by its id.", "Give the board's id, as its address in Analyse shows it."))
}

/// The hash an embed's secret is kept as.
pub fn embed_hash(secret: &str) -> String {
    Sha256::digest(secret.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn new_secret() -> Result<String, Refusal> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|_| Refusal::new("failed", "A secret for the embed couldn't be made.", "Try again in a minute."))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// A board as it's stored, before anyone reads it.
struct Board {
    id: i64,
    title: String,
    home: bool,
    about_type: Option<String>,
    owner: String,
    writer_level: i32,
    writer_compartments: Vec<String>,
}

impl<'a> Engine<'a> {
    /// A board this call may open: a person's own or one shared with them, or the one board an embed was made for when
    /// the embed's route opened it. `home` is the person's home board, if they have one.
    fn openable_board(&mut self, call: &Call<'_>, args: &Value) -> Result<Board, Refusal> {
        let asked_home = args["board"].as_str() == Some("home");
        let through_embed = self.through().and_then(|t| t.strip_prefix("embed:")).and_then(|n| n.parse::<i64>().ok());
        let id = match (asked_home, through_embed) {
            (true, None) => {
                people_only(call)?;
                let home = self.rows("SELECT id FROM sepia.dashboards WHERE owner = $1 AND is_home", &[&call.actor.id])?;
                home.first().map(|r| r.get::<_, i64>(0)).ok_or_else(no_such_board)?
            }
            _ => board_id(args)?,
        };
        let may = match through_embed {
            // The route checked the embed's secret before it set this. The account an embed reads as with nobody signed
            // in is that embed's own, and opens nothing else.
            Some(embed) => {
                let ours = call.actor.kind == "person" && call.actor.via.is_none() || call.actor.id == format!("embed:{embed}");
                ours && !self.rows("SELECT 1 FROM sepia.embeds WHERE id = $1 AND board_id = $2 AND stopped_at IS NULL", &[&embed, &id])?.is_empty()
            }
            None => {
                people_only(call)?;
                !self
                    .rows(&format!("SELECT 1 FROM sepia.dashboards d WHERE d.id = $1 AND (d.owner = $2 OR {})", dashboards::shared_with(2)), &[&id, &call.actor.id])?
                    .is_empty()
            }
        };
        if !may {
            return Err(no_such_board());
        }
        let rows = self.rows("SELECT id, title, is_home, about_type, owner, writer_level, writer_compartments FROM sepia.dashboards WHERE id = $1", &[&id])?;
        let r = rows.first().ok_or_else(no_such_board)?;
        let owner: String = r.get(4);
        let (writer_level, writer_compartments) = dashboards::stamp(&mut self.client, &self.compiled.ontology.levels, &owner, r.get(5), r.get(6));
        Ok(Board { id: r.get(0), title: r.get(1), home: r.get(2), about_type: r.get(3), owner, writer_level, writer_compartments })
    }

    /// A board exported as this call's actor reads it: every widget run again now at their clearance, or withheld as
    /// the board withholds it, with the board's title as they may read it and whose view it is. On a board about a type,
    /// `about` is the record it's opened on.
    pub(super) fn board_export(&mut self, call: &mut Call<'_>, args: &Value, view: Value) -> Result<Value, Refusal> {
        let board = self.openable_board(call, args)?;
        let mut about_record = Value::Null;
        let about = match (&board.about_type, optional_string(args, "about")) {
            (Some(ty), Some(object)) => {
                if object.split_once('/').map(|(t, _)| t) != Some(ty.as_str()) {
                    return Err(Refusal::new("wrong_type", "This board isn't about that kind of record.", "Give a record of the type the board is about."));
                }
                let (t, id) = self.visible(call, object)?;
                let (t, id) = (t.to_string(), id);
                let title = self.title_of(call, &t, &id)?;
                let object = format!("{t}/{id}");
                about_record = json!({ "object": object, "title": title });
                Some(object)
            }
            _ => None,
        };
        let widgets = self.rows(
            "SELECT id, title, kind, source, wide, width, writer_level, writer_compartments FROM sepia.widgets WHERE dashboard_id = $1 ORDER BY position, id",
            &[&board.id],
        )?;
        // One widget's read that's too slow or fails is said on that widget, and the rest still run.
        self.client.batch_execute(&format!("SET LOCAL statement_timeout = '{WIDGET_SECONDS}s'"))?;
        let mut charts = Vec::new();
        for row in widgets {
            let (widget, kind, source): (i64, String, Value) = (row.get(0), row.get(2), row.get(3));
            let (writer_level, compartments) = dashboards::stamp(&mut self.client, &self.compiled.ontology.levels, &board.owner, row.get(6), row.get(7));
            let width = row.get::<_, Option<i32>>(5).unwrap_or(if row.get::<_, bool>(4) { 12 } else { dashboards::default_width(&kind) });
            let written = Written { writer_level, writer_compartments: &compartments, kind: &kind, source: &source };
            if dashboards::withheld(self, call.actor, &written) {
                call.withheld.push(format!("widget/{widget}"));
                charts.push(json!({ "id": widget, "kind": kind, "width": width, "withheld": true, "title": dashboards::WITHHELD_TITLE }));
                continue;
            }
            let title = dashboards::shown_title(call.actor, &written, row.get::<_, String>(1));
            let cleared = dashboards::sees_title(call.actor, writer_level, &compartments);
            let sent = if cleared { source.clone() } else { json!({ "tool": source["tool"], "args": source["args"] }) };
            let result = self.widget_result(call, &kind, &source, about.as_deref())?;
            charts.push(json!({ "id": widget, "title": title, "kind": kind, "source": sent, "width": width, "result": result }));
        }
        // Nobody signed in isn't told whose board it is, which would name an account of the firm's.
        let anonymous = call.actor.kind == dashboards::EMBED;
        let title = match (anonymous, dashboards::sees_title(call.actor, board.writer_level, &board.writer_compartments)) {
            (true, false) => "A board from Sepia".to_string(),
            _ => dashboards::board_title(call.actor, &board.owner, board.writer_level, &board.writer_compartments, board.title),
        };
        let about_type = board.about_type.as_deref().filter(|ty| self.can_read_type(call.actor, ty));
        Ok(json!({
            "kind": "board",
            "board": board.id,
            "title": if board.home && board.owner == call.actor.id { "Your board".to_string() } else { title },
            "owner": if anonymous { Value::Null } else { json!(board.owner) },
            "about_type": about_type,
            "about": about_record,
            "charts": charts,
            "view": view,
        }))
    }

    /// One widget's read, run inside this call. A read that fails or is too slow is rolled back on its own, so it says
    /// why on its widget and leaves the rest of the export to run.
    fn widget_result(&mut self, call: &mut Call<'_>, kind: &str, source: &Value, about: Option<&str>) -> Result<Value, Refusal> {
        if kind == "heading" {
            return Ok(json!({}));
        }
        let tool = source["tool"].as_str().unwrap_or_default().to_string();
        if !dashboards::READS.contains(&tool.as_str()) {
            return Ok(json!({ "error": "not_a_read", "message": "This widget isn't a read." }));
        }
        let args = match about {
            Some(object) => dashboards::with_record(&source["args"], object),
            None if dashboards::mentions_record(&source["args"]) => {
                return Ok(json!({ "error": "needs_record", "message": "Open this board on a record to see this." }));
            }
            None => source["args"].clone(),
        };
        self.client.batch_execute("SAVEPOINT widget")?;
        match self.run_tool(call, &tool, &args) {
            Ok(result) => {
                self.client.batch_execute("RELEASE SAVEPOINT widget")?;
                Ok(result)
            }
            Err(refusal) => {
                self.client.batch_execute("ROLLBACK TO SAVEPOINT widget")?;
                Ok(json!({ "error": refusal.code, "message": refusal.message }))
            }
        }
    }

    /// A dossier exported as the person exporting reads it: the record with every part, as of `as_of` if given, and
    /// whose view it is. A record they can't read is refused the same way as one that doesn't exist.
    pub(super) fn dossier_export(&mut self, call: &mut Call<'_>, args: &Value, view: Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let mut asked = json!({ "object": args["object"] });
        if let Some(at) = args.get("as_of").filter(|a| !a.is_null()) {
            asked["as_of"] = at.clone();
        }
        let mut read = self.read_object(call, &asked)?;
        read["kind"] = json!("dossier");
        read["view"] = view;
        Ok(read)
    }

    /// Who gets a board's weekly digest. `person` gets it, or stops getting it with `remove` and the digest's id. A
    /// person may get one of any board they may open, and stop their own. A board's owner may send it to anyone it's
    /// shared with, and stop anyone's. Each is read as its own person each week, never as whoever set it up.
    pub(super) fn digest(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let board = self.openable_board(call, args)?;
        let actor = call.actor.id.clone();
        let mine = board.owner == actor;
        if let Some(digest) = args["remove"].as_i64() {
            let removed = self.client.execute("DELETE FROM sepia.digests WHERE id = $1 AND kind = 'board' AND item = $2 AND ($3 OR person = $4)", &[&digest, &board.id, &mine, &actor])?;
            if removed == 0 {
                return Err(Refusal::new("not_found", "There's no such digest of this board that you may stop.", "A digest is stopped by the person who gets it, or by the board's owner."));
            }
        } else {
            let person = args["person"].as_str().map(str::trim).filter(|p| !p.is_empty()).unwrap_or(&actor).to_string();
            if person != actor {
                if !mine {
                    return Err(Refusal::new("not_yours", "Only a board's owner sends its digest to someone else.", "Ask them to get it themselves, from the board."));
                }
                let shared = self.rows(
                    "SELECT 1 FROM sepia.actors a WHERE a.id = $2 AND a.kind = 'person' AND a.disabled_at IS NULL AND EXISTS (
                        SELECT 1 FROM sepia.shares s WHERE s.kind = 'board' AND s.item = $1
                        AND (s.person = $2 OR s.team_id IN (SELECT team_id FROM sepia.team_members WHERE person = $2)))",
                    &[&board.id, &person],
                )?;
                if shared.is_empty() {
                    return Err(Refusal::new("not_shared", "A board's digest only goes to someone it's shared with.", "Share the board with them first, then send them its digest."));
                }
            }
            let already = self.rows("SELECT 1 FROM sepia.digests WHERE kind = 'board' AND item = $1 AND person = $2", &[&board.id, &person])?;
            if already.is_empty() {
                self.client.execute("INSERT INTO sepia.digests (kind, item, person, set_by) VALUES ('board', $1, $2, $3)", &[&board.id, &person, &actor])?;
            }
        }
        let mail = crate::mail::config(&mut self.client).is_some();
        let addressed = self.rows(
            "SELECT d.person FROM sepia.digests d JOIN sepia.mail_people p ON p.person = d.person WHERE d.kind = 'board' AND d.item = $1",
            &[&board.id],
        )?;
        let addressed: Vec<String> = addressed.iter().map(|r| r.get(0)).collect();
        let rows = self.rows(
            "SELECT id, person, set_by, set_at::text FROM sepia.digests WHERE kind = 'board' AND item = $1 AND ($2 OR person = $3) ORDER BY id",
            &[&board.id, &mine, &actor],
        )?;
        let digests: Vec<Value> = rows
            .iter()
            .map(|r| {
                let person: String = r.get(1);
                json!({ "id": r.get::<_, i64>(0), "has_address": addressed.contains(&person), "person": person, "set_by": r.get::<_, String>(2), "set_at": r.get::<_, String>(3) })
            })
            .collect();
        Ok(json!({ "board": board.id, "digests": digests, "mail_set_up": mail }))
    }

    /// Makes an embed of one of the person's own boards, for a level no higher than theirs, the lowest if none is given,
    /// or stops one with `stop` and its id. The secret is shown only here, once, inside the embed's address.
    pub(super) fn embed(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let board = self.openable_board(call, args)?;
        if board.owner != call.actor.id || board.home {
            return Err(Refusal::new("not_yours", "Only a board's owner embeds it, and never their home board.", "Make your own board, or ask its owner."));
        }
        if let Some(embed) = args["stop"].as_i64() {
            let stopped = self.client.execute("UPDATE sepia.embeds SET stopped_at = now() WHERE id = $1 AND board_id = $2 AND stopped_at IS NULL", &[&embed, &board.id])?;
            if stopped == 0 {
                return Err(Refusal::new("not_found", "There's no such embed of this board working now.", "The board lists the embeds that still work."));
            }
            return Ok(json!({ "board": board.id, "stopped": embed }));
        }
        let levels = self.compiled.ontology.levels.clone();
        let level = match args["level"].as_str() {
            None => 0,
            Some(name) => levels
                .iter()
                .position(|l| l == name)
                .ok_or_else(|| Refusal::new("bad_level", format!("`{name}` isn't a level."), format!("The levels are {}.", levels.join(", "))))?,
        };
        if level > call.actor.clearance.level {
            return Err(Refusal::new("above_you", "An embed can't be made for a level above your own.", "Make it for your level or a lower one."));
        }
        let secret = new_secret()?;
        let row = self.client.query_one(
            "INSERT INTO sepia.embeds (board_id, token_hash, level, made_by) VALUES ($1, $2, $3, $4) RETURNING id",
            &[&board.id, &embed_hash(&secret), &(level as i32), &call.actor.id],
        )?;
        let id: i64 = row.get(0);
        Ok(json!({ "board": board.id, "embed": id, "level": levels[level], "path": format!("/embed/{secret}"), "shown_once": true }))
    }

    /// The dossiers shared with a person, each read again at their clearance: one about a record they can't read is
    /// left out, and not counted.
    pub(super) fn shared_dossiers(&mut self, call: &mut Call<'_>) -> Result<Vec<Value>, Refusal> {
        let actor = call.actor.id.clone();
        let rows = self.rows(
            "SELECT DISTINCT ON (s.object) s.object, s.shared_by, s.shared_at::text FROM sepia.shares s
             WHERE s.kind = 'dossier' AND s.object IS NOT NULL AND s.shared_by <> $1
               AND (s.person = $1 OR s.team_id IN (SELECT team_id FROM sepia.team_members WHERE person = $1))
             ORDER BY s.object, s.shared_at DESC",
            &[&actor],
        )?;
        let mut out = Vec::new();
        for r in rows {
            let object: String = r.get(0);
            let Ok((ty, id)) = self.visible(call, &object) else { continue };
            let ty = ty.to_string();
            let title = self.title_of(call, &ty, &id)?;
            out.push(json!({ "object": format!("{ty}/{id}"), "type": ty, "title": title, "shared_by": r.get::<_, String>(1), "at": r.get::<_, String>(2) }));
        }
        out.sort_by(|a, b| b["at"].as_str().cmp(&a["at"].as_str()));
        Ok(out)
    }
}

/// The embed a secret opens, if it still works: its id, its board and the level it reads at. That's the lower of the
/// level it was made for and its maker's clearance now, so an embed never reads above whoever made it, and it stops
/// working once its maker is disabled.
pub fn embed_for(client: &mut postgres::Client, ont: &sepia_ontology::model::Ontology, secret: &str) -> Option<(i64, i64, i32)> {
    if secret.is_empty() || secret.len() > 128 || !secret.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let row = client
        .query_opt("SELECT id, board_id, level, made_by FROM sepia.embeds WHERE token_hash = $1 AND stopped_at IS NULL", &[&embed_hash(secret)])
        .ok()
        .flatten()?;
    let made_by: String = row.get(3);
    let maker = crate::actors::current(client, ont, &made_by).ok()?;
    if maker.kind != "person" {
        return None;
    }
    let level: i32 = row.get(2);
    let now = i32::try_from(maker.clearance.level).unwrap_or(i32::MAX);
    Some((row.get(0), row.get(1), level.min(now)))
}

/// The account an embed reads as with nobody signed in: cleared for the level it was made for and no compartments.
pub fn embed_reader(embed: i64, level: i32, levels: usize) -> Actor {
    let level = (level.max(0) as usize).min(levels.saturating_sub(1));
    Actor {
        id: format!("embed:{embed}"),
        kind: dashboards::EMBED.to_string(),
        works_for: None,
        via: None,
        clearance: sepia_ontology::check::Need { level, compartments: Default::default() },
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("digest", |e, c, a| e.digest(c, a)),
    Tool::unlisted("embed", |e, c, a| e.embed(c, a)),
];
