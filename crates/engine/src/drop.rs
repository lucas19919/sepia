//! Spreadsheets dropped into Sepia, read on this machine: rows for a type that fits, or a draft of a new one. Cells go
//! only to whoever dropped the file, and links are found with `query` as them. A model gets column names and shapes,
//! and values only when it's cleared for all the person is.

mod drafting;
mod fitting;
#[cfg(test)]
mod tests;

pub use drafting::*;
pub use fitting::*;
pub use sepia_core::drop::*;

use crate::engine::Refusal;

/// The most different values of a column compared with other types' titles, and the most types they're compared with.
const MOST_LOOKED_UP: usize = 50;

const MOST_TYPES_COMPARED: usize = 40;

pub(super) fn refused(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Refusal {
    Refusal::new(code, message, fix)
}
