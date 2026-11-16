//! `attest-daemon`: serves one store to authenticated clients (D77 to D83).
//!
//! Exit codes: 1 if the store cannot open (the error JSON goes to stderr; the
//! daemon never waits for or steals the lock, D83) or a startup check fails,
//! 2 on a usage error.

use std::fs::OpenOptions;
use std::io::Write;
use std::net::TcpListener;
use std::path::Path;
use std::process::ExitCode;

use attest::adapter::wire;
use attest::domain::json::to_json;
use attest::domain::kernel::open_failure;
use attest::store::{FileStore, StoreConfig};
use attest::{Kernel, LogError};
use attest_daemon::args::{parse, Command, USAGE};

fn main() -> ExitCode {
    let command = match parse(std::env::args().skip(1)) {
        Ok(command) => command,
        Err(msg) => {
            eprintln!("{msg}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let result = match command {
        Command::NewToken { writer, token_file } => new_token(&writer, &token_file),
        Command::Serve {
            data_dir,
            listen,
            token_file,
        } => serve(&data_dir, listen, &token_file),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            if !msg.is_empty() {
                eprintln!("attest-daemon: {msg}");
            }
            ExitCode::from(1)
        }
    }
}

fn new_token(writer: &str, file: &Path) -> Result<(), String> {
    let secret = wire::random_hex(32)?;
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut out = options
        .open(file)
        .map_err(|e| format!("{}: {e}", file.display()))?;
    writeln!(out, "{writer}:{secret}").map_err(|e| e.to_string())?;
    println!("{writer}:{secret}");
    Ok(())
}

fn serve(data_dir: &Path, listen: std::net::SocketAddr, token_file: &Path) -> Result<(), String> {
    check_token_file(token_file)?;
    let opened: Result<_, LogError> =
        FileStore::open(data_dir, StoreConfig::default()).and_then(Kernel::open);
    let kernel = opened.map_err(|err| {
        eprintln!("{}", to_json(&open_failure(err)));
        String::new()
    })?;
    let listener = TcpListener::bind(listen).map_err(|e| format!("{listen}: {e}"))?;
    let bound = listener.local_addr().map_err(|e| e.to_string())?;
    println!("listening {bound}");
    std::io::stdout().flush().map_err(|e| e.to_string())?;
    attest_daemon::serve(listener, kernel, token_file.to_path_buf()).map_err(|e| e.to_string())
}

/// The file must hold a valid credential, and on Unix be private (D80).
fn check_token_file(file: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    if wire::parse_tokens(&text)?.is_empty() {
        return Err("token file is empty; create one with --new-token".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(file)
            .map_err(|e| e.to_string())?
            .permissions()
            .mode();
        if mode & 0o077 != 0 {
            return Err(format!(
                "{} must not be group or world accessible (chmod 600)",
                file.display()
            ));
        }
    }
    #[cfg(not(unix))]
    eprintln!(
        "attest-daemon: warning: cannot check that {} is private",
        file.display()
    );
    Ok(())
}
