//! Email in: replies to mail a decision sent, read back onto that decision. The outbox worker
//! reads them from the mail system and matches each by the message it names, never by its sender (`worker/src/inbox.rs`).
//!
//! - A reply is read at the level of the work it answers. Whoever may see the decision, through `run_visible`, reads its
//!   replies, and anyone else isn't told one exists, not even as a count. A caller checks that before asking here.
//! - Its subject and text are what an outsider wrote, so they come back marked as untrusted text, and a model reads them
//!   only as part of a decision or record it's cleared for.
//! - Its sender's address may be a record's contact details, which some who may see the decision may not read. It's
//!   shown only to readers cleared for what the message was sent to, the action's `to`, and withheld otherwise.

use super::*;
use sepia_ontology::check::Need;
use sepia_ontology::model::Effect;
use std::collections::HashMap;

/// One reply, as it shows on the decision it answers, with the time it sorts by.
pub(crate) struct Reply {
    pub run: i64,
    pub at: String,
    pub micros: i64,
    pub value: Value,
}

impl Engine<'_> {
    /// What a reader needs to read the address an action's message went to, which is the address a reply comes from.
    /// `None` when it can't be worked out, and then the address is never shown.
    fn address_need(&self, ty: &str, action: &str) -> Option<Need> {
        let a = self.object_type(ty)?.actions.get(action)?;
        let expression = a.effects.iter().find_map(|e| match e {
            Effect::Call { with, .. } => with.get("to").cloned(),
            _ => None,
        })?;
        let expression = expression.trim();
        if let Some(param) = expression.strip_prefix("params.") {
            return Some(self.param_need(ty, action, param));
        }
        let checked = self.check(ty, expression).ok()?;
        let mut need = self.checker.reads_need(ty, &checked.reads, "");
        need.join(&self.run_need(ty, action));
        Some(need)
    }

    /// The replies to these decisions, each given as its run, the type of its record and its action, oldest first. The
    /// caller has checked the reader may see each decision.
    pub(crate) fn replies_to(&mut self, call: &mut Call<'_>, runs: &[(i64, String, String)]) -> Result<Vec<Reply>, Refusal> {
        if runs.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<i64> = runs.iter().map(|(run, _, _)| *run).collect();
        let rows = self.rows(
            "SELECT id, run_id, sender, sent_to, subject, body, quoted, truncated, automatic, attachments, received_at::text,
                    (extract(epoch FROM received_at) * 1000000)::bigint, sent_at::text
             FROM sepia.mail_replies WHERE run_id = ANY($1) AND state = 'answered' ORDER BY received_at, id",
            &[&ids],
        )?;
        let mut needs: HashMap<i64, Option<Need>> = HashMap::new();
        for (run, ty, action) in runs {
            needs.insert(*run, self.address_need(ty, action));
        }
        let mut out = Vec::new();
        for row in &rows {
            let (id, run): (i64, i64) = (row.get(0), row.get(1));
            let at: String = row.get(10);
            let may_read_address = needs.get(&run).and_then(Option::as_ref).is_some_and(|need| call.actor.clearance.covers(need));
            let sender: Option<String> = row.get(2);
            let sent_to: Option<String> = row.get(3);
            let mut value = json!({
                "kind": "reply",
                "reply": id,
                "run": run,
                "at": at,
                "subject": untrusted(json!(row.get::<_, Option<String>>(4))),
                "text": untrusted(json!(row.get::<_, String>(5))),
                "automatic": row.get::<_, bool>(8),
            });
            if may_read_address {
                value["from"] = json!(sender);
                // Someone else answering, such as a colleague of whoever it went to, is worth knowing.
                if let (Some(from), Some(to)) = (&sender, &sent_to) {
                    value["from_someone_else"] = json!(!from.eq_ignore_ascii_case(to));
                }
            } else if sender.is_some() {
                value["from"] = withheld();
                call.withheld.push(format!("reply/{id}.from"));
            }
            if row.get::<_, bool>(6) {
                value["quote_left_out"] = json!(true);
            }
            if row.get::<_, bool>(7) {
                value["cut_short"] = json!(true);
            }
            let attachments: i32 = row.get(9);
            if attachments > 0 {
                value["attachments_not_read"] = json!(attachments);
            }
            if let Some(sent) = row.get::<_, Option<String>>(12) {
                value["sent_at"] = json!(sent);
            }
            out.push(Reply { run, at, micros: row.get(11), value });
        }
        Ok(out)
    }

    /// The replies to one decision, for its own views. The caller has checked the reader may see it.
    pub(crate) fn answers_to(&mut self, call: &mut Call<'_>, run: i64, ty: &str, action: &str) -> Result<Value, Refusal> {
        let replies = self.replies_to(call, &[(run, ty.to_string(), action.to_string())])?;
        Ok(json!(replies.into_iter().map(|r| r.value).collect::<Vec<_>>()))
    }
}
