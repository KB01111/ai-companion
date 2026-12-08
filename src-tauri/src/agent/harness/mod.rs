//! The Helios agent harness (`services/harness`, built on Pi Durable) as the main run engine.
//!
//! The harness runs as a short-lived Node sidecar, one per run, that talks to this process over
//! stdin/stdout only: there is no listening socket. It owns the agent loop (planning, subagents,
//! context management, answer shaping) while Helios keeps everything that needs trust:
//!
//! * **Tools** run here. The sidecar forwards each tool call, and Rust executes it through the same
//!   prepare, approve, execute broker, workspace confinement, sandbox and audit trail every other
//!   engine uses. The sidecar cannot read or write files outside its own runtime and scratch
//!   directory (Node's permission model enforces that) and cannot start processes.
//! * **History, persistence, cancellation and approvals** stay here too; the harness only receives
//!   the new request plus earlier turns as quoted data.
//! * **The provider key** is read from Credential Manager for the run's selected provider only and
//!   handed to the sidecar through its environment, never on the wire or in arguments.

pub mod locate;
pub mod protocol;
pub mod scratch;
pub mod update;
