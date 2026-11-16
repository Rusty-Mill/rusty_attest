//! `attest-mcp` flags and environment: local store or remote daemon (D81).

use std::path::PathBuf;

/// Where the server gets its answers.
#[derive(Debug, PartialEq, Eq)]
pub enum Mode {
    /// An in-process kernel on a data dir; the writer is configured here (D59).
    Local {
        /// Store directory.
        data_dir: PathBuf,
        /// Writer string for writes.
        writer: Option<String>,
    },
    /// A daemon; the writer is bound to the token (D80).
    Remote {
        /// `host:port`.
        addr: String,
        /// File holding the credential; the secret is never a flag value.
        token_file: PathBuf,
    },
}

/// The usage text.
pub const USAGE: &str = "usage: attest-mcp --data-dir <path> [--writer <name>]\n       attest-mcp --remote <host:port> --token-file <path>   (or env ATTEST_REMOTE, ATTEST_TOKEN_FILE)";

/// Parses the flags after the program name; `env` reads the environment.
pub fn parse(
    args: impl Iterator<Item = String>,
    env: impl Fn(&str) -> Option<String>,
) -> Result<Mode, String> {
    let (mut data_dir, mut writer, mut remote, mut token_file) = (None, None, None, None);
    let mut args = args;
    while let Some(flag) = args.next() {
        let slot = match flag.as_str() {
            "--data-dir" => &mut data_dir,
            "--writer" => &mut writer,
            "--remote" => &mut remote,
            "--token-file" => &mut token_file,
            other => return Err(format!("unknown argument `{other}`")),
        };
        let value = args
            .next()
            .ok_or_else(|| format!("`{flag}` needs a value"))?;
        if slot.replace(value).is_some() {
            return Err(format!("`{flag}` given twice"));
        }
    }
    let remote = remote
        .or_else(|| env("ATTEST_REMOTE"))
        .filter(|r| !r.is_empty());
    let Some(addr) = remote else {
        if token_file.is_some() {
            return Err("`--token-file` needs `--remote`".into());
        }
        let data_dir = data_dir.ok_or("`--data-dir` is required (or `--remote`)")?;
        return Ok(Mode::Local {
            data_dir: data_dir.into(),
            writer,
        });
    };
    if data_dir.is_some() {
        return Err(
            "`--data-dir` and `--remote` are exclusive; there is no fallback to a local store"
                .into(),
        );
    }
    if writer.is_some() {
        return Err("`--writer` is not allowed with `--remote`; the token sets the writer".into());
    }
    let token_file = token_file
        .or_else(|| env("ATTEST_TOKEN_FILE"))
        .filter(|t| !t.is_empty())
        .ok_or("`--token-file` (or ATTEST_TOKEN_FILE) is required with `--remote`")?;
    Ok(Mode::Remote {
        addr,
        token_file: token_file.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str], env: &[(&str, &str)]) -> Result<Mode, String> {
        parse(args.iter().map(|s| s.to_string()), |k| {
            env.iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        })
    }

    #[test]
    fn local_is_unchanged() {
        assert_eq!(
            p(&["--data-dir", "d", "--writer", "w"], &[]),
            Ok(Mode::Local {
                data_dir: "d".into(),
                writer: Some("w".into())
            })
        );
        assert!(p(&[], &[]).is_err());
        assert!(p(&["--data-dir", "d", "--token-file", "t"], &[]).is_err());
    }

    #[test]
    fn remote_from_flags_or_env() {
        let want = Ok(Mode::Remote {
            addr: "h:1".into(),
            token_file: "t".into(),
        });
        assert_eq!(p(&["--remote", "h:1", "--token-file", "t"], &[]), want);
        assert_eq!(
            p(&[], &[("ATTEST_REMOTE", "h:1"), ("ATTEST_TOKEN_FILE", "t")]),
            want
        );
    }

    #[test]
    fn remote_refuses_mixing_and_missing_token() {
        assert!(p(
            &["--remote", "h:1", "--data-dir", "d", "--token-file", "t"],
            &[]
        )
        .is_err());
        assert!(p(
            &["--remote", "h:1", "--writer", "w", "--token-file", "t"],
            &[]
        )
        .is_err());
        assert!(p(&["--remote", "h:1"], &[]).is_err());
        assert!(p(
            &["--data-dir", "d"],
            &[("ATTEST_REMOTE", "h:1"), ("ATTEST_TOKEN_FILE", "t")]
        )
        .is_err());
    }
}
