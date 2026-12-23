//! Connections Sepia opens to a chat, so the chat needs no public address for Sepia: Slack's
//! Socket Mode, with the app-level token, and Discord's gateway, with the bot token. What comes over them goes to the
//! same handlers as a request to Sepia's address (`slack::from_socket`, `discord::from_gateway`), with the same guard,
//! ceilings and audit. Only the proof that it's the chat's own differs: here it's the connection Sepia opened, over TLS,
//! to the chat's own hosts, with a token only the chat and Sepia hold, instead of a signature.
//!
//! Each runs on a thread of its own, from `serve`, and does nothing until its chat is set up with what it needs. It
//! reads its settings again every round, so turning a chat off, or pasting a new token, closes the connection and opens
//! a new one if it's still wanted. A connection that fails waits and tries again, longer each time, up to a minute.
//! Nothing a token holds, or a chat says, is printed: only what went wrong, in Sepia's words.

use crate::engine::Engine;
use crate::live::Live;
use crate::{discord, slack};
use sepia_gateway::hosts;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket};

/// How long one read waits before the loop looks at its settings and heartbeat again.
const TICK: Duration = Duration::from_secs(2);
/// How often the settings are read again while connected.
const LOOK_AGAIN: Duration = Duration::from_secs(20);
/// How many questions asked from a chat at once, from one connection.
const MOST_ASKING: usize = 2;
const LONGEST_WAIT: Duration = Duration::from_secs(60);

/// The stream under a connection: plain, to a local fake where that's allowed, or TLS.
pub enum Conn {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Read for Conn {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Conn::Plain(s) => s.read(buf),
            Conn::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Conn {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Conn::Plain(s) => s.write(buf),
            Conn::Tls(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Conn::Plain(s) => s.flush(),
            Conn::Tls(s) => s.flush(),
        }
    }
}

impl Conn {
    fn tcp(&self) -> &TcpStream {
        match self {
            Conn::Plain(s) => s,
            Conn::Tls(s) => s.get_ref(),
        }
    }
}

/// Whether a socket address is one a chat may send Sepia to: `wss` on one of its own hosts, by suffix, or `ws` to this
/// machine where local services are allowed, as the tests' fakes are.
pub fn may_open(url: &str, suffix: &str) -> bool {
    let as_http = if let Some(rest) = url.strip_prefix("wss://") {
        format!("https://{rest}")
    } else if let Some(rest) = url.strip_prefix("ws://") {
        format!("http://{rest}")
    } else {
        return false;
    };
    let Some(address) = hosts::parse(&as_http) else { return false };
    if hosts::is_local(&address.host) {
        return hosts::local_allowed();
    }
    address.https && address.port.is_none_or(|p| p == 443) && address.host.ends_with(suffix)
}

/// Opens a websocket to `url`, which `may_open` already allowed.
pub fn open(url: &str) -> Result<WebSocket<Conn>, String> {
    let tls = url.starts_with("wss://");
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or_default();
    let authority = rest.split(['/', '?']).next().unwrap_or_default();
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !h.ends_with(']') || h.starts_with('[') => (h.trim_matches(['[', ']']).to_string(), p.parse().map_err(|_| "The socket's address has a port Sepia can't read.".to_string())?),
        _ => (authority.to_string(), if tls { 443 } else { 80 }),
    };
    let address = (host.as_str(), port).to_socket_addrs().ok().and_then(|mut a| a.next()).ok_or_else(|| format!("{host} couldn't be found from Sepia's server."))?;
    let tcp = TcpStream::connect_timeout(&address, Duration::from_secs(15)).map_err(|_| format!("{host} can't be reached from Sepia's server."))?;
    // The handshake waits longer; once connected, reads wait a tick so the loop can heartbeat and look at its settings.
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(20)));
    let _ = tcp.set_nodelay(true);
    let conn = if tls {
        let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|_| "TLS couldn't be set up on Sepia's server.".to_string())?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let name = rustls::pki_types::ServerName::try_from(host.clone()).map_err(|_| format!("{host} isn't a name TLS can check."))?;
        let client = rustls::ClientConnection::new(Arc::new(config), name).map_err(|_| "TLS couldn't be set up on Sepia's server.".to_string())?;
        Conn::Tls(Box::new(rustls::StreamOwned::new(client, tcp)))
    } else {
        Conn::Plain(tcp)
    };
    let (socket, _) = tungstenite::client(url, conn).map_err(|_| format!("{host} wouldn't open a connection with Sepia."))?;
    let _ = socket.get_ref().tcp().set_read_timeout(Some(TICK));
    Ok(socket)
}

/// One message, or `None` when nothing came this tick. `Err` once the connection is closed or broken.
fn read(socket: &mut WebSocket<Conn>) -> Result<Option<Value>, ()> {
    match socket.read() {
        Ok(Message::Text(text)) => Ok(serde_json::from_str(&text).ok()),
        Ok(Message::Close(_)) => Err(()),
        Ok(_) => Ok(None),
        Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Ok(None),
        Err(_) => Err(()),
    }
}

fn send(socket: &mut WebSocket<Conn>, body: &Value) -> bool {
    socket.send(Message::Text(body.to_string())).is_ok()
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(15))).http_status_as_error(false).max_redirects(0).build().into()
}

/// Sleeps a while, a tick at a time, unless `stop` is set.
fn pause(how_long: Duration, stop: &AtomicBool) {
    let started = Instant::now();
    while started.elapsed() < how_long && !stop.load(Ordering::SeqCst) {
        std::thread::sleep(TICK.min(how_long));
    }
}

/// Waits before trying again, longer each time.
struct Backoff(Duration);

impl Backoff {
    fn new() -> Self {
        Backoff(Duration::from_secs(5))
    }
    fn wait(&mut self, stop: &AtomicBool) {
        pause(self.0, stop);
        self.0 = (self.0 * 2).min(LONGEST_WAIT);
    }
}

// Slack

/// What Socket Mode depends on in Slack's settings, so a change to any of them opens a new connection.
fn slack_wanted(cfg: &slack::Config) -> Option<(String, String)> {
    let token = cfg.app_token()?;
    Some((cfg.api_url.clone(), token))
}

/// Asks Slack for a Socket Mode address, with the app token, at Slack's own API.
pub fn slack_address(api_url: &str, app_token: &str) -> Result<String, String> {
    let mut response = agent()
        .post(&format!("{api_url}/apps.connections.open"))
        .header("Authorization", &format!("Bearer {app_token}"))
        .header("Content-Type", "application/x-www-form-urlencoded")
        .send("")
        .map_err(|_| "Slack can't be reached from Sepia's server.".to_string())?;
    let answer: Value = serde_json::from_str(&response.body_mut().read_to_string().unwrap_or_default()).unwrap_or(Value::Null);
    if answer["ok"] != true {
        return Err(format!("Slack wouldn't open Socket Mode: {}.", plain_code(answer["error"].as_str().unwrap_or("no reason"))));
    }
    let url = answer["url"].as_str().unwrap_or_default().to_string();
    if !may_open(&url, ".slack.com") {
        return Err("Slack named a Socket Mode address that isn't its own, so Sepia didn't connect.".to_string());
    }
    Ok(url)
}

/// A word a chat said, such as `invalid_auth`, kept only if it's a plain code.
pub fn plain_code(said: &str) -> String {
    let code: String = said.chars().take(60).filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    if code.is_empty() { "no reason".to_string() } else { code }
}

/// Slack's Socket Mode, for as long as the server runs.
pub fn run_slack(live: &Live, store: &str) {
    run_slack_until(live, store, &AtomicBool::new(false));
}

/// The same, until `stop` is set, as a test does.
pub fn run_slack_until(live: &Live, store: &str, stop: &AtomicBool) {
    let mut backoff = Backoff::new();
    while !stop.load(Ordering::SeqCst) {
        match slack_round(live, store, stop) {
            Round::NotWanted => {
                backoff = Backoff::new();
                pause(LOOK_AGAIN, stop);
            }
            Round::Closed => backoff = Backoff::new(),
            Round::Failed(why) => {
                eprintln!("sepia: Slack's Socket Mode isn't connected, and tries again shortly: {why}");
                backoff.wait(stop);
            }
        }
    }
}

enum Round {
    NotWanted,
    /// It was connected, and closed because something changed or the chat asked; it opens again at once.
    Closed,
    Failed(String),
}

fn slack_round(live: &Live, store: &str, stop: &AtomicBool) -> Round {
    let compiled = live.current();
    let mut engine = match Engine::connect(&compiled, store) {
        Ok(engine) => engine,
        Err(e) => return Round::Failed(format!("the store can't be opened: {e}")),
    };
    let Some(cfg) = slack::config(&mut engine) else { return Round::NotWanted };
    let Some(wanted) = slack_wanted(&cfg) else { return Round::NotWanted };
    let url = match slack_address(&cfg.api_url, &wanted.1) {
        Ok(url) => url,
        Err(why) => return Round::Failed(why),
    };
    let mut socket = match open(&url) {
        Ok(socket) => socket,
        Err(why) => return Round::Failed(why),
    };
    let asking = AtomicUsize::new(0);
    let mut cfg = cfg;
    let mut looked = Instant::now();
    loop {
        if stop.load(Ordering::SeqCst) {
            let _ = socket.close(None);
            return Round::Closed;
        }
        match read(&mut socket) {
            Err(()) => return Round::Closed,
            Ok(None) => {}
            Ok(Some(envelope)) => match envelope["type"].as_str().unwrap_or_default() {
                "hello" => {}
                // Slack asks for a new connection now and then; this one ends and the next opens.
                "disconnect" => return Round::Closed,
                _ => {
                    let id = envelope["envelope_id"].as_str().unwrap_or_default().to_string();
                    let mut acked = false;
                    let socket_ref = &mut socket;
                    let mut ack = |payload: &Value| {
                        if !acked {
                            acked = true;
                            let mut body = json!({ "envelope_id": id });
                            if payload.as_object().is_some_and(|o| !o.is_empty()) {
                                body["payload"] = payload.clone();
                            }
                            send(socket_ref, &body);
                        }
                    };
                    slack::from_socket(&mut engine, &cfg, &envelope, &mut ack, &asking, MOST_ASKING);
                    if !acked {
                        let id = envelope["envelope_id"].as_str().unwrap_or_default();
                        send(&mut socket, &json!({ "envelope_id": id }));
                    }
                }
            },
        }
        if looked.elapsed() >= LOOK_AGAIN {
            looked = Instant::now();
            if !Arc::ptr_eq(&compiled, &live.current()) {
                let _ = socket.close(None);
                return Round::Closed;
            }
            match slack::config(&mut engine) {
                Some(now) if slack_wanted(&now) == Some(wanted.clone()) => cfg = now,
                _ => {
                    let _ = socket.close(None);
                    return Round::Closed;
                }
            }
        }
    }
}

// Discord

const IDENTIFY: i64 = 2;
const HEARTBEAT: i64 = 1;
const DISPATCH: i64 = 0;
const RECONNECT: i64 = 7;
const INVALID_SESSION: i64 = 9;
const HELLO: i64 = 10;

fn discord_wanted(cfg: &discord::Config) -> Option<(String, String)> {
    Some((cfg.api_url.clone(), cfg.bot_token()?))
}

/// Asks Discord where its gateway is, with the bot token, at Discord's own API.
pub fn discord_address(api_url: &str, token: &str) -> Result<String, String> {
    let mut response = agent()
        .get(&format!("{api_url}/gateway/bot"))
        .header("Authorization", &format!("Bot {token}"))
        .call()
        .map_err(|_| "Discord can't be reached from Sepia's server.".to_string())?;
    let status = response.status().as_u16();
    let answer: Value = serde_json::from_str(&response.body_mut().read_to_string().unwrap_or_default()).unwrap_or(Value::Null);
    if !(200..300).contains(&status) {
        return Err(format!("Discord wouldn't name its gateway (it answered {status}). Check the bot token."));
    }
    let base = answer["url"].as_str().unwrap_or_default().trim_end_matches('/').to_string();
    if !may_open(&base, ".discord.gg") {
        return Err("Discord named a gateway that isn't its own, so Sepia didn't connect.".to_string());
    }
    Ok(format!("{base}/?v=10&encoding=json"))
}

/// Discord's gateway, for as long as the server runs.
pub fn run_discord(live: &Live, store: &str) {
    run_discord_until(live, store, &AtomicBool::new(false));
}

/// The same, until `stop` is set, as a test does.
pub fn run_discord_until(live: &Live, store: &str, stop: &AtomicBool) {
    let mut backoff = Backoff::new();
    while !stop.load(Ordering::SeqCst) {
        match discord_round(live, store, stop) {
            Round::NotWanted => {
                backoff = Backoff::new();
                pause(LOOK_AGAIN, stop);
            }
            Round::Closed => backoff = Backoff::new(),
            Round::Failed(why) => {
                eprintln!("sepia: Discord's gateway isn't connected, and tries again shortly: {why}");
                backoff.wait(stop);
            }
        }
    }
}

/// Answers an interaction at Discord's callback for it, at Discord's own API. Its token is the interaction's, not the
/// bot's.
fn callback(api_url: &str, interaction: &Value, body: &Value) {
    let (id, token) = (interaction["id"].as_str().unwrap_or_default(), interaction["token"].as_str().unwrap_or_default());
    let plain = |t: &str| !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.');
    if !plain(id) || !plain(token) || !hosts::allowed(api_url, discord::HOSTS) {
        return;
    }
    let _ = agent().post(&format!("{api_url}/interactions/{id}/{token}/callback")).header("Content-Type", "application/json").send(&body.to_string());
}

fn discord_round(live: &Live, store: &str, stop: &AtomicBool) -> Round {
    let compiled = live.current();
    let mut engine = match Engine::connect(&compiled, store) {
        Ok(engine) => engine,
        Err(e) => return Round::Failed(format!("the store can't be opened: {e}")),
    };
    let Some(cfg) = discord::config(&mut engine) else { return Round::NotWanted };
    let Some(wanted) = discord_wanted(&cfg) else { return Round::NotWanted };
    let url = match discord_address(&cfg.api_url, &wanted.1) {
        Ok(url) => url,
        Err(why) => return Round::Failed(why),
    };
    let mut socket = match open(&url) {
        Ok(socket) => socket,
        Err(why) => return Round::Failed(why),
    };
    let asking = AtomicUsize::new(0);
    let mut cfg = cfg;
    let mut looked = Instant::now();
    let mut beat: Option<(Duration, Instant)> = None;
    let mut sequence = Value::Null;
    loop {
        if stop.load(Ordering::SeqCst) {
            let _ = socket.close(None);
            return Round::Closed;
        }
        match read(&mut socket) {
            Err(()) => return Round::Closed,
            Ok(None) => {}
            Ok(Some(event)) => {
                if !event["s"].is_null() {
                    sequence = event["s"].clone();
                }
                match event["op"].as_i64().unwrap_or(-1) {
                    HELLO => {
                        let every = Duration::from_millis(event["d"]["heartbeat_interval"].as_u64().unwrap_or(41_250).max(1000));
                        beat = Some((every, Instant::now()));
                        // Interactions come to every bot whatever its intents, and replies are read each round.
                        let identify = json!({ "op": IDENTIFY, "d": { "token": wanted.1, "intents": 0, "properties": { "os": std::env::consts::OS, "browser": "sepia", "device": "sepia" } } });
                        if !send(&mut socket, &identify) {
                            return Round::Failed("the gateway closed before Sepia could sign in".to_string());
                        }
                    }
                    HEARTBEAT => {
                        send(&mut socket, &json!({ "op": HEARTBEAT, "d": sequence }));
                    }
                    RECONNECT | INVALID_SESSION => {
                        let _ = socket.close(None);
                        return Round::Closed;
                    }
                    DISPATCH if event["t"] == "INTERACTION_CREATE" => {
                        let interaction = &event["d"];
                        let api = cfg.api_url.clone();
                        let mut answer = |body: &Value| callback(&api, interaction, body);
                        discord::from_gateway(&mut engine, &cfg, interaction, &mut answer, &asking, MOST_ASKING);
                    }
                    _ => {}
                }
            }
        }
        if let Some((every, last)) = beat
            && last.elapsed() >= every
        {
            beat = Some((every, Instant::now()));
            if !send(&mut socket, &json!({ "op": HEARTBEAT, "d": sequence })) {
                return Round::Closed;
            }
        }
        if looked.elapsed() >= LOOK_AGAIN {
            looked = Instant::now();
            if !Arc::ptr_eq(&compiled, &live.current()) {
                let _ = socket.close(None);
                return Round::Closed;
            }
            match discord::config(&mut engine) {
                Some(now) if discord_wanted(&now) == Some(wanted.clone()) => cfg = now,
                _ => {
                    let _ = socket.close(None);
                    return Round::Closed;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_socket_only_opens_to_the_chats_own_hosts() {
        assert!(may_open("wss://wss-primary.slack.com/link/?ticket=x", ".slack.com"));
        assert!(may_open("wss://gateway.discord.gg/?v=10", ".discord.gg"));
        for wrong in ["wss://slack.com.evil.example/", "ws://wss-primary.slack.com/", "wss://evil.example/slack.com", "https://wss-primary.slack.com/", "wss://wss-primary.slack.com:8443/", "wss://user@wss-primary.slack.com/"] {
            assert!(!may_open(wrong, ".slack.com"), "{wrong}");
        }
        assert!(!may_open("wss://gateway.discord.gg.evil.example/", ".discord.gg"));
    }
}
