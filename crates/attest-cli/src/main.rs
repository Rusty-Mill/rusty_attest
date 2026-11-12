//! `attest-cli`: the JSON command-line adapter (D15, D26, D45).
//!
//! Reads one JSON request per stdin line and writes one JSON response per
//! stdout line. Exit codes: 0 at end of input, 1 if the store cannot open,
//! 2 on a usage error.

use std::io::{self, BufRead, Write};
use std::process::ExitCode;

use attest::adapter::{now, parse_args, usage, Args};
use attest::domain::json::to_json;
use attest::domain::kernel::open_failure;
use attest::store::{FileStore, StoreConfig};
use attest::{Ctx, Kernel, LogError};

fn run(args: Args) -> io::Result<ExitCode> {
    let mut out = io::stdout().lock();
    let opened: Result<_, LogError> =
        FileStore::open(&args.data_dir, StoreConfig::default()).and_then(Kernel::open);
    let mut kernel = match opened {
        Ok(kernel) => kernel,
        Err(err) => {
            writeln!(out, "{}", to_json(&open_failure(err)))?;
            return Ok(ExitCode::from(1));
        }
    };
    for line in io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let ctx = Ctx {
            writer: args.writer.as_deref(),
            now: now(),
        };
        writeln!(out, "{}", kernel.handle_json(&line, &ctx))?;
        out.flush()?;
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(msg) => {
            eprintln!("{msg}\n{}", usage("attest-cli"));
            return ExitCode::from(2);
        }
    };
    match run(args) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("attest-cli: {err}");
            ExitCode::from(1)
        }
    }
}
