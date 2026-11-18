//! The Attest daemon: one kernel thread owns the store and its lock (D46);
//! one thread per connection feeds it through a bounded FIFO queue (D82).
//! Wire format and authentication: D79, D80.

pub mod args;
pub mod http;
pub mod oauth;

use std::io::{self, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{channel, sync_channel, Sender, SyncSender, TrySendError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use attest::adapter::now;
use attest::adapter::wire::{self, LineError, Token, PROTOCOL};
use attest::domain::json::to_json;
use attest::{Ctx, Kernel, Log};
use rusty_serde::Value;

/// Requests waiting for the kernel thread (D82).
pub const QUEUE: usize = 256;
/// Simultaneous connections (D82).
pub const MAX_CONNS: usize = 64;

/// Each listener's share of the [`MAX_CONNS`] total (D96): all of it when one
/// listener runs, half when both do, so the daemon never holds more than the
/// total. `rusty_serve` keeps its own count, so the budget is divided, not shared.
pub const fn conn_share(http_on: bool) -> usize {
    if http_on {
        MAX_CONNS / 2
    } else {
        MAX_CONNS
    }
}
/// A connection with no request for this long is closed (D82).
pub const IDLE: Duration = Duration::from_secs(600);
/// Time a client has to finish the handshake.
const HANDSHAKE: Duration = Duration::from_secs(10);
/// A reply that makes no write progress for this long drops the connection,
/// so a peer that stops reading cannot hold a slot.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// Per-connection time limits.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Close after this long without a request.
    pub idle: Duration,
    /// Close when a write makes no progress for this long.
    pub write: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            idle: IDLE,
            write: WRITE_TIMEOUT,
        }
    }
}

struct Job {
    writer: String,
    line: String,
    reply: Sender<String>,
}

struct Shared {
    queue: SyncSender<Job>,
    depth: AtomicUsize,
    snapshot: AtomicU64,
    conns: AtomicUsize,
    /// TCP connections admitted at once (D96).
    share: AtomicUsize,
    started: Instant,
    tokens: PathBuf,
    limits: Limits,
}

/// A running kernel thread and its queue; serve TCP and HTTP clients from it.
#[derive(Clone)]
pub struct Daemon {
    shared: Arc<Shared>,
}

impl Daemon {
    /// Moves `kernel` onto its own thread and returns the handle to feed it.
    pub fn start<L: Log + Send + 'static>(
        kernel: Kernel<L>,
        tokens: PathBuf,
        limits: Limits,
    ) -> Daemon {
        let (queue, jobs) = sync_channel::<Job>(QUEUE);
        let shared = Arc::new(Shared {
            queue,
            depth: AtomicUsize::new(0),
            snapshot: AtomicU64::new(kernel.snapshot()),
            conns: AtomicUsize::new(0),
            share: AtomicUsize::new(MAX_CONNS),
            started: Instant::now(),
            tokens,
            limits,
        });
        let state = shared.clone();
        std::thread::spawn(move || kernel_loop(kernel, jobs, &state));
        Daemon { shared }
    }

    /// Divides the connection cap between the listeners that will run (D96).
    /// Call before serving; `http_on` is whether `--http` is given.
    pub fn split_connections(&self, http_on: bool) {
        self.shared.share.store(conn_share(http_on), Relaxed);
    }

    /// Serves the line protocol on `listener` forever (D79).
    pub fn serve_tcp(&self, listener: TcpListener) -> io::Result<()> {
        let shared = &self.shared;
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            if shared.conns.fetch_add(1, Relaxed) >= shared.share.load(Relaxed) {
                shared.conns.fetch_sub(1, Relaxed);
                let _ = stream.set_write_timeout(Some(shared.limits.write));
                let _ = refuse(&stream, "busy", "too many connections");
                continue;
            }
            let shared = shared.clone();
            std::thread::spawn(move || {
                let _ = connection(stream, &shared);
                shared.conns.fetch_sub(1, Relaxed);
            });
        }
        Ok(())
    }
}

/// Serves `listener` forever. `kernel` is moved onto the kernel thread.
pub fn serve<L: Log + Send + 'static>(
    listener: TcpListener,
    kernel: Kernel<L>,
    tokens: PathBuf,
) -> io::Result<()> {
    serve_with(listener, kernel, tokens, Limits::default())
}

/// [`serve`] with explicit time limits.
pub fn serve_with<L: Log + Send + 'static>(
    listener: TcpListener,
    kernel: Kernel<L>,
    tokens: PathBuf,
    limits: Limits,
) -> io::Result<()> {
    Daemon::start(kernel, tokens, limits).serve_tcp(listener)
}

fn kernel_loop<L: Log>(mut kernel: Kernel<L>, jobs: std::sync::mpsc::Receiver<Job>, sh: &Shared) {
    for job in jobs {
        sh.depth.fetch_sub(1, Relaxed);
        let ctx = Ctx {
            writer: Some(&job.writer),
            now: now(),
        };
        let reply = kernel.handle_json(&job.line, &ctx);
        sh.snapshot.store(kernel.snapshot(), Relaxed);
        let _ = job.reply.send(reply);
    }
}

fn refuse(mut stream: &TcpStream, code: &'static str, message: &str) -> io::Result<()> {
    writeln!(stream, "{}", wire::refusal_line(code, message))
}

fn connection(stream: TcpStream, sh: &Shared) -> io::Result<()> {
    stream.set_read_timeout(Some(HANDSHAKE))?;
    stream.set_write_timeout(Some(sh.limits.write))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut out = stream;
    let Some(token) = handshake(&mut reader, &mut out, sh)? else {
        return Ok(());
    };
    out.set_read_timeout(Some(sh.limits.idle))?;
    let (reply_tx, replies) = channel::<String>();
    loop {
        let line = match wire::read_line(&mut reader) {
            Ok(Some(line)) => line,
            Ok(None) | Err(LineError::Io(_)) => return Ok(()),
            Err(LineError::TooLarge) => return refuse(&out, "too_large", "line exceeds 4 MiB"),
            Err(LineError::Encoding) => return refuse(&out, "bad_json", "line is not UTF-8"),
        };
        if line.trim().is_empty() {
            continue;
        }
        // Revocation or rotation takes effect on the next request (D80).
        if lookup(&sh.tokens, &token.writer).as_ref() != Some(&token) {
            return refuse(&out, "unauthorized", "credential revoked or replaced");
        }
        let reply = if is_status(&line) {
            status(sh)
        } else {
            submit(sh, &token.writer, line, &reply_tx, &replies)
        };
        writeln!(out, "{reply}")?;
    }
}

/// The D80 handshake; the bound writer on success, `None` after a refusal.
fn handshake(
    reader: &mut BufReader<TcpStream>,
    out: &mut TcpStream,
    sh: &Shared,
) -> io::Result<Option<Token>> {
    let nonce = wire::random_hex(16).map_err(io::Error::other)?;
    let hello = obj([
        ("hello", "attest".into()),
        ("protocol", PROTOCOL.into()),
        ("version", env!("CARGO_PKG_VERSION").into()),
        ("nonce", nonce.as_str().into()),
    ]);
    writeln!(out, "{}", to_json(&hello))?;
    let Ok(Some(line)) = wire::read_line(reader) else {
        return Ok(None);
    };
    let Ok(reply) = rusty_serde::json::from_str::<Value>(&line) else {
        return deny(out, "unauthorized");
    };
    if reply.get("protocol").and_then(Value::as_u64) != Some(PROTOCOL) {
        return deny(out, "protocol_mismatch");
    }
    let auth = reply.get("auth");
    let claimed = auth.and_then(|a| a.get("writer")).and_then(Value::as_str);
    let mac = auth
        .and_then(|a| a.get("mac"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let Some(token) = claimed.and_then(|w| authenticate(&sh.tokens, w, &nonce, mac)) else {
        return deny(out, "unauthorized");
    };
    let ack = obj([
        ("ok", true.into()),
        ("writer", token.writer.as_str().into()),
        ("protocol", PROTOCOL.into()),
        ("snapshot", sh.snapshot.load(Relaxed).into()),
    ]);
    writeln!(out, "{}", to_json(&ack))?;
    Ok(Some(token))
}

fn deny(out: &mut TcpStream, code: &str) -> io::Result<Option<Token>> {
    let body = obj([("ok", false.into()), ("code", code.into())]);
    writeln!(out, "{}", to_json(&body))?;
    Ok(None)
}

/// The credential for `writer`, read afresh from the file each time so a
/// removed or replaced line takes effect without a restart (D80).
fn lookup(file: &PathBuf, writer: &str) -> Option<Token> {
    let text = std::fs::read_to_string(file).ok()?;
    let tokens = match wire::parse_tokens(&text) {
        Ok(tokens) => tokens,
        Err(err) => {
            eprintln!("attest-daemon: {err}");
            return None;
        }
    };
    tokens.into_iter().find(|t| t.writer == writer)
}

/// The credential if `writer` holds one whose MAC over `nonce` is `mac`.
fn authenticate(file: &PathBuf, writer: &str, nonce: &str, mac: &str) -> Option<Token> {
    let found = lookup(file, writer);
    let secret = found.as_ref().map_or("0".repeat(64), |t| t.secret.clone());
    let ok = wire::ct_eq(&wire::mac(&secret, nonce), mac);
    found.filter(|_| ok)
}

fn submit(
    sh: &Shared,
    writer: &str,
    line: String,
    reply_tx: &Sender<String>,
    replies: &std::sync::mpsc::Receiver<String>,
) -> String {
    let job = Job {
        writer: writer.into(),
        line,
        reply: reply_tx.clone(),
    };
    sh.depth.fetch_add(1, Relaxed);
    match sh.queue.try_send(job) {
        Ok(()) => replies
            .recv()
            .unwrap_or_else(|_| wire::refusal_line("unreachable", "kernel thread stopped")),
        Err(err) => {
            sh.depth.fetch_sub(1, Relaxed);
            match err {
                TrySendError::Full(_) => wire::refusal_line("busy", "write queue is full; retry"),
                TrySendError::Disconnected(_) => {
                    wire::refusal_line("unreachable", "kernel thread stopped")
                }
            }
        }
    }
}

fn is_status(line: &str) -> bool {
    line.contains("\"daemon\"")
        && rusty_serde::json::from_str::<Value>(line)
            .ok()
            .and_then(|v| {
                v.get("daemon")
                    .and_then(Value::as_str)
                    .map(|s| s == "status")
            })
            .unwrap_or(false)
}

fn status(sh: &Shared) -> String {
    to_json(&obj([
        ("ok", true.into()),
        ("daemon", "status".into()),
        ("version", env!("CARGO_PKG_VERSION").into()),
        ("protocol", PROTOCOL.into()),
        ("snapshot", sh.snapshot.load(Relaxed).into()),
        ("queue_depth", (sh.depth.load(Relaxed) as u64).into()),
        // TCP connections only; HTTP keeps its own count (D96).
        ("connections", (sh.conns.load(Relaxed) as u64).into()),
        ("uptime_s", sh.started.elapsed().as_secs().into()),
    ]))
}

fn obj<const N: usize>(fields: [(&str, Value); N]) -> Value {
    attest::domain::json::obj(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_listeners_never_hold_more_than_the_total() {
        assert_eq!(conn_share(false), MAX_CONNS);
        assert_eq!(conn_share(true) * 2, MAX_CONNS);
    }
}
