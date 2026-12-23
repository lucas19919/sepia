//! Who a person outside is to Sepia. A signing link or a request form opens one page and nothing else,
//! so whoever opens it acts as the link or the form itself: an actor of kind `public`, cleared for exactly what that
//! page needs, which `Engine::call` lets call only the public tools, each of which reads only its own record or form
//! (`tools::public_links`). Every one of its calls goes through the guard and onto the audit log like anyone's, never
//! with the link's secret: the secret is looked up here, by its hash, before the call, and the call names the link.
//!
//! A secret that's no link's is logged as `anonymous`, without the secret, and opens the same page as an expired or
//! revoked one, which names nothing. Every public address is rate-limited by where it's asked from (`Limiter`).

use crate::actors::Actor;
use sepia_ontology::check::Need;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The kind of actor a link or a request form is.
pub const PUBLIC: &str = "public";

/// The tools a public actor may call, and that nobody else may.
pub const TOOLS: [&str; 7] = ["public_page", "public_document", "public_send_code", "public_confirm", "public_sign", "public_form", "public_request"];

/// The actor a signing link reads as, from its secret, if it's a link's: cleared for the level and compartments its
/// page needs, and nothing else. Whether it still opens anything is for its tools to say, so a revoked or expired one
/// is on the audit log as itself.
pub fn link_reader(client: &mut postgres::Client, secret: &str) -> Option<Actor> {
    if !sepia_gateway::links::is_a_secret(secret) {
        return None;
    }
    let row = client.query_opt("SELECT id, level, compartments FROM sepia.public_links WHERE token_hash = $1", &[&sepia_gateway::links::secret_hash(secret)]).ok().flatten()?;
    let (id, level, compartments): (i64, i32, Vec<String>) = (row.get(0), row.get(1), row.get(2));
    Some(reader(format!("link:{id}"), level, compartments))
}

/// The actor a request form reads as, from its address, while it's on: cleared for what its action needs to run.
pub fn form_reader(client: &mut postgres::Client, slug: &str) -> Option<Actor> {
    if slug.is_empty() || slug.len() > 64 || !slug.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let row = client.query_opt("SELECT id, level, compartments FROM sepia.public_forms WHERE slug = $1 AND turned_off_at IS NULL", &[&slug]).ok().flatten()?;
    let (id, level, compartments): (i64, i32, Vec<String>) = (row.get(0), row.get(1), row.get(2));
    Some(reader(format!("form:{id}"), level, compartments))
}

fn reader(id: String, level: i32, compartments: Vec<String>) -> Actor {
    Actor { id, kind: PUBLIC.to_string(), works_for: None, via: None, clearance: Need { level: level.max(0) as usize, compartments: compartments.into_iter().collect() } }
}

/// How many public requests one address may make in a minute, and all addresses together.
pub const PER_ADDRESS: usize = 30;
pub const IN_ALL: usize = 600;
const WINDOW: Duration = Duration::from_secs(60);

/// Holds back an address that asks too often, and everyone when too many ask at once, so the public pages can't be
/// used to guess links or flood the outbox with codes. Kept in memory: a restart forgets it, and a link's own limits,
/// on codes and wrong tries, are kept with the link.
pub struct Limiter {
    seen: Mutex<(BTreeMap<String, VecDeque<Instant>>, VecDeque<Instant>)>,
    per_address: usize,
    in_all: usize,
}

impl Limiter {
    pub const fn new(per_address: usize, in_all: usize) -> Self {
        Limiter { seen: Mutex::new((BTreeMap::new(), VecDeque::new())), per_address, in_all }
    }

    /// Whether this address may ask now, counting it if so.
    pub fn allow(&self, address: &str) -> bool {
        self.allow_at(address, Instant::now())
    }

    fn allow_at(&self, address: &str, now: Instant) -> bool {
        let mut seen = self.seen.lock().unwrap_or_else(|p| p.into_inner());
        let (by_address, all) = &mut *seen;
        let fresh = |q: &mut VecDeque<Instant>| {
            while q.front().is_some_and(|t| now.duration_since(*t) >= WINDOW) {
                q.pop_front();
            }
        };
        fresh(all);
        if all.len() >= self.in_all {
            return false;
        }
        // Addresses that went quiet are forgotten, so the map stays as small as the last minute's.
        if by_address.len() > 10_000 {
            by_address.retain(|_, q| q.back().is_some_and(|t| now.duration_since(*t) < WINDOW));
        }
        let mine = by_address.entry(address.to_string()).or_default();
        fresh(mine);
        if mine.len() >= self.per_address {
            return false;
        }
        mine.push_back(now);
        all.push_back(now);
        true
    }
}

/// The one limiter every server thread shares.
pub static LIMITER: Limiter = Limiter::new(PER_ADDRESS, IN_ALL);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_that_asks_too_often_is_held_back_and_others_are_not() {
        let limiter = Limiter::new(3, 5);
        let now = Instant::now();
        assert!((0..3).all(|_| limiter.allow_at("a", now)));
        assert!(!limiter.allow_at("a", now), "a fourth in the minute is held back");
        assert!(limiter.allow_at("b", now) && limiter.allow_at("b", now));
        assert!(!limiter.allow_at("c", now), "five in all is the most");
        assert!(limiter.allow_at("a", now + WINDOW), "a minute later it may ask again");
    }
}
