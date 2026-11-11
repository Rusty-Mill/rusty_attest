//! An in-memory log for tests: no files, no hash chain, no body references.

use crate::domain::log::{Log, LogError, Record, COMMIT};

/// Committed records held in a vector.
#[derive(Debug, Default, Clone)]
pub struct MemoryLog {
    records: Vec<Record>,
}

impl MemoryLog {
    /// An empty log.
    pub fn new() -> Self {
        MemoryLog::default()
    }
}

impl Log for MemoryLog {
    fn append(&mut self, records: Vec<Record>) -> Result<Vec<Record>, LogError> {
        if records.last().map(|r| r.envelope.kind.as_str()) != Some(COMMIT) {
            return Err(LogError::Io(
                "a transaction must end with a commit record".into(),
            ));
        }
        self.records.extend(records.iter().cloned());
        Ok(records)
    }

    fn scan(&self) -> Result<Vec<Record>, LogError> {
        Ok(self.records.clone())
    }

    fn verify(&self) -> Result<u64, LogError> {
        Ok(self.records.len() as u64)
    }
}
