//! Files: the app's own, and those on a record.

use super::App;
use super::request::*;
use sepia_engine::{Actor, Engine};
use serde_json::{Value, json};
use std::io::Read;
use std::path::Path;
use tiny_http::{Method, Request, Response};

/// The app's own files. A path that isn't a file is a screen, so it gets the app, and nothing outside the app's
/// folder can be named.
pub(super) fn serve_app(app: &App, request: Request, url: &str) {
    let Some(dir) = &app.dir else {
        return reply(request, 404, &json!({ "error": "no_app", "message": "This server has no app to show.", "fix": "Build it with `bun run build` in app/, and start the server with --app." }));
    };
    let parts: Vec<&str> = url.split('/').filter(|p| !p.is_empty()).collect();
    let safe = parts.iter().all(|p| *p != ".." && *p != "." && !p.contains('\\') && !p.contains(':'));
    let wanted = if safe { parts.iter().fold(dir.clone(), |path, part| path.join(part)) } else { dir.join("index.html") };
    let file = if wanted.is_file() { wanted } else { dir.join("index.html") };
    // The build leaves each script and stylesheet compressed beside itself, and the browser gets the smallest it takes.
    let packed = [("br", "br"), ("gzip", "gz")].into_iter().find_map(|(coding, end)| {
        let mut beside = file.clone().into_os_string();
        beside.push(format!(".{end}"));
        if takes(&request, coding) { std::fs::read(beside).ok().map(|bytes| (bytes, Some(coding))) } else { None }
    });
    let Some((bytes, coding)) = packed.or_else(|| std::fs::read(&file).ok().map(|bytes| (bytes, None))) else {
        return reply(request, 404, &json!({ "error": "no_app", "message": "The app isn't built.", "fix": "Run `bun run build` in app/." }));
    };
    // A page is asked for each time, so a new version shows at once. A logo or an icon is kept for an hour.
    let cache = if file.starts_with(dir.join("assets")) {
        "public, max-age=31536000, immutable"
    } else if matches!(file.extension().and_then(|e| e.to_str()), Some("svg" | "png" | "ico")) {
        "public, max-age=3600"
    } else {
        "no-cache"
    };
    let mut response = Response::from_data(bytes).with_header(header("Content-Type", content_type(&file)));
    // An embedded board is the one screen another site may show inside its own page. It changes nothing, and Sepia's
    // sign-in isn't sent to it there, so nothing can be done through it. Every other screen may only be Sepia's own.
    let embedded = url.strip_prefix("/embed/").is_some_and(|board| !board.is_empty() && !board.contains('/'));
    let ancestors = if embedded { "*" } else { "'none'" };
    let policy = format!("default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; connect-src 'self'; frame-ancestors {ancestors}; base-uri 'none'; form-action 'self'");
    let mut headers = vec![
        header("Cache-Control", cache),
        header("Vary", "Accept-Encoding"),
        header("X-Content-Type-Options", "nosniff"),
        header("Referrer-Policy", "no-referrer"),
        // Everything the app needs is its own: no fonts, scripts or calls from anywhere else.
        header("Content-Security-Policy", &policy),
    ];
    if let Some(coding) = coding {
        headers.push(header("Content-Encoding", coding));
    }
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

/// `/api/records/TYPE/ID/attachments`: `GET` lists the files on a record, and `POST` with `name`, `mime_type` and
/// `content_base64` puts one on it. `GET .../attachments/DOCUMENT` gives one's bytes, as a download, or with
/// `?inline=1` shown in the page if it's a picture or a PDF. The type and id are each one part of the path, encoded.
/// Each is a call through the guard, and on the audit log: a record or file the person may not read is a 404, as a
/// missing one is.
pub(super) fn attachments_route(engine: &mut Engine, actor: &Actor, mut request: Request, method: &Method, rest: &str) {
    let parts: Vec<String> = rest.split('/').map(sepia_engine::oidc::decoded).collect();
    if parts.len() < 3 || parts[2] != "attachments" || parts[0].is_empty() || parts[1].is_empty() {
        return reply(request, 404, &no_route());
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
            let kind = plain_kind(answer["mime_type"].as_str().unwrap_or_default());
            let name = file_name(answer["filename"].as_str().unwrap_or_default());
            let shown = inline && shown_inline(kind);
            let headers = vec![
                header("Content-Type", if shown || !inline { kind } else { "application/octet-stream" }),
                header("Content-Disposition", &format!("{}; filename=\"{name}\"", if shown { "inline" } else { "attachment" })),
                header("Referrer-Policy", "no-referrer"),
                // A file is only ever itself: it runs nothing, loads nothing, and only Sepia's own pages may show it.
                header("Content-Security-Policy", "default-src 'none'; img-src 'self'; style-src 'unsafe-inline'; frame-ancestors 'self'"),
            ];
            send(request, Response::from_data(bytes), headers);
        }
        _ => reply(request, 404, &no_route()),
    }
}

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

/// `/api/files/download?object=Type/id`: the bytes of a record that is a file, to save.
pub(super) fn download_file(engine: &mut Engine<'_>, actor: &Actor, request: Request) {
    let Some(object) = query_param(request.url(), "object") else {
        return reply(request, 400, &json!({ "error": "missing_object", "message": "Specify which file record to download." }));
    };
    match engine.download_file(actor, &object) {
        Ok((name, kind, bytes)) => download(request, plain_kind(&kind), &name, bytes),
        Err(refusal) => {
            let status = if refusal.code == "not_found" || refusal.code == "withheld" { 404 } else { 400 };
            reply(request, status, &json!({ "error": refusal.code, "message": refusal.message, "fix": refusal.fix }));
        }
    }
}

/// A file's kind if it's safe to put in a header, or the one that says nothing.
fn plain_kind(kind: &str) -> &str {
    if kind.contains('/') && kind.chars().all(|c| c.is_ascii_graphic() && c != ';') { kind } else { "application/octet-stream" }
}
