//! The HTTP API, for the app and other programs. It holds no rules of its own: every request goes through the same
//! engine and guard as MCP. A change from a browser has to be JSON with `X-Sepia: 1`, which another site's page can't
//! send. A link that's expired, revoked or wrong opens the same `not_found`, which names nothing.

mod files;
mod manage;
mod outside;
mod request;
mod routes;
mod sign_in;

use request::{OVER_HTTPS, reply, store_unavailable};
use sepia_engine::Engine;
use sepia_engine::live::Live;
use sepia_engine::manager::Worker;
use sepia_engine::places::Places;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use tiny_http::{Method, Request, Server};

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

/// Answers one request: the app's own files, then what needs no account, then what the account it's from may do.
fn handle(engine: &mut Engine<'_>, app: &App, request: Request, places: &Places) {
    let url = request.url().split('?').next().unwrap_or_default().to_string();
    let method = request.method().clone();
    if method == Method::Get && !url.starts_with("/api/") && !url.starts_with("/tools/") && !url.starts_with("/scim/") {
        return files::serve_app(app, request, &url);
    }
    let Some(request) = outside::route(engine, app, request, &method, &url, places) else { return };
    let Some(request) = sign_in::route(engine, app, request, &method, &url) else { return };
    let Some((request, who)) = sign_in::known(engine, app, request, &method, &url) else { return };
    routes::route(engine, app, request, &method, &url, who, places);
}

/// How long a connection may go unused before it's tried with a limit on the wait.
const QUIET: std::time::Duration = std::time::Duration::from_secs(30);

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
    let places = Places::new((workers / 2).max(1));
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
                    // A connection only finds out it has broken when it's next used, so each request that needs the
                    // store starts by asking which model it was loaded with, and the connection is made again if that
                    // fails. A request carried over to one just made for it goes ahead whatever comes back.
                    let mut fresh = waiting.is_some();
                    let mut used = Instant::now();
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
                            let is_health = request.url().split('?').next() == Some("/api/health");
                            // Model reloads arrive via LISTEN/NOTIFY in `events::listen`, so hot API requests never pay
                            // a per-request `SELECT version FROM sepia.syncs` round-trip. Connections are only probed
                            // when closed, idle past `QUIET`, or explicitly answering `/api/health`.
                            let unhealthy = engine.client.is_closed()
                                || ((is_health || used.elapsed() > QUIET) && engine.client.is_valid(std::time::Duration::from_secs(5)).is_err());
                            if (unhealthy && !fresh) || !Arc::ptr_eq(&compiled, &live.current()) {
                                waiting = Some(request);
                                break;
                            }
                            fresh = false;
                            used = Instant::now();
                        }
                        // The store has just answered, on a connection checked or just made, so Sepia can answer.
                        let Some(request) = health(request, || true, app) else { continue };
                        // A bug that breaks one answer ends that answer, with a 500, and not the thread. Its connection
                        // may be halfway through something, so the thread goes on with a new one.
                        if catch_unwind(AssertUnwindSafe(|| handle(&mut engine, app, request, &places))).is_err() {
                            eprintln!("sepia: an answer broke off, as said above. The one asking got an error, and Sepia goes on.");
                            break;
                        }
                    }
                }
            });
        }
    });
    // The streams are ended, so none holds the stop open: each browser reconnects to whatever starts next.
    hub.stop(std::time::Duration::from_secs(1));
}
