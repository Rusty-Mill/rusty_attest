//! What every adapter binary shares: its flags and the wall clock (D63).
//!
//! Kept outside [`crate::domain`] because the clock is I/O.

pub mod tools;
pub mod wire;

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::domain::time::Timestamp;

/// The flags every adapter takes: `--data-dir <path> [--writer <name>]`.
#[derive(Debug, PartialEq, Eq)]
pub struct Args {
    /// Store directory.
    pub data_dir: PathBuf,
    /// Writer string for writes (D19); writes are refused without one.
    pub writer: Option<String>,
}

/// The usage line for the binary `bin`.
pub fn usage(bin: &str) -> String {
    format!("usage: {bin} --data-dir <path> [--writer <name>]")
}

/// Parses the flags after the program name.
pub fn parse_args(args: impl Iterator<Item = String>) -> Result<Args, String> {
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

/// The current UTC time from the system clock.
pub fn now() -> Timestamp {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = i64::try_from(since.as_secs()).unwrap_or(i64::MAX);
    Timestamp::from_unix(secs, since.subsec_nanos()).unwrap_or(Timestamp::EPOCH)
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

    #[test]
    fn clock_is_after_epoch() {
        assert!(now() > Timestamp::EPOCH);
    }
}
