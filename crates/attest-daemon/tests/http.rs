//! The HTTP MCP front end and the TCP listener on one kernel (D85 to D89).

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use attest::adapter::wire::Token;
use attest::store::MemoryLog;
use attest::Kernel;
use attest_client::Client;
use attest_daemon::http::HttpOptions;
use attest_daemon::{Daemon, Limits};
use rusty_serde::Value;

static N: AtomicUsize = AtomicUsize::new(0);

fn token(writer: &str, c: char) -> Token {
    Token {
        writer: writer.into(),
        secret: c.to_string().repeat(64),
    }
}

struct Rig {
    tcp: SocketAddr,
    http: SocketAddr,
    file: PathBuf,
}

impl Rig {
    fn start(tokens: &[Token]) -> Rig {
        let file = std::env::temp_dir().join(format!(
            "attest-http-{}-{}.tokens",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let set = |tokens: &[Token]| {
            let text: String = tokens
                .iter()
                .map(|t| format!("{}:{}\n", t.writer, t.secret))
                .collect();
            std::fs::write(&file, text).unwrap();
        };
        set(tokens);
        let kernel = Kernel::open(MemoryLog::new()).unwrap();
        let daemon = Daemon::start(kernel, file.clone(), Limits::default());
        let options = HttpOptions {
            addr: "127.0.0.1:0".parse().unwrap(),
            hosts: Vec::new(),
            origins: Vec::new(),
        };
        let http = daemon.start_http(options).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let tcp = listener.local_addr().unwrap();
        thread::spawn(move || daemon.serve_tcp(listener));
        Rig { tcp, http, file }
    }

    fn set_tokens(&self, tokens: &[Token]) {
        let text: String = tokens
            .iter()
            .map(|t| format!("{}:{}\n", t.writer, t.secret))
            .collect();
        std::fs::write(&self.file, text).unwrap();
    }

    /// One HTTP/1.1 request; returns the status and the body.
    fn send(
        &self,
        method: &str,
        path: &str,
        host: &str,
        bearer: Option<&str>,
        body: &str,
    ) -> (u16, String) {
        let mut stream = TcpStream::connect(self.http).unwrap();
        let auth = bearer.map_or(String::new(), |b| format!("Authorization: Bearer {b}\r\n"));
        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: {host}\r\n{auth}Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(head.as_bytes()).unwrap();
        let _ = stream.write_all(body.as_bytes());
        let mut raw = Vec::new();
        let _ = stream.read_to_end(&mut raw);
        let raw = String::from_utf8_lossy(&raw).into_owned();
        let status = raw
            .split(' ')
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let body = raw
            .split_once("\r\n\r\n")
            .map_or(String::new(), |(_, b)| b.to_string());
        (status, body)
    }

    fn rpc(&self, bearer: &str, method: &str, params: &str) -> (u16, Value) {
        let body = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"{method}","params":{params}}}"#);
        let (status, text) = self.send("POST", "/mcp", "127.0.0.1", Some(bearer), &body);
        let json = rusty_serde::json::from_str(&sse_or_json(&text)).unwrap_or(Value::Null);
        (status, json)
    }

    fn tool(&self, bearer: &str, name: &str, args: &str) -> Value {
        let params = format!(r#"{{"name":"{name}","arguments":{args}}}"#);
        let (status, reply) = self.rpc(bearer, "tools/call", &params);
        assert_eq!(status, 200, "{reply:?}");
        reply["result"].clone()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.file);
    }
}

/// The JSON of a reply that is plain JSON, possibly chunked, or one SSE event.
fn sse_or_json(body: &str) -> String {
    let start = body.find('{').unwrap_or(0);
    let end = body.rfind('}').map_or(body.len(), |e| e + 1);
    let text = &body[start..end];
    match text.find("data:") {
        Some(_) => text
            .lines()
            .filter_map(|l| l.strip_prefix("data:"))
            .collect::<String>(),
        None => text.to_string(),
    }
}

fn write_req(key: &str, subject: &str, value: i64) -> String {
    format!(
        r##"{{"idem_key":"{key}","batch":[{{"kind":"evidence","payload":"p{key}","media_type":"text/plain","capture":"document","source":"s","observed_at":"2026-11-11T00:00:00Z"}},{{"kind":"assertion","subject":"{subject}","predicate":"bench.median_ns","value":{value},"qualifiers":{{"commit":"c"}},"evidence":["#0"]}}]}}"##
    )
}

fn declare(rig: &Rig, bearer: &str) {
    for (tool, args) in [
        (
            "declare_predicate",
            r#"{"id":"bench.median_ns","definition":"Median ns.","value_type":"number","unit":"ns","cardinality":"single","scope":["commit"]}"#,
        ),
        ("declare_entity", r#"{"id":"bench:x.y"}"#),
    ] {
        let r = rig.tool(bearer, tool, args);
        assert_eq!(r["isError"].as_bool(), Some(false), "{r:?}");
    }
}

#[test]
fn a_bearer_client_lists_and_calls_tools() {
    let secret = "a".repeat(64);
    let rig = Rig::start(&[token("cloud", 'a')]);
    let (status, init) = rig.rpc(&secret, "initialize", r#"{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"0"}}"#);
    assert_eq!(status, 200, "{init:?}");
    assert_eq!(
        init["result"]["serverInfo"]["name"].as_str(),
        Some("attest")
    );
    let (_, tools) = rig.rpc(&secret, "tools/list", "{}");
    let Value::Seq(list) = &tools["result"]["tools"] else {
        panic!("tools/list gave no list: {tools:?}")
    };
    let names: Vec<&str> = list.iter().filter_map(|t| t["name"].as_str()).collect();
    assert!(
        names.contains(&"describe") && names.contains(&"write"),
        "{names:?}"
    );
    let described = rig.tool(&secret, "describe", "{}");
    assert_eq!(described["isError"].as_bool(), Some(false));
    assert_eq!(described["structuredContent"]["ok"].as_bool(), Some(true));
}

#[test]
fn missing_wrong_and_revoked_tokens_get_the_same_401() {
    let rig = Rig::start(&[token("cloud", 'a')]);
    let call = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    let mut bodies = Vec::new();
    for bearer in [None, Some("nope"), Some(&"b".repeat(64)[..])] {
        let (status, body) = rig.send("POST", "/mcp", "127.0.0.1", bearer, call);
        assert_eq!(status, 401);
        bodies.push(body);
    }
    assert!(bodies.windows(2).all(|w| w[0] == w[1]), "identical bodies");
    let (status, _) = rig.send("POST", "/mcp", "127.0.0.1", Some(&"a".repeat(64)), call);
    assert_eq!(status, 200);
    rig.set_tokens(&[]);
    let (status, _) = rig.send("POST", "/mcp", "127.0.0.1", Some(&"a".repeat(64)), call);
    assert_eq!(status, 401, "revoked at the next request");
}

#[test]
fn routes_hosts_methods_and_sizes_are_limited() {
    let rig = Rig::start(&[token("cloud", 'a')]);
    let secret = "a".repeat(64);
    assert_eq!(rig.send("GET", "/healthz", "127.0.0.1", None, "").0, 200);
    assert_eq!(
        rig.send("GET", "/mcp", "127.0.0.1", Some(&secret), "").0,
        405
    );
    assert_eq!(
        rig.send("POST", "/other", "127.0.0.1", Some(&secret), "{}")
            .0,
        404
    );
    let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    assert_eq!(
        rig.send("POST", "/mcp", "evil.example", Some(&secret), ping)
            .0,
        403
    );
    let big = "x".repeat(4 << 20) + "x";
    assert_eq!(
        rig.send("POST", "/mcp", "127.0.0.1", Some(&secret), &big).0,
        413
    );
}

#[test]
fn the_writer_is_the_tokens_and_a_conflicting_op_is_refused() {
    let rig = Rig::start(&[token("cloud", 'a'), token("nano", 'b')]);
    let (cloud, nano) = ("a".repeat(64), "b".repeat(64));
    declare(&rig, &cloud);
    // One write over HTTP as cloud, one over TCP as nano, same subject and scope.
    let over_http = rig.tool(&cloud, "write", &write_req("h1", "bench:x.y", 100));
    assert_eq!(over_http["isError"].as_bool(), Some(false), "{over_http:?}");
    let mut tcp = Client::new(rig.tcp.to_string(), token("nano", 'b'));
    let line = format!(
        r#"{{"op":"write",{}"#,
        &write_req("t1", "bench:x.y", 200)[1..]
    );
    let over_tcp: Value = rusty_serde::json::from_str(&tcp.request(&line)).unwrap();
    assert_eq!(over_tcp["ok"].as_bool(), Some(true), "{over_tcp:?}");
    let read = rig.tool(
        &nano,
        "read_exact",
        r#"{"query":{"subject":"bench:x.y","predicate":"bench.median_ns"}}"#,
    );
    let text = read["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("disputed"), "{text}");
    assert!(
        text.contains("\"cloud\"") && text.contains("\"nano\""),
        "{text}"
    );
    let refused = rig.tool(&cloud, "describe", r#"{"op":"write"}"#);
    assert_eq!(refused["isError"].as_bool(), Some(true));
    assert_eq!(
        refused["structuredContent"]["error"]["code"].as_str(),
        Some("unknown_field")
    );
}
