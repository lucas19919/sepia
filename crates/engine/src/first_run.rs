//! The first admin. A new install has nobody who may manage it, so whoever started Sepia makes the
//! first admin in the browser, with a one-time code the server prints to its log.
//!
//! - Only the code's SHA-256 is kept, in `sepia.first_admin_codes`. The code is in no response, error or audit row.
//! - It works once, for `CODE_MINUTES`, and only while nobody may manage Sepia. Once someone may, making a first admin
//!   is refused whatever code is given, and that's checked before the code is, so a refusal says nothing about it.
//! - A newer code ends the ones before it. The server makes one as it starts, and another when the last one ends.
//! - Every wrong code is refused in the same words. After every `MOST_WRONG` wrong ones, tries against that code wait
//!   `WAIT_MINUTES`, and the right code waits too.
//! - The admin is a person cleared for everything in the live model, so they may manage, and their password follows
//!   the rules every password does.
//! - Every try is on the record, with the name it gave and never the code or the password.

use crate::actors;
use crate::engine::Engine;
use postgres::GenericClient;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// How long a code works.
pub const CODE_MINUTES: i32 = 60;
/// How many wrong codes before tries wait.
pub const MOST_WRONG: i32 = 5;
/// How long they wait.
pub const WAIT_MINUTES: i32 = 15;

/// The letters a code is made of: no 0, O, 1 or I, so it can't be misread off a log.
const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
/// Sixteen of them, 80 bits.
const LETTERS: usize = 16;

/// The same refusal for every wrong code, whatever was wrong with it, so it says what to do about one that ran out too.
pub const WRONG: &str = "That code isn't right, or it ran out. Use the newest one in Sepia's log.";

/// A refusal: a code for the screen, and what to tell the person.
#[derive(Debug)]
pub struct Refused {
    pub code: &'static str,
    pub message: String,
}

impl Refused {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }

    pub fn to_json(&self) -> Value {
        json!({ "error": self.code, "message": self.message })
    }
}

fn store_failed(_: postgres::Error) -> Refused {
    Refused::new("store_unavailable", "Sepia couldn't reach its store, so nothing was made. Try again in a minute. If it goes on, check the store is running.")
}

fn hash(code: &str) -> String {
    Sha256::digest(code.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// A code as typed, without the dashes, spaces or case it may have been typed with.
fn normalised(code: &str) -> String {
    code.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect()
}

/// Two hashes compared in the same time whatever they hold.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// Whether someone may manage Sepia already: an enabled person cleared for everything the live model has, the same
/// test `manager::may_manage` makes.
pub fn has_admin<C: GenericClient>(client: &mut C, levels: &[String], compartments: &[String]) -> Result<bool, postgres::Error> {
    let Some(top) = levels.last() else { return Ok(false) };
    let compartments = compartments.to_vec();
    Ok(client
        .query_opt(
            "SELECT 1 FROM sepia.actors WHERE kind = 'person' AND disabled_at IS NULL AND level = $1 AND compartments @> $2
               AND (model_limit IS NULL OR model_limit = $1) LIMIT 1",
            &[top, &compartments],
        )?
        .is_some())
}

/// Whether the first admin can be made here now: nobody may manage Sepia yet. This is all the sign-in screen is told.
pub fn open(engine: &mut Engine<'_>) -> Result<bool, postgres::Error> {
    let ontology = &engine.compiled.ontology;
    Ok(!has_admin(&mut engine.client, &ontology.levels, &ontology.compartments)?)
}

/// Makes a new code, which ends any before it, and returns it to be printed, if nobody may manage Sepia yet. Only its
/// hash is kept.
pub fn new_code(engine: &mut Engine<'_>) -> Result<Option<String>, Box<dyn std::error::Error>> {
    if !open(engine)? {
        return Ok(None);
    }
    let mut bytes = [0u8; LETTERS];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    // 256 is a multiple of the alphabet's 32 letters, so each letter is as likely as any other.
    let code: String = bytes.iter().map(|b| ALPHABET[*b as usize % ALPHABET.len()] as char).collect();
    let mut txn = engine.client.transaction()?;
    txn.execute("UPDATE sepia.first_admin_codes SET ends_at = now() WHERE used_at IS NULL AND ends_at > now()", &[])?;
    txn.execute(
        &format!("INSERT INTO sepia.first_admin_codes (code_hash, ends_at) VALUES ($1, now() + interval '{CODE_MINUTES} minutes')"),
        &[&hash(&code)],
    )?;
    txn.commit()?;
    Ok(Some(code))
}

/// A code made for a log, in groups of four so it's easy to read and type.
pub fn shown(code: &str) -> String {
    code.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).to_string()).collect::<Vec<_>>().join("-")
}

/// What the server prints with a new code. It's the only place the code ever appears. `at` is the address people
/// reach Sepia at, when it's known (`SEPIA_PUBLIC_URL`, which compose.yaml sets), so the log says where to open it.
pub fn announcement(code: &str, at: Option<&str>) -> String {
    let open = at.map_or_else(|| "Open it in a browser".to_string(), |url| format!("Open {url} in a browser"));
    format!(
        "sepia: nobody can manage Sepia yet. {open} and make the first admin with this code. It works once, for {CODE_MINUTES} minutes, and a new one is printed here when it ends:\n\n    {}\n",
        shown(code)
    )
}

/// Makes a new code if nobody may manage Sepia and no code works now, as when the last one ended. Says the new code.
pub fn renew(engine: &mut Engine<'_>) -> Result<Option<String>, Box<dyn std::error::Error>> {
    let live = engine.client.query_opt("SELECT 1 FROM sepia.first_admin_codes WHERE used_at IS NULL AND ends_at > now()", &[])?;
    if live.is_some() {
        return Ok(None);
    }
    new_code(engine)
}

/// Puts a try on the record: who it made, if it made anyone, the name it gave, and how it went. Never the code or the
/// password.
fn audit(engine: &mut Engine<'_>, made: Option<&str>, name: &str, outcome: &str) {
    let ontology = &engine.compiled.ontology;
    let (actor, level, compartments) = match made {
        Some(id) => (id.to_string(), ontology.levels.len().saturating_sub(1) as i32, ontology.compartments.clone()),
        None => ("anonymous".to_string(), 0, Vec::new()),
    };
    let args = json!({ "name": name });
    let version = engine.compiled.version.clone();
    let entry = crate::audit::Entry { actor_id: &actor, level, compartments: &compartments, model_version: &version, tool: "first_admin", args: &args, outcome, ..Default::default() };
    if let Err(e) = engine.audit(&entry) {
        eprintln!("sepia: a try at making the first admin couldn't be put on the record: {e}");
    }
}

/// Makes the first admin with a code from the log, and signs them in: it returns what their browser keeps in its
/// cookie. Refused once anyone may manage Sepia, whatever the code.
pub fn make_admin(engine: &mut Engine<'_>, code: &str, name: &str, password: &str) -> Result<String, Refused> {
    make_named_admin(engine, code, name, "", password)
}

/// [`make_admin`], with the admin's name as people read it, such as "Ida Berg", kept beside their sign-in name `name`.
/// An empty one keeps none, and the sign-in name is shown instead.
pub fn make_named_admin(engine: &mut Engine<'_>, code: &str, name: &str, full_name: &str, password: &str) -> Result<String, Refused> {
    let name = name.trim();
    let made = make(engine, code, name, full_name, password);
    audit(engine, made.as_ref().ok().map(|_| name), name, made.as_ref().map(|_| "ok").unwrap_or_else(|r| r.code));
    made?;
    actors::start_login(&mut engine.client, name).map_err(|_| Refused::new("not_signed_in", format!("{name} is the admin now, but couldn't be signed in. Sign in with the name and password just given.")))
}

fn already() -> Refused {
    Refused::new("already_set_up", "Sepia has an admin already, so there's no first admin to make. Sign in, or ask an admin for an account.")
}

fn make(engine: &mut Engine<'_>, code: &str, name: &str, full_name: &str, password: &str) -> Result<(), Refused> {
    let compiled = engine.compiled;
    let ontology = &compiled.ontology;
    if !open(engine).map_err(store_failed)? {
        return Err(already());
    }
    if !crate::settings::is_name(name) {
        return Err(Refused::new("not_valid", "A sign-in name is lowercase letters, digits, dots, dashes and underscores, starting with a letter."));
    }
    let full_name = crate::people::cleaned(full_name).map_err(|why| Refused::new("not_valid", why))?;
    // Hashed before anything is held, since hashing takes a moment on purpose.
    let hashed = actors::hashed_password(password).map_err(|why| Refused::new("not_valid", why))?;
    let mut txn = engine.client.transaction().map_err(store_failed)?;
    // The code that works now, held so two tries with it can't both make an admin: the second finds it used.
    let live = txn
        .query_opt(
            "SELECT id, code_hash, waits_until > now() FROM sepia.first_admin_codes WHERE used_at IS NULL AND ends_at > now() ORDER BY id DESC LIMIT 1 FOR UPDATE",
            &[],
        )
        .map_err(store_failed)?;
    let Some(live) = live else {
        return Err(Refused::new("wrong_code", WRONG));
    };
    let id: i64 = live.get(0);
    if live.get::<_, Option<bool>>(2) == Some(true) {
        return Err(Refused::new("waiting", format!("Too many wrong codes. Try again in {WAIT_MINUTES} minutes, or restart Sepia for a new code.")));
    }
    if !same(&live.get::<_, String>(1), &hash(&normalised(code))) {
        txn.execute(
            &format!(
                "UPDATE sepia.first_admin_codes SET wrong = wrong + 1,
                   waits_until = CASE WHEN (wrong + 1) % {MOST_WRONG} = 0 THEN now() + interval '{WAIT_MINUTES} minutes' ELSE waits_until END
                 WHERE id = $1"
            ),
            &[&id],
        )
        .map_err(store_failed)?;
        txn.commit().map_err(store_failed)?;
        return Err(Refused::new("wrong_code", WRONG));
    }
    // Someone may have been made an admin another way since this began.
    if has_admin(&mut txn, &ontology.levels, &ontology.compartments).map_err(store_failed)? {
        return Err(already());
    }
    let top = ontology.levels.last().cloned().unwrap_or_default();
    if let Err(e) = actors::add_in(&mut txn, ontology, name, "person", &top, &ontology.compartments, None) {
        return Err(match e.downcast_ref::<postgres::Error>() {
            Some(pg) if pg.code() == Some(&postgres::error::SqlState::UNIQUE_VIOLATION) => {
                Refused::new("not_valid", format!("There's already an account called `{name}`. Pick another sign-in name."))
            }
            Some(_) => Refused::new("store_unavailable", "Sepia couldn't make the account, so nothing was made. Try again in a minute."),
            // A name no account may have, said in plain words already.
            None => Refused::new("not_valid", e.to_string()),
        });
    }
    actors::keep_password_in(&mut txn, name, &hashed).map_err(store_failed)?;
    crate::people::keep_in(&mut txn, name, full_name.as_deref()).map_err(store_failed)?;
    txn.execute("UPDATE sepia.first_admin_codes SET used_at = now(), used_by = $2 WHERE id = $1", &[&id, &name]).map_err(store_failed)?;
    txn.commit().map_err(store_failed)?;
    Ok(())
}
