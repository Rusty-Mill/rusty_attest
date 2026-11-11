//! `attest-cli`: the JSON command-line adapter (D15, D26, D45).
//!
//! Reads one JSON request per stdin line and writes one JSON response per
//! stdout line. Exit codes: 0 at end of input, 1 if the store cannot open,
//! 2 on a usage error.

use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use attest::domain::json::to_json;
use attest::domain::kernel::open_failure;
use attest::store::{FileStore, StoreConfig};
use attest::{Ctx, Kernel, LogError, Timestamp};

const USAGE: &str = "usage: attest-cli --data-dir <path> [--writer <name>]";

/// Parsed command-line flags.
#[derive(Debug, PartialEq)]
struct Args {
    data_dir: PathBuf,
    writer: Option<String>,
}

fn parse_args(args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut data_dir = None;
    let mut writer = None;
    let mut args = args;
    while let Some(flag) = args.next() {
        let slot = match flag.as_str() {
            "--data-dir" => &mut data_dir,
            "--writer" => &mut writer,
            other => return Err(format!("unknown argument `{other}`")),
        };
        let value = args
            .next()
            .ok_or_else(|| format!("`{flag}` needs a value"))?;
        if slot.replace(value).is_some() {
            return Err(format!("`{flag}` given twice"));
        }
    }
    let data_dir = data_dir.ok_or("`--data-dir` is required")?;
    Ok(Args {
        data_dir: PathBuf::from(data_dir),
        writer,
    })
}

fn now() -> Timestamp {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = i64::try_from(since.as_secs()).unwrap_or(i64::MAX);
    Timestamp::from_unix(secs, since.subsec_nanos()).unwrap_or(Timestamp::EPOCH)
}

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
            eprintln!("{msg}\n{USAGE}");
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

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Args, String> {
        parse_args(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn parses_flags() {
        let a = parse(&["--writer", "w1", "--data-dir", "/d"]).unwrap();
        assert_eq!(
            a,
            Args {
                data_dir: "/d".into(),
                writer: Some("w1".into())
            }
        );
        assert_eq!(parse(&["--data-dir", "/d"]).unwrap().writer, None);
    }

    #[test]
    fn refuses_bad_usage() {
        assert!(parse(&[]).is_err());
        assert!(parse(&["--data-dir"]).is_err());
        assert!(parse(&["--data-dir", "a", "--data-dir", "b"]).is_err());
        assert!(parse(&["--dir", "a"]).is_err());
    }
}
