//! `describe()`: the contract a model client learns the kernel from, cut to
//! a byte budget with a handle for the rest.

use rusty_serde::Value;

use super::index::Index;
use super::json::{obj, to_json};
use super::object::{Capture, Cardinality, Content, Kind, ValueType};
use super::refusal::Refusal;

/// Contract version stated in every response.
pub const CONTRACT: &str = "attest/1";

/// Every refusal code (D40).
pub const ERROR_CODES: &[&str] = &[
    "bad_json",
    "unknown_op",
    "unknown_field",
    "missing_field",
    "bad_type",
    "bad_value",
    "bad_time",
    "bad_interval",
    "bad_id",
    "exists",
    "near_match",
    "alias_taken",
    "unknown_predicate",
    "unknown_entity",
    "unknown_reference",
    "bad_reference",
    "not_own",
    "already_superseded",
    "idem_missing",
    "idem_mismatch",
    "writer_missing",
    "bad_writer",
    "bad_snapshot",
    "bad_filter",
    "bad_cursor",
    "not_found",
    "budget_too_small",
    "io_error",
    "corrupt",
    "locked",
];

/// Budget used when a request gives none.
pub const DEFAULT_BUDGET: u64 = 16_384;

/// One operation: name, what it does, its arguments, a JSON Schema for them
/// (D61) and an example request.
struct Op {
    name: &'static str,
    does: &'static str,
    args: &'static str,
    schema: &'static str,
    example: &'static str,
}

const OPS: &[Op] = &[
    Op {
        name: "describe",
        does: "Returns this contract, cut to budget_bytes. Pass `more` back as `handle` for the rest.",
        args: r#"{"budget_bytes":"integer, optional, default 16384","handle":"string, optional"}"#,
        schema: r#"{"type":"object","properties":{"budget_bytes":{"type":"integer","minimum":1,"description":"Byte budget for the response, default 16384."},"handle":{"type":"string","description":"The `more` value from a previous describe."}},"additionalProperties":false}"#,
        example: r#"{"op":"describe","budget_bytes":16384}"#,
    },
    Op {
        name: "declare_entity",
        does: "Declares an entity with exact-match aliases. Subjects and entity values must be declared.",
        args: r#"{"id":"string [a-z][a-z0-9_.:-]*","aliases":"list of strings, optional"}"#,
        schema: r#"{"type":"object","properties":{"id":{"type":"string","description":"Entity id, [a-z][a-z0-9_.:-]*."},"aliases":{"type":"array","items":{"type":"string"},"description":"Exact-match aliases."}},"required":["id"],"additionalProperties":false}"#,
        example: r#"{"op":"declare_entity","id":"water","aliases":["H2O"]}"#,
    },
    Op {
        name: "declare_predicate",
        does: "Declares a predicate. Refused with near_matches if a similar id exists; set allow_similar to override.",
        args: r#"{"id":"string [a-z][a-z0-9_.:-]*","definition":"string","value_type":"see enums","unit":"string, optional, numbers only","cardinality":"single or multi","scope":"list of qualifier keys, optional","allow_similar":"bool, optional"}"#,
        schema: r#"{"type":"object","properties":{"id":{"type":"string","description":"Predicate id, [a-z][a-z0-9_.:-]*."},"definition":{"type":"string","description":"One-line meaning."},"value_type":{"type":"string","enum":["string","number","bool","time","entity","json"]},"unit":{"type":"string","description":"Unit, numbers only."},"cardinality":{"type":"string","enum":["single","multi"]},"scope":{"type":"array","items":{"type":"string"},"description":"Qualifier keys that separate contexts."},"allow_similar":{"type":"boolean","description":"Declare even if a similar id exists."}},"required":["id","definition","value_type","cardinality"],"additionalProperties":false}"#,
        example: r#"{"op":"declare_predicate","id":"boiling_point","definition":"Temperature at which the subject boils.","value_type":"number","unit":"degC","cardinality":"single","scope":["pressure"]}"#,
    },
    Op {
        name: "write",
        does: "Validates and commits a batch as one transaction. \"#n\" refers to item n of the same batch. Retrying with the same idem_key returns the original receipt.",
        args: r##"{"idem_key":"string","batch":"list of objects, each with kind and the fields in object_types"}"##,
        schema: r##"{"type":"object","properties":{"idem_key":{"type":"string","description":"Idempotency key; a retry with the same key returns the original receipt."},"batch":{"type":"array","items":{"type":"object"},"description":"Objects to commit as one transaction, each with kind and the fields describe lists under object_types. \"#n\" refers to item n."}},"required":["idem_key","batch"],"additionalProperties":false}"##,
        example: r##"{"op":"write","idem_key":"water-bp-1","batch":[{"kind":"evidence","payload":"Water boils at 100 C at 1 atm.","media_type":"text/plain","capture":"document","source":"https://example.org/water","observed_at":"2026-11-11T00:00:00Z"},{"kind":"assertion","subject":"water","predicate":"boiling_point","value":100,"qualifiers":{"pressure":"1atm"},"evidence":["#0"]}]}"##,
    },
    Op {
        name: "read_exact",
        does: "Returns every object matching the query at the snapshot, in lsn order, with a total count. Subject, predicate, qualifiers and valid_at match assertions only.",
        args: r#"{"query":{"kind":"evidence|assertion|derivation|intention, optional","subject":"optional","predicate":"optional","qualifiers":"object, optional","valid_at":"time, optional","include_superseded":"bool, default false","include_intentions":"bool, default false","limit":"1-1000, default 100","cursor":"from a previous page, optional"},"snapshot":"lsn, optional, default current"}"#,
        schema: r#"{"type":"object","properties":{"query":{"type":"object","description":"Filters: kind, subject, predicate, qualifiers, valid_at, include_superseded, include_intentions, limit, cursor; see describe."},"snapshot":{"type":"integer","minimum":0,"description":"A commit lsn; default current."}},"additionalProperties":false}"#,
        example: r#"{"op":"read_exact","query":{"subject":"water","predicate":"boiling_point"}}"#,
    },
    Op {
        name: "get",
        does: "Returns one object with its evidence and supersession chain.",
        args: r#"{"id":"object id","snapshot":"lsn, optional"}"#,
        schema: r#"{"type":"object","properties":{"id":{"type":"string","description":"Object id, such as as_6."},"snapshot":{"type":"integer","minimum":0,"description":"A commit lsn; default current."}},"required":["id"],"additionalProperties":false}"#,
        example: r#"{"op":"get","id":"as_6"}"#,
    },
    Op {
        name: "snapshot",
        does: "Returns the current snapshot lsn.",
        args: "{}",
        schema: r#"{"type":"object","properties":{},"additionalProperties":false}"#,
        example: r#"{"op":"snapshot"}"#,
    },
    Op {
        name: "verify",
        does: "Walks the hash chain and reports the first failure, if any.",
        args: "{}",
        schema: r#"{"type":"object","properties":{},"additionalProperties":false}"#,
        example: r#"{"op":"verify"}"#,
    },
    Op {
        name: "rebuild_indexes",
        does: "Drops the in-memory indexes and rebuilds them from the log.",
        args: "{}",
        schema: r#"{"type":"object","properties":{},"additionalProperties":false}"#,
        example: r#"{"op":"rebuild_indexes"}"#,
    },
];

/// Names of every operation.
pub fn op_names() -> Vec<&'static str> {
    OPS.iter().map(|op| op.name).collect()
}

/// One operation as an adapter lists it (D61).
#[derive(Debug, Clone, PartialEq)]
pub struct OpSchema {
    /// Operation name.
    pub name: &'static str,
    /// What it does, as `describe()` says it.
    pub does: &'static str,
    /// JSON Schema for its arguments, without `op`.
    pub schema: Value,
}

/// Every operation with its argument schema, in `describe()` order.
pub fn op_schemas() -> Vec<OpSchema> {
    OPS.iter()
        .map(|op| OpSchema {
            name: op.name,
            does: op.does,
            schema: parse(op.schema),
        })
        .collect()
}

/// A complete valid request for `op`, used in refusals.
pub fn example(op: &str) -> Value {
    let op = OPS.iter().find(|o| o.name == op).unwrap_or(&OPS[0]);
    parse(op.example)
}

fn parse(text: &str) -> Value {
    rusty_serde::json::from_str(text).unwrap_or(Value::Null)
}

fn writer_fields(kind: Kind) -> Value {
    let fields: &[(&str, &str)] = match kind {
        Kind::Evidence => &[
            ("payload", "string, the captured content"),
            ("media_type", "string, such as text/plain"),
            ("capture", "see enums.capture"),
            ("source", "string: URL, path or tool call"),
            ("observed_at", "time, optional"),
        ],
        Kind::Assertion => &[
            ("subject", "entity id or alias"),
            ("predicate", "declared predicate id"),
            ("value", "must match the predicate's value_type"),
            (
                "qualifiers",
                "object, optional; the predicate's scope keys separate contexts",
            ),
            (
                "valid",
                "{\"from\": time, \"to\": time}, optional, half-open; missing means always",
            ),
            ("evidence", "list of evidence ids or \"#n\", optional"),
            (
                "supersedes",
                "id of your own earlier assertion with the same subject and predicate, optional",
            ),
        ],
        Kind::Derivation => &[
            ("inputs", "list of object ids"),
            ("method", "rule id or model version"),
            ("assumptions", "list of strings, optional"),
            ("outputs", "list of assertion ids"),
        ],
        Kind::Intention => &[
            ("goal", "string"),
            ("preconditions", "list of strings, optional"),
            ("expires_at", "time, optional"),
        ],
        Kind::Predicate | Kind::Entity | Kind::Commit => &[],
    };
    Value::Map(
        fields
            .iter()
            .map(|(k, v)| (k.to_string(), (*v).into()))
            .collect(),
    )
}

fn engine_fields(kind: Kind) -> Vec<&'static str> {
    let mut fields = vec!["id", "lsn", "txn", "writer", "recorded_at"];
    match kind {
        Kind::Assertion => {
            fields.push("epistemic: origin, support, conflict, applicability, review, unknowns")
        }
        Kind::Intention => fields.push("status: proposed"),
        _ => {}
    }
    fields
}

fn enums() -> Vec<Value> {
    let list = |name: &str, values: &[&str]| {
        obj([("name", name.into()), ("values", values.to_vec().into())])
    };
    vec![
        list("capture", Capture::ALL),
        list("value_type", ValueType::ALL),
        list("cardinality", Cardinality::ALL),
        list(
            "conflict_rule",
            &["single-valued predicates only: same subject and predicate, different values, equal scope qualifiers and overlapping validity read as disputed; the engine never picks a winner"],
        ),
        list("origin", &["observed", "reported", "inferred"]),
        list("conflict_state", &["none", "disputed", "superseded"]),
        list("unknowns", &["no_evidence", "conflicting"]),
        list(
            "time",
            &["RFC 3339 with Z or an offset, such as 2026-11-11T22:00:00Z; stored in UTC"],
        ),
        list("error_codes", ERROR_CODES),
    ]
}

const SECTIONS: [&str; 4] = ["operations", "object_types", "enums", "predicates"];

fn section(index: &Index, name: &str) -> Vec<Value> {
    match name {
        "operations" => OPS
            .iter()
            .map(|op| {
                obj([
                    ("op", op.name.into()),
                    ("does", op.does.into()),
                    ("args", parse(op.args)),
                    ("example", parse(op.example)),
                ])
            })
            .collect(),
        "object_types" => Kind::OBJECTS
            .iter()
            .map(|&k| {
                obj([
                    ("kind", k.name().into()),
                    ("writer_supplies", writer_fields(k)),
                    ("engine_sets", engine_fields(k).into()),
                ])
            })
            .collect(),
        "enums" => enums(),
        _ => index
            .predicates()
            .map(|p| Content::Predicate(p.clone()).to_value())
            .collect(),
    }
}

/// The describe payload: header fields and sections, at most `budget` bytes
/// once wrapped by `wrap`, starting at `handle`.
pub fn describe(
    index: &Index,
    budget: u64,
    handle: Option<&str>,
    wrap: impl Fn(Vec<(String, Value)>) -> Value,
) -> Result<Value, Refusal> {
    let (start_section, start_item) = parse_handle(handle)?;
    let header = vec![
        ("about".to_string(), "Attest stores sourced claims in an append-only log. A request is {\"op\": name, ...args}: one JSON line to attest-cli, or over MCP the tool of the same name with the other fields as its arguments. Declare entities and predicates before writing assertions about them. Every record, commits included, takes the next lsn; object ids are a kind prefix plus that lsn, and a snapshot is the lsn of a commit. The writer is set by the adapter, not by requests. Every refusal names the field and gives an example to copy.".into()),
    ];
    let build = |parts: &[(usize, Vec<Value>)], more: Option<String>| {
        let mut fields = header.clone();
        for (i, name) in SECTIONS.iter().enumerate() {
            let items = parts
                .iter()
                .find(|(s, _)| *s == i)
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            fields.push((name.to_string(), Value::Seq(items)));
        }
        fields.push(("more".to_string(), more.into()));
        wrap(fields)
    };
    let fits = |v: &Value| to_json(v).len() as u64 <= budget;
    let floor = build(&[], Some(format!("predicates:{}", u32::MAX)));
    if !fits(&floor) {
        let min = to_json(&floor).len();
        return Err(Refusal::new(
            "budget_too_small",
            "budget_bytes",
            format!("the smallest useful budget is {min} bytes"),
        ));
    }
    let mut parts: Vec<(usize, Vec<Value>)> = Vec::new();
    let mut added = 0;
    for (s, name) in SECTIONS.iter().enumerate().skip(start_section) {
        let items = section(index, name);
        let first = if s == start_section { start_item } else { 0 };
        parts.push((s, Vec::new()));
        for (i, item) in items.into_iter().enumerate().skip(first) {
            if let Some((_, list)) = parts.last_mut() {
                list.push(item);
            }
            let handle = format!("{name}:{i}");
            let attempt = build(&parts, Some(handle.clone()));
            if fits(&attempt) {
                added += 1;
                continue;
            }
            if added == 0 {
                let min = to_json(&attempt).len();
                return Err(Refusal::new(
                    "budget_too_small",
                    "budget_bytes",
                    format!("the next item needs a budget of {min} bytes"),
                ));
            }
            if let Some((_, list)) = parts.last_mut() {
                list.pop();
            }
            return Ok(build(&parts, Some(handle)));
        }
    }
    Ok(build(&parts, None))
}

fn parse_handle(handle: Option<&str>) -> Result<(usize, usize), Refusal> {
    let Some(text) = handle else {
        return Ok((0, 0));
    };
    let bad = || {
        Refusal::new(
            "bad_value",
            "handle",
            "pass back the `more` value of a previous describe",
        )
    };
    let (name, index) = text.split_once(':').ok_or_else(bad)?;
    let section = SECTIONS.iter().position(|s| *s == name).ok_or_else(bad)?;
    let item = index.parse().map_err(|_| bad())?;
    Ok((section, item))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(value: &Value) -> Vec<String> {
        match value {
            Value::Map(entries) => entries.iter().map(|(k, _)| k.clone()).collect(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn schemas_name_the_same_arguments_as_args() {
        for op in OPS {
            let schema = parse(op.schema);
            assert_eq!(schema.get("type").and_then(Value::as_str), Some("object"));
            let props = schema.get("properties").map(keys).unwrap_or_default();
            assert_eq!(props, keys(&parse(op.args)), "{}", op.name);
        }
    }

    #[test]
    fn schema_enums_match_the_wire_enums() {
        let predicate = parse(OPS[2].schema);
        let values = |field: &str| -> Vec<String> {
            predicate["properties"][field]["enum"]
                .as_seq()
                .unwrap_or_default()
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        };
        assert_eq!(values("value_type"), ValueType::ALL);
        assert_eq!(values("cardinality"), Cardinality::ALL);
    }

    #[test]
    fn every_example_parses_and_names_its_op() {
        for op in OPS {
            let v = parse(op.example);
            assert_eq!(v.get("op").and_then(Value::as_str), Some(op.name));
            assert!(!parse(op.args).is_null() || op.args == "{}", "{}", op.name);
        }
    }

    fn wrap(fields: Vec<(String, Value)>) -> Value {
        Value::Map(fields)
    }

    #[test]
    fn cuts_to_budget_and_continues_from_handle() {
        let index = Index::default();
        let full = describe(&index, u64::MAX, None, wrap).unwrap();
        assert!(full.get("more").is_some_and(Value::is_null));
        let mut seen = 0;
        let mut handle: Option<String> = None;
        loop {
            let part = describe(&index, 1_500, handle.as_deref(), wrap).unwrap();
            assert!(to_json(&part).len() <= 1_500);
            for s in SECTIONS {
                seen += part
                    .get(s)
                    .and_then(Value::as_seq)
                    .map_or(0, <[Value]>::len);
            }
            match part.get("more").and_then(Value::as_str) {
                Some(h) => handle = Some(h.to_string()),
                None => break,
            }
        }
        let total: usize = SECTIONS
            .iter()
            .map(|s| {
                full.get(s)
                    .and_then(Value::as_seq)
                    .map_or(0, <[Value]>::len)
            })
            .sum();
        assert_eq!(seen, total);
    }

    #[test]
    fn refuses_tiny_budget() {
        let err = describe(&Index::default(), 10, None, wrap).unwrap_err();
        assert_eq!(err.code, "budget_too_small");
    }
}
