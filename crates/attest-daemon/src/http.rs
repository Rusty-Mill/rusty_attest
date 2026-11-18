//! The HTTP MCP front end (D85 to D88): Streamable HTTP on `rusty_serve`,
//! bearer-token auth, tool calls sent to the same kernel queue as the TCP
//! clients. TLS is the tunnel's, not ours (D85).

use std::io;
use std::net::SocketAddr;
use std::sync::mpsc::channel;
use std::sync::Arc;

use attest::adapter::tools::{refusal_response, request, tool_specs, INSTRUCTIONS};
use attest::adapter::wire::{self, Token};
use attest::domain::json::to_json;
use rusty_http::{Method, StatusCode};
use rusty_mcp_server::json::Value as Json;
use rusty_mcp_server::proto::{CallToolParams, CallToolResult, ContentBlock, Tool};
use rusty_mcp_server::{CallContext, HttpConfig, HttpHandler, Server};
use rusty_serde::Value;
use rusty_serve::{Limits as ServeLimits, Request, Response, SharedHandler};

use crate::{conn_share, Daemon, Shared};

/// Where MCP is served (D88).
pub const MCP_PATH: &str = "/mcp";
/// Largest request body (D88).
pub const MAX_BODY: u64 = 4 << 20;

/// What the HTTP listener needs beyond the daemon.
#[derive(Debug, Clone)]
pub struct HttpOptions {
    /// Address to bind.
    pub addr: SocketAddr,
    /// `Host` values accepted; empty means loopback names only.
    pub hosts: Vec<String>,
    /// `Origin` values accepted; none by default, so browsers are refused.
    pub origins: Vec<String>,
}

impl Daemon {
    /// Binds the HTTP listener and serves it on its own thread; returns the
    /// bound address (port 0 is allowed).
    pub fn start_http(&self, options: HttpOptions) -> io::Result<SocketAddr> {
        let defaults = HttpConfig::default();
        let config = HttpConfig {
            path: MCP_PATH.to_owned(),
            allowed_hosts: match options.hosts.is_empty() {
                true => defaults.allowed_hosts,
                false => options.hosts,
            },
            allowed_origins: options.origins,
            max_sessions: 0,
            ..defaults
        };
        let mcp = HttpHandler::new(Arc::new(server(self.shared.clone())?), config);
        let front = Front {
            shared: self.shared.clone(),
            mcp,
        };
        let limits = ServeLimits {
            max_connections: conn_share(true),
            max_body_bytes: MAX_BODY,
            idle_timeout: self.shared.limits.write,
        };
        let listener = rusty_serve::Server::bind_shared(options.addr, front)?.with_limits(limits);
        let bound = listener.local_addr()?;
        std::thread::spawn(move || {
            if let Err(err) = listener.run() {
                eprintln!("attest-daemon: http listener stopped: {err}");
            }
        });
        Ok(bound)
    }
}

/// The routes: `/healthz`, and `/mcp` behind the bearer token.
struct Front {
    shared: Arc<Shared>,
    mcp: HttpHandler,
}

impl SharedHandler for Front {
    fn handle(&self, request: &Request<'_>) -> Response {
        let path = request.target.split('?').next().unwrap_or_default();
        if path == "/healthz" && *request.method == Method::Get {
            let body = format!(r#"{{"ok":true,"version":"{}"}}"#, env!("CARGO_PKG_VERSION"));
            return Response::json(StatusCode::OK, body.into_bytes());
        }
        if path != MCP_PATH {
            return plain(StatusCode::NOT_FOUND, "not found");
        }
        if *request.method != Method::Post {
            return plain(StatusCode::METHOD_NOT_ALLOWED, "POST only").with_allow_post();
        }
        let Some(token) = bearer(&self.shared, request.authorization) else {
            return unauthorized();
        };
        let principal = Json::parse(&format!(r#"{{"writer":{}}}"#, quote(&token.writer))).ok();
        self.mcp.handle_with(request, principal)
    }
}

/// The credential a `Authorization: Bearer <secret>` header names. The token
/// file is read on every request, so a removed or replaced line cuts access
/// at once (D87).
fn bearer(shared: &Shared, header: Option<&str>) -> Option<Token> {
    let (scheme, secret) = header?.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let text = std::fs::read_to_string(&shared.tokens).ok()?;
    let tokens = wire::parse_tokens(&text).ok()?;
    wire::find_by_secret(&tokens, secret.trim()).cloned()
}

fn unauthorized() -> Response {
    let reply = plain(StatusCode::UNAUTHORIZED, "unauthorized");
    reply
        .with_header("WWW-Authenticate", "Bearer")
        .unwrap_or_else(|_| plain(StatusCode::UNAUTHORIZED, "unauthorized"))
}

fn plain(status: StatusCode, message: &str) -> Response {
    Response::json(status, format!(r#"{{"error":"{message}"}}"#).into_bytes())
}

trait AllowPost: Sized {
    fn with_allow_post(self) -> Self;
}

impl AllowPost for Response {
    fn with_allow_post(self) -> Self {
        match self.with_header("Allow", "POST") {
            Ok(reply) => reply,
            Err(_) => plain(StatusCode::METHOD_NOT_ALLOWED, "POST only"),
        }
    }
}

fn quote(text: &str) -> String {
    to_json(&Value::from(text))
}

/// The MCP server: one tool per kernel operation (D61), each call sent to
/// the kernel queue under the caller's writer.
fn server(shared: Arc<Shared>) -> io::Result<Server> {
    let builder = Server::builder("attest", env!("CARGO_PKG_VERSION")).instructions(INSTRUCTIONS);
    let built = tool_specs().into_iter().fold(builder, |builder, spec| {
        let schema = Json::parse(&to_json(&spec.input_schema)).unwrap_or_else(|_| Json::object());
        let mut tool = Tool::new(spec.name, schema);
        tool.description = Some(spec.description.to_owned());
        let shared = shared.clone();
        builder.tool(tool, move |ctx: &CallContext, call: CallToolParams| {
            Ok(call_tool(&shared, ctx, call))
        })
    });
    built
        .build()
        .map_err(|e| io::Error::other(format!("attest's MCP tools are invalid: {e:?}")))
}

fn call_tool(shared: &Shared, ctx: &CallContext, call: CallToolParams) -> CallToolResult {
    let writer = ctx
        .caller()
        .principal
        .as_ref()
        .and_then(|p| p.get("writer"))
        .and_then(Json::as_str);
    let Some(writer) = writer else {
        return outcome(wire::refusal("unauthorized", "no authenticated writer"));
    };
    let args = match call.arguments.as_ref() {
        None => Vec::new(),
        Some(args) => match rusty_serde::json::from_str::<Value>(&args.to_json_string()) {
            Ok(Value::Map(args)) => args,
            _ => return outcome(wire::refusal("bad_json", "arguments must be an object")),
        },
    };
    let line = match request(&call.name, args) {
        Ok(request) => to_json(&request),
        Err(refusal) => return outcome(refusal_response(&call.name, refusal)),
    };
    let (reply_tx, replies) = channel();
    let reply = crate::submit(shared, writer, line, &reply_tx, &replies);
    match rusty_serde::json::from_str::<Value>(&reply) {
        Ok(value) => outcome(value),
        Err(_) => outcome(wire::refusal(
            "protocol_mismatch",
            "kernel reply was not JSON",
        )),
    }
}

/// A tool result: the response as text and as structured content (D62).
fn outcome(response: Value) -> CallToolResult {
    let ok = response.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let text = to_json(&response);
    CallToolResult {
        structured_content: Json::parse(&text).ok(),
        content: vec![ContentBlock::text(text)],
        is_error: Some(!ok),
        ..CallToolResult::default()
    }
}
