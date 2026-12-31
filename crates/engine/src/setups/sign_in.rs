//! Signing in with the firm's identity provider, and where the audit log is sent.

use super::*;
use crate::actors::Actor;
use crate::engine::Engine;
use crate::oidc;
use sepia_gateway::{hosts, keys};
use serde_json::{Value, json};

// Sign-in

fn sign_in_name(id: &str) -> &'static str {
    match id {
        "entra" => "Microsoft",
        "okta" => "Okta",
        "google" => "Google",
        _ => "your company account",
    }
}

/// The provider's issuer, from what was given: Entra's from the firm's domain, Okta's from its domain, Google's own,
/// or the issuer typed for any other.
pub(super) fn issuer(id: &str, fields: &Value) -> Result<String, Value> {
    match id {
        "entra" => {
            let login = api_base(fields, "login_url", oidc::MICROSOFT_LOGIN, oidc::MICROSOFT_HOSTS)?;
            let domain = typed(fields, "domain", "Microsoft domain")?.ok_or_else(|| no("missing_field", "Give the firm's Microsoft domain.", "It's the domain in the firm's email addresses, such as acme.example."))?;
            let tenant = tenant_of(&login, &domain.to_lowercase())?;
            Ok(format!("{login}/{tenant}/v2.0"))
        }
        "okta" => {
            let domain = typed(fields, "domain", "Okta domain")?.ok_or_else(|| no("missing_field", "Give your Okta domain.", "It's the address you sign in to Okta at, such as acme.okta.com."))?;
            let url = if domain.contains("://") { domain.trim_end_matches('/').to_string() } else { format!("https://{}", domain.trim_end_matches('/')) };
            let host = hosts::parse(&url).map(|a| a.host).unwrap_or_default();
            let local = hosts::local_allowed() && hosts::is_local(&host);
            if !(host.ends_with(".okta.com") || host.ends_with(".oktapreview.com") || host.ends_with(".okta-emea.com") || local) {
                return Err(no("not_its_host", "That isn't an Okta domain.", "It ends in .okta.com, such as acme.okta.com."));
            }
            Ok(url)
        }
        "google" => Ok(fields["issuer_url"].as_str().filter(|u| hosts::local_allowed() && hosts::is_local_url(u)).unwrap_or("https://accounts.google.com").trim_end_matches('/').to_string()),
        _ => {
            let url = typed(fields, "issuer", "Issuer address")?.ok_or_else(|| no("missing_field", "Give the issuer address.", "It's in your provider's OpenID Connect settings, starting https://."))?;
            Ok(url.trim_end_matches('/').to_string())
        }
    }
}

pub(super) fn check_sign_in(id: &str, fields: &Value) -> Result<Value, Value> {
    let issuer = issuer(id, fields)?;
    let parsed = hosts::parse(&issuer);
    if !parsed.as_ref().is_some_and(|a| a.https || (hosts::local_allowed() && hosts::is_local(&a.host))) {
        return Err(no("needs_https", "The issuer has to start with https://.", "Copy it from your provider's OpenID Connect settings."));
    }
    typed(fields, "client_id", "Client ID")?.ok_or_else(|| no("missing_field", "Give the client ID.", "It's on the app you registered for Sepia, in the provider."))?;
    let meta = call("GET", &format!("{issuer}/.well-known/openid-configuration"), &[], None, sign_in_name(id))?;
    if !meta.ok() || meta.body["issuer"].as_str().map(|i| i.trim_end_matches('/')) != Some(issuer.as_str()) {
        return Err(no("refused", format!("{} doesn't answer as that issuer.", sign_in_name(id)), "Check the domain or issuer, then try again."));
    }
    let host = parsed.map(|a| a.host).unwrap_or_default();
    Ok(json!({ "line": format!("{} answers, at {host}", if id == "oidc" { "Your provider" } else { sign_in_name(id) }), "issuer": issuer }))
}

pub(super) fn on_sign_in(engine: &mut Engine<'_>, actor: &Actor, id: &str, body: &Value) -> Result<Value, Value> {
    let fields = &body["fields"];
    let found = check_sign_in(id, fields)?;
    let origin = origin(body)?;
    let issuer = found["issuer"].as_str().unwrap_or_default().to_string();
    let secret = typed(fields, "client_secret", "Client secret")?;
    if secret.is_none() && keys::value(oidc::SECRET_SLOT).is_none() && keys::open_sealed(&mut engine.client, oidc::SECRET_SLOT, &oidc::sign_in_use(&issuer)).is_none() {
        return Err(no("missing_field", "Paste the client secret.", "It's on the app you registered for Sepia, in the provider."));
    }
    let config = json!({
        "provider": id, "name": sign_in_name(id), "issuer": issuer, "client_id": typed(fields, "client_id", "Client ID")?, "secret_env": oidc::SECRET_SLOT,
        "claim": "email", "redirect": origin,
    });
    oidc::set_config(&mut engine.client, &config).map_err(|why| no("refused", why, "Check the fields, then turn it on again."))?;
    seal_given(engine, actor, &[(oidc::SECRET_SLOT, secret)], &oidc::sign_in_use(&issuer))?;
    Ok(json!({ "on": id, "line": found["line"] }))
}

// The audit log's sink

pub(super) fn check_siem(engine: &mut Engine<'_>, fields: &Value) -> Result<(Value, crate::audit::Sink), Value> {
    let fix = "Give the https address your SIEM takes events at, such as https://siem.acme.example/collect.";
    let url = typed(fields, "url", "Address")?.ok_or_else(|| no("missing_field", "Give the SIEM's address.", fix))?.to_string();
    if let Some(why) = crate::audit::sink_refused(&url) {
        let fix = format!("{fix} A SIEM on Sepia's own server or the firm's network needs SEPIA_ALLOW_LOCAL_SERVICES=1 where Sepia runs.");
        return Err(no("refused_address", format!("Sepia won't send the audit log there: {why}."), fix));
    }
    let auth = crate::audit::Auth::parse(fields["auth"].as_str().unwrap_or("bearer")).ok_or_else(|| no("bad_field", "Choose a bearer token or an HMAC key.", "Pick how batches prove they're from Sepia."))?;
    let host = hosts::parse(&url).map(|a| a.host).unwrap_or_default();
    let token = key(engine, fields, "token", "Token", crate::audit::SINK_SLOT, &crate::audit::sink_use(&host))?;
    let token = needed(token, "token", "Paste the token or key your SIEM gave Sepia. A token sealed for another address doesn't go to this one.")?;
    let sink = crate::audit::Sink { url, host: host.clone(), auth };
    match crate::audit::post(&sink, &token, &crate::audit::batch_body(&[])) {
        Ok(status) if (200..300).contains(&status) => Ok((json!({ "line": format!("{host} took a test batch"), "host": host }), sink)),
        Ok(status) => Err(no("not_taken", format!("{host} answered, but didn't take Sepia's test batch ({status})."), "Check the token, and whether it's a bearer token or an HMAC key, then check again.")),
        Err(code) => Err(no(code, format!("{host}: {}", crate::audit::problem_words(code)), "Check the address, and that Sepia's server can reach it, then check again.")),
    }
}

pub(super) fn on_siem(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Result<Value, Value> {
    let fields = &body["fields"];
    let (found, sink) = check_siem(engine, fields)?;
    seal_given(engine, actor, &[(crate::audit::SINK_SLOT, typed(fields, "token", "Token")?)], &crate::audit::sink_use(&sink.host))?;
    let config = json!({ "url": sink.url, "host": sink.host, "auth": sink.auth.name(), "line": found["line"], "set_by": actor.id });
    engine
        .client
        .execute("INSERT INTO sepia.settings (key, value) VALUES ('siem', $1) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value", &[&config])
        .map_err(|_| no("failed", "The sink couldn't be kept.", "Try again in a minute."))?;
    Ok(json!({ "on": SIEM, "line": found["line"] }))
}

/// The sink's tile and manage view: where it sends, how batches prove they're from Sepia, how far the log has gone,
/// and how the last try went, as a plain code put in words. Never the token, or what the SIEM said.
pub(super) fn siem_state(engine: &mut Engine<'_>) -> Value {
    let Some(sink) = crate::audit::sink(&mut engine.client) else {
        return json!({ "on": false, "given": { "token": given(engine, crate::audit::SINK_SLOT, "") } });
    };
    let state = engine.client.query_opt("SELECT sent_id, problem, sent_seq = (SELECT coalesce(max(seq), 0) FROM sepia.audit_seals) AND NOT EXISTS (SELECT 1 FROM sepia.audit_waiting) FROM sepia.audit_sink WHERE one", &[]).ok().flatten();
    let (sent, problem, all): (i64, Option<String>, bool) = state.map(|r| (r.get(0), r.get(1), r.get(2))).unwrap_or((0, None, false));
    let last: i64 = engine.client.query_one("SELECT coalesce(max(id), 0) FROM sepia.audit", &[]).map(|r| r.get(0)).unwrap_or(0);
    let sent_line = if sent == 0 { "Nothing yet".to_string() } else if all { format!("Every entry, up to #{sent}") } else { format!("Up to #{sent}, of #{last}") };
    let proof = match sink.auth {
        crate::audit::Auth::Bearer => "A bearer token",
        crate::audit::Auth::Hmac => "An HMAC signature",
    };
    let last_try = problem.as_deref().map(crate::audit::problem_words).unwrap_or(if sent == 0 { "Waiting for the outbox" } else { "Taken" });
    json!({
        "on": true,
        "host": sink.host,
        "auth": sink.auth.name(),
        "summary": sink.host,
        "pairs": [["Sends to", sink.host], ["Proves it with", proof], ["Sent", sent_line], ["Last batch", last_try]],
        "problem": problem.is_some(),
        "given": { "token": given(engine, crate::audit::SINK_SLOT, &crate::audit::sink_use(&sink.host)) },
    })
}

/// The tenant of a firm's Microsoft domain, from Microsoft's own description of it.
pub fn tenant_of(login: &str, domain: &str) -> Result<String, Value> {
    if domain.is_empty() || !domain.contains('.') || !domain.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return Err(no("bad_field", "That isn't a domain.", "Give the firm's Microsoft domain, such as acme.example, as in its email addresses."));
    }
    let meta = call("GET", &format!("{login}/{domain}/v2.0/.well-known/openid-configuration"), &[], None, "Microsoft's sign-in")?;
    let issuer = meta.body["issuer"].as_str().unwrap_or_default();
    let tenant = issuer.trim_end_matches('/').trim_end_matches("/v2.0").rsplit('/').next().unwrap_or_default().to_string();
    if !meta.ok() || tenant.len() != 36 || !tenant.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return Err(no("no_tenant", format!("Microsoft doesn't know {domain}."), "Check the domain is the one in the firm's Microsoft 365 email addresses."));
    }
    Ok(tenant)
}
