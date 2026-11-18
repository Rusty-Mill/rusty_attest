//! The daemon wire format shared by `attest-daemon` and `attest-client` (D79, D80).
//!
//! Newline-delimited JSON over a byte stream. Outside [`crate::domain`]
//! because it reads streams and the random source.

use std::io::{BufRead, Read};

use rusty_serde::Value;
use rusty_sha2::HmacSha256;

use crate::domain::json::{hex, to_json};
use crate::domain::refusal::Refusal;

/// Wire protocol version; both sides must be equal (D82).
pub const PROTOCOL: u64 = 1;
/// Longest line either side accepts, in bytes (D79).
pub const MAX_LINE: usize = 4 << 20;

/// Why a line could not be read.
#[derive(Debug)]
pub enum LineError {
    /// The line exceeded [`MAX_LINE`].
    TooLarge,
    /// Not UTF-8.
    Encoding,
    /// The stream failed or timed out.
    Io(std::io::Error),
}

/// Reads one line without its terminator; `None` at end of stream.
pub fn read_line<R: BufRead>(reader: &mut R) -> Result<Option<String>, LineError> {
    let mut buf = Vec::new();
    let n = reader
        .by_ref()
        .take(MAX_LINE as u64 + 1)
        .read_until(b'\n', &mut buf)
        .map_err(LineError::Io)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
        if buf.last() == Some(&b'\r') {
            buf.pop();
        }
    } else if buf.len() > MAX_LINE {
        return Err(LineError::TooLarge);
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|_| LineError::Encoding)
}

/// `HMAC-SHA256(secret, nonce)` as hex; the secret is its hex text as bytes (D80).
pub fn mac(secret: &str, nonce: &str) -> String {
    hex(HmacSha256::mac(secret.as_bytes(), nonce.as_bytes()).as_ref())
}

/// Equality that does not stop at the first difference.
pub fn ct_eq(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// A fresh random hex string of `n` bytes.
pub fn random_hex(n: usize) -> Result<String, String> {
    rusty_rand::bytes(n)
        .map(|b| hex(b.as_ref()))
        .map_err(|e| format!("random source: {e:?}"))
}

/// One credential: the writer it binds and its secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    /// Writer string every request on this credential carries (D19).
    pub writer: String,
    /// 64 hex characters.
    pub secret: String,
}

/// Parses `<writer>:<secret>` lines; blank lines and `#` comments are skipped.
pub fn parse_tokens(text: &str) -> Result<Vec<Token>, String> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let bad = || format!("token file line {}: expected `<writer>:<64 hex>`", i + 1);
        let (writer, secret) = line.split_once(':').ok_or_else(bad)?;
        let hex_ok = secret.len() == 64 && secret.bytes().all(|b| b.is_ascii_hexdigit());
        if writer.is_empty() || writer.contains(char::is_whitespace) || !hex_ok {
            return Err(bad());
        }
        out.push(Token {
            writer: writer.into(),
            secret: secret.to_ascii_lowercase(),
        });
    }
    Ok(out)
}

/// The credential whose secret equals `secret`. Compares against every
/// credential, so the time taken does not say which one matched (D87).
pub fn find_by_secret<'a>(tokens: &'a [Token], secret: &str) -> Option<&'a Token> {
    let mut found = None;
    for token in tokens {
        if ct_eq(&token.secret, secret) {
            found = Some(token);
        }
    }
    found
}

/// A transport refusal line in the kernel's refusal shape (D62, D82).
pub fn refusal_line(code: &'static str, message: &str) -> String {
    to_json(&refusal(code, message))
}

/// A transport refusal as a value.
pub fn refusal(code: &'static str, message: &str) -> Value {
    Value::Map(vec![
        ("ok".into(), false.into()),
        ("op".into(), Value::Null),
        ("error".into(), Refusal::new(code, "", message).to_value()),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn read(bytes: &[u8]) -> Result<Option<String>, LineError> {
        read_line(&mut Cursor::new(bytes.to_vec()))
    }

    #[test]
    fn reads_lines_and_end() {
        let mut c = Cursor::new(b"a\r\nb\n".to_vec());
        assert_eq!(read_line(&mut c).unwrap().as_deref(), Some("a"));
        assert_eq!(read_line(&mut c).unwrap().as_deref(), Some("b"));
        assert!(read_line(&mut c).unwrap().is_none());
    }

    #[test]
    fn last_line_without_newline_is_kept() {
        assert_eq!(read(b"x").unwrap().as_deref(), Some("x"));
    }

    #[test]
    fn oversize_and_bad_utf8_are_refused() {
        assert!(matches!(
            read(&vec![b'a'; MAX_LINE + 1]),
            Err(LineError::TooLarge)
        ));
        let mut ok = vec![b'a'; MAX_LINE];
        ok.push(b'\n');
        assert!(read(&ok).unwrap().is_some());
        assert!(matches!(read(&[0xff, b'\n']), Err(LineError::Encoding)));
    }

    #[test]
    fn mac_is_keyed_and_nonce_bound() {
        let (s1, s2) = ("a".repeat(64), "b".repeat(64));
        assert_eq!(mac(&s1, "n1"), mac(&s1, "n1"));
        assert_ne!(mac(&s1, "n1"), mac(&s1, "n2"));
        assert_ne!(mac(&s1, "n1"), mac(&s2, "n1"));
        assert_eq!(mac(&s1, "n1").len(), 64);
    }

    #[test]
    fn constant_time_eq_matches_eq() {
        assert!(ct_eq("abc", "abc"));
        assert!(!ct_eq("abc", "abd"));
        assert!(!ct_eq("abc", "ab"));
    }

    #[test]
    fn parses_token_files() {
        let s = "b".repeat(64);
        let t = parse_tokens(&format!("# c\n\nnano:{s}\ncloud:{}\n", s.to_uppercase())).unwrap();
        assert_eq!(t.len(), 2);
        assert_eq!(t[1].secret, s);
        for bad in ["nano", ":aa", &format!("a b:{s}"), "nano:short"] {
            assert!(parse_tokens(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn finds_a_credential_by_secret() {
        let (a, b) = ("a".repeat(64), "b".repeat(64));
        let tokens = parse_tokens(&format!("one:{a}\ntwo:{b}\n")).unwrap();
        assert_eq!(find_by_secret(&tokens, &b).unwrap().writer, "two");
        assert!(find_by_secret(&tokens, &"c".repeat(64)).is_none());
        assert!(find_by_secret(&tokens, "").is_none());
    }

    #[test]
    fn random_hex_has_length_and_varies() {
        let (a, b) = (random_hex(32).unwrap(), random_hex(32).unwrap());
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
    }

    #[test]
    fn refusal_has_the_kernel_shape() {
        let v: Value = rusty_serde::json::from_str(&refusal_line("busy", "full")).unwrap();
        assert_eq!(v["ok"].as_bool(), Some(false));
        assert_eq!(v["error"]["code"].as_str(), Some("busy"));
    }
}
