//! LAN File Share transport engine.
//!
//! The UI talks to a single [`Engine`] clone; all network, identity, group,
//! sharing and transfer work happens in the engine's own threads.

mod engine;
#[cfg(windows)]
pub mod local_mcp;

pub use engine::{Engine, MAX_TEXT_BYTES, is_pin, is_transfer_text_valid};

#[cfg(test)]
extern crate self as lan_file_share;

// The same end-to-end suite is also a normal integration target. Including it
// here lets `cargo test --lib` exercise real sockets without building the UI
// binary, which is owned by a separate layer.
#[cfg(test)]
#[path = "../tests/engine.rs"]
mod engine_e2e;
