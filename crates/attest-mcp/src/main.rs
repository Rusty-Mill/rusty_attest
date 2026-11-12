//! `attest-mcp`: the MCP stdio server (D58, D59).
//!
//! Reads one JSON-RPC message per stdin line and writes replies, one per
//! line, to stdout; stdout carries nothing else. Exit codes: 0 at end of
//! input, 1 if the store cannot open (the error JSON goes to stderr), 2 on a
//! usage error.

use std::io::{self, BufRead, Write};
use std::process::ExitCode;

use attest::adapter::{now, parse_args, usage, Args};
use attest::domain::json::to_json;
use attest::domain::kernel::open_failure;
use attest::store::{FileStore, StoreConfig};
use attest::{Ctx, Kernel, LogError};
use attest_mcp::handle_line;

fn run(args: Args) -> io::Result<ExitCode> {
    let opened: Result<_, LogError> =
        FileStore::open(&args.data_dir, StoreConfig::default()).and_then(Kernel::open);
    let mut kernel = match opened {
        Ok(kernel) => kernel,
        Err(err) => {
            eprintln!("{}", to_json(&open_failure(err)));
            return Ok(ExitCode::from(1));
        }
    };
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let ctx = Ctx {
            writer: args.writer.as_deref(),
            now: now(),
        };
        if let Some(reply) = handle_line(&mut kernel, &line, &ctx) {
            writeln!(out, "{reply}")?;
            out.flush()?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(msg) => {
            eprintln!("{msg}\n{}", usage("attest-mcp"));
            return ExitCode::from(2);
        }
    };
    match run(args) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("attest-mcp: {err}");
            ExitCode::from(1)
        }
    }
}
