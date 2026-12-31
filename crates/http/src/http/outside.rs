//! What's opened without an account: a signing link, a request form, an embedded board, the identity provider's own
//! calls, and MCP, which only ever takes a token.

use super::request::*;
use super::App;
use super::sign_in::{audit, login_cookie};
use sepia_engine::places::Places;
use sepia_engine::Engine;
use serde_json::{Value, json};
use tiny_http::{Method, Request, Response};

/// Reads a chat webhook's body (up to `LONGEST_BODY + 1`) and headers, and passes an early-ACK responder.
fn webhook(mut request: Request, handle: impl FnOnce(&sepia_core::webhook::InboundRequest, &mut dyn FnMut(u16, &Value))) {
    use std::io::Read;
    let mut body = String::new();
    let read = request.as_reader().take(sepia_core::webhook::LONGEST_BODY + 1).read_to_string(&mut body);
    let headers = request
        .headers()
        .iter()
        .map(|h| (h.field.as_str().as_str().to_string(), h.value.as_str().to_string()))
        .collect();
    if read.is_err() {
        let json = tiny_http::Header::from_bytes("Content-Type", "application/json").expect("a valid header");
        let _ = request.respond(Response::from_string(json!({ "error": "bad_request" }).to_string()).with_status_code(400).with_header(json));
        return;
    }
    let inbound = sepia_core::webhook::InboundRequest { body, headers };
    let mut slot = Some(request);
    let mut send = |status: u16, body: &Value| {
        if let Some(req) = slot.take() {
            let json = tiny_http::Header::from_bytes("Content-Type", "application/json").expect("a valid header");
            let _ = req.respond(Response::from_string(body.to_string()).with_status_code(status).with_header(json));
        }
    };
    handle(&inbound, &mut send);
}

/// Answers what opens without an account, or gives the request back. A chat service signs what it sends, which stands
/// in for an account until it names a linked person.
pub(super) fn route(engine: &mut Engine<'_>, app: &App, request: Request, method: &Method, url: &str, places: &Places) -> Option<Request> {
    let post = *method == Method::Post;
    // The firm's identity provider keeps its people and groups here over SCIM, signed in with the SCIM token alone.
    if let Some(rest) = request.url().strip_prefix("/scim/v2/").map(str::to_string) {
        scim_route(engine, app, request, &rest);
    } else if post && let Some(which) = url.strip_prefix("/api/slack/") {
        webhook(request, |req, send| sepia_engine::slack::inbound(engine, req, which, places, send));
    } else if post && url == "/api/discord/interactions" {
        webhook(request, |req, send| sepia_engine::discord::inbound(engine, req, places, send));
    } else if post && url == "/api/teams/messages" {
        webhook(request, |req, send| sepia_engine::teams::inbound(engine, req, places, send));
    } else if let Some(rest) = url.strip_prefix("/api/public/") {
        // A link for people outside opens one record's signing page, and a request form one form, each as itself.
        public_route(engine, app, request, method, rest);
    } else if *method == Method::Get && let Some(secret) = url.strip_prefix("/api/embed/") {
        // An embedded board is opened by its secret, which opens only that board.
        embedded_board(engine, app, request, secret);
    } else if url == "/api/mcp" {
        // MCP over Streamable HTTP, signed in with a bearer token alone: a browser's sign-in is never an AI's.
        mcp_route(engine, app, request, method);
    } else {
        return Some(request);
    }
    None
}

/// What every public page opens when it opens nothing: the same for an expired, a revoked and a mistyped link.
fn opens_nothing() -> Value {
    json!({ "error": "not_found", "message": "This link doesn't open anything.", "fix": "Ask whoever sent it for a new one." })
}

/// The refusals a person outside is told as they are, each written for them. Anything else, such as the store failing
/// or an action's own check, is told as something that couldn't be done, so nothing of Sepia's insides reaches them.
const TOLD_OUTSIDE: [&str; 10] = ["not_found", "wait", "too_many_codes", "not_confirmed", "not_agreed", "no_name", "missing", "too_long", "bad_value", "cant_send"];

/// A signing link's or a request form's page, as the link or form itself.
fn public_route(engine: &mut Engine<'_>, app: &App, mut request: Request, method: &Method, rest: &str) {
    let from = source(app, &request);
    if !sepia_engine::public::LIMITER.allow(&from) {
        return reply(request, 429, &json!({ "error": "too_many", "message": "Too many requests came from here just now.", "fix": "Wait a minute, then try again." }));
    }
    // A change only counts from Sepia's own page, which another site's page can't pretend to be.
    if *method != Method::Get && !from_sepia(&request) {
        return reply(request, 403, &json!({ "error": "not_from_sepia", "message": "This has to come from Sepia's own page.", "fix": "Open the link you were sent." }));
    }
    let parts: Vec<String> = rest.split('/').map(percent_decoded).collect();
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    let (reader, tool, args) = match parts.as_slice() {
        ["sign", secret, what @ ..] => {
            let Some(reader) = sepia_engine::public::link_reader(&mut engine.client, &engine.compiled.ontology, secret) else {
                // A secret that's no link's goes on the record, without the secret.
                audit(engine, None, "anonymous", "public_page", &json!({ "source": from }), "not_found");
                return reply(request, 404, &opens_nothing());
            };
            let (tool, args) = match (method, what) {
                (Method::Get, []) => ("public_page", json!({})),
                (Method::Get, ["document"]) => ("public_document", json!({})),
                (Method::Post, ["code"]) => ("public_send_code", json!({})),
                (Method::Post, ["confirm"] | ["sign"]) => {
                    let body = match body_of(&mut request) {
                        Ok(body) => body,
                        Err(why) => return reply(request, 400, &why),
                    };
                    if what.first() == Some(&"confirm") {
                        ("public_confirm", json!({ "one_time_code": body["code"].as_str().unwrap_or_default() }))
                    } else {
                        // Where it was signed from is kept only as a hash, never the address itself.
                        ("public_sign", json!({ "name": body["name"], "agree": body["agree"], "from": sepia_gateway::links::address_hash(secret, &from) }))
                    }
                }
                _ => return reply(request, 404, &opens_nothing()),
            };
            (reader, tool, args)
        }
        ["form", slug] => {
            let Some(reader) = sepia_engine::public::form_reader(&mut engine.client, &engine.compiled.ontology, slug) else {
                audit(engine, None, "anonymous", "public_form", &json!({ "source": from }), "not_found");
                return reply(request, 404, &opens_nothing());
            };
            match method {
                Method::Get => (reader, "public_form", json!({})),
                Method::Post => match body_of(&mut request) {
                    Ok(body) => (reader, "public_request", json!({ "values": body["values"] })),
                    Err(why) => return reply(request, 400, &why),
                },
                _ => return reply(request, 404, &opens_nothing()),
            }
        }
        _ => return reply(request, 404, &opens_nothing()),
    };
    if !sepia_engine::public::LIMITER.allow_page(&reader.id) {
        return reply(request, 429, &json!({ "error": "too_many", "message": "Too many people are asking for this page just now.", "fix": "Wait a minute, then try again." }));
    }
    engine.set_through(Some("public"));
    let answer = engine.call(&reader, tool, &args);
    engine.set_through(None);
    if let Some(code) = answer["error"].as_str() {
        return match code {
            "not_found" => reply(request, 404, &opens_nothing()),
            told if TOLD_OUTSIDE.contains(&told) => reply(request, 400, &answer),
            other => {
                eprintln!("sepia: a public {tool} was refused with {other}");
                reply(request, 409, &json!({ "error": "cant", "message": "This couldn't be done just now.", "fix": "Try again in a few minutes, or ask whoever sent you the link." }))
            }
        };
    }
    if tool != "public_document" {
        return reply(request, 200, &answer);
    }
    use base64::Engine as _;
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(answer["content_base64"].as_str().unwrap_or_default()) else {
        return reply(request, 404, &opens_nothing());
    };
    let name = file_name(answer["filename"].as_str().unwrap_or("document.pdf"));
    let how = if query_param(request.url(), "download").is_some() { "attachment" } else { "inline" };
    let headers = vec![
        header("Content-Type", "application/pdf"),
        header("Content-Disposition", &format!("{how}; filename=\"{name}\"")),
        header("Referrer-Policy", "no-referrer"),
        header("Content-Security-Policy", "default-src 'none'; frame-ancestors 'self'"),
    ];
    send(request, Response::from_data(bytes), headers);
}

/// An embedded board, read through `export` as whoever is looking. Only Sepia's own sign-in says who that is, never the
/// page it's embedded in, which could claim anyone. A browser that sends no sign-in, as one showing the board inside
/// another site's page does, because the cookie is only ever sent to Sepia's own site, reads it as the embed itself:
/// cleared for the level it was made for, and nothing above it.
fn embedded_board(engine: &mut Engine<'_>, app: &App, request: Request, secret: &str) {
    let gone = json!({ "error": "not_found", "message": "This embed has been stopped, its maker can no longer sign in, or its address is wrong.", "fix": "Ask the board's owner for a new embed address." });
    let Some((embed, board, level)) = sepia_engine::tools::exports::embed_for(&mut engine.client, &engine.compiled.ontology, secret) else {
        // A wrong or stopped secret goes on the record, without the secret.
        let from = source(app, &request);
        audit(engine, None, "anonymous", "embed", &json!({ "source": from }), "not_found");
        return reply(request, 404, &gone);
    };
    let viewer = login_cookie(&request).and_then(|login| engine.signed_in(&login).ok()).filter(|a| a.kind == "person" && a.via.is_none());
    let signed_in = viewer.is_some();
    let reader = viewer.unwrap_or_else(|| sepia_engine::tools::exports::embed_reader(embed, level, engine.compiled.ontology.levels.len()));
    engine.set_through(Some(&format!("embed:{embed}")));
    let mut read = engine.call(&reader, "export", &json!({ "board": board }));
    engine.set_through(None);
    if read["error"] == "not_found" {
        return reply(request, 404, &gone);
    }
    read["signed_in"] = json!(signed_in);
    reply(request, 200, &read);
}

/// `/scim/v2/...` (see `scim`): its answers are `application/scim+json`.
fn scim_route(engine: &mut Engine<'_>, app: &App, mut request: Request, rest: &str) {
    let method = request.method().as_str().to_ascii_uppercase();
    let token = bearer(&request);
    let from = source(app, &request);
    let body = body_of(&mut request);
    let (status, answer) = crate::scim::handle(engine, &method, rest, token.as_deref(), body, &from);
    let text = if status == 204 { String::new() } else { answer.to_string() };
    let mut headers = Vec::new();
    if status != 204 {
        headers.push(header("Content-Type", "application/scim+json"));
    }
    if status == 401 {
        headers.push(header("WWW-Authenticate", "Bearer realm=\"sepia-scim\""));
    }
    send(request, Response::from_data(text).with_status_code(status), headers);
}

/// `/api/mcp`: MCP over Streamable HTTP (see `mcp::http`), signed in with a bearer token alone. A page in another
/// site's tab can't use it: a request that says it came from a page is refused unless that page is Sepia's own.
fn mcp_route(engine: &mut Engine<'_>, app: &App, mut request: Request, method: &Method) {
    if let Some(origin) = header_value(&request, "Origin") {
        let host = header_value(&request, "Host").unwrap_or_default();
        let from = origin.split_once("://").map(|(_, rest)| rest).unwrap_or(origin);
        if from != host {
            return reply(request, 403, &json!({ "error": "not_from_sepia", "message": "MCP is for an AI's client, not a page in a browser.", "fix": "Connect your AI with the address and a token from Settings, Profile." }));
        }
    }
    let challenge = header("WWW-Authenticate", "Bearer realm=\"sepia-mcp\"");
    let Some(token) = bearer(&request) else {
        return reply_with(request, 401, &json!({ "error": "not_authorised", "message": "Give a token as a bearer token.", "fix": "Make a token for your AI in Settings, Profile." }), vec![challenge]);
    };
    match engine.authenticate(&token) {
        Ok(_) => {}
        Err(e) if e.downcast_ref::<postgres::Error>().is_some() => return reply(request, 503, &store_unavailable()),
        Err(_) => {
            let id = sepia_engine::actors::id_of(&mut engine.client, &token).unwrap_or_else(|| "unknown".to_string());
            let from = source(app, &request);
            audit(engine, None, &id, "mcp", &json!({ "source": from }), "not_authorised");
            return reply_with(request, 401, &json!({ "error": "not_authorised", "message": "This token can't be used: it was revoked, or its account was." , "fix": "Make a new token in Settings, Profile." }), vec![challenge]);
        }
    }
    let session = header_value(&request, "Mcp-Session-Id").map(str::to_string);
    match *method {
        Method::Post => {
            let accepts_stream = header_value(&request, "Accept").is_some_and(|a| a.contains("text/event-stream"));
            let body = match body_of(&mut request) {
                Ok(body) => body.to_string(),
                Err(why) => return reply(request, 400, &why),
            };
            let answer = crate::mcp::http::post(engine, &token, session.as_deref(), accepts_stream, &body);
            let headers = [answer.content_type.map(|kind| header("Content-Type", kind)), answer.session.map(|session| header("Mcp-Session-Id", &session))];
            send(request, Response::from_data(answer.body).with_status_code(answer.status), headers.into_iter().flatten().collect());
        }
        Method::Delete => match session {
            Some(sid) if crate::mcp::http::end(&sid, &token) => {
                let _ = request.respond(Response::from_string(String::new()).with_status_code(204));
            }
            _ => reply(request, 404, &json!({ "error": "not_found", "message": "There's no such session, or it isn't yours." })),
        },
        // Sepia doesn't open a stream of its own here: everything comes as the answer to a POST.
        _ => reply_with(request, 405, &json!({ "error": "not_allowed", "message": "Send MCP's messages with POST.", "fix": "Use POST, or DELETE to end a session." }), vec![header("Allow", "POST, DELETE")]),
    }
}
