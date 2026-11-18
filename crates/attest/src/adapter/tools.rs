//! The MCP tool surface shared by every MCP front end (D61, D86): one tool
//! per kernel operation, the request built from a call, the refusal for a
//! call refused before it reached the kernel.

use rusty_serde::Value;

use crate::domain::describe::{example, op_schemas};
use crate::domain::json::obj;
use crate::domain::refusal::Refusal;

/// What a connected model is told when it initializes.
pub const INSTRUCTIONS: &str = "Attest stores sourced claims in an append-only log and answers exact reads. \
Call the `describe` tool first: it returns the contract, every operation with an example, the object types and the declared predicates. \
Each operation is a tool of the same name; pass the request fields other than `op` as the tool's arguments. \
A refused call returns an error with a code, the offending field and a corrected example to copy. \
The writer for every write is set by the server's configuration, not by you.";

/// One tool: a kernel operation.
pub struct ToolSpec {
    /// Tool name, equal to the operation name.
    pub name: &'static str,
    /// What the operation does.
    pub description: &'static str,
    /// JSON Schema for the arguments, with the optional `op` property.
    pub input_schema: Value,
}

/// Every tool, one per kernel operation (D61).
pub fn tool_specs() -> Vec<ToolSpec> {
    op_schemas()
        .into_iter()
        .map(|op| {
            let mut schema = op.schema;
            if let Some(Value::Map(mut props)) = schema.get("properties").cloned() {
                let op_prop = obj([
                    ("type", "string".into()),
                    ("const", op.name.into()),
                    ("description", "Optional; equals the tool name.".into()),
                ]);
                props.insert(0, ("op".to_string(), op_prop));
                schema.insert("properties", Value::Map(props));
            }
            ToolSpec {
                name: op.name,
                description: op.does,
                input_schema: schema,
            }
        })
        .collect()
}

/// Whether `name` is a tool.
pub fn is_tool(name: &str) -> bool {
    op_schemas().iter().any(|op| op.name == name)
}

/// The kernel request for a tool call: `op` plus the arguments. An `op` in
/// the arguments must equal the tool name (D61).
pub fn request(name: &str, args: Vec<(String, Value)>) -> Result<Value, Refusal> {
    let mut fields = vec![("op".to_string(), Value::from(name))];
    for (key, value) in args {
        if key != "op" {
            fields.push((key, value));
            continue;
        }
        if value.as_str() != Some(name) {
            return Err(Refusal::new(
                "unknown_field",
                "op",
                format!("`op` must be `{name}` or left out; the tool name sets the operation"),
            ));
        }
    }
    Ok(Value::Map(fields))
}

/// The response for a refusal raised before a request reached the kernel,
/// in the kernel's response shape with a corrected example.
pub fn refusal_response(op: &str, refusal: Refusal) -> Value {
    let refusal = match refusal.example {
        Some(_) => refusal,
        None => refusal.with_example(example(op)),
    };
    obj([
        ("ok", false.into()),
        ("op", op.into()),
        ("error", refusal.to_value()),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_tool_per_operation_with_an_op_property() {
        let specs = tool_specs();
        assert_eq!(specs.len(), op_schemas().len());
        let write = specs.iter().find(|t| t.name == "write").unwrap();
        assert!(write.input_schema["properties"].get("op").is_some());
        assert!(is_tool("describe") && !is_tool("nope"));
    }

    #[test]
    fn a_conflicting_op_is_refused_and_a_matching_one_dropped() {
        let ok = request("describe", vec![("op".into(), "describe".into())]).unwrap();
        assert!(
            matches!(&ok, Value::Map(m) if m.len() == 1),
            "op stated once"
        );
        let err = request("describe", vec![("op".into(), "write".into())]).unwrap_err();
        assert_eq!(err.code, "unknown_field");
        let r = refusal_response("describe", err);
        assert_eq!(r["ok"].as_bool(), Some(false));
        assert!(r["error"]["example"].get("op").is_some());
    }
}
