//! The log port: what the domain needs from storage.

use std::fmt;

use rusty_serde::{Deserialize, Serialize, Value};

/// Where a body lives and its keyed hash.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BodyRef {
    /// HMAC-SHA256 of the body content under the body's own key, as hex.
    pub mac: String,
    /// Body segment number.
    pub seg: u32,
    /// Byte offset of the body frame in its segment.
    pub off: u64,
    /// Length of the body content in bytes.
    pub len: u32,
}

/// One record of the envelope log, as written to disk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    /// Log sequence number, increasing by one.
    pub lsn: u64,
    /// Transaction shared by every record of one write.
    pub txn: u64,
    /// evidence, assertion, derivation, intention, predicate, entity or commit.
    pub kind: String,
    /// Object id.
    pub id: String,
    /// Body location and keyed hash; set by the store, absent on commits.
    pub body: Option<BodyRef>,
    /// Writer string from the adapter.
    pub writer: String,
    /// Engine-recorded time.
    pub at: String,
    /// Idempotency key, on the first record of a transaction.
    pub idem: Option<String>,
    /// SHA-256 of the canonical request, next to `idem`.
    pub req: Option<String>,
}

/// The kind name of commit records.
pub const COMMIT: &str = "commit";

/// An envelope with its body content.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    /// The envelope.
    pub envelope: Envelope,
    /// The body content; `None` for commit records.
    pub content: Option<Value>,
}

/// Why the log could not be used.
#[derive(Debug, Clone, PartialEq)]
pub enum LogError {
    /// An operating-system I/O failure.
    Io(String),
    /// The log fails verification at this lsn.
    Corrupt {
        /// First lsn that fails.
        lsn: u64,
        /// What failed.
        reason: String,
    },
    /// Another process holds the store.
    Locked,
    /// The store refuses further writes after a failed append; reopen it.
    Poisoned,
}

impl fmt::Display for LogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LogError::Io(msg) => write!(f, "i/o error: {msg}"),
            LogError::Corrupt { lsn, reason } => write!(f, "log corrupt at lsn {lsn}: {reason}"),
            LogError::Locked => write!(f, "the store is locked by another process"),
            LogError::Poisoned => write!(f, "a write failed; reopen the store"),
        }
    }
}

impl std::error::Error for LogError {}

impl From<std::io::Error> for LogError {
    fn from(err: std::io::Error) -> Self {
        LogError::Io(err.to_string())
    }
}

/// Append-only storage of committed transactions.
pub trait Log {
    /// Appends one transaction whose last record is its commit, and returns
    /// only once the commit is durable. Returns the records as stored, with
    /// body references filled in.
    fn append(&mut self, records: Vec<Record>) -> Result<Vec<Record>, LogError>;

    /// Every committed record, in lsn order.
    fn scan(&self) -> Result<Vec<Record>, LogError>;

    /// Walks the hash chain; returns the number of records checked.
    fn verify(&self) -> Result<u64, LogError>;
}
