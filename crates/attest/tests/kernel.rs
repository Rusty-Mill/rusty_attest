//! Kernel behaviour on the in-memory log: validation, refusals, reads.

mod common;

use attest::store::MemoryLog;
use attest::{Ctx, Kernel};
use common::*;
use rusty_serde::Value;

fn kernel() -> Kernel<MemoryLog> {
    let mut k = Kernel::open(MemoryLog::new()).unwrap();
    load_corpus(&mut k);
    k
}

fn write(batch: &str) -> String {
    format!(
        r#"{{"op":"write","idem_key":"{}","batch":{batch}}}"#,
        batch.len()
    )
}

#[test]
fn writes_need_a_valid_writer_and_key() {
    let mut k = kernel();
    let ctx = Ctx {
        writer: None,
        now: at(),
    };
    let r = parse(&k.handle_json(&write(r#"[{"kind":"intention","goal":"g"}]"#), &ctx));
    assert_eq!(str_at(&r, &["error", "code"]), Some("writer_missing"));
    assert_eq!(at_path(&r, &["error", "field"]), Some(&Value::Null));
    refused(
        &mut k,
        "bad\nwriter",
        &write(r#"[{"kind":"intention","goal":"g"}]"#),
        "bad_writer",
    );
    refused(
        &mut k,
        "w",
        r#"{"op":"write","batch":[{"kind":"intention","goal":"g"}]}"#,
        "idem_missing",
    );
    refused(
        &mut k,
        "w",
        r#"{"op":"write","idem_key":"k","batch":[]}"#,
        "bad_value",
    );
}

#[test]
fn refusals_name_the_field_and_carry_an_example() {
    let mut k = kernel();
    let e = refused(
        &mut k,
        "w",
        &write(r#"[{"kind":"intention","goal":"g","colour":1}]"#),
        "unknown_field",
    );
    assert_eq!(str_at(&e, &["field"]), Some("batch[0].colour"));
    assert_eq!(str_at(&e, &["example", "op"]), Some("write"));

    let e = refused(
        &mut k,
        "w",
        &write(r#"[{"kind":"assertion","subject":"watr","predicate":"color","value":"x"}]"#),
        "unknown_entity",
    );
    assert_eq!(at_path(&e, &["near_matches"]), Some(&parse(r#"["water"]"#)));
    assert_eq!(str_at(&e, &["example", "op"]), Some("declare_entity"));

    let e = refused(
        &mut k,
        "w",
        &write(
            r#"[{"kind":"assertion","subject":"water","predicate":"boiling_point","value":"hot","qualifiers":{"pressure":"1atm"}}]"#,
        ),
        "bad_type",
    );
    assert_eq!(str_at(&e, &["field"]), Some("batch[0].value"));
    refused(
        &mut k,
        "w",
        &write(
            r#"[{"kind":"assertion","subject":"water","predicate":"first_measured","value":"yesterday"}]"#,
        ),
        "bad_time",
    );
    refused(&mut k, "w", &write(r#"[{"kind":"rumour"}]"#), "bad_value");
    refused(
        &mut k,
        "w",
        &write(r#"[{"kind":"predicate","id":"p"}]"#),
        "bad_value",
    );
    refused(&mut k, "w", r#"{"op":"fly"}"#, "unknown_op");
    let r = parse(&k.handle_json(
        "{",
        &Ctx {
            writer: None,
            now: at(),
        },
    ));
    assert_eq!(str_at(&r, &["error", "code"]), Some("bad_json"));
}

#[test]
fn a_failed_batch_writes_nothing() {
    let mut k = kernel();
    let before = k.snapshot();
    refused(
        &mut k,
        "w",
        &write(
            r##"[{"kind":"evidence","payload":"p","media_type":"text/plain","capture":"sensor","source":"s"},
        {"kind":"assertion","subject":"water","predicate":"color","value":"x","evidence":["#1"]}]"##,
        ),
        "unknown_reference",
    );
    refused(
        &mut k,
        "w",
        &write(
            r#"[{"kind":"assertion","subject":"water","predicate":"color","value":"x","evidence":["as_16"]}]"#,
        ),
        "bad_reference",
    );
    assert_eq!(k.snapshot(), before);
}

#[test]
fn values_are_stored_canonically() {
    let k = &mut kernel();
    // Corpus: time given with +01:00, entity value given by alias, 100 given as integer.
    let got = ok(k, "r", r#"{"op":"get","id":"as_18"}"#);
    assert_eq!(
        str_at(&got, &["object", "value"]),
        Some("2026-01-05T09:00:00Z")
    );
    let got = ok(k, "r", r#"{"op":"get","id":"as_17"}"#);
    assert_eq!(str_at(&got, &["object", "value"]), Some("lab_1"));
    // 100.0 equals 100: no dispute with corpus as_16, and it corroborates it.
    let r = ok(
        k,
        "other",
        &write(
            r##"[{"kind":"evidence","payload":"p","media_type":"text/plain","capture":"document","source":"s"},
        {"kind":"assertion","subject":"H2O","predicate":"boiling_point","value":100.0,"qualifiers":{"pressure":"1atm"},"evidence":["#0"]}]"##,
        ),
    );
    assert_eq!(r.get("conflicts"), Some(&parse("[]")));
    let got = ok(k, "r", r#"{"op":"get","id":"as_16"}"#);
    let new_id = str_at(&r, &["ids", "1"]).unwrap();
    assert_eq!(
        at_path(&got, &["object", "epistemic", "support", "corroborated_by"]),
        Some(&parse(&format!(r#"["{new_id}"]"#)))
    );
}

#[test]
fn supersession_rules() {
    let k = &mut kernel();
    let a = r#"[{"kind":"assertion","subject":"water","predicate":"color","value":"blue","supersedes":"as_24"}]"#;
    refused(k, "someone-else", &write(a), "not_own");
    let r = ok(k, "fixture", &write(a));
    let new_id = str_at(&r, &["ids", "0"]).unwrap().to_string();
    refused(
        k,
        "fixture",
        &write(&a.replace("blue", "green")),
        "already_superseded",
    );
    refused(k, "fixture", &write(r#"[{"kind":"assertion","subject":"ethanol","predicate":"color","value":"x","supersedes":"as_22"}]"#.replace("as_22", &new_id).as_str()), "bad_reference");

    let got = ok(k, "r", r#"{"op":"get","id":"as_24"}"#);
    assert_eq!(
        at_path(&got, &["supersession", "superseded_by"]),
        Some(&parse(&format!(r#"["{new_id}"]"#)))
    );
    assert_eq!(
        str_at(&got, &["object", "epistemic", "conflict", "state"]),
        Some("superseded")
    );
    let got = ok(k, "r", &format!(r#"{{"op":"get","id":"{new_id}"}}"#));
    assert_eq!(
        at_path(&got, &["supersession", "supersedes"]),
        Some(&parse(r#"["as_24"]"#))
    );

    let count = |k: &mut Kernel<MemoryLog>, extra: &str| {
        let r = ok(
            k,
            "r",
            &format!(
                r#"{{"op":"read_exact","query":{{"subject":"water","predicate":"color"{extra}}}}}"#
            ),
        );
        r.get("count").and_then(Value::as_u64).unwrap()
    };
    assert_eq!(count(k, ""), 1);
    assert_eq!(count(k, r#","include_superseded":true"#), 2);
}

#[test]
fn catalog_rules() {
    let k = &mut kernel();
    let similar = r#"{"op":"declare_predicate","id":"BoilingPoint","definition":"d","value_type":"number","cardinality":"single"}"#;
    refused(k, "w", similar, "bad_id");
    let similar = similar.replace("BoilingPoint", "boiling_pont");
    let e = refused(k, "w", &similar, "near_match");
    assert_eq!(
        at_path(&e, &["near_matches"]),
        Some(&parse(r#"["boiling_point"]"#))
    );
    let r = ok(
        k,
        "w",
        &similar.replace(
            r#""cardinality":"single""#,
            r#""cardinality":"single","allow_similar":true"#,
        ),
    );
    assert_eq!(r.get("created"), Some(&Value::Bool(true)));

    let same = r#"{"op":"declare_entity","id":"water","aliases":["H2O","dihydrogen monoxide"]}"#;
    let before = k.snapshot();
    assert_eq!(ok(k, "w", same).get("created"), Some(&Value::Bool(false)));
    assert_eq!(k.snapshot(), before);
    refused(
        k,
        "w",
        r#"{"op":"declare_entity","id":"water","aliases":[]}"#,
        "exists",
    );
    refused(k, "w", r#"{"op":"declare_entity","id":"color"}"#, "exists");
    refused(
        k,
        "w",
        r#"{"op":"declare_entity","id":"steam","aliases":["H2O"]}"#,
        "alias_taken",
    );
    refused(k, "w", r#"{"op":"declare_entity","id":"as_3"}"#, "bad_id");
    refused(
        k,
        "w",
        r#"{"op":"declare_predicate","id":"label","definition":"d","value_type":"string","unit":"kg","cardinality":"multi"}"#,
        "bad_value",
    );
}

#[test]
fn snapshots_filters_and_cursors() {
    let k = &mut kernel();
    let e = refused(
        k,
        "r",
        r#"{"op":"read_exact","snapshot":15}"#,
        "bad_snapshot",
    );
    assert_eq!(
        at_path(&e, &["example", "snapshot"]).and_then(Value::as_u64),
        Some(k.snapshot())
    );
    refused(
        k,
        "r",
        r#"{"op":"read_exact","snapshot":9999}"#,
        "bad_snapshot",
    );
    refused(
        k,
        "r",
        r#"{"op":"read_exact","query":{"kind":"evidence","subject":"water"}}"#,
        "bad_filter",
    );
    refused(
        k,
        "r",
        r#"{"op":"read_exact","query":{"predicate":"boiling_pnt"}}"#,
        "unknown_predicate",
    );

    // At snapshot 19 only the first corpus write is visible.
    let r = ok(k, "r", r#"{"op":"read_exact","snapshot":19}"#);
    assert_eq!(r.get("count").and_then(Value::as_u64), Some(4));

    // Intentions only when asked.
    let all = |k: &mut Kernel<MemoryLog>, q: &str| {
        ok(k, "r", &format!(r#"{{"op":"read_exact","query":{q}}}"#))
    };
    assert_eq!(all(k, "{}").get("count").and_then(Value::as_u64), Some(9));
    assert_eq!(
        all(k, r#"{"include_intentions":true}"#)
            .get("count")
            .and_then(Value::as_u64),
        Some(10)
    );
    assert_eq!(
        all(k, r#"{"kind":"intention"}"#)
            .get("count")
            .and_then(Value::as_u64),
        Some(1)
    );
    assert_eq!(
        str_at(
            &all(k, r#"{"kind":"intention"}"#),
            &["objects", "0", "status"]
        ),
        Some("proposed")
    );

    // Paging: three pages of 4, 4 and 1, the same objects as one page.
    let whole = all(k, r#"{"limit":1000}"#);
    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let q = match &cursor {
            None => r#"{"limit":4}"#.to_string(),
            Some(c) => format!(r#"{{"limit":4,"cursor":"{c}"}}"#),
        };
        let page = all(k, &q);
        assert_eq!(page.get("count").and_then(Value::as_u64), Some(9));
        seen.extend(
            page.get("objects")
                .and_then(Value::as_seq)
                .unwrap()
                .iter()
                .cloned(),
        );
        match page.get("cursor").and_then(Value::as_str) {
            Some(c) => cursor = Some(c.to_string()),
            None => break,
        }
    }
    assert_eq!(
        Some(seen.as_slice()),
        whole.get("objects").and_then(Value::as_seq)
    );
    refused(
        k,
        "r",
        r#"{"op":"read_exact","query":{"cursor":"19:15"}}"#,
        "bad_cursor",
    );
    refused(
        k,
        "r",
        r#"{"op":"read_exact","query":{"cursor":"nonsense"}}"#,
        "bad_cursor",
    );
}

#[test]
fn valid_at_and_applicability() {
    let k = &mut kernel();
    ok(
        k,
        "w",
        &write(
            r#"[{"kind":"assertion","subject":"ethanol","predicate":"first_measured","value":"1990-01-01T00:00:00Z",
        "valid":{"from":"2000-01-01T00:00:00Z","to":"2010-01-01T00:00:00Z"}}]"#,
        ),
    );
    let read = |k: &mut Kernel<MemoryLog>, t: &str| {
        ok(
            k,
            "r",
            &format!(
                r#"{{"op":"read_exact","query":{{"subject":"ethanol","predicate":"first_measured","valid_at":"{t}"}}}}"#
            ),
        )
    };
    let inside = read(k, "2005-06-01T00:00:00Z");
    assert_eq!(inside.get("count").and_then(Value::as_u64), Some(1));
    assert_eq!(
        str_at(
            &inside,
            &["objects", "0", "epistemic", "applicability", "at"]
        ),
        Some("applies")
    );
    assert_eq!(
        read(k, "2010-01-01T00:00:00Z")
            .get("count")
            .and_then(Value::as_u64),
        Some(0)
    );
    refused(
        k,
        "w",
        &write(
            r#"[{"kind":"assertion","subject":"ethanol","predicate":"color","value":"x",
        "valid":{"from":"2010-01-01T00:00:00Z","to":"2000-01-01T00:00:00Z"}}]"#,
        ),
        "bad_interval",
    );
}

#[test]
fn describe_lists_predicates_and_pages() {
    let k = &mut kernel();
    let full = ok(k, "r", r#"{"op":"describe","budget_bytes":1000000}"#);
    assert_eq!(
        full.get("predicates")
            .and_then(Value::as_seq)
            .map(<[Value]>::len),
        Some(4)
    );
    let mut handle = None::<String>;
    let mut predicates = 0;
    for _ in 0..100 {
        let req = match &handle {
            None => r#"{"op":"describe","budget_bytes":2000}"#.to_string(),
            Some(h) => format!(r#"{{"op":"describe","budget_bytes":2000,"handle":"{h}"}}"#),
        };
        let part = ok(k, "r", &req);
        assert!(attest::domain::json::to_json(&part).len() <= 2000);
        predicates += part
            .get("predicates")
            .and_then(Value::as_seq)
            .map_or(0, <[Value]>::len);
        match part.get("more").and_then(Value::as_str) {
            Some(h) => handle = Some(h.to_string()),
            None => break,
        }
    }
    assert_eq!(predicates, 4);
    refused(k, "r", r#"{"op":"describe","handle":"bogus"}"#, "bad_value");
}
