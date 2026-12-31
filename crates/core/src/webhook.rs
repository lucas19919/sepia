//! Transport-agnostic HTTP webhook request and early-ACK responder shared by chat carriers (Slack, Discord, Teams).

use serde_json::Value;

/// Maximum webhook body accepted from chat providers (1 MiB).
pub const LONGEST_BODY: u64 = 1024 * 1024;

/// A webhook request already read from the HTTP layer.
pub struct InboundRequest {
    pub body: String,
    pub headers: Vec<(String, String)>,
}

impl InboundRequest {
    pub fn header(&self, name: &str) -> &str {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
            .unwrap_or("")
    }
}

/// Callback that sends the HTTP response immediately (allowing carriers to ACK before slow follow-up work).
pub type Responder<'a> = &'a mut dyn FnMut(u16, &Value);
