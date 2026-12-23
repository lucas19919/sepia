//! Serves the engine (`sepia-engine`) to everyone outside it: the app and the HTTP API, SCIM, MCP over stdio and HTTP,
//! and SQL clients over Postgres's wire protocol. None of it reads anything itself: every read and action is a call to
//! `Engine::call`, which checks the caller's clearance and logs the call. It's a crate of its own so a change here
//! doesn't build the engine again.

pub mod external;
pub mod http;
pub mod mcp;
pub mod scim;
pub mod wire;
