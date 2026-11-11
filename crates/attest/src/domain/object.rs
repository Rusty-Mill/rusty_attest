//! The stored object types, their wire names and their JSON forms.
//!
//! Requests and stored bodies share one shape: a stored body is a request
//! item after its references were resolved and its values made canonical.

use rusty_serde::Value;

use super::json::{canonical, obj, Fields};
use super::refusal::Refusal;
use super::time::Timestamp;

/// Declares a closed set of wire names for an enum.
macro_rules! names {
    ($ty:ident { $($variant:ident = $name:literal),+ $(,)? }) => {
        impl $ty {
            /// Every wire name, in declaration order.
            pub const ALL: &'static [&'static str] = &[$($name),+];

            /// The wire name.
            pub fn name(self) -> &'static str {
                match self { $($ty::$variant => $name),+ }
            }

            /// Parses a wire name.
            pub fn parse(text: &str) -> Option<Self> {
                match text { $($name => Some($ty::$variant),)+ _ => None }
            }
        }
    };
}

/// Record kinds in the envelope log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Sourced material.
    Evidence,
    /// A claim about a subject.
    Assertion,
    /// How assertions were produced from inputs.
    Derivation,
    /// A goal an agent proposes.
    Intention,
    /// A catalog entry for a predicate.
    Predicate,
    /// A catalog entry for an entity.
    Entity,
    /// The end of a transaction.
    Commit,
}
names!(Kind {
    Evidence = "evidence",
    Assertion = "assertion",
    Derivation = "derivation",
    Intention = "intention",
    Predicate = "predicate",
    Entity = "entity",
    Commit = "commit",
});

impl Kind {
    /// The kinds a batch may write and `read_exact` may return.
    pub const OBJECTS: [Kind; 4] = [
        Kind::Evidence,
        Kind::Assertion,
        Kind::Derivation,
        Kind::Intention,
    ];

    /// The id prefix for lsn-numbered kinds.
    pub fn prefix(self) -> Option<&'static str> {
        match self {
            Kind::Evidence => Some("ev_"),
            Kind::Assertion => Some("as_"),
            Kind::Derivation => Some("dv_"),
            Kind::Intention => Some("in_"),
            Kind::Commit => Some("cm_"),
            Kind::Predicate | Kind::Entity => None,
        }
    }
}

/// How evidence was captured; decides an assertion's Origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capture {
    /// Output of a tool call.
    ToolResult,
    /// A sensor reading.
    Sensor,
    /// A document.
    Document,
    /// Something a person said.
    HumanStatement,
    /// Something an agent said.
    AgentStatement,
}
names!(Capture {
    ToolResult = "tool_result",
    Sensor = "sensor",
    Document = "document",
    HumanStatement = "human_statement",
    AgentStatement = "agent_statement",
});

impl Capture {
    /// Tool results and sensor readings are observed; the rest are reported.
    pub fn is_observed(self) -> bool {
        matches!(self, Capture::ToolResult | Capture::Sensor)
    }
}

/// The type a predicate's values must have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueType {
    /// A JSON string.
    String,
    /// A JSON number.
    Number,
    /// true or false.
    Bool,
    /// An RFC 3339 UTC time.
    Time,
    /// A declared entity, by id or alias.
    Entity,
    /// Any JSON value.
    Json,
}
names!(ValueType {
    String = "string",
    Number = "number",
    Bool = "bool",
    Time = "time",
    Entity = "entity",
    Json = "json",
});

/// Whether a subject has one value or many for a predicate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cardinality {
    /// One value per scope; differing values conflict.
    Single,
    /// Many values; never conflicts.
    Multi,
}
names!(Cardinality { Single = "single", Multi = "multi" });

/// A half-open validity interval `[from, to)`; a missing bound is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Interval {
    /// Inclusive start.
    pub from: Option<Timestamp>,
    /// Exclusive end.
    pub to: Option<Timestamp>,
}

impl Interval {
    /// Whether two intervals share any instant. `None` means always.
    pub fn overlaps(a: Option<&Interval>, b: Option<&Interval>) -> bool {
        let (a, b) = (
            a.copied().unwrap_or_default(),
            b.copied().unwrap_or_default(),
        );
        before(a.from, b.to) && before(b.from, a.to)
    }

    /// Whether `t` falls inside. `None` means always.
    pub fn contains(interval: Option<&Interval>, t: Timestamp) -> bool {
        let i = interval.copied().unwrap_or_default();
        i.from.is_none_or(|from| from <= t) && i.to.is_none_or(|to| t < to)
    }

    /// `{"from", "to"}` with nulls for open bounds.
    pub fn to_value(self) -> Value {
        obj([
            ("from", self.from.map(Timestamp::format).into()),
            ("to", self.to.map(Timestamp::format).into()),
        ])
    }
}

/// `start < end` where a missing start is minus infinity and a missing end plus infinity.
fn before(start: Option<Timestamp>, end: Option<Timestamp>) -> bool {
    match (start, end) {
        (Some(s), Some(e)) => s < e,
        _ => true,
    }
}

/// Sourced material.
#[derive(Debug, Clone, PartialEq)]
pub struct Evidence {
    /// The content, as text.
    pub payload: String,
    /// Media type of the payload, such as `text/plain`.
    pub media_type: String,
    /// How it was captured.
    pub capture: Capture,
    /// Where it came from: a URL, path or tool call.
    pub source: String,
    /// When it was observed.
    pub observed_at: Option<Timestamp>,
}

/// A claim: subject, predicate, value, in a context.
#[derive(Debug, Clone, PartialEq)]
pub struct Assertion {
    /// Entity id (alias before resolution).
    pub subject: String,
    /// Predicate id.
    pub predicate: String,
    /// The value, canonical once stored.
    pub value: Value,
    /// Context keys and values, sorted by key.
    pub qualifiers: Vec<(String, Value)>,
    /// When the claim holds; `None` means always.
    pub valid: Option<Interval>,
    /// Cited evidence ids.
    pub evidence: Vec<String>,
    /// The writer's own earlier assertion this one replaces.
    pub supersedes: Option<String>,
}

impl Assertion {
    /// The qualifier value for `key`.
    pub fn qualifier(&self, key: &str) -> Option<&Value> {
        self.qualifiers
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }
}

/// How outputs were produced from inputs.
#[derive(Debug, Clone, PartialEq)]
pub struct Derivation {
    /// Ids of the objects used.
    pub inputs: Vec<String>,
    /// Rule id or model version.
    pub method: String,
    /// Assumptions made.
    pub assumptions: Vec<String>,
    /// Ids of the assertions produced.
    pub outputs: Vec<String>,
}

/// A goal an agent proposes.
#[derive(Debug, Clone, PartialEq)]
pub struct Intention {
    /// What is intended.
    pub goal: String,
    /// What must hold first.
    pub preconditions: Vec<String>,
    /// When it lapses.
    pub expires_at: Option<Timestamp>,
}

/// A catalog entry for a predicate.
#[derive(Debug, Clone, PartialEq)]
pub struct Predicate {
    /// Name.
    pub id: String,
    /// One-line meaning.
    pub definition: String,
    /// Type every value must have.
    pub value_type: ValueType,
    /// Unit, for numbers.
    pub unit: Option<String>,
    /// single or multi.
    pub cardinality: Cardinality,
    /// Qualifier keys that separate one context from another.
    pub scope: Vec<String>,
}

/// A catalog entry for an entity.
#[derive(Debug, Clone, PartialEq)]
pub struct Entity {
    /// Canonical id.
    pub id: String,
    /// Other exact names it is looked up by.
    pub aliases: Vec<String>,
}

/// The content of any record but a commit.
#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    /// Evidence.
    Evidence(Evidence),
    /// Assertion.
    Assertion(Assertion),
    /// Derivation.
    Derivation(Derivation),
    /// Intention.
    Intention(Intention),
    /// Predicate declaration.
    Predicate(Predicate),
    /// Entity declaration.
    Entity(Entity),
}

impl Content {
    /// The record kind.
    pub fn kind(&self) -> Kind {
        match self {
            Content::Evidence(_) => Kind::Evidence,
            Content::Assertion(_) => Kind::Assertion,
            Content::Derivation(_) => Kind::Derivation,
            Content::Intention(_) => Kind::Intention,
            Content::Predicate(_) => Kind::Predicate,
            Content::Entity(_) => Kind::Entity,
        }
    }

    /// Reads the fields of `kind` from `f`; does not call `finish`.
    pub fn read(kind: Kind, f: &mut Fields) -> Result<Content, Refusal> {
        Ok(match kind {
            Kind::Evidence => Content::Evidence(read_evidence(f)?),
            Kind::Assertion => Content::Assertion(read_assertion(f)?),
            Kind::Derivation => Content::Derivation(Derivation {
                inputs: f.strings("inputs")?,
                method: f.string("method")?,
                assumptions: f.strings("assumptions")?,
                outputs: f.strings("outputs")?,
            }),
            Kind::Intention => Content::Intention(Intention {
                goal: f.string("goal")?,
                preconditions: f.strings("preconditions")?,
                expires_at: f.opt_time("expires_at")?,
            }),
            Kind::Predicate => Content::Predicate(read_predicate(f)?),
            Kind::Entity => Content::Entity(Entity {
                id: f.string("id")?,
                aliases: f.strings("aliases")?,
            }),
            Kind::Commit => {
                return Err(Refusal::new(
                    "bad_value",
                    f.path("kind"),
                    "commit is not writable",
                ))
            }
        })
    }

    /// Parses a stored body.
    pub fn from_stored(kind: Kind, value: &Value) -> Result<Content, Refusal> {
        let mut f = Fields::new(value, "")?;
        let content = Content::read(kind, &mut f)?;
        f.finish()?;
        Ok(content)
    }

    /// The JSON body, the same shape a request item uses minus `kind`.
    pub fn to_value(&self) -> Value {
        match self {
            Content::Evidence(e) => obj([
                ("payload", e.payload.as_str().into()),
                ("media_type", e.media_type.as_str().into()),
                ("capture", e.capture.name().into()),
                ("source", e.source.as_str().into()),
                ("observed_at", e.observed_at.map(Timestamp::format).into()),
            ]),
            Content::Assertion(a) => obj([
                ("subject", a.subject.as_str().into()),
                ("predicate", a.predicate.as_str().into()),
                ("value", a.value.clone()),
                ("qualifiers", Value::Map(a.qualifiers.clone())),
                ("valid", a.valid.map(Interval::to_value).into()),
                ("evidence", a.evidence.clone().into()),
                ("supersedes", a.supersedes.clone().into()),
            ]),
            Content::Derivation(d) => obj([
                ("inputs", d.inputs.clone().into()),
                ("method", d.method.as_str().into()),
                ("assumptions", d.assumptions.clone().into()),
                ("outputs", d.outputs.clone().into()),
            ]),
            Content::Intention(i) => obj([
                ("goal", i.goal.as_str().into()),
                ("preconditions", i.preconditions.clone().into()),
                ("expires_at", i.expires_at.map(Timestamp::format).into()),
            ]),
            Content::Predicate(p) => obj([
                ("id", p.id.as_str().into()),
                ("definition", p.definition.as_str().into()),
                ("value_type", p.value_type.name().into()),
                ("unit", p.unit.clone().into()),
                ("cardinality", p.cardinality.name().into()),
                ("scope", p.scope.clone().into()),
            ]),
            Content::Entity(e) => obj([
                ("id", e.id.as_str().into()),
                ("aliases", e.aliases.clone().into()),
            ]),
        }
    }
}

fn read_evidence(f: &mut Fields) -> Result<Evidence, Refusal> {
    let payload = match f.need("payload")? {
        Value::String(s) => s.clone(),
        _ => {
            return Err(Refusal::new(
                "bad_type",
                f.path("payload"),
                "expected a string",
            ))
        }
    };
    Ok(Evidence {
        payload,
        media_type: f.string("media_type")?,
        capture: read_enum(f, "capture", Capture::parse, Capture::ALL)?,
        source: f.string("source")?,
        observed_at: f.opt_time("observed_at")?,
    })
}

fn read_assertion(f: &mut Fields) -> Result<Assertion, Refusal> {
    let subject = f.string("subject")?;
    let predicate = f.string("predicate")?;
    let value = f.need("value")?.clone();
    let qualifiers = match canonical(&Value::Map(f.opt_map("qualifiers")?)) {
        Value::Map(entries) => entries,
        _ => Vec::new(),
    };
    let valid = match f.get("valid") {
        None => None,
        Some(v) => {
            let mut iv = Fields::new(v, &f.path("valid"))?;
            let interval = Interval {
                from: iv.opt_time("from")?,
                to: iv.opt_time("to")?,
            };
            iv.finish()?;
            if let (Some(from), Some(to)) = (interval.from, interval.to) {
                if from >= to {
                    return Err(Refusal::new(
                        "bad_interval",
                        f.path("valid"),
                        "`from` must be before `to`",
                    ));
                }
            }
            Some(interval)
        }
    };
    Ok(Assertion {
        subject,
        predicate,
        value,
        qualifiers,
        valid,
        evidence: f.strings("evidence")?,
        supersedes: f.opt_string("supersedes")?,
    })
}

fn read_predicate(f: &mut Fields) -> Result<Predicate, Refusal> {
    Ok(Predicate {
        id: f.string("id")?,
        definition: f.string("definition")?,
        value_type: read_enum(f, "value_type", ValueType::parse, ValueType::ALL)?,
        unit: f.opt_string("unit")?,
        cardinality: read_enum(f, "cardinality", Cardinality::parse, Cardinality::ALL)?,
        scope: f.strings("scope")?,
    })
}

/// Reads a required enum field, refusing with the allowed names.
pub fn read_enum<T>(
    f: &mut Fields,
    name: &'static str,
    parse: fn(&str) -> Option<T>,
    all: &[&str],
) -> Result<T, Refusal> {
    let text = f.string(name)?;
    parse(&text).ok_or_else(|| {
        Refusal::new(
            "bad_value",
            f.path(name),
            format!("must be one of: {}", all.join(", ")),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Option<Timestamp> {
        Timestamp::parse(s)
    }

    #[test]
    fn intervals_overlap_half_open() {
        let a = Interval {
            from: t("2026-01-01T00:00:00Z"),
            to: t("2026-02-01T00:00:00Z"),
        };
        let b = Interval {
            from: t("2026-02-01T00:00:00Z"),
            to: None,
        };
        let c = Interval {
            from: None,
            to: t("2026-01-15T00:00:00Z"),
        };
        assert!(!Interval::overlaps(Some(&a), Some(&b)));
        assert!(Interval::overlaps(Some(&a), Some(&c)));
        assert!(!Interval::overlaps(Some(&b), Some(&c)));
        assert!(Interval::overlaps(None, Some(&b)));
        assert!(Interval::overlaps(None, None));
        assert!(Interval::contains(
            Some(&a),
            t("2026-01-01T00:00:00Z").unwrap()
        ));
        assert!(!Interval::contains(
            Some(&a),
            t("2026-02-01T00:00:00Z").unwrap()
        ));
    }

    #[test]
    fn stored_bodies_round_trip() {
        let text = r#"{"subject":"water","predicate":"bp","value":100,"qualifiers":{"p":"1atm"},
            "valid":{"from":"2026-01-01T00:00:00.000Z","to":null},"evidence":["ev_1"],"supersedes":null}"#;
        let value: Value = rusty_serde::json::from_str(text).unwrap();
        let content = Content::from_stored(Kind::Assertion, &value).unwrap();
        assert_eq!(
            Content::from_stored(Kind::Assertion, &content.to_value()).unwrap(),
            content
        );
    }

    #[test]
    fn refuses_reversed_interval_and_bad_enum() {
        let v: Value = rusty_serde::json::from_str(
            r#"{"subject":"s","predicate":"p","value":1,"valid":{"from":"2026-02-01T00:00:00Z","to":"2026-01-01T00:00:00Z"}}"#,
        )
        .unwrap();
        assert_eq!(
            Content::from_stored(Kind::Assertion, &v).unwrap_err().field,
            "valid"
        );
        let v: Value = rusty_serde::json::from_str(
            r#"{"payload":"x","media_type":"text/plain","capture":"rumour","source":"s"}"#,
        )
        .unwrap();
        let err = Content::from_stored(Kind::Evidence, &v).unwrap_err();
        assert_eq!((err.code, err.field.as_str()), ("bad_value", "capture"));
    }
}
