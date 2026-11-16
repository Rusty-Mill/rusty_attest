//! MCP over stdio for the Attest kernel (D58 to D63).
//!
//! Pure dispatch: one JSON-RPC 2.0 message in, at most one reply out. Each
//! kernel operation is a tool of the same name; the tool's arguments are the
//! request fields other than `op`, and the kernel's response comes back
//! verbatim, refusals included, so the JSON contract is unchanged.

use attest::domain::describe::{op_schemas, OpSchema};
use attest::domain::json::{obj, to_json};
use attest::domain::refusal::Refusal;
pub mod mode;

use attest::{Ctx, Kernel, Log};
use rusty_serde::Value;

/// Where a tool call goes: the local kernel, or a remote daemon (D81).
pub trait Backend {
    /// Runs one kernel request and returns the kernel response.
    fn call(&mut self, request: &Value) -> Value;
    /// The response for a refusal raised before the request was sent.
    fn refuse(&mut self, op: &str, refusal: Refusal) -> Value;
}

/// The in-process kernel with the writer and clock of one request.
pub struct Local<'a, L: Log> {
    kernel: &'a mut Kernel<L>,
    ctx: &'a Ctx<'a>,
}

impl<L: Log> Backend for Local<'_, L> {
    fn call(&mut self, request: &Value) -> Value {
        self.kernel.handle(request, self.ctx)
    }

    fn refuse(&mut self, op: &str, refusal: Refusal) -> Value {
        self.kernel.refuse(op, refusal)
    }
}

/// A remote daemon through `attest-client`; transport failures come back as
/// refusals in the kernel's shape (D82).
pub struct Remote(pub attest_client::Client);

impl Backend for Remote {
    fn call(&mut self, request: &Value) -> Value {
        let reply = self.0.request(&to_json(request));
        rusty_serde::json::from_str(&reply).unwrap_or_else(|_| {
            attest::adapter::wire::refusal("protocol_mismatch", "daemon sent invalid JSON")
        })
    }

    fn refuse(&mut self, op: &str, refusal: Refusal) -> Value {
        let refusal = match refusal.example {
            Some(_) => refusal,
            None => refusal.with_example(attest::domain::describe::example(op)),
        };
        obj([
            ("ok", false.into()),
            ("op", op.into()),
            ("error", refusal.to_value()),
        ])
    }
}

/// MCP revisions this server speaks, newest first (D60).
pub const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "Attest stores sourced claims in an append-only log and answers exact reads. \
Call the `describe` tool first: it returns the contract, every operation with an example, the object types and the declared predicates. \
Each operation is a tool of the same name; pass the request fields other than `op` as the tool's arguments. \
A refused call returns an error with a code, the offending field and a corrected example to copy. \
The writer for every write is set by the server's configuration, not by you.";

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// Handles one line against the local kernel; returns the reply line, if any.
pub fn handle_line<L: Log>(kernel: &mut Kernel<L>, line: &str, ctx: &Ctx) -> Option<String> {
    handle_line_with(&mut Local { kernel, ctx }, line)
}

/// Handles one line from the client; returns the reply line, if any.
pub fn handle_line_with<B: Backend>(backend: &mut B, line: &str) -> Option<String> {
    let reply = match rusty_serde::json::from_str::<Value>(line) {
        Err(err) => Some(error(
            Value::Null,
            PARSE_ERROR,
            &format!("not valid JSON: {err}"),
        )),
        Ok(Value::Seq(_)) => Some(error(
            Value::Null,
            INVALID_REQUEST,
            "batches are not supported; send one message per line",
        )),
        Ok(message) => handle_with(backend, &message),
    };
    reply.map(|r| to_json(&r))
}

/// Handles one parsed message against the local kernel.
pub fn handle<L: Log>(kernel: &mut Kernel<L>, message: &Value, ctx: &Ctx) -> Option<Value> {
    handle_with(&mut Local { kernel, ctx }, message)
}

/// Handles one parsed message. Notifications and client responses (no `id`,
/// or no `method`) get no reply.
pub fn handle_with<B: Backend>(backend: &mut B, message: &Value) -> Option<Value> {
    let id = message.get("id")?.clone();
    if message.get("method").is_none()
        && (message.get("result").is_some() || message.get("error").is_some())
    {
        return None;
    }
    if !matches!(id, Value::String(_) | Value::Int(_) | Value::UInt(_)) {
        return Some(error(
            Value::Null,
            INVALID_REQUEST,
            "`id` must be a string or an integer",
        ));
    }
    let method = message.get("method").and_then(Value::as_str);
    let (Some("2.0"), Some(method)) = (message.get("jsonrpc").and_then(Value::as_str), method)
    else {
        return Some(error(
            id,
            INVALID_REQUEST,
            "expected a JSON-RPC 2.0 request with `method`",
        ));
    };
    let params = message.get("params").unwrap_or(&Value::Null);
    let result = match method {
        "initialize" => Ok(initialize(params)),
        "ping" => Ok(Value::Map(Vec::new())),
        "tools/list" => Ok(obj([("tools", tools().into())])),
        "tools/call" => call(backend, params),
        other => Err((METHOD_NOT_FOUND, format!("unknown method `{other}`"))),
    };
    Some(match result {
        Ok(result) => obj([("jsonrpc", "2.0".into()), ("id", id), ("result", result)]),
        Err((code, message)) => error(id, code, &message),
    })
}

/// The version to answer with: the client's if supported, else our newest.
pub fn negotiate(requested: Option<&str>) -> &'static str {
    PROTOCOL_VERSIONS
        .iter()
        .find(|v| Some(**v) == requested)
        .unwrap_or(&PROTOCOL_VERSIONS[0])
}

fn initialize(params: &Value) -> Value {
    let requested = params.get("protocolVersion").and_then(Value::as_str);
    obj([
        ("protocolVersion", negotiate(requested).into()),
        ("capabilities", obj([("tools", Value::Map(Vec::new()))])),
        (
            "serverInfo",
            obj([
                ("name", "attest".into()),
                ("version", env!("CARGO_PKG_VERSION").into()),
            ]),
        ),
        ("instructions", INSTRUCTIONS.into()),
    ])
}

/// Every tool, one per kernel operation (D61).
fn tools() -> Vec<Value> {
    op_schemas().into_iter().map(tool).collect()
}

fn tool(op: OpSchema) -> Value {
    let mut schema = op.schema;
    if let Some(Value::Map(props)) = schema.get("properties").cloned() {
        let op_prop = obj([
            ("type", "string".into()),
            ("const", op.name.into()),
            ("description", "Optional; equals the tool name.".into()),
        ]);
        let mut props = props;
        props.insert(0, ("op".to_string(), op_prop));
        schema.insert("properties", Value::Map(props));
    }
    obj([
        ("name", op.name.into()),
        ("description", op.does.into()),
        ("inputSchema", schema),
    ])
}

fn call<B: Backend>(backend: &mut B, params: &Value) -> Result<Value, (i64, String)> {
    let name = params.get("name").and_then(Value::as_str).ok_or((
        INVALID_PARAMS,
        "`params.name` must be a tool name".to_string(),
    ))?;
    if !op_schemas().iter().any(|op| op.name == name) {
        return Err((INVALID_PARAMS, format!("unknown tool `{name}`")));
    }
    let args = match params.get("arguments") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Map(args)) => args.clone(),
        Some(_) => {
            return Err((
                INVALID_PARAMS,
                "`params.arguments` must be an object".into(),
            ))
        }
    };
    let response = match request(name, args) {
        Ok(request) => backend.call(&request),
        Err(refusal) => backend.refuse(name, refusal),
    };
    Ok(tool_result(response))
}

/// The kernel request for a tool call: `op` plus the arguments. An `op` in
/// the arguments must equal the tool name (D61).
fn request(name: &str, args: Vec<(String, Value)>) -> Result<Value, Refusal> {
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

/// A `tools/call` result: the response as text and as structured content (D62).
fn tool_result(response: Value) -> Value {
    let ok = response.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let text = obj([("type", "text".into()), ("text", to_json(&response).into())]);
    obj([
        ("content", vec![text].into()),
        ("structuredContent", response),
        ("isError", (!ok).into()),
    ])
}

fn error(id: Value, code: i64, message: &str) -> Value {
    obj([
        ("jsonrpc", "2.0".into()),
        ("id", id),
        (
            "error",
            obj([("code", Value::Int(code)), ("message", message.into())]),
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use attest::store::MemoryLog;
    use attest::Timestamp;

    fn kernel() -> Kernel<MemoryLog> {
        Kernel::open(MemoryLog::new()).unwrap()
    }

    fn ctx() -> Ctx<'static> {
        Ctx {
            writer: Some("tester"),
            now: Timestamp::parse("2026-11-12T00:00:00Z").unwrap(),
        }
    }

    fn send(k: &mut Kernel<MemoryLog>, line: &str) -> Option<Value> {
        handle_line(k, line, &ctx()).map(|r| rusty_serde::json::from_str(&r).unwrap())
    }

    fn call(k: &mut Kernel<MemoryLog>, name: &str, args: &str) -> Value {
        let line = format!(
            r#"{{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{{"name":"{name}","arguments":{args}}}}}"#
        );
        send(k, &line).unwrap()["result"].clone()
    }

    fn error_code(reply: &Value) -> Option<i64> {
        reply["error"]["code"].as_i64()
    }

    #[test]
    fn initialize_echoes_a_supported_version() {
        let mut k = kernel();
        let line = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#;
        let reply = send(&mut k, line).unwrap();
        let result = &reply["result"];
        assert_eq!(reply["id"].as_i64(), Some(1));
        assert_eq!(result["protocolVersion"].as_str(), Some("2025-03-26"));
        assert_eq!(result["serverInfo"]["name"].as_str(), Some("attest"));
        assert!(result["capabilities"].get("tools").is_some());
        assert!(result["instructions"]
            .as_str()
            .unwrap()
            .contains("describe"));
    }

    #[test]
    fn initialize_offers_newest_for_an_unknown_version() {
        assert_eq!(negotiate(Some("1999-01-01")), PROTOCOL_VERSIONS[0]);
        assert_eq!(negotiate(None), PROTOCOL_VERSIONS[0]);
        assert_eq!(negotiate(Some("2024-11-05")), "2024-11-05");
    }

    #[test]
    fn tools_list_has_one_tool_per_operation() {
        let mut k = kernel();
        let reply = send(
            &mut k,
            r#"{"jsonrpc":"2.0","id":"a","method":"tools/list"}"#,
        )
        .unwrap();
        assert_eq!(reply["id"].as_str(), Some("a"));
        let tools = reply["result"]["tools"].as_seq().unwrap().to_vec();
        let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
        assert_eq!(names, attest::domain::describe::op_names());
        for t in &tools {
            assert_eq!(t["inputSchema"]["type"].as_str(), Some("object"));
            assert_eq!(t["inputSchema"]["properties"]["op"]["const"], t["name"]);
            assert!(t["description"].as_str().is_some_and(|d| !d.is_empty()));
        }
    }

    #[test]
    fn ping_returns_empty_result() {
        let mut k = kernel();
        let reply = send(&mut k, r#"{"jsonrpc":"2.0","id":3,"method":"ping"}"#).unwrap();
        assert_eq!(reply["result"], Value::Map(Vec::new()));
    }

    #[test]
    fn declare_write_and_read_through_tools() {
        let mut k = kernel();
        let r = call(&mut k, "declare_entity", r#"{"id":"water"}"#);
        assert_eq!(r["isError"].as_bool(), Some(false));
        let r = call(
            &mut k,
            "declare_predicate",
            r#"{"id":"boiling_point","definition":"Boils at.","value_type":"number","cardinality":"single"}"#,
        );
        assert_eq!(r["isError"].as_bool(), Some(false));
        let r = call(
            &mut k,
            "write",
            r##"{"idem_key":"k1","batch":[{"kind":"evidence","payload":"100 C","media_type":"text/plain","capture":"document","source":"s"},{"kind":"assertion","subject":"water","predicate":"boiling_point","value":100,"evidence":["#0"]}]}"##,
        );
        assert_eq!(r["isError"].as_bool(), Some(false), "{r}");
        let r = call(&mut k, "read_exact", r#"{"query":{"subject":"water"}}"#);
        let response = &r["structuredContent"];
        assert_eq!(response["ok"].as_bool(), Some(true));
        assert_eq!(response["count"].as_u64(), Some(1));
        let text = r["content"][0]["text"].as_str().unwrap();
        assert_eq!(
            rusty_serde::json::from_str::<Value>(text).unwrap(),
            *response
        );
        assert_eq!(r["content"][0]["type"].as_str(), Some("text"));
    }

    #[test]
    fn kernel_refusal_is_a_tool_error_with_the_example() {
        let mut k = kernel();
        let r = call(&mut k, "get", r#"{"id":"as_99"}"#);
        assert_eq!(r["isError"].as_bool(), Some(true));
        let error = &r["structuredContent"]["error"];
        assert_eq!(error["code"].as_str(), Some("not_found"));
        assert!(!error["example"].is_null());
    }

    #[test]
    fn missing_arguments_mean_none() {
        let mut k = kernel();
        let line = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"snapshot"}}"#;
        let r = send(&mut k, line).unwrap();
        assert_eq!(
            r["result"]["structuredContent"]["snapshot"].as_u64(),
            Some(0)
        );
    }

    #[test]
    fn op_matching_the_tool_is_accepted_and_a_different_one_refused() {
        let mut k = kernel();
        let r = call(&mut k, "snapshot", r#"{"op":"snapshot"}"#);
        assert_eq!(r["isError"].as_bool(), Some(false));
        let r = call(&mut k, "snapshot", r#"{"op":"verify"}"#);
        assert_eq!(r["isError"].as_bool(), Some(true));
        let response = &r["structuredContent"];
        assert_eq!(response["op"].as_str(), Some("snapshot"));
        assert_eq!(response["error"]["code"].as_str(), Some("unknown_field"));
        assert_eq!(response["error"]["field"].as_str(), Some("op"));
        assert_eq!(
            response["error"]["example"]["op"].as_str(),
            Some("snapshot")
        );
    }

    #[test]
    fn bad_tool_or_arguments_are_invalid_params() {
        let mut k = kernel();
        let unknown =
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"drop_all"}}"#;
        assert_eq!(
            error_code(&send(&mut k, unknown).unwrap()),
            Some(INVALID_PARAMS)
        );
        let bad_args = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get","arguments":[1]}}"#;
        assert_eq!(
            error_code(&send(&mut k, bad_args).unwrap()),
            Some(INVALID_PARAMS)
        );
        let no_name = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{}}"#;
        assert_eq!(
            error_code(&send(&mut k, no_name).unwrap()),
            Some(INVALID_PARAMS)
        );
    }

    #[test]
    fn unknown_method_is_method_not_found() {
        let mut k = kernel();
        let r = send(
            &mut k,
            r#"{"jsonrpc":"2.0","id":1,"method":"resources/list"}"#,
        )
        .unwrap();
        assert_eq!(error_code(&r), Some(METHOD_NOT_FOUND));
        assert_eq!(r["id"].as_i64(), Some(1));
    }

    #[test]
    fn bad_json_and_batches_are_rejected_with_null_id() {
        let mut k = kernel();
        let r = send(&mut k, "{not json").unwrap();
        assert_eq!(error_code(&r), Some(PARSE_ERROR));
        assert!(r["id"].is_null());
        let r = send(&mut k, r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#).unwrap();
        assert_eq!(error_code(&r), Some(INVALID_REQUEST));
        assert!(r["id"].is_null());
    }

    #[test]
    fn malformed_requests_are_invalid() {
        let mut k = kernel();
        let no_version = r#"{"id":1,"method":"ping"}"#;
        assert_eq!(
            error_code(&send(&mut k, no_version).unwrap()),
            Some(INVALID_REQUEST)
        );
        let bad_id = r#"{"jsonrpc":"2.0","id":{"x":1},"method":"ping"}"#;
        assert_eq!(
            error_code(&send(&mut k, bad_id).unwrap()),
            Some(INVALID_REQUEST)
        );
        let no_method = r#"{"jsonrpc":"2.0","id":1}"#;
        assert_eq!(
            error_code(&send(&mut k, no_method).unwrap()),
            Some(INVALID_REQUEST)
        );
    }

    #[test]
    fn notifications_and_client_responses_get_no_reply() {
        let mut k = kernel();
        assert!(send(
            &mut k,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#
        )
        .is_none());
        assert!(send(
            &mut k,
            r#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"snapshot"}}"#
        )
        .is_none());
        assert!(send(&mut k, r#"{"jsonrpc":"2.0","id":4,"result":{}}"#).is_none());
        assert_eq!(k.snapshot(), 0);
    }
}
