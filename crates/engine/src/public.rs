//! Who a person outside is to Sepia. A signing link or a request form opens one page and nothing else,
//! so whoever opens it acts as the link or the form itself: an actor of kind `public`, cleared for exactly what that
//! page needs, which `Engine::call` lets call only the public tools, each of which reads only its own record or form
//! (`tools::public_links`). Every one of its calls goes through the guard and onto the audit log like anyone's, never
//! with the link's secret: the secret is looked up here, by its hash, before the call, and the call names the link.
//!
//! A secret that's no link's is logged as `anonymous`, without the secret, and opens the same page as an expired or
//! revoked one, which names nothing. A link or form also stops once whoever made it may no longer see what it shows, as
//! an embed does. Every public page is rate-limited by where it's asked from, and by the page (`Limiter`).

use crate::actors::Actor;
use sepia_ontology::check::Need;
use sepia_ontology::model::Ontology;
use std::collections::{BTreeMap, VecDeque};
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The kind of actor a link or a request form is.
pub const PUBLIC: &str = "public";

/// The tools a public actor may call, and that nobody else may.
pub const TOOLS: [&str; 7] = ["public_page", "public_document", "public_send_code", "public_confirm", "public_sign", "public_form", "public_request"];

/// The actor a signing link reads as, from its secret, if it's a link's: cleared for the level and compartments its
/// page needs, and nothing else. Whether it still opens anything is for its tools to say, so a revoked or expired one
/// is on the audit log as itself. A link whose maker has left, or may no longer see what it shows, is no link.
pub fn link_reader(client: &mut postgres::Client, ont: &Ontology, secret: &str) -> Option<Actor> {
    if !sepia_gateway::links::is_a_secret(secret) {
        return None;
    }
    let row = client.query_opt("SELECT id, level, compartments, made_by FROM sepia.public_links WHERE token_hash = $1", &[&sepia_gateway::links::secret_hash(secret)]).ok().flatten()?;
    let id: i64 = row.get(0);
    let reader = reader(format!("link:{id}"), row.get(1), row.get(2));
    maker_covers(client, ont, row.get(3), &reader.clearance).then_some(reader)
}

/// The actor a request form reads as, from its address, while it's on: cleared for what its action needs to run. A form
/// turned on by someone who has left, or may no longer run its action, is off until someone who may turns it on again.
pub fn form_reader(client: &mut postgres::Client, ont: &Ontology, slug: &str) -> Option<Actor> {
    if slug.is_empty() || slug.len() > 64 || !slug.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let row = client.query_opt("SELECT id, level, compartments, turned_on_by FROM sepia.public_forms WHERE slug = $1 AND turned_off_at IS NULL", &[&slug]).ok().flatten()?;
    let id: i64 = row.get(0);
    let reader = reader(format!("form:{id}"), row.get(1), row.get(2));
    maker_covers(client, ont, row.get(3), &reader.clearance).then_some(reader)
}

/// Whether the person who made a link or turned a form on still has an account, cleared now for all it needs. If the
/// store can't say, they don't.
pub fn maker_covers(client: &mut postgres::Client, ont: &Ontology, maker: &str, need: &Need) -> bool {
    crate::actors::current(client, ont, maker).is_ok_and(|maker| maker.clearance.covers(need))
}

fn reader(id: String, level: i32, compartments: Vec<String>) -> Actor {
    Actor { id, kind: PUBLIC.to_string(), works_for: None, via: None, clearance: Need { level: level.max(0) as usize, compartments: compartments.into_iter().collect() } }
}

/// How many public requests one address may make in a minute, and how many one link or form takes from everyone.
pub const PER_ADDRESS: usize = 30;
pub const PER_PAGE: usize = 300;
const WINDOW: Duration = Duration::from_secs(60);
/// How many addresses and pages are remembered before the quiet ones are forgotten.
const REMEMBERED: usize = 10_000;

/// What counts as one address for a limit: an IPv4 address, or the /64 an IPv6 one is in, since whoever has one has all
/// of its 2^64 addresses. Anything else, such as `unknown`, is itself.
pub fn neighbourhood(address: &str) -> String {
    let bare = address.trim().trim_start_matches('[').split([']', '%']).next().unwrap_or_default();
    match bare.parse::<IpAddr>().map(|ip| ip.to_canonical()) {
        Ok(IpAddr::V4(ip)) => ip.to_string(),
        Ok(IpAddr::V6(ip)) => {
            let s = ip.segments();
            format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
        }
        Err(_) => address.to_string(),
    }
}

/// Holds back an address that asks too often, and a link or form too many ask for at once, so the public pages can't be
/// used to guess links or flood the outbox with codes. Each page has a count of its own, so a flood on one leaves the
/// others open. Kept in memory: a restart forgets it, and a link's own limits, on codes and wrong tries, are kept with
/// the link.
pub struct Limiter {
    seen: Mutex<BTreeMap<String, VecDeque<Instant>>>,
    per_address: usize,
    per_page: usize,
}

impl Limiter {
    pub const fn new(per_address: usize, per_page: usize) -> Self {
        Limiter { seen: Mutex::new(BTreeMap::new()), per_address, per_page }
    }

    /// Whether this address may ask now, counting it if so. It's asked first, before anything is looked up.
    pub fn allow(&self, address: &str) -> bool {
        self.count(format!("from {}", neighbourhood(address)), self.per_address, Instant::now())
    }

    /// Whether this link or form, by its reader's id, may be asked for now, counting it if so.
    pub fn allow_page(&self, page: &str) -> bool {
        self.count(format!("page {page}"), self.per_page, Instant::now())
    }

    fn count(&self, who: String, most: usize, now: Instant) -> bool {
        let mut seen = self.seen.lock().unwrap_or_else(|p| p.into_inner());
        // Those that went quiet are forgotten, so the map stays as small as the last minute's.
        if seen.len() > REMEMBERED {
            seen.retain(|_, q| q.back().is_some_and(|t| now.duration_since(*t) < WINDOW));
        }
        let mine = seen.entry(who).or_default();
        while mine.front().is_some_and(|t| now.duration_since(*t) >= WINDOW) {
            mine.pop_front();
        }
        if mine.len() >= most {
            return false;
        }
        mine.push_back(now);
        true
    }
}

/// The one limiter every server thread shares.
pub static LIMITER: Limiter = Limiter::new(PER_ADDRESS, PER_PAGE);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_that_asks_too_often_is_held_back_and_others_are_not() {
        let limiter = Limiter::new(3, 5);
        assert!((0..3).all(|_| limiter.allow("192.0.2.1")));
        assert!(!limiter.allow("192.0.2.1"), "a fourth in the minute is held back");
        assert!(limiter.allow("192.0.2.2"), "another address isn't");
        let now = Instant::now();
        assert!((0..3).all(|_| limiter.count("a".to_string(), 3, now)) && !limiter.count("a".to_string(), 3, now));
        assert!(limiter.count("a".to_string(), 3, now + WINDOW), "a minute later it may ask again");
    }

    #[test]
    fn a_flood_on_one_page_leaves_the_others_open() {
        let limiter = Limiter::new(3, 5);
        assert!((0..5).all(|_| limiter.allow_page("form:1")));
        assert!(!limiter.allow_page("form:1"), "a sixth in the minute is held back");
        assert!(limiter.allow_page("link:1") && limiter.allow_page("form:2"));
    }

    #[test]
    fn an_ipv6_address_counts_with_the_64_it_is_in() {
        assert_eq!(neighbourhood("2001:db8:1:2:3:4:5:6"), "2001:db8:1:2::/64");
        assert_eq!(neighbourhood("[2001:db8:1:2::9]"), neighbourhood("2001:db8:1:2:ffff::1"));
        assert_ne!(neighbourhood("2001:db8:1:3::9"), neighbourhood("2001:db8:1:2::9"));
        assert_eq!(neighbourhood("::ffff:192.0.2.1"), "192.0.2.1", "an IPv4 address written as IPv6 is itself");
        assert_eq!(neighbourhood("192.0.2.1"), "192.0.2.1");
        assert_eq!(neighbourhood("unknown"), "unknown");
    }
}
