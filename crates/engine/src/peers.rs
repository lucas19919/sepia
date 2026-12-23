//! Private hosts pinned per source: a firm's own hardware, such as a NAS on Tailscale
//! (`100.64.0.0/10`), WireGuard or its LAN, reached in production by the one source it's pinned for.
//!
//! In production (`SEPIA_PROD=1`) a source's connector never reaches a private address unless an admin has pinned
//! exactly that `host:port` for that source in `sepia.private_peers`. Another source can't use the pin, another port on
//! the same host isn't pinned, a cloud's metadata service is never pinned or reached, and this machine isn't pinned
//! either. The rule is `sepia_gateway::hosts::source_refused`: the engine checks a login against it before it's sealed,
//! the worker hands the pin to the connector as `SEPIA_PRIVATE_PEER`, and the connector checks it again as it connects,
//! following no redirect. Outside production a developer's machine reaches its own network as it always did.
//!
//! Pinning and unpinning are `POST /api/manager/sources/peer`, for whoever may manage sources (they may manage and have
//! Build), and always need a person, never an agent. Each is on the audit log, with the source,
//! host and port, which aren't secret.

use crate::Engine;
use crate::actors::Actor;
use crate::manager;
use sepia_gateway::hosts::{self, Peer};
use serde_json::{Value, json};

fn no(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into(), "fix": fix.into() })
}

/// The private host pinned for a source, if there is one.
pub fn pinned(client: &mut postgres::Client, source: &str) -> Option<Peer> {
    let row = client.query_opt("SELECT host, port FROM sepia.private_peers WHERE source = $1", &[&source]).ok().flatten()?;
    let port: i32 = row.get(1);
    Some(Peer { host: row.get(0), port: u16::try_from(port).ok()? })
}

/// A source's pin as its line shows it: `host:port`, or none.
pub fn line(client: &mut postgres::Client, source: &str) -> Value {
    pinned(client, source).map(|p| json!(p.written())).unwrap_or(Value::Null)
}

/// Why a source's connector may not reach `host:port`, in production by this source's pin, if it mayn't.
pub fn refused(client: &mut postgres::Client, source: &str, host: &str, port: u16) -> Option<String> {
    refused_in(client, source, host, port, hosts::in_production())
}

/// The same, in production or not as `production` says, which a test can't set for the whole process.
pub fn refused_in(client: &mut postgres::Client, source: &str, host: &str, port: u16, production: bool) -> Option<String> {
    let pin = pinned(client, source);
    hosts::source_refused(host, port, pin.as_ref(), production)
}

/// `POST /api/manager/sources/peer`: `{ "name": SOURCE, "host": HOST, "port": PORT }` pins that private host for the
/// source, replacing any pin it had, and `{ "name": SOURCE, "host": null }` takes its pin away.
pub fn pin(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    let name = body["name"].as_str().unwrap_or_default().trim().to_string();
    let unpin = body.get("host").is_none_or(Value::is_null);
    let host = body["host"].as_str().map(|h| h.trim().trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase());
    let port = body["port"].as_u64();
    let asked = json!({ "name": name, "host": host, "port": port });
    // A person, never an agent or someone acting through one: pinning opens the firm's own network to a source.
    if actor.kind != "person" || actor.via.is_some() {
        engine.log_helper(actor, "manager.source.pin", &asked, "refused");
        return no("people_only", "Pinning a private host is for a person, never an agent.", "Ask whoever manages Sepia to pin it, signed in.");
    }
    let what = if unpin { "source.unpin" } else { "source.pin" };
    if let Err(no) = manager::sourcing(engine, actor, what, &asked) {
        return no;
    }
    if !crate::sources::is_a_plain_name(&name) {
        return no("bad_source", "A source's name is lowercase letters, digits and underscores, starting with a letter.", "Give the name of the source to pin a host for, such as lake.");
    }
    if unpin {
        return match engine.client.execute("DELETE FROM sepia.private_peers WHERE source = $1", &[&name]) {
            Ok(_) => json!({ "ok": true, "source": name, "peer": null }),
            Err(_) => no("not_kept", "The pin couldn't be taken away, so nothing changed.", "Try again in a minute."),
        };
    }
    let Some(host) = host.filter(|h| !h.is_empty()) else {
        return no("bad_host", "Say which host to pin.", "Give the host's private address or name, such as 100.64.0.7 or nas.tailnet.ts.net, and its port.");
    };
    let Some(port) = port.and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0) else {
        return no("bad_port", "Say which port to pin.", "Give the port the system answers on, from 1 to 65535, such as 22 for SFTP or 443 for WebDAV.");
    };
    if let Some(why) = hosts::pin_refused(&host, port) {
        return no("not_pinnable", format!("That host can't be pinned: {why}."), "Pin a private address on Tailscale, WireGuard or the firm's network, or the name Sepia's server knows it by.");
    }
    let port_number = i32::from(port);
    let kept = engine.client.execute(
        "INSERT INTO sepia.private_peers (source, host, port, pinned_by) VALUES ($1, $2, $3, $4)
         ON CONFLICT (source) DO UPDATE SET host = EXCLUDED.host, port = EXCLUDED.port, pinned_by = EXCLUDED.pinned_by, pinned_at = now()",
        &[&name, &host, &port_number, &actor.id],
    );
    match kept {
        Ok(_) => json!({ "ok": true, "source": name, "peer": Peer { host, port }.written() }),
        Err(_) => no("not_kept", "The pin couldn't be kept, so nothing changed.", "Try again in a minute."),
    }
}
