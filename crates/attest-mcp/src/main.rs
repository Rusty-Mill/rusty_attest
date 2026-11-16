//! `attest-mcp`: the MCP stdio server (D58, D59, D81).
//!
//! Reads one JSON-RPC message per stdin line and writes replies, one per
//! line, to stdout; stdout carries nothing else. Local mode owns the store;
//! remote mode is a thin client of `attest-daemon`. Exit codes: 0 at end of
//! input, 1 if the store cannot open or the token file cannot be read (the
//! error goes to stderr), 2 on a usage error.

use std::io::{self, BufRead, Write};
use std::process::ExitCode;

use attest::adapter::now;
use attest::domain::json::to_json;
use attest::domain::kernel::open_failure;
use attest::store::{FileStore, StoreConfig};
use attest::{Ctx, Kernel, LogError};
use attest_client::Client;
use attest_mcp::mode::{parse, Mode, USAGE};
use attest_mcp::{handle_line, handle_line_with, Remote};

/// Feeds each non-blank stdin line to `reply`, writing what it returns.
fn pump(mut reply: impl FnMut(&str) -> Option<String>) -> io::Result<ExitCode> {
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = reply(&line) {
            writeln!(out, "{reply}")?;
            out.flush()?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn run(mode: Mode) -> io::Result<ExitCode> {
    match mode {
        Mode::Local { data_dir, writer } => {
            let opened: Result<_, LogError> =
                FileStore::open(&data_dir, StoreConfig::default()).and_then(Kernel::open);
            let mut kernel = match opened {
                Ok(kernel) => kernel,
                Err(err) => {
                    eprintln!("{}", to_json(&open_failure(err)));
                    return Ok(ExitCode::from(1));
                }
            };
            pump(|line| {
                let ctx = Ctx {
                    writer: writer.as_deref(),
                    now: now(),
                };
                handle_line(&mut kernel, line, &ctx)
            })
        }
        Mode::Remote { addr, token_file } => {
            let token = std::fs::read_to_string(&token_file)
                .map_err(|e| format!("{}: {e}", token_file.display()))
                .and_then(|text| Client::read_token(&text));
            let token = match token {
                Ok(token) => token,
                Err(msg) => {
                    eprintln!("attest-mcp: {msg}");
                    return Ok(ExitCode::from(1));
                }
            };
            let mut backend = Remote(Client::new(addr, token));
            pump(|line| handle_line_with(&mut backend, line))
        }
    }
}

fn main() -> ExitCode {
    let mode = match parse(std::env::args().skip(1), |k| std::env::var(k).ok()) {
        Ok(mode) => mode,
        Err(msg) => {
            eprintln!("{msg}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(mode) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("attest-mcp: {err}");
            ExitCode::from(1)
        }
    }
}
