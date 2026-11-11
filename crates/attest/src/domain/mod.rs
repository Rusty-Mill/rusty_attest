//! Domain logic: objects, validation, the conflict rule and queries.
//! No file I/O and no clock; storage comes in through [`log::Log`].

pub mod catalog;
pub mod describe;
pub mod index;
pub mod json;
pub mod kernel;
pub mod log;
pub mod object;
pub mod read;
pub mod refusal;
pub mod time;
pub mod write;
