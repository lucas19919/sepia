//! The HTTP API, for the app and other programs. Requests are read and answered on `tokio`, and each that needs the store
//! borrows one of a few connections. It holds no rules of its own: every request goes through the same engine and guard as MCP. A change from a browser
//! has to be JSON with `X-Sepia: 1`, which another site's page can't send. A link that's expired, revoked or wrong
//! opens the same `not_found`, which names nothing.

mod files;
mod manage;
mod outside;
mod pool;
mod request;
mod routes;
mod sign_in;

use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderName, HeaderValue, Request as AxumRequest, Response as AxumResponse, StatusCode, Version};
use axum::routing::any;
use bytes::Bytes;
use futures_util::stream;
use pool::DbPool;
use request::{HttpReply, LONGEST_BODY, LONGEST_UPLOAD, Method, OVER_HTTPS, Request, reply, store_unavailable};
use sepia_engine::Engine;
use sepia_engine::events::Hub;
use sepia_engine::live::Live;
use sepia_engine::manager::Worker;
use sepia_engine::places::Places;
use std::io::Cursor;
use std::net::{SocketAddr, TcpListener};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;

/// Bound TCP listener for `serve` / `serve_until`, replacing `tiny_http::Server`.
pub struct HttpServer {
    listener: Mutex<Option<TcpListener>>,
    addr: SocketAddr,
}

impl HttpServer {
    pub fn bind(addr: &str) -> Result<Self, String> {
        let listener = TcpListener::bind(addr).map_err(|e| e.to_string())?;
        let local = listener.local_addr().map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        Ok(Self { listener: Mutex::new(Some(listener)), addr: local })
    }

    pub fn server_addr(&self) -> SocketAddr {
        self.addr
    }
}

/// Where the app's files are, how its cookie is set, and how the manager starts the worker.
#[derive(Clone)]
pub struct App {
    pub dir: Option<PathBuf>,
    /// Only over HTTPS, which anything but this machine needs in front of it.
    pub secure_cookie: bool,
    pub worker: Option<Worker>,
    /// Behind a proxy, the address a request came from is the last one in its `X-Forwarded-For`, which the proxy
    /// adds. Set only when a proxy that adds it is in front, or anyone could claim any address.
    pub forwarded_for: bool,
}

/// Answers one request: what needs no account, then what the account it's from may do.
fn handle(engine: &mut Engine<'_>, app: &App, request: Request, places: &Places) {
    let url = request.url().split('?').next().unwrap_or_default().to_string();
    let method = request.method().clone();
    let Some(request) = outside::route(engine, app, request, &method, &url, places) else { return };
    let Some(request) = sign_in::route(engine, app, request, &method, &url) else { return };
    let Some((request, who)) = sign_in::known(engine, app, request, &method, &url) else { return };
    routes::route(engine, app, request, &method, &url, who, places);
}

/// Whether `/api/health` can be answered, and the request if it can't be here. It needs no account and no model, so
/// it's answered before anything else, even while the store can't be reached.
fn health(request: Request, store_ok: bool, app: &App) -> Option<Request> {
    if request.url().split('?').next() != Some("/api/health") {
        return Some(request);
    }
    let worker = app.worker.as_ref().is_some_and(|w| w.program.is_file());
    let (status, body) = sepia_engine::production::readiness(store_ok, worker);
    reply(request, status, &body);
    None
}

/// Answers requests on `server` using `tokio` + `axum` and a bounded Postgres pool until stopped.
pub fn serve(server: &HttpServer, live: &Live, store: &str, workers: usize, app: &App) {
    serve_until(server, live, store, workers, app, &AtomicBool::new(false));
}

/// The same as `serve`, until `stop` is set: stops accepting new requests, drains in-flight handlers, and ends SSE streams.
pub fn serve_until(server: &HttpServer, live: &Live, store: &str, workers: usize, app: &App, stop: &AtomicBool) {
    let std_listener = server
        .listener
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take()
        .expect("HttpServer::serve_until called twice on the same listener");

    let hub = Hub::new();
    let places = Arc::new(Places::new((workers / 2).max(1)));
    let pool = DbPool::new(store.to_string(), workers.max(8));

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers.clamp(2, 16))
        .enable_all()
        .build()
        .expect("failed to build tokio runtime");

    std::thread::scope(|scope| {
        scope.spawn(|| sepia_engine::events::listen(&hub, live, store, stop));

        // SAFETY: a task may only hold what's `'static`, and `live` and `stop` are borrowed. Every task is on `rt`, which
        // this closure owns: dropping it waits for the blocking ones and ends the rest, before either borrow does.
        let live_ref: &'static Live = unsafe { std::mem::transmute::<&Live, &'static Live>(live) };
        let stop_ref: &'static AtomicBool = unsafe { std::mem::transmute::<&AtomicBool, &'static AtomicBool>(stop) };
        let app_clone = app.clone();
        let hub_clone = hub.clone();
        let hub_shutdown = hub.clone();
        let places_clone = places.clone();
        let pool_clone = pool.clone();
        let stop_notify = Arc::new(tokio::sync::Notify::new());
        let stop_notify_shutdown = stop_notify.clone();

        rt.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(std_listener).expect("tokio TcpListener from std");
            let state = Arc::new(BorrowedState {
                app: app_clone,
                pool: pool_clone,
                live: live_ref,
                hub: hub_clone,
                places: places_clone,
                stop_notify,
                uploads: tokio::sync::Semaphore::new(workers.max(1)),
            });
            let router = Router::new().fallback(any(dispatch)).with_state(state);
            let shutdown = async move {
                while !stop_ref.load(Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                // Abort half-arrived body reads and end every open SSE stream so graceful shutdown only waits on
                // requests already being answered.
                stop_notify_shutdown.notify_waiters();
                hub_shutdown.stop(Duration::from_secs(0));
            };
            let _ = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
                .with_graceful_shutdown(shutdown)
                .await;
        });
        drop(rt);
    });

    // The streams are ended, so none holds the stop open: each browser reconnects to whatever starts next.
    hub.stop(Duration::from_secs(1));
}

struct BorrowedState {
    app: App,
    pool: Arc<DbPool>,
    live: &'static Live,
    hub: Arc<Hub>,
    places: Arc<Places>,
    stop_notify: Arc<tokio::sync::Notify>,
    /// How many files are taken in at once, since each is held in memory whole.
    uploads: tokio::sync::Semaphore,
}

/// How much of a body that's too long is still taken in before the connection is closed.
const MOST_THROWN_AWAY: u64 = 4 * LONGEST_UPLOAD;
/// The longest a request's body may take to arrive: a file of 25 MB over a slow line.
const SLOWEST_BODY: Duration = Duration::from_secs(600);

/// The body, unless it's longer than `longest` or breaks off. The rest of a longer one is thrown away as it comes, up to
/// a limit, since a sender cut off while sending never sees the answer that says why.
async fn body_within(body: Body, known: Option<u64>, longest: u64) -> Option<Vec<u8>> {
    use futures_util::StreamExt;
    let mut parts = body.into_data_stream();
    let mut kept = Vec::new();
    let mut fits = known.is_none_or(|n| n <= longest);
    let mut came = 0;
    while let Some(part) = parts.next().await {
        let part = part.ok()?;
        came += part.len() as u64;
        if came > longest {
            fits = false;
            kept = Vec::new();
        }
        if came > MOST_THROWN_AWAY {
            break;
        }
        if fits {
            kept.extend_from_slice(&part);
        }
    }
    fits.then_some(kept)
}

/// Whether a request to `path` may carry a file, so it may be long: a file put on a record, an import or a dropped file.
fn takes_a_file(path: &str) -> bool {
    matches!(path, "/tools/import" | "/tools/drop_file") || (path.starts_with("/api/records/") && path.ends_with("/attachments"))
}

async fn dispatch(
    State(state): State<Arc<BorrowedState>>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    axum_req: AxumRequest<Body>,
) -> AxumResponse<Body> {
    let method = Method::from_axum(axum_req.method());
    let url = axum_req
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str().to_string())
        .unwrap_or_else(|| "/".to_string());
    let path = url.split('?').next().unwrap_or_default().to_string();
    let http11 = axum_req.version() >= Version::HTTP_11;
    let headers: Vec<(String, String)> = axum_req
        .headers()
        .iter()
        .filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string())))
        .collect();
    let content_len = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse::<usize>().ok());

    // The body is read before a connection is borrowed, so a slow sender holds none. Only what may carry a file may be
    // long, and nobody has signed in yet, so only so many of those are read at once, each for only so long.
    let upload = method == Method::Post && takes_a_file(&path);
    let longest = if upload { LONGEST_UPLOAD } else { LONGEST_BODY };
    let read = async {
        let _place = if upload { state.uploads.acquire().await.ok() } else { None };
        let known = content_len.map(|n| n as u64);
        tokio::time::timeout(SLOWEST_BODY, body_within(axum_req.into_body(), known, longest)).await.ok()?
    };
    let body_bytes = tokio::select! {
        read = read => match read {
            Some(bytes) => bytes,
            None => {
                let said = if upload {
                    serde_json::json!({ "error": "too_big", "message": "The file is larger than 25 MB, or took too long to arrive.", "fix": "Make it smaller, or keep it in the firm's file store." })
                } else {
                    serde_json::json!({ "error": "too_long", "message": "This request is too long, or took too long to arrive." })
                };
                return build_axum_response(
                    request::Response::from_string(said.to_string())
                        .with_status_code(413)
                        .with_header(request::header("Content-Type", "application/json"))
                        .with_header(request::header("Cache-Control", "no-store")),
                );
            }
        },
        // Sepia is stopping, so what's still arriving isn't waited for.
        _ = state.stop_notify.notified() => {
            return AxumResponse::builder()
                .status(StatusCode::SERVICE_UNAVAILABLE)
                .header("Connection", "close")
                .body(Body::empty())
                .unwrap();
        }
    };

    let (tx, rx) = oneshot::channel();
    let req = Request {
        method: method.clone(),
        url: url.clone(),
        headers,
        body: Cursor::new(body_bytes),
        body_len: content_len,
        remote_addr: Some(remote),
        http11,
        responder: Some(tx),
    };

    // The app's own files need no store.
    if method == Method::Get && !path.starts_with("/api/") && !path.starts_with("/tools/") && !path.starts_with("/scim/") {
        let app = state.app.clone();
        let path_owned = path.clone();
        let _ = tokio::task::spawn_blocking(move || {
            OVER_HTTPS.with(|over| over.set(app.secure_cookie));
            let Some(req) = outside::for_an_ai(&app, req, &path_owned) else { return };
            files::serve_app(&app, req, &path_owned);
        })
        .await;
        return finish_reply(rx).await;
    }

    let pooled = match state.pool.checkout(state.live).await {
        Ok(p) => p,
        Err(e) => {
            eprintln!("sepia: couldn't open the store: {e}");
            OVER_HTTPS.with(|over| over.set(state.app.secure_cookie));
            if let Some(req) = health(req, false, &state.app) {
                reply(req, 503, &store_unavailable());
            }
            return finish_reply(rx).await;
        }
    };

    let state_bg = state.clone();
    // A chat's webhook is answered at once and worked on after, so the answer is sent from the task, not at its end.
    tokio::task::spawn_blocking(move || {
        OVER_HTTPS.with(|over| over.set(state_bg.app.secure_cookie));
        let Some(req) = health(req, true, &state_bg.app) else { return };
        let compiled = state_bg.live.current();
        let mut pooled = pooled;
        let client = pooled.take();
        let mut engine = match Engine::from_pooled(&compiled, client) {
            Ok(engine) => engine,
            Err(e) => {
                eprintln!("sepia: engine init failed: {e}");
                reply(req, 503, &store_unavailable());
                return;
            }
        };
        engine.worker = state_bg.app.worker.clone();
        engine.events = Some(state_bg.hub.clone());
        let ok = catch_unwind(AssertUnwindSafe(|| handle(&mut engine, &state_bg.app, req, &state_bg.places))).is_ok();
        if ok {
            pooled.put_back(engine.into_client());
        } else {
            eprintln!("sepia: an answer broke off, as said above. The one asking got an error, and Sepia goes on.");
            // Its connection may be halfway through something, so it's closed rather than lent again.
        }
    });

    finish_reply(rx).await
}

async fn finish_reply(rx: oneshot::Receiver<HttpReply>) -> AxumResponse<Body> {
    match rx.await {
        Ok(HttpReply::Standard(resp)) => build_axum_response(resp),
        Ok(HttpReply::Sse { stream: event_stream, over_https }) => build_sse_response(event_stream, over_https),
        Err(_) => AxumResponse::builder()
            .status(StatusCode::INTERNAL_SERVER_ERROR)
            .header("Content-Type", "application/json")
            .body(Body::from(r#"{"error":"internal_error","message":"An unexpected error occurred."}"#))
            .unwrap(),
    }
}

fn build_axum_response(resp: request::Response) -> AxumResponse<Body> {
    let mut builder = AxumResponse::builder().status(StatusCode::from_u16(resp.status).unwrap_or(StatusCode::OK));
    for h in resp.headers {
        if let (Ok(name), Ok(val)) = (HeaderName::from_bytes(h.name.as_bytes()), HeaderValue::from_str(&h.value)) {
            builder = builder.header(name, val);
        }
    }
    builder.body(Body::from(resp.body)).unwrap()
}

fn build_sse_response(event_stream: sepia_engine::events::EventStream, over_https: bool) -> AxumResponse<Body> {
    let s = stream::unfold(event_stream, |mut st| async move {
        let chunk = st.next_chunk().await?;
        Some((Ok::<Bytes, std::convert::Infallible>(Bytes::from(chunk)), st))
    });
    let mut builder = AxumResponse::builder()
        .status(StatusCode::OK)
        .header("Content-Type", "text/event-stream; charset=utf-8")
        .header("Cache-Control", "no-store")
        .header("X-Content-Type-Options", "nosniff")
        .header("X-Accel-Buffering", "no");
    if over_https {
        builder = builder.header("Strict-Transport-Security", request::HSTS);
    }
    builder.body(Body::from_stream(s)).unwrap()
}
