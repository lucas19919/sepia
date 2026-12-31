//! An agent's known world: the types it has discovered, kept between its runs. Only type names and when each was used
//! are kept, and they're read at the reader's clearance each time, so a type the agent can't read any more drops out at
//! once.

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
fn session_of(actor: &Actor) -> Option<i64> {
    actor.via.as_deref()?.strip_prefix("session:")?.parse().ok()
}

/// An agent's known world, as `reader` may read it now: every type the agent discovered that the reader may read,
/// oldest discovery first. The runs counted since a type was last used leave out the session the reader acts through,
/// so a run in progress sees its world as it started.
pub fn world(engine: &mut Engine<'_>, agent: &str, reader: &Actor) -> Vec<Known> {
    let current = session_of(reader);
    let rows = engine.client.query(
        "SELECT kv.key, kv.value->>'discovered_at', kv.value->>'last_used_at', COALESCE((kv.value->>'uses')::int, 0),
                (SELECT count(*) FROM sepia.sessions s WHERE s.actor_id = a.id AND s.kind = 'agent' AND NOT s.preview
                   AND s.id > COALESCE((kv.value->>'last_used_in')::bigint, 0) AND s.id IS DISTINCT FROM $2)
         FROM sepia.actors a, jsonb_each(COALESCE(a.prefs->'known_types', '{}'::jsonb)) AS kv(key, value)
         WHERE a.id = $1 ORDER BY (kv.value->>'discovered_at')::timestamptz, kv.key",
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
            "UPDATE sepia.actors SET prefs = jsonb_set(
               jsonb_set(prefs, '{known_types}', COALESCE(prefs->'known_types', '{}'::jsonb)),
               ARRAY['known_types', $2],
               jsonb_build_object(
                 'discovered_at', COALESCE(prefs->'known_types'->$2->>'discovered_at', now()::text),
                 'discovered_in', COALESCE((prefs->'known_types'->$2->>'discovered_in')::bigint, $3),
                 'last_used_at', now()::text,
                 'last_used_in', $3,
                 'uses', COALESCE((prefs->'known_types'->$2->>'uses')::int, 0) + 1
               )
             ) WHERE id = $1",
            &[&agent, ty, &session],
        );
    }
}
