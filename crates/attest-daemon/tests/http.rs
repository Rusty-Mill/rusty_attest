//! The HTTP MCP front end and the TCP listener on one kernel (D85 to D89).

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use attest::adapter::wire::Token;
use attest::store::MemoryLog;
use attest::Kernel;
use attest_client::Client;
use attest_daemon::http::{HttpOptions, MAX_BODY};
use attest_daemon::oauth::OAuthOptions;
use attest_daemon::{Daemon, Limits};
use rusty_oauth::pkce::{CodeChallengeMethod, Pkce};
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
    /// The `Host` the rig's requests carry.
    host: &'static str,
    state: Option<PathBuf>,
}

const ISSUER_HOST: &str = "attest.test";

impl Rig {
    fn start(tokens: &[Token]) -> Rig {
        Rig::start_with(tokens, false)
    }

    /// With `oauth`, the daemon is told it is served as `https://attest.test`.
    fn start_with(tokens: &[Token], oauth: bool) -> Rig {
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
        let state = oauth.then(|| file.with_extension("oauth.json"));
        let options = HttpOptions {
            addr: "127.0.0.1:0".parse().unwrap(),
            hosts: if oauth {
                vec![ISSUER_HOST.into()]
            } else {
                Vec::new()
            },
            origins: Vec::new(),
            oauth: state.clone().map(|state| OAuthOptions {
                issuer: format!("https://{ISSUER_HOST}"),
                state,
            }),
        };
        let http = daemon.start_http(options).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let tcp = listener.local_addr().unwrap();
        thread::spawn(move || daemon.serve_tcp(listener));
        let host = if oauth { ISSUER_HOST } else { "127.0.0.1" };
        Rig {
            tcp,
            http,
            file,
            host,
            state,
        }
    }

    fn set_tokens(&self, tokens: &[Token]) {
        let text: String = tokens
            .iter()
            .map(|t| format!("{}:{}\n", t.writer, t.secret))
            .collect();
        std::fs::write(&self.file, text).unwrap();
    }

    /// One HTTP/1.1 request; returns the whole response, head included.
    fn exchange(
        &self,
        method: &str,
        path: &str,
        host: &str,
        bearer: Option<&str>,
        body: &str,
    ) -> String {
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
        String::from_utf8_lossy(&raw).into_owned()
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
        let raw = self.exchange(method, path, host, bearer, body);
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
        let (status, text) = self.send("POST", "/mcp", self.host, Some(bearer), &body);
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
        if let Some(state) = &self.state {
            let _ = std::fs::remove_file(state);
        }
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
    // Declare an over-limit body but send none: the server answers 413 from
    // the header. Sending the 4 MiB made it close with bytes unread, and
    // Windows turns that into a reset that discards the 413 (status 0).
    let mut stream = TcpStream::connect(rig.http).unwrap();
    // Fail, not hang, if the daemon waits for the body or never closes.
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(
        stream,
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {secret}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        MAX_BODY + 1
    )
    .unwrap();
    let mut raw = String::new();
    stream.read_to_string(&mut raw).unwrap();
    assert!(raw.starts_with("HTTP/1.1 413"), "{raw}");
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

/// A header of a raw response, case-insensitively.
fn header<'a>(raw: &'a str, name: &str) -> Option<&'a str> {
    raw.split("\r\n\r\n").next()?.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

/// A query parameter of a redirect's `Location`.
fn query_of(location: &str, key: &str) -> Option<String> {
    let query = location.split_once('?')?.1;
    query
        .split('&')
        .find_map(|p| p.strip_prefix(&format!("{key}=")).map(str::to_owned))
}

/// A verifier, and its S256 challenge.
fn pkce() -> (String, String) {
    let verifier = "v".repeat(64);
    let challenge = Pkce::from_verifier(verifier.clone(), CodeChallengeMethod::S256)
        .unwrap()
        .code_challenge;
    (verifier, challenge)
}

const REDIRECT: &str = "https://claude.ai/cb";

impl Rig {
    fn oauth(&self, method: &str, path: &str, body: &str) -> String {
        self.exchange(method, path, self.host, None, body)
    }

    fn register(&self) -> String {
        let body = format!(r#"{{"redirect_uris":["{REDIRECT}"]}}"#);
        let raw = self.oauth("POST", "/register", &body);
        let json: Value = rusty_serde::json::from_str(&sse_or_json(&raw)).unwrap();
        json["client_id"].as_str().expect("a client id").to_owned()
    }

    /// Starts an authorization and returns the consent transaction.
    fn authorize(&self, client: &str, challenge: &str) -> String {
        let target = format!(
            "/authorize?response_type=code&client_id={client}&redirect_uri=https%3A%2F%2Fclaude.ai%2Fcb&code_challenge={challenge}&code_challenge_method=S256&state=s"
        );
        let raw = self.oauth("GET", &target, "");
        query_of(header(&raw, "location").expect("a redirect"), "txn").expect("a transaction")
    }

    /// Submits the consent form with `secret`; the raw reply.
    fn consent(&self, txn: &str, secret: &str) -> String {
        let form = format!("txn={txn}&owner_token={secret}&action=approve");
        self.oauth("POST", "/consent", &form)
    }

    /// The access token of a full sign-in with `secret`.
    fn sign_in(&self, secret: &str) -> String {
        let (verifier, challenge) = pkce();
        let client = self.register();
        let txn = self.authorize(&client, &challenge);
        let back = self.consent(&txn, secret);
        let code = query_of(header(&back, "location").expect("approved"), "code").expect("a code");
        let form = format!(
            "grant_type=authorization_code&code={code}&client_id={client}&redirect_uri=https%3A%2F%2Fclaude.ai%2Fcb&code_verifier={verifier}"
        );
        let issued = self.oauth("POST", "/token", &form);
        let json: Value = rusty_serde::json::from_str(&sse_or_json(&issued)).unwrap();
        json["access_token"]
            .as_str()
            .expect("an access token")
            .to_owned()
    }
}

#[test]
fn oauth_is_off_without_an_issuer() {
    let rig = Rig::start(&[token("cloud", 'a')]);
    let (status, _) = rig.send(
        "GET",
        "/.well-known/oauth-authorization-server",
        "127.0.0.1",
        None,
        "",
    );
    assert_eq!(status, 404);
}

#[test]
fn discovery_names_the_issuer_and_the_401_points_at_it() {
    let rig = Rig::start_with(&[token("cloud", 'a')], true);
    let (status, body) = rig.send(
        "GET",
        "/.well-known/oauth-authorization-server",
        ISSUER_HOST,
        None,
        "",
    );
    assert_eq!(status, 200);
    assert!(body.contains("https://attest.test"), "{body}");
    let raw = rig.exchange(
        "POST",
        "/mcp",
        ISSUER_HOST,
        None,
        r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#,
    );
    assert!(raw.starts_with("HTTP/1.1 401"), "{raw}");
    let challenge = header(&raw, "www-authenticate").unwrap();
    assert!(
        challenge.contains("resource_metadata=\"https://attest.test/"),
        "{challenge}"
    );
    let (status, _) = rig.send(
        "GET",
        "/.well-known/oauth-authorization-server",
        "evil.example",
        None,
        "",
    );
    assert_eq!(status, 403, "OAuth paths pass the Host check too");
}

#[test]
fn consent_takes_a_token_secret_and_fails_the_same_way_otherwise() {
    let rig = Rig::start_with(&[token("cloud", 'a')], true);
    let (_, challenge) = pkce();
    let client = rig.register();
    let mut failures = Vec::new();
    for secret in ["nope".to_string(), "b".repeat(64)] {
        let txn = rig.authorize(&client, &challenge);
        let raw = rig.consent(&txn, &secret);
        assert!(!raw.contains("code="), "no approval: {raw}");
        // The same reply whatever was wrong; the transaction id is the only difference.
        failures.push(raw.replace(&txn, "TXN"));
    }
    assert_eq!(
        failures[0], failures[1],
        "a wrong and an unknown secret look alike"
    );
    let txn = rig.authorize(&client, &challenge);
    let raw = rig.consent(&txn, &"a".repeat(64));
    assert!(
        query_of(header(&raw, "location").unwrap(), "code").is_some(),
        "{raw}"
    );
}

#[test]
fn wrong_consent_secrets_are_throttled() {
    let rig = Rig::start_with(&[token("cloud", 'a')], true);
    let (_, challenge) = pkce();
    let client = rig.register();
    for _ in 0..attest_daemon::oauth::MAX_FAILURES {
        let txn = rig.authorize(&client, &challenge);
        assert!(!rig.consent(&txn, "nope").starts_with("HTTP/1.1 429"));
    }
    let txn = rig.authorize(&client, &challenge);
    let raw = rig.consent(&txn, &"a".repeat(64));
    assert!(
        raw.starts_with("HTTP/1.1 429"),
        "even the right secret waits: {raw}"
    );
    assert!(header(&raw, "retry-after").is_some());
}

#[test]
fn registrations_are_capped() {
    let rig = Rig::start_with(&[token("cloud", 'a')], true);
    for _ in 0..attest_daemon::oauth::MAX_CLIENTS {
        rig.register();
    }
    let body = format!(r#"{{"redirect_uris":["{REDIRECT}"]}}"#);
    assert!(rig
        .oauth("POST", "/register", &body)
        .starts_with("HTTP/1.1 429"));
}

#[test]
fn an_oauth_token_writes_as_the_writer_of_the_secret_that_approved_it() {
    let rig = Rig::start_with(&[token("cloud", 'a'), token("nano", 'b')], true);
    let (cloud, nano) = ("a".repeat(64), "b".repeat(64));
    let access = rig.sign_in(&cloud);
    declare(&rig, &access);
    let first = rig.tool(&access, "write", &write_req("o1", "bench:x.y", 100));
    assert_eq!(first["isError"].as_bool(), Some(false), "{first:?}");
    // The static bearer of the same writer adds to the same record: no dispute.
    let second = rig.tool(&cloud, "write", &write_req("o2", "bench:x.y", 100));
    assert_eq!(second["isError"].as_bool(), Some(false), "{second:?}");
    let read = rig.tool(
        &nano,
        "read_exact",
        r#"{"query":{"subject":"bench:x.y","predicate":"bench.median_ns"}}"#,
    );
    let text = read["content"][0]["text"].as_str().unwrap();
    assert!(
        text.contains("\"cloud\"")
            && !text.contains("\"nano\"")
            && !text.contains(r#""state":"disputed""#),
        "{text}"
    );
}

#[test]
fn removing_the_writers_line_cuts_their_oauth_grants() {
    let rig = Rig::start_with(&[token("cloud", 'a'), token("nano", 'b')], true);
    let access = rig.sign_in(&"a".repeat(64));
    let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    assert_eq!(
        rig.send("POST", "/mcp", ISSUER_HOST, Some(&access), ping).0,
        200
    );
    rig.set_tokens(&[token("nano", 'b')]);
    assert_eq!(
        rig.send("POST", "/mcp", ISSUER_HOST, Some(&access), ping).0,
        401
    );
    // Adding the writer back, with a new secret, revives their grants (D92).
    rig.set_tokens(&[token("cloud", 'c')]);
    assert_eq!(
        rig.send("POST", "/mcp", ISSUER_HOST, Some(&access), ping).0,
        200,
        "a re-added writer revives the grant"
    );
}

#[test]
fn the_store_opens_beside_the_grants_file() {
    // D92: the grants file sits in the data dir and the store must ignore it.
    let dir = std::env::temp_dir().join(format!("attest-oauth-dir-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("oauth.json"), "{}\n").unwrap();
    let store =
        attest::store::FileStore::open(&dir, attest::store::StoreConfig::default()).unwrap();
    assert!(Kernel::open(store).is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn revoking_a_token_ends_the_grant() {
    let rig = Rig::start_with(&[token("cloud", 'a')], true);
    let (verifier, challenge) = pkce();
    let client = rig.register();
    let txn = rig.authorize(&client, &challenge);
    let back = rig.consent(&txn, &"a".repeat(64));
    let code = query_of(header(&back, "location").unwrap(), "code").unwrap();
    let form = format!("grant_type=authorization_code&code={code}&client_id={client}&redirect_uri=https%3A%2F%2Fclaude.ai%2Fcb&code_verifier={verifier}");
    let issued: Value =
        rusty_serde::json::from_str(&sse_or_json(&rig.oauth("POST", "/token", &form))).unwrap();
    let access = issued["access_token"].as_str().unwrap().to_owned();
    let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    assert_eq!(
        rig.send("POST", "/mcp", ISSUER_HOST, Some(&access), ping).0,
        200
    );
    let revoke = rig.oauth(
        "POST",
        "/revoke",
        &format!("token={access}&client_id={client}"),
    );
    assert!(revoke.starts_with("HTTP/1.1 200"), "{revoke}");
    assert_eq!(
        rig.send("POST", "/mcp", ISSUER_HOST, Some(&access), ping).0,
        401
    );
}

/// `n` copies of `call` at once, kept under the HTTP connection cap.
fn together(n: usize, call: &(dyn Fn(usize) -> String + Sync)) -> Vec<String> {
    thread::scope(|scope| {
        let handles: Vec<_> = (0..n).map(|i| scope.spawn(move || call(i))).collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    })
}

#[test]
fn the_registration_cap_holds_under_concurrent_requests() {
    use attest_daemon::oauth::MAX_CLIENTS;
    let rig = Rig::start_with(&[token("cloud", 'a')], true);
    let body = format!(r#"{{"redirect_uris":["{REDIRECT}"]}}"#);
    let mut created = 0;
    for _ in 0..5 {
        let replies = together(16, &|_| rig.oauth("POST", "/register", &body));
        created += replies
            .iter()
            .filter(|r| r.starts_with("HTTP/1.1 201"))
            .count();
    }
    assert_eq!(created, MAX_CLIENTS, "no request slips past the cap");
}

#[test]
fn the_consent_throttle_holds_under_concurrent_guesses() {
    use attest_daemon::oauth::MAX_FAILURES;
    let rig = Rig::start_with(&[token("cloud", 'a')], true);
    let (_, challenge) = pkce();
    let client = rig.register();
    let txns: Vec<String> = (0..MAX_FAILURES + 6)
        .map(|_| rig.authorize(&client, &challenge))
        .collect();
    let mut tried = 0;
    let mut admitted = 0;
    for wave in txns.chunks(16) {
        let replies = together(wave.len(), &|i| rig.consent(&wave[i], "nope"));
        tried += replies.len();
        admitted += replies
            .iter()
            .filter(|r| !r.starts_with("HTTP/1.1 429"))
            .count();
    }
    assert_eq!(tried, MAX_FAILURES + 6);
    assert_eq!(
        admitted, MAX_FAILURES,
        "no more guesses than the throttle allows"
    );
}
