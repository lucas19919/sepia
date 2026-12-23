//! Pings: an agent's question reaches the person asked where they are, and a mention, a watch firing
//! and a decision waiting past its due time reach each person where and as often as they chose in Settings. The tools
//! that ask, answer and choose are `tools::pings`; this is the round that sends.
//!
//! - **Questions.** Each new question goes to the person by direct message on the channel they're linked to, through
//!   the channel shape, so any carrier posts it the same way. It's read as them, capped at the carrier's ceiling: one
//!   they may not be shown there isn't posted, waits in Sepia's inbox, and nothing says it was held back. Someone
//!   linked to no channel finds it in the inbox.
//! - **Notices.** Each is found once, by its key, and read through the guard as its reader at the place it would go:
//!   their channel, capped at its ceiling, or email, capped at what the mail system may receive. One they can't read
//!   there is never written down, so nothing counts it. At once, it's posted straight away. In a digest, it waits for
//!   the day's digest, where it's read again as they may read it then.
//! - **Out once.** A channel's post goes through its carrier's send-once table, and an email through
//!   `sepia.mail_messages` and the outbox worker, each checked again against its reader before it goes. Every read
//!   is a call through `Engine::call`, in the audit log, as its reader.

use crate::actors::{self, Actor};
use crate::channels::posts::{self, Notice};
use crate::channels::{self, Carrier, Post, Reader, Setup};
use crate::engine::Engine;
use crate::mail;
use crate::tools::pings::choice;
use serde_json::{Value, json};

/// How many questions, and notices of each kind, one round looks at, so a round's cost is bounded.
const MOST_PER_ROUND: i64 = 500;
const OPEN_STATES: &str = "('open', 'in_progress', 'waiting')";

/// A notice found for one person.
struct Found {
    key: String,
    person: String,
    kind: &'static str,
    object: Option<String>,
    item: Option<i64>,
    comment: Option<i64>,
}

/// Where a notice goes.
enum Place<'c> {
    Channel(&'c dyn Carrier, String),
    Email(mail::Config, usize, String),
}

impl Place<'_> {
    fn name(&self) -> &str {
        match self {
            Place::Channel(..) => "channel",
            Place::Email(..) => "email",
        }
    }

    /// Whom a notice is read as here: the person, capped at what this place may receive.
    fn reader(&self, person: &Actor) -> Actor {
        match self {
            Place::Channel(carrier, _) => carrier.ceiling().cap(person),
            Place::Email(cfg, ceiling, _) => mail::capped(person, *ceiling, &cfg.compartments),
        }
    }

    fn setup(&self) -> Setup<'_> {
        match self {
            Place::Channel(carrier, _) => carrier.shape(),
            Place::Email(cfg, _, _) => Setup { through: "mail", app_url: &cfg.app_url, decide_here: false },
        }
    }

    fn digest_hour(&self) -> i64 {
        match self {
            Place::Channel(carrier, _) => carrier.digest_hour(),
            Place::Email(cfg, _, _) => cfg.digest_hour,
        }
    }

    /// Sends a post once, by its key. Returns whether it was new.
    fn send(&self, engine: &mut Engine<'_>, key: &str, person: &str, reader: &Actor, kind: &str, post: &Post) -> bool {
        match self {
            Place::Channel(carrier, to) => carrier.queue(engine, key, reader, to, kind, post),
            Place::Email(cfg, _, address) => {
                let level = reader.clearance.level as i32;
                let compartments: Vec<String> = reader.clearance.compartments.iter().cloned().collect();
                let body = format!("{}\n\nYou get this because of what you chose in Sepia's Settings, under Notifications. Change it there.\n", channels::plain_text(post));
                engine
                    .client
                    .execute(
                        "INSERT INTO sepia.mail_messages (key, person, address, system, kind, subject, body, level, compartments) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) ON CONFLICT (key) DO NOTHING",
                        &[&key, &person, &address, &cfg.system, &kind, &posts::cut(&post.summary, 200), &body, &level, &compartments],
                    )
                    .is_ok_and(|n| n == 1)
            }
        }
    }
}

/// Where a person wants a notice to go, if anywhere outside Sepia, and can be told there now.
fn place_for<'c>(engine: &mut Engine<'_>, carriers: &'c [Box<dyn Carrier>], person: &str, place: &str) -> Option<Place<'c>> {
    match place {
        "channel" => channels::carrier_for(engine, carriers, person).map(|(carrier, to)| Place::Channel(carrier, to)),
        "email" => {
            let cfg = mail::config(&mut engine.client)?;
            let ceiling = mail::ceiling(engine, &cfg.system)?;
            let address: String = engine.client.query_opt("SELECT address FROM sepia.mail_people WHERE person = $1", &[&person]).ok().flatten()?.get(0);
            Some(Place::Email(cfg, ceiling, address))
        }
        _ => None,
    }
}

/// A notice as its reader may read it now, at the place it goes. `None` if they can't.
fn render(engine: &mut Engine<'_>, setup: &Setup<'_>, reader: &Actor, found: &Found) -> Option<Post> {
    let me = Reader::Person(reader);
    match found.kind {
        "mention" => posts::mention(engine, setup, reader, found.comment?),
        "watch" => posts::work(engine, setup, &me, found.item?, Notice::Watch),
        _ => posts::work(engine, setup, &me, found.item?, Notice::PastDue),
    }
}

fn person(engine: &mut Engine<'_>, id: &str) -> Option<Actor> {
    actors::current(&mut engine.client, &engine.compiled.ontology, id).ok().filter(|a| a.kind == "person")
}

/// Sends each question not sent yet to the person asked, where they are. Returns how many were posted.
fn questions(engine: &mut Engine<'_>, carriers: &[Box<dyn Carrier>]) -> usize {
    let rows = engine
        .client
        .query("SELECT id, person FROM sepia.questions WHERE state = 'asked' AND delivered_at IS NULL ORDER BY id LIMIT $1", &[&MOST_PER_ROUND])
        .unwrap_or_default();
    let mut posted = 0;
    for row in rows {
        let (id, asked): (i64, String) = (row.get(0), row.get(1));
        let mut place = "sepia".to_string();
        if let Some(actor) = person(engine, &asked)
            && let Some((carrier, to)) = channels::carrier_for(engine, carriers, &asked)
        {
            let reader = carrier.ceiling().cap(&actor);
            let setup = carrier.shape();
            // One they may not be shown there waits in Sepia, and nothing says it was held back.
            if let Some(post) = posts::question(engine, &setup, &reader, id) {
                posted += carrier.queue(engine, &channels::question_key(id), &reader, &to, "question", &post) as usize;
                place = setup.through.to_string();
            }
        }
        let _ = engine.client.execute("UPDATE sepia.questions SET delivered_at = now(), place = $2 WHERE id = $1", &[&id, &place]);
    }
    posted
}

/// The people a piece of work reaches: its owner, or everyone in its team.
fn recipients(engine: &mut Engine<'_>, kind: &str, owner: &str) -> Vec<String> {
    match kind {
        "person" => vec![owner.to_string()],
        "team" => engine.client.query("SELECT person FROM sepia.team_members WHERE team_id = $1 ORDER BY person", &[&owner]).map(|rows| rows.iter().map(|r| r.get(0)).collect()).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// The notices since the last round: mentions in new comments, watches that opened work, and work past its due time.
fn found(engine: &mut Engine<'_>, from: (i64, i64), to: (i64, i64)) -> Vec<Found> {
    let mut out = Vec::new();
    let mentions = engine
        .client
        // Only people: an agent mentioned in a record's notes answers there instead.
        .query(
            "SELECT c.id, c.object, m.person FROM sepia.comments c CROSS JOIN LATERAL unnest(c.mentions) AS m(person) JOIN sepia.actors x ON x.id = m.person AND x.kind = 'person'
             WHERE c.id > $1 AND c.id <= $2 ORDER BY c.id LIMIT $3",
            &[&from.0, &to.0, &MOST_PER_ROUND],
        )
        .unwrap_or_default();
    for row in mentions {
        let (comment, object, person): (i64, String, String) = (row.get(0), row.get(1), row.get(2));
        out.push(Found { key: format!("mention-{comment}-{person}"), person, kind: "mention", object: Some(object), item: None, comment: Some(comment) });
    }
    // A watch's rule opened work for whoever watched, or handed it to them.
    let watched = engine
        .client
        .query(
            &format!(
                "SELECT DISTINCT w.id, w.owner, w.object FROM sepia.work_events e JOIN sepia.work_items w ON w.id = e.item_id JOIN sepia.flags f ON f.id = w.flag_id
                 WHERE e.id > $1 AND e.id <= $2 AND w.state IN {OPEN_STATES} AND w.owner_kind = 'person'
                   AND (e.kind = 'opened' OR (e.kind = 'assigned' AND e.text = 'person:' || w.owner))
                   AND EXISTS (SELECT 1 FROM sepia.watches x WHERE x.rule = f.object_type || '.' || f.rule)
                 ORDER BY w.id LIMIT $3"
            ),
            &[&from.1, &to.1, &MOST_PER_ROUND],
        )
        .unwrap_or_default();
    for row in watched {
        let (item, person, object): (i64, String, String) = (row.get(0), row.get(1), row.get(2));
        out.push(Found { key: format!("watch-{item}-{person}"), person, kind: "watch", object: Some(object), item: Some(item), comment: None });
    }
    // Waiting past its due time. A new due date is new news, so it's in the key.
    let late = engine
        .client
        .query(
            &format!(
                "SELECT id, owner_kind, owner, object, extract(epoch FROM due_at)::bigint FROM sepia.work_items
                 WHERE state IN {OPEN_STATES} AND owner_kind IN ('person', 'team') AND due_at < now() ORDER BY due_at LIMIT $1"
            ),
            &[&MOST_PER_ROUND],
        )
        .unwrap_or_default();
    for row in late {
        let (item, kind, owner, object, due): (i64, String, String, String, i64) = (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4));
        for person in recipients(engine, &kind, &owner) {
            out.push(Found { key: format!("past_due-{item}-{due}-{person}"), person, kind: "past_due", object: Some(object.clone()), item: Some(item), comment: None });
        }
    }
    out
}

/// Sends or keeps each notice as its person chose. Returns how many went at once and how many wait for a digest.
fn notices(engine: &mut Engine<'_>, carriers: &[Box<dyn Carrier>], found: Vec<Found>) -> (usize, usize) {
    let (mut sent, mut kept) = (0, 0);
    for f in found {
        let seen = engine.client.query_opt("SELECT 1 FROM sepia.pings WHERE key = $1", &[&f.key]).ok().flatten().is_some();
        if seen {
            continue;
        }
        let Some(actor) = person(engine, &f.person) else { continue };
        let linked = channels::linked_to(&mut engine.client, &f.person).is_some();
        let (place, often, chosen) = choice(&mut engine.client, &f.person, f.kind, linked);
        // Someone who hasn't chosen and asked their chat for its daily digest already hears of late work there.
        if f.kind == "past_due" && !chosen && place == "channel" {
            let digest = engine
                .client
                .query_opt(
                    "SELECT bool_or(digest) FROM (
                         SELECT digest FROM sepia.slack_links WHERE person = $1 AND linked_by = person
                         UNION ALL SELECT digest FROM sepia.discord_links WHERE person = $1 AND linked_by = person
                         UNION ALL SELECT digest FROM sepia.teams_links WHERE person = $1 AND linked_by = person
                     ) d",
                    &[&f.person],
                )
                .ok()
                .flatten()
                .is_some_and(|r| r.get::<_, Option<bool>>(0).unwrap_or(false));
            if digest {
                continue;
            }
        }
        let Some(target) = place_for(engine, carriers, &f.person, &place) else { continue };
        let reader = target.reader(&actor);
        let setup = target.setup();
        // Read as they'd read it there. One they can't isn't written down, so nothing counts it.
        let Some(post) = render(engine, &setup, &reader, &f) else { continue };
        let message_key = format!("ping-{}", f.key);
        let state = if often == "now" { "sent" } else { "pending" };
        let added = engine.client.execute(
            "INSERT INTO sepia.pings (key, person, kind, place, often, object, item_id, comment_id, state, message_key, sent_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, CASE WHEN $9 = 'sent' THEN now() END) ON CONFLICT (key) DO NOTHING",
            &[&f.key, &f.person, &f.kind, &target.name(), &often, &f.object, &f.item, &f.comment, &state, &(state == "sent").then_some(message_key.clone())],
        );
        if !added.is_ok_and(|n| n == 1) {
            continue;
        }
        if often == "now" {
            sent += target.send(engine, &message_key, &f.person, &reader, f.kind, &post) as usize;
        } else {
            kept += 1;
        }
    }
    (sent, kept)
}

/// Each person's notices that wait for a digest, once the day's hour has come at the place they go: read again as
/// they may read them now, in one message. One they can't read any more is dropped, and isn't counted.
fn digests(engine: &mut Engine<'_>, carriers: &[Box<dyn Carrier>]) -> usize {
    let Ok(now) = engine.client.query_one("SELECT to_char(now() AT TIME ZONE 'UTC', 'YYYY-MM-DD'), extract(hour FROM now() AT TIME ZONE 'UTC')::bigint", &[]) else { return 0 };
    let (date, hour): (String, i64) = (now.get(0), now.get(1));
    let waiting = engine.client.query("SELECT DISTINCT person, place FROM sepia.pings WHERE state = 'pending' ORDER BY person, place", &[]).unwrap_or_default();
    let mut posted = 0;
    for row in waiting {
        let (who, place): (String, String) = (row.get(0), row.get(1));
        let Some(actor) = person(engine, &who) else { continue };
        let Some(target) = place_for(engine, carriers, &who, &place) else { continue };
        if hour < target.digest_hour() {
            continue;
        }
        let key = format!("pings-{date}-{who}-{place}");
        // A day's digest has what came before that day's hour. What comes after waits for the next day's.
        let hour_of = target.digest_hour() as i32;
        let pending = engine
            .client
            .query(
                "SELECT id, key, kind, object, item_id, comment_id FROM sepia.pings
                 WHERE person = $1 AND place = $2 AND state = 'pending'
                   AND created_at < (date_trunc('day', now() AT TIME ZONE 'UTC') + make_interval(hours => $4)) AT TIME ZONE 'UTC'
                 ORDER BY id LIMIT $3",
                &[&who, &place, &MOST_PER_ROUND, &hour_of],
            )
            .unwrap_or_default();
        let reader = target.reader(&actor);
        let setup = target.setup();
        let mut each = Vec::new();
        let (mut taken, mut dropped) = (Vec::new(), Vec::new());
        for p in pending {
            let kind: String = p.get(2);
            let kind: &'static str = match kind.as_str() {
                "mention" => "mention",
                "watch" => "watch",
                _ => "past_due",
            };
            let f = Found { key: p.get(1), person: who.clone(), kind, object: p.get(3), item: p.get(4), comment: p.get(5) };
            match render(engine, &setup, &reader, &f) {
                Some(post) => {
                    each.push(post);
                    taken.push(p.get::<_, i64>(0));
                }
                None => dropped.push(p.get::<_, i64>(0)),
            }
        }
        let _ = engine.client.execute("UPDATE sepia.pings SET state = 'dropped' WHERE id = ANY($1)", &[&dropped]);
        if each.is_empty() {
            continue;
        }
        let post = posts::notices(&setup, &each);
        posted += target.send(engine, &key, &who, &reader, "notices", &post) as usize;
        let _ = engine.client.execute("UPDATE sepia.pings SET state = 'digested', message_key = $2, sent_at = now() WHERE id = ANY($1)", &[&taken, &key]);
    }
    posted
}

/// One round: questions to whoever was asked, the notices found since the last round, and the day's digests. Then
/// whatever each channel has queued is posted. Mail goes with the outbox worker.
pub fn run_once(engine: &mut Engine<'_>) -> Value {
    let carriers = channels::carriers(engine);
    let asked = questions(engine, &carriers);
    // Where the last round left off. The first round starts from now, so setting up doesn't ping the past.
    let Ok(latest) = engine.client.query_one("SELECT COALESCE((SELECT max(id) FROM sepia.comments), 0), COALESCE((SELECT max(id) FROM sepia.work_events), 0)", &[]) else {
        return json!({ "pings": "store_unreachable" });
    };
    let to: (i64, i64) = (latest.get(0), latest.get(1));
    let cursor = engine.client.query_opt("SELECT value FROM sepia.settings WHERE key = 'pings_cursor'", &[]).ok().flatten().map(|r| r.get::<_, Value>(0));
    let from = match &cursor {
        Some(c) => (c["comments"].as_i64().unwrap_or(to.0), c["events"].as_i64().unwrap_or(to.1)),
        None => to,
    };
    let found = found(engine, from, to);
    let (sent, kept) = notices(engine, &carriers, found);
    let digested = digests(engine, &carriers);
    let cursor = json!({ "comments": to.0, "events": to.1 });
    let _ = engine.client.execute("INSERT INTO sepia.settings (key, value) VALUES ('pings_cursor', $1) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value", &[&cursor]);
    let mut posted = 0;
    for carrier in &carriers {
        posted += carrier.deliver(engine);
    }
    json!({ "questions": asked, "sent": sent, "kept_for_digest": kept, "digests": digested, "posted": posted })
}
