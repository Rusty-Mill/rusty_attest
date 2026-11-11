//! The seven acceptance tests of `docs/SPEC.md` § Done when, run against the
//! fixture corpus on the file store.

mod common;

use std::fs::{self, OpenOptions};
use std::io::Write;

use attest::domain::json::to_json;
use attest::store::{FileStore, StoreConfig};
use attest::{Kernel, LogError};
use common::*;
use rusty_serde::Value;

/// Provenance: an assertion read at a named snapshot names its evidence,
/// writer and lsn, and its Origin follows the capture method.
#[test]
fn provenance() {
    let dir = TempDir::new("provenance");
    let mut k = open(dir.path());
    load_corpus(&mut k);
    let receipt = ok(
        &mut k,
        "probe-7",
        r##"{"op":"write","idem_key":"p1","batch":[
        {"kind":"evidence","payload":"{\"bp\":99.9}","media_type":"application/json","capture":"tool_result","source":"tool://thermo/read"},
        {"kind":"assertion","subject":"water","predicate":"boiling_point","value":99.9,"qualifiers":{"pressure":"0.99atm"},"evidence":["#0"]}]}"##,
    );
    let named = snapshot(&receipt);
    let ids: Vec<&str> = receipt
        .get("ids")
        .and_then(Value::as_seq)
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let (ev, assertion) = (ids[0], ids[1]);
    ok(
        &mut k,
        "other",
        r#"{"op":"write","idem_key":"later","batch":[{"kind":"assertion","subject":"water","predicate":"color","value":"blue"}]}"#,
    );

    let got = ok(
        &mut k,
        "reader",
        &format!(r#"{{"op":"get","id":"{assertion}","snapshot":{named}}}"#),
    );
    assert_eq!(snapshot(&got), named);
    assert_eq!(str_at(&got, &["object", "writer"]), Some("probe-7"));
    assert_eq!(
        at_path(&got, &["object", "lsn"]).and_then(Value::as_u64),
        assertion[3..].parse().ok()
    );
    assert_eq!(str_at(&got, &["object", "evidence", "0"]), Some(ev));
    assert_eq!(str_at(&got, &["evidence", "0", "id"]), Some(ev));
    assert_eq!(
        str_at(&got, &["evidence", "0", "capture"]),
        Some("tool_result")
    );
    assert_eq!(
        str_at(&got, &["object", "epistemic", "origin"]),
        Some("observed")
    );
    assert!(str_at(&got, &["body", "mac"]).is_some_and(|m| m.len() == 64));

    // Origin from the other capture methods, using the corpus.
    let origin = |k: &mut Kernel<FileStore>, id: &str| {
        let got = ok(k, "reader", &format!(r#"{{"op":"get","id":"{id}"}}"#));
        str_at(&got, &["object", "epistemic", "origin"]).map(str::to_string)
    };
    assert_eq!(origin(&mut k, "as_21").as_deref(), Some("reported")); // document
    assert_eq!(origin(&mut k, "as_24").as_deref(), Some("inferred")); // no evidence
    let got = ok(&mut k, "reader", r#"{"op":"get","id":"as_24"}"#);
    assert_eq!(
        at_path(&got, &["object", "epistemic", "unknowns"]),
        Some(&parse(r#"["no_evidence"]"#))
    );
}

fn conflict_state(k: &mut Kernel<FileStore>, id: &str) -> (String, Value) {
    let got = ok(k, "reader", &format!(r#"{{"op":"get","id":"{id}"}}"#));
    let state = str_at(&got, &["object", "epistemic", "conflict", "state"])
        .unwrap()
        .to_string();
    let with = at_path(&got, &["object", "epistemic", "conflict", "disputed_with"])
        .cloned()
        .unwrap();
    (state, with)
}

/// Conflict: only the overlapping single-valued pair reads as disputed, and
/// nothing is removed.
#[test]
fn conflict() {
    let dir = TempDir::new("conflict");
    let mut k = open(dir.path());
    load_corpus(&mut k);
    // as_16: water boiling_point 100 at pressure 1atm, by `fixture`.
    let overlap = ok(
        &mut k,
        "rival",
        r#"{"op":"write","idem_key":"c1","batch":[
        {"kind":"assertion","subject":"water","predicate":"boiling_point","value":90,"qualifiers":{"pressure":"1atm"}}]}"#,
    );
    let overlap_id = str_at(&overlap, &["ids", "0"]).unwrap().to_string();
    assert_eq!(
        at_path(&overlap, &["conflicts", "0", "disputed_with"]),
        Some(&parse(r#"["as_16"]"#))
    );

    let other_scope = ok(
        &mut k,
        "rival",
        r#"{"op":"write","idem_key":"c2","batch":[
        {"kind":"assertion","subject":"water","predicate":"boiling_point","value":70,"qualifiers":{"pressure":"0.3atm"}}]}"#,
    );
    assert_eq!(other_scope.get("conflicts"), Some(&parse("[]")));
    let other_scope_id = str_at(&other_scope, &["ids", "0"]).unwrap().to_string();

    // Differing values whose validity does not overlap do not conflict.
    let other_time = ok(
        &mut k,
        "rival",
        r#"{"op":"write","idem_key":"c3","batch":[
        {"kind":"assertion","subject":"ethanol","predicate":"boiling_point","value":80,"qualifiers":{"pressure":"2atm"},
         "valid":{"to":"2000-01-01T00:00:00Z"}},
        {"kind":"assertion","subject":"ethanol","predicate":"boiling_point","value":81,"qualifiers":{"pressure":"2atm"},
         "valid":{"from":"2000-01-01T00:00:00Z"}}]}"#,
    );
    assert_eq!(other_time.get("conflicts"), Some(&parse("[]")));

    // Multi-valued: differing values never conflict (corpus as_22 says clear).
    let multi = ok(
        &mut k,
        "rival",
        r#"{"op":"write","idem_key":"c4","batch":[
        {"kind":"assertion","subject":"ethanol","predicate":"color","value":"blue"}]}"#,
    );
    assert_eq!(multi.get("conflicts"), Some(&parse("[]")));

    assert_eq!(
        conflict_state(&mut k, "as_16"),
        ("disputed".into(), parse(&format!(r#"["{overlap_id}"]"#)))
    );
    assert_eq!(
        conflict_state(&mut k, &overlap_id),
        ("disputed".into(), parse(r#"["as_16"]"#))
    );
    assert_eq!(conflict_state(&mut k, &other_scope_id).0, "none");
    assert_eq!(conflict_state(&mut k, "as_21").0, "none");
    assert_eq!(conflict_state(&mut k, "as_22").0, "none");

    // Neither side is removed.
    let read = ok(
        &mut k,
        "reader",
        r#"{"op":"read_exact","query":{"subject":"water","predicate":"boiling_point","qualifiers":{"pressure":"1atm"}}}"#,
    );
    assert_eq!(read.get("count").and_then(Value::as_u64), Some(2));

    // A writer that supersedes its own claim withdraws it from the dispute (D38).
    ok(
        &mut k,
        "rival",
        &format!(
            r#"{{"op":"write","idem_key":"c5","batch":[
        {{"kind":"assertion","subject":"water","predicate":"boiling_point","value":100,"qualifiers":{{"pressure":"1atm"}},"supersedes":"{overlap_id}"}}]}}"#
        ),
    );
    assert_eq!(conflict_state(&mut k, "as_16").0, "none");
    assert_eq!(conflict_state(&mut k, &overlap_id).0, "superseded");
}

const QUERY: &str = r#"{"op":"read_exact","query":{"subject":"water"},"snapshot":SNAP}"#;

/// Exact read: one query twice at one snapshot, then after reopening, is
/// identical in content, order and count.
#[test]
fn exact_read() {
    let dir = TempDir::new("exact");
    let mut k = open(dir.path());
    load_corpus(&mut k);
    let snap = k.snapshot();
    let query = QUERY.replace("SNAP", &snap.to_string());
    let first = to_json(&ok(&mut k, "reader", &query));
    let second = to_json(&ok(&mut k, "reader", &query));
    ok(
        &mut k,
        "late",
        r#"{"op":"write","idem_key":"x","batch":[{"kind":"assertion","subject":"water","predicate":"color","value":"grey"}]}"#,
    );
    drop(k);
    let mut k = open(dir.path());
    let third = to_json(&ok(&mut k, "reader", &query));
    assert_eq!(first, second);
    assert_eq!(first, third);
    assert!(first.contains(r#""count":4"#), "{first}");
}

/// Idempotency: the same key and request returns the original receipt and
/// appends nothing; the same key with a changed payload is refused.
#[test]
fn idempotency() {
    let dir = TempDir::new("idem");
    let mut k = open(dir.path());
    load_corpus(&mut k);
    let request = r##"{"op":"write","idem_key":"retry-me","batch":[
        {"kind":"evidence","payload":"a","media_type":"text/plain","capture":"agent_statement","source":"chat"},
        {"kind":"assertion","subject":"water","predicate":"boiling_point","value":101,"qualifiers":{"pressure":"1atm"},"evidence":["#0"]}]}"##;
    let original = to_json(&ok(&mut k, "agent", request));
    let records = |k: &mut Kernel<FileStore>| {
        ok(k, "r", r#"{"op":"verify"}"#)
            .get("records")
            .and_then(Value::as_u64)
    };
    let before = records(&mut k);
    assert_eq!(to_json(&ok(&mut k, "agent", request)), original);
    assert_eq!(records(&mut k), before);

    let changed = request.replace(r#""payload":"a""#, r#""payload":"b""#);
    refused(&mut k, "agent", &changed, "idem_mismatch");
    assert_eq!(records(&mut k), before);

    // The key is scoped to the writer, and survives a reopen.
    drop(k);
    let mut k = open(dir.path());
    assert_eq!(to_json(&ok(&mut k, "agent", request)), original);
    refused(&mut k, "agent", &changed, "idem_mismatch");
    let other = ok(&mut k, "other-agent", request);
    assert_ne!(to_json(&other), original);
}

fn log_file(dir: &std::path::Path) -> std::path::PathBuf {
    dir.join("log").join("000001.seg")
}

/// Recovery: a write killed at any byte is truncated with no committed data
/// lost; a flipped byte before the tail refuses to open and names the lsn.
#[test]
fn recovery() {
    let base = TempDir::new("recovery-base");
    let mut k = open(base.path());
    load_corpus(&mut k);
    let committed = k.snapshot();
    let read = QUERY.replace("SNAP", &committed.to_string());
    let expected = to_json(&ok(&mut k, "reader", &read));
    let before = fs::metadata(log_file(base.path())).unwrap().len();
    ok(
        &mut k,
        "w",
        r##"{"op":"write","idem_key":"torn","batch":[
        {"kind":"evidence","payload":"x","media_type":"text/plain","capture":"sensor","source":"s"},
        {"kind":"assertion","subject":"water","predicate":"color","value":"teal","evidence":["#0"]}]}"##,
    );
    drop(k);
    let full = fs::read(log_file(base.path())).unwrap();

    // Every crash point inside the last transaction, with and without garbage.
    for cut in before..full.len() as u64 {
        for garbage in [&b""[..], &[0xAB; 7][..]] {
            let dir = TempDir::new("recovery-cut");
            copy_store(base.path(), dir.path());
            let mut bytes = full[..cut as usize].to_vec();
            bytes.extend_from_slice(garbage);
            fs::write(log_file(dir.path()), &bytes).unwrap();
            let mut k = open(dir.path());
            assert_eq!(k.snapshot(), committed, "cut {cut}");
            assert_eq!(to_json(&ok(&mut k, "reader", &read)), expected, "cut {cut}");
            assert_eq!(
                ok(&mut k, "r", r#"{"op":"verify"}"#).get("verified"),
                Some(&Value::Bool(true))
            );
            // The store keeps working after recovery.
            ok(
                &mut k,
                "w",
                r#"{"op":"write","idem_key":"after","batch":[{"kind":"assertion","subject":"water","predicate":"color","value":"teal"}]}"#,
            );
            drop(k);
            assert!(open(dir.path()).snapshot() > committed);
        }
    }

    // A flipped byte anywhere in a transaction followed by later ones.
    let scan = attest::store::frame::Scan::new(std::slice::from_ref(&full));
    let frames = &scan.frames;
    let (start, end) = (frames[18].end as usize, frames[22].end as usize); // txn of corpus-2: lsn 20..=23
    for i in start..end {
        let dir = TempDir::new("recovery-flip");
        copy_store(base.path(), dir.path());
        let mut bytes = full.clone();
        bytes[i] ^= 0x10;
        fs::write(log_file(dir.path()), &bytes).unwrap();
        let lsn = frames
            .iter()
            .find(|f| f.end as usize > i)
            .map(|f| f.envelope.lsn)
            .unwrap();
        match FileStore::open(dir.path(), StoreConfig::default()) {
            Err(LogError::Corrupt { lsn: named, .. }) => assert_eq!(named, lsn, "byte {i}"),
            other => panic!("byte {i}: expected corrupt, got {:?}", other.map(|_| ())),
        }
    }

    // A flipped byte in a body is caught by its mac.
    let dir = TempDir::new("recovery-body");
    copy_store(base.path(), dir.path());
    let body_file = dir.path().join("bodies").join("000001.seg");
    let mut bodies = fs::read(&body_file).unwrap();
    let mid = bodies.len() / 2;
    bodies[mid] ^= 0x01;
    fs::write(&body_file, bodies).unwrap();
    assert!(matches!(
        FileStore::open(dir.path(), StoreConfig::default()),
        Err(LogError::Corrupt { .. })
    ));
}

/// Rebuild: results match across `rebuild_indexes()` and `verify()` passes.
#[test]
fn rebuild() {
    let dir = TempDir::new("rebuild");
    let mut k = open(dir.path());
    load_corpus(&mut k);
    let query = r#"{"op":"read_exact","query":{"include_intentions":true}}"#;
    let before = to_json(&ok(&mut k, "reader", query));
    let rebuilt = ok(&mut k, "reader", r#"{"op":"rebuild_indexes"}"#);
    assert_eq!(rebuilt.get("objects").and_then(Value::as_u64), Some(10));
    assert_eq!(to_json(&ok(&mut k, "reader", query)), before);
    let verified = ok(&mut k, "reader", r#"{"op":"verify"}"#);
    assert_eq!(verified.get("verified"), Some(&Value::Bool(true)));
    assert_eq!(
        verified.get("records").and_then(Value::as_u64),
        Some(k.snapshot())
    );
}

/// Cold start: a scripted client that knows only what `describe()` and
/// refusals return completes a declaration, a write and an exact read.
#[test]
fn cold_start() {
    let dir = TempDir::new("cold");
    let mut k = open(dir.path());
    let contract = ok(&mut k, "model", r#"{"op":"describe"}"#);
    assert!(
        contract.get("more").is_some_and(Value::is_null),
        "the default budget holds the whole contract"
    );
    let example = |op: &str| {
        let ops = contract.get("operations").and_then(Value::as_seq).unwrap();
        let found = ops
            .iter()
            .find(|o| o.get("op").and_then(Value::as_str) == Some(op))
            .unwrap();
        to_json(found.get("example").unwrap())
    };

    // The client tries the write first and repairs from each refusal.
    let request = example("write");
    let mut steps = 0;
    let receipt = loop {
        steps += 1;
        assert!(steps < 10, "the client did not converge");
        let response = call(&mut k, "model", &request);
        if response.get("ok") == Some(&Value::Bool(true)) {
            break response;
        }
        // Run the example the refusal offers (a declaration), then retry.
        let fix = to_json(at_path(&response, &["error", "example"]).unwrap());
        ok(&mut k, "model", &fix);
    };
    assert_eq!(steps, 3, "entity, then predicate, then the write");
    assert_eq!(
        receipt
            .get("ids")
            .and_then(Value::as_seq)
            .map(<[Value]>::len),
        Some(2)
    );

    let read = ok(&mut k, "model", &example("read_exact"));
    assert_eq!(read.get("count").and_then(Value::as_u64), Some(1));
    assert_eq!(
        str_at(&read, &["objects", "0", "epistemic", "origin"]),
        Some("reported")
    );
    let got = ok(&mut k, "model", &example("get"));
    assert_eq!(str_at(&got, &["object", "kind"]), Some("assertion"));
}

/// A second process cannot open a store that is open.
#[test]
fn single_writer_lock() {
    let dir = TempDir::new("lock");
    let _k = open(dir.path());
    assert!(matches!(
        FileStore::open(dir.path(), StoreConfig::default()),
        Err(LogError::Locked)
    ));
}

/// Segments roll over at transaction boundaries and the chain spans them.
#[test]
fn segments_roll_over() {
    let dir = TempDir::new("roll");
    let config = StoreConfig { segment_bytes: 512 };
    let mut k = Kernel::open(FileStore::open(dir.path(), config).unwrap()).unwrap();
    load_corpus(&mut k);
    let before = to_json(&ok(&mut k, "r", r#"{"op":"read_exact","query":{}}"#));
    drop(k);
    assert!(fs::read_dir(dir.path().join("log")).unwrap().count() > 3);
    let mut k = Kernel::open(FileStore::open(dir.path(), config).unwrap()).unwrap();
    assert_eq!(
        to_json(&ok(&mut k, "r", r#"{"op":"read_exact","query":{}}"#)),
        before
    );
    assert_eq!(
        ok(&mut k, "r", r#"{"op":"verify"}"#).get("verified"),
        Some(&Value::Bool(true))
    );

    // A flipped byte in an earlier segment is corruption, never a torn tail.
    drop(k);
    let first = dir.path().join("log").join("000001.seg");
    let mut bytes = fs::read(&first).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0x01;
    OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(&first)
        .unwrap()
        .write_all(&bytes)
        .unwrap();
    assert!(matches!(
        FileStore::open(dir.path(), config),
        Err(LogError::Corrupt { .. })
    ));
}
