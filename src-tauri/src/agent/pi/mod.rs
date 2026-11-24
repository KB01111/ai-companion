//! The user's own Pi agent as a second run engine next to Prime.
//!
//! Pi (`pi --mode rpc`) owns its loop, models and tools; Helios hosts the conversation: it records
//! the history, streams Pi's output to the same event protocol every run uses, and persists the
//! result exactly like any other run. Pi's tools execute with the user's own authority, outside
//! Helios's sandbox and approval gate, which is why the engine is opt-in and read-only by default.

pub mod locate;
pub mod process;
pub mod protocol;
