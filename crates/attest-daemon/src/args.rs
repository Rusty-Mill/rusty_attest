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
        /// The HTTP MCP listener, when asked for (D86).
        http: Option<Http>,
    },
    /// Append a credential for `writer` to the token file and print it.
    NewToken {
        /// Writer the credential binds.
        writer: String,
        /// Credentials file.
        token_file: PathBuf,
    },
}

/// The `--http` listener's settings (D88).
#[derive(Debug, PartialEq, Eq)]
pub struct Http {
    /// Address to bind.
    pub addr: SocketAddr,
    /// `Host` values accepted; empty means loopback names only.
    pub hosts: Vec<String>,
    /// `Origin` values accepted.
    pub origins: Vec<String>,
    /// Public origin that turns OAuth on (D93).
    pub issuer: Option<String>,
}

/// The usage line.
pub const USAGE: &str = "usage: attest-daemon --data-dir <path> --listen <ip:port> --token-file <path> [--http <ip:port> [--http-host <name>]... [--http-origin <url>]... [--http-issuer <origin>]] [--allow-any-interface]\n       attest-daemon --new-token <writer> --token-file <path>";

/// Parses the flags after the program name.
pub fn parse(args: impl Iterator<Item = String>) -> Result<Command, String> {
    let (mut data_dir, mut listen, mut token_file, mut new_token) = (None, None, None, None);
    let (mut http, mut hosts, mut origins) = (None, Vec::new(), Vec::new());
    let mut issuer = None;
    let mut any = false;
    let mut args = args;
    while let Some(flag) = args.next() {
        if flag == "--allow-any-interface" {
            any = true;
            continue;
        }
        if flag == "--http-host" || flag == "--http-origin" {
            let value = args
                .next()
                .ok_or_else(|| format!("`{flag}` needs a value"))?;
            let list = if flag == "--http-host" {
                &mut hosts
            } else {
                &mut origins
            };
            list.push(value);
            continue;
        }
        let slot = match flag.as_str() {
            "--http" => &mut http,
            "--http-issuer" => &mut issuer,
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
    let http = match http {
        Some(addr) => Some(http_settings(&addr, hosts, origins, issuer, any)?),
        None if hosts.is_empty() && origins.is_empty() && issuer.is_none() => None,
        None => {
            return Err("`--http-host`, `--http-origin` and `--http-issuer` need `--http`".into())
        }
    };
    Ok(Command::Serve {
        data_dir,
        listen,
        token_file,
        http,
    })
}

fn http_settings(
    addr: &str,
    hosts: Vec<String>,
    origins: Vec<String>,
    issuer: Option<String>,
    any: bool,
) -> Result<Http, String> {
    let addr: SocketAddr = addr
        .parse()
        .map_err(|e| format!("`--http` must be <ip>:<port>: {e}"))?;
    if addr.ip().is_unspecified() && !any {
        return Err("refusing to serve HTTP on every interface; bind one address, or pass `--allow-any-interface`".into());
    }
    if !addr.ip().is_loopback() && hosts.is_empty() {
        return Err("`--http` on a non-loopback address needs `--http-host <name>`".into());
    }
    if let Some(issuer) = &issuer {
        let parsed = rusty_oauth_server::validate_issuer(issuer)
            .map_err(|e| format!("`--http-issuer`: {e}"))?;
        if !hosts.iter().any(|h| h.eq_ignore_ascii_case(&parsed.host())) {
            return Err(format!(
                "`--http-issuer` host `{}` must also be given as `--http-host`",
                parsed.host()
            ));
        }
    }
    Ok(Http {
        addr,
        hosts,
        origins,
        issuer,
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

    fn serve_with(extra: &[&str]) -> Result<Command, String> {
        let mut a = vec![
            "--data-dir",
            "d",
            "--listen",
            "127.0.0.1:1",
            "--token-file",
            "t",
        ];
        a.extend_from_slice(extra);
        p(&a)
    }

    fn http_of(cmd: Result<Command, String>) -> Option<Http> {
        match cmd.unwrap() {
            Command::Serve { http, .. } => http,
            Command::NewToken { .. } => None,
        }
    }

    #[test]
    fn http_is_off_unless_asked_and_loopback_needs_no_host() {
        assert_eq!(http_of(serve_with(&[])), None);
        let h = http_of(serve_with(&["--http", "127.0.0.1:8080"])).unwrap();
        assert!(h.hosts.is_empty() && h.origins.is_empty());
        assert!(serve_with(&["--http-host", "x.example"]).is_err());
    }

    #[test]
    fn http_off_loopback_needs_a_host_and_every_interface_needs_the_flag() {
        assert!(serve_with(&["--http", "10.0.0.5:8080"]).is_err());
        let ok = serve_with(&[
            "--http",
            "10.0.0.5:8080",
            "--http-host",
            "a.example",
            "--http-host",
            "b.example",
        ]);
        assert_eq!(http_of(ok).unwrap().hosts, ["a.example", "b.example"]);
        assert!(serve_with(&["--http", "0.0.0.0:8080", "--http-host", "a"]).is_err());
        assert!(serve_with(&[
            "--http",
            "0.0.0.0:8080",
            "--http-host",
            "a",
            "--allow-any-interface"
        ])
        .is_ok());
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

    #[test]
    fn the_issuer_needs_http_https_and_its_host_allowed() {
        let base = ["--http", "127.0.0.1:8080", "--http-host", "a.example"];
        let with = |issuer: &str| {
            let mut a = base.to_vec();
            a.extend(["--http-issuer", issuer]);
            serve_with(&a)
        };
        let h = http_of(with("https://a.example")).unwrap();
        assert_eq!(h.issuer.as_deref(), Some("https://a.example"));
        assert!(with("http://a.example").is_err(), "https only");
        assert!(
            with("https://a.example/path").is_err(),
            "an origin, no path"
        );
        assert!(with("https://b.example").is_err(), "host must be allowed");
        assert!(serve_with(&["--http-issuer", "https://a.example"]).is_err());
        assert_eq!(http_of(serve_with(&base)).unwrap().issuer, None);
    }
}
