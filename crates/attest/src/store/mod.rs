//! Storage adapters for the [`crate::domain::log::Log`] port.

pub mod file;
pub mod frame;
pub mod memory;

pub use file::{FileStore, StoreConfig};
pub use memory::MemoryLog;
