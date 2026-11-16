//! Daemon flags (D79, D80).

use std::net::SocketAddr;
use std::path::PathBuf;

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    /// Serve the store.
    Serve {
        /// Store directory.
        data_dir: PathBuf,
        /// Address to bind; never defaulted.
        listen: SocketAddr,
        /// Credentials file.
        token_file: PathBuf,
    },
    /// Append a credential for `writer` to the token file and print it.
    NewToken {
        /// Writer the credential binds.
        writer: String,
        /// Credentials file.
        token_file: PathBuf,
    },
}

/// The usage line.
pub const USAGE: &str = "usage: attest-daemon --data-dir <path> --listen <ip:port> --token-file <path> [--allow-any-interface]\n       attest-daemon --new-token <writer> --token-file <path>";

/// Parses the flags after the program name.
pub fn parse(args: impl Iterator<Item = String>) -> Result<Command, String> {
    let (mut data_dir, mut listen, mut token_file, mut new_token) = (None, None, None, None);
    let mut any = false;
    let mut args = args;
    while let Some(flag) = args.next() {
        if flag == "--allow-any-interface" {
            any = true;
            continue;
        }
        let slot = match flag.as_str() {
            "--data-dir" => &mut data_dir,
            "--listen" => &mut listen,
            "--token-file" => &mut token_file,
            "--new-token" => &mut new_token,
            other => return Err(format!("unknown argument `{other}`")),
        };
        let value = args
            .next()
            .ok_or_else(|| format!("`{flag}` needs a value"))?;
        if slot.replace(value).is_some() {
            return Err(format!("`{flag}` given twice"));
        }
    }
    let token_file = PathBuf::from(token_file.ok_or("`--token-file` is required")?);
    if let Some(writer) = new_token {
        if data_dir.is_some() || listen.is_some() || any {
            return Err("`--new-token` takes only `--token-file`".into());
        }
        if writer.is_empty() || writer.contains(|c: char| c.is_whitespace() || c == ':') {
            return Err("writer must be non-empty, without spaces or `:`".into());
        }
        return Ok(Command::NewToken { writer, token_file });
    }
    let data_dir = PathBuf::from(data_dir.ok_or("`--data-dir` is required")?);
    let listen: SocketAddr = listen
        .ok_or("`--listen` is required (no default address)")?
        .parse()
        .map_err(|e| format!("`--listen` must be <ip>:<port>: {e}"))?;
    if listen.ip().is_unspecified() && !any {
        return Err("refusing to listen on every interface; bind the mesh address, or pass `--allow-any-interface`".into());
    }
    Ok(Command::Serve {
        data_dir,
        listen,
        token_file,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Command, String> {
        parse(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn serve_needs_everything_and_no_default_address() {
        assert!(p(&["--data-dir", "d", "--token-file", "t"]).is_err());
        assert!(p(&["--data-dir", "d", "--listen", "127.0.0.1:1"]).is_err());
        assert!(matches!(
            p(&[
                "--data-dir",
                "d",
                "--listen",
                "127.0.0.1:0",
                "--token-file",
                "t"
            ]),
            Ok(Command::Serve { .. })
        ));
    }

    #[test]
    fn every_interface_needs_the_flag() {
        let base = ["--data-dir", "d", "--token-file", "t", "--listen"];
        for addr in ["0.0.0.0:1", "[::]:1"] {
            let mut a = base.to_vec();
            a.push(addr);
            assert!(p(&a).is_err());
            a.push("--allow-any-interface");
            assert!(p(&a).is_ok());
        }
    }

    #[test]
    fn new_token_mode() {
        assert_eq!(
            p(&["--new-token", "nano", "--token-file", "t"]),
            Ok(Command::NewToken {
                writer: "nano".into(),
                token_file: "t".into()
            })
        );
        assert!(p(&["--new-token", "a b", "--token-file", "t"]).is_err());
        assert!(p(&[
            "--new-token",
            "a",
            "--token-file",
            "t",
            "--listen",
            "1.2.3.4:5"
        ])
        .is_err());
    }
}
