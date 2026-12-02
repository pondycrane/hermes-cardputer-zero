//! Session store, transcript/block model, event reducer, slash commands,
//! `last_session` and the control-socket protocol — the app model the
//! binary and the flow suite drive, with no SDK or panel dependency (issue
//! #10, P4). `serde_json` is the one dependency: the reducer's payloads are
//! the gateway's JSON, and hand-rolling a codec was settled against in
//! issue §8.

pub mod app;
pub mod blocks;
pub mod config;
pub mod control;
pub mod session;
pub mod setup;
pub mod text;
pub mod transcript;

/// The crate's version, for logs and the control socket.
pub const VERSION: &str = "0.1.0";
