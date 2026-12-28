//! Spreadsheets dropped into Sepia: a CSV or XLSX is read on this machine, and becomes records of a type that fits it,
//! or of a new type drafted from it.
//!
//! Reading a file works out each column's kind, and which types the person may import into fit it. Nothing is made, and
//! the cells go only to whoever dropped it.
//!
//! Drafting a type is for someone with Build. A column whose values are the titles of another type's records is
//! suggested as a link, found with `query` as the person, so only records they may read are matched. A model may word
//! the draft from the columns' names and shapes, and is sent values only when it's cleared for all the person is.
//!
//! The draft becomes a change to the model that only adds (`manager`'s `from_file`), approved and published like any
//! other. Who can read the type is written into it before it's approved.

mod columns;
mod drafting;
mod fitting;
#[cfg(test)]
mod tests;
mod words;

pub use columns::*;
pub use drafting::*;
pub use fitting::*;
pub use words::*;

use serde_json::{Value, json};

/// A column with at most this many different values, repeated, is one of a list.
const FEW_VALUES: usize = 12;

/// The longest a value of one of a list may be.
const LONGEST_CHOICE: usize = 40;

/// A value longer than this makes a column free text rather than a short value.
const LONGEST_SHORT: usize = 200;

/// How many examples of a column the person is shown.
const EXAMPLES: usize = 2;

/// The most different values of a column compared with other types' titles, and the most types they're compared with.
const MOST_LOOKED_UP: usize = 50;

const MOST_TYPES_COMPARED: usize = 40;

/// The kinds a field drafted from a file can be, as the ontology names them, and `email`, which is text found exactly.
pub const KINDS: [&str; 9] = ["string", "text", "email", "integer", "decimal", "money", "date", "boolean", "enum"];

/// How many digits make a number so long that a column of them says which one, such as a mobile phone's.
const LONG_NUMBER: usize = 10;

/// Names the ontology keeps for itself, or that an expression would read as something else.
const RESERVED: [&str; 10] = ["this", "params", "records", "result", "source_missing", "null", "true", "false", "in", "today"];

/// Words people use for yes and no, which make a column yes or no when every cell is one of them.
const YES_NO: [&str; 13] = ["true", "false", "yes", "no", "y", "n", "x", "ja", "nein", "j", "wahr", "falsch", "-"];

/// What one column holds, as the file's reader worked it out.
#[derive(Clone, Debug)]
pub struct Column {
    pub name: String,
    /// One of [`KINDS`], or `none` when every cell is empty.
    pub kind: String,
    /// How many rows have something in it, and how many different things.
    pub filled: usize,
    pub distinct: usize,
    /// A few of its values, for the person.
    pub examples: Vec<String>,
    /// Its values, in the order they're first met, when it has few of them.
    pub choices: Vec<String>,
    /// One of its days, when they could be read either way round, so the person says which comes first.
    pub either: Option<String>,
    /// What its cells say that stands for nothing, such as `N/A`, and is left empty.
    pub nothing: Vec<String>,
}

impl Column {
    /// As the person reads it.
    pub fn shown(&self) -> Value {
        json!({ "name": self.name, "kind": self.kind, "filled": self.filled, "distinct": self.distinct, "examples": self.examples, "choices": self.choices, "dates": self.either.as_deref().map(crate::import::both_ways), "nothing": self.nothing })
    }

    /// As a model reads it: its name and its shape, with nothing quoted from a cell.
    fn for_a_model(&self) -> Value {
        json!({ "column": self.name, "kind": self.kind, "filled": self.filled, "distinct": self.distinct })
    }
}
