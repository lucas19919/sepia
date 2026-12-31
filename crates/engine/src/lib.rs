//! Answers reads and runs actions through the security guard; `sepia-http` serves them over HTTP and MCP. Everything an
//! actor learns or changes goes through `Engine::call`, which checks its clearance and logs the call.

pub mod acting;
pub mod actors;
pub mod ai_tokens;
pub mod agents;
pub mod audit;
pub mod backups;
pub mod build;
pub mod batch;
pub mod channels;
pub mod connectors;
pub mod dashboards;
pub mod drop;
pub mod directory;
pub mod engine;
mod erased_words;
pub mod erasure;
pub mod evals;
pub mod events;
pub mod facts;
pub mod first_run;
pub mod health;
pub mod home;
pub mod import;
pub mod known;
pub mod llm;
pub mod logins;
pub mod mail;
pub mod managed;
pub mod manager;
pub mod oidc;
pub mod paper;
pub mod peers;
pub mod people;
pub mod public;
pub mod queue;
pub mod quotes;
pub mod reason;
pub mod sdk;
pub mod settings;
pub mod setup;
pub mod setups;
pub mod signing_in;
pub mod sources;
pub mod tools;
pub mod toolset;
pub mod waits;
pub mod work;
pub mod working;

pub use sepia_core::{conn, firm, lexicon, live, mailsafe, places, production, sheets, spend, text, webhook};
pub use sepia_query as sql;

pub use actors::Actor;
pub use engine::Engine;
pub use sepia_schema::connect_store;
