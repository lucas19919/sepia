//! Running Sepia for real: the checks `sepia-engine http` makes before it starts in production,
//! what `/api/health` says, and being told to stop.
//!
//! - **Production mode.** With `SEPIA_PROD=1`, the engine won't start on a setting that's only safe on a developer's
//!   machine: no `SEPIA_SECRETS_KEY`, or one that isn't random; `SEPIA_ALLOW_LOCAL_SERVICES=1`, which lets channels,
//!   connectors and sign-in reach addresses on the server's own network; or serving behind a proxy without
//!   `SEPIA_PUBLIC_URL`, the `https://` address people reach it at. Each refusal says how to fix it, and never quotes
//!   the key.
//! - **Readiness.** `GET /api/health` needs no account, and says only whether Sepia can answer: whether its store
//!   answers, and whether the worker it runs syncs and onboarding with is there. It never says which model, which
//!   store, how many records, or why the store didn't answer.
//! - **Stopping.** A `SIGTERM`, as `docker stop` sends, stops the server taking new requests, lets the ones it's
//!   answering finish, and then ends it. The outbox worker does the same with what it's sending.

use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};

/// The variable that turns production mode on, when it's `1`.
pub const PROD_ENV: &str = "SEPIA_PROD";

/// The address people reach Sepia at, when it's behind a proxy.
pub const PUBLIC_URL_ENV: &str = "SEPIA_PUBLIC_URL";

/// The address people reach Sepia at, if `SEPIA_PUBLIC_URL` is set to one, without a `/` at its end.
pub fn public_url() -> Option<String> {
    std::env::var(PUBLIC_URL_ENV).ok().map(|u| u.trim().trim_end_matches('/').to_string()).filter(|u| u.starts_with("http"))
}

/// Set once the process has been told to stop.
pub static STOPPING: AtomicBool = AtomicBool::new(false);

/// Whether production mode is on, by an environment looked up with `env`.
pub fn production(env: &dyn Fn(&str) -> Option<String>) -> bool {
    env(PROD_ENV).is_some_and(|v| v.trim() == "1")
}

/// Why a secrets key isn't one to run a firm's data on, if it isn't: not 64 hex digits, or plainly not random, such as
/// one digit over and over, or a short run of digits repeated. A random key has close to 16 different digits in it.
fn weak_key(text: &str) -> Option<&'static str> {
    let text = text.trim().to_ascii_lowercase();
    if sepia_gateway::sealed::Key::from_text(&text).is_err() {
        return Some("isn't 64 hex digits");
    }
    let distinct: BTreeSet<char> = text.chars().collect();
    let repeats = (1..=32).any(|period| text[period..] == text[..text.len() - period]);
    if distinct.len() < 10 || repeats {
        return Some("isn't random: it repeats itself, or uses too few different digits");
    }
    None
}

/// What stops the engine starting in production mode, by an environment looked up with `env`: each a sentence that
/// says what's wrong and how to fix it. Empty when nothing does, or when production mode is off. `behind_proxy` is
/// whether it was started with `--forwarded-for`, which only a proxy in front of it makes safe.
pub fn refusals(env: &dyn Fn(&str) -> Option<String>, behind_proxy: bool) -> Vec<String> {
    if !production(env) {
        return Vec::new();
    }
    let set = |name: &str| env(name).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let mut refused = Vec::new();
    match set(sepia_gateway::sealed::KEY_ENV) {
        None => refused.push(format!(
            "SEPIA_PROD=1 needs SEPIA_SECRETS_KEY, which seals the logins and keys Sepia keeps. {}",
            sepia_gateway::sealed::HOW_TO_SET
        )),
        Some(key) => {
            if let Some(why) = weak_key(&key) {
                refused.push(format!(
                    "SEPIA_SECRETS_KEY {why}, so it can't keep a firm's logins safe. {} Logins sealed with the old key have to be given again.",
                    sepia_gateway::sealed::HOW_TO_SET
                ));
            }
        }
    }
    if env(sepia_gateway::hosts::ALLOW_LOCAL).is_some_and(|v| v.trim() == "1") {
        refused.push(
            "SEPIA_ALLOW_LOCAL_SERVICES=1 lets Sepia's channels, connectors and sign-in reach addresses on its own network, which is only for tests with local fakes. Remove it where Sepia runs for real."
                .to_string(),
        );
    }
    if behind_proxy {
        match set(PUBLIC_URL_ENV) {
            Some(url) if url.to_ascii_lowercase().starts_with("https://") && url.len() > "https://".len() => {}
            Some(_) => refused.push(
                "SEPIA_PUBLIC_URL has to be the https:// address people reach Sepia at, such as https://sepia.example.com, because the proxy in front adds TLS. Set it to that."
                    .to_string(),
            ),
            None => refused.push(
                "Sepia is behind a proxy (--forwarded-for), so set SEPIA_PUBLIC_URL to the https:// address people reach it at, such as https://sepia.example.com."
                    .to_string(),
            ),
        }
    }
    refused
}

/// The same for the environment this process runs in, as one message, for `sepia-engine http` to stop on.
pub fn check(behind_proxy: bool) -> Result<(), String> {
    let refused = refusals(&|name| std::env::var(name).ok(), behind_proxy);
    if refused.is_empty() {
        return Ok(());
    }
    let list: Vec<String> = refused.iter().map(|why| format!("- {why}")).collect();
    Err(format!("sepia: production mode (SEPIA_PROD=1) won't start like this:\n{}", list.join("\n")))
}

/// What `/api/health` answers, and its status: 200 when Sepia can answer, 503 when it can't. Only these three things,
/// so it can be asked by anyone, such as a load balancer or `docker compose`.
pub fn readiness(store: bool, worker: bool) -> (u16, Value) {
    let ready = store && worker;
    (if ready { 200 } else { 503 }, json!({ "ready": ready, "store": store, "worker": worker }))
}

/// Has a `SIGTERM` set `STOPPING`, so the process can finish what it's doing and end. Elsewhere than Unix, it does
/// nothing, and the process ends the way it always has.
pub fn stop_on_sigterm() {
    #[cfg(unix)]
    {
        extern "C" fn told_to_stop(_: libc::c_int) {
            STOPPING.store(true, Ordering::SeqCst);
        }
        // Only an atomic store happens in the handler, which is safe to do there.
        unsafe {
            libc::signal(libc::SIGTERM, told_to_stop as extern "C" fn(libc::c_int) as libc::sighandler_t);
        }
    }
}

/// Whether the process has been told to stop.
pub fn stopping() -> bool {
    STOPPING.load(Ordering::SeqCst)
}
