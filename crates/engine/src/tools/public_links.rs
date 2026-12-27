//! Links for people outside: a finalized record sent for signing, and an app's request form. Nothing
//! here knows a business: an installed app's `public` says which type, action and values (see `sepia_schema::public`).
//!
//! Inside Sepia, through the guard as anyone's calls are:
//!
//! - **`public_links`** lists a record's links, each with its state, whether it was opened, when it expires, and once
//!   it's signed, its protocol: who, when, the code's address, the SHA-256 of the document as signed and the link's
//!   events. Its document's hashes only for someone who may read the document. It says too whether the reader may send
//!   one, and if not, why.
//! - **`send_for_signing`** makes a link to the record's signing page. Only someone who may read its whole frozen
//!   document and run the action signing runs sends one, since the link lets its signer do both. Sepia keeps no secret:
//!   the email waits in `sepia.public_messages` with a blank, and the outbox worker makes the secret as it sends it and
//!   keeps only its hash. **`revoke_public_link`** ends one.
//! - **`public_forms`** and **`set_public_form`** are an app's request forms, for whoever may manage Sepia.
//!
//! Outside, as the link or the form (`crate::public`): an actor cleared for exactly what its one page shows, which can
//! call only these tools, each of which reads only its own record or form, whatever it's asked.
//!
//! - **`public_page`** is the signing page: the values its app's `shows` names, as they were frozen, and who it's for.
//!   **`public_document`** is its frozen PDF, or the signed one just after signing.
//! - **`public_send_code`** asks the outbox to email a six-digit code, at most one a minute and ten in all, and the old
//!   code stops working. **`public_confirm`** checks one: five wrong tries lock the link.
//! - **`public_sign`** takes the typed full name, once the code is confirmed, runs the app's action on the record as
//!   the link, adds the protocol page to the frozen PDF, keeps that on the record and files it, and emails it.
//! - **`public_form`** and **`public_request`** are a request form and a request, which runs the form's action as the
//!   form with what was typed, and says nothing back about what it made.
//!
//! Expired, revoked, never-sent and mistyped links all answer the same `not_found`, which names nothing.

use super::*;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use sepia_actions::{Acting, Target};
use sepia_ontology::check::Need;
use sepia_schema::public::Page;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

/// How long a link may stay open, in days, as Send for signing offers.
pub const DAYS: [i64; 3] = [7, 14, 30];
/// How many wrong codes lock a link.
pub const MOST_WRONG: i32 = 5;
/// How many codes one link may send.
const MOST_CODES: i32 = 10;
/// How long a code works, and a confirmed code lets its signer sign, in minutes.
const CODE_MINUTES: i32 = 15;
const CONFIRMED_MINUTES: i32 = 30;
/// How long the signed page and its PDF still open after signing, in minutes.
const SIGNED_MINUTES: i32 = 30;
/// The blanks the outbox worker fills with a link's secret address and a code.
pub const LINK_BLANK: &str = "[[sepia:link]]";
pub const CODE_BLANK: &str = "[[sepia:code]]";
/// The longest message a sender writes, and the longest value a request form takes.
const LONGEST_MESSAGE: usize = 2000;
const LONGEST_VALUE: usize = 2000;

fn stamp(column: &str) -> String {
    format!("to_char({column} AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')")
}

/// What every link a tool reads comes back with.
fn link_fields() -> String {
    format!(
        "id, app, name, object_type, object_id, document_id, document_sha256, token_hash IS NOT NULL, signer_name, address, level, compartments, made_by, {}, {}, expires_at < now(), {}, {}, opens, code_hash, code_hash IS NOT NULL AND code_sent_at > now() - interval '{CODE_MINUTES} minutes', codes_sent, wrong_codes, {}, confirmed_at > now() - interval '{CONFIRMED_MINUTES} minutes', {}, {}, revoked_by, revoked_why, {}, signed_name, signed_from, signed_document_id, signed_document_sha256, run_id, signed_at > now() - interval '{SIGNED_MINUTES} minutes', code_sent_at > now() - interval '1 minute', (SELECT state FROM sepia.public_messages m WHERE m.link_id = public_links.id AND m.kind = 'link' ORDER BY m.id DESC LIMIT 1)",
        stamp("made_at"),
        stamp("expires_at"),
        stamp("sent_at"),
        stamp("opened_at"),
        stamp("confirmed_at"),
        stamp("locked_at"),
        stamp("revoked_at"),
        stamp("signed_at"),
    )
}

/// One link, as the store keeps it. Its secret isn't here, only whether it was sent.
struct Link {
    id: i64,
    app: String,
    name: String,
    ty: String,
    object_id: String,
    document_id: Option<String>,
    document_sha256: Option<String>,
    sent: bool,
    signer_name: Option<String>,
    address: String,
    level: i32,
    compartments: Vec<String>,
    made_by: String,
    made_at: String,
    expires_at: String,
    expired: bool,
    sent_at: Option<String>,
    opened_at: Option<String>,
    opens: i32,
    code_hash: Option<String>,
    code_fresh: bool,
    codes_sent: i32,
    wrong_codes: i32,
    confirmed_at: Option<String>,
    confirmed_fresh: bool,
    locked_at: Option<String>,
    revoked_at: Option<String>,
    revoked_by: Option<String>,
    revoked_why: Option<String>,
    signed_at: Option<String>,
    signed_name: Option<String>,
    signed_from: Option<String>,
    signed_document_id: Option<String>,
    signed_document_sha256: Option<String>,
    run_id: Option<i64>,
    signed_recently: bool,
    code_just_sent: bool,
    sending: Option<String>,
}

impl Link {
    fn from_row(r: &postgres::Row) -> Link {
        Link {
            id: r.get(0),
            app: r.get(1),
            name: r.get(2),
            ty: r.get(3),
            object_id: r.get(4),
            document_id: r.get(5),
            document_sha256: r.get(6),
            sent: r.get(7),
            signer_name: r.get(8),
            address: r.get(9),
            level: r.get(10),
            compartments: r.get(11),
            made_by: r.get(12),
            made_at: r.get(13),
            expires_at: r.get(14),
            expired: r.get(15),
            sent_at: r.get(16),
            opened_at: r.get(17),
            opens: r.get(18),
            code_hash: r.get(19),
            code_fresh: r.get::<_, Option<bool>>(20).unwrap_or(false),
            codes_sent: r.get(21),
            wrong_codes: r.get(22),
            confirmed_at: r.get(23),
            confirmed_fresh: r.get::<_, Option<bool>>(24).unwrap_or(false),
            locked_at: r.get(25),
            revoked_at: r.get(26),
            revoked_by: r.get(27),
            revoked_why: r.get(28),
            signed_at: r.get(29),
            signed_name: r.get(30),
            signed_from: r.get(31),
            signed_document_id: r.get(32),
            signed_document_sha256: r.get(33),
            run_id: r.get(34),
            signed_recently: r.get::<_, Option<bool>>(35).unwrap_or(false),
            code_just_sent: r.get::<_, Option<bool>>(36).unwrap_or(false),
            sending: r.get(37),
        }
    }

    fn object(&self) -> String {
        format!("{}/{}", self.ty, self.object_id)
    }

    fn need(&self) -> Need {
        Need { level: self.level.max(0) as usize, compartments: self.compartments.iter().cloned().collect() }
    }

    /// Where it stands: `sending` until the outbox sent it, then `waiting`, `confirmed` once a code was right, and
    /// `signed`; or `revoked`, `expired`, `locked`, or `not_sent` when the email couldn't go.
    fn state(&self) -> &'static str {
        if self.revoked_at.is_some() {
            "revoked"
        } else if self.signed_at.is_some() {
            "signed"
        } else if self.locked_at.is_some() {
            "locked"
        } else if self.expired {
            "expired"
        } else if !self.sent {
            if matches!(self.sending.as_deref(), Some("failed" | "unknown" | "dropped")) { "not_sent" } else { "sending" }
        } else if self.confirmed_fresh {
            "confirmed"
        } else {
            "waiting"
        }
    }
}

/// An address as a page or a list shows it: its first letter and its domain.
pub fn masked(address: &str) -> String {
    match address.split_once('@') {
        Some((local, domain)) => format!("{}•••@{domain}", local.chars().next().map(String::from).unwrap_or_default()),
        None => "•••".to_string(),
    }
}

/// What a link opens when it opens nothing: the same whether it expired, was revoked, was never sent or was mistyped.
pub fn nothing() -> Refusal {
    Refusal::new("not_found", "This link doesn't open anything.", "Ask whoever sent it for a new one.")
}

/// A value as the snapshot keeps it, without the mark on words an outsider wrote.
fn plain(value: &Value) -> Value {
    match value.get("untrusted_text") {
        Some(text) => text.clone(),
        None => value.clone(),
    }
}

/// A value of a frozen snapshot by its path, such as `client.email`, following the first of a list.
fn at_path(snapshot: &Value, path: &str) -> Value {
    let mut at = snapshot.clone();
    for part in path.split('.') {
        at = match &at {
            Value::Array(items) => items.first().map(|i| i[part].clone()).unwrap_or(Value::Null),
            other => other[part].clone(),
        };
    }
    plain(&at)
}

/// The language a firm's outside emails are written in: German for a firm in a German-speaking country.
fn german(firm: &Value) -> bool {
    matches!(firm["country"].as_str().map(str::to_ascii_uppercase).as_deref(), Some("DE" | "AT" | "CH" | "LI"))
}

fn people_only(call: &Call<'_>) -> Result<(), Refusal> {
    if call.actor.kind == "person" && call.actor.via.is_none() {
        return Ok(());
    }
    Err(Refusal::new("people_only", "Only a person, as themselves, sends a link to people outside or changes a request form.", "Do it in Sepia, as yourself."))
}

/// A blank's text taken out of what someone wrote, so only Sepia's own text has one.
fn without_blanks(text: &str) -> String {
    text.replace(LINK_BLANK, "").replace(CODE_BLANK, "")
}

/// What sending a record for signing needs, worked out before anything is sent.
struct Plan {
    page: Page,
    document_id: String,
    document_sha256: Option<String>,
    need: Need,
    address: String,
    signer_name: Option<String>,
    title: String,
    system: String,
    app_url: String,
}

impl<'a> Engine<'a> {
    /// The public pages installed apps declare.
    fn public_pages(&mut self) -> Result<(Vec<Page>, Vec<Value>), Refusal> {
        let apps = self.installed_apps()?;
        Ok((sepia_schema::public::pages(&apps), apps))
    }

    fn link_rows(&mut self, filter: &str, params: &[&(dyn postgres::types::ToSql + Sync)]) -> Result<Vec<Link>, Refusal> {
        Ok(self.rows(&format!("SELECT {} FROM sepia.public_links WHERE {filter}", link_fields()), params)?.iter().map(Link::from_row).collect())
    }

    fn link_event(&mut self, link: i64, event: &str, detail: Value) -> Result<(), Refusal> {
        self.client.execute("INSERT INTO sepia.public_link_events (link_id, event, detail) VALUES ($1, $2, $3)", &[&link, &event, &detail])?;
        Ok(())
    }

    fn link_events(&mut self, link: i64) -> Result<Vec<Value>, Refusal> {
        let rows = self.rows(&format!("SELECT event, {}, detail FROM sepia.public_link_events WHERE link_id = $1 ORDER BY id", stamp("at")), &[&link])?;
        Ok(rows.iter().map(|r| json!({ "event": r.get::<_, String>(0), "at": r.get::<_, String>(1), "detail": r.get::<_, Value>(2) })).collect())
    }

    /// The frozen document of a record, its snapshot, and the clearance it's kept at.
    fn frozen_document(&mut self, ty: &str, id: &str) -> Result<Option<(String, Option<String>, Value, Need, String)>, Refusal> {
        let rows = self.rows(
            "SELECT f.document_id, f.document_sha256, f.snapshot, d.level, d.compartments, d.filename
             FROM sepia.frozen_records f JOIN sepia.documents d ON d.id = f.document_id
             WHERE f.object_type = $1 AND f.object_id = $2 AND f.part_of_id IS NULL AND f.snapshot IS NOT NULL",
            &[&ty, &id],
        )?;
        Ok(rows.first().map(|r| {
            let compartments: Vec<String> = r.get(4);
            let need = Need { level: r.get::<_, i32>(3).max(0) as usize, compartments: compartments.into_iter().collect() };
            (r.get(0), r.get(1), r.get(2), need, r.get(5))
        }))
    }

    /// Whether this record may be sent for signing by the reader, now, and what that would send.
    fn sending_plan(&mut self, call: &Call<'_>, ty: &str, id: &str, page: &Page) -> Result<Plan, Refusal> {
        let Some((document_id, document_sha256, snapshot, mut need, _)) = self.frozen_document(ty, id)? else {
            return Err(Refusal::new("not_finalized", "It isn't finalized yet, so there's no document to sign.", "Finalize it first, then send it for signing."));
        };
        need.join(&self.run_need(ty, &page.action));
        if !call.actor.clearance.covers(&need) {
            return Err(Refusal::new(
                "not_cleared",
                "A link to sign it shows its whole document and runs an action on it, and you aren't cleared for all of that.",
                "Ask someone cleared for everything on its document, such as its prices, to send it.",
            ));
        }
        let t = self.object_type(ty).ok_or_else(Refusal::not_found)?;
        let action = t.actions.get(&page.action).ok_or_else(Refusal::not_found)?;
        let acting = Acting::new(self.compiled, &self.checker);
        let values = acting.bind(action, &json!({})).map_err(|p| self.refusal_of(p))?;
        let target = Target { ty, id: Some(id), name: &page.action, action, values };
        if !acting.allowed(&mut self.client, &target).map_err(|p| self.refusal_of(p))? {
            return Err(Refusal::new("not_now", "It can't be signed as it stands, such as because it's signed already.", "Check where it stands."));
        }
        let live = self.rows(
            "SELECT 1 FROM sepia.public_links WHERE object_type = $1 AND object_id = $2 AND revoked_at IS NULL AND signed_at IS NULL AND locked_at IS NULL AND expires_at > now()",
            &[&ty, &id],
        )?;
        if !live.is_empty() {
            return Err(Refusal::new("already_sent", "A link to sign it is already out.", "Revoke that link to send a new one."));
        }
        let Some(mail) = crate::mail::config(&mut self.client) else {
            return Err(Refusal::new("no_mail", "Sepia's mail isn't set up, so a link can't be sent.", "Ask whoever manages Sepia to set up mail in Settings."));
        };
        let ceiling = crate::mail::ceiling(self, &mail.system).unwrap_or(0);
        if ceiling < need.level || !need.compartments.is_subset(&mail.compartments) {
            return Err(Refusal::new(
                "mail_not_cleared",
                "Sepia's mail isn't cleared for this document, so it can't carry its link or the signed copy.",
                "Ask whoever manages Sepia to clear mail for it, in Settings.",
            ));
        }
        let email = page.signer_email.as_deref().map(|p| at_path(&snapshot, p)).unwrap_or(Value::Null);
        let Some(address) = email.as_str().map(str::trim).filter(|a| crate::mail::is_address(a)).map(str::to_string) else {
            return Err(Refusal::new(
                "no_address",
                "Its document was frozen without an email address to send the link to.",
                "Finalize a corrected one with the address, or send it by email instead.",
            ));
        };
        let signer_name = page.signer_name.as_deref().map(|p| at_path(&snapshot, p)).and_then(|v| v.as_str().map(str::to_string)).filter(|n| !n.trim().is_empty());
        let title = self.frozen_title(ty, &snapshot);
        Ok(Plan { page: page.clone(), document_id, document_sha256, need, address, signer_name, title, system: mail.system, app_url: mail.app_url })
    }

    /// What a frozen record is called on its page and in an email: its number and its title, as they were frozen.
    fn frozen_title(&self, ty: &str, snapshot: &Value) -> String {
        let title = self.object_type(ty).map(|t| t.title.clone()).filter(|p| !p.is_empty()).map(|p| at_path(snapshot, &p)).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let number = self
            .compiled
            .ontology
            .object_types
            .get(ty)
            .and_then(|t| t.properties.get("number"))
            .and_then(|_| at_path(snapshot, "number").as_str().map(str::to_string))
            .unwrap_or_default();
        [number, title].into_iter().filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join(" · ")
    }

    /// A link as someone inside Sepia reads it. Who it went to, what they signed as, why it was revoked, its document's
    /// hashes and the signed copy only for someone who may read the document: the name and address were read from the
    /// frozen document, which may hold values above the record, and the reason was written by someone cleared for it.
    fn link_described(&mut self, call: &mut Call<'_>, link: &Link, label: &str) -> Result<Value, Refusal> {
        let sees = call.actor.clearance.covers(&link.need());
        let shown = |value: Value| if sees { value } else { withheld() };
        if !sees {
            call.withheld.push(format!("public_links.{}", link.id));
        }
        // One still out opens nothing once whoever sent it may no longer see what it shows (`public::link_reader`).
        let mut state = link.state();
        if matches!(state, "sending" | "waiting" | "confirmed") && !crate::public::maker_covers(&mut self.client, &self.compiled.ontology, &link.made_by, &link.need()) {
            state = "stopped";
        }
        let mut out = json!({
            "id": link.id,
            "page": link.name,
            "label": label,
            "signer_name": shown(json!(link.signer_name)),
            "address": shown(json!(masked(&link.address))),
            "state": state,
            "made_by": link.made_by,
            "made_at": link.made_at,
            "sent_at": link.sent_at,
            "expires_at": link.expires_at,
            "opened_at": link.opened_at,
            "opens": link.opens,
            "wrong_codes": link.wrong_codes,
            "revoked_at": link.revoked_at,
            "revoked_by": link.revoked_by,
            "revoked_why": shown(json!(link.revoked_why.as_ref().map(|w| untrusted(json!(w))))),
            "confirmed_at": link.confirmed_at,
            "locked_at": link.locked_at,
            "signed_at": link.signed_at,
            "signed_name": shown(json!(link.signed_name.as_ref().map(|n| untrusted(json!(n))))),
            "events": self.link_events(link.id)?,
        });
        if link.signed_at.is_some() {
            let mut protocol = json!({
                "name": shown(json!(link.signed_name.as_ref().map(|n| untrusted(json!(n))))),
                "address": shown(json!(masked(&link.address))),
                "signed_at": link.signed_at,
                "right_first_time": link.wrong_codes == 0,
                "from_sha256": link.signed_from,
                "run": link.run_id,
            });
            if sees {
                protocol["document_sha256"] = json!(link.document_sha256);
                protocol["signed_document"] = json!(link.signed_document_id.as_ref().map(|d| format!("Document/{d}")));
                protocol["signed_document_sha256"] = json!(link.signed_document_sha256);
            }
            out["protocol"] = protocol;
        }
        Ok(out)
    }

    /// A record's links for people outside, and whether the reader may send one.
    pub(super) fn public_links(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let (ty, object) = (ty.to_string(), format!("{ty}/{id}"));
        call.records.push(object.clone());
        let (pages, _) = self.public_pages()?;
        let pages: Vec<Page> = pages.into_iter().filter(|p| p.kind == "sign" && p.ty == ty).collect();
        if pages.is_empty() {
            return Ok(json!({ "object": object, "links": [], "offers": [] }));
        }
        let mut links = Vec::new();
        for link in self.link_rows("object_type = $1 AND object_id = $2 ORDER BY id DESC", &[&ty, &id])? {
            let label = pages.iter().find(|p| p.name == link.name && p.app == link.app).map(|p| p.label.clone()).unwrap_or_else(|| link.name.clone());
            links.push(self.link_described(call, &link, &label)?);
        }
        let mut offers = Vec::new();
        for page in &pages {
            let mut offer = json!({ "app": page.app, "page": page.name, "label": page.label, "days": DAYS, "default_days": 14 });
            match self.sending_plan(call, &ty, &id, page) {
                Ok(plan) => {
                    offer["can_send"] = json!(true);
                    offer["signer_name"] = json!(plan.signer_name);
                    offer["address"] = json!(plan.address);
                    offer["title"] = json!(plan.title);
                }
                Err(why) => {
                    offer["can_send"] = json!(false);
                    offer["why"] = json!(why.message);
                    offer["fix"] = json!(why.fix);
                }
            }
            offers.push(offer);
        }
        Ok(json!({ "object": object, "links": links, "offers": offers }))
    }

    /// Makes a link to a record's signing page and asks the outbox to send it.
    pub(super) fn send_for_signing(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let ty = ty.to_string();
        call.records.push(format!("{ty}/{id}"));
        let (pages, _) = self.public_pages()?;
        let wanted = optional_string(args, "page");
        let page = pages
            .into_iter()
            .find(|p| p.kind == "sign" && p.ty == ty && wanted.is_none_or(|w| w == p.name))
            .ok_or_else(|| Refusal::new("no_signing", "No installed app lets this be sent for signing.", "Install an app whose app.yaml has a `public` signing page for this type."))?;
        let plan = self.sending_plan(call, &ty, &id, &page)?;
        let days = args.get("days").and_then(Value::as_i64).unwrap_or(14);
        if !DAYS.contains(&days) {
            return Err(Refusal::new("bad_days", format!("A link can stay open {days} days."), "Give 7, 14 or 30 days."));
        }
        let message = optional_string(args, "message").map(|m| without_blanks(m.trim())).unwrap_or_default();
        if message.chars().count() > LONGEST_MESSAGE {
            return Err(Refusal::new("too_long", "The message is longer than 2,000 characters.", "Shorten it."));
        }
        let compartments: Vec<String> = plan.need.compartments.iter().cloned().collect();
        let level = plan.need.level as i32;
        let interval = format!("{days} days");
        let row = self.rows(
            "INSERT INTO sepia.public_links (app, name, object_type, object_id, document_id, document_sha256, signer_name, address, message, level, compartments, made_by, expires_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, now() + $13::text::interval) RETURNING id, to_char(expires_at AT TIME ZONE 'UTC', 'YYYY-MM-DD')",
            &[&plan.page.app, &plan.page.name, &ty, &id, &plan.document_id, &plan.document_sha256, &plan.signer_name, &plan.address, &message, &level, &compartments, &call.actor.id, &interval],
        )?;
        let (link, until): (i64, String) = (row[0].get(0), row[0].get(1));
        self.link_event(link, "made", json!({ "by": call.actor.id, "days": days }))?;

        let firm = self.firm_profile()?;
        let firm_name = firm["legal_name"].as_str().unwrap_or_default().to_string();
        let title = without_blanks(&plan.title);
        let note = if message.is_empty() { String::new() } else { format!("{message}\n\n") };
        let (subject, body) = if german(&firm) {
            (
                format!("{firm_name}: Bitte unterschreiben Sie {title}"),
                format!(
                    "Guten Tag,\n\n{firm_name} bittet Sie, {title} zu unterschreiben.\n\n{note}Über diesen Link können Sie es lesen und unterschreiben:\n{LINK_BLANK}\n\nWenn Sie ihn öffnen, schicken wir Ihnen einen Code, mit dem Sie bestätigen, dass Sie es sind. Der Link öffnet nur dieses eine Dokument und gilt bis zum {until}.\n"
                ),
            )
        } else {
            (
                format!("{firm_name}: please sign {title}"),
                format!(
                    "Hello,\n\n{firm_name} asks you to sign {title}.\n\n{note}Read it and sign it here:\n{LINK_BLANK}\n\nWhen you open it, we'll send you a code to confirm it's you. The link opens this one document and nothing else, and works until {until}.\n"
                ),
            )
        };
        self.client.execute(
            "INSERT INTO sepia.public_messages (link_id, kind, system, app_url, subject, body) VALUES ($1, 'link', $2, $3, $4, $5)",
            &[&link, &plan.system, &plan.app_url, &subject, &body],
        )?;
        let made = self.link_rows("id = $1", &[&link])?.into_iter().next().ok_or_else(Refusal::not_found)?;
        self.link_described(call, &made, &plan.page.label)
    }

    /// Ends a link: from now on it opens nothing.
    pub(super) fn revoke_public_link(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let id = args.get("link").and_then(Value::as_i64).ok_or_else(|| Refusal::new("missing_argument", "`link` is required, as a number.", "Give the link's id from `public_links`."))?;
        let missing = || Refusal::new("not_found", "There's no such link, or you can't read it.", "Use `public_links` on a record to see its links.");
        let link = self.link_rows("id = $1 FOR UPDATE", &[&id])?.into_iter().next().ok_or_else(missing)?;
        if self.visible(call, &link.object()).is_err() || !call.actor.clearance.covers(&link.need()) {
            return Err(missing());
        }
        call.records.push(link.object());
        if matches!(link.state(), "revoked" | "signed") {
            return Err(Refusal::new("already_ended", format!("This link is {} already.", link.state()), "Nothing more to do."));
        }
        let why = optional_string(args, "why").map(|w| w.trim().chars().take(500).collect::<String>());
        self.client.execute("UPDATE sepia.public_links SET revoked_at = now(), revoked_by = $2, revoked_why = $3 WHERE id = $1", &[&id, &call.actor.id, &why])?;
        self.client.execute("UPDATE sepia.public_messages SET state = 'dropped', problem = 'The link was revoked.' WHERE link_id = $1 AND state = 'waiting'", &[&id])?;
        self.link_event(id, "revoked", json!({ "by": call.actor.id }))?;
        let (pages, _) = self.public_pages()?;
        let label = pages.iter().find(|p| p.name == link.name && p.app == link.app).map(|p| p.label.clone()).unwrap_or_else(|| link.name.clone());
        let ended = self.link_rows("id = $1", &[&id])?.into_iter().next().ok_or_else(missing)?;
        self.link_described(call, &ended, &label)
    }

    /// The request forms installed apps offer, and which are on, for whoever may manage Sepia.
    pub(super) fn public_forms(&mut self, call: &mut Call<'_>, _args: &Value) -> Result<Value, Refusal> {
        if !crate::manager::may_manage(self, call.actor) {
            return Err(Refusal::new("not_allowed", "Only whoever may manage Sepia sees its request forms.", "Ask them to turn one on."));
        }
        let (pages, _) = self.public_pages()?;
        let mut forms = Vec::new();
        for page in pages.into_iter().filter(|p| p.kind == "request") {
            let on = self.rows(
                &format!("SELECT id, slug, turned_on_by, {} FROM sepia.public_forms WHERE app = $1 AND name = $2 AND turned_off_at IS NULL ORDER BY id DESC LIMIT 1", stamp("turned_on_at")),
                &[&page.app, &page.name],
            )?;
            // One whoever turned on may no longer run is off until someone who may turns it on again.
            let stopped = match on.first() {
                Some(row) => !self.form_maker_covers(row.get(2), &page),
                None => false,
            };
            let ids: Vec<String> = self.rows("SELECT id FROM sepia.public_forms WHERE app = $1 AND name = $2", &[&page.app, &page.name])?.iter().map(|r| format!("form:{}", r.get::<_, i64>(0))).collect();
            let this_month: i64 = self.rows("SELECT count(*) FROM sepia.runs WHERE actor_id = ANY($1) AND created_at >= date_trunc('month', now())", &[&ids])?[0].get(0);
            let mut form = json!({
                "app": page.app,
                "name": page.name,
                "label": page.label,
                "summary": page.summary,
                "action": format!("{}.{}", page.ty, page.action),
                "fields": page.fields.iter().map(|f| json!({ "param": f.param, "label": f.label })).collect::<Vec<_>>(),
                "on": !on.is_empty() && !stopped,
                "requests_this_month": this_month,
            });
            if stopped {
                form["stopped"] = json!(true);
            }
            if let Some(row) = on.first() {
                form["address"] = json!(format!("/in/{}", row.get::<_, String>(1)));
                form["turned_on_by"] = json!(row.get::<_, String>(2));
                form["turned_on_at"] = json!(row.get::<_, String>(3));
            }
            forms.push(form);
        }
        Ok(json!({ "forms": forms }))
    }

    /// Whether whoever turned a form on may still run its action, without which it's off.
    fn form_maker_covers(&mut self, maker: &str, page: &Page) -> bool {
        let need = self.run_need(&page.ty, &page.action);
        crate::public::maker_covers(&mut self.client, &self.compiled.ontology, maker, &need)
    }

    /// Turns a request form on, at a new address, or off. One that stopped because whoever turned it on may no longer
    /// run its action keeps its address when someone who may turns it on, so the pages linking to it still work.
    pub(super) fn set_public_form(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        if !crate::manager::may_manage(self, call.actor) {
            return Err(Refusal::new("not_allowed", "Only whoever may manage Sepia turns a request form on or off.", "Ask them to."));
        }
        let (app, name) = (string_arg(args, "app")?.to_string(), string_arg(args, "name")?.to_string());
        let on = args.get("on").and_then(Value::as_bool).ok_or_else(|| Refusal::new("missing_argument", "`on` is required, as true or false.", "Give `on`."))?;
        let (pages, _) = self.public_pages()?;
        let page = pages
            .into_iter()
            .find(|p| p.kind == "request" && p.app == app && p.name == name)
            .ok_or_else(|| Refusal::new("unknown_form", format!("No installed app has a request form `{name}`."), "Use `public_forms` to see them."))?;
        let current = self.rows("SELECT slug, turned_on_by FROM sepia.public_forms WHERE app = $1 AND name = $2 AND turned_off_at IS NULL ORDER BY id DESC", &[&app, &name])?;
        let turn_off = "UPDATE sepia.public_forms SET turned_off_at = now(), turned_off_by = $3 WHERE app = $1 AND name = $2 AND turned_off_at IS NULL";
        if on {
            let stopped = match current.first() {
                Some(row) if self.form_maker_covers(row.get(1), &page) => {
                    return Err(Refusal::new("already_on", "This form is on already.", "Copy its link from the list."));
                }
                Some(row) => Some(row.get::<_, String>(0)),
                None => None,
            };
            let need = self.run_need(&page.ty, &page.action);
            if !call.actor.clearance.covers(&need) {
                return Err(Refusal::new("not_cleared", "You may not run the action this form runs, so you can't let others run it.", "Ask someone who may."));
            }
            let compartments: Vec<String> = need.compartments.iter().cloned().collect();
            if stopped.is_some() {
                self.client.execute(turn_off, &[&app, &name, &call.actor.id])?;
            }
            let slug = stopped.unwrap_or_else(sepia_gateway::links::new_slug);
            self.client.execute(
                "INSERT INTO sepia.public_forms (app, name, slug, level, compartments, turned_on_by) VALUES ($1, $2, $3, $4, $5, $6)",
                &[&app, &name, &slug, &(need.level as i32), &compartments, &call.actor.id],
            )?;
        } else {
            if current.is_empty() {
                return Err(Refusal::new("already_off", "This form is off already.", "Nothing more to do."));
            }
            self.client.execute(turn_off, &[&app, &name, &call.actor.id])?;
        }
        self.public_forms(call, &json!({}))
    }

    // --- Outside ---------------------------------------------------------------------------------------------------

    /// The one link this call is from. Only the link's own actor gets one, and only while it may open: a revoked,
    /// expired or unsent link, or one whose record or document is now above it, is one that isn't there.
    /// A call that changes the link locks its row, so two at once can't both use one code.
    fn own_link(&mut self, call: &mut Call<'_>, lock: bool) -> Result<(Link, Page, Value), Refusal> {
        let id: i64 = call.actor.id.strip_prefix("link:").and_then(|n| n.parse().ok()).ok_or_else(nothing)?;
        let filter = if lock { "id = $1 FOR UPDATE" } else { "id = $1" };
        let link = self.link_rows(filter, &[&id])?.into_iter().next().ok_or_else(nothing)?;
        if !link.sent || link.revoked_at.is_some() || (link.expired && link.signed_at.is_none()) {
            return Err(nothing());
        }
        if self.visible(call, &link.object()).is_err() || !call.actor.clearance.covers(&link.need()) {
            return Err(nothing());
        }
        call.records.push(link.object());
        let (pages, _) = self.public_pages()?;
        let page = pages.into_iter().find(|p| p.kind == "sign" && p.app == link.app && p.name == link.name).ok_or_else(nothing)?;
        let (_, _, snapshot, need, _) = self.frozen_document(&link.ty, &link.object_id)?.ok_or_else(nothing)?;
        if !call.actor.clearance.covers(&need) {
            return Err(nothing());
        }
        Ok((link, page, snapshot))
    }

    fn firm_name(&mut self) -> Result<String, Refusal> {
        Ok(self.firm_profile()?["legal_name"].as_str().unwrap_or_default().to_string())
    }

    /// The signing page, as the person it's for sees it. Opening it is counted.
    pub(super) fn public_page(&mut self, call: &mut Call<'_>, _args: &Value) -> Result<Value, Refusal> {
        let (link, page, snapshot) = self.own_link(call, true)?;
        let firm = self.firm_name()?;
        let state = link.state();
        match state {
            "signed" if link.signed_recently => {
                return Ok(json!({ "state": "signed", "firm": firm, "title": self.frozen_title(&link.ty, &snapshot), "signed_at": link.signed_at, "signed_name": link.signed_name, "address": masked(&link.address) }));
            }
            "locked" => return Ok(json!({ "state": "locked", "firm": firm })),
            "waiting" | "confirmed" => {}
            _ => return Err(nothing()),
        }
        self.client.execute("UPDATE sepia.public_links SET opens = opens + 1, opened_at = COALESCE(opened_at, now()) WHERE id = $1", &[&link.id])?;
        if link.opened_at.is_none() {
            self.link_event(link.id, "opened", json!({}))?;
        }
        let t = self.object_type(&link.ty).ok_or_else(nothing)?;
        let values: Vec<Value> = page
            .shows
            .iter()
            .map(|name| {
                let kind = t.properties.get(name).map(|p| p.ty.clone()).or_else(|| t.functions.get(name).map(|f| f.returns.clone())).unwrap_or_default();
                json!({ "name": name, "type": kind, "value": at_path(&snapshot, name) })
            })
            .collect();
        let file = self.rows("SELECT filename, page_count FROM sepia.documents WHERE id = $1", &[&link.document_id])?;
        Ok(json!({
            "state": state,
            "firm": firm,
            "title": self.frozen_title(&link.ty, &snapshot),
            "values": values,
            "signer_name": link.signer_name,
            "address": masked(&link.address),
            "expires_at": link.expires_at,
            "code_sent": link.code_fresh,
            "tries_left": (MOST_WRONG - link.wrong_codes).max(0),
            "file_name": file.first().map(|r| r.get::<_, String>(0)),
            "page_count": file.first().map(|r| r.get::<_, i32>(1)),
        }))
    }

    /// The link's PDF: as it was frozen, or the signed one just after it's signed.
    pub(super) fn public_document(&mut self, call: &mut Call<'_>, _args: &Value) -> Result<Value, Refusal> {
        let (link, _, _) = self.own_link(call, false)?;
        let document = match link.state() {
            "waiting" | "confirmed" => link.document_id.clone(),
            "signed" if link.signed_recently => link.signed_document_id.clone(),
            _ => None,
        }
        .ok_or_else(nothing)?;
        let kept = if Some(document.as_str()) == link.document_id.as_deref() { link.document_sha256.clone() } else { link.signed_document_sha256.clone() };
        let rows = self.rows("SELECT d.filename, f.bytes FROM sepia.documents d JOIN sepia.attachment_files f ON f.document_id = d.id WHERE d.id = $1", &[&document])?;
        let row = rows.first().ok_or_else(nothing)?;
        let bytes: Vec<u8> = row.get(1);
        // Only the very PDF that was frozen, or signed, is shown: one whose bytes no longer match its hash isn't.
        if !same_pdf(&bytes, kept.as_deref()) {
            return Err(nothing());
        }
        call.records.push(format!("Document/{document}"));
        Ok(json!({ "filename": row.get::<_, String>(0), "mime_type": "application/pdf", "content_base64": BASE64.encode(bytes) }))
    }

    /// Asks the outbox to email a new code. The one sent before stops working.
    pub(super) fn public_send_code(&mut self, call: &mut Call<'_>, _args: &Value) -> Result<Value, Refusal> {
        let (link, _, snapshot) = self.own_link(call, true)?;
        match link.state() {
            "waiting" => {}
            "locked" => return Ok(json!({ "state": "locked" })),
            _ => return Err(nothing()),
        }
        if link.codes_sent >= MOST_CODES {
            return Err(Refusal::new("too_many_codes", "Too many codes were sent for this link.", "Ask whoever sent it for a new link."));
        }
        let queued = self.rows("SELECT 1 FROM sepia.public_messages WHERE link_id = $1 AND kind = 'code' AND state IN ('waiting', 'sending')", &[&link.id])?;
        if link.code_just_sent || !queued.is_empty() {
            return Err(Refusal::new("wait", "A code was sent less than a minute ago.", "Look for it in your email, or ask again in a minute."));
        }
        let Some(mail) = crate::mail::config(&mut self.client) else {
            return Err(Refusal::new("cant_send", "A code can't be sent just now.", "Try again later, or ask whoever sent the link."));
        };
        let firm = self.firm_profile()?;
        let firm_name = firm["legal_name"].as_str().unwrap_or_default().to_string();
        let title = without_blanks(&self.frozen_title(&link.ty, &snapshot));
        let (subject, body) = if german(&firm) {
            (
                format!("Ihr Code zum Unterschreiben von {title}"),
                format!("Ihr Code zum Unterschreiben von {title} für {firm_name}:\n\n{CODE_BLANK}\n\nEr gilt {CODE_MINUTES} Minuten. Wenn Sie keinen Code angefordert haben, ignorieren Sie diese E-Mail.\n"),
            )
        } else {
            (format!("Your code to sign {title}"), format!("Your code to sign {title} for {firm_name}:\n\n{CODE_BLANK}\n\nIt works for {CODE_MINUTES} minutes. If you didn't ask for one, ignore this email.\n"))
        };
        self.client.execute("UPDATE sepia.public_links SET code_hash = NULL WHERE id = $1", &[&link.id])?;
        self.client.execute(
            "INSERT INTO sepia.public_messages (link_id, kind, system, app_url, subject, body) VALUES ($1, 'code', $2, $3, $4, $5)",
            &[&link.id, &mail.system, &mail.app_url, &subject, &body],
        )?;
        Ok(json!({ "state": "waiting", "code_asked": true, "address": masked(&link.address) }))
    }

    /// Checks a code. A wrong one counts, and the fifth locks the link: both are kept, so the answer isn't a refusal.
    pub(super) fn public_confirm(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let (link, _, _) = self.own_link(call, true)?;
        match link.state() {
            "waiting" => {}
            "confirmed" => return Ok(json!({ "state": "confirmed" })),
            "locked" => return Ok(json!({ "state": "locked" })),
            _ => return Err(nothing()),
        }
        let given = args.get("one_time_code").and_then(Value::as_str).unwrap_or_default().trim().to_string();
        let right = link.code_fresh
            && sepia_gateway::links::is_a_code(&given)
            && link.code_hash.as_deref() == Some(sepia_gateway::links::code_hash(link.id, &given).as_str());
        if right {
            self.client.execute("UPDATE sepia.public_links SET confirmed_at = now(), code_hash = NULL WHERE id = $1", &[&link.id])?;
            self.link_event(link.id, "confirmed", json!({}))?;
            return Ok(json!({ "state": "confirmed" }));
        }
        let wrong = link.wrong_codes + 1;
        self.client.execute("UPDATE sepia.public_links SET wrong_codes = $2 WHERE id = $1", &[&link.id, &wrong])?;
        self.link_event(link.id, "wrong_code", json!({ "try": wrong }))?;
        if wrong >= MOST_WRONG {
            self.client.execute("UPDATE sepia.public_links SET locked_at = now(), code_hash = NULL WHERE id = $1", &[&link.id])?;
            self.link_event(link.id, "locked", json!({}))?;
            return Ok(json!({ "state": "locked" }));
        }
        Ok(json!({ "state": "waiting", "wrong": true, "tries_left": MOST_WRONG - wrong }))
    }

    /// Signs: the typed full name, once the code was right. Runs the app's action on the record as the link, adds the
    /// protocol page to the frozen PDF and keeps that on the record, files it, and emails it to the signer.
    pub(super) fn public_sign(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let (link, page, snapshot) = self.own_link(call, true)?;
        match link.state() {
            "confirmed" => {}
            "waiting" => return Err(Refusal::new("not_confirmed", "Confirm it's you with the code first.", "Ask for a code, and type it in.")),
            "locked" => return Ok(json!({ "state": "locked" })),
            _ => return Err(nothing()),
        }
        if args.get("agree") != Some(&json!(true)) {
            return Err(Refusal::new("not_agreed", "Tick that you've read it and sign it.", "Tick the box, then sign."));
        }
        let name: String = string_arg(args, "name").unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
        if name.chars().count() < 2 || name.chars().count() > 200 || name.chars().any(char::is_control) {
            return Err(Refusal::new("no_name", "Type your full name to sign.", "Type it as you'd sign it."));
        }
        let from = optional_string(args, "from").filter(|f| f.len() == 64 && f.bytes().all(|b| b.is_ascii_hexdigit())).map(str::to_string);

        // The record moves on by its own action, run as the link, with every check any run gets.
        let reason = format!("Signed through its link by {name}, who typed their name and confirmed a code sent to {}.", masked(&link.address));
        let run = self.start_run(call, &link.ty, Some(&link.object_id), &page.action, Some(&json!({})), &json!({ "reason": reason, "key": format!("public-link-{}", link.id) }), None)?;

        // The signed PDF: the frozen one as it was shown, with the protocol page after it.
        let signed_at: String = self.rows(&format!("SELECT {}", stamp("now()")), &[])?[0].get(0);
        let document_id = link.document_id.clone().ok_or_else(nothing)?;
        let rows = self.rows("SELECT d.filename, f.bytes FROM sepia.documents d JOIN sepia.attachment_files f ON f.document_id = d.id WHERE d.id = $1", &[&document_id])?;
        let row = rows.first().ok_or_else(nothing)?;
        let (file_name, bytes): (String, Vec<u8>) = (row.get(0), row.get(1));
        // What's signed is the PDF the link was sent for, byte for byte, or nothing is.
        if !same_pdf(&bytes, link.document_sha256.as_deref()) {
            return Err(nothing());
        }
        let mut events = self.link_events(link.id)?;
        events.push(json!({ "event": "signed", "at": signed_at }));
        let (_, apps) = self.public_pages()?;
        let template = page
            .template
            .as_deref()
            .and_then(|t| sepia_schema::documents::template(&apps, &page.app, t))
            .ok_or_else(|| Refusal::new("bad_document", "The app's protocol page isn't there.", "Install the app again with its templates/ folder."))?
            .to_string();
        let firm = self.firm_profile()?;
        let stem = file_name.trim_end_matches(".pdf").to_string();
        let request = json!({
            "kind": "pdf",
            "template": template,
            "context": {
                "doc": snapshot,
                "firm": firm,
                "signature": {
                    "name": name,
                    "address": masked(&link.address),
                    "signed_at": signed_at,
                    "file_name": file_name,
                    "document_sha256": link.document_sha256,
                    "from_sha256": from,
                    "events": events,
                },
            },
            "title": format!("{stem} signed"),
            "created": signed_at,
            "before_base64": BASE64.encode(&bytes),
        });
        let (said, signed) = self.render(&request)?;
        let signed = signed.ok_or_else(|| Refusal::new("cant_render", "The signed document couldn't be read back, so nothing was signed.", "Try again in a minute."))?;
        let signed_sha = format!("{:x}", Sha256::digest(&signed));
        let object = link.object();
        let signed_id = format!("signed:{}", &format!("{:x}", Sha256::digest(format!("{object}\u{0}{}", link.id).as_bytes()))[..24]);
        let signed_name = format!("{stem}-signed.pdf");
        let level_name = self.compiled.ontology.levels.get(link.level.max(0) as usize).cloned().unwrap_or_default();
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
                "id": signed_id,
                "source": "signed",
                "filename": signed_name,
                "mime_type": "application/pdf",
                "title": format!("{stem}, signed"),
                "sha256": signed_sha,
                "page_count": said["page_count"],
                "byte_size": signed.len(),
                "level": level_name,
                "compartments": link.compartments,
                "chunks": chunks,
                "links": [{ "object": object, "role": "signed" }],
                "metadata": { "signed_through": link.id, "document_sha256": link.document_sha256, "signed_at": signed_at },
            }),
            false,
        )?;
        self.client.execute("INSERT INTO sepia.attachment_files (document_id, bytes) VALUES ($1, $2)", &[&signed_id, &signed])?;
        let spec = self.document_spec(&link.ty)?.map(|(s, _)| s);
        if spec.is_some_and(|s| s.file) {
            self.file_to_drive(call, &signed_id, &link.ty, &link.object_id, &signed_name)?;
        }
        let run_id = run["run"].as_i64().or_else(|| run["id"].as_i64());
        self.client.execute(
            "UPDATE sepia.public_links SET signed_at = $2::text::timestamptz, signed_name = $3, signed_from = $4, signed_document_id = $5, signed_document_sha256 = $6, run_id = $7 WHERE id = $1",
            &[&link.id, &signed_at, &name, &from, &signed_id, &signed_sha, &run_id],
        )?;
        self.link_event(link.id, "signed", json!({ "run": run_id, "state": run["state"] }))?;
        if let Some(mail) = crate::mail::config(&mut self.client) {
            let firm_name = firm["legal_name"].as_str().unwrap_or_default().to_string();
            let title = without_blanks(&self.frozen_title(&link.ty, &snapshot));
            let (subject, body) = if german(&firm) {
                (format!("Unterschrieben: {title}"), format!("Guten Tag {name},\n\nSie haben {title} für {firm_name} am {signed_at} unterschrieben. Das unterschriebene Dokument mit seinem Protokoll ist angehängt.\n"))
            } else {
                (format!("Signed: {title}"), format!("Hello {name},\n\nYou signed {title} for {firm_name} at {signed_at}. The signed document, with its protocol, is attached.\n"))
            };
            self.client.execute(
                "INSERT INTO sepia.public_messages (link_id, kind, system, app_url, subject, body, document_id) VALUES ($1, 'signed', $2, $3, $4, $5, $6)",
                &[&link.id, &mail.system, &mail.app_url, &subject, &body, &signed_id],
            )?;
        }
        call.records.push(format!("Document/{signed_id}"));
        Ok(json!({ "state": "signed", "signed_at": signed_at, "signed_name": name, "address": masked(&link.address), "file_name": signed_name }))
    }

    /// The one request form this call is from, while it's on and its app still offers it.
    fn own_form(&mut self, call: &Call<'_>) -> Result<(i64, Page), Refusal> {
        let id: i64 = call.actor.id.strip_prefix("form:").and_then(|n| n.parse().ok()).ok_or_else(nothing)?;
        let rows = self.rows("SELECT app, name FROM sepia.public_forms WHERE id = $1 AND turned_off_at IS NULL", &[&id])?;
        let row = rows.first().ok_or_else(nothing)?;
        let (app, name): (String, String) = (row.get(0), row.get(1));
        let (pages, _) = self.public_pages()?;
        let page = pages.into_iter().find(|p| p.kind == "request" && p.app == app && p.name == name).ok_or_else(nothing)?;
        if !call.actor.clearance.covers(&self.run_need(&page.ty, &page.action)) {
            return Err(nothing());
        }
        Ok((id, page))
    }

    /// A request form, as anyone sees it.
    pub(super) fn public_form(&mut self, call: &mut Call<'_>, _args: &Value) -> Result<Value, Refusal> {
        let (_, page) = self.own_form(call)?;
        let action = self.object_type(&page.ty).and_then(|t| t.actions.get(&page.action)).ok_or_else(nothing)?;
        let fields: Vec<Value> = page
            .fields
            .iter()
            .filter_map(|f| {
                let p = action.params.get(&f.param)?;
                Some(json!({ "param": f.param, "label": f.label, "type": p.ty, "required": p.required, "values": p.values }))
            })
            .collect();
        Ok(json!({ "firm": self.firm_name()?, "label": page.label, "summary": page.summary, "fields": fields }))
    }

    /// A request: the form's action runs as the form, with only the fields it asks for and what it sets. What it made
    /// isn't said, since the person who sent it may read nothing of Sepia.
    pub(super) fn public_request(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let (form, page) = self.own_form(call)?;
        let action = self.object_type(&page.ty).and_then(|t| t.actions.get(&page.action)).ok_or_else(nothing)?;
        let given = args.get("values").cloned().unwrap_or_else(|| json!({}));
        let mut params = page.set.clone();
        for field in &page.fields {
            let Some(p) = action.params.get(&field.param) else { continue };
            let value = match &given[&field.param] {
                Value::String(s) => s.trim().to_string(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            };
            if value.is_empty() {
                if p.required {
                    return Err(Refusal::new("missing", format!("Fill in “{}”.", field.label), "Fill it in, then send it again."));
                }
                continue;
            }
            if value.chars().count() > LONGEST_VALUE || value.chars().any(|c| c.is_control() && c != '\n' && c != '\r' && c != '\t') {
                return Err(Refusal::new("too_long", format!("“{}” is longer than 2,000 characters.", field.label), "Shorten it."));
            }
            if p.ty == "enum" && !p.values.contains(&value) {
                return Err(Refusal::new("bad_value", format!("“{}” isn't one of the choices.", field.label), "Pick one of them."));
            }
            let typed = match p.ty.as_str() {
                "integer" => value.parse::<i64>().map(|n| json!(n)).map_err(|_| Refusal::new("bad_value", format!("“{}” isn't a whole number.", field.label), "Give a number."))?,
                // Rust also reads `NaN` and `inf` as numbers, which no record can hold.
                "decimal" => match value.replace(',', ".").parse::<f64>() {
                    Ok(n) if n.is_finite() => json!(n),
                    _ => return Err(Refusal::new("bad_value", format!("“{}” isn't a number.", field.label), "Give a number.")),
                },
                _ => json!(value),
            };
            params.insert(field.param.clone(), typed);
        }
        let key = format!("form-{}", sepia_gateway::links::new_slug());
        let reason = format!("Sent through the request form “{}”.", page.label);
        self.start_run(call, &page.ty, None, &page.action, Some(&Value::Object(params)), &json!({ "reason": reason, "key": key }), None)?;
        Ok(json!({ "sent": true, "form": form }))
    }
}

/// The clearance a link's own actor reads with: exactly what its page needs.
pub fn link_clearance(level: i32, compartments: &[String]) -> Need {
    Need { level: level.max(0) as usize, compartments: compartments.iter().cloned().collect::<BTreeSet<_>>() }
}

/// Whether a PDF's bytes are the ones whose hash was kept when it was frozen or signed. One with no hash kept isn't.
fn same_pdf(bytes: &[u8], kept: Option<&str>) -> bool {
    kept.is_some_and(|kept| format!("{:x}", Sha256::digest(bytes)).eq_ignore_ascii_case(kept))
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("public_links", |e, c, a| e.public_links(c, a)),
    Tool::unlisted("send_for_signing", |e, c, a| e.send_for_signing(c, a)),
    Tool::unlisted("revoke_public_link", |e, c, a| e.revoke_public_link(c, a)),
    Tool::unlisted("public_forms", |e, c, a| e.public_forms(c, a)),
    Tool::unlisted("set_public_form", |e, c, a| e.set_public_form(c, a)),
    Tool::unlisted("public_page", |e, c, a| e.public_page(c, a)),
    Tool::unlisted("public_document", |e, c, a| e.public_document(c, a)),
    Tool::unlisted("public_send_code", |e, c, a| e.public_send_code(c, a)),
    Tool::unlisted("public_confirm", |e, c, a| e.public_confirm(c, a)),
    Tool::unlisted("public_sign", |e, c, a| e.public_sign(c, a)),
    Tool::unlisted("public_form", |e, c, a| e.public_form(c, a)),
    Tool::unlisted("public_request", |e, c, a| e.public_request(c, a)),
];
