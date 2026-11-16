//! Spawns `attest-mcp` on a temporary store and drives it over stdio (D64).

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use rusty_serde::Value;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!("attest-mcp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(args: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_attest-mcp"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn replies(output: &Output) -> Vec<Value> {
    String::from_utf8(output.stdout.clone())
        .unwrap()
        .lines()
        .map(|l| rusty_serde::json::from_str(l).unwrap())
        .collect()
}

#[test]
fn a_client_declares_writes_and_reads_over_stdio() {
    let dir = TempDir::new("session");
    let data = dir.0.to_str().unwrap();
    let input = [
        r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"declare_entity","arguments":{"id":"water"}}}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"declare_predicate","arguments":{"id":"boiling_point","definition":"Boils at.","value_type":"number","unit":"degC","cardinality":"single"}}}"#,
        r##"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"write","arguments":{"idem_key":"k1","batch":[{"kind":"evidence","payload":"100 C","media_type":"text/plain","capture":"document","source":"s"},{"kind":"assertion","subject":"water","predicate":"boiling_point","value":100,"evidence":["#0"]}]}}}"##,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"read_exact","arguments":{"query":{"subject":"water","predicate":"boiling_point"}}}}"#,
    ]
    .join("\n");
    let output = run(&["--data-dir", data, "--writer", "tester"], &input);
    assert!(output.status.success(), "{output:?}");
    let got = replies(&output);
    let ids: Vec<i64> = got.iter().filter_map(|r| r["id"].as_i64()).collect();
    assert_eq!(ids, [0, 1, 2, 3, 4], "the notification gets no reply");
    assert_eq!(
        got[0]["result"]["protocolVersion"].as_str(),
        Some("2025-06-18")
    );
    for reply in &got[1..] {
        assert_eq!(reply["result"]["isError"].as_bool(), Some(false), "{reply}");
    }
    let read = &got[4]["result"]["structuredContent"];
    assert_eq!(read["count"].as_u64(), Some(1));

    // The store persisted: a second process reads the same assertion.
    let again = r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"read_exact","arguments":{"query":{"subject":"water"}}}}"#;
    let output = run(&["--data-dir", data], again);
    assert_eq!(
        replies(&output)[0]["result"]["structuredContent"]["count"].as_u64(),
        Some(1)
    );
}

#[test]
fn usage_errors_exit_2_and_print_nothing_on_stdout() {
    let output = run(&["--writer", "w"], "");
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("usage: attest-mcp"));
}

#[test]
fn a_locked_store_exits_1_with_the_error_on_stderr() {
    let dir = TempDir::new("locked");
    let data = dir.0.to_str().unwrap();
    let mut holder = Command::new(env!("CARGO_BIN_EXE_attest-mcp"))
        .args(["--data-dir", data])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // Wait for the holder to open the store before racing it.
    let ping = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n";
    holder.stdin.as_mut().unwrap().write_all(ping).unwrap();
    let mut line = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(holder.stdout.as_mut().unwrap()),
        &mut line,
    )
    .unwrap();
    let output = run(&["--data-dir", data], "");
    drop(holder.stdin.take());
    holder.wait().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("\"locked\""));
}

#[test]
fn remote_mode_is_a_thin_client_of_the_daemon() {
    let dir = TempDir::new("remote");
    let tokens = dir.0.join("tokens");
    let secret = "d".repeat(64);
    std::fs::write(&tokens, format!("cloud:{secret}\n")).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let kernel = attest::Kernel::open(attest::store::MemoryLog::new()).unwrap();
    let file = tokens.clone();
    std::thread::spawn(move || attest_daemon::serve(listener, kernel, file));
    let input = [
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"declare_entity","arguments":{"id":"water"}}}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"read_exact","arguments":{"query":{"subject":"water"}}}}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"write","arguments":{"op":"read_exact"}}}"#,
    ]
    .join("\n");
    let output = run(
        &["--remote", &addr, "--token-file", tokens.to_str().unwrap()],
        &input,
    );
    assert!(output.status.success(), "{output:?}");
    let got = replies(&output);
    assert_eq!(
        got[0]["result"]["isError"].as_bool(),
        Some(false),
        "{}",
        got[0]
    );
    assert_eq!(
        got[1]["result"]["structuredContent"]["ok"].as_bool(),
        Some(true)
    );
    // An adapter-side refusal still carries the kernel shape (D61).
    assert_eq!(got[2]["result"]["isError"].as_bool(), Some(true));
    assert_eq!(
        got[2]["result"]["structuredContent"]["error"]["code"].as_str(),
        Some("unknown_field")
    );
}

#[test]
fn remote_mode_without_a_daemon_returns_unreachable_not_a_crash() {
    let dir = TempDir::new("nodaemon");
    let tokens = dir.0.join("tokens");
    std::fs::write(&tokens, format!("w:{}\n", "e".repeat(64))).unwrap();
    let input = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"describe","arguments":{}}}"#;
    let output = run(
        &[
            "--remote",
            "127.0.0.1:1",
            "--token-file",
            tokens.to_str().unwrap(),
        ],
        input,
    );
    assert!(output.status.success());
    let r = &replies(&output)[0]["result"];
    assert_eq!(r["isError"].as_bool(), Some(true));
    assert_eq!(
        r["structuredContent"]["error"]["code"].as_str(),
        Some("unreachable")
    );
}

#[test]
fn remote_with_a_writer_flag_is_a_usage_error() {
    let output = run(
        &["--remote", "h:1", "--token-file", "t", "--writer", "w"],
        "",
    );
    assert_eq!(output.status.code(), Some(2));
}
