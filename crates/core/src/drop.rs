//! What the columns of a file dropped into Sepia hold, and what their headings mean.

mod columns;
mod fitting;
mod words;

pub use columns::*;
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

/// The kinds a field drafted from a file can be, as the ontology names them, and `email`, which is text found exactly.
pub const KINDS: [&str; 9] = ["string", "text", "email", "integer", "decimal", "money", "date", "boolean", "enum"];

/// How many digits make a number so long that a column of them says which one, such as a mobile phone's.
const LONG_NUMBER: usize = 10;

/// Names the ontology keeps for itself, or that an expression would read as something else.
pub const RESERVED: [&str; 10] = ["this", "params", "records", "result", "source_missing", "null", "true", "false", "in", "today"];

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
        json!({ "name": self.name, "kind": self.kind, "filled": self.filled, "distinct": self.distinct, "examples": self.examples, "choices": self.choices, "dates": self.either.as_deref().map(crate::values::both_ways), "nothing": self.nothing })
    }

    /// As a model reads it: its name and its shape, with nothing quoted from a cell.
    pub fn for_a_model(&self) -> Value {
        json!({ "column": self.name, "kind": self.kind, "filled": self.filled, "distinct": self.distinct })
    }
}

/// The JSON object in a model's answer, which may come wrapped in words or a code fence.
pub fn json_in(text: &str) -> Option<Value> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    serde_json::from_str(text.get(start..=end)?).ok().filter(Value::is_object)
}
