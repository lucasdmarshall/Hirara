//! Hirara policy core.
//!
//! One engine sits in front of every tool call the hub forwards. It decides
//! from the tool's risk tier, its arguments and what the session has already
//! read; binds human approvals to one exact call; redacts secrets from results;
//! and keeps a tamper-evident audit chain. The engine holds no network code:
//! the hub owns transport, the engine owns decisions.

pub mod audit;
pub mod catalog;
pub mod dlp;
pub mod engine;
#[cfg(feature = "python")]
mod python;
#[cfg(test)]
mod tests;

pub use engine::{Config, Engine};

/// Deterministic JSON: object keys sorted (serde_json's default map is a
/// BTreeMap), no insignificant whitespace.
pub fn canonical(value: &serde_json::Value) -> String {
    serde_json::to_string(value).unwrap_or_default()
}
