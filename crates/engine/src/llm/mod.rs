//! The one layer between Sepia and a model: the call, what a session may cost, and the citation checks every reply goes
//! through (`cite`). The endpoint itself, its key, its limits and the wire format are `sepia_gateway`'s; what's here is
//! the same for every caller, so a reply from any loop is held to the same rules.

pub(crate) mod cite;

use postgres::Client;
use sepia_gateway::{Endpoint, Purpose, Reply};
use serde_json::Value;
use std::time::Duration;

/// The most of one result a model is sent. A longer one is refused, so it asks for less rather than losing track.
pub(crate) const LONGEST_RESULT: usize = 40_000;

/// What one session can cost, however it's steered. A real model's longest conversation here came to about 140 KB.
pub(crate) const MOST_CALLS_PER_TURN: usize = 8;
pub(crate) const MOST_CHANGES_PER_SESSION: usize = 5;
pub(crate) const LONGEST_CONVERSATION: usize = 600_000;
pub(crate) const LONGEST_SESSION: Duration = Duration::from_secs(600);

/// Asks a model, with the conversation so far and the tools it may call, and puts the exchange on the record. A call
/// that can't be logged gives nothing back, and a model's failure is said in Sepia's words, never as an answer.
pub(crate) fn chat(client: &mut Client, purpose: &Purpose, endpoint: &Endpoint, messages: &[Value], tools: &[Value]) -> Result<Reply, String> {
    let (reply, exchange) = sepia_gateway::chat(endpoint, messages, tools);
    if sepia_gateway::log(client, purpose, &exchange).is_err() {
        return Err("A call to the model couldn't be logged, so the session stopped.".to_string());
    }
    reply
}
