//! Runs the Python connectors, which write each source table to Parquet.
//!
//! Every connector speaks the same verbs (P40; `sepia_engine::connectors::VERBS`): `discover`,
//! `read_changes`, `stream`, `watch`, `write`, `probe` and, optionally, `provision`. A table is read by what changed
//! (`read_changes` with `--entity`, or `read` for the whole of it), a mailbox's messages past a place are its
//! `read_changes`, a file someone opens is `stream`ed, and `probe` says which step failed, with a plain fix. `watch` runs
//! only for the mail server Sepia runs (`watch_accounts`), and nothing here runs `provision`.
//!
//! Each source's operations are answered by one Python process of its own (`sepia_connectors serve`), kept between
//! calls, so Python and its libraries start once a source rather than once a call. See `Served`. One that goes too long
//! without a word is ended (`longest_silence`), so a system that hangs never holds up the others.

use crate::{Problem, Stamp};
use indexmap::{IndexMap, IndexSet};
use sepia_ontology::model::{Binding, Bindings};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, BufReader, Read as _, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

pub struct Connectors {
    pub python: Vec<String>,
    pub path: PathBuf,
    /// The model's `connectors` folder. A connector that reads what it can do from a system's profile is given
    /// `<system>.yaml` from here.
    pub profiles: Option<PathBuf>,
    /// The process serving each source, by its name, while it's waiting for its next call.
    served: Mutex<HashMap<String, Served>>,
    /// Where each mailbox's reads have stopped, by its system's name.
    stops: Mutex<HashMap<String, Stops>>,
    /// How long an operation may go without a word: `longest_silence`, and less in a test.
    longest: fn(&str) -> Duration,
}

/// How long an operation may go without a word before its process is ended. A connector says when it has got somewhere,
/// such as another page of a table or the next message of a mailbox, so this is for one such part, not for all of it.
///
/// The outbox reads replies and sends between everything else it does, so those get less. A table's part gets longer
/// than the 15 minutes the databases' own drivers give a query, whose error says more.
fn longest_silence(operation: &str) -> Duration {
    Duration::from_secs(60 * match operation {
        "read_changes" => 3,
        "write" | "probe" => 5,
        // It waits up to five minutes itself.
        "watch" => 10,
        _ => 20,
    })
}

/// How long the same message may go on failing a mailbox's read before it's passed over. A server's trouble mostly ends
/// sooner, and its messages are all read then.
const PASS_OVER_AFTER: Duration = Duration::from_secs(15 * 60);

/// Where a mailbox's reads have stopped, so one message that can't be read never holds up those after it.
#[derive(Default)]
struct Stops {
    /// The message the last read stopped on, and when a read first did.
    at: Option<(String, Instant)>,
    /// The messages to pass over, until a read works. The connector gives each as one a person has to open.
    over: Vec<String>,
}

/// What became of one write. `Unsure` means it may have happened, which only a person can settle.
pub enum Written {
    Done(Value),
    Rejected(String),
    Unsure(String),
}

/// One source table that a binding needs, spelled as the source reports it.
#[derive(Debug, Clone)]
pub struct Table {
    pub source: String,
    pub schema: String,
    pub name: String,
    pub file: PathBuf,
    pub rows: u64,
    /// Whether only rows that changed since the last sync were read.
    pub changes_only: bool,
    /// Where the next read of this table starts, for a table read by what changed: the connector's cursor.
    pub high_water: Option<String>,
    /// Whether the connector was given a cursor its system no longer knew, and read the table whole instead.
    pub expired: bool,
}

/// How one table is read when its binding is incremental: the column that grows on every change, and the cursor its
/// connector gave after the last read, or none for a whole read.
#[derive(Debug, Clone)]
pub struct Read {
    pub column: String,
    pub since: Option<String>,
}

/// A table's key for reading by what changed: its source, and `schema.table`, as the binding names them.
pub fn read_key(source: &str, entity: &str) -> (String, String) {
    (source.to_lowercase(), entity.to_lowercase())
}

impl Connectors {
    pub fn new(python: Vec<String>, path: PathBuf, profiles: Option<PathBuf>) -> Connectors {
        Connectors { python, path, profiles, served: Mutex::new(HashMap::new()), stops: Mutex::new(HashMap::new()), longest: longest_silence }
    }

    /// The profile of a system or source, as `--profile` for the connector, if the model has one.
    fn profile_args(&self, system: &str) -> Vec<String> {
        match self.profiles.as_ref().map(|dir| dir.join(format!("{system}.yaml"))) {
            Some(file) if file.is_file() => vec!["--profile".to_string(), file.to_string_lossy().to_string()],
            _ => Vec::new(),
        }
    }

    /// Sends one write. The request goes on stdin, because it holds a firm's data and a process's arguments
    /// can be read by anyone on the machine. If it can't start, nothing has gone anywhere.
    pub fn write(&self, system: &str, connector: &str, operation: &str, params: &Value, key: &str) -> Written {
        if self.python.is_empty() {
            return Written::Rejected("No Python command is set, so this wasn't sent.".to_string());
        }
        if let Some(why) = crate::lake::refused(system, connector).or_else(|| crate::webhook::refused(system, connector)) {
            return Written::Rejected(format!("This wasn't sent: {why}."));
        }
        let request = json!({ "operation": operation, "params": params, "key": key }).to_string();
        let stdout = match self.ask(system, connector, &self.operation(system, connector, &["write"]), &request) {
            Ok((stdout, _)) => stdout,
            Err(Failed::NotStarted(e)) => return Written::Rejected(format!("The connector couldn't start, so this wasn't sent: {e}")),
            Err(Failed::NotAsked) => return Written::Unsure("The connector stopped while it was being asked.".to_string()),
            Err(Failed::NoAnswer) => return Written::Unsure("The connector stopped without saying what happened.".to_string()),
            Err(Failed::TooLong(limit)) => {
                return Written::Unsure(format!("The connector said nothing for {}, so Sepia ended it. It may have been done: look in the system itself.", minutes(limit)));
            }
        };
        let mut reply: Value = serde_json::from_str(stdout.lines().last().unwrap_or_default()).unwrap_or(Value::Null);
        keep_rotated(system, &mut reply);
        let message = || reply["message"].as_str().unwrap_or("The connector gave no reason.").to_string();
        match reply["outcome"].as_str() {
            Some("done") => Written::Done(reply["result"].clone()),
            Some("rejected") => Written::Rejected(message()),
            Some("unsure") => Written::Unsure(message()),
            _ => Written::Unsure("The connector stopped without saying what happened.".to_string()),
        }
    }

    /// Streams one file of a lake, for the engine once its guard has let someone open it: its text, as the document
    /// engine reads it, and with `raw`, its bytes in that file. The path goes on stdin, because it's the firm's data and
    /// a process's arguments can be read by anyone on the machine.
    pub fn stream(&self, source: &str, connector: &str, path: &str, raw: Option<&Path>) -> Result<Value, String> {
        if let Some(why) = crate::lake::refused(source, connector) {
            return Err(format!("LakeError: {why}"));
        }
        let mut args = vec!["stream".to_string()];
        if let Some(raw) = raw {
            args.extend(["--out".to_string(), raw.to_string_lossy().to_string()]);
        }
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let (stdout, _) = self.ask(source, connector, &self.operation(source, connector, &refs), &json!({ "path": path }).to_string()).map_err(|failed| match failed {
            Failed::NotStarted(e) => format!("couldn't start the connector: {e}"),
            Failed::NotAsked => "the connector stopped before it was asked".to_string(),
            Failed::NoAnswer => "the connector stopped without an answer".to_string(),
            Failed::TooLong(_) => failed.said(),
        })?;
        answer(source, &stdout)
    }

    /// Runs a step of the connectors that only touches files on this machine, and gives its answer, or nothing if it
    /// couldn't run.
    fn here(&self, args: &[&std::ffi::OsStr]) -> Option<Value> {
        let (program, prefix) = self.python.split_first()?;
        let mut command = Command::new(program);
        without_secrets(&mut command, None);
        command.args(prefix).args(["-m", "sepia_connectors"]).args(args).env("PYTHONPATH", &self.path);
        let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
        let mut stdout = child.stdout.take()?;
        let (tell, heard) = channel();
        std::thread::spawn(move || {
            let mut said = Vec::new();
            let _ = stdout.read_to_end(&mut said);
            let _ = tell.send(said);
        });
        let said = heard.recv_timeout((self.longest)("extract")).ok();
        if said.is_none() {
            let _ = child.kill();
        }
        let _ = child.wait();
        String::from_utf8_lossy(&said?).lines().last().and_then(|l| serde_json::from_str(l).ok())
    }

    /// What a file on this machine says, as the document engine reads it, with what was read on its scanned pages where
    /// `read` is a file that says so. `None` means the reader couldn't start.
    pub fn extract(&self, file: &Path, read: Option<&Path>) -> Option<Value> {
        let mut args = vec!["extract".as_ref(), "--path".as_ref(), file.as_os_str()];
        if let Some(read) = read {
            args.extend(["--read-pages".as_ref(), read.as_os_str()]);
        }
        self.here(&args)
    }

    /// Draws these pages of a file into a folder, and says which each is.
    pub fn draw(&self, file: &Path, into: &Path, pages: &[i64]) -> Option<Value> {
        let pages = pages.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        self.here(&["pages".as_ref(), "--path".as_ref(), file.as_os_str(), "--out-dir".as_ref(), into.as_os_str(), "--pages".as_ref(), pages.as_ref()])
    }

    /// Reads a mailbox's messages that changed: those past `since` (`validity:uid`, or the system's own place), or from
    /// the day `after` when there's no place to start from. It only reads: nothing in the mailbox changes.
    /// From each of `accounts` when a system reads several of a server's mailboxes, as the mail server Sepia runs does,
    /// each message saying which.
    ///
    /// A message whose reading hangs, or ends the connector, is passed over by the next read, and so is one that has
    /// failed every read for `PASS_OVER_AFTER`. This is kept only while this runs, so a restart tries each again.
    pub fn read_mail(&self, system: &str, connector: &str, since: Option<&str>, after: Option<&str>, accounts: Option<&str>) -> Result<Value, String> {
        let mut args = vec!["read_changes"];
        if let Some(accounts) = accounts {
            args.extend(["--accounts", accounts]);
        }
        if let Some(since) = since {
            args.extend(["--cursor", since]);
        }
        if let Some(after) = after {
            args.extend(["--after", after]);
        }
        let over = self.stops.lock().unwrap_or_else(|p| p.into_inner()).get(system).map(|s| s.over.clone()).unwrap_or_default();
        let over = json!(over).to_string();
        if over != "[]" {
            args.extend(["--pass-over", &over]);
        }
        let mut on = None;
        let asked = self.ask_saying(system, connector, &self.operation(system, connector, &args), "", &mut on);
        let ended = matches!(asked, Err(Failed::NoAnswer | Failed::TooLong(_)));
        let read = asked.map_err(|failed| failed.said()).and_then(|(stdout, _)| answer(system, &stdout));
        let passing = self.stopped(system, on, read.is_ok(), ended);
        read.map_err(|said| if passing { format!("{said}. It was reading one message, which the next read passes over and leaves for a person") } else { said })
    }

    /// Notes where a mailbox's read stopped, and says whether that message is passed over from now on. A read that
    /// failed between messages, such as at the login, is no message's doing. One that worked may still have stopped on
    /// a message, in a part of the mailbox that's read apart, such as what was sent.
    fn stopped(&self, system: &str, on: Option<String>, worked: bool, ended: bool) -> bool {
        let mut stops = self.stops.lock().unwrap_or_else(|p| p.into_inner());
        if worked && on.is_none() {
            stops.remove(system);
            return false;
        }
        let stop = stops.entry(system.to_string()).or_default();
        let Some(on) = on else {
            stop.at = None;
            return false;
        };
        let since = stop.at.take().filter(|(before, _)| *before == on).map_or_else(Instant::now, |(_, since)| since);
        if ended || since.elapsed() >= PASS_OVER_AFTER {
            stop.over.push(on);
            return true;
        }
        stop.at = Some((on, since));
        false
    }

    /// Asks whether a source can be reached, over TLS, signed in to, read and written, and with what permissions.
    /// When it can't, the error is `{error, step, fix}`: the connector's own words, which step failed, and a plain fix
    /// that quotes nothing.
    pub fn probe(&self, source: &str, connector: &str) -> Result<Value, Value> {
        if let Some(why) = crate::lake::refused(source, connector) {
            return Err(json!({ "error": format!("LakeError: {why}"), "step": "reach" }));
        }
        let (stdout, _) = self.ask(source, connector, &self.operation(source, connector, &["probe"]), "").map_err(|failed| json!({ "error": failed.said() }))?;
        let failed: Value = serde_json::from_str(stdout.lines().last().unwrap_or_default()).unwrap_or(Value::Null);
        answer(source, &stdout).map_err(|error| json!({ "error": error, "step": failed["step"], "fix": failed["fix"] }))
    }

    /// Waits for the mail server to say any of `accounts` changed, as JMAP push does, or a few minutes.
    pub fn watch_accounts(&self, source: &str, connector: &str, accounts: &str) -> Result<Value, String> {
        self.run(source, connector, &["watch", "--accounts", accounts])
    }

    /// Lists a source's tables, with their columns and keys.
    pub fn discover(&self, source: &str, connector: &str) -> Result<Value, String> {
        self.run(source, connector, &["discover"])
    }

    /// Reads up to `limit` rows of each of a source's tables, in one process, so a big source doesn't start a
    /// thousand of them. With `only`, just those tables, `schema.name` each.
    pub fn sample(&self, source: &str, connector: &str, out_dir: &Path, limit: u64, only: Option<&[String]>) -> Result<Value, String> {
        let dir = out_dir.to_string_lossy().to_string();
        let limit = limit.to_string();
        let only = only.map(|tables| json!(tables).to_string());
        let mut args = vec!["sample", "--out-dir", &dir, "--limit", &limit];
        if let Some(only) = &only {
            args.extend(["--only", only]);
        }
        self.run(source, connector, &args)
    }

    /// Which of some values each column named holds, looked up in the source's whole tables: `asks` lists each as
    /// `{schema, name, column, values}`, and the answer's `found` has a list for each, or null where the system can't say.
    pub fn holds(&self, source: &str, connector: &str, asks: &Value) -> Result<Value, String> {
        if let Some(why) = crate::lake::refused(source, connector) {
            return Err(format!("LakeError: {why}"));
        }
        let (stdout, _) = self.ask(source, connector, &self.operation(source, connector, &["holds"]), &asks.to_string()).map_err(|failed| failed.said())?;
        answer(source, &stdout)
    }

    fn run(&self, source: &str, connector: &str, args: &[&str]) -> Result<Value, String> {
        if let Some(why) = crate::lake::refused(source, connector) {
            return Err(format!("LakeError: {why}"));
        }
        let (stdout, _) = self.ask(source, connector, &self.operation(source, connector, args), "").map_err(|failed| failed.said())?;
        answer(source, &stdout)
    }

    /// An operation's arguments, as the source's process is asked them, the same as its own process would take them.
    fn operation(&self, source: &str, connector: &str, args: &[&str]) -> Vec<String> {
        let mut all: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        all.extend(["--connector".to_string(), connector.to_string(), "--dsn-env".to_string(), dsn_env(source)]);
        all.extend(self.profile_args(source));
        all
    }

    /// Asks the source's own process one operation: its arguments, and what it would read on stdin. Gives what it
    /// printed and what it said on stderr, as its own process would have.
    ///
    /// A process only ever answers the source it was started for, with the login and pinned host it was started with:
    /// when either has changed since, such as a refresh token that was kept, or the source's connector has, it's closed
    /// and another started. A process that has stopped, gives anything but an answer, or fails the operation is closed
    /// too, so the next call starts afresh. So is one that says nothing for too long, which is ended.
    fn ask(&self, source: &str, connector: &str, args: &[String], input: &str) -> Result<(String, String), Failed> {
        self.ask_saying(source, connector, args, input, &mut None)
    }

    /// As `ask`, with the message a mailbox's read was on kept in `on`: none before the first, between two and at the
    /// end.
    fn ask_saying(&self, source: &str, connector: &str, args: &[String], input: &str, on: &mut Option<String>) -> Result<(String, String), Failed> {
        let limit = (self.longest)(args.first().map(String::as_str).unwrap_or_default());
        let env = crate::logins::env_for(source);
        let started_as = {
            let mut hasher = DefaultHasher::new();
            (connector, &env, &self.python, &self.path).hash(&mut hasher);
            hasher.finish()
        };
        let request = json!({ "args": args, "input": input }).to_string();
        let kept = self.served.lock().unwrap_or_else(|p| p.into_inner()).remove(source);
        let mut kept = kept.and_then(|mut served| {
            if served.started_as == started_as && matches!(served.child.try_wait(), Ok(None)) {
                Some(served)
            } else {
                served.stop();
                None
            }
        });
        // A kept process that stopped while it waited is started again once. It can't have read any of this request,
        // since it reads a whole line before it does anything.
        for _ in 0..2 {
            let reused = kept.is_some();
            let served = match kept.take() {
                Some(served) => served,
                None => self.start(source, started_as, env.clone()).map_err(Failed::NotStarted)?,
            };
            let mut early = Value::Null;
            let reply = match served.answers(&request, limit, on, &mut early) {
                Ok(reply) => reply,
                Err(failed) => {
                    served.stop();
                    keep_rotated(source, &mut early);
                    if reused && matches!(failed, Failed::NotAsked) {
                        continue;
                    }
                    return Err(failed);
                }
            };
            let Some((code, out, err)) = Some(&reply).and_then(|r| Some((r["code"].as_i64()?, r["out"].as_str()?, r["err"].as_str()?))) else {
                served.stop();
                return Err(Failed::NoAnswer);
            };
            let said = (out.to_string(), err.to_string());
            if code == 0 {
                self.keep(source, served);
            } else {
                served.stop();
            }
            return Ok(said);
        }
        Err(Failed::NotAsked)
    }

    /// Starts a process for one source: the worker's environment, less every other source's login, and this source's
    /// own login and pinned host, from `logins::env_for`.
    fn start(&self, source: &str, started_as: u64, env: Vec<(String, String)>) -> Result<Served, String> {
        let (program, prefix) = self.python.split_first().ok_or("no Python command is set")?;
        let own = dsn_env(source);
        let mut command = Command::new(program);
        without_secrets(&mut command, Some(&own));
        let mut child = command
            .args(prefix)
            .args(["-m", "sepia_connectors", "serve"])
            .env("PYTHONPATH", &self.path)
            .envs(env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // What an operation says on stderr comes back with its answer, so only a library writing below Python's
            // own streams would reach this, and that isn't kept.
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err("it has no input or output".to_string());
        };
        // Its input and output each have a thread, since either can wait on it for ever, and only the process ending
        // frees them.
        let (asks, asked) = channel::<String>();
        let (tell, heard) = channel();
        let told = tell.clone();
        std::thread::spawn(move || {
            for request in asked {
                let went = writeln!(stdin, "{request}").and_then(|_| stdin.flush()).is_ok();
                if told.send(Heard::Asked(went)).is_err() || !went {
                    break;
                }
            }
        });
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tell.send(Heard::Line(line)).is_err() {
                    return;
                }
            }
            let _ = tell.send(Heard::Ended);
        });
        Ok(Served { started_as, child, asks, heard })
    }

    /// Keeps a process that answered, for the source's next call. If another call kept one meanwhile, that one closes.
    fn keep(&self, source: &str, served: Served) {
        let other = self.served.lock().unwrap_or_else(|p| p.into_inner()).insert(source.to_string(), served);
        if let Some(other) = other {
            other.close();
        }
    }
}

impl Drop for Connectors {
    fn drop(&mut self) {
        let served = std::mem::take(self.served.get_mut().unwrap_or_else(|p| p.into_inner()));
        for (_, process) in served {
            process.close();
        }
    }
}

/// Why a call to a source's process got no answer.
enum Failed {
    /// The process couldn't start, so nothing was asked.
    NotStarted(String),
    /// It stopped before it had been asked.
    NotAsked,
    /// It was asked, and stopped or gave something that isn't an answer.
    NoAnswer,
    /// It said nothing for this long, and was ended.
    TooLong(Duration),
}

impl Failed {
    fn said(&self) -> String {
        match self {
            Failed::NotStarted(e) => format!("couldn't start the connector: {e}"),
            Failed::NotAsked => "the connector gave no result: it stopped before it was asked".to_string(),
            Failed::NoAnswer => "the connector gave no result: it stopped while it was answering".to_string(),
            Failed::TooLong(limit) => format!("the connector said nothing for {}, so Sepia ended it. Check the system is up and answers", minutes(*limit)),
        }
    }
}

fn minutes(limit: Duration) -> String {
    match limit.as_secs().div_ceil(60) {
        1 => "a minute".to_string(),
        n => format!("{n} minutes"),
    }
}

/// One source's Python process (`sepia_connectors serve`), waiting for its next call. It holds that source's login
/// alone, in the environment it was started with, and is never asked for another source. Each line in is one
/// operation, `{"args": [...], "input": "..."}`, and each line out its answer, `{"code", "out", "err"}`. While it's
/// still going, it may first say `{}`, `{"at": ...}` with the message of a mailbox it's on, and `{"rotated": ...}`
/// with a refresh token its system replaced, which its answer holds too.
struct Served {
    /// A hash of what it was started with: its connector, its login and pinned host, and the Python that runs it.
    started_as: u64,
    child: Child,
    /// What it's asked. Its input closes once this is dropped.
    asks: Sender<String>,
    heard: Receiver<Heard>,
}

/// What a process's input and output say.
enum Heard {
    /// A request was written to it, or couldn't be.
    Asked(bool),
    Line(String),
    /// It closed its output.
    Ended,
}

/// How long a process gets to end by itself once it's closed.
const CLOSES_WITHIN: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });

impl Served {
    /// Asks it one operation, and waits for its answer for as long as it's never silent for `limit`. The message it's
    /// on goes in `on`, and a refresh token replaced on the way in `early`, for when no answer comes to bring it.
    fn answers(&self, request: &str, limit: Duration, on: &mut Option<String>, early: &mut Value) -> Result<Value, Failed> {
        self.asks.send(request.to_string()).map_err(|_| Failed::NotAsked)?;
        let (mut asked, mut ended, mut answer) = (false, false, None);
        loop {
            // Its two threads aren't in step, and one that stopped while it waited may say so before it's found that it
            // can't be asked, so whether it was asked is always waited for.
            if asked && (ended || answer.is_some()) {
                return answer.ok_or(Failed::NoAnswer);
            }
            match self.heard.recv_timeout(limit) {
                Ok(Heard::Asked(true)) => asked = true,
                Ok(Heard::Asked(false)) => return Err(Failed::NotAsked),
                Ok(Heard::Ended) => ended = true,
                Ok(Heard::Line(line)) => {
                    let said: Value = serde_json::from_str(&line).map_err(|_| Failed::NoAnswer)?;
                    if let Some(at) = said.get("at") {
                        *on = at.as_str().map(str::to_string);
                    } else if said.get("rotated").is_some() {
                        *early = said;
                    } else if said != json!({}) {
                        answer = Some(said);
                    }
                }
                Err(RecvTimeoutError::Timeout) => return Err(Failed::TooLong(limit)),
                Err(RecvTimeoutError::Disconnected) => return Err(Failed::NoAnswer),
            }
        }
    }

    /// Closes a process that's waiting: with its input closed, it ends by itself, and one that hasn't soon after is ended.
    fn close(mut self) {
        drop(self.asks);
        let by = Instant::now() + CLOSES_WITHIN;
        while matches!(self.child.try_wait(), Ok(None)) {
            if Instant::now() > by {
                let _ = self.child.kill();
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.wait();
    }

    /// Stops a process that may be anywhere.
    fn stop(mut self) {
        drop(self.asks);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// What an operation printed, as its result, which is the last line it printed. What it said on stderr isn't repeated,
/// since a library's words can quote a value or a login. A refresh token the system rotated is kept first, whether the
/// operation worked or not, and taken out of the result.
fn answer(source: &str, stdout: &str) -> Result<Value, String> {
    let line = stdout.lines().last().unwrap_or_default();
    let mut value: Value = serde_json::from_str(line)
        .map_err(|_| "the connector gave no result. Check the connectors' packages (connectors/requirements.txt) are installed where Sepia runs".to_string())?;
    keep_rotated(source, &mut value);
    if value["ok"] == true {
        Ok(value)
    } else {
        Err(value["error"].as_str().unwrap_or("the connector failed").to_string())
    }
}

/// Takes a refresh token the system rotated out of a connector's answer, `{"rotated": {"refresh_token": ...}}`, and
/// keeps it sealed in the source's login. When it can't be kept, the answer says why under `login_not_kept`, which never
/// holds the token, and so does the worker's log.
fn keep_rotated(source: &str, value: &mut Value) {
    let Some(rotated) = value.as_object_mut().and_then(|o| o.remove("rotated")) else { return };
    let Some(token) = rotated["refresh_token"].as_str() else { return };
    if let Err(why) = crate::logins::keep_rotated(source, token) {
        eprintln!("{source}: {why}");
        value["login_not_kept"] = json!(why);
    }
}

/// A table's file, named so that `/`, `..` or anything else in a table's name can't reach outside its folder. The
/// connectors name files the same way.
pub fn file_name(schema: &str, name: &str) -> String {
    let safe = |part: &str| -> String {
        part.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c.to_string()
                } else {
                    let mut bytes = [0; 4];
                    c.encode_utf8(&mut bytes).bytes().map(|b| format!("%{b:02X}")).collect()
                }
            })
            .collect()
    };
    format!("{}.{}.parquet", safe(schema), safe(name))
}

/// The environment variable holding a source's login. The login never goes in a file.
pub fn dsn_env(source: &str) -> String {
    format!("SEPIA_SOURCE_{}_DSN", source.to_uppercase())
}

/// The settings of Sepia's that a connector or the document renderer reads. None holds a secret.
const TOLD: [&str; 5] = ["SEPIA_ALLOW_LOCAL_SERVICES", "SEPIA_PROD", "SEPIA_PRIVATE_PEER", "SEPIA_BACKUP_RECIPIENT", "SEPIA_FACTURX_XSD"];

/// What a program that reads the outside world never inherits: any setting of Sepia's but its source's own login and those
/// it reads itself (`TOLD`). So never another source's login, the key that opens sealed logins, the store's address and
/// login, or a model's key.
fn withheld(name: &str, own: Option<&str>) -> bool {
    name.starts_with("SEPIA_") && Some(name) != own && !TOLD.contains(&name)
}

/// Takes what's withheld out of what a program is started with. `own` is its source's login, if it's for one.
pub(crate) fn without_secrets(command: &mut Command, own: Option<&str>) {
    for (name, _) in std::env::vars_os() {
        let name = name.to_string_lossy();
        if withheld(&name, own) {
            command.env_remove(name.as_ref());
        }
    }
}

/// The tables a query reads, so only those are copied. A table this misses shows up as a query error.
pub fn tables_in_query(query: &str) -> Vec<String> {
    let words = words_of(query);
    let mut tables = Vec::new();
    for pair in words.windows(2) {
        let keyword = pair[0].to_lowercase();
        if (keyword == "from" || keyword == "join") && !pair[1].starts_with('(') {
            let name = plain(&pair[1]);
            if name.contains('.') && !tables.contains(&name) {
                tables.push(name);
            }
        }
    }
    tables
}

/// A query's words, with a quoted name kept whole, so `public."Kunden Liste"` is one.
fn words_of(query: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    for c in query.chars() {
        if c == '"' {
            quoted = !quoted;
        }
        if c.is_whitespace() && !quoted {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
        } else {
            word.push(c);
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// A table's name as a query gives it, without its quotes or what follows it: `public."Kunden Liste")` is
/// `public.Kunden Liste`.
fn plain(word: &str) -> String {
    let mut name = String::new();
    let mut quoted = false;
    let mut chars = word.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                name.push('"');
            }
            '"' => quoted = !quoted,
            ',' | ')' | ';' if !quoted => break,
            _ => name.push(c),
        }
    }
    name
}

/// The tables the bindings read, by source, and those the model's staged transforms read.
pub fn needed_tables(bindings: &Bindings, transforms: Option<&sepia_schema::transforms::Transforms>) -> IndexMap<String, IndexSet<String>> {
    let mut needed: IndexMap<String, IndexSet<String>> = IndexMap::new();
    for (source, tables) in transforms.map(|t| t.tables()).unwrap_or_default() {
        needed.entry(source).or_default().extend(tables);
    }
    for binding in &bindings.bindings {
        if let Some(from) = &binding.from {
            if let Some((source, table)) = from.split_once('.') {
                needed.entry(source.to_string()).or_default().insert(table.to_string());
            }
        } else {
            for (source, table) in query_tables(binding) {
                needed.entry(source).or_default().insert(table);
            }
        }
    }
    needed
}

/// The tables a binding's query reads, each with its source, as `schema.table`. A table named with its source first,
/// as `billing.v1.customers`, is that source's. Any other is the first source's, where the query runs.
pub fn query_tables(binding: &Binding) -> Vec<(String, String)> {
    let Some(query) = &binding.query else { return Vec::new() };
    let sources = binding.read_sources();
    let Some(first) = sources.first() else { return Vec::new() };
    let mut out: Vec<(String, String)> = Vec::new();
    for table in tables_in_query(query) {
        // A staged transform, read as `transforms.<step>`, is made in the sync, not read from a source.
        if table.split('.').count() == 2 && table.split('.').next().is_some_and(|head| head.eq_ignore_ascii_case(sepia_schema::transforms::CATALOG)) {
            continue;
        }
        let named = table.split_once('.').filter(|(head, rest)| rest.contains('.') && sources.iter().any(|s| s.eq_ignore_ascii_case(head)));
        let found = match named {
            Some((head, rest)) => (sources.iter().find(|s| s.eq_ignore_ascii_case(head)).cloned().unwrap_or_default(), rest.to_string()),
            None => (first.clone(), table),
        };
        if !out.contains(&found) {
            out.push(found);
        }
    }
    out
}

/// What reading the sources gave: the tables read, and for each source that couldn't be read, or has changed shape,
/// what stopped it.
#[derive(Default)]
pub struct Extracted {
    pub tables: Vec<Table>,
    pub failed: IndexMap<String, Vec<Problem>>,
}

/// The most sources read at the same time.
const AT_ONCE: usize = 4;

/// Reads each source on its own, a few side by side. A source is checked first, and all its tables found, so one run
/// reports everything it's missing. A source with a problem is left out, with its problems, and the others are still
/// read. Only the sources `due` says are read at all.
pub fn extract(
    connectors: &Connectors,
    bindings: &Bindings,
    raw: &Path,
    stamp: &Stamp,
    reads: &std::collections::HashMap<(String, String), Read>,
    due: &dyn Fn(&str) -> bool,
    transforms: Option<&sepia_schema::transforms::Transforms>,
) -> Extracted {
    let needed = needed_tables(bindings, transforms);
    let wanted: Vec<_> = needed.iter().filter(|(source, _)| due(source)).filter_map(|(source, tables)| Some((source, bindings.sources.get(source)?, tables))).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let read: Mutex<Vec<(usize, Result<Vec<Table>, Vec<Problem>>)>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..wanted.len().min(AT_ONCE) {
            scope.spawn(|| {
                while let Some((at, (source, info, tables))) = Some(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)).and_then(|at| Some((at, wanted.get(at)?))) {
                    let found = extract_one(connectors, source, info, tables, raw, stamp, reads);
                    read.lock().unwrap_or_else(|p| p.into_inner()).push((at, found));
                }
            });
        }
    });
    // In the order the bindings name them, whichever was read first.
    let mut read = read.into_inner().unwrap_or_else(|p| p.into_inner());
    read.sort_by_key(|(at, _)| *at);
    let mut out = Extracted::default();
    for (at, found) in read {
        let source = wanted[at].0;
        match found {
            Ok(found) => out.tables.extend(found),
            Err(problems) => {
                out.failed.insert(source.clone(), problems.into_iter().map(|p| p.from_source(source)).collect());
            }
        }
    }
    out
}

fn extract_one(
    connectors: &Connectors,
    source: &str,
    info: &sepia_ontology::model::Source,
    tables: &IndexSet<String>,
    raw: &Path,
    stamp: &Stamp,
    reads: &std::collections::HashMap<(String, String), Read>,
) -> Result<Vec<Table>, Vec<Problem>> {
    let mut problems = Vec::new();
    let mut found: Vec<Table> = Vec::new();
    let connector = info.connector.as_str();
    if let Err(e) = connectors.run(source, connector, &["probe"]) {
        return Err(vec![Problem::new(
            "source_unreachable",
            &format!("sources.{source}"),
            format!("Can't connect to `{source}`: {e}"),
            format!("Check the source is running, and that {} holds its login.", dsn_env(source)),
        )]);
    }
    let discovered = connectors
        .run(source, connector, &["discover"])
        .map_err(|e| vec![Problem::new("discover_failed", &format!("sources.{source}"), format!("Can't list `{source}`: {e}"), "Check the login can read the catalog.")])?;
    let entities: Vec<(String, String)> = discovered["entities"]
        .as_array()
        .map(|list| {
            list.iter()
                .map(|e| (e["schema"].as_str().unwrap_or_default().to_string(), e["name"].as_str().unwrap_or_default().to_string()))
                .collect()
        })
        .unwrap_or_default();
    for wanted in tables {
        let (schema, name) = wanted.split_once('.').unwrap_or(("", wanted));
        let hit = entities.iter().find(|(s, n)| s.eq_ignore_ascii_case(schema) && n.eq_ignore_ascii_case(name));
        match hit {
            Some((s, n)) => found.push(Table {
                source: source.to_string(),
                schema: s.clone(),
                name: n.clone(),
                file: raw.join(&stamp.0).join(source).join(file_name(s, n)),
                rows: 0,
                changes_only: false,
                high_water: None,
                expired: false,
            }),
            None => {
                let close: Vec<String> = entities.iter().filter(|(s, _)| s.eq_ignore_ascii_case(schema)).map(|(s, n)| format!("{s}.{n}")).collect();
                problems.push(Problem::new(
                    "table_missing",
                    &format!("bindings: {source}.{wanted}"),
                    format!("`{source}` has no table `{wanted}`."),
                    if close.is_empty() {
                        "Check the schema name, or remove what depends on this table.".to_string()
                    } else {
                        format!("Remove what depends on it, or use one of: {}.", close.join(", "))
                    },
                ));
            }
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    for table in &mut found {
        let entity = format!("{}.{}", table.schema, table.name);
        let file = table.file.to_string_lossy().to_string();
        // A source in another zone has its timestamps turned into UTC as they're read.
        let mut args = vec!["read", "--entity", &entity, "--out", &file];
        if let Some(zone) = info.timezone.as_deref().filter(|z| !z.eq_ignore_ascii_case("UTC")) {
            args.extend(["--timezone", zone]);
        }
        let read = reads.get(&read_key(&table.source, &entity));
        // The cursor goes as `--cursor`, the same for every connector. One the system no longer knows makes the
        // connector read the table whole, and it says so with `whole`, so this read replaces the table, not adds to it.
        if let Some(read) = read {
            args.extend(["--track", read.column.as_str()]);
            if let Some(since) = &read.since {
                args.extend(["--cursor", since.as_str()]);
            }
        }
        match connectors.run(source, connector, &args) {
            Ok(v) => {
                table.rows = v["rows"].as_u64().unwrap_or(0);
                let whole = v["whole"].as_bool().unwrap_or(false);
                table.changes_only = read.is_some_and(|r| r.since.is_some()) && !whole;
                table.expired = v["expired"] == true;
                table.high_water = v["cursor"].as_str().or(v["high_water"].as_str()).map(str::to_string);
            }
            Err(e) => problems.push(Problem::new(
                "read_failed",
                &format!("sources.{}.{entity}", table.source),
                format!("Can't read `{entity}`: {e}"),
                "Check the login can read this table.",
            )),
        }
    }
    if problems.is_empty() { Ok(found) } else { Err(problems) }
}

#[cfg(test)]
mod tests {
    use super::tables_in_query;

    #[test]
    fn finds_tables_in_joins_and_subqueries() {
        let tables = tables_in_query(
            "SELECT p.a FROM Production.Product p LEFT JOIN (SELECT x FROM Production.Inventory GROUP BY x) i ON i.x = p.a JOIN s.t USING (a)",
        );
        assert_eq!(tables, ["Production.Product", "Production.Inventory", "s.t"]);
    }

    #[test]
    fn a_quoted_table_is_found_whole() {
        let tables = tables_in_query("SELECT * FROM public.\"Kunden Liste\" k JOIN \"public\".\"Заказы, 2026\" z ON (z.id = k.id) WHERE k.id IN (SELECT id FROM public.\"a\"\"b\")");
        assert_eq!(tables, ["public.Kunden Liste", "public.Заказы, 2026", "public.a\"b"]);
    }

    #[test]
    fn a_table_name_cant_leave_its_folder() {
        assert_eq!(super::file_name("public", "../../evil"), "public.%2E%2E%2F%2E%2E%2Fevil.parquet");
        assert_eq!(super::file_name("SAPSR3", "/BIC/AZSALES"), "SAPSR3.%2FBIC%2FAZSALES.parquet");
        assert_eq!(super::file_name("dbo", "Größe"), "dbo.Gr%C3%B6%C3%9Fe.parquet");
    }

    #[test]
    fn ignores_subqueries_and_bare_words() {
        assert!(tables_in_query("SELECT 1 FROM (SELECT 2) x").is_empty());
    }

    /// A stand-in for the connectors' `serve`, which says which process answered, which logins it can see, and what it
    /// was given on stdin. `fail` fails the operation, and `garble` answers with something that isn't an answer.
    const FAKE_SERVE: &str = r#"
import json, os, sys
for line in sys.stdin:
    request = json.loads(line)
    args = request["args"]
    if args[0] == "garble":
        print("not an answer", flush=True)
        continue
    logins = sorted(k for k in os.environ if k.startswith("SEPIA_SOURCE_") and k.endswith("_DSN"))
    out = json.dumps({"ok": args[0] != "fail", "error": "it failed", "pid": os.getpid(), "logins": logins, "input": request["input"]})
    print(json.dumps({"code": 1 if args[0] == "fail" else 0, "out": out, "err": ""}), flush=True)
"#;

    #[test]
    fn a_source_process_never_inherits_other_logins_the_sealing_key_or_the_store() {
        let own = "SEPIA_SOURCE_ALPHA_DSN";
        assert!(!super::withheld(own, Some(own)));
        assert!(super::withheld(own, None), "a program for no source gets no login");
        for name in ["SEPIA_SOURCE_BETA_DSN", "SEPIA_SECRETS_KEY", "SEPIA_SECRETS_KEY_FILE", "SEPIA_STORE", "SEPIA_STORE_PASSWORD", "SEPIA_STORE_DATABASE", "SEPIA_KEY_ANSWERS", "SEPIA_SOMETHING_NEW"] {
            assert!(super::withheld(name, Some(own)) && super::withheld(name, None), "{name} must not reach a source's process");
        }
        for name in ["PATH", "SEPIA_PROD", "SEPIA_ALLOW_LOCAL_SERVICES"] {
            assert!(!super::withheld(name, Some(own)), "{name} is what a connector needs");
        }
    }

    /// Connectors whose `serve` is `script`, and the folder it's in.
    fn faked(script: &str) -> (super::Connectors, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("sepia-served-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(dir.join("sepia_connectors")).unwrap();
        std::fs::write(dir.join("sepia_connectors").join("__init__.py"), "").unwrap();
        std::fs::write(dir.join("sepia_connectors").join("__main__.py"), script).unwrap();
        let python = std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string());
        (super::Connectors::new(python.split_whitespace().map(str::to_string).collect(), dir.clone(), None), dir)
    }

    /// A stand-in for a `serve` that hangs: on a `write`, on a `discover`, and on the second message of a mailbox
    /// unless it's told to pass it over. A `read` takes longer than the test's limit, saying it's still going.
    const FAKE_HANG: &str = r#"
import json, os, sys, time

def say(what):
    print(json.dumps(what), flush=True)

for line in sys.stdin:
    args = json.loads(line)["args"]
    over = json.loads(args[args.index("--pass-over") + 1]) if "--pass-over" in args else []
    if args[0] == "sign in":
        say({"rotated": {"refresh_token": "new-token"}})
    if args[0] in ("write", "discover", "sign in"):
        time.sleep(600)
    if args[0] == "read":
        for _ in range(8):
            time.sleep(1)
            say({})
    if args[0] == "read_changes":
        for message in ("first", "second", "third"):
            if message not in over:
                say({"at": message})
                time.sleep(600 if message == "second" else 0)
                say({"at": None})
    say({"code": 0, "out": json.dumps({"ok": True, "pid": os.getpid(), "over": over}), "err": ""})
"#;

    #[test]
    fn a_connector_that_goes_silent_is_ended_and_one_that_says_its_still_going_isnt() {
        let (mut connectors, dir) = faked(FAKE_HANG);
        connectors.longest = |_| std::time::Duration::from_secs(5);
        let started = std::time::Instant::now();
        let first = connectors.run("slow", "fake", &["probe"]).unwrap()["pid"].as_i64().unwrap();
        let said = connectors.run("slow", "fake", &["discover"]).unwrap_err();
        assert!(said.contains("said nothing for a minute, so Sepia ended it. Check the system is up"), "{said}");
        let read = connectors.run("slow", "fake", &["read"]).unwrap();
        assert_ne!(read["pid"].as_i64().unwrap(), first, "the next call starts another process");
        // A send that hangs may have gone, so it's a person's to settle, and never sent again.
        match connectors.write("slow", "fake", "send", &serde_json::json!({}), "key") {
            super::Written::Unsure(said) => assert!(said.contains("may have been done"), "{said}"),
            _ => panic!("a send that got no answer isn't known to have gone or not"),
        }
        // A refresh token its system replaced before it hung isn't lost with it.
        let served = connectors.start("slow", 0, Vec::new()).ok().unwrap();
        let mut early = serde_json::Value::Null;
        let answer = served.answers(r#"{"args": ["sign in"]}"#, std::time::Duration::from_secs(5), &mut None, &mut early);
        assert!(matches!(answer, Err(super::Failed::TooLong(_))));
        assert_eq!(early["rotated"]["refresh_token"], "new-token");
        served.stop();
        assert!(started.elapsed().as_secs() < 120);
        drop(connectors);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_process_that_doesnt_end_once_its_closed_is_ended() {
        let (connectors, dir) = faked(&format!("{FAKE_SERVE}\nimport time\ntime.sleep(600)\n"));
        connectors.run("lingers", "fake", &["discover"]).unwrap();
        let started = std::time::Instant::now();
        drop(connectors);
        assert!(started.elapsed().as_secs() < 60);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_message_whose_reading_hangs_is_passed_over_by_the_next_read() {
        let (mut connectors, dir) = faked(FAKE_HANG);
        connectors.longest = |_| std::time::Duration::from_secs(5);
        let said = connectors.read_mail("post", "mail", None, None, None).unwrap_err();
        assert!(said.contains("said nothing for a minute") && said.contains("the next read passes over"), "{said}");
        assert!(!said.contains("second"), "{said}");
        let read = connectors.read_mail("post", "mail", None, None, None).unwrap();
        assert_eq!(read["over"], serde_json::json!(["second"]));
        assert!(connectors.stops.lock().unwrap().is_empty(), "once a read works, nothing is passed over");
        drop(connectors);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_message_its_server_keeps_failing_to_give_is_passed_over_after_a_while() {
        let connectors = super::Connectors::new(Vec::new(), std::path::PathBuf::new(), None);
        let failed = |on: Option<&str>| connectors.stopped("post", on.map(str::to_string), false, false);
        let later = || {
            let mut stops = connectors.stops.lock().unwrap();
            let at = &mut stops.get_mut("post").unwrap().at.as_mut().unwrap().1;
            // A PC that has only just started has no time that long ago.
            at.checked_sub(super::PASS_OVER_AFTER).map(|before| *at = before).is_some()
        };
        assert!(!failed(Some("a")) && !failed(Some("a")), "a server's trouble may pass");
        if !later() {
            return;
        }
        assert!(!failed(Some("b")), "it's another message, and it has only just failed");
        assert!(later() && !failed(None) && !failed(Some("b")), "the server was down in between");
        assert!(later() && failed(Some("b")));
        assert_eq!(connectors.stops.lock().unwrap()["post"].over, ["b"]);
        assert!(!connectors.stopped("post", Some("c".to_string()), true, false) && !connectors.stops.lock().unwrap().is_empty(), "what was sent wasn't all read");
        assert!(!connectors.stopped("post", None, true, false));
        assert!(connectors.stops.lock().unwrap().is_empty());
    }

    #[test]
    fn each_source_keeps_one_process_of_its_own_and_a_bad_one_is_replaced() {
        let (connectors, dir) = faked(FAKE_SERVE);
        // SAFETY: only this test reads or writes these two variables.
        unsafe {
            std::env::set_var("SEPIA_SOURCE_SERVEDALPHA_DSN", "alpha-login");
            std::env::set_var("SEPIA_SOURCE_SERVEDBETA_DSN", "beta-login");
        }
        let pid = |source: &str, args: &[&str]| connectors.run(source, "fake", args).map(|v| v["pid"].as_i64().unwrap());

        let first = pid("servedalpha", &["discover"]).unwrap();
        assert_eq!(pid("servedalpha", &["read"]).unwrap(), first, "the same process answers the source's next call");
        let beta = pid("servedbeta", &["discover"]).unwrap();
        assert_ne!(beta, first, "another source gets a process of its own");
        let seen = connectors.run("servedalpha", "fake", &["discover"]).unwrap();
        let logins: Vec<&str> = seen["logins"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
        assert!(logins.contains(&"SEPIA_SOURCE_SERVEDALPHA_DSN") && !logins.contains(&"SEPIA_SOURCE_SERVEDBETA_DSN"), "a process sees its own source's login and no other: {logins:?}");

        assert!(pid("servedalpha", &["fail"]).is_err());
        let after_failure = pid("servedalpha", &["discover"]).unwrap();
        assert_ne!(after_failure, first, "a process whose operation failed is replaced");
        assert!(connectors.run("servedalpha", "fake", &["garble"]).unwrap_err().contains("gave no result"));
        assert_ne!(pid("servedalpha", &["discover"]).unwrap(), after_failure, "a process that answered with something else is replaced");
        assert_eq!(pid("servedbeta", &["discover"]).unwrap(), beta, "the other source's process went on as it was");

        // What a write or a stream reads on stdin goes with its request, never in its arguments.
        let (out, _) = connectors.ask("servedbeta", "fake", &["stream".to_string()], r#"{"path": "a/b.pdf"}"#).ok().unwrap();
        let said: serde_json::Value = serde_json::from_str(out.lines().last().unwrap()).unwrap();
        assert_eq!(said["input"], r#"{"path": "a/b.pdf"}"#);

        drop(connectors);
        unsafe {
            std::env::remove_var("SEPIA_SOURCE_SERVEDALPHA_DSN");
            std::env::remove_var("SEPIA_SOURCE_SERVEDBETA_DSN");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
