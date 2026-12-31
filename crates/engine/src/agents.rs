//! Internal agents: accounts that run on Sepia's own loop, at their own clearance, capped at what their model may
//! receive. Work comes one piece at a time from `work_items` (`kind = 'agent_run'`). What an agent can't finish goes to a person, and no run
//! starts once a month's spending cap is reached (see `spend`).

mod managing;
mod triggers;
mod work;

pub use managing::*;
pub use triggers::*;
pub use work::*;



/// How many of its notes on a record an agent is given back, newest kept.
const NOTES_GIVEN_BACK: i64 = 10;
