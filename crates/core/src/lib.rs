//! Shared domainless primitives used across Sepia's crates without pulling in the full engine or HTTP transport.

pub mod audit;
pub mod conn;
pub mod firm;
pub mod lexicon;
pub mod live;
pub mod mailsafe;
pub mod places;
pub mod production;
pub mod sheets;
pub mod spend;
pub mod text;
pub mod webhook;
