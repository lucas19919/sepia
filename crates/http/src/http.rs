//! The API screens and other programs use, over HTTP. It holds no rules of its own: every request says who it's from
//! and goes through the same engine and guard as MCP. A program gives its token. A browser signs in with a name and
//! a password, and then sends the cookie it was given.
//!
//! - `POST /api/sign-in` with `name` and `password`, and `POST /api/sign-out`. Signing in is only taken from Sepia's own
//!   screens: as JSON, with `X-Sepia: 1`, which another site's page can't send.
//! - `GET /api/first-run` says whether the first admin can still be made, because nobody may manage Sepia yet, and
//!   `POST /api/first-run` with `code`, `name` and `password` makes them with the code from the server's log, and signs
//!   them in. Neither needs an account, and once anyone may manage Sepia, the `POST` is refused whatever code it gives.
//! - `GET /api/setup` and `POST /api/setup` are the guided first-run setup, only for the install's first admin
//!   until they finish it (see `setup`). `GET /api/invite/SECRET` says whom an invite's link is for, and `POST` with
//!   `password` keeps their password and signs them in; it needs no account, since the link opens only that.
//! - `GET /api/health` says whether Sepia can answer: its store answers and its worker is there. It needs no account,
//!   and says nothing else (see `production`).
//! - `GET /api/events` is a stream of live updates for whoever is signed in: notices with no data, each only a
//!   kind and, if they may read it, a type, so the screens open on it read their views again (see `events`).
//! - `GET /api/me` says who's signed in, at what clearance, what they can read, and which spaces their role shows.
//! - `POST /api/copilot` with `question`, `session` to follow up, `about` for what's on screen, and `model` for one
//!   picked from `GET /api/copilot/models`, asks the copilot.
//! - `GET /api/copilot/ID` reads a session again, and `GET /api/copilot` lists the person's own.
//! - `POST /tools/NAME` runs a tool, with its arguments as the body. `import` takes a file, so its body may be as long
//!   as a file put on a record; any other's is at most 1 MB.
//! - `GET /api/sdk?lang=ts|py` downloads the typed client, for someone who looks after the model, naming only the
//!   types, values, links, measures and actions they may read or run. It's the `sdk` tool, so it's on the audit log.
//! - `GET /api/agents` lists the agents the person may see, `POST` makes one, `GET /api/agents/ID` shows one and what it
//!   did, `GET /api/agents/ID/sessions/N` shows one session's calls, and `POST /api/agents/ID` changes it.
//! - `GET /api/ai/endpoints` names the model endpoints, for choosing one.
//! - `GET /api/access` and `POST /api/access` are Settings' directory (see `directory`): the SCIM token, made and
//!   shown once, and which groups map to which role and clearance. Only for whoever may manage.
//! - `/scim/v2/Users`, `/scim/v2/Groups` and `/scim/v2/ServiceProviderConfig` are SCIM 2.0, for the firm's identity
//!   provider (see `scim`). They need the SCIM token rather than an account, and every call is on the audit log.
//! - `GET /api/slack` says whether Slack is set up and whether the person is linked, and `POST` links them or sets it
//!   up. `POST /api/slack/events`, `/api/slack/commands` and `/api/slack/interactivity` are Slack's own, and need its
//!   signature rather than an account.
//! - `GET /api/discord` and `POST /api/discord` are the same for Discord. `POST /api/discord/interactions` is Discord's
//!   own, and needs its signature rather than an account.
//! - `GET /api/teams` and `POST /api/teams` are the same for Microsoft Teams. `POST /api/teams/messages` is the Bot
//!   Framework's, and needs its signed token rather than an account.
//! - `GET /api/dashboards` lists the person's dashboards, `POST` makes one, and `GET /api/dashboards/ID` or `home` runs one.
//!   `POST /api/dashboards/pin` pins a read, and `POST /api/charts/ID` moves, widens or removes a chart.
//! - `GET /api/manager/ontology` and `GET /api/manager/pipeline` are the manager's two views, `GET
//!   /api/manager/quarantine/TYPE` lists one type's failed rows, and `POST /api/manager/sync` runs a sync. `POST
//!   /api/manager/onboardings` starts an onboarding, `GET /api/manager/onboardings/NAME` shows one, and `POST` to it takes
//!   its next step. `POST /api/manager/sources/check` checks a source's login is set and it answers, before it's
//!   connected or again after. `POST /api/manager/sources/login` checks a login typed in Build's Connect and keeps it
//!   sealed, and `POST /api/manager/sources/sign-in` starts signing in with Salesforce, Google or Microsoft, which
//!   send the browser back to `GET /api/manager/sources/<salesforce|google|microsoft>/callback`. None of them ever gives
//!   a login back. A browser doesn't send Sepia's cookie when it comes from another site, so the way back first answers,
//!   to anyone, with a page that only comes back to it (see `come_back`), and does the rest signed in. `POST
//!   /api/manager/sources/peer` pins a private `host:port` for one source, which production reaches only then.
//!
//! - `/api/public/sign/SECRET` is a signing link's page: `GET` it, `GET .../document` for its PDF, and `POST`
//!   `.../code` to be emailed a code, `.../confirm` with `code`, and `.../sign` with `name` and `agree`.
//!   `/api/public/form/ADDRESS` is a request form: `GET` it, and `POST` with `values`. None needs an account: each acts
//!   as its link or form, which opens only its own page, through the guard and on the record (see `public`). Every one
//!   is rate-limited by the address it came from, and a change only comes from Sepia's own page, as JSON with
//!   `X-Sepia: 1`. A link that's expired, revoked or wrong opens the same `not_found`, which names nothing.
//! - `GET /api/embed/SECRET` reads an embedded board, as whoever is signed in to Sepia in that browser, or as the embed's
//!   own account, cleared for the level it was made for, when nobody is. It needs no account, since the secret opens
//!   only that one board, and `/embed/SECRET` is the one screen another site may show inside its own page.
//!
//! Anything else that's a `GET` is the app's own files, which need no account, because the sign-in screen is one. So
//! the API keeps to `/api/` and `/tools/`, and every other address is free to be a screen.

use sepia_engine::Engine;
use sepia_engine::live::Live;
use sepia_engine::manager::{self, Worker};
use sepia_engine::reason;
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tiny_http::{Header, Method, Request, Response, Server};

/// The most a request can hold. A question or a tool's arguments never need more.
const LONGEST_BODY: u64 = 1024 * 1024;

const COOKIE: &str = "sepia_login";

/// The cookie that shows a browser started the sign-in with the identity provider it's finishing (see `oidc`).
const OIDC_COOKIE: &str = "sepia_oidc";

/// Where the app's files are, how its cookie is set, and how the manager starts the worker.
pub struct App {
    pub dir: Option<PathBuf>,
    /// Only over HTTPS, which anything but this machine needs in front of it.
    pub secure_cookie: bool,
    pub worker: Option<Worker>,
    /// Behind a proxy, the address a request came from is the last one in its `X-Forwarded-For`, which the proxy
    /// adds. Set only when a proxy that adds it is in front, or anyone could claim any address.
    pub forwarded_for: bool,
}

thread_local! {
    /// Whether this thread answers over HTTPS, as `secure_cookie` says, so every answer tells the browser to keep to it.
    static OVER_HTTPS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// How long a browser keeps to HTTPS once told to: a year.
const HSTS: &str = "max-age=31536000";

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name, value).expect("these headers are valid")
}

fn reply_with(request: Request, status: u16, body: &Value, extra: Vec<Header>) {
    let mut response = Response::from_string(body.to_string()).with_status_code(status).with_header(header("Content-Type", "application/json"));
    // What one person read mustn't wait in a cache for the next.
    response.add_header(header("Cache-Control", "no-store"));
    // An answer is only ever what it says it is, never sniffed into a page.
    response.add_header(header("X-Content-Type-Options", "nosniff"));
    if OVER_HTTPS.with(std::cell::Cell::get) {
        response.add_header(header("Strict-Transport-Security", HSTS));
    }
    for h in extra {
        response.add_header(h);
    }
    let _ = request.respond(response);
}

fn reply(request: Request, status: u16, body: &Value) {
    reply_with(request, status, body, Vec::new());
}

/// What a request is told when the store can't be reached. It says nothing about why, which is in the server's log.
fn store_unavailable() -> Value {
    json!({ "error": "store_unavailable", "message": "Sepia can't reach its store just now.", "fix": "Try again in a minute. If it goes on, whoever runs Sepia should check the store is running." })
}

fn header_value<'r>(request: &'r Request, name: &str) -> Option<&'r str> {
    request.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str())
}

fn bearer(request: &Request) -> Option<String> {
    header_value(request, "Authorization").and_then(|v| v.strip_prefix("Bearer ")).map(|token| token.trim().to_string())
}

fn cookie(request: &Request, wanted: &str) -> Option<String> {
    let cookies = header_value(request, "Cookie")?;
    cookies.split(';').filter_map(|pair| pair.trim().split_once('=')).find(|(name, _)| *name == wanted).map(|(_, value)| value.to_string()).filter(|v| !v.is_empty())
}

/// Whether this is a system sending the browser back from signing in to it, such as Google.
fn comes_back(method: &Method, url: &str) -> bool {
    *method == Method::Get && url.strip_prefix("/api/manager/sources/").and_then(|r| r.strip_suffix("/callback")).is_some_and(sepia_engine::signing_in::is_system)
}

/// Sends a browser that came back from another site to the same address again. It leaves Sepia's cookie out of a request
/// another site's page started, and sends it with one Sepia's own page starts, so this page only starts that one. If
/// there's still no sign-in then, there isn't one in this browser, and it's sent to sign in.
fn come_back(request: Request, url: &str) {
    let query = request.url().split_once('?').map(|(_, q)| q.to_string()).unwrap_or_default();
    if query.split('&').any(|p| p == "again=1") {
        let why = query_text("Your sign-in to Sepia had ended, so nothing was connected. Sign in, then start again.");
        return reply_with(request, 302, &json!({}), vec![header("Location", &format!("/?sign_in_problem={why}"))]);
    }
    let query: String = query
        .chars()
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            '\'' => "&#39;".to_string(),
            c => c.to_string(),
        })
        .collect();
    let to = format!("{url}?again=1&amp;{query}");
    let page = format!("<!doctype html><meta charset=\"utf-8\"><title>Sepia</title><meta http-equiv=\"refresh\" content=\"0;url={to}\"><a href=\"{to}\">Sepia</a>");
    let mut response = Response::from_string(page)
        .with_header(header("Content-Type", "text/html; charset=utf-8"))
        .with_header(header("Cache-Control", "no-store"))
        .with_header(header("X-Content-Type-Options", "nosniff"))
        // The address holds the code, so it's told to nobody, and the page runs and loads nothing.
        .with_header(header("Referrer-Policy", "no-referrer"))
        .with_header(header("Content-Security-Policy", "default-src 'none'; frame-ancestors 'none'"));
    if OVER_HTTPS.with(std::cell::Cell::get) {
        response.add_header(header("Strict-Transport-Security", HSTS));
    }
    let _ = request.respond(response);
}

fn login_cookie(request: &Request) -> Option<String> {
    cookie(request, COOKIE)
}

/// Whether Sepia's own screens sent this: JSON, with `X-Sepia: 1`. Another site's page can post a form to Sepia, but
/// can't send JSON or add that header without asking first, and nothing here says yes.
fn from_sepia(request: &Request) -> bool {
    let json = header_value(request, "Content-Type").is_some_and(|v| v.trim().to_ascii_lowercase().starts_with("application/json"));
    json && header_value(request, "X-Sepia") == Some("1")
}

/// The address a request came from, for holding back one that keeps guessing passwords, and for the record.
fn source(app: &App, request: &Request) -> String {
    let forwarded = if app.forwarded_for { header_value(request, "X-Forwarded-For").and_then(|v| v.rsplit(',').next()).map(str::trim).filter(|v| !v.is_empty()) } else { None };
    match forwarded {
        Some(address) => address.to_string(),
        None => request.remote_addr().map(|a| a.ip().to_string()).unwrap_or_else(|| "unknown".to_string()),
    }
}

/// Puts a sign-in, a sign-out, or a request refused before it reached the guard on the record: who, if anyone is
/// known, and how it went. Never a password, token, secret or code.
fn audit(engine: &mut Engine<'_>, who: Option<&sepia_engine::Actor>, id: &str, tool: &str, args: &Value, outcome: &str) {
    // Nobody's clearance applies to someone refused, so their level is logged as -1, as a refused call's is.
    let (level, compartments): (i32, Vec<String>) = match who {
        Some(actor) => (actor.clearance.level as i32, actor.clearance.compartments.iter().cloned().collect()),
        None => (-1, Vec::new()),
    };
    let through = engine.through().map(str::to_string);
    let version = engine.compiled.version.clone();
    let entry = sepia_engine::audit::Entry { actor_id: &id, level, compartments: &compartments, model_version: &version, tool, args, outcome, through: through.as_deref(), ..Default::default() };
    if let Err(e) = engine.audit(&entry) {
        eprintln!("sepia: a {tool} couldn't be put on the record: {e}");
    }
}

/// The account someone just signed in as, at its clearance now, for the record.
fn account(engine: &mut Engine<'_>, id: &str) -> Option<sepia_engine::Actor> {
    sepia_engine::actors::current(&mut engine.client, &engine.compiled.ontology, id).ok()
}

/// Text made safe to put in an address's query.
fn query_text(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A path part as it was before the browser encoded it. A broken escape is kept as it is.
fn percent_decoded(part: &str) -> String {
    let bytes = part.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match (bytes[i], bytes.get(i + 1).copied().and_then(hex), bytes.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                i += 3;
            }
            (b, _, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query_param(url: &str, wanted: &str) -> Option<String> {
    let (_, query) = url.split_once('?')?;
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(k, _)| *k == wanted)
        .map(|(_, v)| percent_decoded(&v.replace('+', " ")))
        .filter(|v| !v.is_empty())
}

fn body_of(request: &mut Request) -> Result<Value, Value> {
    body_upto(request, LONGEST_BODY)
}

/// A JSON body of at most `longest` bytes.
fn body_upto(request: &mut Request, longest: u64) -> Result<Value, Value> {
    if request.body_length().is_some_and(|n| n as u64 > longest) {
        return Err(json!({ "error": "too_long", "message": "This request is too long." }));
    }
    let mut text = String::new();
    request.as_reader().take(longest + 1).read_to_string(&mut text).map_err(|_| json!({ "error": "bad_request", "message": "This request couldn't be read." }))?;
    if text.len() as u64 > longest {
        return Err(json!({ "error": "too_long", "message": "This request is too long." }));
    }
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(&text).map_err(|_| json!({ "error": "bad_request", "message": "This request isn't JSON." }))
}

/// The most a file put on a record may be sent as: 25 MB of bytes, as base64, with room for its name.
const LONGEST_UPLOAD: u64 = (sepia_engine::tools::attachments::MOST_BYTES as u64) / 3 * 4 + 64 * 1024;

/// A request's JSON body that may hold a file, up to `LONGEST_UPLOAD`.
fn upload_of(request: &mut Request) -> Result<Value, Value> {
    let too_long = || json!({ "error": "too_big", "message": "The file is larger than 25 MB, which is the most Sepia keeps on a record.", "fix": "Make it smaller, or keep it in the firm's file store." });
    if request.body_length().is_some_and(|n| n as u64 > LONGEST_UPLOAD) {
        return Err(too_long());
    }
    let mut text = String::new();
    request.as_reader().take(LONGEST_UPLOAD + 1).read_to_string(&mut text).map_err(|_| json!({ "error": "bad_request", "message": "This request couldn't be read." }))?;
    if text.len() as u64 > LONGEST_UPLOAD {
        return Err(too_long());
    }
    serde_json::from_str(&text).map_err(|_| json!({ "error": "bad_request", "message": "This request isn't JSON.", "fix": "Send the file as JSON with `name`, `mime_type` and `content_base64`." }))
}

/// A refusal's status: a record or file the person can't read is one that isn't there.
fn refused_status(answer: &Value) -> u16 {
    match answer["error"].as_str() {
        Some("not_found" | "withheld" | "unknown_type") => 404,
        Some("audit_failed" | "store_unavailable") => 503,
        _ => 400,
    }
}

/// The kinds a file is shown as in the dossier, rather than only downloaded: pictures and PDFs, which run nothing.
fn shown_inline(kind: &str) -> bool {
    matches!(kind, "application/pdf" | "image/png" | "image/jpeg" | "image/gif" | "image/webp")
}

/// `/api/records/TYPE/ID/attachments`: `GET` lists the files on a record, and `POST` with `name`, `mime_type` and
/// `content_base64` puts one on it. `GET .../attachments/DOCUMENT` gives one's bytes, as a download, or with `?inline=1`
/// shown in the page if it's a picture or a PDF. The type and id are each one part of the path, encoded. Each is a call
/// through the guard, and on the audit log: a record or file the person may not read is a 404, as a missing one is.
fn attachments_route(engine: &mut Engine, actor: &sepia_engine::Actor, mut request: Request, method: &Method, rest: &str) {
    let parts: Vec<String> = rest.split('/').map(sepia_engine::oidc::decoded).collect();
    let not_here = || json!({ "error": "not_found", "message": "There's no such route." });
    if parts.len() < 3 || parts[2] != "attachments" || parts[0].is_empty() || parts[1].is_empty() {
        return reply(request, 404, &not_here());
    }
    let object = format!("{}/{}", parts[0], parts[1]);
    match (method, parts.get(3)) {
        (Method::Get, None) => {
            let answer = engine.call(actor, "attachments", &json!({ "object": object }));
            let status = if answer.get("error").is_some() { refused_status(&answer) } else { 200 };
            reply(request, status, &answer)
        }
        (Method::Post, None) => {
            let body = match upload_of(&mut request) {
                Ok(body) => body,
                Err(why) => return reply(request, 413, &why),
            };
            let args = json!({ "object": object, "name": body["name"], "mime_type": body["mime_type"], "content_base64": body["content_base64"] });
            let answer = engine.call(actor, "attach", &args);
            let status = if answer.get("error").is_some() { refused_status(&answer) } else { 200 };
            reply(request, status, &answer)
        }
        (Method::Get, Some(document)) if parts.len() == 4 => {
            let inline = request.url().split_once('?').is_some_and(|(_, q)| q.split('&').any(|p| p == "inline=1"));
            let answer = engine.call(actor, "attachment_file", &json!({ "object": object, "document": document }));
            if answer.get("error").is_some() {
                return reply(request, refused_status(&answer), &answer);
            }
            use base64::Engine as _;
            let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(answer["content_base64"].as_str().unwrap_or_default()) else {
                return reply(request, 503, &json!({ "error": "unreadable", "message": "The file couldn't be read back.", "fix": "Try again." }));
            };
            let kind = answer["mime_type"].as_str().unwrap_or_default();
            let kind = if kind.contains('/') && kind.chars().all(|c| c.is_ascii_graphic() && c != ';') { kind } else { "application/octet-stream" };
            let name: String = answer["filename"].as_str().unwrap_or_default().chars().filter(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\\' | '/' | ';')).take(180).collect();
            let name = if name.is_empty() { "file".to_string() } else { name };
            let shown = inline && shown_inline(kind);
            let disposition = format!("{}; filename=\"{name}\"", if shown { "inline" } else { "attachment" });
            let mut response = Response::from_data(bytes)
                .with_header(header("Content-Type", if shown || !inline { kind } else { "application/octet-stream" }))
                .with_header(header("Content-Disposition", &disposition))
                .with_header(header("X-Content-Type-Options", "nosniff"))
                .with_header(header("Cache-Control", "no-store"))
                .with_header(header("Referrer-Policy", "no-referrer"))
                // A file is only ever itself: it runs nothing, loads nothing, and only Sepia's own pages may show it.
                .with_header(header("Content-Security-Policy", "default-src 'none'; img-src 'self'; style-src 'unsafe-inline'; frame-ancestors 'self'"));
            if OVER_HTTPS.with(std::cell::Cell::get) {
                response.add_header(header("Strict-Transport-Security", HSTS));
            }
            let _ = request.respond(response);
        }
        _ => reply(request, 404, &not_here()),
    }
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or_default() {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "geojson" => "application/geo+json",
        _ => "application/octet-stream",
    }
}

/// The app's own files. A path that isn't a file is a screen, so it gets the app, and nothing outside the app's
/// folder can be named.
fn serve_app(app: &App, request: Request, url: &str) {
    let Some(dir) = &app.dir else {
        return reply(request, 404, &json!({ "error": "no_app", "message": "This server has no app to show.", "fix": "Build it with `npm run build` in app/, and start the server with --app." }));
    };
    let parts: Vec<&str> = url.split('/').filter(|p| !p.is_empty()).collect();
    let safe = parts.iter().all(|p| *p != ".." && *p != "." && !p.contains('\\') && !p.contains(':'));
    let wanted = if safe { parts.iter().fold(dir.clone(), |path, part| path.join(part)) } else { dir.join("index.html") };
    let file = if wanted.is_file() { wanted } else { dir.join("index.html") };
    let Ok(bytes) = std::fs::read(&file) else {
        return reply(request, 404, &json!({ "error": "no_app", "message": "The app isn't built.", "fix": "Run `npm run build` in app/." }));
    };
    let cache = if file.starts_with(dir.join("assets")) { "public, max-age=31536000, immutable" } else { "no-cache" };
    let mut response = Response::from_data(bytes).with_header(header("Content-Type", content_type(&file)));
    // An embedded board is the one screen another site may show inside its own page. It changes nothing, and Sepia's
    // sign-in isn't sent to it there, so nothing can be done through it. Every other screen may only be Sepia's own.
    let embedded = url.starts_with("/embed/");
    let ancestors = if embedded { "*" } else { "'none'" };
    let policy = format!("default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; connect-src 'self'; frame-ancestors {ancestors}; base-uri 'none'; form-action 'self'");
    let mut headers = vec![
        header("Cache-Control", cache),
        header("X-Content-Type-Options", "nosniff"),
        header("Referrer-Policy", "no-referrer"),
        // Everything the app needs is its own: no fonts, scripts or calls from anywhere else.
        header("Content-Security-Policy", &policy),
    ];
    if !embedded {
        headers.push(header("X-Frame-Options", "DENY"));
    }
    if app.secure_cookie {
        headers.push(header("Strict-Transport-Security", HSTS));
    }
    for h in headers {
        response.add_header(h);
    }
    let _ = request.respond(response);
}

fn cookie_header(app: &App, value: &str, max_age: i64) -> Header {
    let secure = if app.secure_cookie { "; Secure" } else { "" };
    header("Set-Cookie", &format!("{COOKIE}={value}; HttpOnly; SameSite=Strict; Path=/; Max-Age={max_age}{secure}"))
}

fn oidc_cookie_header(app: &App, value: &str, max_age: i64) -> Header {
    let secure = if app.secure_cookie { "; Secure" } else { "" };
    header("Set-Cookie", &format!("{OIDC_COOKIE}={value}; HttpOnly; SameSite=Lax; Path=/api/sign-in/oidc; Max-Age={max_age}{secure}"))
}

/// Holds a place for one request that waits on a model, for as long as it runs.
struct CopilotPlace<'c>(&'c AtomicUsize);

impl<'c> CopilotPlace<'c> {
    /// A place, if fewer than `most` are taken. What a model answers can take minutes, so those requests only get some
    /// of the workers, or a few of them would stop anyone approving anything.
    fn take(asking: &'c AtomicUsize, most: usize) -> Option<Self> {
        let place = CopilotPlace(asking);
        (asking.fetch_add(1, Ordering::SeqCst) < most).then_some(place)
    }
}

/// What a request that would run a model is told while others hold every place.
fn models_busy(request: Request) {
    reply(request, 429, &json!({ "error": "busy", "message": "Sepia is busy running models for others.", "fix": "Try again in a minute." }));
}

/// The refusal for an answer that couldn't be put on the record, so it isn't given.
fn not_on_record() -> Value {
    json!({ "error": "audit_failed", "message": "This couldn't be put on the record, so it isn't shown.", "fix": "Try again in a minute. If it keeps failing, tell whoever runs Sepia." })
}

impl Drop for CopilotPlace<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn sign_in(engine: &mut Engine<'_>, app: &App, mut request: Request) {
    // Only Sepia's own screen signs in, so another site can't sign a browser in as an account it chose.
    if !from_sepia(&request) {
        return reply(request, 403, &json!({ "error": "not_from_sepia", "message": "This has to come from Sepia's own screens.", "fix": "Sign in on Sepia's sign-in screen." }));
    }
    let body = match body_of(&mut request) {
        Ok(body) => body,
        Err(why) => return reply(request, 400, &why),
    };
    let (name, password) = (body["name"].as_str().unwrap_or_default(), body["password"].as_str().unwrap_or_default());
    let from = source(app, &request);
    match engine.sign_in(name, password, &from) {
        Ok(login) => {
            let who = account(engine, name);
            audit(engine, who.as_ref(), name, "sign_in", &json!({ "via": "password", "source": from }), "ok");
            let max_age = i64::from(sepia_engine::actors::LOGIN_HOURS) * 3600;
            reply_with(request, 200, &json!({ "signed_in": name }), vec![cookie_header(app, &login, max_age)]);
        }
        Err(why) => match why.downcast_ref::<sepia_engine::actors::Refused>() {
            Some(refused) => {
                audit(engine, None, "anonymous", "sign_in", &json!({ "via": "password", "name": name, "source": from }), refused.code);
                reply(request, 401, &json!({ "error": "not_signed_in", "message": refused.message }));
            }
            // Anything else is Sepia's own trouble, such as its store, which goes to the log and not the screen.
            None => {
                eprintln!("sepia: a sign-in couldn't be checked: {why}");
                reply(request, 503, &store_unavailable());
            }
        },
    }
}

/// Makes the first admin with the code from the server's log, and signs them in.
fn first_admin(engine: &mut Engine<'_>, app: &App, mut request: Request) {
    // Only Sepia's own screen makes the first admin, so another site can't sign a browser in as one it made.
    if !from_sepia(&request) {
        return reply(request, 403, &json!({ "error": "not_from_sepia", "message": "This has to come from Sepia's own screens." }));
    }
    let body = match body_of(&mut request) {
        Ok(body) => body,
        Err(why) => return reply(request, 400, &why),
    };
    let field = |name: &str| body[name].as_str().unwrap_or_default().to_string();
    let (code, name, password) = (field("code"), field("name"), field("password"));
    // Their name as people read it, such as "Ida Berg", beside the sign-in name `name`.
    let full_name = field("full_name");
    match sepia_engine::first_run::make_named_admin(engine, &code, &name, &full_name, &password) {
        Ok(login) => {
            // On a new, empty workspace, the first admin goes on to the guided setup.
            sepia_engine::setup::begin(engine, name.trim());
            let max_age = i64::from(sepia_engine::actors::LOGIN_HOURS) * 3600;
            reply_with(request, 200, &json!({ "signed_in": name.trim() }), vec![cookie_header(app, &login, max_age)]);
        }
        Err(refused) => {
            let status = match refused.code {
                "wrong_code" => 401,
                "already_set_up" => 409,
                "waiting" => 429,
                "store_unavailable" => 503,
                _ => 400,
            };
            reply(request, status, &refused.to_json());
        }
    }
}

/// An invite's link: `GET` says whose it is while it works, and `POST` with `password` keeps their password, uses the
/// link up and signs them in. It's rate-limited like the public pages, and a change only comes from Sepia's own page.
fn invite_route(engine: &mut Engine<'_>, app: &App, mut request: Request, method: &Method, secret: &str) {
    let from = source(app, &request);
    if !sepia_engine::public::LIMITER.allow(&from) {
        return reply(request, 429, &json!({ "error": "too_many", "message": "Too many requests came from here just now.", "fix": "Wait a minute, then try again." }));
    }
    match *method {
        Method::Get => match sepia_engine::setup::open_invite(engine, secret) {
            Ok(found) => reply(request, 200, &found),
            Err(refused) => reply(request, refused.status, &refused.body),
        },
        Method::Post => {
            if !from_sepia(&request) {
                return reply(request, 403, &json!({ "error": "not_from_sepia", "message": "This has to come from Sepia's own page.", "fix": "Open the link you were sent." }));
            }
            let (password, full_name) = match body_of(&mut request) {
                Ok(body) => (body["password"].as_str().unwrap_or_default().to_string(), body["full_name"].as_str().unwrap_or_default().to_string()),
                Err(why) => return reply(request, 400, &why),
            };
            match sepia_engine::setup::accept_named_invite(engine, secret, &full_name, &password) {
                Ok((name, login)) => {
                    let max_age = i64::from(sepia_engine::actors::LOGIN_HOURS) * 3600;
                    reply_with(request, 200, &json!({ "signed_in": name }), vec![cookie_header(app, &login, max_age)]);
                }
                Err(refused) => reply(request, refused.status, &refused.body),
            }
        }
        _ => reply(request, 404, &json!({ "error": "not_found", "message": "There's no such route." })),
    }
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
    let name: String = answer["filename"].as_str().unwrap_or("document.pdf").chars().filter(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\\' | '/' | ';')).take(180).collect();
    let how = if query_param(request.url(), "download").is_some() { "attachment" } else { "inline" };
    let mut response = Response::from_data(bytes).with_header(header("Content-Type", "application/pdf"));
    for h in [
        header("Content-Disposition", &format!("{how}; filename=\"{name}\"")),
        header("Cache-Control", "no-store"),
        header("X-Content-Type-Options", "nosniff"),
        header("Referrer-Policy", "no-referrer"),
        header("Content-Security-Policy", "default-src 'none'; frame-ancestors 'self'"),
    ] {
        response.add_header(h);
    }
    let _ = request.respond(response);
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
    let mut response = if status == 204 { Response::from_string(String::new()) } else { Response::from_string(answer.to_string()) }
        .with_status_code(status)
        .with_header(header("Cache-Control", "no-store"))
        .with_header(header("X-Content-Type-Options", "nosniff"));
    if status != 204 {
        response.add_header(header("Content-Type", "application/scim+json"));
    }
    if status == 401 {
        response.add_header(header("WWW-Authenticate", "Bearer realm=\"sepia-scim\""));
    }
    if OVER_HTTPS.with(std::cell::Cell::get) {
        response.add_header(header("Strict-Transport-Security", HSTS));
    }
    let _ = request.respond(response);
}

/// `/api/mcp`: MCP over Streamable HTTP (see `mcp::http`), signed in with a bearer token alone. A page in another
/// site's tab can't use it: a request that says it came from a page is refused unless that page is Sepia's own.
fn mcp_route(engine: &mut Engine<'_>, app: &App, mut request: Request, method: &Method) {
    if let Some(origin) = header_value(&request, "Origin") {
        let host = header_value(&request, "Host").unwrap_or_default();
        let from = origin.split_once("://").map(|(_, rest)| rest).unwrap_or(origin);
        if from != host {
            return reply(request, 403, &json!({ "error": "not_from_sepia", "message": "MCP is for an AI's client, not a page in a browser.", "fix": "Connect your AI with the address and a token from Settings, Me." }));
        }
    }
    let challenge = header("WWW-Authenticate", "Bearer realm=\"sepia-mcp\"");
    let Some(token) = bearer(&request) else {
        return reply_with(request, 401, &json!({ "error": "not_authorised", "message": "Give a token as a bearer token.", "fix": "Make a token for your AI in Settings, Me." }), vec![challenge]);
    };
    match engine.authenticate(&token) {
        Ok(_) => {}
        Err(e) if e.downcast_ref::<postgres::Error>().is_some() => return reply(request, 503, &store_unavailable()),
        Err(_) => {
            let id = sepia_engine::actors::id_of(&mut engine.client, &token).unwrap_or_else(|| "unknown".to_string());
            let from = source(app, &request);
            audit(engine, None, &id, "mcp", &json!({ "source": from }), "not_authorised");
            return reply_with(request, 401, &json!({ "error": "not_authorised", "message": "This token can't be used: it was revoked, or its account was." , "fix": "Make a new token in Settings, Me." }), vec![challenge]);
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
            let mut response = Response::from_string(answer.body).with_status_code(answer.status).with_header(header("Cache-Control", "no-store")).with_header(header("X-Content-Type-Options", "nosniff"));
            if let Some(kind) = answer.content_type {
                response.add_header(header("Content-Type", kind));
            }
            if let Some(sid) = answer.session {
                response.add_header(header("Mcp-Session-Id", &sid));
            }
            if OVER_HTTPS.with(std::cell::Cell::get) {
                response.add_header(header("Strict-Transport-Security", HSTS));
            }
            let _ = request.respond(response);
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

fn handle(engine: &mut Engine<'_>, app: &App, mut request: Request, asking: &AtomicUsize, most_asking: usize) {
    let url = request.url().split('?').next().unwrap_or_default().to_string();
    let method = request.method().clone();
    let is_api = url.starts_with("/api/") || url.starts_with("/tools/") || url.starts_with("/scim/");
    if method == Method::Get && !is_api {
        return serve_app(app, request, &url);
    }
    // The firm's identity provider keeps its people and groups here over SCIM, signed in with the SCIM token alone.
    if let Some(rest) = request.url().strip_prefix("/scim/v2/").map(str::to_string) {
        return scim_route(engine, app, request, &rest);
    }
    if method == Method::Post && url == "/api/sign-in" {
        return sign_in(engine, app, request);
    }
    // A new install, before anyone may manage it: whether its first admin can be made, and making them.
    if method == Method::Get && url == "/api/first-run" {
        return match sepia_engine::first_run::open(engine) {
            // Whether making the first admin begins the guided setup, which only a new, empty workspace has.
            Ok(open) => {
                let setup = open && sepia_engine::setup::would_begin(engine);
                reply(request, 200, &json!({ "first_admin": open, "setup": setup }))
            }
            Err(_) => reply(request, 503, &store_unavailable()),
        };
    }
    if method == Method::Post && url == "/api/first-run" {
        return first_admin(engine, app, request);
    }
    // Signing in with the firm's identity provider, which anyone may start, and which only lets in a person who
    // already has an account here.
    if method == Method::Get && url == "/api/sign-in/options" {
        let offered = sepia_engine::oidc::options(&mut engine.client);
        return reply(request, 200, &offered);
    }
    // The browser that starts a sign-in keeps a cookie that only lets it finish that sign-in. It's sent when the
    // provider sends the browser back, which SameSite=Lax allows, and is no use once the sign-in is finished.
    if method == Method::Get && url == "/api/sign-in/oidc" {
        return match sepia_engine::oidc::start(engine) {
            Ok((location, binding)) => {
                let kept = oidc_cookie_header(app, &binding, i64::from(sepia_engine::oidc::BINDING_SECONDS));
                reply_with(request, 302, &json!({}), vec![header("Location", &location), kept])
            }
            Err(why) => reply_with(request, 302, &json!({}), vec![header("Location", &format!("/?sign_in_problem={}", query_text(&why)))]),
        };
    }
    if method == Method::Get && url == "/api/sign-in/oidc/callback" {
        let query = request.url().split_once('?').map(|(_, q)| q.to_string()).unwrap_or_default();
        let (kept, from) = (cookie(&request, OIDC_COOKIE), source(app, &request));
        let used = oidc_cookie_header(app, "", 0);
        return match sepia_engine::oidc::finish(engine, &query, kept.as_deref()) {
            Ok((id, login)) => {
                let who = account(engine, &id);
                audit(engine, who.as_ref(), &id, "sign_in", &json!({ "via": "oidc", "source": from }), "ok");
                let max_age = i64::from(sepia_engine::actors::LOGIN_HOURS) * 3600;
                reply_with(request, 302, &json!({}), vec![cookie_header(app, &login, max_age), used, header("Location", "/")])
            }
            Err(why) => {
                audit(engine, None, "anonymous", "sign_in", &json!({ "via": "oidc", "why": why, "source": from }), "refused");
                reply_with(request, 302, &json!({}), vec![used, header("Location", &format!("/?sign_in_problem={}", query_text(&why)))])
            }
        };
    }
    // Slack signs what it sends with the firm's secret, which stands in for an account until it names a linked person.
    if method == Method::Post && let Some(which) = url.strip_prefix("/api/slack/") {
        return sepia_engine::slack::inbound(engine, request, which, asking, most_asking);
    }
    // Discord signs each interaction with the firm's application's key, which stands in for an account the same way.
    if method == Method::Post && url == "/api/discord/interactions" {
        return sepia_engine::discord::inbound(engine, request, asking, most_asking);
    }
    // The Bot Framework sends Teams' activities with a token it signs, which stands in for an account the same way.
    if method == Method::Post && url == "/api/teams/messages" {
        return sepia_engine::teams::inbound(engine, request, asking, most_asking);
    }
    // A link for people outside opens one record's signing page, and a request form one form, each as itself.
    if let Some(rest) = url.strip_prefix("/api/public/") {
        return public_route(engine, app, request, &method, rest);
    }
    // An invite's link lets one person choose their password once, and signs them in.
    if let Some(secret) = url.strip_prefix("/api/invite/") {
        return invite_route(engine, app, request, &method, secret);
    }
    // An embedded board is opened by its secret, which opens only that board.
    if method == Method::Get && let Some(secret) = url.strip_prefix("/api/embed/") {
        return embedded_board(engine, app, request, secret);
    }
    // MCP over Streamable HTTP, signed in with a bearer token alone: a browser's sign-in is never an AI's.
    if url == "/api/mcp" {
        return mcp_route(engine, app, request, &method);
    }
    // A program says who it is with its token, and a browser with the cookie it got when it signed in.
    let token = bearer(&request);
    let login = if token.is_none() { login_cookie(&request) } else { None };
    if token.is_none() && login.is_none() && comes_back(&method, &url) {
        return come_back(request, &url);
    }
    let actor = match (&token, &login) {
        (Some(token), _) => engine.authenticate(token),
        (None, Some(login)) => engine.signed_in(login),
        (None, None) => return reply(request, 401, &json!({ "error": "not_authorised", "message": "Sign in, or give your token as a bearer token." })),
    };
    // The store failing while it looks says nothing about the account, so the browser keeps its sign-in.
    if let Err(e) = &actor
        && e.downcast_ref::<postgres::Error>().is_some()
    {
        eprintln!("sepia: the store failed while checking who a request came from: {e}");
        return reply(request, 503, &store_unavailable());
    }
    // Unknown routes are only told apart from known ones after this, so nothing is learned without an account.
    let Ok(actor) = actor else {
        // A token that isn't an account's goes on the record, as whose it was if it ever was anyone's, never itself.
        if let Some(token) = &token {
            let id = sepia_engine::actors::id_of(&mut engine.client, token).unwrap_or_else(|| "unknown".to_string());
            let from = source(app, &request);
            audit(engine, None, &id, "http", &json!({ "route": url, "source": from }), "not_authorised");
        }
        let mut expired = Vec::new();
        if login.is_some() {
            expired.push(cookie_header(app, "", 0));
        }
        return reply_with(request, 401, &json!({ "error": "not_authorised", "message": "This account can't be used, or its sign-in has ended." }), expired);
    };
    // A browser sends its cookie wherever a request comes from, so a change only counts if Sepia's own screens sent
    // it. Another site can't add this header without asking first, and nothing here says yes.
    if login.is_some() && method != Method::Get && header_value(&request, "X-Sepia") != Some("1") {
        return reply(request, 403, &json!({ "error": "not_from_sepia", "message": "This has to come from Sepia's own screens." }));
    }
    // The files on a record: listing them, putting one on, and one's bytes for its preview or download.
    if let Some(rest) = url.strip_prefix("/api/records/") {
        let through = token.as_ref().map(|_| "api");
        engine.set_through(through);
        attachments_route(engine, &actor, request, &method, rest);
        engine.set_through(None);
        return;
    }
    match (method, url.as_str()) {
        (Method::Get, "/api/files/download") => {
            let query = request.url().split_once('?').map(|(_, q)| q.to_string()).unwrap_or_default();
            let object = query.split('&').filter_map(|p| p.split_once('=')).find(|(k, _)| *k == "object").map(|(_, v)| sepia_engine::oidc::decoded(v)).unwrap_or_default();
            if object.is_empty() {
                return reply(request, 400, &json!({ "error": "missing_object", "message": "Specify which file record to download." }));
            }
            match engine.download_file(&actor, &object) {
                Ok((name, kind, bytes)) => {
                    let safe_name: String = name.chars().filter(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\\' | '/' | ';')).take(180).collect();
                    let safe_name = if safe_name.is_empty() { "file".to_string() } else { safe_name };
                    let safe_kind = if kind.chars().all(|c| c.is_ascii_graphic() && c != ';' && c != '\r' && c != '\n') && kind.contains('/') {
                        kind
                    } else {
                        "application/octet-stream".to_string()
                    };
                    let response = tiny_http::Response::from_data(bytes)
                        .with_header(tiny_http::Header::from_bytes("Content-Type", safe_kind.as_bytes()).expect("a valid header"))
                        .with_header(tiny_http::Header::from_bytes("Content-Disposition", format!("attachment; filename=\"{safe_name}\"").as_bytes()).expect("a valid header"))
                        .with_header(tiny_http::Header::from_bytes("X-Content-Type-Options", b"nosniff").expect("a valid header"))
                        .with_header(tiny_http::Header::from_bytes("Cache-Control", b"no-store").expect("a valid header"));
                    let _ = request.respond(response);
                }
                Err(refusal) => {
                    let status = if refusal.code == "not_found" || refusal.code == "withheld" { 404 } else { 400 };
                    reply(request, status, &json!({ "error": refusal.code, "message": refusal.message, "fix": refusal.fix }));
                }
            }
        }
        // Live updates: the stream goes to a thread of its own, so it holds none of these.
        (Method::Get, "/api/events") => {
            let Some(hub) = engine.events.clone() else {
                return reply(request, 404, &json!({ "error": "not_found", "message": "There's no such route." }));
            };
            let credential = match (token, login) {
                (Some(token), _) => sepia_engine::events::Credential::Token(token),
                (None, Some(login)) => sepia_engine::events::Credential::Login(login),
                (None, None) => return reply(request, 401, &json!({ "error": "not_authorised", "message": "Sign in first." })),
            };
            let over_https = OVER_HTTPS.with(std::cell::Cell::get);
            if let Err((request, status, refusal)) = sepia_engine::events::open(engine, &hub, &actor, credential, request, over_https) {
                reply(request, status, &refusal);
            }
        }
        (Method::Get, "/api/me") => {
            let levels = engine.compiled.ontology.levels.clone();
            let Ok(spaces) = sepia_engine::settings::spaces(engine, &actor) else {
                return reply(request, 503, &store_unavailable());
            };
            // No screen can be drawn without the model, so a refusal, as while a change is published, is the whole answer.
            let catalog = engine.call(&actor, "catalog", &json!({}));
            if catalog.get("error").is_some() {
                return reply(request, 503, &catalog);
            }
            let me = json!({
                "id": actor.id,
                // Their name as people read it, if they gave one.
                "name": sepia_engine::people::name_of(&mut engine.client, &actor.id),
                "kind": actor.kind,
                "level": levels.get(actor.clearance.level),
                "compartments": actor.clearance.compartments,
                "levels": levels,
                "may_manage": manager::may_manage(engine, &actor),
                // The spaces the rail shows, from the person's role. Navigation only: the guard decides every read.
                "role": spaces["role"],
                "spaces": spaces["spaces"],
                "model_version": engine.compiled.version,
                // The language the person chose for Sepia's own screens, so it follows them to any device.
                "language": sepia_engine::tools::pings::language(&mut engine.client, &actor.id),
                "catalog": catalog,
                // The guided first-run setup, for its first admin until it's complete: null for anyone else.
                "setup": sepia_engine::setup::state(engine, &actor),
                // The workspace's name, as people see it, if setup gave one.
                "workspace": sepia_engine::setup::workspace_name(&mut engine.client),
            });
            reply(request, 200, &me);
        }
        (method, path) if path.starts_with("/api/manager/") => {
            let Some(worker) = &app.worker else {
                return reply(request, 404, &json!({ "error": "not_found", "message": "The manager isn't running here." }));
            };
            let rest = path.trim_start_matches("/api/manager/");
            // Salesforce, Google and Microsoft send the browser back here once someone has signed in, and the page it
            // lands on says what came of it: the source's name, or what went wrong in Sepia's words. Never the code or
            // a token.
            if method == Method::Get
                && let Some(system) = rest.strip_prefix("sources/").and_then(|r| r.strip_suffix("/callback")).filter(|s| sepia_engine::signing_in::is_system(s))
            {
                let query = request.url().split_once('?').map(|(_, q)| q.to_string()).unwrap_or_default();
                let landing = sepia_engine::signing_in::finish(engine, &actor, worker, system, &query);
                return reply_with(request, 302, &json!({}), vec![header("Location", &landing.location())]);
            }
            let body = if method == Method::Post {
                match body_of(&mut request) {
                    Ok(body) => body,
                    Err(why) => return reply(request, 400, &why),
                }
            } else {
                json!({})
            };
            // A bearer token is a program working for its person, which the audit log says, and which can't do what's
            // only a person's own, such as publishing a change.
            engine.set_through(token.as_ref().map(|_| "api"));
            let answered = match (method, rest) {
                (Method::Get, "ontology") => manager::ontology(engine, &actor, worker),
                (Method::Get, "pipeline") => manager::pipeline(engine, &actor),
                (Method::Get, "lineage") => sepia_engine::lineage::read(engine, &actor, worker),
                (Method::Get, path) if path.starts_with("quarantine/") => manager::quarantined(engine, &actor, path.trim_start_matches("quarantine/")),
                (Method::Post, "sync") => manager::sync(engine, &actor, worker),
                (Method::Post, "schedule") => manager::set_schedule(engine, &actor, &body),
                (Method::Post, "sources/check") => manager::check_source(engine, &actor, worker, &body),
                (Method::Post, "sources/login") => sepia_engine::logins::give(engine, &actor, worker, &body),
                (Method::Post, "sources/sign-in") => sepia_engine::signing_in::start(engine, &actor, &body),
                // Build's operations go through their tools, as an AI's do, so they're checked and logged one way.
                (Method::Post, "sources/peer") => engine.call(&actor, "pin_private_host", &json!({ "source": body["name"], "host": body["host"], "port": body["port"] })),
                (Method::Post, "onboardings") => manager::start_onboarding(engine, &actor, worker, &body),
                (Method::Post, "watch") => manager::watch(engine, &actor, worker, &body),
                // Build's Apps: every pack, and whether it's installed. Installing and uninstalling go through
                // `onboardings`, as changes to the model.
                (Method::Get, "apps") => engine.call(&actor, "list_packs", &json!({})),
                // Apps a workspace writes: saving one, checked as an install, and changing an installed app's
                // tabs from its settings, as a change.
                (Method::Post, "apps/save") => engine.call(&actor, "save_pack", &body),
                // A person reviews the writes to other systems a workspace's or an AI's app brings.
                (Method::Post, "apps/review") => engine.call(&actor, "review_pack_writes", &json!({ "app": body["id"], "operations": body["operations"] })),
                (Method::Post, "apps/edit-views") => engine.call(&actor, "edit_pack", &body),
                (Method::Get, path) if path.starts_with("apps/views/") => manager::app_views(engine, &actor, path.trim_start_matches("apps/views/")),
                (Method::Get, path) if path.starts_with("onboardings/") => manager::onboarding(engine, &actor, worker, path.trim_start_matches("onboardings/")),
                (Method::Post, path) if path.starts_with("onboardings/") && body["do"] == "publish" => engine.call(&actor, "publish_change", &json!({ "change": path.trim_start_matches("onboardings/") })),
                (Method::Post, path) if path.starts_with("onboardings/") => manager::onboarding_step(engine, &actor, worker, path.trim_start_matches("onboardings/"), &body),
                // Services Sepia runs beside itself: what's there, and turning one on, off or away, which only a
                // person on Sepia's screens does.
                (Method::Get, "managed") => sepia_engine::managed::overview(engine, &actor),
                (Method::Post, path) if path.starts_with("managed/") => {
                    let rest = path.trim_start_matches("managed/");
                    match rest.split_once('/') {
                        Some((kind, "change")) => sepia_engine::managed::change(engine, &actor, kind, &body),
                        Some((kind, "probe")) => sepia_engine::managed::probe(engine, &actor, kind, &body),
                        None => sepia_engine::managed::turn_on(engine, &actor, rest, &body),
                        _ => json!({ "error": "not_found", "message": "There's no such route." }),
                    }
                }
                // Backups, for whoever may manage sources; anyone else is told there's nothing here.
                (Method::Get, "backups") => sepia_engine::backups::overview(engine, &actor),
                (Method::Post, "backups/key") => sepia_engine::backups::set_key(engine, &actor, &body),
                (Method::Post, "backups/settings") => sepia_engine::backups::set(engine, &actor, &body),
                (Method::Post, "backups/destinations") => sepia_engine::backups::destinations(engine, &actor, &body),
                (Method::Post, "backups/run") => sepia_engine::backups::run_now(engine, &actor, &body),
                (Method::Get, path) if path.starts_with("backups/checks/") => match path.trim_start_matches("backups/checks/").parse::<i64>() {
                    Ok(id) => sepia_engine::backups::check_view(engine, &actor, id),
                    Err(_) => json!({ "error": "not_found", "message": "There's nothing here." }),
                },
                (Method::Post, path) if path.starts_with("backups/checks/") && path.ends_with("/dismiss") => {
                    match path.trim_start_matches("backups/checks/").trim_end_matches("/dismiss").parse::<i64>() {
                        Ok(id) => sepia_engine::backups::dismiss(engine, &actor, id),
                        Err(_) => json!({ "error": "not_found", "message": "There's nothing here." }),
                    }
                }
                // Mail on this server, through Build's tools. How mail goes out takes a relay's key, which no
                // tool takes, so it's its own step: the key is checked, sealed and never kept anywhere else.
                (Method::Get, "mail") => engine.call(&actor, "mail_server_status", &json!({})),
                (Method::Post, "mail/dns") => engine.call(&actor, "check_mail_dns", &json!({})),
                (Method::Post, "mail/test") => engine.call(&actor, "test_mail_server", &json!({})),
                (Method::Post, "mail/turn-on") => engine.call(&actor, "turn_on_mail_server", &json!({ "domain": body["domain"], "ip": body["ip"], "from": body["from"] })),
                (Method::Post, "mail/shared") => engine.call(&actor, "set_shared_mailbox", &json!({ "address": body["address"], "level": body["level"], "roles": body["roles"] })),
                (Method::Post, "mail/sending") => sepia_engine::managed::mail::set_sending(engine, &actor, &body),
                _ => json!({ "error": "not_found", "message": "There's no such route." }),
            };
            engine.set_through(None);
            let status = match answered["error"].as_str() {
                Some("not_found") => 404,
                Some("not_a_data_manager" | "not_an_app_manager" | "not_a_model_manager" | "people_only" | "signed_in_person_only") => 403,
                _ => 200,
            };
            reply(request, status, &answered);
        }
        // A sealing link's page: for a person who may manage sources, signed in to Sepia, never a token.
        (method, path) if path.starts_with("/api/seal/") => {
            let rest = path.trim_start_matches("/api/seal/").to_string();
            let (link, cancelling) = match rest.strip_suffix("/cancel") {
                Some(link) => (link.to_string(), true),
                None => (rest, false),
            };
            engine.set_through(token.as_ref().map(|_| "api"));
            let (status, answer) = match (method, cancelling) {
                (Method::Get, false) => sepia_engine::build::seal_view(engine, &actor, &link),
                (Method::Post, false) => match body_of(&mut request) {
                    Ok(body) => sepia_engine::build::seal(engine, &actor, &link, &body),
                    Err(why) => (400, why),
                },
                (Method::Post, true) => sepia_engine::build::cancel(engine, &actor, &link),
                _ => (404, json!({ "error": "not_found", "message": "There's no such route." })),
            };
            engine.set_through(None);
            reply(request, status, &answer);
        }
        // The tokens a person makes for their own AI, in Settings' Me: only signed in, never with a token.
        (method, path) if path == "/api/me/ai-tokens" || path.starts_with("/api/me/ai-tokens/") => {
            if token.is_some() {
                return reply(request, 403, &json!({ "error": "signed_in_person_only", "message": "Tokens for an AI are made and revoked in Sepia, signed in, never with a token.", "fix": "Open Settings, Me, in Sepia." }));
            }
            let body = if method == Method::Post { body_of(&mut request).unwrap_or_else(|_| json!({})) } else { json!({}) };
            let revoking = path.strip_prefix("/api/me/ai-tokens/").and_then(|r| r.strip_suffix("/revoke")).and_then(|id| id.parse::<i64>().ok());
            let (status, answer) = match (method, revoking) {
                (Method::Get, None) => (200, sepia_engine::ai_tokens::list(engine, &actor)),
                (Method::Post, None) if path == "/api/me/ai-tokens" => sepia_engine::ai_tokens::make(engine, &actor, &body),
                (Method::Post, Some(id)) => sepia_engine::ai_tokens::revoke(engine, &actor, id),
                _ => (404, json!({ "error": "not_found", "message": "There's no such route." })),
            };
            reply(request, status, &answer);
        }
        // Mail in Settings' Me: a person's own mailbox and the app passwords for their phones, only signed in.
        (method, path) if path == "/api/me/mail" || path.starts_with("/api/me/mail/") => {
            if token.is_some() {
                return reply(request, 403, &json!({ "error": "signed_in_person_only", "message": "App passwords are made and taken away in Sepia, signed in, never with a token.", "fix": "Open Settings, Me, in Sepia." }));
            }
            let body = if method == Method::Post { body_of(&mut request).unwrap_or_else(|_| json!({})) } else { json!({}) };
            let revoking = path.strip_prefix("/api/me/mail/app-passwords/").and_then(|r| r.strip_suffix("/revoke")).map(str::to_string);
            let (status, answer) = match (method, revoking) {
                (Method::Get, None) if path == "/api/me/mail" => (200, sepia_engine::managed::mail::me(engine, &actor)),
                (Method::Post, None) if path == "/api/me/mail/app-passwords" => sepia_engine::managed::mail::make_app_password(engine, &actor, &body),
                (Method::Post, Some(id)) => sepia_engine::managed::mail::revoke_app_password(engine, &actor, &id),
                _ => (404, json!({ "error": "not_found", "message": "There's no such route." })),
            };
            reply(request, status, &answer);
        }
        // Build's External tools: BI connections, made, listed and revoked by a data manager, only signed in.
        (method, path) if path == "/api/external" || path.starts_with("/api/external/") => {
            if token.is_some() {
                return reply(request, 403, &json!({ "error": "signed_in_person_only", "message": "BI connections are made and revoked in Sepia, signed in, never with a token.", "fix": "Open External tools in Build's Data, in Sepia." }));
            }
            let body = if method == Method::Post { body_of(&mut request).unwrap_or_else(|_| json!({})) } else { json!({}) };
            let revoking = path.strip_prefix("/api/external/accounts/").and_then(|r| r.strip_suffix("/revoke")).map(str::to_string);
            let token = path.strip_prefix("/api/external/tokens/").and_then(|r| r.strip_suffix("/revoke")).and_then(|id| id.parse::<i64>().ok());
            let changing = path.strip_prefix("/api/external/accounts/").filter(|r| !r.contains('/')).map(str::to_string);
            let (status, answer) = match (method, revoking) {
                (Method::Get, None) if path == "/api/external" => crate::external::read(engine, &actor),
                (Method::Post, None) if token.is_some() => crate::external::revoke_token(engine, &actor, token.unwrap_or_default()),
                (Method::Post, None) if changing.is_some() => crate::external::change(engine, &actor, &changing.unwrap_or_default(), &body),
                (Method::Post, None) if path == "/api/external/accounts" => crate::external::make(engine, &actor, &body),
                (Method::Post, Some(id)) => crate::external::revoke(engine, &actor, &id),
                _ => (404, json!({ "error": "not_found", "message": "There's no such route." })),
            };
            reply(request, status, &answer);
        }
        (Method::Post, "/api/sign-out") => {
            if let Some(login) = &login {
                let _ = engine.sign_out(login);
                audit(engine, Some(&actor), &actor.id, "sign_out", &json!({}), "ok");
            }
            reply_with(request, 200, &json!({ "signed_out": true }), vec![cookie_header(app, "", 0)]);
        }
        (Method::Post, "/api/copilot") => match body_of(&mut request) {
            Ok(body) => {
                let Some(_place) = CopilotPlace::take(asking, most_asking) else {
                    return reply(request, 429, &json!({ "error": "busy", "message": "The copilot is busy with other questions.", "fix": "Ask again in a minute." }));
                };
                let question = body["question"].as_str().unwrap_or_default().to_string();
                let about = body.get("about").filter(|a| !a.is_null());
                let answer = reason::ask_about(engine, &actor, &question, body["session"].as_i64(), about, body["model"].as_str());
                reply(request, 200, &answer);
            }
            Err(why) => reply(request, 400, &why),
        },
        // The typed SDK, as a file to save. Asking for it is the `sdk` tool, through the guard and on the record.
        (Method::Get, "/api/sdk") => {
            let lang = query_param(request.url(), "lang").unwrap_or_else(|| "ts".to_string());
            engine.set_through(token.as_ref().map(|_| "api"));
            let made = engine.call(&actor, "sdk", &json!({ "lang": lang }));
            engine.set_through(None);
            if let Some(code) = made["error"].as_str() {
                let status = if code == "not_a_model_manager" { 403 } else { 400 };
                return reply(request, status, &made);
            }
            let (file, source) = (made["file"].as_str().unwrap_or("sepia_client.txt"), made["source"].as_str().unwrap_or_default());
            let kind = if file.ends_with(".py") { "text/x-python; charset=utf-8" } else { "text/plain; charset=utf-8" };
            let mut response = Response::from_string(source)
                .with_header(header("Content-Type", kind))
                .with_header(header("Content-Disposition", &format!("attachment; filename=\"{file}\"")))
                .with_header(header("Cache-Control", "no-store"))
                .with_header(header("X-Content-Type-Options", "nosniff"));
            if OVER_HTTPS.with(std::cell::Cell::get) {
                response.add_header(header("Strict-Transport-Security", HSTS));
            }
            let _ = request.respond(response);
        }
        (Method::Get, "/api/agents") => {
            let listed = sepia_engine::agents::list(engine, &actor);
            reply(request, 200, &listed);
        }
        (Method::Post, "/api/agents") => match body_of(&mut request) {
            Ok(body) => {
                let made = sepia_engine::agents::create(engine, &actor, &body);
                reply(request, 200, &made);
            }
            Err(why) => reply(request, 400, &why),
        },
        (Method::Get, path) if path.starts_with("/api/agents/") => {
            let rest = path.trim_start_matches("/api/agents/");
            let found = match rest.split_once("/sessions/") {
                Some((id, session)) => match session.parse::<i64>() {
                    Ok(session) => sepia_engine::agents::steps(engine, &actor, id, session),
                    Err(_) => json!({ "error": "not_found", "message": "There's no such session." }),
                },
                None => sepia_engine::agents::read(engine, &actor, rest),
            };
            let status = if found["error"] == "not_found" { 404 } else { 200 };
            reply(request, status, &found);
        }
        // Trying an agent, saved or not yet made, on a few flags. Nothing it would do happens.
        (Method::Post, path) if path.starts_with("/api/agents/") && path.ends_with("/preview") => match body_of(&mut request) {
            Ok(body) => {
                // `/api/agents/preview` tries a draft, and `/api/agents/ID/preview` a saved agent.
                let id = path.trim_start_matches("/api/agents/").strip_suffix("/preview");
                let Some(_place) = CopilotPlace::take(asking, most_asking) else { return models_busy(request) };
                let tried = sepia_engine::agents::preview(engine, &actor, id, &body);
                reply(request, 200, &tried);
            }
            Err(why) => reply(request, 400, &why),
        },
        (Method::Post, path) if path.starts_with("/api/agents/") => match body_of(&mut request) {
            Ok(body) => {
                let changed = sepia_engine::agents::update(engine, &actor, path.trim_start_matches("/api/agents/"), &body);
                reply(request, 200, &changed);
            }
            Err(why) => reply(request, 400, &why),
        },
        (Method::Get, "/api/evals") => {
            let endpoint = query_param(request.url(), "endpoint");
            let listed = sepia_engine::evals::list(engine, &actor, endpoint.as_deref(), 50);
            if !engine.log_helper(&actor, "evals", &json!({ "endpoint": endpoint }), "ok") {
                return reply(request, 503, &not_on_record());
            }
            reply(request, 200, &listed);
        }
        (Method::Post, "/api/evals") => match body_of(&mut request) {
            Ok(body) => {
                let Some(_place) = CopilotPlace::take(asking, most_asking) else { return models_busy(request) };
                let ran = sepia_engine::evals::run_suite(engine, &actor, &body);
                reply(request, 200, &ran);
            }
            Err(why) => reply(request, 400, &why),
        },
        (Method::Post, "/api/datasets/export") => match body_of(&mut request) {
            Ok(body) => {
                let exported = sepia_engine::datasets::export(engine, &actor, &body);
                let status = if exported["error"] == "clearance_exceeded" || exported["error"] == "people_only" { 403 } else { 200 };
                reply(request, status, &exported);
            }
            Err(why) => reply(request, 400, &why),
        },
        (Method::Get, "/api/studio") => {
            let state = sepia_engine::studio::overview(engine, &actor);
            let status = if state["error"] == "people_only" { 403 } else { 200 };
            reply(request, status, &state);
        }
        (Method::Post, "/api/studio/runners") => match body_of(&mut request) {
            Ok(body) => {
                let res = sepia_engine::studio::manage_runner(engine, &actor, &body);
                let status = if res["error"] == "not_a_manager" { 403 } else { 200 };
                reply(request, status, &res);
            }
            Err(why) => reply(request, 400, &why),
        },
        (Method::Post, "/api/studio/datasets") => match body_of(&mut request) {
            Ok(body) => {
                let res = sepia_engine::studio::freeze_dataset(engine, &actor, &body);
                let status = if res["error"] == "clearance_exceeded" || res["error"] == "people_only" { 403 } else { 200 };
                reply(request, status, &res);
            }
            Err(why) => reply(request, 400, &why),
        },
        (Method::Post, "/api/studio/jobs") => match body_of(&mut request) {
            Ok(body) => {
                let res = sepia_engine::studio::start_job(engine, &actor, &body);
                let status = if res["error"] == "not_a_manager" || res["error"] == "runner_ceiling_exceeded" { 403 } else { 200 };
                reply(request, status, &res);
            }
            Err(why) => reply(request, 400, &why),
        },
        (Method::Post, path) if path.starts_with("/api/studio/jobs/") && path.ends_with("/sync") => {
            let id = path.trim_start_matches("/api/studio/jobs/").trim_end_matches("/sync");
            let res = match id.parse::<i64>() {
                Ok(id) => sepia_engine::studio::sync_job(engine, &actor, id),
                Err(_) => json!({ "error": "not_found", "message": "There's no such training job." }),
            };
            let status = if res["error"] == "not_a_manager" { 403 } else { 200 };
            reply(request, status, &res);
        }
        (Method::Post, path) if path.starts_with("/api/studio/models/") && path.ends_with("/promote") => match body_of(&mut request) {
            Ok(body) => {
                let id = path.trim_start_matches("/api/studio/models/").trim_end_matches("/promote");
                let res = match id.parse::<i64>() {
                    Ok(id) => sepia_engine::studio::promote_model(engine, &actor, id, &body),
                    Err(_) => json!({ "error": "not_found", "message": "There's no such registered model." }),
                };
                let status = if res["error"] == "not_a_manager" { 403 } else { 200 };
                reply(request, status, &res);
            }
            Err(why) => reply(request, 400, &why),
        },
        (Method::Post, path) if path.starts_with("/api/studio/models/") && path.ends_with("/rollback") => match body_of(&mut request) {
            Ok(body) => {
                let id = path.trim_start_matches("/api/studio/models/").trim_end_matches("/rollback");
                let res = match id.parse::<i64>() {
                    Ok(id) => sepia_engine::studio::rollback_model(engine, &actor, id, &body),
                    Err(_) => json!({ "error": "not_found", "message": "There's no such registered model." }),
                };
                let status = if res["error"] == "not_a_manager" { 403 } else { 200 };
                reply(request, status, &res);
            }
            Err(why) => reply(request, 400, &why),
        },
        (Method::Get, "/api/ai/endpoints") => {
            let listed = sepia_gateway::list(&mut engine.client).map(|all| {
                // Only what someone choosing one needs, not which variable holds its key, nor which agents use it. One for
                // search or reranking can't answer, so it's no choice.
                let jobs = |e: &Value| -> Vec<Value> { e["jobs"].as_array().into_iter().flatten().filter(|j| !j.as_str().unwrap_or_default().starts_with("agent:")).cloned().collect() };
                let endpoints: Vec<Value> = all["endpoints"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|e| e["does"] == "chat")
                    .map(|e| json!({ "name": e["name"], "model": e["model"], "runs": e["runs"], "highest_level": e["highest_level"], "jobs": jobs(e) }))
                    .collect();
                json!({ "endpoints": endpoints })
            });
            if !engine.log_helper(&actor, "ai_endpoints", &json!({}), "ok") {
                return reply(request, 503, &not_on_record());
            }
            reply(request, 200, &listed.unwrap_or_else(|_| json!({ "endpoints": [] })));
        }
        (Method::Get, "/api/settings") => {
            let read = sepia_engine::settings::read(engine, &actor);
            let status = if read["error"] == "not_a_manager" { 403 } else { 200 };
            reply(request, status, &read);
        }
        (Method::Post, "/api/settings") => match body_of(&mut request) {
            Ok(body) => {
                let changed = sepia_engine::settings::change(engine, &actor, &body);
                let status = if changed["error"] == "not_a_manager" { 403 } else { 200 };
                reply(request, status, &changed);
            }
            Err(why) => reply(request, 400, &why),
        },
        (Method::Get, "/api/setup") => {
            let read = sepia_engine::setup::read(engine, &actor);
            let status = if read["error"] == "no_setup" { 404 } else { 200 };
            reply(request, status, &read);
        }
        (Method::Post, "/api/setup") => match body_of(&mut request) {
            Ok(body) => {
                let changed = sepia_engine::setup::change(engine, &actor, &body);
                let status = match changed["error"].as_str() {
                    None => 200,
                    Some("no_setup") => 404,
                    Some("store_unavailable" | "failed") => 503,
                    Some(_) => 400,
                };
                reply(request, status, &changed);
            }
            Err(why) => reply(request, 400, &why),
        },
        (Method::Get, "/api/access") => {
            let read = sepia_engine::directory::read(engine, &actor);
            let status = match read["error"].as_str() {
                None => 200,
                Some("not_a_manager") => 403,
                Some(_) => 503,
            };
            reply(request, status, &read)
        }
        (Method::Post, "/api/access") => match body_of(&mut request) {
            Ok(body) => {
                let changed = sepia_engine::directory::change(engine, &actor, &body);
                let status = match changed["error"].as_str() {
                    None => 200,
                    Some("not_a_manager") => 403,
                    Some(_) => 400,
                };
                reply(request, status, &changed)
            }
            Err(why) => reply(request, 400, &why),
        },
        (Method::Get, "/api/setups") => {
            let read = sepia_engine::setups::read(engine, &actor);
            let status = if read["error"] == "not_a_manager" { 403 } else { 200 };
            reply(request, status, &read);
        }
        (Method::Post, "/api/setups") => match body_of(&mut request) {
            Ok(body) => {
                let changed = sepia_engine::setups::change(engine, &actor, &body);
                let status = if changed["error"] == "not_a_manager" { 403 } else { 200 };
                reply(request, status, &changed);
            }
            Err(why) => reply(request, 400, &why),
        },
        (Method::Get, "/api/audit/export") => {
            // The audit log as NDJSON: for whoever may manage, as themselves, and on the log itself.
            let (from, to, of) = (query_param(request.url(), "from"), query_param(request.url(), "to"), query_param(request.url(), "actor"));
            match sepia_engine::audit::export_of(engine, &actor, from.as_deref(), to.as_deref(), of.as_deref()) {
                Ok(lines) => {
                    let response = tiny_http::Response::from_data(lines)
                        .with_header(header("Content-Type", "application/x-ndjson"))
                        .with_header(header("Content-Disposition", "attachment; filename=\"sepia-audit.ndjson\""))
                        .with_header(header("Cache-Control", "no-store"))
                        .with_header(header("X-Content-Type-Options", "nosniff"));
                    let _ = request.respond(response);
                }
                Err(refused) => {
                    let status = match refused["error"].as_str() {
                        Some("not_a_manager") => 403,
                        Some("bad_range") => 400,
                        _ => 500,
                    };
                    reply(request, status, &refused);
                }
            }
        }
        (Method::Get, path) if path.starts_with("/api/setups/teams-app") => {
            // Sepia's app for Teams, to upload in Teams admin: for whoever may manage, and on the record.
            let query = request.url().split_once('?').map(|(_, q)| q.to_string()).unwrap_or_default();
            let param = |k: &str| query.split('&').filter_map(|p| p.split_once('=')).find(|(name, _)| *name == k).map(|(_, v)| sepia_engine::oidc::decoded(v)).unwrap_or_default();
            let manager = sepia_engine::manager::may_manage(engine, &actor);
            engine.log_helper(&actor, "setups.teams_app", &json!({}), if manager { "ok" } else { "refused" });
            if !manager {
                return reply(request, 403, &json!({ "error": "not_a_manager", "message": "Setups are for people who may manage." }));
            }
            match sepia_engine::setups::teams_app(&param("app_id"), &param("address")) {
                Ok(zipped) => {
                    let response = tiny_http::Response::from_data(zipped)
                        .with_header(tiny_http::Header::from_bytes("Content-Type", "application/zip").expect("a valid header"))
                        .with_header(tiny_http::Header::from_bytes("Content-Disposition", "attachment; filename=\"sepia-for-teams.zip\"").expect("a valid header"));
                    let _ = request.respond(response);
                }
                Err(why) => reply(request, 400, &json!({ "error": "refused", "message": why })),
            }
        }
        (Method::Get, "/api/mail") => {
            let read = sepia_engine::mail::read(engine, &actor);
            reply(request, 200, &read);
        }
        (Method::Post, "/api/mail") => match body_of(&mut request) {
            Ok(body) => {
                let changed = sepia_engine::mail::change(engine, &actor, &body);
                let status = if changed["error"] == "not_a_manager" { 403 } else { 200 };
                reply(request, status, &changed);
            }
            Err(why) => reply(request, 400, &why),
        },
        (Method::Get, "/api/slack") => {
            let read = sepia_engine::slack::read(engine, &actor);
            reply(request, 200, &read);
        }
        (Method::Post, "/api/slack") => match body_of(&mut request) {
            Ok(body) => {
                let changed = sepia_engine::slack::change(engine, &actor, &body);
                let status = if changed["error"] == "not_a_manager" { 403 } else { 200 };
                reply(request, status, &changed);
            }
            Err(why) => reply(request, 400, &why),
        },
        (Method::Get, "/api/discord") => {
            let read = sepia_engine::discord::read(engine, &actor);
            reply(request, 200, &read);
        }
        (Method::Post, "/api/discord") => match body_of(&mut request) {
            Ok(body) => {
                let changed = sepia_engine::discord::change(engine, &actor, &body);
                let status = if changed["error"] == "not_a_manager" { 403 } else { 200 };
                reply(request, status, &changed);
            }
            Err(why) => reply(request, 400, &why),
        },
        (Method::Get, "/api/teams") => {
            let read = sepia_engine::teams::read(engine, &actor);
            reply(request, 200, &read);
        }
        (Method::Post, "/api/teams") => match body_of(&mut request) {
            Ok(body) => {
                let changed = sepia_engine::teams::change(engine, &actor, &body);
                let status = if changed["error"] == "not_a_manager" { 403 } else { 200 };
                reply(request, status, &changed);
            }
            Err(why) => reply(request, 400, &why),
        },
        (Method::Get, "/api/views") => {
            let listed = sepia_engine::views::list(engine, &actor, None);
            reply(request, 200, &listed);
        }
        (Method::Post, "/api/views") => match body_of(&mut request) {
            Ok(body) => {
                let saved = sepia_engine::views::save(engine, &actor, &body);
                reply(request, 200, &saved);
            }
            Err(why) => reply(request, 400, &why),
        },
        // Removing is the only change a view takes: one made differently is a new view.
        (Method::Post, path) if path.starts_with("/api/views/") => match path.trim_start_matches("/api/views/").parse::<i64>() {
            Ok(id) => {
                let removed = sepia_engine::views::remove(engine, &actor, id);
                let status = if removed["error"] == "not_found" { 404 } else { 200 };
                reply(request, status, &removed);
            }
            Err(_) => reply(request, 404, &json!({ "error": "not_found", "message": "There's no such view." })),
        },
        (Method::Get, "/api/dashboards") => {
            let listed = sepia_engine::dashboards::list(engine, &actor);
            reply(request, 200, &listed);
        }
        (Method::Post, "/api/dashboards") => match body_of(&mut request) {
            Ok(body) => {
                let made = sepia_engine::dashboards::create(engine, &actor, &body);
                reply(request, 200, &made);
            }
            Err(why) => reply(request, 400, &why),
        },
        (Method::Post, path) if path.starts_with("/api/dashboards/") && path.ends_with("/rename") => match body_of(&mut request) {
            Ok(body) => {
                let which = path.trim_start_matches("/api/dashboards/").trim_end_matches("/rename");
                let renamed = sepia_engine::dashboards::rename(engine, &actor, which, &body);
                let status = if renamed["error"] == "not_found" { 404 } else { 200 };
                reply(request, status, &renamed);
            }
            Err(why) => reply(request, 400, &why),
        },
        (Method::Post, path) if path.starts_with("/api/dashboards/") && path.ends_with("/delete") => {
            let which = path.trim_start_matches("/api/dashboards/").trim_end_matches("/delete");
            let removed = sepia_engine::dashboards::remove(engine, &actor, which);
            let status = if removed["error"] == "not_found" { 404 } else { 200 };
            reply(request, status, &removed);
        }
        (Method::Post, path) if path.starts_with("/api/dashboards/") && path.ends_with("/starter") => {
            let which = path.trim_start_matches("/api/dashboards/").trim_end_matches("/starter");
            let added = sepia_engine::dashboards::starter(engine, &actor, which);
            reply(request, 200, &added);
        }
        (Method::Post, "/api/dashboards/pin") => match body_of(&mut request) {
            Ok(body) => {
                let pinned = sepia_engine::dashboards::pin(engine, &actor, &body);
                reply(request, 200, &pinned);
            }
            Err(why) => reply(request, 400, &why),
        },
        // A board's layout, and then each widget on its own, so one slow read doesn't hold up the rest.
        (Method::Get, path) if path.starts_with("/api/boards/") => {
            let rest = path.trim_start_matches("/api/boards/");
            let (which, about) = match rest.split_once("/about/") {
                Some((which, object)) => (which, Some(percent_decoded(object))),
                None => (rest, None),
            };
            let read = sepia_engine::dashboards::layout(engine, &actor, which, about.as_deref());
            let status = if read["error"] == "not_found" { 404 } else { 200 };
            reply(request, status, &read);
        }
        (Method::Get, path) if path.starts_with("/api/charts/") => {
            let rest = path.trim_start_matches("/api/charts/");
            let (id, about) = match rest.split_once("/about/") {
                Some((id, object)) => (id, Some(percent_decoded(object))),
                None => (rest, None),
            };
            let ran = match id.parse::<i64>() {
                Ok(id) => sepia_engine::dashboards::widget(engine, &actor, id, about.as_deref()),
                Err(_) => json!({ "error": "not_found", "message": "There's no such widget." }),
            };
            let status = if ran["error"] == "not_found" { 404 } else { 200 };
            reply(request, status, &ran);
        }
        // A board about a type is opened on a record, given after `/about/`, as `Type/id` with its parts encoded.
        (Method::Get, path) if path.starts_with("/api/dashboards/") => {
            let rest = path.trim_start_matches("/api/dashboards/");
            let (which, about) = match rest.split_once("/about/") {
                Some((which, object)) => (which, Some(percent_decoded(object))),
                None => (rest, None),
            };
            let read = sepia_engine::dashboards::read(engine, &actor, which, about.as_deref());
            let status = if read["error"] == "not_found" { 404 } else { 200 };
            reply(request, status, &read);
        }
        (Method::Post, path) if path.starts_with("/api/charts/") => match (path.trim_start_matches("/api/charts/").parse::<i64>(), body_of(&mut request)) {
            (Ok(widget), Ok(body)) => {
                let arranged = sepia_engine::dashboards::arrange(engine, &actor, widget, &body);
                reply(request, 200, &arranged);
            }
            (_, Err(why)) => reply(request, 400, &why),
            (Err(_), _) => reply(request, 404, &json!({ "error": "not_found", "message": "There's no such chart." })),
        },
        (Method::Get, "/api/copilot") => {
            let listed = reason::sessions(engine, &actor);
            reply(request, 200, &listed);
        }
        (Method::Get, "/api/copilot/models") => {
            if !engine.log_helper(&actor, "copilot_models", &json!({}), "ok") {
                return reply(request, 503, &not_on_record());
            }
            reply(request, 200, &reason::models(engine, &actor));
        }
        (Method::Get, path) if path.starts_with("/api/copilot/") => match path.trim_start_matches("/api/copilot/").parse::<i64>() {
            Ok(id) => {
                let found = reason::session(engine, &actor, id);
                let status = if found["error"] == "not_found" { 404 } else { 200 };
                reply(request, status, &found);
            }
            Err(_) => reply(request, 404, &json!({ "error": "not_found", "message": "There's no such session, or it isn't yours." })),
        },
        (Method::Post, path) if path.starts_with("/tools/") => {
            let name = path.trim_start_matches("/tools/").to_string();
            // An import and a dropped PDF carry their file, so they may be as long as a file put on a record.
            let body = if name == "import" || name == "drop_file" { body_upto(&mut request, LONGEST_UPLOAD) } else { body_of(&mut request) };
            match body {
                Ok(args) => {
                    // Replaying an agent runs its model once for each case.
                    let _place = match (name.as_str(), CopilotPlace::take(asking, most_asking)) {
                        ("run_agent_eval", None) => return models_busy(request),
                        ("run_agent_eval", place) => place,
                        _ => None,
                    };
                    let answer = match &token {
                        Some(token) => {
                            engine.set_through(Some("api"));
                            let out = engine.call_with_token(token, &name, &args);
                            engine.set_through(None);
                            out
                        }
                        None => engine.call(&actor, &name, &args),
                    };
                    reply(request, 200, &answer);
                }
                Err(why) => reply(request, 400, &why),
            }
        }
        _ => reply(request, 404, &json!({ "error": "not_found", "message": "There's no such route." })),
    }
}

/// Answers requests on `workers` threads, each with its own connection to the store, until the server stops. When a
/// sync loads a new model, each moves to it before its next request. The store must be up to date already: the
/// threads don't migrate it (see `Engine::connect`).
pub fn serve(server: &Server, live: &Live, store: &str, workers: usize, app: &App) {
    serve_until(server, live, store, workers, app, &AtomicBool::new(false));
}

/// Whether `/api/health` can be answered, and the request if it can't be here. It needs no account and no model, so
/// it's answered before anything else, even while the store can't be reached.
fn health(request: Request, store: impl FnOnce() -> bool, app: &App) -> Option<Request> {
    if request.url().split('?').next() != Some("/api/health") {
        return Some(request);
    }
    let worker = app.worker.as_ref().is_some_and(|w| w.program.is_file());
    let (status, body) = sepia_engine::production::readiness(store(), worker);
    reply(request, status, &body);
    None
}

/// The same as `serve`, until `stop` is set: then no thread takes another request, each finishes the one it's
/// answering, and this returns. A request still waiting to be taken then gets no answer.
pub fn serve_until(server: &Server, live: &Live, store: &str, workers: usize, app: &App, stop: &AtomicBool) {
    let asking = AtomicUsize::new(0);
    let most_asking = (workers / 2).max(1);
    // The live updates' streams, and the listener that passes on what the worker and the background loops send.
    let hub = sepia_engine::events::Hub::new();
    std::thread::scope(|scope| {
        scope.spawn(|| sepia_engine::events::listen(&hub, live, store, stop));
        for _ in 0..workers.max(1) {
            scope.spawn(|| {
                OVER_HTTPS.with(|over| over.set(app.secure_cookie));
                let mut waiting: Option<Request> = None;
                loop {
                    let compiled = live.current();
                    let mut engine = match Engine::connect(&compiled, store) {
                        Ok(engine) => engine,
                        Err(e) => {
                            eprintln!("sepia: a thread answering requests couldn't open the store, so it tries again in 5 seconds: {e}");
                            // Nothing waits through that: what's waiting now is told to try again.
                            if let Some(request) = waiting.take().and_then(|r| health(r, || false, app)) {
                                reply(request, 503, &store_unavailable());
                            }
                            while let Ok(Some(request)) = server.try_recv() {
                                if let Some(request) = health(request, || false, app) {
                                    reply(request, 503, &store_unavailable());
                                }
                            }
                            if stop.load(Ordering::SeqCst) {
                                return;
                            }
                            std::thread::sleep(std::time::Duration::from_secs(5));
                            continue;
                        }
                    };
                    // Opening a file a data lake lists needs the worker, which holds the lake's login.
                    engine.worker = app.worker.clone();
                    engine.events = Some(hub.clone());
                    // A connection only finds out it has broken, such as when Postgres restarts, when it's next used. So
                    // it's checked before each request that needs the store, and made again if it has broken, rather
                    // than failing that request. Only a request carried over to a connection just made for it isn't.
                    let mut fresh = waiting.is_some();
                    loop {
                        let request = match waiting.take() {
                            Some(request) => request,
                            // It looks every second whether it's been told to stop, between requests.
                            None => match server.recv_timeout(std::time::Duration::from_secs(1)) {
                                _ if stop.load(Ordering::SeqCst) => return,
                                Ok(Some(request)) => request,
                                Ok(None) => continue,
                                Err(_) => return,
                            },
                        };
                        if request.url().starts_with("/api/") || request.url().starts_with("/tools/") || request.url().starts_with("/scim/") {
                            if !fresh && (engine.client.is_closed() || engine.client.is_valid(std::time::Duration::from_secs(5)).is_err()) {
                                waiting = Some(request);
                                break;
                            }
                            fresh = false;
                            live.catch_up(&mut engine.client);
                            if !Arc::ptr_eq(&compiled, &live.current()) {
                                waiting = Some(request);
                                break;
                            }
                        }
                        // The store has just answered, on a connection checked or just made, so Sepia can answer.
                        let Some(request) = health(request, || true, app) else { continue };
                        handle(&mut engine, app, request, &asking, most_asking);
                    }
                }
            });
        }
    });
    // The streams are ended, so none holds the stop open: each browser reconnects to whatever starts next.
    hub.stop(std::time::Duration::from_secs(1));
}
