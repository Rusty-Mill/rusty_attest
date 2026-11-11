//! Exact reads: `read_exact` and `get`, and how objects are rendered with
//! their engine-set fields.

use rusty_serde::Value;

use super::index::{Index, Stored};
use super::json::{canonical, obj, parse_time, Fields};
use super::object::{Assertion, Content, Interval, Kind};
use super::refusal::Refusal;
use super::time::Timestamp;

/// Default and largest page sizes.
pub const DEFAULT_LIMIT: u64 = 100;
/// Largest page a read returns.
pub const MAX_LIMIT: u64 = 1_000;

/// A parsed `read_exact` query.
#[derive(Debug, Default)]
pub struct Query {
    kind: Option<Kind>,
    subject: Option<String>,
    predicate: Option<String>,
    qualifiers: Vec<(String, Value)>,
    valid_at: Option<Timestamp>,
    include_superseded: bool,
    include_intentions: bool,
    limit: u64,
    after: u64,
}

impl Query {
    /// Parses and resolves a query at `snapshot`.
    pub fn parse(index: &Index, value: Option<&Value>, snapshot: u64) -> Result<Query, Refusal> {
        let empty = Value::Map(Vec::new());
        let mut f = Fields::new(value.unwrap_or(&empty), "query")?;
        let kind = match f.opt_string("kind")? {
            None => None,
            Some(k) => Some(
                Kind::parse(&k)
                    .filter(|k| Kind::OBJECTS.contains(k))
                    .ok_or_else(|| {
                        Refusal::new(
                            "bad_value",
                            "query.kind",
                            "must be one of: evidence, assertion, derivation, intention",
                        )
                    })?,
            ),
        };
        let mut q = Query {
            kind,
            subject: f.opt_string("subject")?,
            predicate: f.opt_string("predicate")?,
            qualifiers: f.opt_map("qualifiers")?,
            valid_at: match f.get("valid_at") {
                None => None,
                Some(v) => Some(parse_time(v, "query.valid_at")?),
            },
            include_superseded: f.flag("include_superseded")?,
            include_intentions: f.flag("include_intentions")?,
            limit: f.opt_u64("limit")?.unwrap_or(DEFAULT_LIMIT),
            after: 0,
        };
        let cursor = f.opt_string("cursor")?;
        f.finish()?;
        if !(1..=MAX_LIMIT).contains(&q.limit) {
            return Err(Refusal::new(
                "bad_value",
                "query.limit",
                format!("must be 1 to {MAX_LIMIT}"),
            ));
        }
        q.qualifiers = q
            .qualifiers
            .iter()
            .map(|(k, v)| (k.clone(), canonical(v)))
            .collect();
        q.check_filters()?;
        q.resolve(index)?;
        if let Some(cursor) = cursor {
            q.after = parse_cursor(&cursor, snapshot)?;
        }
        Ok(q)
    }

    fn assertion_filters(&self) -> Option<&'static str> {
        if self.subject.is_some() {
            Some("query.subject")
        } else if self.predicate.is_some() {
            Some("query.predicate")
        } else if !self.qualifiers.is_empty() {
            Some("query.qualifiers")
        } else if self.valid_at.is_some() {
            Some("query.valid_at")
        } else {
            None
        }
    }

    fn check_filters(&self) -> Result<(), Refusal> {
        match (self.assertion_filters(), self.kind) {
            (Some(field), Some(kind)) if kind != Kind::Assertion => Err(Refusal::new(
                "bad_filter",
                field,
                "subject, predicate, qualifiers and valid_at match assertions only; drop kind or use kind assertion",
            )),
            _ => Ok(()),
        }
    }

    fn resolve(&mut self, index: &Index) -> Result<(), Refusal> {
        if let Some(name) = &self.subject {
            let id = index.resolve_alias(name).ok_or_else(|| {
                Refusal::new(
                    "unknown_entity",
                    "query.subject",
                    "no entity has this id or alias",
                )
                .with_near(super::catalog::near_matches(name, index.alias_names()))
            })?;
            self.subject = Some(id.to_string());
        }
        if let Some(p) = &self.predicate {
            if index.predicate(p).is_none() {
                return Err(Refusal::new(
                    "unknown_predicate",
                    "query.predicate",
                    "no predicate has this id",
                )
                .with_near(super::catalog::near_matches(
                    p,
                    index.predicates().map(|q| q.id.as_str()),
                )));
            }
        }
        Ok(())
    }

    fn matches(&self, index: &Index, s: &Stored, snapshot: u64) -> bool {
        let kind = s.content.kind();
        if self.kind.is_some_and(|k| k != kind) {
            return false;
        }
        if kind == Kind::Intention && !self.include_intentions && self.kind != Some(Kind::Intention)
        {
            return false;
        }
        let Some(a) = s.assertion() else {
            return self.assertion_filters().is_none();
        };
        if !self.include_superseded && index.superseded_by(&s.envelope.id, snapshot).is_some() {
            return false;
        }
        self.subject.as_ref().is_none_or(|x| *x == a.subject)
            && self.predicate.as_ref().is_none_or(|x| *x == a.predicate)
            && self
                .qualifiers
                .iter()
                .all(|(k, v)| a.qualifier(k) == Some(v))
            && self
                .valid_at
                .is_none_or(|t| Interval::contains(a.valid.as_ref(), t))
    }
}

fn parse_cursor(cursor: &str, snapshot: u64) -> Result<u64, Refusal> {
    let bad = |msg: &str| Refusal::new("bad_cursor", "query.cursor", msg.to_string());
    let (snap, lsn) = cursor
        .split_once(':')
        .ok_or_else(|| bad("pass back the cursor of a previous page"))?;
    let (snap, lsn) = match (snap.parse::<u64>(), lsn.parse::<u64>()) {
        (Ok(s), Ok(l)) => (s, l),
        _ => return Err(bad("pass back the cursor of a previous page")),
    };
    if snap != snapshot {
        return Err(bad(&format!(
            "this cursor belongs to snapshot {snap}; read at that snapshot"
        )));
    }
    Ok(lsn)
}

/// The page of a query: total count, the objects, and the next cursor.
pub fn read_exact(index: &Index, q: &Query, snapshot: u64) -> Vec<(String, Value)> {
    let matched: Vec<&Stored> = index
        .objects_at(snapshot)
        .filter(|s| q.matches(index, s, snapshot))
        .collect();
    let page: Vec<&Stored> = matched
        .iter()
        .filter(|s| s.envelope.lsn > q.after)
        .take(q.limit as usize)
        .copied()
        .collect();
    let last_lsn = page.last().map(|s| s.envelope.lsn);
    let more = last_lsn.is_some_and(|l| matched.iter().any(|s| s.envelope.lsn > l));
    let cursor = if more {
        last_lsn.map(|l| format!("{snapshot}:{l}"))
    } else {
        None
    };
    vec![
        ("count".to_string(), (matched.len() as u64).into()),
        (
            "objects".to_string(),
            page.iter()
                .map(|s| render(index, s, snapshot, q.valid_at))
                .collect::<Vec<_>>()
                .into(),
        ),
        ("cursor".to_string(), cursor.into()),
    ]
}

/// One object with its evidence, supersession chain and body reference.
pub fn get(index: &Index, id: &str, snapshot: u64) -> Result<Vec<(String, Value)>, Refusal> {
    let stored = index.object(id, snapshot).ok_or_else(|| {
        Refusal::new(
            "not_found",
            "id",
            format!("no object `{id}` at snapshot {snapshot}"),
        )
    })?;
    let evidence: Vec<Value> = match stored.assertion() {
        Some(a) => a
            .evidence
            .iter()
            .filter_map(|e| index.object(e, snapshot))
            .map(|e| render(index, e, snapshot, None))
            .collect(),
        None => Vec::new(),
    };
    let body = stored
        .envelope
        .body
        .as_ref()
        .and_then(|b| rusty_serde::json::to_value(b).ok())
        .unwrap_or(Value::Null);
    Ok(vec![
        ("object".to_string(), render(index, stored, snapshot, None)),
        ("evidence".to_string(), evidence.into()),
        (
            "supersession".to_string(),
            obj([
                ("supersedes", index.supersedes_chain(id).into()),
                ("superseded_by", index.superseded_chain(id, snapshot).into()),
            ]),
        ),
        ("body".to_string(), body),
    ])
}

/// An object as a client sees it: envelope facts, content, engine fields.
pub fn render(index: &Index, s: &Stored, snapshot: u64, valid_at: Option<Timestamp>) -> Value {
    let env = &s.envelope;
    let mut out = obj([
        ("id", env.id.as_str().into()),
        ("kind", env.kind.as_str().into()),
        ("lsn", env.lsn.into()),
        ("txn", env.txn.into()),
        ("writer", env.writer.as_str().into()),
        ("recorded_at", env.at.as_str().into()),
    ]);
    if let Value::Map(fields) = s.content.to_value() {
        for (k, v) in fields {
            out.insert(k, v);
        }
    }
    match &s.content {
        Content::Assertion(a) => {
            out.insert(
                "epistemic",
                epistemic(index, &env.id, a, snapshot, valid_at),
            );
        }
        Content::Intention(_) => {
            out.insert("status", "proposed");
        }
        _ => {}
    }
    out
}

fn epistemic(
    index: &Index,
    id: &str,
    a: &Assertion,
    snapshot: u64,
    valid_at: Option<Timestamp>,
) -> Value {
    let captures: Vec<_> = a
        .evidence
        .iter()
        .filter_map(|e| match index.object(e, snapshot).map(|s| &s.content) {
            Some(Content::Evidence(ev)) => Some(ev.capture),
            _ => None,
        })
        .collect();
    let origin = if captures.iter().any(|c| c.is_observed()) {
        "observed"
    } else if captures.is_empty() {
        "inferred"
    } else {
        "reported"
    };
    let disputed = index.disputes(id, snapshot);
    let superseded = index.superseded_by(id, snapshot);
    let state = match (superseded, disputed.is_empty()) {
        (Some(_), _) => "superseded",
        (None, false) => "disputed",
        (None, true) => "none",
    };
    let scope = index
        .predicate(&a.predicate)
        .map(|p| p.scope.as_slice())
        .unwrap_or_default();
    let scope_values: Vec<(String, Value)> = scope
        .iter()
        .filter_map(|k| a.qualifier(k).map(|v| (k.clone(), v.clone())))
        .collect();
    let at = valid_at.map(|t| {
        if Interval::contains(a.valid.as_ref(), t) {
            "applies"
        } else {
            "outside"
        }
    });
    let mut unknowns = Vec::new();
    if a.evidence.is_empty() {
        unknowns.push("no_evidence");
    }
    if !disputed.is_empty() {
        unknowns.push("conflicting");
    }
    obj([
        ("origin", origin.into()),
        (
            "support",
            obj([
                ("evidence", (a.evidence.len() as u64).into()),
                ("corroborated_by", index.corroborations(id, snapshot).into()),
            ]),
        ),
        (
            "conflict",
            obj([
                ("state", state.into()),
                ("disputed_with", disputed.into()),
                ("superseded_by", superseded.map(str::to_string).into()),
            ]),
        ),
        (
            "applicability",
            obj([
                ("valid", a.valid.map(Interval::to_value).into()),
                ("scope", Value::Map(scope_values)),
                ("at", at.into()),
            ]),
        ),
        ("review", "unreviewed".into()),
        ("unknowns", unknowns.into()),
    ])
}
