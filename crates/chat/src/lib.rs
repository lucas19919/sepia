//! Sepia in the firm's chats: Slack, Discord and Teams. What's posted leaves Sepia, so it's read as its reader and capped
//! at the workspace's ceiling, and everything goes through `Engine::call`.

pub mod channels;
pub mod discord;
pub mod pings;
pub mod setups;
pub mod slack;
pub mod socket;
pub mod teams;
