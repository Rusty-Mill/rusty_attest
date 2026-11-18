//! The HTTP MCP front end (D85 to D88): Streamable HTTP on `rusty_serve`,
//! bearer-token auth, tool calls sent to the same kernel queue as the TCP
//! clients. TLS is the tunnel's, not ours (D85).

use std::io;
use std::net::SocketAddr;
use std::sync::mpsc::channel;
use std::sync::Arc;

use attest::adapter::tools::{refusal_response, request, tool_specs, INSTRUCTIONS};
use attest::adapter::wire;
use attest::domain::json::to_json;
use rusty_http::{Method, StatusCode};
use rusty_mcp_server::json::Value as Json;
use rusty_mcp_server::proto::{CallToolParams, CallToolResult, ContentBlock, Tool};
use rusty_mcp_server::{CallContext, HttpConfig, HttpHandler, Server};
use rusty_serde::Value;
use rusty_serve::{Limits as ServeLimits, Request, Response, SharedHandler};

use crate::oauth::{OAuth, OAuthOptions};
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
    /// OAuth sign-in, when an issuer is given (D93).
    pub oauth: Option<OAuthOptions>,
}

impl Daemon {
    /// Binds the HTTP listener and serves it on its own thread; returns the
    /// bound address (port 0 is allowed).
    pub fn start_http(&self, options: HttpOptions) -> io::Result<SocketAddr> {
        let defaults = HttpConfig::default();
        let hosts = match options.hosts.is_empty() {
            true => defaults.allowed_hosts.clone(),
            false => options.hosts,
        };
        let oauth = match &options.oauth {
            Some(oauth) => Some(OAuth::open(oauth, &self.shared.tokens)?),
            None => None,
        };
        let config = HttpConfig {
            path: MCP_PATH.to_owned(),
            allowed_hosts: hosts.clone(),
            allowed_origins: options.origins,
            max_sessions: 0,
            ..defaults
        };
        let mcp = HttpHandler::new(Arc::new(server(self.shared.clone())?), config);
        let front = Front {
            shared: self.shared.clone(),
            mcp,
            oauth,
            hosts,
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

/// The routes: `/healthz`, the OAuth paths when enabled, and `/mcp` behind a
/// credential.
struct Front {
    shared: Arc<Shared>,
    mcp: HttpHandler,
    oauth: Option<OAuth>,
    /// `Host` values accepted on the OAuth paths, as on `/mcp` (D88, D93).
    hosts: Vec<String>,
}

impl SharedHandler for Front {
    fn handle(&self, request: &Request<'_>) -> Response {
        let path = request.target.split('?').next().unwrap_or_default();
        if path == "/healthz" && *request.method == Method::Get {
            let body = format!(r#"{{"ok":true,"version":"{}"}}"#, env!("CARGO_PKG_VERSION"));
            return Response::json(StatusCode::OK, body.into_bytes());
        }
        if let Some(oauth) = self.oauth.as_ref().filter(|_| OAuth::is_oauth_path(path)) {
            if !host_allowed(request.headers.get("host"), &self.hosts) {
                return plain(StatusCode::FORBIDDEN, "forbidden host");
            }
            return oauth
                .handle(request)
                .unwrap_or_else(|| plain(StatusCode::NOT_FOUND, "not found"));
        }
        if path != MCP_PATH {
            return plain(StatusCode::NOT_FOUND, "not found");
        }
        if *request.method != Method::Post {
            return plain(StatusCode::METHOD_NOT_ALLOWED, "POST only").with_allow_post();
        }
        let Some(writer) = bearer(&self.shared, self.oauth.as_ref(), request.authorization) else {
            return self
                .oauth
                .as_ref()
                .map_or_else(unauthorized, OAuth::unauthorized);
        };
        let principal = Json::parse(&format!(r#"{{"writer":{}}}"#, quote(&writer))).ok();
        self.mcp.handle_with(request, principal)
    }
}

/// The writer an `Authorization: Bearer <secret>` header names: a token-file
/// line, else a live OAuth access token (D87, D92). The token file is read on
/// every request, so a removed or replaced line cuts access at once.
fn bearer(shared: &Shared, oauth: Option<&OAuth>, header: Option<&str>) -> Option<String> {
    let (scheme, secret) = header?.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let secret = secret.trim();
    let text = std::fs::read_to_string(&shared.tokens).ok()?;
    let tokens = wire::parse_tokens(&text).ok()?;
    match wire::find_by_secret(&tokens, secret) {
        Some(token) => Some(token.writer.clone()),
        None => oauth?.writer_of(secret),
    }
}

/// Whether the `Host` header (with or without a port) names an accepted host.
fn host_allowed(host: Option<&str>, allowed: &[String]) -> bool {
    let Some(host) = host else { return false };
    let bare = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(rest),
        None => match host.rsplit_once(':') {
            Some((name, port))
                if port.bytes().all(|b| b.is_ascii_digit()) && !name.contains(':') =>
            {
                name
            }
            _ => host,
        },
    };
    allowed
        .iter()
        .any(|a| a.eq_ignore_ascii_case(host) || a.eq_ignore_ascii_case(bare))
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
