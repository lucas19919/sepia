//! A model held in memory while it's in use. It's loaded by the first thing that needs it and let go once nothing has for a
//! while, since a loaded one takes some hundred megabytes, and a server that's quiet should have them back. Loading it again
//! takes about a second.

use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long a model is kept after it was last used.
pub(crate) const IDLE: Duration = Duration::from_secs(5 * 60);

struct Loaded<T> {
    name: String,
    model: T,
    used: Instant,
}

struct Slot<T> {
    loaded: Option<Loaded<T>>,
    /// Whether a thread is waiting to let it go. There's one only while something is loaded.
    watched: bool,
}

/// Where a model is held, by name. Only one is, so choosing another gives back the first one's memory. One that didn't load
/// isn't kept, so it works as soon as its files are there.
pub(crate) struct Held<T: 'static> {
    slot: Mutex<Slot<T>>,
    idle: Duration,
    /// The name of the one that's loaded, beside the slot, which is locked for as long as a model works.
    there: Mutex<Option<String>>,
    /// Whether one is being loaded ahead of whoever needs it.
    coming: AtomicBool,
}

impl<T: Send + 'static> Held<T> {
    pub(crate) const fn new(idle: Duration) -> Self {
        Held { slot: Mutex::new(Slot { loaded: None, watched: false }), idle, there: Mutex::new(None), coming: AtomicBool::new(false) }
    }

    /// The slot, emptied if whoever held it last panicked, since the model may be in any state.
    fn lock(&self) -> MutexGuard<'_, Slot<T>> {
        self.slot.lock().unwrap_or_else(|broken| {
            self.slot.clear_poison();
            let mut slot = broken.into_inner();
            slot.loaded = None;
            self.say(None);
            slot
        })
    }

    fn say(&self, there: Option<&str>) {
        *self.there.lock().unwrap_or_else(|broken| broken.into_inner()) = there.map(str::to_string);
    }

    /// Whether the model called `name` is loaded. If it isn't, it's loaded from here on, and nobody waits for it.
    pub(crate) fn ready(&'static self, name: &str, load: impl FnOnce(&str) -> Result<T, String> + Send + 'static) -> bool {
        if self.there.lock().unwrap_or_else(|broken| broken.into_inner()).as_deref() == Some(name) {
            return true;
        }
        if !self.coming.swap(true, SeqCst) {
            let name = name.to_string();
            let loading = std::thread::Builder::new().name("load-model".to_string()).spawn(move || {
                // Why it didn't load is said by the first search that waits for it.
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.with(&name, load, |_| Ok(()))));
                self.coming.store(false, SeqCst);
            });
            if loading.is_err() {
                self.coming.store(false, SeqCst);
            }
        }
        false
    }

    /// Runs `with` on the model called `name`, loading it if it isn't there.
    pub(crate) fn with<R>(&'static self, name: &str, load: impl FnOnce(&str) -> Result<T, String>, with: impl FnOnce(&mut T) -> Result<R, String>) -> Result<R, String> {
        let mut slot = self.lock();
        if slot.loaded.as_ref().is_none_or(|held| held.name != name) {
            slot.loaded = None;
            self.say(None);
            slot.loaded = Some(Loaded { name: name.to_string(), model: load(name)?, used: Instant::now() });
            self.say(Some(name));
        }
        if !slot.watched {
            // Without a thread to let it go, it's kept, as it would be if it were used all the time.
            slot.watched = std::thread::Builder::new().name("idle-model".to_string()).spawn(|| self.let_go_when_idle()).is_ok();
        }
        let held = slot.loaded.as_mut().expect("it was just loaded");
        let done = with(&mut held.model);
        held.used = Instant::now();
        done
    }

    fn let_go_when_idle(&self) {
        let mut wait = self.idle;
        loop {
            std::thread::sleep(wait);
            let mut slot = self.lock();
            match slot.loaded.as_ref().map(|held| held.used.elapsed()) {
                Some(unused) if unused < self.idle => wait = self.idle - unused,
                _ => {
                    self.say(None);
                    slot.loaded = None;
                    slot.watched = false;
                    drop(slot);
                    give_back();
                    return;
                }
            }
        }
    }
}

/// Hands freed memory back to the machine. glibc keeps much of it for the process's next use unless it's asked.
fn give_back() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: it takes no pointer, and may be called at any time from any thread.
    unsafe {
        libc::malloc_trim(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    const SOON: Duration = Duration::from_millis(300);

    /// Counts itself while it's in memory.
    struct Counted(&'static AtomicUsize);

    impl Counted {
        fn load(there: &'static AtomicUsize) -> Self {
            there.fetch_add(1, SeqCst);
            Counted(there)
        }
    }

    impl Drop for Counted {
        fn drop(&mut self) {
            self.0.fetch_sub(1, SeqCst);
        }
    }

    fn until(what: impl Fn() -> bool) -> bool {
        (0..100).any(|_| what() || { std::thread::sleep(Duration::from_millis(50)); false })
    }

    #[test]
    fn a_model_is_let_go_once_its_idle_and_loaded_again_when_its_needed() {
        static THERE: AtomicUsize = AtomicUsize::new(0);
        static LOADS: AtomicUsize = AtomicUsize::new(0);
        static HELD: Held<Counted> = Held::new(SOON);
        let ask = |name: &str| HELD.with(name, |_| { LOADS.fetch_add(1, SeqCst); Ok(Counted::load(&THERE)) }, |_| Ok(THERE.load(SeqCst)));
        // Kept from one use to the next, and never two at once.
        assert_eq!((ask("a"), ask("a"), LOADS.load(SeqCst)), (Ok(1), Ok(1), 1));
        assert_eq!((ask("b"), LOADS.load(SeqCst)), (Ok(1), 2));
        assert!(until(|| THERE.load(SeqCst) == 0), "it was still held long after it was used");
        assert_eq!((ask("b"), LOADS.load(SeqCst)), (Ok(1), 3));
        assert!(until(|| THERE.load(SeqCst) == 0), "it was let go only the first time");
    }

    #[test]
    fn a_model_in_use_isnt_let_go() {
        static THERE: AtomicUsize = AtomicUsize::new(0);
        static HELD: Held<Counted> = Held::new(Duration::from_millis(100));
        let there = HELD.with("a", |_| Ok(Counted::load(&THERE)), |_| {
            std::thread::sleep(Duration::from_millis(400));
            Ok(THERE.load(SeqCst))
        });
        assert_eq!(there, Ok(1));
    }

    #[test]
    fn a_model_is_loaded_ahead_of_whoever_needs_it_and_nobody_waits_for_it() {
        static THERE: AtomicUsize = AtomicUsize::new(0);
        static LOADS: AtomicUsize = AtomicUsize::new(0);
        static HELD: Held<Counted> = Held::new(SOON);
        let slowly = |_: &str| {
            std::thread::sleep(Duration::from_millis(200));
            LOADS.fetch_add(1, SeqCst);
            Ok(Counted::load(&THERE))
        };
        let asked = Instant::now();
        assert!(!HELD.ready("a", slowly) && !HELD.ready("a", slowly), "it isn't there yet");
        assert!(asked.elapsed() < Duration::from_millis(150), "asking waited for it");
        assert!(until(|| HELD.ready("a", slowly)), "it was never loaded");
        assert_eq!(LOADS.load(SeqCst), 1, "it's loaded once, however often it's asked for meanwhile");
        assert!(until(|| THERE.load(SeqCst) == 0), "it was still held long after");
        assert!(!HELD.ready("a", slowly), "one that was let go isn't there");
        // One that can't be loaded holds up nothing after it.
        static BROKEN: Held<Counted> = Held::new(SOON);
        assert!(!BROKEN.ready("a", |_| Err("its file isn't there".to_string())));
        assert!(until(|| BROKEN.ready("a", |_| Ok(Counted::load(&THERE)))));
    }

    #[test]
    fn one_that_didnt_load_or_broke_isnt_kept() {
        static THERE: AtomicUsize = AtomicUsize::new(0);
        static HELD: Held<Counted> = Held::new(SOON);
        assert_eq!(HELD.with("a", |_| Err("no file".to_string()), |_| Ok(())), Err("no file".to_string()));
        let broke = std::panic::catch_unwind(|| HELD.with("a", |_| Ok(Counted::load(&THERE)), |_| -> Result<(), String> { panic!("it broke") }));
        assert!(broke.is_err());
        assert_eq!(HELD.with("a", |_| Ok(Counted::load(&THERE)), |_| Ok(THERE.load(SeqCst))), Ok(1));
    }
}
