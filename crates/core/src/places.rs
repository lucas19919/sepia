//! Places for what waits on a model. An answer can take minutes, so only some of the threads that answer may be waiting
//! on one, or a few questions would stop anyone approving anything.

use std::sync::atomic::{AtomicUsize, Ordering};

/// How many may wait on a model at once, and how many do.
pub struct Places {
    taken: AtomicUsize,
    most: usize,
}

/// One place, held until this is dropped.
pub struct Place<'p>(&'p Places);

impl Places {
    pub const fn new(most: usize) -> Self {
        Self { taken: AtomicUsize::new(0), most }
    }

    /// A place, if one is free.
    pub fn take(&self) -> Option<Place<'_>> {
        let place = Place(self);
        (self.taken.fetch_add(1, Ordering::SeqCst) < self.most).then_some(place)
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.0.taken.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_free_again_once_its_answer_is_done_or_breaks_off() {
        let places = Places::new(1);
        let held = places.take();
        assert!(held.is_some() && places.take().is_none());
        drop(held);
        let broke = std::panic::catch_unwind(|| {
            let _place = places.take().unwrap();
            panic!("a bug");
        });
        assert!(broke.is_err() && places.take().is_some());
    }
}
