//! Log and body framing, the hash chain, and the torn-versus-corrupt rule
//! (D30, D31, D32). Pure functions over bytes; no file I/O.

use rusty_serde::Value;
use rusty_sha2::{Hash, HmacSha256, Sha256};

use crate::domain::json::{canonical, hex, obj, to_json};
use crate::domain::log::{Envelope, COMMIT};

/// Largest envelope JSON a log frame may hold.
pub const MAX_RECORD: usize = 1 << 20;
/// Bytes of the length prefix.
const LEN: usize = 4;
/// Bytes of a SHA-256 hash.
pub const HASH: usize = 32;

/// The chain hash before the first record.
pub const GENESIS: [u8; HASH] = [0; HASH];

/// Encodes one log frame and returns it with its chain hash.
pub fn encode_log(envelope: &Envelope, prev: &[u8; HASH]) -> Result<(Vec<u8>, [u8; HASH]), String> {
    let json = rusty_serde::json::to_string(envelope).map_err(|e| e.to_string())?;
    if json.len() > MAX_RECORD {
        return Err(format!(
            "envelope of {} bytes is over the {MAX_RECORD}-byte cap",
            json.len()
        ));
    }
    let len = (json.len() as u32).to_le_bytes();
    let hash = chain(prev, &len, json.as_bytes());
    let mut frame = Vec::with_capacity(LEN + json.len() + HASH);
    frame.extend_from_slice(&len);
    frame.extend_from_slice(json.as_bytes());
    frame.extend_from_slice(&hash);
    Ok((frame, hash))
}

fn chain(prev: &[u8; HASH], len: &[u8], json: &[u8]) -> [u8; HASH] {
    let mut h = Sha256::new();
    h.update(prev);
    h.update(len);
    h.update(json);
    let mut out = [0; HASH];
    out.copy_from_slice(h.finalize().as_ref());
    out
}

/// One decoded log frame.
#[derive(Debug, Clone)]
pub struct Frame {
    /// The envelope.
    pub envelope: Envelope,
    /// Index of its segment in the segment list.
    pub segment: usize,
    /// Byte offset just past the frame.
    pub end: u64,
    /// Its chain hash.
    pub hash: [u8; HASH],
}

/// Decodes the frame at `off`, checking its hash against `prev`.
fn decode_at(
    bytes: &[u8],
    off: usize,
    prev: &[u8; HASH],
) -> Result<(Envelope, usize, [u8; HASH]), String> {
    let header = bytes.get(off..off + LEN).ok_or("incomplete length")?;
    let len = u32::from_le_bytes([header[0], header[1], header[2], header[3]]) as usize;
    if len > MAX_RECORD {
        return Err(format!("length {len} is over the cap"));
    }
    let json = bytes
        .get(off + LEN..off + LEN + len)
        .ok_or("incomplete record")?;
    let stored = bytes
        .get(off + LEN + len..off + LEN + len + HASH)
        .ok_or("incomplete hash")?;
    if chain(prev, header, json) != stored {
        return Err("hash mismatch".to_string());
    }
    let text = std::str::from_utf8(json).map_err(|_| "record is not UTF-8")?;
    let envelope: Envelope =
        rusty_serde::json::from_str(text).map_err(|e| format!("bad envelope: {e}"))?;
    let mut hash = [0; HASH];
    hash.copy_from_slice(stored);
    Ok((envelope, off + LEN + len + HASH, hash))
}

/// Where the scan stopped, if it did not reach the end.
#[derive(Debug, Clone, PartialEq)]
pub struct Bad {
    /// Segment index.
    pub segment: usize,
    /// Offset of the bad frame.
    pub offset: usize,
    /// What failed.
    pub reason: String,
}

/// Every good frame up to the first bad one.
#[derive(Debug, Clone)]
pub struct Scan {
    /// Good frames, in order.
    pub frames: Vec<Frame>,
    /// The first bad frame, if any.
    pub bad: Option<Bad>,
}

impl Scan {
    /// Reads segments in order, continuing the chain across them.
    pub fn new(segments: &[Vec<u8>]) -> Scan {
        let mut frames: Vec<Frame> = Vec::new();
        let mut prev = GENESIS;
        for (segment, bytes) in segments.iter().enumerate() {
            let mut off = 0;
            while off < bytes.len() {
                let expected = frames.last().map_or(1, |f| f.envelope.lsn + 1);
                let result = decode_at(bytes, off, &prev).and_then(|(env, end, hash)| {
                    match env.lsn == expected {
                        true => Ok((env, end, hash)),
                        false => Err(format!("lsn {} where {expected} was expected", env.lsn)),
                    }
                });
                match result {
                    Ok((envelope, end, hash)) => {
                        frames.push(Frame {
                            envelope,
                            segment,
                            end: end as u64,
                            hash,
                        });
                        prev = hash;
                        off = end;
                    }
                    Err(reason) => {
                        return Scan {
                            frames,
                            bad: Some(Bad {
                                segment,
                                offset: off,
                                reason,
                            }),
                        }
                    }
                }
            }
        }
        Scan { frames, bad: None }
    }

    /// The last good lsn, 0 if none.
    pub fn last_lsn(&self) -> u64 {
        self.frames.last().map_or(0, |f| f.envelope.lsn)
    }

    /// Index of the last commit frame.
    pub fn last_commit(&self) -> Option<usize> {
        self.frames.iter().rposition(|f| f.envelope.kind == COMMIT)
    }

    /// D31: whether the bad frame is a torn tail rather than corruption.
    /// Torn only if it is in the last segment and no later offset there
    /// starts a frame that verifies against the bytes before it and belongs
    /// to a transaction after the one that could have been torn.
    pub fn is_torn(&self, segments: &[Vec<u8>]) -> bool {
        let Some(bad) = &self.bad else {
            return true;
        };
        if bad.segment + 1 != segments.len() {
            return false;
        }
        let torn_txn = match self.frames.last() {
            None => 1,
            Some(f) if f.envelope.kind == COMMIT => f.envelope.txn + 1,
            Some(f) => f.envelope.txn,
        };
        let bytes = &segments[bad.segment];
        let later = (bad.offset + 1).max(HASH)..bytes.len();
        !later.into_iter().any(|p| {
            let mut prev = [0; HASH];
            prev.copy_from_slice(&bytes[p - HASH..p]);
            matches!(decode_at(bytes, p, &prev), Ok((env, _, _)) if env.txn > torn_txn)
        })
    }
}

/// Encodes a body frame: length, then `{"key": hex, "content": ...}`.
/// Returns the frame, the content length and the mac.
pub fn encode_body(key: &[u8], content: &Value) -> (Vec<u8>, u32, String) {
    let json = to_json(&obj([
        ("key", hex(key).into()),
        ("content", content.clone()),
    ]));
    let mut frame = Vec::with_capacity(LEN + json.len());
    frame.extend_from_slice(&(json.len() as u32).to_le_bytes());
    frame.extend_from_slice(json.as_bytes());
    (frame, json.len() as u32, mac(key, content))
}

/// HMAC-SHA256 of the canonical content JSON, as hex.
pub fn mac(key: &[u8], content: &Value) -> String {
    hex(HmacSha256::mac(key, to_json(&canonical(content)).as_bytes()).as_ref())
}

/// Decodes the body frame at `off` with JSON length `len`, checking `expected` mac.
pub fn decode_body(bytes: &[u8], off: usize, len: usize, expected: &str) -> Result<Value, String> {
    let header = bytes.get(off..off + LEN).ok_or("body out of range")?;
    if u32::from_le_bytes([header[0], header[1], header[2], header[3]]) as usize != len {
        return Err("body length does not match its envelope".into());
    }
    let json = bytes
        .get(off + LEN..off + LEN + len)
        .ok_or("body out of range")?;
    let text = std::str::from_utf8(json).map_err(|_| "body is not UTF-8")?;
    let body: Value = rusty_serde::json::from_str(text).map_err(|e| format!("bad body: {e}"))?;
    let key = body
        .get("key")
        .and_then(Value::as_str)
        .and_then(unhex)
        .ok_or("bad body key")?;
    let content = body.get("content").cloned().ok_or("body has no content")?;
    if mac(&key, &content) != expected {
        return Err("body mac mismatch".into());
    }
    Ok(content)
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Body frame size for a JSON length.
pub fn body_frame_len(len: u32) -> u64 {
    LEN as u64 + u64::from(len)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(lsn: u64, txn: u64, kind: &str) -> Envelope {
        Envelope {
            lsn,
            txn,
            kind: kind.into(),
            id: format!("x_{lsn}"),
            body: None,
            writer: "w".into(),
            at: "2026-11-11T00:00:00Z".into(),
            idem: None,
            req: None,
        }
    }

    /// Two transactions of two records each, in one segment.
    fn log() -> Vec<u8> {
        let mut prev = GENESIS;
        let mut out = Vec::new();
        for e in [
            env(1, 1, "evidence"),
            env(2, 1, COMMIT),
            env(3, 2, "evidence"),
            env(4, 2, COMMIT),
        ] {
            let (frame, hash) = encode_log(&e, &prev).unwrap();
            out.extend(frame);
            prev = hash;
        }
        out
    }

    #[test]
    fn scans_a_clean_log() {
        let scan = Scan::new(&[log()]);
        assert_eq!(scan.last_lsn(), 4);
        assert!(scan.bad.is_none());
    }

    #[test]
    fn chain_spans_segments() {
        let bytes = log();
        let cut = Scan::new(std::slice::from_ref(&bytes)).frames[1].end as usize;
        let scan = Scan::new(&[bytes[..cut].to_vec(), bytes[cut..].to_vec()]);
        assert_eq!((scan.last_lsn(), scan.bad), (4, None));
    }

    #[test]
    fn truncated_tail_is_torn() {
        let bytes = log();
        let second = Scan::new(std::slice::from_ref(&bytes)).frames[1].end as usize;
        for cut in second + 1..bytes.len() {
            let segs = [bytes[..cut].to_vec()];
            let scan = Scan::new(&segs);
            assert!(scan.is_torn(&segs), "cut at {cut}");
            assert_eq!(scan.frames[scan.last_commit().unwrap()].envelope.lsn, 2);
        }
    }

    #[test]
    fn flipped_byte_before_a_later_txn_is_corrupt() {
        let bytes = log();
        let first_txn_end = Scan::new(std::slice::from_ref(&bytes)).frames[1].end as usize;
        for i in 0..first_txn_end {
            let mut b = bytes.clone();
            b[i] ^= 0x01;
            let segs = [b];
            let scan = Scan::new(&segs);
            assert!(scan.bad.is_some(), "byte {i}");
            assert!(!scan.is_torn(&segs), "byte {i}");
        }
    }

    #[test]
    fn body_round_trips_and_detects_tamper() {
        let content: Value = rusty_serde::json::from_str(r#"{"b":1.5,"a":"x"}"#).unwrap();
        let (frame, len, mac) = encode_body(&[7; 32], &content);
        assert_eq!(decode_body(&frame, 0, len as usize, &mac).unwrap(), content);
        let mut bad = frame.clone();
        let at = bad.len() - 3;
        bad[at] = b'y';
        assert!(decode_body(&bad, 0, len as usize, &mac).is_err());
    }
}
