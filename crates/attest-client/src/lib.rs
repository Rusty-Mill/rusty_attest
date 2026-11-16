//! Client for the Attest daemon (D79 to D82).
//!
//! [`Client::request`] always returns one JSON line: the daemon's reply, or a
//! transport refusal in the kernel's refusal shape.

use std::io::{BufReader, Write};
use std::net::TcpStream;
use std::time::Duration;

use attest::adapter::wire::{self, LineError, Token, PROTOCOL};
use rusty_serde::Value;

/// Read and write timeout for a reply (D82).
pub const READ_TIMEOUT: Duration = Duration::from_secs(30);

/// A transport failure: refusal code, what happened, and whether the request
/// may have reached the daemon.
#[derive(Debug)]
struct Fail(&'static str, String, bool);

struct Conn {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
}

/// One authenticated connection, re-opened when it drops.
pub struct Client {
    addr: String,
    token: Token,
    timeout: Duration,
    conn: Option<Conn>,
}

impl Client {
    /// A client for `addr` (`host:port`) with one credential; connects on first use.
    pub fn new(addr: impl Into<String>, token: Token) -> Client {
        Client {
            addr: addr.into(),
            token,
            timeout: READ_TIMEOUT,
            conn: None,
        }
    }

    /// Bounds each socket read and write to `timeout` (default [`READ_TIMEOUT`]).
    pub fn with_timeout(mut self, timeout: Duration) -> Client {
        self.timeout = timeout;
        self
    }

    /// The credential from a token file: its first line (D80).
    pub fn read_token(text: &str) -> Result<Token, String> {
        wire::parse_tokens(text)?
            .into_iter()
            .next()
            .ok_or_else(|| "token file has no `<writer>:<secret>` line".into())
    }

    /// Sends one request line and returns one reply line. A request is
    /// retried once after a dropped connection if it is a read or a write
    /// with an `idem_key`; otherwise the outcome is reported unknown (D82).
    pub fn request(&mut self, line: &str) -> String {
        let retry_safe = retry_safe(line);
        let mut attempt = 0;
        loop {
            let fail = match self.try_once(line) {
                Ok(reply) => return reply,
                Err(fail) => fail,
            };
            self.conn = None;
            attempt += 1;
            let transient = fail.0 == "unreachable" && (!fail.2 || retry_safe);
            if attempt < 2 && transient {
                continue;
            }
            let mut message = fail.1;
            if fail.2 && !retry_safe {
                message.push_str("; outcome unknown, read before retrying");
            }
            return wire::refusal_line(fail.0, &message);
        }
    }

    fn try_once(&mut self, line: &str) -> Result<String, Fail> {
        if self.conn.is_none() {
            self.conn = Some(self.connect()?);
        }
        let conn = self
            .conn
            .as_mut()
            .ok_or(Fail("unreachable", "no connection".into(), false))?;
        writeln!(conn.writer, "{line}")
            .and_then(|()| conn.writer.flush())
            .map_err(|e| match is_timeout(&e) {
                true => Fail("timeout", "no progress sending the request".into(), true),
                false => Fail("unreachable", e.to_string(), true),
            })?;
        match wire::read_line(&mut conn.reader) {
            Ok(Some(reply)) => Ok(reply),
            Ok(None) => Err(Fail(
                "unreachable",
                "daemon closed the connection".into(),
                true,
            )),
            Err(err) => Err(line_fail(err, true)),
        }
    }

    fn connect(&self) -> Result<Conn, Fail> {
        let unreachable =
            |e: std::io::Error| Fail("unreachable", format!("{}: {e}", self.addr), false);
        let stream = TcpStream::connect(&self.addr).map_err(unreachable)?;
        stream
            .set_read_timeout(Some(self.timeout))
            .and_then(|()| stream.set_write_timeout(Some(self.timeout)))
            .map_err(unreachable)?;
        let writer = stream.try_clone().map_err(unreachable)?;
        let mut conn = Conn {
            reader: BufReader::new(stream),
            writer,
        };
        self.handshake(&mut conn)?;
        Ok(conn)
    }

    fn handshake(&self, conn: &mut Conn) -> Result<(), Fail> {
        let hello = self.read_json(conn)?;
        if hello.get("hello").and_then(Value::as_str) != Some("attest") {
            return Err(Fail(
                "protocol_mismatch",
                "peer is not an Attest daemon".into(),
                false,
            ));
        }
        if hello.get("protocol").and_then(Value::as_u64) != Some(PROTOCOL) {
            return Err(Fail(
                "protocol_mismatch",
                format!("client speaks protocol {PROTOCOL}; daemon does not"),
                false,
            ));
        }
        let nonce = hello
            .get("nonce")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let auth = Value::Map(vec![
            (
                "auth".into(),
                Value::Map(vec![
                    ("writer".into(), self.token.writer.as_str().into()),
                    ("mac".into(), wire::mac(&self.token.secret, nonce).into()),
                ]),
            ),
            ("protocol".into(), PROTOCOL.into()),
        ]);
        writeln!(conn.writer, "{}", attest::domain::json::to_json(&auth))
            .map_err(|e| Fail("unreachable", e.to_string(), false))?;
        let ack = self.read_json(conn)?;
        if ack.get("ok").and_then(Value::as_bool) == Some(true) {
            return Ok(());
        }
        let code = match ack.get("code").and_then(Value::as_str) {
            Some("protocol_mismatch") => "protocol_mismatch",
            _ => "unauthorized",
        };
        Err(Fail(code, "daemon refused the credential".into(), false))
    }

    fn read_json(&self, conn: &mut Conn) -> Result<Value, Fail> {
        let line = wire::read_line(&mut conn.reader)
            .map_err(|e| line_fail(e, false))?
            .ok_or(Fail(
                "unreachable",
                "daemon closed the connection".into(),
                false,
            ))?;
        rusty_serde::json::from_str(&line).map_err(|_| {
            Fail(
                "protocol_mismatch",
                "daemon sent invalid JSON".into(),
                false,
            )
        })
    }
}

fn line_fail(err: LineError, sent: bool) -> Fail {
    match err {
        LineError::TooLarge => Fail("too_large", "reply exceeds the line limit".into(), sent),
        LineError::Encoding => Fail("protocol_mismatch", "reply is not UTF-8".into(), sent),
        LineError::Io(e) if is_timeout(&e) => Fail(
            "timeout",
            "no progress within the timeout".to_string(),
            sent,
        ),
        LineError::Io(e) => Fail("unreachable", e.to_string(), sent),
    }
}

fn is_timeout(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    )
}

/// Reads and writes with an `idem_key` may be sent twice; other writes may not.
fn retry_safe(line: &str) -> bool {
    let Ok(request) = rusty_serde::json::from_str::<Value>(line) else {
        return true;
    };
    request.get("op").and_then(Value::as_str) != Some("write") || request.get("idem_key").is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_rule() {
        assert!(retry_safe(r#"{"op":"get"}"#));
        assert!(retry_safe(r#"{"op":"write","idem_key":"k"}"#));
        assert!(!retry_safe(r#"{"op":"write","batch":[]}"#));
    }

    #[test]
    fn token_file_first_line() {
        let s = "c".repeat(64);
        let t = Client::read_token(&format!("# x\nnano:{s}\nother:{s}\n")).unwrap();
        assert_eq!(t.writer, "nano");
        assert!(Client::read_token("# nothing\n").is_err());
    }

    #[test]
    fn unreachable_daemon_is_a_refusal_and_a_never_sent_write_is_not_unknown() {
        let token = Token {
            writer: "w".into(),
            secret: "a".repeat(64),
        };
        let mut c = Client::new("127.0.0.1:1", token);
        let read: Value = rusty_serde::json::from_str(&c.request(r#"{"op":"describe"}"#)).unwrap();
        assert_eq!(read["error"]["code"].as_str(), Some("unreachable"));
        let write = c.request(r#"{"op":"write","batch":[]}"#);
        assert!(write.contains("unreachable") && !write.contains("outcome unknown"));
    }

    /// A daemon that completes the handshake and then never reads.
    fn mute_daemon() -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut out = stream;
            writeln!(out, r#"{{"hello":"attest","protocol":1,"nonce":"n"}}"#).unwrap();
            wire::read_line(&mut reader).unwrap();
            writeln!(out, r#"{{"ok":true}}"#).unwrap();
            std::thread::sleep(Duration::from_secs(30));
        });
        addr
    }

    #[test]
    fn a_blocked_request_write_times_out_instead_of_hanging() {
        let token = Token {
            writer: "w".into(),
            secret: "a".repeat(64),
        };
        let mut c = Client::new(mute_daemon(), token).with_timeout(Duration::from_millis(300));
        // Far more than any socket buffer holds, so the send itself blocks.
        let big = format!(r#"{{"op":"describe","pad":"{}"}}"#, "x".repeat(64 << 20));
        let r: Value = rusty_serde::json::from_str(&c.request(&big)).unwrap();
        assert_eq!(r["error"]["code"].as_str(), Some("timeout"), "{r:?}");
    }
}
