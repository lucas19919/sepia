//! The SQL server for governed views: a BI tool reads them over Postgres's wire protocol, as a service account, at its
//! clearance.
//!
//! Each client gets a connection to a sandbox database of that account's own, whose role has no rights in the store. It
//! holds one view per governed view the account may read, with only the columns it may read, so the catalog queries BI
//! tools make show nothing else.
//!
//! Before a query runs, `EXPLAIN` says which views it uses. Each is read through `Engine::call`, its rows are loaded
//! into the session, and they're dropped before the next query. A view used without that fails, rather than giving rows
//! nobody read.
//!
//! It runs beside the web server, on port 5433 unless told otherwise. With a certificate (`SEPIA_SQL_TLS_CERT`,
//! `SEPIA_SQL_TLS_KEY`) it speaks TLS, and takes a connection without it only from this machine. Without one it listens
//! on this machine only. SCRAM sign-in is still to come.

use sepia_engine::live::Live;
use sepia_engine::{Engine, connect_store};
use postgres::config::Host;
use postgres::{Client, Config, NoTls};
use postgres_protocol::authentication::sasl::{ChannelBinding, ScramSha256};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::error::Error;
use std::io::{self, BufReader, Read, Write};
use std::net::{IpAddr, Shutdown, TcpListener, TcpStream};
use std::str::FromStr;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How long Sepia waits for the sandbox to answer something it sent itself.
const SANDBOX_WAIT: Duration = Duration::from_secs(600);

/// The most connections one service account's sandbox role takes at once.
const MOST_CONNECTIONS: i32 = 20;

/// The start-up parameters a client may set for its sandbox session: how text, dates and numbers come back, and its
/// name in the server's activity. Anything else, such as `statement_timeout` or `standard_conforming_strings`, which
/// Sepia's own quoting relies on, is dropped, so the sandbox keeps the settings Sepia gave its role.
const PASSED_ON: [&str; 6] = ["application_name", "client_encoding", "datestyle", "timezone", "intervalstyle", "extra_float_digits"];

fn passed_on(key: &str) -> bool {
    PASSED_ON.contains(&key.to_ascii_lowercase().as_str())
}

/// The longest password message a client may send before it has signed in. A service token is far shorter.
const LONGEST_PASSWORD: i32 = 1024;

/// How long a client has to sign in, and how many connections there may be: altogether, and from one address before
/// they've signed in. So nobody without an account can keep everyone with one out.
const SIGN_IN_WITHIN: Duration = Duration::from_secs(30);
const MOST_OPEN: usize = 256;
const MOST_SIGNING_IN: usize = 32;

/// The connections open now, and how many from each address haven't signed in yet.
#[derive(Default)]
struct Doors {
    open: usize,
    signing_in: HashMap<IpAddr, usize>,
}

/// One connection's place among those. Its place among those signing in is given up once it has.
struct Place {
    doors: Arc<Mutex<Doors>>,
    signing_in: Option<IpAddr>,
}

impl Place {
    fn take(doors: &Arc<Mutex<Doors>>, from: IpAddr) -> Option<Place> {
        let mut held = doors.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if held.open >= MOST_OPEN || held.signing_in.get(&from).is_some_and(|n| *n >= MOST_SIGNING_IN) {
            return None;
        }
        held.open += 1;
        *held.signing_in.entry(from).or_default() += 1;
        Some(Place { doors: doors.clone(), signing_in: Some(from) })
    }

    fn signed_in(&mut self) {
        let Some(from) = self.signing_in.take() else { return };
        let mut held = self.doors.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(n) = held.signing_in.get_mut(&from) {
            *n -= 1;
            if *n == 0 {
                held.signing_in.remove(&from);
            }
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.signed_in();
        self.doors.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).open -= 1;
    }
}

/// A connection that has until then to say what it has to, however slowly it says it.
struct Until<'a>(&'a TcpStream, Instant);

impl Read for Until<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let left = self.1.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.0.set_read_timeout(Some(left.max(Duration::from_millis(1))))?;
        self.0.read(buffer)
    }
}

impl Write for Until<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// What the sandbox's own error says when a query uses a view nobody read for it. The view's name is put in for `%`.
const NOT_READ: &str = "The governed view \"%\" wasn''t read for this query, so it gives nothing.";
const NOT_READ_HINT: &str = "Name the view in the query itself, as \"public\".\"View\", rather than in SQL that builds a query as it runs.";

type Message = (u8, Vec<u8>);

/// The longest protocol message accepted after sign-in (16 MiB), enough for any BI query while preventing OOM.
const LONGEST_MESSAGE: i32 = 16 << 20;

fn read_message(from: &mut impl Read) -> io::Result<Message> {
    read_message_up_to(from, LONGEST_MESSAGE)
}

/// Whether a SQL statement tries to change or reset the sandbox's `statement_timeout`: `SET` it, `set_config`, `RESET`
/// it or `RESET ALL`, or write to `pg_settings`, which is `SET` by another name. Reading it, as `SHOW` does, is fine.
/// Single-quoted strings and comments are skipped, so a value that mentions the name isn't taken for a change.
fn touches_timeout(sql: &str) -> bool {
    let bytes = sql.as_bytes();
    let mut cleaned = String::with_capacity(sql.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' => {
                cleaned.push(' ');
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\'' {
                        i += 1;
                        if i < bytes.len() && bytes[i] == b'\'' {
                            i += 1;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
            }
            b'-' if i + 1 < bytes.len() && bytes[i + 1] == b'-' => {
                cleaned.push(' ');
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                cleaned.push(' ');
                i += 2;
                let mut depth = 1usize;
                while i + 1 < bytes.len() && depth > 0 {
                    if bytes[i] == b'/' && bytes[i + 1] == b'*' {
                        depth += 1;
                        i += 2;
                    } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
            }
            c => {
                cleaned.push((c as char).to_ascii_lowercase());
                i += 1;
            }
        }
    }
    let tokens: Vec<&str> = cleaned.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').filter(|t| !t.is_empty()).collect();
    let has = |word: &str| tokens.contains(&word);
    has("set_config")
        || has("do")
        || (has("statement_timeout") && has("set"))
        || (has("pg_settings") && has("update"))
        || tokens.windows(2).any(|w| w[0] == "reset" && matches!(w[1], "all" | "statement_timeout"))
}

/// Reads one message, refusing one that claims to be longer than `longest` bytes before reading its body.
fn read_message_up_to(from: &mut impl Read, longest: i32) -> io::Result<Message> {
    let mut head = [0u8; 5];
    from.read_exact(&mut head)?;
    let length = i32::from_be_bytes([head[1], head[2], head[3], head[4]]);
    if !(4..=longest).contains(&length) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "a message of an impossible length"));
    }
    let mut body = vec![0u8; length as usize - 4];
    from.read_exact(&mut body)?;
    Ok((head[0], body))
}

fn message(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 5);
    out.push(tag);
    out.extend_from_slice(&(body.len() as i32 + 4).to_be_bytes());
    out.extend_from_slice(body);
    out
}

fn cstr(text: &str) -> Vec<u8> {
    let mut out = text.as_bytes().to_vec();
    out.push(0);
    out
}

/// An `ErrorResponse`, in words a person can act on.
fn error_response(code: &str, message_text: &str, hint: &str) -> Vec<u8> {
    let mut body = Vec::new();
    for (field, value) in [(b'S', "ERROR"), (b'V', "ERROR"), (b'C', code), (b'M', message_text), (b'H', hint)] {
        if !value.is_empty() {
            body.push(field);
            body.extend(cstr(value));
        }
    }
    body.push(0);
    message(b'E', &body)
}

/// The SQLSTATE a refusal is sent with.
fn sqlstate(refusal: &str) -> &'static str {
    match refusal {
        "not_authorised" | "services_only" | "wrong_account" => "28000",
        "not_found" | "not_cleared" => "42501",
        "too_slow" => "57014",
        "audit_failed" => "58000",
        _ => "55000",
    }
}

/// Up to its first nul, as text.
fn until_nul(bytes: &[u8]) -> (&str, &[u8]) {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    (std::str::from_utf8(&bytes[..end]).unwrap_or(""), bytes.get(end + 1..).unwrap_or(&[]))
}

/// A name Postgres takes as is: lower-case letters, digits and `_`, at most 63 bytes. Anything else in it is replaced,
/// and a hash of the whole keeps two names apart that would come out the same.
fn safe_name(parts: &[&str]) -> String {
    let joined = parts.join("_");
    let mut name: String = joined.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
    let hash: String = Sha256::digest(joined.as_bytes()).iter().take(4).map(|b| format!("{b:02x}")).collect();
    name.truncate(63 - 9);
    format!("{name}_{hash}")
}

fn quote(name: &str) -> String {
    sepia_schema::ident(name)
}

/// One governed view as the sandbox holds it.
#[derive(Clone)]
struct SandboxView {
    name: String,
    columns: Vec<(String, String)>,
}

impl SandboxView {
    fn rows_table(at: usize) -> String {
        format!("sepia_rows_{at}")
    }

    fn function(at: usize) -> String {
        format!("sepia_view_{at}")
    }
}

/// The sandboxes this process looks after: one database and one role for each service account, made when it first
/// signs in. Each role's password is made afresh by this process and kept only in its memory.
pub struct Sandboxes {
    store: String,
    config: Config,
    passwords: Mutex<HashMap<String, String>>,
}

impl Sandboxes {
    pub fn new(store: &str) -> Result<Self, Box<dyn Error>> {
        let config = Config::from_str(store).map_err(|_| "SEPIA_STORE isn't a Postgres connection string Sepia can read. Give it as key=value pairs, as in deploy/docker-compose.yml.")?;
        Ok(Self { store: store.to_string(), config, passwords: Mutex::new(HashMap::new()) })
    }

    fn store_database(&self) -> String {
        self.config.get_dbname().unwrap_or("postgres").to_string()
    }

    /// The database and role of a service account's sandbox.
    pub fn names(&self, account: &str) -> String {
        safe_name(&["sepia_views", &self.store_database(), account])
    }

    fn backend_address(&self) -> Result<(String, u16), Box<dyn Error>> {
        let host = match self.config.get_hosts().first() {
            Some(Host::Tcp(host)) => host.clone(),
            _ => "127.0.0.1".to_string(),
        };
        let port = self.config.get_ports().first().copied().unwrap_or(5432);
        Ok((host, port))
    }

    fn connect_to(&self, database: &str) -> Result<Client, Box<dyn Error>> {
        let mut config = self.config.clone();
        config.dbname(database);
        Ok(config.connect(NoTls)?)
    }

    /// Makes sure an account's sandbox exists and holds exactly its views now, and gives its name and the role's
    /// password.
    fn prepare(&self, account: &str, views: &[SandboxView]) -> Result<(String, String), Box<dyn Error>> {
        let name = self.names(account);
        let mut passwords = self.passwords.lock().map_err(|_| "A sign-in failed part way through. Try again.")?;
        let mut admin = connect_store(&self.store)?;
        // Another process may be making the same sandbox.
        admin.execute("SELECT pg_advisory_lock(hashtext($1))", &[&name])?;
        let prepared = (|| -> Result<String, Box<dyn Error>> {
            let role_exists = admin.query_opt("SELECT 1 FROM pg_roles WHERE rolname = $1", &[&name])?.is_some();
            let password = match passwords.get(&name) {
                Some(password) if role_exists => password.clone(),
                _ => {
                    let mut bytes = [0u8; 32];
                    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
                    let password: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
                    let verb = if role_exists { "ALTER" } else { "CREATE" };
                    admin.batch_execute(&format!(
                        "{verb} ROLE {} LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT NOREPLICATION NOBYPASSRLS CONNECTION LIMIT {MOST_CONNECTIONS} PASSWORD {}",
                        quote(&name),
                        sepia_schema::text(&password)
                    ))?;
                    admin.batch_execute(&format!("ALTER ROLE {} SET statement_timeout = '300s'", quote(&name)))?;
                    passwords.insert(name.clone(), password.clone());
                    password
                }
            };
            if admin.query_opt("SELECT 1 FROM pg_database WHERE datname = $1", &[&name])?.is_none() {
                admin.batch_execute(&format!("CREATE DATABASE {}", quote(&name)))?;
            }
            admin.batch_execute(&format!(
                "REVOKE ALL ON DATABASE {db} FROM PUBLIC; GRANT CONNECT, TEMPORARY ON DATABASE {db} TO {db}",
                db = quote(&name)
            ))?;
            // A sandbox role has no password for the store, but the store shouldn't take a connection from it anyway.
            let store = self.store_database();
            let open: bool = admin.query_one("SELECT has_database_privilege($1, $2, 'CONNECT')", &[&name, &store])?.get(0);
            if open {
                admin.batch_execute(&format!("REVOKE CONNECT ON DATABASE {} FROM PUBLIC", quote(&store)))?;
            }
            Ok(password)
        })();
        let _ = admin.execute("SELECT pg_advisory_unlock(hashtext($1))", &[&name]);
        let password = prepared?;
        drop(passwords);
        self.shape(&name, views)?;
        Ok((name, password))
    }

    /// Gives the sandbox the views, unless it has them already.
    fn shape(&self, name: &str, views: &[SandboxView]) -> Result<(), Box<dyn Error>> {
        let mut fingerprint = Sha256::new();
        fingerprint.update(b"2\n");
        for view in views {
            fingerprint.update(view.name.as_bytes());
            for (column, ty) in &view.columns {
                fingerprint.update(format!("\t{column} {ty}").as_bytes());
            }
            fingerprint.update(b"\n");
        }
        let fingerprint: String = fingerprint.finalize().iter().map(|b| format!("{b:02x}")).collect();
        let mut sandbox = self.connect_to(name)?;
        let mut txn = sandbox.transaction()?;
        txn.execute("SELECT pg_advisory_xact_lock(hashtext('sepia_views_shape'))", &[])?;
        let has: Option<String> = txn.query_one("SELECT obj_description(to_regnamespace('sepia_read'), 'pg_namespace')", &[])?.get(0);
        if has.as_deref() == Some(fingerprint.as_str()) {
            return Ok(txn.commit()?);
        }
        let role = quote(name);
        let mut sql = format!(
            "REVOKE ALL ON SCHEMA public FROM PUBLIC; GRANT USAGE ON SCHEMA public TO {role};
             REVOKE USAGE ON LANGUAGE plpgsql FROM PUBLIC;
             DROP SCHEMA IF EXISTS sepia_read CASCADE; CREATE SCHEMA sepia_read; REVOKE ALL ON SCHEMA sepia_read FROM PUBLIC;
             GRANT USAGE ON SCHEMA sepia_read TO {role};
             COMMENT ON SCHEMA sepia_read IS {};",
            sepia_schema::text(&fingerprint)
        );
        // Views dropped with the functions they read go, but anything else left in `public` from an earlier shape goes too.
        for row in txn.query("SELECT quote_ident(table_name) FROM information_schema.views WHERE table_schema = 'public'", &[])? {
            sql.push_str(&format!("DROP VIEW IF EXISTS public.{} CASCADE;", row.get::<_, String>(0)));
        }
        for (at, view) in views.iter().enumerate() {
            let columns: Vec<String> = view.columns.iter().map(|(column, ty)| format!("{} {ty}", quote(column))).collect();
            let rows = SandboxView::rows_table(at);
            let function = SandboxView::function(at);
            let not_read = NOT_READ.replace('%', &view.name.replace('\'', "''"));
            sql.push_str(&format!(
                "CREATE FUNCTION sepia_read.{function}() RETURNS TABLE ({columns}) LANGUAGE plpgsql STABLE AS $sepia$
                 BEGIN
                   IF to_regclass('pg_temp.{rows}') IS NULL THEN
                     RAISE EXCEPTION '{not_read}' USING HINT = '{hint}', ERRCODE = '55000';
                   END IF;
                   RETURN QUERY EXECUTE 'SELECT * FROM pg_temp.{rows}';
                 END $sepia$;
                 REVOKE ALL ON FUNCTION sepia_read.{function}() FROM PUBLIC;
                 GRANT EXECUTE ON FUNCTION sepia_read.{function}() TO {role};
                 CREATE VIEW public.{view} AS SELECT * FROM sepia_read.{function}();
                 GRANT SELECT ON public.{view} TO {role};",
                columns = columns.join(", "),
                hint = NOT_READ_HINT.replace('\'', "''"),
                view = quote(&view.name),
            ));
        }
        txn.batch_execute(&sql)?;
        Ok(txn.commit()?)
    }

    /// Signs in to a sandbox as its role, on a connection whose messages Sepia passes on.
    fn open(&self, name: &str, password: &str, parameters: &[(String, String)]) -> Result<(TcpStream, Vec<Message>), Box<dyn Error>> {
        let (host, port) = self.backend_address()?;
        let mut stream = TcpStream::connect((host.as_str(), port))?;
        stream.set_nodelay(true)?;
        let mut body = 196608i32.to_be_bytes().to_vec();
        for (key, value) in [("user", name), ("database", name)] {
            body.extend(cstr(key));
            body.extend(cstr(value));
        }
        for (key, value) in parameters {
            body.extend(cstr(key));
            body.extend(cstr(value));
        }
        body.push(0);
        let mut startup = ((body.len() + 4) as i32).to_be_bytes().to_vec();
        startup.extend(body);
        stream.write_all(&startup)?;
        let mut scram: Option<ScramSha256> = None;
        let mut after = Vec::new();
        loop {
            let (tag, body) = read_message(&mut stream)?;
            match tag {
                b'R' => {
                    let kind = i32::from_be_bytes(body[..4].try_into()?);
                    match kind {
                        0 => {}
                        10 => {
                            let client = ScramSha256::new(password.as_bytes(), ChannelBinding::unsupported());
                            let mut reply = cstr("SCRAM-SHA-256");
                            reply.extend_from_slice(&(client.message().len() as i32).to_be_bytes());
                            reply.extend_from_slice(client.message());
                            stream.write_all(&message(b'p', &reply))?;
                            scram = Some(client);
                        }
                        11 => {
                            let client = scram.as_mut().ok_or("the sandbox asked for SCRAM out of order")?;
                            client.update(&body[4..])?;
                            stream.write_all(&message(b'p', client.message()))?;
                        }
                        12 => scram.as_mut().ok_or("the sandbox asked for SCRAM out of order")?.finish(&body[4..])?,
                        3 => stream.write_all(&message(b'p', &cstr(password)))?,
                        5 => {
                            let salt: [u8; 4] = body[4..8].try_into()?;
                            let hashed = postgres_protocol::authentication::md5_hash(name.as_bytes(), password.as_bytes(), salt);
                            stream.write_all(&message(b'p', &cstr(&hashed)))?;
                        }
                        other => return Err(format!("the sandbox asked to sign in a way Sepia doesn't know ({other})").into()),
                    }
                }
                b'E' => return Err("the sandbox refused Sepia's sign-in. Restart `sepia-engine sql`, so it sets its roles' passwords again.".into()),
                b'Z' => {
                    after.push((tag, body));
                    return Ok((stream, after));
                }
                _ => after.push((tag, body)),
            }
        }
    }
}

/// What both halves of a relay share.
struct State {
    /// True while Sepia is talking to the sandbox itself, so what it sends back comes to Sepia, not the client.
    injecting: bool,
    /// How many `ReadyForQuery` the client is still owed.
    pending: usize,
    /// The sandbox's transaction state from its last `ReadyForQuery`: `I`, `T` or `E`.
    status: u8,
    closed: bool,
}

struct Shared {
    state: Mutex<State>,
    ready: Condvar,
}

/// The certificate and private key the SQL server speaks TLS with, as PEM files.
#[derive(Clone, Debug)]
pub struct Tls {
    pub cert: PathBuf,
    pub key: PathBuf,
}

/// Who may connect without TLS.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Plain {
    /// Anyone who can reach it, for a server that only listens on this machine.
    Anyone,
    /// Only a client on this machine: the rest must ask for TLS.
    Loopback,
    /// Nobody.
    Nobody,
}

impl Plain {
    pub fn allows(self, from_loopback: bool) -> bool {
        match self {
            Plain::Anyone => true,
            Plain::Loopback => from_loopback,
            Plain::Nobody => false,
        }
    }
}

/// How the SQL server takes connections.
#[derive(Clone, Debug)]
pub struct Options {
    pub tls: Option<Tls>,
    pub plain: Plain,
}

/// Where this process's SQL server listens, once it does, for Build's External tools to show.
#[derive(Clone, Debug)]
pub struct Listening {
    pub port: u16,
    pub tls: bool,
}

static LISTENING: OnceLock<Listening> = OnceLock::new();

/// Says where this process's SQL server listens. Only the first time counts.
pub fn announce(port: u16, tls: bool) {
    let _ = LISTENING.set(Listening { port, tls });
}

/// Where this process's SQL server listens, if it does.
pub fn listening() -> Option<&'static Listening> {
    LISTENING.get()
}

/// Serves governed views until the listener closes, without TLS. Each connection gets its own thread and its own
/// connection to the store.
pub fn serve(listener: TcpListener, live: Arc<Live>, store: String) -> Result<(), Box<dyn Error>> {
    serve_with(listener, live, store, Options { tls: None, plain: Plain::Anyone })
}

/// Serves governed views until the listener closes, taking connections as `options` says.
pub fn serve_with(listener: TcpListener, live: Arc<Live>, store: String, options: Options) -> Result<(), Box<dyn Error>> {
    if let Some(tls) = &options.tls {
        // On a new server the certificate may not be there yet, so this only says so: each connection reads it again.
        if let Err(e) = tls_config(tls) {
            eprintln!("sepia: the SQL server can't speak TLS yet, so it takes only clients on this machine until it can: {e}");
        }
    }
    let sandboxes = Arc::new(Sandboxes::new(&store)?);
    let options = Arc::new(options);
    let doors = Arc::new(Mutex::new(Doors::default()));
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else {
            // Such as too many open files, which passes once some are closed.
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        let Some(place) = stream.peer_addr().ok().and_then(|from| Place::take(&doors, from.ip())) else {
            let _ = stream.set_write_timeout(Some(Duration::from_millis(100)));
            let _ = stream.write_all(&error_response("53300", "Too many SQL connections are open.", "Close some, or try again in a minute."));
            continue;
        };
        let (live, store, sandboxes, options) = (live.clone(), store.clone(), sandboxes.clone(), options.clone());
        std::thread::spawn(move || {
            if let Err(e) = session(stream, place, &live, &store, &sandboxes, &options) {
                // These are Sepia's own messages, which quote nothing stored.
                eprintln!("sepia: a SQL connection ended: {e}");
            }
        });
    }
    Ok(())
}

/// What a client asked for before it signed in.
enum Started {
    /// Its start-up parameters, to sign in without TLS, or over TLS once it's on.
    Plain(BTreeMap<String, String>),
    /// TLS, which it has been told yes to.
    Tls,
    /// A cancel request, which was passed on.
    Cancel,
}

/// Reads what a client sends before it signs in. Asking for TLS gets a yes when `tls` is, and a no otherwise. A cancel
/// request is passed on.
fn startup(client: &mut Until<'_>, sandboxes: &Sandboxes, tls: bool) -> Result<Started, Box<dyn Error>> {
    loop {
        let mut length = [0u8; 4];
        client.read_exact(&mut length)?;
        let length = i32::from_be_bytes(length);
        if !(8..=10_000).contains(&length) {
            return Err("a client sent a start-up message of an impossible length".into());
        }
        let mut body = vec![0u8; length as usize - 4];
        client.read_exact(&mut body)?;
        let code = i32::from_be_bytes(body[..4].try_into()?);
        match code {
            80877103 if tls => {
                client.write_all(b"S")?;
                return Ok(Started::Tls);
            }
            // TLS when it isn't set up, and GSS encryption.
            80877103 | 80877104 => client.write_all(b"N")?,
            80877102 => {
                let (host, port) = sandboxes.backend_address()?;
                let mut backend = TcpStream::connect((host.as_str(), port))?;
                let mut cancel = 16i32.to_be_bytes().to_vec();
                cancel.extend_from_slice(&body);
                backend.write_all(&cancel)?;
                return Ok(Started::Cancel);
            }
            196608 => {
                let mut parameters = BTreeMap::new();
                let mut rest = &body[4..];
                loop {
                    let (key, after) = until_nul(rest);
                    if key.is_empty() {
                        break;
                    }
                    let (value, after) = until_nul(after);
                    parameters.insert(key.to_string(), value.to_string());
                    rest = after;
                }
                return Ok(Started::Plain(parameters));
            }
            _ => {
                client.write_all(&error_response("08P01", "Sepia speaks version 3 of Postgres's protocol.", "Use a Postgres client from the last fifteen years."))?;
                return Err("a client asked for a protocol Sepia doesn't speak".into());
            }
        }
    }
}

fn session(mut client: TcpStream, mut place: Place, live: &Live, store: &str, sandboxes: &Sandboxes, options: &Options) -> Result<(), Box<dyn Error>> {
    client.set_nodelay(true)?;
    client.set_write_timeout(Some(SIGN_IN_WITHIN))?;
    let until = Instant::now() + SIGN_IN_WITHIN;
    let from_loopback = client.peer_addr().map(|a| a.ip().is_loopback()).unwrap_or(false);
    // Read for each connection, so a renewed certificate counts at once. One that can't be read yet means no TLS.
    let tls = options.tls.as_ref().and_then(|files| tls_config(files).ok());
    let (mut client, parameters) = match startup(&mut Until(&client, until), sandboxes, tls.is_some())? {
        Started::Cancel => return Ok(()),
        Started::Plain(parameters) => {
            if !options.plain.allows(from_loopback) {
                client.write_all(&error_response("28000", "Sepia takes a connection from another machine only over TLS.", "Connect with sslmode=require, or turn on SSL in your tool's connection settings."))?;
                return Ok(());
            }
            (client, parameters)
        }
        Started::Tls => {
            let Some(tls) = tls else { return Ok(()) };
            let bridged = bridge(client, tls, until)?;
            match startup(&mut Until(&bridged, until), sandboxes, false)? {
                Started::Plain(parameters) => (bridged, parameters),
                _ => return Ok(()),
            }
        }
    };
    let user = parameters.get("user").cloned().unwrap_or_default();
    // The service account's secret, in the password message: over TLS from another machine, or on this machine.
    client.write_all(&message(b'R', &3i32.to_be_bytes()))?;
    let (tag, body) = read_message_up_to(&mut Until(&client, until), LONGEST_PASSWORD)?;
    if tag != b'p' {
        return Err("a client didn't send a password".into());
    }
    let secret = until_nul(&body).0.to_string();
    // A sync may have loaded a newer model since this server started.
    live.catch_up(&mut connect_store(store)?);
    let compiled = live.current();
    let mut engine = Engine::connect(&compiled, store)?;
    // Every call this connection makes says in the audit log that it came over SQL.
    engine.set_through(Some("sql"));
    let catalog = engine.call_with_token(&secret, "governed_views", &json!({ "user": user }));
    if let Some(code) = catalog.get("error").and_then(Value::as_str) {
        let words = catalog["message"].as_str().unwrap_or("This account can't sign in here.");
        let fix = catalog["fix"].as_str().unwrap_or("");
        let code = if code == "not_authorised" || code == "wrong_account" { "28P01" } else { sqlstate(code) };
        client.write_all(&error_response(code, words, fix))?;
        return Ok(());
    }
    place.signed_in();
    client.set_read_timeout(None)?;
    client.set_write_timeout(None)?;
    let views: Vec<SandboxView> = catalog["views"]
        .as_array()
        .map(|views| {
            views
                .iter()
                .map(|v| SandboxView {
                    name: v["name"].as_str().unwrap_or_default().to_string(),
                    columns: v["columns"].as_array().map(|c| c.iter().map(|c| (c["name"].as_str().unwrap_or_default().to_string(), c["type"].as_str().unwrap_or("text").to_string())).collect()).unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    let passed: Vec<(String, String)> = parameters.iter().filter(|(k, _)| passed_on(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
    let (name, password) = sandboxes.prepare(&user, &views)?;
    let (backend, greeting) = match sandboxes.open(&name, &password, &passed) {
        Ok(opened) => opened,
        Err(e) => {
            client.write_all(&error_response("08006", "Sepia couldn't open this account's sandbox.", "Tell whoever runs Sepia. Its log says why."))?;
            return Err(e);
        }
    };
    let mut hello = message(b'R', &0i32.to_be_bytes());
    let mut status = b'I';
    for (tag, body) in &greeting {
        if *tag == b'Z' {
            status = body[0];
        }
        hello.extend(message(*tag, body));
    }
    client.write_all(&hello)?;
    let mut relay = Relay {
        engine,
        secret,
        views,
        shared: Arc::new(Shared { state: Mutex::new(State { injecting: false, pending: 0, status, closed: false }), ready: Condvar::new() }),
        client: Arc::new(Mutex::new(client.try_clone()?)),
        backend: backend.try_clone()?,
        from_backend: None,
        loaded: BTreeSet::new(),
        extended: false,
        discarding: false,
        statements: HashMap::new(),
    };
    let (tx, rx) = channel();
    relay.from_backend = Some(rx);
    let reader = {
        let (shared, to_client, mut backend) = (relay.shared.clone(), relay.client.clone(), backend);
        std::thread::spawn(move || pass_back(&mut backend, &shared, &to_client, &tx))
    };
    let result = relay.run(BufReader::new(client));
    let _ = relay.backend.shutdown(Shutdown::Both);
    if let Ok(client) = relay.client.lock() {
        let _ = client.shutdown(Shutdown::Both);
    }
    let _ = reader.join();
    result
}

/// The TLS settings for a certificate and key, read from their files now.
fn tls_config(tls: &Tls) -> Result<Arc<rustls::ServerConfig>, Box<dyn Error>> {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    let certs = CertificateDer::pem_file_iter(&tls.cert)
        .and_then(|certs| certs.collect::<Result<Vec<_>, _>>())
        .map_err(|e| format!("The SQL server's certificate at {} couldn't be read ({e}). Point SEPIA_SQL_TLS_CERT at a PEM file.", tls.cert.display()))?;
    let key = PrivateKeyDer::from_pem_file(&tls.key).map_err(|e| format!("The SQL server's key at {} couldn't be read ({e}). Point SEPIA_SQL_TLS_KEY at a PEM file.", tls.key.display()))?;
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| format!("The SQL server's certificate and key don't go together ({e}). Give the key the certificate was made for."))?;
    Ok(Arc::new(config))
}

/// What a client has sent over TLS that nobody has read yet.
fn sent_over_tls(tls: &mut rustls::ServerConnection) -> Vec<u8> {
    let mut plain = Vec::new();
    let mut piece = [0u8; 16 * 1024];
    while let Ok(got @ 1..) = tls.reader().read(&mut piece) {
        plain.extend_from_slice(&piece[..got]);
    }
    plain
}

/// Ends TLS for a client that asked for it, and gives back a plain connection on this machine that carries the same
/// bytes, so the rest of the session runs as it does without TLS. Two threads pass bytes each way; neither holds the
/// TLS state while it waits for the network.
fn bridge(outside: TcpStream, config: Arc<rustls::ServerConfig>, until: Instant) -> Result<TcpStream, Box<dyn Error>> {
    let mut connection = rustls::ServerConnection::new(config)?;
    while connection.is_handshaking() {
        connection.complete_io(&mut Until(&outside, until))?;
    }
    outside.set_read_timeout(None)?;
    outside.set_write_timeout(None)?;
    let pair = TcpListener::bind("127.0.0.1:0")?;
    let inside = TcpStream::connect(pair.local_addr()?)?;
    let (mut relay, from) = pair.accept()?;
    // Only the connection made here, never another process that found the port first.
    if from != inside.local_addr()? {
        return Err("another process connected to the TLS bridge".into());
    }
    inside.set_nodelay(true)?;
    relay.set_nodelay(true)?;
    // What came with the end of the handshake is read already, and the client may send nothing more until it's answered.
    relay.write_all(&sent_over_tls(&mut connection))?;
    let connection = Arc::new(Mutex::new(connection));
    // From the client: TLS in, plain on.
    {
        let (connection, mut from, mut to, mut answer) = (connection.clone(), outside.try_clone()?, relay.try_clone()?, outside.try_clone()?);
        std::thread::spawn(move || {
            let mut buffer = vec![0u8; 16 * 1024];
            'reading: loop {
                let n = match from.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let plain;
                {
                    let Ok(mut tls) = connection.lock() else { break };
                    let mut bytes = &buffer[..n];
                    while !bytes.is_empty() {
                        if tls.read_tls(&mut bytes).is_err() || tls.process_new_packets().is_err() {
                            let _ = tls.write_tls(&mut answer);
                            break 'reading;
                        }
                    }
                    plain = sent_over_tls(&mut tls);
                    while tls.wants_write() {
                        if tls.write_tls(&mut answer).is_err() {
                            break 'reading;
                        }
                    }
                }
                if !plain.is_empty() && to.write_all(&plain).is_err() {
                    break;
                }
            }
            let _ = to.shutdown(Shutdown::Both);
            let _ = from.shutdown(Shutdown::Both);
        });
    }
    // To the client: plain in, TLS on.
    {
        let (connection, mut from, mut to) = (connection, relay, outside);
        std::thread::spawn(move || {
            let mut buffer = vec![0u8; 16 * 1024];
            loop {
                let n = match from.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let Ok(mut tls) = connection.lock() else { break };
                if tls.writer().write_all(&buffer[..n]).is_err() {
                    break;
                }
                let mut sent = true;
                while tls.wants_write() {
                    if tls.write_tls(&mut to).is_err() {
                        sent = false;
                        break;
                    }
                }
                if !sent {
                    break;
                }
            }
            if let Ok(mut tls) = connection.lock() {
                tls.send_close_notify();
                while tls.wants_write() {
                    if tls.write_tls(&mut to).is_err() {
                        break;
                    }
                }
            }
            let _ = to.shutdown(Shutdown::Both);
            let _ = from.shutdown(Shutdown::Both);
        });
    }
    Ok(inside)
}

/// Passes what the sandbox sends on to the client, except while Sepia is talking to it itself.
fn pass_back(backend: &mut TcpStream, shared: &Shared, client: &Mutex<TcpStream>, to_sepia: &Sender<Message>) {
    let mut backend = BufReader::with_capacity(64 * 1024, backend);
    // What's on its way to the client, sent once nothing more has arrived from the sandbox, so a million rows don't
    // take a million writes.
    let mut out: Vec<u8> = Vec::with_capacity(64 * 1024);
    let flush = |out: &mut Vec<u8>| -> bool {
        if out.is_empty() {
            return true;
        }
        let sent = client.lock().map(|mut c| c.write_all(out)).map(|r| r.is_ok()).unwrap_or(false);
        out.clear();
        sent
    };
    loop {
        let Ok((tag, body)) = read_message(&mut backend) else { break };
        let injecting = match shared.state.lock() {
            Ok(mut state) => {
                if tag == b'Z' {
                    state.status = body[0];
                }
                state.injecting
            }
            Err(_) => break,
        };
        if injecting {
            if !flush(&mut out) || to_sepia.send((tag, body)).is_err() {
                break;
            }
            continue;
        }
        out.extend(message(tag, &body));
        let sent = if tag == b'Z' || out.len() >= 64 * 1024 || backend.buffer().is_empty() { flush(&mut out) } else { true };
        if tag == b'Z'
            && let Ok(mut state) = shared.state.lock()
        {
            state.pending = state.pending.saturating_sub(1);
            shared.ready.notify_all();
        }
        if !sent {
            break;
        }
    }
    if let Ok(mut state) = shared.state.lock() {
        state.closed = true;
        shared.ready.notify_all();
    }
    if let Ok(client) = client.lock() {
        let _ = client.shutdown(Shutdown::Both);
    }
}

/// Why a client's query isn't passed on: Sepia answers it itself with this.
struct Refused {
    code: String,
    message: String,
    fix: String,
}

struct Relay<'a> {
    engine: Engine<'a>,
    secret: String,
    views: Vec<SandboxView>,
    shared: Arc<Shared>,
    client: Arc<Mutex<TcpStream>>,
    backend: TcpStream,
    from_backend: Option<Receiver<Message>>,
    /// The session tables Sepia loaded for the last query, dropped before the next.
    loaded: BTreeSet<usize>,
    /// True once part of an extended query has gone to the sandbox without its `Sync`, so Sepia can't talk to it now.
    extended: bool,
    /// True while Sepia drops what a client sends until its next `Sync`, after answering a refused query itself.
    discarding: bool,
    /// The SQL of each statement the client has prepared, by name, so a view is read when one is bound to run.
    statements: HashMap<String, String>,
}

impl Relay<'_> {
    fn run(&mut self, mut client: BufReader<TcpStream>) -> Result<(), Box<dyn Error>> {
        let mut batch: Vec<Message> = Vec::new();
        loop {
            let (tag, body) = match read_message(&mut client) {
                Ok(m) => m,
                Err(_) => return Ok(()),
            };
            if self.discarding {
                if tag == b'S' {
                    self.discarding = false;
                    let status = self.shared.state.lock().map(|s| s.status).unwrap_or(b'I');
                    self.to_client(&message(b'Z', &[status]))?;
                }
                continue;
            }
            match tag {
                // A client's own COPY FROM STDIN goes straight through.
                b'd' | b'c' | b'f' => self.backend.write_all(&message(tag, &body))?,
                b'X' => {
                    let _ = self.backend.write_all(&message(tag, &body));
                    return Ok(());
                }
                b'Q' | b'S' | b'H' | b'F' => {
                    batch.push((tag, body));
                    let taken = std::mem::take(&mut batch);
                    self.flush(taken)?;
                }
                _ => batch.push((tag, body)),
            }
        }
    }

    fn to_client(&self, bytes: &[u8]) -> io::Result<()> {
        self.client.lock().map_err(|_| io::Error::other("the client connection broke"))?.write_all(bytes)
    }

    /// The governed views a piece of SQL names, by their names or their functions'.
    fn named(&self, sql: &str) -> BTreeSet<usize> {
        let lower = sql.to_lowercase();
        let mut found = BTreeSet::new();
        for (at, view) in self.views.iter().enumerate() {
            for name in [view.name.to_lowercase(), SandboxView::function(at)] {
                let mut from = 0;
                while let Some(i) = lower[from..].find(&name) {
                    let start = from + i;
                    let end = start + name.len();
                    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
                    if !word(lower[..start].chars().last()) && !word(lower[end..].chars().next()) {
                        found.insert(at);
                    }
                    from = end;
                }
            }
        }
        found
    }

    fn flush(&mut self, batch: Vec<Message>) -> Result<(), Box<dyn Error>> {
        // What runs in this batch: a simple query, or a statement prepared now or earlier that's bound to run. Preparing
        // one runs nothing, so a view is read only for a batch that runs it.
        let mut sqls: Vec<String> = Vec::new();
        for (tag, body) in &batch {
            match tag {
                b'Q' => sqls.push(until_nul(body).0.to_string()),
                b'P' => {
                    let (statement, rest) = until_nul(body);
                    self.statements.insert(statement.to_string(), until_nul(rest).0.to_string());
                }
                b'B' => {
                    let statement = until_nul(until_nul(body).1).0;
                    if let Some(sql) = self.statements.get(statement) {
                        sqls.push(sql.clone());
                    }
                }
                b'C' if body.first() == Some(&b'S') => {
                    self.statements.remove(until_nul(&body[1..]).0);
                }
                _ => {}
            }
        }
        for sql in &sqls {
            if touches_timeout(sql) {
                return self.refuse(
                    &batch,
                    Refused {
                        code: "forbidden".to_string(),
                        message: "The sandbox's statement timeout can't be changed or reset by a client.".to_string(),
                        fix: "Run the query without changing statement_timeout.".to_string(),
                    },
                );
            }
        }
        let mut named: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
        for sql in &sqls {
            for at in self.named(sql) {
                named.entry(at).or_default().push(sql);
            }
        }
        if !named.is_empty() || !self.loaded.is_empty() {
            match self.prepare_for(&sqls, named.keys().copied().collect()) {
                Ok(()) => {}
                Err(refused) => return self.refuse(&batch, refused),
            }
        }
        let syncs = batch.iter().filter(|(tag, _)| matches!(tag, b'Q' | b'S' | b'F')).count();
        let mut out = Vec::new();
        for (tag, body) in &batch {
            out.extend(message(*tag, body));
        }
        if let Ok(mut state) = self.shared.state.lock() {
            state.pending += syncs;
        }
        self.extended = match batch.last().map(|(tag, _)| *tag) {
            Some(b'S') | Some(b'Q') | Some(b'F') => false,
            _ => self.extended || batch.iter().any(|(tag, _)| matches!(tag, b'P' | b'B' | b'D' | b'E' | b'C')),
        };
        self.backend.write_all(&out)?;
        Ok(())
    }

    /// Answers a batch the client sent with a refusal, without passing it on.
    fn refuse(&mut self, batch: &[Message], refused: Refused) -> Result<(), Box<dyn Error>> {
        let status = self.shared.state.lock().map(|s| s.status).unwrap_or(b'I');
        let mut out = error_response(sqlstate(&refused.code), &refused.message, &refused.fix);
        if matches!(batch.last().map(|(tag, _)| *tag), Some(b'S') | Some(b'Q') | Some(b'F')) {
            out.extend(message(b'Z', &[status]));
        } else {
            self.discarding = true;
        }
        self.to_client(&out)?;
        Ok(())
    }

    /// Waits until the sandbox has answered everything the client sent, so Sepia can talk to it. False if it can't now:
    /// part of an extended query is waiting there, or its transaction has failed and would take nothing.
    fn wait_idle(&mut self) -> bool {
        if self.extended {
            return false;
        }
        let Ok(mut state) = self.shared.state.lock() else { return false };
        while state.pending > 0 && !state.closed {
            state = match self.shared.ready.wait(state) {
                Ok(state) => state,
                Err(_) => return false,
            };
        }
        if state.closed || state.status == b'E' {
            return false;
        }
        state.injecting = true;
        true
    }

    fn done_injecting(&self) {
        if let Ok(mut state) = self.shared.state.lock() {
            state.injecting = false;
        }
    }

    /// Sends SQL of Sepia's own to the sandbox and gathers what comes back, up to its `ReadyForQuery`.
    fn inject(&mut self, sql: &str) -> Result<Vec<Message>, Box<dyn Error>> {
        self.backend.write_all(&message(b'Q', &cstr(sql)))?;
        self.collect()
    }

    fn collect(&mut self) -> Result<Vec<Message>, Box<dyn Error>> {
        let from = self.from_backend.as_ref().ok_or("the relay isn't running")?;
        let mut got = Vec::new();
        loop {
            let (tag, body) = from.recv_timeout(SANDBOX_WAIT)?;
            let end = tag == b'Z';
            got.push((tag, body));
            if end {
                return Ok(got);
            }
        }
    }

    fn failed(got: &[Message]) -> bool {
        got.iter().any(|(tag, _)| *tag == b'E')
    }

    /// Drops the rows of the last query, then reads the views this batch uses through the guard and loads them.
    fn prepare_for(&mut self, sqls: &[String], named: BTreeSet<usize>) -> Result<(), Refused> {
        let cant = || Refused {
            code: "cant_load".into(),
            message: "Sepia couldn't read the governed views this query uses, so it isn't run.".into(),
            fix: "Send it on its own, outside a failed transaction, with a Sync after it.".into(),
        };
        if !self.wait_idle() {
            // The sandbox can't take Sepia's SQL now. A view this batch uses fails closed in the sandbox itself.
            return Ok(());
        }
        let result = self.load(sqls, named).map_err(|e| match e {
            Loading::Refused(refused) => refused,
            Loading::Broken(why) => {
                // Sepia's own words and the connection's, which quote nothing stored.
                eprintln!("sepia: a governed view couldn't be loaded into a SQL session: {why}");
                cant()
            }
        });
        self.done_injecting();
        result
    }

    fn load(&mut self, sqls: &[String], mut named: BTreeSet<usize>) -> Result<(), Loading> {
        let in_transaction = self.shared.state.lock().map(|s| s.status == b'T').unwrap_or(false);
        if !self.loaded.is_empty() {
            let tables: Vec<String> = self.loaded.iter().map(|at| format!("pg_temp.{}", SandboxView::rows_table(*at))).collect();
            self.inject(&format!("DROP TABLE IF EXISTS {}", tables.join(", ")))?;
            self.loaded.clear();
        }
        if named.is_empty() {
            return Ok(());
        }
        // `EXPLAIN` says exactly which views a statement reads, so a query that only names one, such as a catalog query
        // looking for it, doesn't read it. If it can't say, as for several statements at once, every view named is read.
        let mut used = BTreeSet::new();
        let mut sure = true;
        for sql in sqls {
            if self.named(sql).is_empty() {
                continue;
            }
            match self.explain(sql, in_transaction)? {
                Some(found) => used.extend(found),
                None => sure = false,
            }
        }
        if sure {
            named = named.intersection(&used).copied().collect();
        }
        for at in named {
            self.load_view(at, in_transaction)?;
        }
        Ok(())
    }

    /// The views a statement reads, from its plan, or `None` if it has no plan to show.
    fn explain(&mut self, sql: &str, in_transaction: bool) -> Result<Option<BTreeSet<usize>>, Loading> {
        // It goes as an extended query, which takes exactly one statement, so nothing the client wrote after its first
        // statement can run here. Several statements at once fail, and then every view they name is read.
        let statement = format!("EXPLAIN (GENERIC_PLAN, FORMAT JSON) {sql}");
        if in_transaction {
            self.inject("SAVEPOINT sepia_explain")?;
        }
        let got = self.probe(&statement);
        // Whatever happened, the probe's statement and portal go, so the next probe can use the name.
        let mut close = Vec::new();
        for kind in [b'P', b'S'] {
            let mut body = vec![kind];
            body.extend(cstr("sepia_probe"));
            close.extend(message(b'C', &body));
        }
        close.extend(message(b'S', &[]));
        self.backend.write_all(&close).map_err(|e| Loading::Broken(e.to_string()))?;
        self.collect()?;
        let got = got?;
        if in_transaction {
            if Self::failed(&got) {
                self.inject("ROLLBACK TO SAVEPOINT sepia_explain; RELEASE SAVEPOINT sepia_explain")?;
            } else {
                self.inject("RELEASE SAVEPOINT sepia_explain")?;
            }
        }
        if Self::failed(&got) {
            return Ok(None);
        }
        let mut found = BTreeSet::new();
        for (tag, body) in &got {
            if *tag != b'D' || body.len() < 6 {
                continue;
            }
            let length = i32::from_be_bytes([body[2], body[3], body[4], body[5]]);
            let Some(text) = body.get(6..6 + length.max(0) as usize) else { continue };
            let Ok(plan) = serde_json::from_slice::<Value>(text) else { continue };
            let mut names = Vec::new();
            functions_in(&plan, &mut names);
            for name in names {
                if let Some(at) = name.strip_prefix("sepia_view_").and_then(|n| n.parse::<usize>().ok()) {
                    found.insert(at);
                }
            }
        }
        Ok(Some(found))
    }

    /// Runs `statement` if it's exactly one statement, which preparing it as `sepia_probe` shows, since a prepared
    /// statement can't hold more. It runs as a simple query, which takes `$1` and the like with `GENERIC_PLAN`, and no
    /// value is given for them, so the plan is the one for any value. What comes back ends with an error if either
    /// step failed.
    fn probe(&mut self, statement: &str) -> Result<Vec<Message>, Loading> {
        let mut parse = cstr("sepia_probe");
        parse.extend(cstr(statement));
        parse.extend_from_slice(&0i16.to_be_bytes());
        let mut first = message(b'P', &parse);
        first.extend(message(b'S', &[]));
        self.backend.write_all(&first).map_err(|e| Loading::Broken(e.to_string()))?;
        let prepared = self.collect()?;
        if Self::failed(&prepared) {
            return Ok(prepared);
        }
        Ok(self.inject(statement)?)
    }

    /// Reads one view through the guard as the account, and loads its rows into this session.
    fn load_view(&mut self, at: usize, in_transaction: bool) -> Result<(), Loading> {
        let view = self.views[at].clone();
        let rows = SandboxView::rows_table(at);
        let columns: Vec<String> = view.columns.iter().map(|(column, ty)| format!("{} {ty}", quote(column))).collect();
        let savepoint = if in_transaction { "SAVEPOINT sepia_load; " } else { "" };
        let sql = format!("{savepoint}DROP TABLE IF EXISTS pg_temp.{rows}; CREATE TEMP TABLE {rows} ({}); COPY pg_temp.{rows} FROM STDIN", columns.join(", "));
        self.backend.write_all(&message(b'Q', &cstr(&sql))).map_err(|e| Loading::Broken(e.to_string()))?;
        // What comes back up to `CopyInResponse`, or an error and `ReadyForQuery`.
        let from = self.from_backend.as_ref().ok_or(Loading::Broken("the relay isn't running".into()))?;
        let mut got = Vec::new();
        loop {
            let (tag, body) = from.recv_timeout(SANDBOX_WAIT).map_err(|e| Loading::Broken(e.to_string()))?;
            match tag {
                b'G' => break,
                b'Z' => {
                    got.push((tag, body));
                    if in_transaction {
                        self.inject("ROLLBACK TO SAVEPOINT sepia_load; RELEASE SAVEPOINT sepia_load")?;
                    }
                    return Err(Loading::Broken("the sandbox wouldn't take the rows".into()));
                }
                _ => got.push((tag, body)),
            }
        }
        let args = json!({ "name": view.name, "columns": view.columns.iter().map(|(c, _)| c.clone()).collect::<Vec<_>>() });
        let answer = {
            let backend = &mut self.backend;
            let mut sink = |piece: &[u8]| backend.write_all(&message(b'd', piece));
            match self.engine.authenticate(&self.secret) {
                Ok(actor) => self.engine.call_copy(&actor, "view", &args, &mut sink),
                Err(_) => self.engine.call_with_token(&self.secret, "view", &args),
            }
        };
        if let Some(code) = answer.get("error").and_then(Value::as_str) {
            self.backend.write_all(&message(b'f', &cstr("Sepia refused this read."))).map_err(|e| Loading::Broken(e.to_string()))?;
            self.collect()?;
            if in_transaction {
                self.inject("ROLLBACK TO SAVEPOINT sepia_load; RELEASE SAVEPOINT sepia_load")?;
            }
            return Err(Loading::Refused(Refused {
                code: code.to_string(),
                message: answer["message"].as_str().unwrap_or("Sepia refused this read.").to_string(),
                fix: answer["fix"].as_str().unwrap_or("").to_string(),
            }));
        }
        self.backend.write_all(&message(b'c', &[])).map_err(|e| Loading::Broken(e.to_string()))?;
        let got = self.collect()?;
        if Self::failed(&got) {
            if in_transaction {
                self.inject("ROLLBACK TO SAVEPOINT sepia_load; RELEASE SAVEPOINT sepia_load")?;
            }
            return Err(Loading::Broken("the sandbox wouldn't take the rows".into()));
        }
        if in_transaction {
            self.inject("RELEASE SAVEPOINT sepia_load")?;
        }
        self.loaded.insert(at);
        Ok(())
    }
}

enum Loading {
    Refused(Refused),
    Broken(String),
}

impl From<Box<dyn Error>> for Loading {
    fn from(e: Box<dyn Error>) -> Self {
        Loading::Broken(e.to_string())
    }
}

/// Every function a plan calls, by name.
fn functions_in(plan: &Value, out: &mut Vec<String>) {
    match plan {
        Value::Object(map) => {
            for (key, value) in map {
                if key == "Function Name"
                    && let Some(name) = value.as_str()
                {
                    out.push(name.to_string());
                }
                functions_in(value, out);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| functions_in(item, out)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::touches_timeout;

    #[test]
    fn a_client_cant_change_or_reset_the_sandboxs_timeout() {
        for sql in [
            "SET statement_timeout = 0",
            "set local STATEMENT_TIMEOUT to '1h'",
            "SET \"statement_timeout\" = 0",
            "SELECT set_config('statement_timeout', '0', false)",
            "RESET ALL",
            "reset statement_timeout",
            "SELECT 1; SET statement_timeout = 0",
            "/* a note */ SET statement_timeout = 0",
            "ALTER ROLE bi SET statement_timeout = 0",
            "UPDATE pg_settings SET setting = '0' WHERE name = 'statement_timeout'",
            "DO $$ BEGIN EXECUTE 'SET statement_timeout = 0'; END $$",
        ] {
            assert!(touches_timeout(sql), "{sql}");
        }
    }

    #[test]
    fn reading_it_or_the_name_in_data_or_a_comment_isnt_a_change() {
        for sql in [
            "SELECT * FROM \"Invoice\"",
            "SELECT 'statement_timeout' AS word",
            "SELECT 'it''s statement_timeout' AS word",
            "SELECT 1 -- statement_timeout
",
            "SELECT 1 /* RESET ALL /* nested */ statement_timeout */",
            "SELECT reset_count FROM \"Part\"",
            "SHOW statement_timeout",
            "SELECT current_setting('statement_timeout')",
            "SELECT name, setting FROM pg_settings",
        ] {
            assert!(!touches_timeout(sql), "{sql}");
        }
    }
}
