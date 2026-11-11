//! In-memory indexes, rebuilt from the log, and the rules computed on them:
//! conflict, support and supersession, all at a snapshot.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::log::{Envelope, LogError, Record, COMMIT};
use super::object::{Assertion, Cardinality, Content, Entity, Interval, Kind, Predicate};

/// A committed object with its envelope.
#[derive(Debug, Clone, PartialEq)]
pub struct Stored {
    /// As written to the log.
    pub envelope: Envelope,
    /// Decoded body.
    pub content: Content,
}

impl Stored {
    /// The assertion, if this is one.
    pub fn assertion(&self) -> Option<&Assertion> {
        match &self.content {
            Content::Assertion(a) => Some(a),
            _ => None,
        }
    }
}

/// What a past transaction wrote, for replaying its receipt.
#[derive(Debug, Clone, PartialEq)]
pub struct Txn {
    /// Object ids in batch order.
    pub ids: Vec<String>,
    /// Lsn of its commit record.
    pub commit: u64,
}

/// Every index the kernel keeps. Nothing here is persisted.
#[derive(Debug, Default)]
pub struct Index {
    objects: Vec<Stored>,
    by_id: HashMap<String, usize>,
    by_subject_predicate: HashMap<(String, String), Vec<usize>>,
    superseded_by: HashMap<String, (String, u64)>,
    predicates: BTreeMap<String, Predicate>,
    entities: BTreeMap<String, Entity>,
    aliases: HashMap<String, String>,
    idem: HashMap<(String, String), (String, u64)>,
    txns: HashMap<u64, Txn>,
    commits: HashSet<u64>,
    /// Lsn of the last commit record: the current snapshot.
    pub last_commit: u64,
    /// Last lsn used.
    pub last_lsn: u64,
    /// Last transaction number used.
    pub last_txn: u64,
}

impl Index {
    /// Builds the indexes from every committed record.
    pub fn build(records: Vec<Record>) -> Result<Index, LogError> {
        let mut index = Index::default();
        let mut pending = Vec::new();
        for record in records {
            let is_commit = record.envelope.kind == COMMIT;
            pending.push(record);
            if is_commit {
                index.apply(&pending)?;
                pending.clear();
            }
        }
        match pending.first() {
            None => Ok(index),
            Some(r) => Err(corrupt(&r.envelope, "records after the last commit")),
        }
    }

    /// Adds one committed transaction, ending in its commit record.
    pub fn apply(&mut self, records: &[Record]) -> Result<(), LogError> {
        let mut ids = Vec::new();
        for record in records {
            let env = &record.envelope;
            if env.lsn != self.last_lsn + 1 {
                return Err(corrupt(env, "lsn out of sequence"));
            }
            self.last_lsn = env.lsn;
            self.last_txn = env.txn;
            if let (Some(key), Some(req)) = (&env.idem, &env.req) {
                self.idem
                    .insert((env.writer.clone(), key.clone()), (req.clone(), env.txn));
            }
            if env.kind == COMMIT {
                self.last_commit = env.lsn;
                self.commits.insert(env.lsn);
                self.txns.insert(
                    env.txn,
                    Txn {
                        ids: std::mem::take(&mut ids),
                        commit: env.lsn,
                    },
                );
                continue;
            }
            let kind = Kind::parse(&env.kind).ok_or_else(|| corrupt(env, "unknown kind"))?;
            let body = record
                .content
                .as_ref()
                .ok_or_else(|| corrupt(env, "missing body"))?;
            let content = Content::from_stored(kind, body)
                .map_err(|r| corrupt(env, &format!("body field {}: {}", r.field, r.message)))?;
            if Kind::OBJECTS.contains(&kind) {
                ids.push(env.id.clone());
            }
            self.insert(Stored {
                envelope: env.clone(),
                content,
            });
        }
        Ok(())
    }

    fn insert(&mut self, stored: Stored) {
        let lsn = stored.envelope.lsn;
        let id = stored.envelope.id.clone();
        match &stored.content {
            Content::Predicate(p) => {
                self.predicates.insert(p.id.clone(), p.clone());
                return;
            }
            Content::Entity(e) => {
                self.aliases.insert(e.id.clone(), e.id.clone());
                for alias in &e.aliases {
                    self.aliases.insert(alias.clone(), e.id.clone());
                }
                self.entities.insert(e.id.clone(), e.clone());
                return;
            }
            Content::Assertion(a) => {
                let key = (a.subject.clone(), a.predicate.clone());
                self.by_subject_predicate
                    .entry(key)
                    .or_default()
                    .push(self.objects.len());
                if let Some(old) = &a.supersedes {
                    self.superseded_by.insert(old.clone(), (id.clone(), lsn));
                }
            }
            _ => {}
        }
        self.by_id.insert(id, self.objects.len());
        self.objects.push(stored);
    }

    /// Objects in lsn order, up to and including `snapshot`.
    pub fn objects_at(&self, snapshot: u64) -> impl Iterator<Item = &Stored> {
        self.objects
            .iter()
            .take_while(move |o| o.envelope.lsn <= snapshot)
    }

    /// One object by id, if visible at `snapshot`.
    pub fn object(&self, id: &str, snapshot: u64) -> Option<&Stored> {
        let stored = self.objects.get(*self.by_id.get(id)?)?;
        (stored.envelope.lsn <= snapshot).then_some(stored)
    }

    /// A declared predicate.
    pub fn predicate(&self, id: &str) -> Option<&Predicate> {
        self.predicates.get(id)
    }

    /// Every declared predicate, by id.
    pub fn predicates(&self) -> impl Iterator<Item = &Predicate> {
        self.predicates.values()
    }

    /// A declared entity.
    pub fn entity(&self, id: &str) -> Option<&Entity> {
        self.entities.get(id)
    }

    /// The entity an exact alias (or id) names.
    pub fn resolve_alias(&self, alias: &str) -> Option<&str> {
        self.aliases.get(alias).map(String::as_str)
    }

    /// Every alias and entity id, for near-match suggestions.
    pub fn alias_names(&self) -> impl Iterator<Item = &str> {
        self.aliases.keys().map(String::as_str)
    }

    /// The request digest and transaction stored under a writer's key.
    pub fn idem(&self, writer: &str, key: &str) -> Option<&(String, u64)> {
        self.idem.get(&(writer.to_string(), key.to_string()))
    }

    /// Whether `lsn` is a valid snapshot: 0 or a commit lsn, not above current.
    pub fn is_snapshot(&self, lsn: u64) -> bool {
        lsn == 0 || self.commits.contains(&lsn)
    }

    /// Number of objects of the four object kinds.
    pub fn object_count(&self) -> usize {
        self.objects.len()
    }

    /// A committed transaction.
    pub fn txn(&self, txn: u64) -> Option<&Txn> {
        self.txns.get(&txn)
    }

    /// The assertion that replaced `id`, if it did so by `snapshot`.
    pub fn superseded_by(&self, id: &str, snapshot: u64) -> Option<&str> {
        self.superseded_by
            .get(id)
            .filter(|(_, lsn)| *lsn <= snapshot)
            .map(|(by, _)| by.as_str())
    }

    /// Ids `id` replaced, nearest first.
    pub fn supersedes_chain(&self, id: &str) -> Vec<String> {
        let mut chain = Vec::new();
        let mut next = self.assertion(id).and_then(|a| a.supersedes.clone());
        while let Some(old) = next {
            next = self.assertion(&old).and_then(|a| a.supersedes.clone());
            chain.push(old);
        }
        chain
    }

    /// Ids that replaced `id` by `snapshot`, nearest first.
    pub fn superseded_chain(&self, id: &str, snapshot: u64) -> Vec<String> {
        let mut chain = Vec::new();
        let mut current = id.to_string();
        while let Some(by) = self.superseded_by(&current, snapshot) {
            current = by.to_string();
            chain.push(current.clone());
        }
        chain
    }

    fn assertion(&self, id: &str) -> Option<&Assertion> {
        self.objects.get(*self.by_id.get(id)?)?.assertion()
    }

    /// Assertions sharing `a`'s subject and predicate at `snapshot`, minus `a`
    /// and minus any superseded by then (D38, interim answer to Q9).
    fn peers<'a>(
        &'a self,
        id: &'a str,
        a: &'a Assertion,
        snapshot: u64,
    ) -> impl Iterator<Item = (&'a Stored, &'a Assertion)> {
        let key = (a.subject.clone(), a.predicate.clone());
        self.by_subject_predicate
            .get(&key)
            .into_iter()
            .flatten()
            .filter_map(move |&i| self.objects.get(i))
            .filter(move |s| s.envelope.lsn <= snapshot && s.envelope.id != id)
            .filter(move |s| self.superseded_by(&s.envelope.id, snapshot).is_none())
            .filter_map(|s| s.assertion().map(|b| (s, b)))
    }

    fn same_context(&self, a: &Assertion, b: &Assertion) -> bool {
        let scope = self
            .predicate(&a.predicate)
            .map(|p| p.scope.as_slice())
            .unwrap_or_default();
        scope.iter().all(|k| a.qualifier(k) == b.qualifier(k))
            && Interval::overlaps(a.valid.as_ref(), b.valid.as_ref())
    }

    /// The conflict rule: ids of assertions in dispute with `id` at `snapshot`.
    pub fn disputes(&self, id: &str, snapshot: u64) -> Vec<String> {
        let Some(a) = self.assertion(id) else {
            return Vec::new();
        };
        let single = self
            .predicate(&a.predicate)
            .is_some_and(|p| p.cardinality == Cardinality::Single);
        if !single || self.superseded_by(id, snapshot).is_some() {
            return Vec::new();
        }
        let a_chain = self.supersedes_chain(id);
        self.peers(id, a, snapshot)
            .filter(|(_, b)| b.value != a.value && self.same_context(a, b))
            .map(|(s, _)| &s.envelope.id)
            .filter(|b_id| {
                !a_chain.contains(b_id) && !self.supersedes_chain(b_id).iter().any(|x| x == id)
            })
            .cloned()
            .collect()
    }

    /// Ids of assertions that corroborate `id` at `snapshot`: same value and
    /// context, disjoint non-empty evidence, a different writer.
    pub fn corroborations(&self, id: &str, snapshot: u64) -> Vec<String> {
        let (Some(a), Some(writer)) = (
            self.assertion(id),
            self.object(id, u64::MAX).map(|s| &s.envelope.writer),
        ) else {
            return Vec::new();
        };
        if a.evidence.is_empty() || self.superseded_by(id, snapshot).is_some() {
            return Vec::new();
        }
        self.peers(id, a, snapshot)
            .filter(|(s, b)| {
                b.value == a.value
                    && &s.envelope.writer != writer
                    && !b.evidence.is_empty()
                    && b.evidence.iter().all(|e| !a.evidence.contains(e))
                    && self.same_context(a, b)
            })
            .map(|(s, _)| s.envelope.id.clone())
            .collect()
    }
}

fn corrupt(env: &Envelope, reason: &str) -> LogError {
    LogError::Corrupt {
        lsn: env.lsn,
        reason: reason.to_string(),
    }
}
