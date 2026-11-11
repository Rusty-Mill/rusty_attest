//! The file store: hash-chained envelope segments, body segments and a
//! lock file under one data directory (D12, D30-D32, D46).

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};

use super::frame::{self, Scan, GENESIS, HASH};
use crate::domain::log::{BodyRef, Log, LogError, Record};

/// Store settings.
#[derive(Debug, Clone, Copy)]
pub struct StoreConfig {
    /// A segment rolls over before a write once it reaches this size.
    pub segment_bytes: u64,
}

impl Default for StoreConfig {
    fn default() -> Self {
        StoreConfig {
            segment_bytes: 64 << 20,
        }
    }
}

/// The segment being appended to.
#[derive(Debug)]
struct Active {
    number: u32,
    file: File,
    len: u64,
}

/// A store in `<data_dir>`, held exclusively while open.
#[derive(Debug)]
pub struct FileStore {
    dir: PathBuf,
    config: StoreConfig,
    _lock: File,
    log: Active,
    bodies: Active,
    last_hash: [u8; HASH],
    poisoned: bool,
}

const LOG_DIR: &str = "log";
const BODY_DIR: &str = "bodies";

impl FileStore {
    /// Opens or creates the store, recovering a torn tail. Refuses with
    /// `Corrupt` if the log fails verification before its tail.
    pub fn open(dir: &Path, config: StoreConfig) -> Result<FileStore, LogError> {
        fs::create_dir_all(dir)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("LOCK"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(LogError::Locked),
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }
        for sub in [LOG_DIR, BODY_DIR] {
            if !dir.join(sub).exists() {
                fs::create_dir(dir.join(sub))?;
                sync_dir(dir)?;
            }
        }
        recover(dir)?;
        let (_, last_hash) = read_all(dir)?;
        let log = open_active(&dir.join(LOG_DIR))?;
        let bodies = open_active(&dir.join(BODY_DIR))?;
        Ok(FileStore {
            dir: dir.to_path_buf(),
            config,
            _lock: lock,
            log,
            bodies,
            last_hash,
            poisoned: false,
        })
    }

    fn roll(&mut self) -> Result<(), LogError> {
        for (active, sub) in [(&mut self.log, LOG_DIR), (&mut self.bodies, BODY_DIR)] {
            if active.len >= self.config.segment_bytes {
                *active = create_segment(&self.dir.join(sub), active.number + 1)?;
            }
        }
        Ok(())
    }

    fn write_txn(&mut self, mut records: Vec<Record>) -> Result<Vec<Record>, LogError> {
        self.roll()?;
        let mut bodies = Vec::new();
        for record in &mut records {
            let Some(content) = &record.content else {
                continue;
            };
            let key =
                rusty_rand::bytes(32).map_err(|e| LogError::Io(format!("random key: {e:?}")))?;
            let (frame, len, mac) = frame::encode_body(&key, content);
            let off = self.bodies.len + bodies.len() as u64;
            record.envelope.body = Some(BodyRef {
                mac,
                seg: self.bodies.number,
                off,
                len,
            });
            bodies.extend(frame);
        }
        let mut envelopes = Vec::new();
        let mut hash = self.last_hash;
        for record in &records {
            let (frame, next) = frame::encode_log(&record.envelope, &hash).map_err(LogError::Io)?;
            envelopes.extend(frame);
            hash = next;
        }
        append(&mut self.bodies, &bodies)?;
        append(&mut self.log, &envelopes)?;
        self.last_hash = hash;
        Ok(records)
    }
}

impl Log for FileStore {
    fn append(&mut self, records: Vec<Record>) -> Result<Vec<Record>, LogError> {
        if self.poisoned {
            return Err(LogError::Poisoned);
        }
        let result = self.write_txn(records);
        self.poisoned = result.is_err();
        result
    }

    fn scan(&self) -> Result<Vec<Record>, LogError> {
        read_all(&self.dir).map(|(records, _)| records)
    }

    fn verify(&self) -> Result<u64, LogError> {
        read_all(&self.dir).map(|(records, _)| records.len() as u64)
    }
}

fn append(active: &mut Active, bytes: &[u8]) -> Result<(), LogError> {
    if bytes.is_empty() {
        return Ok(());
    }
    active.file.write_all(bytes)?;
    active.file.sync_all()?;
    active.len += bytes.len() as u64;
    Ok(())
}

/// Segment files of a directory, by number.
fn segments(dir: &Path) -> Result<Vec<(u32, PathBuf)>, LogError> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let number = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".seg"))
            .and_then(|n| n.parse::<u32>().ok());
        if let Some(number) = number {
            out.push((number, path));
        }
    }
    out.sort();
    Ok(out)
}

fn segment_path(dir: &Path, number: u32) -> PathBuf {
    dir.join(format!("{number:06}.seg"))
}

fn create_segment(dir: &Path, number: u32) -> Result<Active, LogError> {
    let file = OpenOptions::new()
        .create_new(true)
        .append(true)
        .open(segment_path(dir, number))?;
    sync_dir(dir)?;
    Ok(Active {
        number,
        file,
        len: 0,
    })
}

fn open_active(dir: &Path) -> Result<Active, LogError> {
    let Some((number, path)) = segments(dir)?.pop() else {
        return create_segment(dir, 1);
    };
    let file = OpenOptions::new().append(true).open(path)?;
    let len = file.metadata()?.len();
    Ok(Active { number, file, len })
}

fn read_segments(dir: &Path) -> Result<Vec<(u32, Vec<u8>)>, LogError> {
    segments(dir)?
        .into_iter()
        .map(|(n, path)| Ok((n, fs::read(path)?)))
        .collect()
}

/// D31: truncates a torn tail, or refuses to open a corrupt log.
fn recover(dir: &Path) -> Result<(), LogError> {
    let log_dir = dir.join(LOG_DIR);
    let segs = read_segments(&log_dir)?;
    let bytes: Vec<Vec<u8>> = segs.iter().map(|(_, b)| b.clone()).collect();
    let scan = Scan::new(&bytes);
    if !scan.is_torn(&bytes) {
        let reason = scan
            .bad
            .as_ref()
            .map(|b| b.reason.clone())
            .unwrap_or_default();
        return Err(LogError::Corrupt {
            lsn: scan.last_lsn() + 1,
            reason,
        });
    }
    let commit = scan.last_commit().map(|i| &scan.frames[i]);
    for (i, (number, data)) in segs.iter().enumerate() {
        let keep = match commit {
            Some(c) if i < c.segment => continue,
            Some(c) if i == c.segment => c.end,
            _ => 0,
        };
        truncate(&segment_path(&log_dir, *number), data.len() as u64, keep)?;
    }
    let committed = commit.map_or(0, |c| c.envelope.lsn);
    let body_dir = dir.join(BODY_DIR);
    for (number, path) in segments(&body_dir)? {
        let keep = scan
            .frames
            .iter()
            .filter(|f| f.envelope.lsn <= committed)
            .filter_map(|f| f.envelope.body.as_ref())
            .filter(|b| b.seg == number)
            .map(|b| b.off + frame::body_frame_len(b.len))
            .max()
            .unwrap_or(0);
        truncate(&path, fs::metadata(&path)?.len(), keep)?;
    }
    Ok(())
}

fn truncate(path: &Path, len: u64, keep: u64) -> Result<(), LogError> {
    if len <= keep {
        return Ok(());
    }
    let file = OpenOptions::new().write(true).open(path)?;
    file.set_len(keep)?;
    file.sync_all()?;
    Ok(())
}

/// Every committed record with its body, verifying the chain and each mac.
fn read_all(dir: &Path) -> Result<(Vec<Record>, [u8; HASH]), LogError> {
    let segs = read_segments(&dir.join(LOG_DIR))?;
    let bytes: Vec<Vec<u8>> = segs.into_iter().map(|(_, b)| b).collect();
    let scan = Scan::new(&bytes);
    if let Some(bad) = &scan.bad {
        return Err(LogError::Corrupt {
            lsn: scan.last_lsn() + 1,
            reason: bad.reason.clone(),
        });
    }
    let bodies: Vec<(u32, Vec<u8>)> = read_segments(&dir.join(BODY_DIR))?;
    let last_hash = scan.frames.last().map_or(GENESIS, |f| f.hash);
    let committed = scan.last_commit().map_or(0, |i| i + 1);
    let records = scan.frames[..committed]
        .iter()
        .map(|f| {
            let env = f.envelope.clone();
            let content = match &env.body {
                None => None,
                Some(b) => {
                    let seg = bodies
                        .iter()
                        .find(|(n, _)| *n == b.seg)
                        .map(|(_, d)| d.as_slice())
                        .unwrap_or_default();
                    let content = frame::decode_body(seg, b.off as usize, b.len as usize, &b.mac)
                        .map_err(|reason| LogError::Corrupt {
                        lsn: env.lsn,
                        reason,
                    })?;
                    Some(content)
                }
            };
            Ok(Record {
                envelope: env,
                content,
            })
        })
        .collect::<Result<Vec<_>, LogError>>()?;
    Ok((records, last_hash))
}

#[cfg(unix)]
fn sync_dir(dir: &Path) -> Result<(), LogError> {
    File::open(dir)?.sync_all()?;
    Ok(())
}

#[cfg(not(unix))]
fn sync_dir(_dir: &Path) -> Result<(), LogError> {
    Ok(()) // Windows cannot sync a directory handle (D46).
}
