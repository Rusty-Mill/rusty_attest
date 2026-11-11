//! Shared helpers for the integration tests.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use attest::domain::json::to_json;
use attest::store::{FileStore, StoreConfig};
use attest::{Ctx, Kernel, Log, Timestamp};
use rusty_serde::Value;

/// The fixture corpus: one request per line, all by writer `fixture`.
pub const CORPUS: &str = include_str!("../../../../fixtures/corpus.jsonl");

/// A directory removed on drop.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(name: &str) -> TempDir {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("attest-{name}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Copies a store directory, minus its lock.
pub fn copy_store(from: &Path, to: &Path) {
    for sub in ["log", "bodies"] {
        fs::create_dir_all(to.join(sub)).unwrap();
        for entry in fs::read_dir(from.join(sub)).unwrap() {
            let entry = entry.unwrap();
            fs::copy(entry.path(), to.join(sub).join(entry.file_name())).unwrap();
        }
    }
}

pub fn open(dir: &Path) -> Kernel<FileStore> {
    Kernel::open(FileStore::open(dir, StoreConfig::default()).unwrap()).unwrap()
}

pub fn at() -> Timestamp {
    Timestamp::parse("2026-11-11T22:00:00Z").unwrap()
}

pub fn parse(text: &str) -> Value {
    rusty_serde::json::from_str(text).unwrap()
}

/// Sends one request as `writer` and returns the response.
pub fn call<L: Log>(k: &mut Kernel<L>, writer: &str, request: &str) -> Value {
    let ctx = Ctx {
        writer: Some(writer),
        now: at(),
    };
    parse(&k.handle_json(request, &ctx))
}

/// Sends a request that must succeed.
pub fn ok<L: Log>(k: &mut Kernel<L>, writer: &str, request: &str) -> Value {
    let r = call(k, writer, request);
    assert_eq!(
        r.get("ok"),
        Some(&Value::Bool(true)),
        "{request}\n=> {}",
        to_json(&r)
    );
    r
}

/// Sends a request that must be refused with `code`; returns the error.
pub fn refused<L: Log>(k: &mut Kernel<L>, writer: &str, request: &str, code: &str) -> Value {
    let r = call(k, writer, request);
    let error = r.get("error").cloned().unwrap_or(Value::Null);
    assert_eq!(
        error.get("code").and_then(Value::as_str),
        Some(code),
        "{request}\n=> {}",
        to_json(&r)
    );
    error
}

pub fn load_corpus<L: Log>(k: &mut Kernel<L>) {
    for line in CORPUS.lines().filter(|l| !l.trim().is_empty()) {
        ok(k, "fixture", line);
    }
}

pub fn str_at<'a>(v: &'a Value, path: &[&str]) -> Option<&'a str> {
    at_path(v, path).and_then(Value::as_str)
}

pub fn at_path<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter()
        .try_fold(v, |v, key| match key.parse::<usize>() {
            Ok(i) => v.as_seq().and_then(|s| s.get(i)),
            Err(_) => v.get(key),
        })
}

pub fn snapshot(v: &Value) -> u64 {
    v.get("snapshot").and_then(Value::as_u64).unwrap()
}
