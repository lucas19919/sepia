//! An agent's known world: the types it has discovered, kept between its runs, so a standing agent
//! starts where it left off instead of learning the firm again. Its next run starts with each one's tools (see
//! `toolset`), and a type it hasn't used in its last `FORGET_AFTER_RUNS` runs drops out, until it discovers it again.
//!
//! What's kept is only type names, and when and in which session each was discovered and last used, in
//! `sepia.known_types`. It's read again at the clearance the reader holds now, every time: a type the agent discovered
//! and can't read any more drops out of its next run at once, and a person reading an agent's known world sees only the
//! types they may read. Only Sepia's own agents keep one, from their real runs: a preview, the copilot and a client over
//! MCP learn afresh each time.

use crate::actors::Actor;
use crate::engine::Engine;

/// How many of an agent's runs can pass without it using a type before the type drops out of its known world.
pub const FORGET_AFTER_RUNS: i64 = 10;

/// One type an agent has discovered.
#[derive(Clone, Debug, PartialEq)]
pub struct Known {
    pub ty: String,
    pub discovered_at: String,
    pub last_used_at: String,
    pub uses: i32,
    /// How many of its runs have started since the one it last used the type in.
    pub runs_since: i64,
    /// It hasn't used the type in its last `FORGET_AFTER_RUNS` runs, so its next run starts without the type's tools.
    pub dropped: bool,
}

/// The session an actor is acting through, if it's one.
pub fn session_of(actor: &Actor) -> Option<i64> {
    actor.via.as_deref()?.strip_prefix("session:")?.parse().ok()
}

/// An agent's known world, as `reader` may read it now: every type the agent discovered that the reader may read,
/// oldest discovery first. The runs counted since a type was last used leave out the session the reader acts through,
/// so a run in progress sees its world as it started.
pub fn world(engine: &mut Engine<'_>, agent: &str, reader: &Actor) -> Vec<Known> {
    let current = session_of(reader);
    let rows = engine.client.query(
        "SELECT k.type, k.discovered_at::text, k.last_used_at::text, k.uses,
                (SELECT count(*) FROM sepia.sessions s WHERE s.actor_id = k.actor_id AND s.kind = 'agent' AND NOT s.preview
                   AND s.id > COALESCE(k.last_used_in, 0) AND s.id IS DISTINCT FROM $2)
         FROM sepia.known_types k WHERE k.actor_id = $1 ORDER BY k.discovered_at, k.type",
        &[&agent, &current],
    );
    let Ok(rows) = rows else { return Vec::new() };
    rows.iter()
        .map(|r| {
            let runs_since: i64 = r.get(4);
            Known { ty: r.get(0), discovered_at: r.get(1), last_used_at: r.get(2), uses: r.get(3), runs_since, dropped: runs_since >= FORGET_AFTER_RUNS }
        })
        .filter(|k| engine.can_read_type(reader, &k.ty))
        .collect()
}

/// The types an agent's run starts knowing: those it has used within its last `FORGET_AFTER_RUNS` runs and may read at
/// the clearance the run holds now.
pub fn starting(engine: &mut Engine<'_>, actor: &Actor) -> Vec<String> {
    world(engine, &actor.id, actor).into_iter().filter(|k| !k.dropped).map(|k| k.ty).collect()
}

/// Puts on the record that an agent used these types in a session: the first time is when it discovered each one. A
/// failure to keep it costs the agent only a rediscovery, so it never stops the run.
pub fn used(engine: &mut Engine<'_>, agent: &str, session: i64, types: &[String]) {
    for ty in types {
        let _ = engine.client.execute(
            "INSERT INTO sepia.known_types (actor_id, type, discovered_in, last_used_in, uses) VALUES ($1, $2, $3, $3, 1)
             ON CONFLICT (actor_id, type) DO UPDATE SET last_used_at = now(), last_used_in = $3, uses = sepia.known_types.uses + 1",
            &[&agent, ty, &session],
        );
    }
}
