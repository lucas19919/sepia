//! Live updates: `GET /api/events` keeps a stream open to a signed-in browser, and tells it when something it may care
//! about changed. A notice holds a `kind` and, for one type's records, that type's name: never an id, a value or a
//! count. The browser reads its views again through `Engine::call`.
//!
//! - A notice about a type goes only to those who may read it, decided as it's sent. For anyone else it's dropped
//!   whole.
//! - A change to a record whose type can't be worked out sends nothing.
//! - The worker and the background loops send theirs with `NOTIFY sepia_events`, as their change commits.
//! - Every 25 seconds a stream gets a heartbeat, and its sign-in is checked again.
//! - A person may have `MOST_PER_PERSON` streams. One more replaces their oldest, because a closed tab is only noticed
//!   at its next heartbeat and mustn't keep a new one out.

use crate::Engine;
use crate::actors::Actor;
use crate::live::Live;
use serde_json::{Value, json};
use sepia_schema::events::{CHANNEL, payload};
use std::collections::BTreeSet;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How often a stream gets a heartbeat, so a proxy doesn't close it for being quiet, and how often the sign-ins
/// behind the streams are checked again.
pub const HEARTBEAT: Duration = Duration::from_secs(25);

/// The most streams one person may have open: one for each tab they're looking at.
pub const MOST_PER_PERSON: usize = 5;

/// The most streams the server keeps open in all.
const MOST_STREAMS: usize = 500;

/// How many notices may wait for a stream that's slow to take them. Past that they're dropped: the ones waiting will
/// have the screen read its views again anyway.
const WAITING: usize = 64;

/// What a stream is told: a notice, or that it's over.
enum Frame {
    Notice(String),
    End,
}

/// How a subscriber signed in, so the listener can check it again.
#[derive(Clone)]
pub enum Credential {
    Login(String),
    Token(String),
}

struct Stream {
    id: u64,
    actor: Actor,
    credential: Credential,
    sender: SyncSender<Frame>,
    /// Set once a newer stream of the same person's has taken this one's place. It isn't sent as a frame, which a
    /// stream with too many waiting would never get.
    replaced: Arc<AtomicBool>,
}

/// Why a stream couldn't be opened.
pub enum Refused {
    /// The server has as many open as it keeps.
    TooMany,
    Stopping,
}

/// The streams open on this server, and what's sent to them.
#[derive(Default)]
pub struct Hub {
    streams: Mutex<Vec<Stream>>,
    next: AtomicU64,
    stopping: AtomicBool,
}

impl Hub {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn streams(&self) -> std::sync::MutexGuard<'_, Vec<Stream>> {
        self.streams.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Opens a stream for someone signed in, unless they already have as many as they may, or the server is stopping.
    fn open(&self, actor: &Actor, credential: Credential) -> Result<(u64, Receiver<Frame>, Arc<AtomicBool>), Refused> {
        if self.stopping.load(Ordering::SeqCst) {
            return Err(Refused::Stopping);
        }
        let mut streams = self.streams();
        // Their oldest makes way, so a tab closed or reloaded a moment ago, which isn't noticed until its next
        // heartbeat, doesn't keep this one out.
        while streams.iter().filter(|s| s.actor.id == actor.id).count() >= MOST_PER_PERSON {
            let Some(at) = streams.iter().position(|s| s.actor.id == actor.id) else { break };
            // Its sender goes with it, so it ends once it has sent what's waiting.
            streams.remove(at).replaced.store(true, Ordering::SeqCst);
        }
        if streams.len() >= MOST_STREAMS {
            return Err(Refused::TooMany);
        }
        let (sender, receiver) = sync_channel(WAITING);
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let replaced = Arc::new(AtomicBool::new(false));
        streams.push(Stream { id, actor: actor.clone(), credential, sender, replaced: replaced.clone() });
        Ok((id, receiver, replaced))
    }

    fn forget(&self, id: u64) {
        self.streams().retain(|s| s.id != id);
    }

    /// Sends a notice to every subscriber who may read its type, decided now, at each one's clearance now. One about a
    /// record at `level` only goes to those cleared for that. A notice with no type goes to everyone.
    pub fn publish(&self, engine: &Engine<'_>, kind: &str, ty: Option<&str>, level: Option<i32>) {
        let notice = payload(kind, ty);
        let mut gone = Vec::new();
        for stream in self.streams().iter() {
            if ty.is_some_and(|ty| !engine.can_read_type(&stream.actor, ty)) || level.is_some_and(|level| level > stream.actor.clearance.level as i32) {
                continue;
            }
            match stream.sender.try_send(Frame::Notice(notice.clone())) {
                // A stream that's slow to take them has plenty to read again already.
                Ok(()) | Err(std::sync::mpsc::TrySendError::Full(_)) => {}
                Err(std::sync::mpsc::TrySendError::Disconnected(_)) => gone.push(stream.id),
            }
        }
        if !gone.is_empty() {
            self.streams().retain(|s| !gone.contains(&s.id));
        }
    }

    /// Sends a notice with no type to one person's streams alone, such as that their own import has gone on.
    fn publish_to(&self, person: &str, kind: &str) {
        let notice = payload(kind, None);
        for stream in self.streams().iter().filter(|s| s.actor.id == person) {
            // A stream that's slow, or gone, is caught up or forgotten by the next notice to everyone.
            let _ = stream.sender.try_send(Frame::Notice(notice.clone()));
        }
    }

    /// Checks each subscriber's sign-in again: one that has ended ends its stream, and a clearance that has changed
    /// counts for the next notice. The store failing changes nothing, and it's checked again next time.
    pub fn check_again(&self, engine: &mut Engine<'_>) {
        let held: Vec<(u64, Credential)> = self.streams().iter().map(|s| (s.id, s.credential.clone())).collect();
        for (id, credential) in held {
            let now = match &credential {
                Credential::Login(login) => crate::actors::still_signed_in(&mut engine.client, &engine.compiled.ontology, login),
                Credential::Token(token) => engine.authenticate(token),
            };
            match now {
                Ok(actor) => {
                    if let Some(stream) = self.streams().iter_mut().find(|s| s.id == id) {
                        stream.actor = actor;
                    }
                }
                Err(e) if e.downcast_ref::<postgres::Error>().is_some() => {}
                Err(_) => self.end(id),
            }
        }
    }

    /// Ends every stream one account has open, at once: their access has ended, or their clearance was lowered and the
    /// page reconnects at the new one.
    pub fn end_person(&self, person: &str) {
        let mut streams = self.streams();
        streams.retain(|s| {
            if s.actor.id == person {
                let _ = s.sender.try_send(Frame::End);
                false
            } else {
                true
            }
        });
    }

    fn end(&self, id: u64) {
        let mut streams = self.streams();
        if let Some(at) = streams.iter().position(|s| s.id == id) {
            let _ = streams.remove(at).sender.try_send(Frame::End);
        }
    }

    /// Ends every stream and opens no more, then waits up to `wait` for them to finish.
    pub fn stop(&self, wait: Duration) {
        self.stopping.store(true, Ordering::SeqCst);
        for stream in self.streams().iter() {
            // A full stream still ends: its sender is dropped below, which it sees as the end.
            let _ = stream.sender.try_send(Frame::End);
        }
        self.streams().clear();
        let started = Instant::now();
        while LIVE_STREAMS.load(Ordering::SeqCst) > 0 && started.elapsed() < wait {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// The streams still writing, across every hub, for a stop to wait on.
static LIVE_STREAMS: AtomicU64 = AtomicU64::new(0);

/// Which kinds of notice a change made by a tool is, once it has committed. A tool that's missing changes nothing
/// anyone else is looking at.
fn kinds_of(tool: &str) -> &'static [&'static str] {
    match tool {
        "run_action" | "undo" | "stop_run" | "go_ahead" | "decide" | "settle" | "proposal" | "undo_merge" | "decide_duplicate" | "decide_match" | "decide_facts" | "make_from_file" => &["records", "runs", "decisions"],
        "flag" | "close_flag" | "check_again" => &["records", "decisions"],
        "open_work" | "update_work" | "hand_over" | "close_work" | "ask_access" | "ask_person" | "answer_question" | "report_gap" | "set_gap_aside" => &["decisions"],
        "comment" => &["notes"],
        "attach" | "set_filing" | "retry_filing" | "set_reading" | "set_document_kind" | "decide_mention" | "set_other_name" | "send_for_signing" | "revoke_public_link" => &["records"],
        _ => &[],
    }
}

/// Whether a tool's change can be about no record at all, such as a piece of work or a question, so its notice may go
/// out with no type. Any other change whose record's type isn't found sends nothing.
fn may_be_untyped(tool: &str) -> bool {
    matches!(tool, "open_work" | "update_work" | "hand_over" | "close_work" | "ask_access" | "ask_person" | "answer_question" | "report_gap" | "set_gap_aside")
}

/// The type a change is about, and the record's id if it's one that was there, from what it was asked: the record it
/// names, the type it makes a record of, or the run, flag, duplicate or match it decides. Only a type in the model counts.
fn about(engine: &mut Engine<'_>, tool: &str, args: &Value) -> Option<(String, Option<String>)> {
    let known = |engine: &Engine<'_>, ty: &str| engine.compiled.ontology.object_types.contains_key(ty);
    let of = |engine: &mut Engine<'_>, sql: &str, id: &str| -> Option<(String, Option<String>)> {
        let id: i64 = id.parse().ok()?;
        engine.client.query_opt(sql, &[&id]).ok().flatten().map(|row| (row.get(0), row.get(1)))
    };
    const RUN: &str = "SELECT object_type, object_id FROM sepia.runs WHERE id = $1";
    if let Some((ty, id)) = args.get("object").and_then(Value::as_str).and_then(|o| o.split_once('/')) {
        let found = match ty {
            "Decision" => of(engine, RUN, id),
            _ => Some((ty.to_string(), Some(id.to_string()))),
        };
        return found.filter(|(ty, _)| known(engine, ty));
    }
    if let Some(ty) = args.get("type").and_then(Value::as_str) {
        return Some((ty.to_string(), None)).filter(|(ty, _)| known(engine, ty));
    }
    let id = args.get("id").or_else(|| args["ids"].get(0)).and_then(|id| id.as_i64().map(|n| n.to_string()).or_else(|| id.as_str().map(str::to_string)))?;
    let sql = match tool {
        "undo" | "stop_run" | "go_ahead" | "decide" | "settle" | "proposal" => RUN,
        "close_flag" => "SELECT object_type, object_id FROM sepia.flags WHERE id = $1",
        "decide_duplicate" => "SELECT object_type, a_id FROM sepia.duplicates WHERE id = $1",
        "decide_match" => "SELECT from_type, from_id FROM sepia.matches WHERE id = $1",
        "decide_facts" => "SELECT object_type, object_id FROM sepia.facts WHERE id = $1",
        "make_from_file" => "SELECT coalesce(object_type, ''), NULL::text FROM sepia.dropped_files WHERE id = $1",
        _ => return None,
    };
    of(engine, sql, &id).filter(|(ty, _)| known(engine, ty))
}

impl Engine<'_> {
    /// Sends the notices for a tool's change that has just committed (see `kinds_of`).
    pub(crate) fn announce(&mut self, tool: &str, args: &Value) {
        let kinds = kinds_of(tool);
        if kinds.is_empty() {
            return;
        }
        let (ty, id) = about(self, tool, args).unzip();
        if ty.is_none() && !may_be_untyped(tool) {
            return;
        }
        // A record raised above its type is only spoken of to those cleared for it. One that's merged, or a group's, has
        // no row of its own, and its notice goes to the type's readers.
        let level = match (&ty, id.flatten()) {
            (Some(ty), Some(id)) => {
                let found = self.client.query_opt(&format!("SELECT _level FROM {} WHERE _id = $1", sepia_schema::table(ty)), &[&id]);
                found.ok().flatten().map(|row| row.get::<_, i32>(0))
            }
            _ => None,
        };
        for kind in kinds {
            self.notice_at(kind, ty.as_deref(), level);
        }
    }

    /// Tells one person's own screens on this server that their work has gone on. With no hub, nobody's watching here.
    pub(crate) fn notice_to(&self, person: &str, kind: &str) {
        if let Some(hub) = &self.events {
            hub.publish_to(person, kind);
        }
    }

    /// Sends one notice: to this server's streams if it has a hub, or on the store's channel, for whichever server
    /// is listening. Call it once the change has committed, or inside the transaction making it, where Postgres holds
    /// it until the commit. A notice that can't be sent is only missed: the screens catch up when they're next read.
    pub(crate) fn notice(&mut self, kind: &str, ty: Option<&str>) {
        self.notice_at(kind, ty, None);
    }

    /// As `notice`, about one record at `level`.
    fn notice_at(&mut self, kind: &str, ty: Option<&str>, level: Option<i32>) {
        match self.events.clone() {
            Some(hub) => hub.publish(self, kind, ty, level),
            None => {
                if let Err(e) = sepia_schema::events::notify_at(&mut self.client, kind, ty, level) {
                    eprintln!("sepia: a live update couldn't be sent, so open screens catch up when they're next read: {e}");
                }
            }
        }
    }
}

/// Answers `GET /api/events` for someone signed in: it's put on the audit log, then the stream is handed to a thread
/// of its own, so it holds none of the threads answering requests.
pub fn open(engine: &mut Engine<'_>, hub: &Arc<Hub>, actor: &Actor, credential: Credential, request: tiny_http::Request, over_https: bool) -> Result<(), (tiny_http::Request, u16, Value)> {
    let opened = hub.open(actor, credential);
    let outcome = match &opened {
        Ok(_) => "ok",
        Err(Refused::TooMany) => "too_many",
        Err(Refused::Stopping) => "stopping",
    };
    let logged = engine.log_helper(actor, "events", &json!({}), outcome);
    let (id, receiver, replaced) = match opened {
        Ok(opened) => opened,
        Err(Refused::TooMany) => {
            let refusal = json!({ "error": "too_many_streams", "message": "Sepia has as many live updates open as it keeps.", "fix": "The page tries again on its own, and catches up when it's next read." });
            return Err((request, 429, refusal));
        }
        Err(Refused::Stopping) => {
            let refusal = json!({ "error": "stopping", "message": "Sepia is restarting.", "fix": "The page reconnects on its own in a moment." });
            return Err((request, 503, refusal));
        }
    };
    if !logged {
        hub.forget(id);
        let refusal = json!({ "error": "audit_failed", "message": "Live updates couldn't be put on the record, so they weren't opened.", "fix": "The page tries again on its own. If it keeps failing, tell whoever runs Sepia." });
        return Err((request, 503, refusal));
    }
    if request.http_version() < &tiny_http::HTTPVersion(1, 1) {
        hub.forget(id);
        return Err((request, 505, json!({ "error": "old_http", "message": "Live updates need HTTP/1.1.", "fix": "Use a current browser, or a proxy that speaks HTTP/1.1 to Sepia." })));
    }
    let hub = hub.clone();
    LIVE_STREAMS.fetch_add(1, Ordering::SeqCst);
    std::thread::spawn(move || {
        write_stream(request.into_writer(), &receiver, &replaced, over_https);
        hub.forget(id);
        LIVE_STREAMS.fetch_sub(1, Ordering::SeqCst);
    });
    Ok(())
}

/// One piece of the stream, as a chunk of a chunked answer.
fn chunk(writer: &mut dyn Write, text: &str) -> std::io::Result<()> {
    write!(writer, "{:x}\r\n{text}\r\n", text.len())?;
    writer.flush()
}

/// Writes a stream until it's ended, the browser goes, or it can't be written. Notices that arrive together are sent
/// once each, together.
fn write_stream(mut writer: Box<dyn Write + Send>, receiver: &Receiver<Frame>, replaced: &AtomicBool, over_https: bool) {
    let hsts = if over_https { "Strict-Transport-Security: max-age=31536000\r\n" } else { "" };
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Accel-Buffering: no\r\n{hsts}Connection: close\r\nTransfer-Encoding: chunked\r\n\r\n"
    );
    if writer.write_all(head.as_bytes()).is_err() || chunk(&mut *writer, "retry: 5000\n: open\n\n").is_err() {
        return;
    }
    loop {
        let text = match receiver.recv_timeout(HEARTBEAT) {
            Ok(Frame::Notice(first)) => {
                let mut notices = BTreeSet::from([first]);
                let mut ended = false;
                loop {
                    match receiver.try_recv() {
                        Ok(Frame::Notice(more)) => {
                            notices.insert(more);
                        }
                        Ok(Frame::End) | Err(TryRecvError::Disconnected) => {
                            ended = true;
                            break;
                        }
                        Err(TryRecvError::Empty) => break,
                    }
                }
                let text: String = notices.iter().map(|n| format!("data: {n}\n\n")).collect();
                if chunk(&mut *writer, &text).is_err() || ended {
                    break;
                }
                continue;
            }
            Err(RecvTimeoutError::Timeout) => ": heartbeat\n\n".to_string(),
            Ok(Frame::End) | Err(RecvTimeoutError::Disconnected) => break,
        };
        if chunk(&mut *writer, &text).is_err() {
            return;
        }
    }
    // A page that's told waits to be looked at again. One that isn't would connect again, and take another's place.
    if replaced.load(Ordering::SeqCst) {
        let _ = chunk(&mut *writer, "event: replaced\ndata: {}\n\n");
    }
    // The end of a chunked answer, so the browser knows the stream is over rather than broken.
    let _ = writer.write_all(b"0\r\n\r\n").and_then(|()| writer.flush());
}

/// Listens on the store's channel for the notices the worker and the background loops send, passes each on, and
/// checks the subscribers' sign-ins every `HEARTBEAT`, until `stop` is set. It's optional: if the store won't listen,
/// the engine's own notices still go out, the sign-ins are still checked, and it tries again soon.
pub fn listen(hub: &Hub, live: &Live, store: &str, stop: &AtomicBool) {
    let wait = |seconds: u64| {
        for _ in 0..seconds {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    };
    while !stop.load(Ordering::SeqCst) {
        let compiled = live.current();
        let mut engine = match Engine::connect(&compiled, store) {
            Ok(engine) => engine,
            Err(e) => {
                eprintln!("sepia: live updates from the worker couldn't listen on the store, so they try again in a minute: {e}");
                wait(60);
                continue;
            }
        };
        if let Err(e) = engine.client.batch_execute(&format!("LISTEN {CHANNEL}")) {
            eprintln!("sepia: live updates from the worker couldn't listen on the store, so they try again shortly: {e}");
            hub.check_again(&mut engine);
            wait(HEARTBEAT.as_secs());
            continue;
        }
        let mut checked = Instant::now();
        loop {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            let mut heard = Vec::new();
            let mut broken = false;
            {
                let mut notifications = engine.client.notifications();
                let mut waiting = notifications.timeout_iter(Duration::from_secs(1));
                loop {
                    match postgres::fallible_iterator::FallibleIterator::next(&mut waiting) {
                        Ok(Some(notification)) => {
                            heard.push(notification.payload().to_string());
                            if heard.len() >= 500 {
                                break;
                            }
                        }
                        Ok(None) => break,
                        Err(_) => {
                            broken = true;
                            break;
                        }
                    }
                }
            }
            for heard in &heard {
                if let Some(person) = sepia_schema::events::parse_revoked(heard) {
                    hub.end_person(&person);
                } else if let Some(notice) = sepia_schema::events::parse(heard) {
                    hub.publish(&engine, &notice.kind, notice.ty.as_deref(), notice.level);
                }
            }
            if broken || engine.client.is_closed() {
                break;
            }
            if checked.elapsed() >= HEARTBEAT {
                checked = Instant::now();
                hub.check_again(&mut engine);
                // A new model means listening again with it, so types are judged as it has them.
                live.catch_up(&mut engine.client);
                if !Arc::ptr_eq(&compiled, &live.current()) {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What was written, for the test to read once the stream has ended.
    #[derive(Clone, Default)]
    struct Written(Arc<Mutex<Vec<u8>>>);

    impl Write for Written {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(bytes)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// A page that isn't told connects again, and takes the place of another of the same person's.
    #[test]
    fn a_stream_whose_place_is_taken_is_told_so_however_many_notices_wait() {
        let lena = Actor { id: "lena".into(), kind: "person".into(), works_for: None, via: None, clearance: Default::default() };
        for waiting in [0, 1, WAITING, WAITING + 1] {
            let hub = Hub::new();
            let mut open: Vec<_> = (0..MOST_PER_PERSON).map(|_| hub.open(&lena, Credential::Login(String::new())).ok().unwrap()).collect();
            for _ in 0..waiting {
                hub.publish_to("lena", "imports");
            }
            let newest = hub.open(&lena, Credential::Login(String::new()));
            assert!(newest.is_ok());
            let (_, receiver, replaced) = open.remove(0);
            let written = Written::default();
            write_stream(Box::new(written.clone()), &receiver, &replaced, false);
            let text = String::from_utf8(written.0.lock().unwrap().clone()).unwrap();
            assert_eq!(text.matches("event: replaced").count(), 1, "with {waiting} waiting: {text}");
            assert_eq!(text.contains("imports"), waiting > 0, "with {waiting} waiting: {text}");
            assert!(text.ends_with("0\r\n\r\n"), "with {waiting} waiting: {text}");
        }
    }
}
