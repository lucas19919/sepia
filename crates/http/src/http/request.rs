//! Request and response types backed by `axum` + `tokio::sync::oneshot` (replacing vendored `tiny_http`).

use super::App;
use sepia_engine::events::EventStream;
use serde_json::{Value, json};
use std::io::Cursor;
use std::net::SocketAddr;
use tokio::sync::oneshot;

/// The most a request can hold. A question or a tool's arguments never need more.
const LONGEST_BODY: u64 = 1024 * 1024;

/// The most a file put on a record may be sent as: 25 MB of bytes, as base64, with room for its name.
pub(super) const LONGEST_UPLOAD: u64 = (sepia_engine::tools::attachments::MOST_BYTES as u64) / 3 * 4 + 64 * 1024;

thread_local! {
    /// Whether this request answers over HTTPS, as `secure_cookie` says, so every answer tells the browser to keep to it.
    pub(super) static OVER_HTTPS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// How long a browser keeps to HTTPS once told to: a year.
pub(super) const HSTS: &str = "max-age=31536000";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
    Other(String),
}

impl Method {
    pub(super) fn from_axum(m: &axum::http::Method) -> Self {
        match *m {
            axum::http::Method::GET => Method::Get,
            axum::http::Method::POST => Method::Post,
            axum::http::Method::PUT => Method::Put,
            axum::http::Method::PATCH => Method::Patch,
            axum::http::Method::DELETE => Method::Delete,
            axum::http::Method::HEAD => Method::Head,
            axum::http::Method::OPTIONS => Method::Options,
            _ => Method::Other(m.as_str().to_string()),
        }
    }

    pub(super) fn as_str(&self) -> &str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
            Method::Head => "HEAD",
            Method::Options => "OPTIONS",
            Method::Other(s) => s.as_str(),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Header {
    pub(super) name: String,
    pub(super) value: String,
}

pub(super) fn header(name: &str, value: &str) -> Header {
    Header { name: name.to_string(), value: value.to_string() }
}

pub(super) struct Response {
    pub(super) status: u16,
    pub(super) headers: Vec<Header>,
    pub(super) body: Vec<u8>,
}

impl Response {
    pub(super) fn from_data(data: impl Into<Vec<u8>>) -> Self {
        Self { status: 200, headers: Vec::new(), body: data.into() }
    }

    pub(super) fn from_string(text: impl Into<String>) -> Self {
        Self::from_data(text.into().into_bytes())
    }

    pub(super) fn with_status_code(mut self, status: u16) -> Self {
        self.status = status;
        self
    }

    pub(super) fn with_header(mut self, h: Header) -> Self {
        self.headers.push(h);
        self
    }

    pub(super) fn add_header(&mut self, h: Header) {
        self.headers.push(h);
    }
}

pub(super) enum HttpReply {
    Standard(Response),
    Sse { stream: EventStream, over_https: bool },
}

pub(super) struct Request {
    pub(super) method: Method,
    pub(super) url: String,
    pub(super) headers: Vec<(String, String)>,
    pub(super) body: Cursor<Vec<u8>>,
    pub(super) body_len: Option<usize>,
    pub(super) remote_addr: Option<SocketAddr>,
    pub(super) http11: bool,
    pub(super) responder: Option<oneshot::Sender<HttpReply>>,
}

impl Request {
    pub(super) fn url(&self) -> &str {
        &self.url
    }

    pub(super) fn method(&self) -> &Method {
        &self.method
    }

    pub(super) fn headers(&self) -> &[(String, String)] {
        &self.headers
    }

    pub(super) fn body_length(&self) -> Option<usize> {
        self.body_len
    }

    pub(super) fn as_reader(&mut self) -> &mut Cursor<Vec<u8>> {
        &mut self.body
    }

    pub(super) fn remote_addr(&self) -> Option<SocketAddr> {
        self.remote_addr
    }

    pub(super) fn is_http11_or_newer(&self) -> bool {
        self.http11
    }

    pub(super) fn respond(mut self, response: Response) -> Result<(), ()> {
        if let Some(tx) = self.responder.take() {
            let _ = tx.send(HttpReply::Standard(response));
        }
        Ok(())
    }

    pub(super) fn respond_sse(mut self, stream: EventStream, over_https: bool) {
        if let Some(tx) = self.responder.take() {
            let _ = tx.send(HttpReply::Sse { stream, over_https });
        }
    }
}

/// Whether the browser takes an answer packed this way.
pub(super) fn takes(request: &Request, coding: &str) -> bool {
    header_value(request, "Accept-Encoding").is_some_and(|all| {
        all.split(',').any(|one| {
            let mut parts = one.split(';').map(str::trim);
            parts.next() == Some(coding) && !parts.any(|p| p.strip_prefix("q=").and_then(|q| q.parse::<f32>().ok()) == Some(0.0))
        })
    })
}

/// An answer this long or longer goes out compressed. A shorter one fits in one packet as it is.
const PACK_FROM: usize = 1400;

fn gzipped(bytes: &[u8]) -> Option<Vec<u8>> {
    use std::io::Write;
    let mut pack = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    pack.write_all(bytes).ok()?;
    pack.finish().ok()
}

pub(super) fn reply_with(request: Request, status: u16, body: &Value, mut headers: Vec<Header>) {
    let mut bytes = body.to_string().into_bytes();
    if bytes.len() >= PACK_FROM && takes(&request, "gzip") && let Some(packed) = gzipped(&bytes) {
        bytes = packed;
        headers.push(header("Content-Encoding", "gzip"));
    }
    headers.push(header("Content-Type", "application/json"));
    send(request, Response::from_data(bytes).with_status_code(status), headers);
}

pub(super) fn reply(request: Request, status: u16, body: &Value) {
    reply_with(request, status, body, Vec::new());
}

/// Sends an answer that isn't JSON, with what every answer says: it's never kept in a cache, never taken for another
/// kind of file, and over HTTPS, the browser keeps to it.
pub(super) fn send(request: Request, mut response: Response, headers: Vec<Header>) {
    for h in headers {
        response.add_header(h);
    }
    response.add_header(header("Cache-Control", "no-store"));
    response.add_header(header("X-Content-Type-Options", "nosniff"));
    if OVER_HTTPS.with(std::cell::Cell::get) {
        response.add_header(header("Strict-Transport-Security", HSTS));
    }
    let _ = request.respond(response);
}

/// A name safe to put in a header, which may hold neither a quote, a path nor another header.
pub(super) fn file_name(name: &str) -> String {
    let name: String = name.chars().filter(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\\' | '/' | ';')).take(180).collect();
    if name.is_empty() { "file".to_string() } else { name }
}

/// Sends a file to save.
pub(super) fn download(request: Request, kind: &str, name: &str, bytes: Vec<u8>) {
    let saved = format!("attachment; filename=\"{}\"", file_name(name));
    send(request, Response::from_data(bytes), vec![header("Content-Type", kind), header("Content-Disposition", &saved)]);
}

/// What a request for something that isn't there is told.
pub(super) fn no_route() -> Value {
    json!({ "error": "not_found", "message": "There's no such route." })
}

/// What a request is told when the store can't be reached. It says nothing about why, which is in the server's log.
pub(super) fn store_unavailable() -> Value {
    json!({ "error": "store_unavailable", "message": "Sepia can't reach its store just now.", "fix": "Try again in a minute. If it goes on, whoever runs Sepia should check the store is running." })
}

pub(super) fn header_value<'r>(request: &'r Request, name: &str) -> Option<&'r str> {
    request.headers().iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

pub(super) fn bearer(request: &Request) -> Option<String> {
    header_value(request, "Authorization").and_then(|v| v.strip_prefix("Bearer ")).map(|token| token.trim().to_string())
}

pub(super) fn cookie(request: &Request, wanted: &str) -> Option<String> {
    let cookies = header_value(request, "Cookie")?;
    cookies.split(';').filter_map(|pair| pair.trim().split_once('=')).find(|(name, _)| *name == wanted).map(|(_, value)| value.to_string()).filter(|v| !v.is_empty())
}

/// Whether Sepia's own screens sent this: JSON, with `X-Sepia: 1`. Another site's page can post a form to Sepia, but
/// can't send JSON or add that header without asking first, and nothing here says yes.
pub(super) fn from_sepia(request: &Request) -> bool {
    let json = header_value(request, "Content-Type").is_some_and(|v| v.trim().to_ascii_lowercase().starts_with("application/json"));
    json && header_value(request, "X-Sepia") == Some("1")
}

/// The address a request came from, for holding back one that keeps guessing passwords, and for the record.
pub(super) fn source(app: &App, request: &Request) -> String {
    let forwarded = if app.forwarded_for { header_value(request, "X-Forwarded-For").and_then(|v| v.rsplit(',').next()).map(str::trim).filter(|v| !v.is_empty()) } else { None };
    match forwarded {
        Some(address) => address.to_string(),
        None => request.remote_addr().map(|a| a.ip().to_string()).unwrap_or_else(|| "unknown".to_string()),
    }
}

/// Text made safe to put in an address's query.
pub(super) fn query_text(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A path part as it was before the browser encoded it. A broken escape is kept as it is.
pub(super) fn percent_decoded(part: &str) -> String {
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

pub(super) fn query_param(url: &str, wanted: &str) -> Option<String> {
    let (_, query) = url.split_once('?')?;
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(k, _)| *k == wanted)
        .map(|(_, v)| percent_decoded(&v.replace('+', " ")))
        .filter(|v| !v.is_empty())
}

pub(super) fn body_of(request: &mut Request) -> Result<Value, Value> {
    body_upto(request, LONGEST_BODY)
}

/// A JSON body of at most `longest` bytes.
pub(super) fn body_upto(request: &mut Request, longest: u64) -> Result<Value, Value> {
    use std::io::Read;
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
