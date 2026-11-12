//! The kernel: nine operations over a [`Log`], JSON in and JSON out.

use rusty_serde::Value;

use super::catalog::{self, Declared};
use super::describe::{self, CONTRACT, DEFAULT_BUDGET};
use super::index::Index;
use super::json::{canonical, digest, obj, to_json, Fields};
use super::log::{Envelope, Log, LogError, Record, COMMIT};
use super::object::{Content, Kind};
use super::read::{self, Query};
use super::refusal::Refusal;
use super::time::Timestamp;
use super::write::{object_id, validate};

/// What the adapter supplies with each request.
#[derive(Debug, Clone, Copy)]
pub struct Ctx<'a> {
    /// The writer string; required for writes, unauthenticated (D19).
    pub writer: Option<&'a str>,
    /// Recorded time for anything written.
    pub now: Timestamp,
}

/// A successful operation: its snapshot and response fields.
struct Reply {
    snapshot: u64,
    fields: Vec<(String, Value)>,
}

/// The single-node kernel.
pub struct Kernel<L: Log> {
    log: L,
    index: Index,
}

impl<L: Log> Kernel<L> {
    /// Opens the kernel, building every index from the log.
    pub fn open(log: L) -> Result<Self, LogError> {
        let index = Index::build(log.scan()?)?;
        Ok(Kernel { log, index })
    }

    /// The current snapshot.
    pub fn snapshot(&self) -> u64 {
        self.index.last_commit
    }

    /// Gives the log back, closing the kernel.
    pub fn into_log(self) -> L {
        self.log
    }

    /// Handles one request line and returns one response line.
    pub fn handle_json(&mut self, line: &str, ctx: &Ctx) -> String {
        let response = match rusty_serde::json::from_str::<Value>(line) {
            Ok(request) => self.handle(&request, ctx),
            Err(err) => {
                let refusal = Refusal::new("bad_json", "", format!("not valid JSON: {err}"))
                    .with_example(describe::example("describe"));
                self.respond(Value::Null, self.snapshot(), Err(refusal))
            }
        };
        to_json(&response)
    }

    /// Handles one request.
    pub fn handle(&mut self, request: &Value, ctx: &Ctx) -> Value {
        let op = request
            .get("op")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let result = Fields::new(request, "").and_then(|f| self.dispatch(&op, f, ctx));
        let snapshot = match &result {
            Ok(reply) => reply.snapshot,
            Err(_) => self.snapshot(),
        };
        let op_value = if op.is_empty() {
            Value::Null
        } else {
            op.as_str().into()
        };
        let result = result.map(|r| r.fields).map_err(|mut refusal| {
            if refusal.example.is_none() {
                refusal.example = Some(describe::example(&op));
            }
            refusal
        });
        self.respond(op_value, snapshot, result)
    }

    /// The response envelope for a refusal an adapter raised before the
    /// request reached the kernel, such as a conflicting `op` (D61, D63).
    pub fn refuse(&self, op: &str, refusal: Refusal) -> Value {
        let refusal = match refusal.example {
            Some(_) => refusal,
            None => refusal.with_example(describe::example(op)),
        };
        self.respond(op.into(), self.snapshot(), Err(refusal))
    }

    fn respond(
        &self,
        op: Value,
        snapshot: u64,
        result: Result<Vec<(String, Value)>, Refusal>,
    ) -> Value {
        let mut out = obj([
            ("ok", result.is_ok().into()),
            ("op", op),
            ("mode", "exact".into()),
            ("snapshot", snapshot.into()),
            ("contract", CONTRACT.into()),
        ]);
        match result {
            Ok(fields) => fields.into_iter().for_each(|(k, v)| {
                out.insert(k, v);
            }),
            Err(refusal) => {
                out.insert("error", refusal.to_value());
            }
        }
        out
    }

    fn dispatch(&mut self, op: &str, mut f: Fields, ctx: &Ctx) -> Result<Reply, Refusal> {
        f.get("op");
        match op {
            "describe" => self.describe(f),
            "declare_predicate" => self.declare(Kind::Predicate, f, ctx),
            "declare_entity" => self.declare(Kind::Entity, f, ctx),
            "write" => self.write(f, ctx),
            "read_exact" => self.read_exact(f),
            "get" => self.get(f),
            "snapshot" => f.finish().map(|()| self.reply(vec![])),
            "verify" => f.finish().map(|()| self.verify()),
            "rebuild_indexes" => {
                f.finish()?;
                self.rebuild_indexes()
            }
            _ => Err(Refusal::new(
                "unknown_op",
                "op",
                format!("`op` must be one of: {}", describe::op_names().join(", ")),
            )),
        }
    }

    fn reply(&self, fields: Vec<(&str, Value)>) -> Reply {
        Reply {
            snapshot: self.snapshot(),
            fields: fields
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
        }
    }

    fn describe(&self, mut f: Fields) -> Result<Reply, Refusal> {
        let budget = f.opt_u64("budget_bytes")?.unwrap_or(DEFAULT_BUDGET);
        let handle = f.opt_string("handle")?;
        f.finish()?;
        let snapshot = self.snapshot();
        let wrap =
            |fields: Vec<(String, Value)>| self.respond("describe".into(), snapshot, Ok(fields));
        let full = describe::describe(&self.index, budget, handle.as_deref(), wrap)?;
        let fields = match full {
            // Drop the five envelope fields `respond` adds back below.
            Value::Map(entries) => entries.into_iter().skip(5).collect(),
            _ => Vec::new(),
        };
        Ok(Reply { snapshot, fields })
    }

    fn declare(&mut self, kind: Kind, mut f: Fields, ctx: &Ctx) -> Result<Reply, Refusal> {
        let writer = writer(ctx)?;
        let content = Content::read(kind, &mut f)?;
        let allow_similar = kind == Kind::Predicate && f.flag("allow_similar")?;
        f.finish()?;
        let declared = match &content {
            Content::Predicate(p) => catalog::declare_predicate(&self.index, p, allow_similar)?,
            Content::Entity(e) => catalog::declare_entity(&self.index, e)?,
            _ => return Err(Refusal::new("bad_value", "op", "not a declaration")),
        };
        let created = declared == Declared::New;
        if created {
            self.commit(vec![content.clone()], writer, ctx.now, None)?;
        }
        Ok(self.reply(vec![
            (kind.name(), content.to_value()),
            ("created", created.into()),
        ]))
    }

    fn write(&mut self, mut f: Fields, ctx: &Ctx) -> Result<Reply, Refusal> {
        let writer = writer(ctx)?;
        let batch = f.need("batch")?;
        let items = batch
            .as_seq()
            .ok_or_else(|| Refusal::new("bad_type", "batch", "expected a list of objects"))?;
        let key = f.string("idem_key").map_err(|r| match r.code {
            "missing_field" => Refusal::new(
                "idem_missing",
                "idem_key",
                "every write needs an idem_key; reuse it when retrying",
            ),
            _ => r,
        })?;
        f.finish()?;
        let req = digest(batch);
        if let Some((stored, txn)) = self.index.idem(writer, &key) {
            if *stored != req {
                return Err(Refusal::new(
                    "idem_mismatch",
                    "idem_key",
                    "this key was used for a different request; use a new key for a new write",
                ));
            }
            return self.receipt(*txn);
        }
        let contents = validate(&self.index, items, writer, self.index.last_lsn + 1)?;
        let txn = self.commit(contents, writer, ctx.now, Some((key, req)))?;
        self.receipt(txn)
    }

    /// Appends one transaction and indexes it once durable.
    fn commit(
        &mut self,
        contents: Vec<Content>,
        writer: &str,
        at: Timestamp,
        idem: Option<(String, String)>,
    ) -> Result<u64, Refusal> {
        let txn = self.index.last_txn + 1;
        let first = self.index.last_lsn + 1;
        let at = at.format();
        let envelope = |lsn: u64, kind: Kind, id: String| Envelope {
            lsn,
            txn,
            kind: kind.name().to_string(),
            id,
            body: None,
            writer: writer.to_string(),
            at: at.clone(),
            idem: None,
            req: None,
        };
        let mut records: Vec<Record> = contents
            .iter()
            .enumerate()
            .map(|(i, content)| {
                let lsn = first + i as u64;
                let id = match content {
                    Content::Predicate(p) => p.id.clone(),
                    Content::Entity(e) => e.id.clone(),
                    other => object_id(other.kind(), lsn),
                };
                Record {
                    envelope: envelope(lsn, content.kind(), id),
                    content: Some(canonical(&content.to_value())),
                }
            })
            .collect();
        let commit_lsn = first + records.len() as u64;
        records.push(Record {
            envelope: envelope(
                commit_lsn,
                Kind::Commit,
                object_id(Kind::Commit, commit_lsn),
            ),
            content: None,
        });
        if let (Some((key, req)), Some(first)) = (idem, records.first_mut()) {
            first.envelope.idem = Some(key);
            first.envelope.req = Some(req);
        }
        let stored = self.log.append(records).map_err(log_refusal)?;
        debug_assert_eq!(
            stored.last().map(|r| r.envelope.kind.as_str()),
            Some(COMMIT)
        );
        self.index.apply(&stored).map_err(log_refusal)?;
        Ok(txn)
    }

    /// The receipt of a committed transaction, recomputed from the index.
    fn receipt(&self, txn: u64) -> Result<Reply, Refusal> {
        let t = self.index.txn(txn).ok_or_else(|| {
            Refusal::new("io_error", "", format!("transaction {txn} is not indexed"))
        })?;
        let conflicts: Vec<Value> = t
            .ids
            .iter()
            .map(|id| (id, self.index.disputes(id, t.commit)))
            .filter(|(_, d)| !d.is_empty())
            .map(|(id, d)| obj([("id", id.as_str().into()), ("disputed_with", d.into())]))
            .collect();
        Ok(Reply {
            snapshot: t.commit,
            fields: vec![
                ("txn".to_string(), txn.into()),
                ("ids".to_string(), t.ids.clone().into()),
                ("conflicts".to_string(), conflicts.into()),
            ],
        })
    }

    fn snapshot_arg(&self, f: &mut Fields, op: &str) -> Result<u64, Refusal> {
        let Some(s) = f.opt_u64("snapshot")? else {
            return Ok(self.snapshot());
        };
        if s <= self.snapshot() && self.index.is_snapshot(s) {
            return Ok(s);
        }
        let mut example = describe::example(op);
        example.insert("snapshot", self.snapshot());
        Err(Refusal::new(
            "bad_snapshot",
            "snapshot",
            format!(
                "a snapshot is a commit lsn from a previous response; the current one is {}",
                self.snapshot()
            ),
        )
        .with_example(example))
    }

    fn read_exact(&self, mut f: Fields) -> Result<Reply, Refusal> {
        let query = f.get("query");
        let snapshot = self.snapshot_arg(&mut f, "read_exact")?;
        f.finish()?;
        let query = Query::parse(&self.index, query, snapshot)?;
        Ok(Reply {
            snapshot,
            fields: read::read_exact(&self.index, &query, snapshot),
        })
    }

    fn get(&self, mut f: Fields) -> Result<Reply, Refusal> {
        let id = f.string("id")?;
        let snapshot = self.snapshot_arg(&mut f, "get")?;
        f.finish()?;
        Ok(Reply {
            snapshot,
            fields: read::get(&self.index, &id, snapshot)?,
        })
    }

    fn verify(&self) -> Reply {
        let fields = match self.log.verify() {
            Ok(records) => vec![("verified", true.into()), ("records", records.into())],
            Err(LogError::Corrupt { lsn, reason }) => vec![
                ("verified", false.into()),
                (
                    "failure",
                    obj([("lsn", lsn.into()), ("reason", reason.into())]),
                ),
            ],
            Err(other) => vec![
                ("verified", false.into()),
                (
                    "failure",
                    obj([("lsn", Value::Null), ("reason", other.to_string().into())]),
                ),
            ],
        };
        self.reply(fields)
    }

    fn rebuild_indexes(&mut self) -> Result<Reply, Refusal> {
        self.index = Index::build(self.log.scan().map_err(log_refusal)?).map_err(log_refusal)?;
        Ok(self.reply(vec![
            ("rebuilt", true.into()),
            ("objects", (self.index.object_count() as u64).into()),
        ]))
    }
}

fn writer<'a>(ctx: &Ctx<'a>) -> Result<&'a str, Refusal> {
    let w = ctx.writer.ok_or_else(|| {
        Refusal::new(
            "writer_missing",
            "",
            "writes need a writer; start the adapter with --writer <name>",
        )
    })?;
    if w.is_empty() || w.chars().count() > 128 || w.chars().any(char::is_control) {
        return Err(Refusal::new(
            "bad_writer",
            "",
            "a writer is 1-128 characters with no control characters",
        ));
    }
    Ok(w)
}

/// The response for a store that failed to open: a refusal with no op or
/// snapshot, carrying the lsn when the log is corrupt.
pub fn open_failure(err: LogError) -> Value {
    let lsn = match &err {
        LogError::Corrupt { lsn, .. } => Value::from(*lsn),
        _ => Value::Null,
    };
    let mut error = log_refusal(err).to_value();
    error.insert("lsn", lsn);
    obj([
        ("ok", false.into()),
        ("op", Value::Null),
        ("mode", "exact".into()),
        ("snapshot", Value::Null),
        ("contract", CONTRACT.into()),
        ("error", error),
    ])
}

fn log_refusal(err: LogError) -> Refusal {
    let code = match err {
        LogError::Corrupt { .. } => "corrupt",
        LogError::Locked => "locked",
        LogError::Io(_) | LogError::Poisoned => "io_error",
    };
    Refusal::new(code, "", err.to_string())
}
