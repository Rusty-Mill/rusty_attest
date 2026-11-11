//! Write validation: types, references and supersession, all or nothing.

use rusty_serde::Value;

use super::catalog::near_matches;
use super::describe;
use super::index::Index;
use super::json::{canonical, parse_time, Fields};
use super::object::{read_enum, Assertion, Content, Kind, ValueType};
use super::refusal::Refusal;

/// Most items one batch may hold.
pub const MAX_BATCH: usize = 1_000;

/// The id an object gets at `lsn`.
pub fn object_id(kind: Kind, lsn: u64) -> String {
    format!("{}{lsn}", kind.prefix().unwrap_or_default())
}

/// Validates a batch against the index and resolves every reference.
/// Item `i` will be stored at lsn `first_lsn + i`.
pub fn validate(
    index: &Index,
    batch: &[Value],
    writer: &str,
    first_lsn: u64,
) -> Result<Vec<Content>, Refusal> {
    if batch.is_empty() || batch.len() > MAX_BATCH {
        return Err(Refusal::new(
            "bad_value",
            "batch",
            format!("a batch holds 1 to {MAX_BATCH} items"),
        ));
    }
    let mut done: Vec<Content> = Vec::with_capacity(batch.len());
    for (i, item) in batch.iter().enumerate() {
        let path = format!("batch[{i}]");
        let mut f = Fields::new(item, &path)?;
        let kind = read_enum(&mut f, "kind", parse_object_kind, &object_kind_names())?;
        let content = Content::read(kind, &mut f)?;
        f.finish()?;
        let batch = Batch {
            index,
            done: &done,
            first_lsn,
            writer,
        };
        done.push(batch.resolve(content, &path)?);
    }
    Ok(done)
}

fn parse_object_kind(text: &str) -> Option<Kind> {
    Kind::parse(text).filter(|k| Kind::OBJECTS.contains(k))
}

fn object_kind_names() -> Vec<&'static str> {
    Kind::OBJECTS.iter().map(|k| k.name()).collect()
}

/// Items validated so far, and what they can refer to.
struct Batch<'a> {
    index: &'a Index,
    done: &'a [Content],
    first_lsn: u64,
    writer: &'a str,
}

impl Batch<'_> {
    fn resolve(&self, content: Content, path: &str) -> Result<Content, Refusal> {
        Ok(match content {
            Content::Assertion(a) => Content::Assertion(self.assertion(a, path)?),
            Content::Derivation(mut d) => {
                d.inputs = self.refs(&d.inputs, &format!("{path}.inputs"), &Kind::OBJECTS)?;
                d.outputs =
                    self.refs(&d.outputs, &format!("{path}.outputs"), &[Kind::Assertion])?;
                Content::Derivation(d)
            }
            other => other,
        })
    }

    fn assertion(&self, mut a: Assertion, path: &str) -> Result<Assertion, Refusal> {
        let predicate = self.index.predicate(&a.predicate).ok_or_else(|| {
            Refusal::new(
                "unknown_predicate",
                format!("{path}.predicate"),
                "declare the predicate first with declare_predicate",
            )
            .with_near(near_matches(
                &a.predicate,
                self.index.predicates().map(|p| p.id.as_str()),
            ))
            .with_example(describe::example("declare_predicate"))
        })?;
        a.subject = self.entity(&a.subject, &format!("{path}.subject"))?;
        a.value = self.value(predicate.value_type, &a.value, &format!("{path}.value"))?;
        a.evidence = self.refs(&a.evidence, &format!("{path}.evidence"), &[Kind::Evidence])?;
        if let Some(old) = &a.supersedes {
            let field = format!("{path}.supersedes");
            let id = self.reference(old, &field, &[Kind::Assertion])?;
            self.check_supersede(&a, &id, &field)?;
            a.supersedes = Some(id);
        }
        Ok(a)
    }

    fn entity(&self, name: &str, field: &str) -> Result<String, Refusal> {
        match self.index.resolve_alias(name) {
            Some(id) => Ok(id.to_string()),
            None => Err(Refusal::new(
                "unknown_entity",
                field,
                "declare the entity first with declare_entity",
            )
            .with_near(near_matches(name, self.index.alias_names()))
            .with_example(describe::example("declare_entity"))),
        }
    }

    fn value(&self, ty: ValueType, value: &Value, field: &str) -> Result<Value, Refusal> {
        let ok = match (ty, value) {
            (ValueType::String, Value::String(_))
            | (ValueType::Bool, Value::Bool(_))
            | (ValueType::Json, _) => true,
            (ValueType::Number, Value::Int(_) | Value::UInt(_) | Value::Float(_)) => true,
            (ValueType::Time, _) => return Ok(Value::String(parse_time(value, field)?.format())),
            (ValueType::Entity, Value::String(name)) => {
                return Ok(Value::String(self.entity(name, field)?))
            }
            _ => false,
        };
        if !ok {
            let message = format!("the predicate's value_type is {}", ty.name());
            return Err(Refusal::new("bad_type", field, message));
        }
        Ok(canonical(value))
    }

    fn refs(&self, refs: &[String], field: &str, kinds: &[Kind]) -> Result<Vec<String>, Refusal> {
        refs.iter()
            .enumerate()
            .map(|(i, r)| self.reference(r, &format!("{field}[{i}]"), kinds))
            .collect()
    }

    /// An object id, or `#n` for item n of this batch, of one of `kinds`.
    fn reference(&self, r: &str, field: &str, kinds: &[Kind]) -> Result<String, Refusal> {
        let kind = match r.strip_prefix('#') {
            Some(n) => n
                .parse::<usize>()
                .ok()
                .and_then(|n| self.done.get(n).map(|c| (n, c.kind()))),
            None => None,
        };
        let (id, kind) = match (r.starts_with('#'), kind) {
            (true, Some((n, kind))) => (object_id(kind, self.first_lsn + n as u64), kind),
            (true, None) => {
                return Err(Refusal::new(
                    "unknown_reference",
                    field,
                    "\"#n\" must name an earlier item of this batch",
                ));
            }
            (false, _) => match self.index.object(r, u64::MAX) {
                Some(s) => (r.to_string(), s.content.kind()),
                None => {
                    return Err(Refusal::new(
                        "unknown_reference",
                        field,
                        format!("no object `{r}`"),
                    ))
                }
            },
        };
        if !kinds.contains(&kind) {
            let names: Vec<&str> = kinds.iter().map(|k| k.name()).collect();
            return Err(Refusal::new(
                "bad_reference",
                field,
                format!("must refer to: {}", names.join(", ")),
            ));
        }
        Ok(id)
    }

    /// `old` must be this writer's own, same subject and predicate, not yet replaced.
    fn check_supersede(&self, new: &Assertion, old_id: &str, field: &str) -> Result<(), Refusal> {
        let local = self
            .done
            .iter()
            .enumerate()
            .find(|(n, _)| object_id(Kind::Assertion, self.first_lsn + *n as u64) == old_id);
        let (old, writer) = match local {
            Some((_, Content::Assertion(a))) => (a, self.writer),
            _ => match self.index.object(old_id, u64::MAX) {
                Some(s) => match s.assertion() {
                    Some(a) => (a, s.envelope.writer.as_str()),
                    None => {
                        return Err(Refusal::new(
                            "bad_reference",
                            field,
                            "must refer to an assertion",
                        ))
                    }
                },
                None => {
                    return Err(Refusal::new(
                        "unknown_reference",
                        field,
                        format!("no assertion `{old_id}`"),
                    ))
                }
            },
        };
        if writer != self.writer {
            return Err(Refusal::new(
                "not_own",
                field,
                "a writer can only supersede its own assertions",
            ));
        }
        if old.subject != new.subject || old.predicate != new.predicate {
            return Err(Refusal::new(
                "bad_reference",
                field,
                "must have the same subject and predicate",
            ));
        }
        let replaced_here = self
            .done
            .iter()
            .any(|c| matches!(c, Content::Assertion(a) if a.supersedes.as_deref() == Some(old_id)));
        if let Some(by) = self.index.superseded_by(old_id, u64::MAX) {
            return Err(Refusal::new(
                "already_superseded",
                field,
                format!("already superseded by `{by}`; supersede that instead"),
            ));
        }
        if replaced_here {
            return Err(Refusal::new(
                "already_superseded",
                field,
                "already superseded earlier in this batch",
            ));
        }
        Ok(())
    }
}
