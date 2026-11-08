//! The agent runtime: provider abstraction, tools, approvals and the run loop. Nothing in this
//! module knows about React or windows; it communicates through [`events::AgentEvent`]s.

pub mod events;
pub mod permissions;
#[cfg(all(windows, feature = "prime-runtime-preview"))]
pub(crate) mod prime;
pub mod providers;
pub mod runtime;
pub mod tools;
