//! Session store, transcript/block model, event reducer, slash commands,
//! `last_session` and the control-socket protocol. std only — the crate the
//! rest of the port builds on, with no SDK or panel dependency.
//!
//! P0 is the workspace skeleton; the model lands with P1 and P4 (issue #10).

pub mod text;

/// The crate's version, for logs and the control socket.
pub const VERSION: &str = "0.1.0";
