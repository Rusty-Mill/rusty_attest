//! Attest kernel: an append-only log of sourced claims for AI-model clients.
//!
//! [`domain`] holds every rule and no I/O; [`store`] holds the file and
//! in-memory implementations of [`domain::log::Log`]. The binding spec is
//! `docs/SPEC.md`.

pub mod domain;
pub mod store;

pub use domain::kernel::{Ctx, Kernel};
pub use domain::log::{Log, LogError};
pub use domain::time::Timestamp;
