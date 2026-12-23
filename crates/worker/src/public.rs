//! Sends what links for people outside send: a signing link, the codes that confirm it, and the
//! signed document. The engine queued each in `sepia.public_messages` with a blank where the link or the code goes, so
//! neither is ever in the store: this makes the secret or the code as it sends the message, keeps only its hash on the
//! link, and fills it in. The audit log says what went where, never the secret or the code.
//!
//! A message goes through the mail system's `send` operation, as Sepia's own mail does, and isn't repeated: one that
//! may have gone out is `unknown`. A link whose email couldn't go has its hash taken off again, so it opens nothing. A
//! message for a link that was revoked, expired, locked or signed since it was queued isn't sent.

use crate::outbox::connector_of;
use crate::source::{Connectors, Written};
use base64::Engine as _;
use postgres::Client;
use sepia_gateway::links;
use sepia_ontology::Compiled;
use serde_json::{Value, json};

/// The blanks the engine leaves, as `tools::public_links` writes them.
const LINK_BLANK: &str = "[[sepia:link]]";
const CODE_BLANK: &str = "[[sepia:code]]";
/// How many one round sends at most.
const MOST_PER_ROUND: usize = 100;

/// Sends the links' messages that are due, and says what became of each.
pub fn send_due(client: &mut Client, compiled: &Compiled, connectors: &Connectors) -> Result<Vec<Value>, postgres::Error> {
    // A claim older than any send can take means this stopped part way, so it may have gone out.
    client.execute(
        "UPDATE sepia.public_messages SET state = 'unknown', problem = 'The worker stopped while sending this, so it may have gone out. It isn''t sent again.'
         WHERE state = 'sending' AND next_attempt < now() - interval '5 minutes'",
        &[],
    )?;
    let mut out = Vec::new();
    for _ in 0..MOST_PER_ROUND {
        let claimed = client.query_opt(
            "UPDATE sepia.public_messages SET state = 'sending', attempts = attempts + 1, next_attempt = now()
             WHERE id = (SELECT id FROM sepia.public_messages WHERE state = 'waiting' AND next_attempt <= now() ORDER BY id LIMIT 1 FOR UPDATE SKIP LOCKED)
             RETURNING id, link_id, kind, system, app_url, subject, body, document_id, attempts",
            &[],
        )?;
        let Some(row) = claimed else { break };
        let (id, link, kind, system, app_url): (i64, i64, String, String, String) = (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4));
        let (subject, body, document, attempts): (String, String, Option<String>, i32) = (row.get(5), row.get(6), row.get(7), row.get(8));
        let finish = |client: &mut Client, state: &str, problem: Option<&str>, message_id: Option<&str>| {
            client.execute(
                "UPDATE sepia.public_messages SET state = $2, problem = $3, message_id = $4, sent_at = CASE WHEN $2 = 'sent' THEN now() END WHERE id = $1",
                &[&id, &state, &problem, &message_id],
            )
        };
        let state = client.query_opt(
            "SELECT address, token_hash IS NOT NULL, revoked_at IS NOT NULL, signed_at IS NOT NULL, locked_at IS NOT NULL, expires_at < now(), confirmed_at IS NOT NULL, object_type, object_id
             FROM sepia.public_links WHERE id = $1",
            &[&link],
        )?;
        let Some(state) = state else {
            finish(client, "dropped", Some("Its link isn't there."), None)?;
            continue;
        };
        let (address, sent, revoked, signed, locked, expired, confirmed): (String, bool, bool, bool, bool, bool, bool) = (state.get(0), state.get(1), state.get(2), state.get(3), state.get(4), state.get(5), state.get(6));
        let records = vec![format!("{}/{}", state.get::<_, String>(7), state.get::<_, String>(8))];
        let still = match kind.as_str() {
            "link" => !sent && !revoked && !signed && !locked && !expired,
            "code" => sent && !revoked && !signed && !locked && !expired && !confirmed,
            "signed" => signed,
            _ => false,
        };
        if !still {
            finish(client, "dropped", Some("Its link was revoked, ended or used since this was queued."), None)?;
            out.push(json!({ "public_message": id, "state": "dropped" }));
            continue;
        }
        // The secret or the code is made now, and only its hash is kept, before anything leaves.
        let text = match kind.as_str() {
            "link" => {
                let secret = links::new_secret();
                client.execute("UPDATE sepia.public_links SET token_hash = $2, sent_at = now() WHERE id = $1", &[&link, &links::secret_hash(&secret)])?;
                body.replace(LINK_BLANK, &format!("{app_url}/sign/{secret}"))
            }
            "code" => {
                let code = links::new_code();
                client.execute(
                    "UPDATE sepia.public_links SET code_hash = $2, code_sent_at = now(), codes_sent = codes_sent + 1 WHERE id = $1",
                    &[&link, &links::code_hash(link, &code)],
                )?;
                body.replace(CODE_BLANK, &code)
            }
            _ => body.clone(),
        };
        let mut params = json!({ "to": address, "subject": subject, "text": text });
        if let Some(document) = &document {
            let file = client.query_opt(
                "SELECT d.filename, f.bytes FROM sepia.documents d JOIN sepia.attachment_files f ON f.document_id = d.id WHERE d.id = $1",
                &[document],
            )?;
            if let Some(file) = file {
                let (name, bytes): (String, Vec<u8>) = (file.get(0), file.get(1));
                params["attachments"] = json!([{ "filename": name, "mime_type": "application/pdf", "content_base64": base64::engine::general_purpose::STANDARD.encode(bytes) }]);
            }
        }
        let logged = |client: &mut Client, outcome: &str| {
            // What leaves the firm is on the record before it leaves: which link, what kind, to which system.
            let args = json!({ "public_message": id, "link": link, "kind": kind, "system": system, "operation": "send", "attempt": attempts });
            let empty: Vec<String> = Vec::new();
            let entry = sepia_engine::audit::Entry { actor_id: "outbox", level: -1, compartments: &empty, model_version: &compiled.version, tool: "outbox", args: &args, outcome, records: &records, withheld: &empty, ..Default::default() };
            sepia_engine::audit::write(client, &entry)
        };
        logged(client, "sending")?;
        let written = connectors.write(&system, &connector_of(compiled, &system), "send", &params, &format!("sepia-public-{id}"));
        let ended = match written {
            Written::Done(result) => {
                finish(client, "sent", None, result["message_id"].as_str())?;
                "sent"
            }
            Written::Rejected(why) => {
                finish(client, "failed", Some(&why), None)?;
                "failed"
            }
            Written::Unsure(why) => {
                finish(client, "unknown", Some(&why), None)?;
                "unknown"
            }
        };
        // A link or a code that didn't go opens nothing.
        if ended == "failed" {
            match kind.as_str() {
                "link" => client.execute("UPDATE sepia.public_links SET token_hash = NULL, sent_at = NULL WHERE id = $1", &[&link])?,
                "code" => client.execute("UPDATE sepia.public_links SET code_hash = NULL WHERE id = $1", &[&link])?,
                _ => 0,
            };
        }
        let event = match (kind.as_str(), ended) {
            ("link", "sent") => Some("sent"),
            ("code", "sent") => Some("code_sent"),
            ("signed", "sent") => Some("signed_copy_sent"),
            (_, "failed") => Some("not_sent"),
            _ => None,
        };
        if let Some(event) = event {
            client.execute("INSERT INTO sepia.public_link_events (link_id, event, detail) VALUES ($1, $2, $3)", &[&link, &event, &json!({ "kind": kind })])?;
        }
        logged(client, ended)?;
        out.push(json!({ "public_message": id, "kind": kind, "state": ended }));
    }
    Ok(out)
}
