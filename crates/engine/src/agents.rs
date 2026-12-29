//! Internal agents: accounts that run on Sepia's own loop, each with a task and a trigger that gives it records to
//! work on. An agent works on its own account, at its own clearance, capped at what its model may receive.
//!
//! What it's due to look at is its run queue (`agent_work`), one record at a time: an open flag of a rule it handles, a
//! record matching a filter on a schedule, a record created or changed since it last looked, a record it asked to come
//! back to, or a piece of work in the inbox that it owns. A standing goal is a run on no record, which explores the
//! data and records what it finds as work. It takes each piece once, and once more each time work is handed to it.
//!
//! If it can't reach a decision, its model keeps failing, or it runs past what it may do alone in a day, its piece of
//! work goes to whoever the rule's routing names or else whoever it works for, with a note saying why and what it
//! noted. Without a piece of work to give, a person hears through a flag. It remembers nothing between sessions except
//! its notes, which come back to it with the record. No run starts once it, or the firm, has spent what it may on
//! models this month (see `spend`).

mod managing;
mod triggers;
mod work;

pub use managing::*;
pub use triggers::*;
pub use work::*;



/// How many of its notes on a record an agent is given back, newest kept.
const NOTES_GIVEN_BACK: i64 = 10;
