//! JMAP push for the mail server Sepia runs: a thread per mail system that reads several of the
//! server's mailboxes waits on the server's event source (the connector's `watch`), and says when mail came in, so
//! the outbox worker reads its inbox at once rather than at its next half minute. What it reads is then told to every
//! screen on `NOTIFY sepia_events`, as a change to the thread type's records.
//!
//! Nothing a watch says is kept but whether something changed. A connector that doesn't watch stops its thread, and
//! one that fails is tried again in a minute.

use crate::source::Connectors;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

static PUSHED: AtomicBool = AtomicBool::new(false);

/// Each watched system, and the mailboxes it reads now, as the inbox last found them.
fn watched() -> &'static Mutex<BTreeMap<String, Vec<String>>> {
    static WATCHED: OnceLock<Mutex<BTreeMap<String, Vec<String>>>> = OnceLock::new();
    WATCHED.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// Whether the server said mail came in since this was last asked.
pub fn pushed() -> bool {
    PUSHED.swap(false, Ordering::SeqCst)
}

/// Watches a system that reads these mailboxes, starting its thread the first time. The mailboxes are kept for its
/// next wait.
pub fn watch(connectors: &Connectors, system: &str, connector: &str, accounts: &[String]) {
    let mut all = watched().lock().unwrap_or_else(|p| p.into_inner());
    let first = !all.contains_key(system);
    all.insert(system.to_string(), accounts.to_vec());
    drop(all);
    if !first {
        return;
    }
    // Its own connector processes, so a watch that waits minutes never holds up the outbox's calls to the same system.
    let own = Connectors::new(connectors.python.clone(), connectors.path.clone(), connectors.profiles.clone());
    let (system, connector) = (system.to_string(), connector.to_string());
    std::thread::spawn(move || {
        loop {
            let accounts = watched().lock().unwrap_or_else(|p| p.into_inner()).get(&system).cloned().unwrap_or_default();
            if accounts.is_empty() {
                std::thread::sleep(Duration::from_secs(60));
                continue;
            }
            match own.watch_accounts(&system, &connector, &accounts.join(",")) {
                Ok(said) if said["changed"] == true => PUSHED.store(true, Ordering::SeqCst),
                Ok(_) => {}
                Err(why) if why.contains("can't watch") => return,
                Err(why) => {
                    eprintln!("sepia: the mail server's push for {system} stopped, so its mail is read every half minute until it's back in a minute: {why}");
                    std::thread::sleep(Duration::from_secs(60));
                }
            }
        }
    });
}
