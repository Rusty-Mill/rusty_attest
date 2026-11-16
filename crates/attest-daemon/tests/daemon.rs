//! The daemon on `127.0.0.1:0` with real clients (D83).

use std::io::{BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use attest::adapter::wire::{self, Token};
use attest::store::MemoryLog;
use attest::Kernel;
use attest_client::Client;
use rusty_serde::Value;

static N: AtomicUsize = AtomicUsize::new(0);

fn token(writer: &str, c: char) -> Token {
    Token {
        writer: writer.into(),
        secret: c.to_string().repeat(64),
    }
}

struct Daemon {
    addr: SocketAddr,
    file: PathBuf,
}

impl Daemon {
    fn start(tokens: &[Token]) -> Daemon {
        Daemon::start_with(tokens, attest_daemon::Limits::default())
    }

    fn start_with(tokens: &[Token], limits: attest_daemon::Limits) -> Daemon {
        let file = std::env::temp_dir().join(format!(
            "attest-daemon-{}-{}.tokens",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let d = Daemon {
            addr: listener.local_addr().unwrap(),
            file,
        };
        d.set_tokens(tokens);
        let (kernel, tokens) = (Kernel::open(MemoryLog::new()).unwrap(), d.file.clone());
        thread::spawn(move || attest_daemon::serve_with(listener, kernel, tokens, limits));
        d
    }

    fn set_tokens(&self, tokens: &[Token]) {
        let text: String = tokens
            .iter()
            .map(|t| format!("{}:{}\n", t.writer, t.secret))
            .collect();
        std::fs::write(&self.file, text).unwrap();
    }

    fn client(&self, t: Token) -> Client {
        Client::new(self.addr.to_string(), t)
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.file);
    }
}

fn json(line: &str) -> Value {
    rusty_serde::json::from_str(line).unwrap()
}

fn write_req(key: &str, subject: &str, value: i64) -> String {
    format!(
        r##"{{"op":"write","idem_key":"{key}","batch":[{{"kind":"evidence","payload":"p{key}","media_type":"text/plain","capture":"document","source":"s","observed_at":"2026-11-11T00:00:00Z"}},{{"kind":"assertion","subject":"{subject}","predicate":"bench.median_ns","value":{value},"qualifiers":{{"commit":"c"}},"evidence":["#0"]}}]}}"##
    )
}

fn declare(c: &mut Client) {
    for line in [
        r#"{"op":"declare_predicate","id":"bench.median_ns","definition":"Median ns.","value_type":"number","unit":"ns","cardinality":"single","scope":["commit"]}"#,
        r#"{"op":"declare_entity","id":"bench:x.y"}"#,
        r#"{"op":"declare_entity","id":"bench:a.b"}"#,
    ] {
        let r = json(&c.request(line));
        assert_eq!(r["ok"].as_bool(), Some(true), "{r:?}");
    }
}

#[test]
fn authenticated_client_reaches_the_kernel() {
    let d = Daemon::start(&[token("nano", 'a')]);
    let mut c = d.client(token("nano", 'a'));
    let r = json(&c.request(r#"{"op":"describe"}"#));
    assert_eq!(r["ok"].as_bool(), Some(true));
    let s = json(&c.request(r#"{"daemon":"status"}"#));
    assert_eq!(s["protocol"].as_u64(), Some(1));
    assert_eq!(s["queue_depth"].as_u64(), Some(0));
}

#[test]
fn bad_secret_unknown_writer_and_revocation_are_unauthorized() {
    let d = Daemon::start(&[token("nano", 'a')]);
    for t in [token("nano", 'b'), token("ghost", 'a')] {
        let r = json(&d.client(t).request(r#"{"op":"describe"}"#));
        assert_eq!(r["error"]["code"].as_str(), Some("unauthorized"));
    }
    let mut c = d.client(token("nano", 'a'));
    assert_eq!(
        json(&c.request(r#"{"op":"describe"}"#))["ok"].as_bool(),
        Some(true)
    );
    d.set_tokens(&[]);
    let r = json(&d.client(token("nano", 'a')).request(r#"{"op":"describe"}"#));
    assert_eq!(r["error"]["code"].as_str(), Some("unauthorized"));
}

#[test]
fn protocol_mismatch_is_refused() {
    let d = Daemon::start(&[token("nano", 'a')]);
    let stream = TcpStream::connect(d.addr).unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut out = stream;
    let hello = json(&wire::read_line(&mut reader).unwrap().unwrap());
    assert_eq!(hello["protocol"].as_u64(), Some(1));
    writeln!(out, r#"{{"protocol":99}}"#).unwrap();
    let ack = json(&wire::read_line(&mut reader).unwrap().unwrap());
    assert_eq!(ack["code"].as_str(), Some("protocol_mismatch"));
}

#[test]
fn oversize_line_is_refused_and_closes() {
    let d = Daemon::start(&[token("nano", 'a')]);
    let mut c = d.client(token("nano", 'a'));
    let big = format!(
        r#"{{"op":"describe","pad":"{}"}}"#,
        "x".repeat(wire::MAX_LINE)
    );
    let r = json(&c.request(&big));
    assert_eq!(r["error"]["code"].as_str(), Some("too_large"));
}

#[test]
fn writer_comes_from_the_token_and_concurrent_writers_dispute() {
    let d = Daemon::start(&[token("nano", 'a'), token("cloud", 'b')]);
    declare(&mut d.client(token("nano", 'a')));
    let handles: Vec<_> = [("nano", 'a', 100), ("cloud", 'b', 200)]
        .into_iter()
        .flat_map(|(w, c, v)| (0..10).map(move |i| (w, c, v + i)))
        .map(|(w, c, v)| {
            let mut client = d.client(token(w, c));
            thread::spawn(move || {
                json(&client.request(&write_req(&format!("{w}{v}"), "bench:x.y", v)))
            })
        })
        .collect();
    let receipts: Vec<Value> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert!(
        receipts.iter().all(|r| r["ok"].as_bool() == Some(true)),
        "{receipts:?}"
    );
    let mut c = d.client(token("nano", 'a'));
    let read = json(&c.request(
        r#"{"op":"read_exact","query":{"subject":"bench:x.y","predicate":"bench.median_ns"}}"#,
    ));
    let text = to_text(&read);
    assert!(text.contains("disputed"), "{text}");
    assert!(
        text.contains("\"cloud\"") && text.contains("\"nano\""),
        "{text}"
    );
}

#[test]
fn retry_with_idem_key_returns_the_original_receipt() {
    let d = Daemon::start(&[token("nano", 'a')]);
    let mut c = d.client(token("nano", 'a'));
    declare(&mut c);
    let line = write_req("k1", "bench:a.b", 5);
    let first = json(&c.request(&line));
    let again = json(&d.client(token("nano", 'a')).request(&line));
    assert_eq!(first["ok"].as_bool(), Some(true));
    assert_eq!(first["receipt"], again["receipt"]);
}

fn to_text(v: &Value) -> String {
    attest::domain::json::to_json(v)
}

fn snapshot(c: &mut Client) -> u64 {
    json(&c.request(r#"{"op":"snapshot"}"#))["snapshot"]
        .as_u64()
        .unwrap()
}

#[test]
fn revoking_or_rotating_a_credential_cuts_off_a_live_connection() {
    let d = Daemon::start(&[token("nano", 'a'), token("watch", 'c')]);
    let mut live = d.client(token("nano", 'a'));
    declare(&mut live);
    let mut watch = d.client(token("watch", 'c'));
    let before = snapshot(&mut watch);
    assert_eq!(
        json(&live.request(r#"{"op":"describe"}"#))["ok"].as_bool(),
        Some(true)
    );

    // Rotation: same writer, new secret. The old session must not survive.
    d.set_tokens(&[token("nano", 'b'), token("watch", 'c')]);
    for line in [
        r#"{"op":"describe"}"#.to_string(),
        write_req("late", "bench:x.y", 1),
    ] {
        let r = json(&live.request(&line));
        assert_eq!(r["error"]["code"].as_str(), Some("unauthorized"), "{r:?}");
    }
    assert_eq!(
        snapshot(&mut watch),
        before,
        "a refused write committed nothing"
    );

    // The new secret works; removing the line cuts that session too.
    let mut rotated = d.client(token("nano", 'b'));
    assert_eq!(
        json(&rotated.request(r#"{"op":"describe"}"#))["ok"].as_bool(),
        Some(true)
    );
    d.set_tokens(&[token("watch", 'c')]);
    let r = json(&rotated.request(&write_req("later", "bench:x.y", 2)));
    assert_eq!(r["error"]["code"].as_str(), Some("unauthorized"), "{r:?}");
    assert_eq!(snapshot(&mut watch), before);
}

#[test]
fn a_peer_that_stops_reading_releases_its_slot() {
    let limits = attest_daemon::Limits {
        idle: std::time::Duration::from_secs(60),
        write: std::time::Duration::from_millis(300),
    };
    let d = Daemon::start_with(&[token("nano", 'a')], limits);
    let stream = TcpStream::connect(d.addr).unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let hello = json(&wire::read_line(&mut reader).unwrap().unwrap());
    let nonce = hello["nonce"].as_str().unwrap();
    let mac = wire::mac(&token("nano", 'a').secret, nonce);
    let mut out = stream;
    writeln!(
        out,
        r#"{{"auth":{{"writer":"nano","mac":"{mac}"}},"protocol":1}}"#
    )
    .unwrap();
    assert_eq!(
        json(&wire::read_line(&mut reader).unwrap().unwrap())["ok"].as_bool(),
        Some(true)
    );
    // Ask for far more output than the socket buffers hold, and never read it.
    let flood = thread::spawn(move || {
        for _ in 0..20_000 {
            if writeln!(out, r#"{{"op":"describe"}}"#).is_err() {
                break;
            }
        }
        out
    });
    let mut probe = d.client(token("nano", 'a'));
    let connections = || json(&probe_status(&d))["connections"].as_u64().unwrap();
    let _ = &mut probe;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while connections() > 1 && std::time::Instant::now() < deadline {
        thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(connections(), 1, "the stalled connection must be dropped");
    drop(reader);
    let _ = flood.join();
}

fn probe_status(d: &Daemon) -> String {
    d.client(token("nano", 'a'))
        .request(r#"{"daemon":"status"}"#)
}
