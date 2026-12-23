//! Being told to stop. A `SIGTERM`, as `docker stop` sends, lets the outbox finish what it's sending, so a call to
//! another system is never cut off half way, which would leave it unknown whether it went out. What's next waits in the
//! outbox for the next start. The engine does the same with its requests (`sepia_engine::production`).

use std::sync::atomic::{AtomicBool, Ordering};

static STOPPING: AtomicBool = AtomicBool::new(false);

/// Has a `SIGTERM` set the flag `requested` reads. Elsewhere than Unix, it does nothing.
pub fn on_sigterm() {
    #[cfg(unix)]
    {
        extern "C" fn told_to_stop(_: libc::c_int) {
            STOPPING.store(true, Ordering::SeqCst);
        }
        // Only an atomic store happens in the handler, which is safe to do there.
        unsafe {
            libc::signal(libc::SIGTERM, told_to_stop as extern "C" fn(libc::c_int) as libc::sighandler_t);
        }
    }
}

/// Whether the process has been told to stop.
pub fn requested() -> bool {
    STOPPING.load(Ordering::SeqCst)
}
