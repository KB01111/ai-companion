//! The agent runtime: provider abstraction, tools, approvals and the run loop. Nothing in this
//! module knows about React or windows; it communicates through [`events::AgentEvent`]s.

pub mod events;
pub mod harness;
pub mod permissions;
pub mod pi;
#[cfg(all(windows, feature = "prime-runtime"))]
pub(crate) mod prime;
pub mod providers;
pub mod runtime;
pub mod tools;
