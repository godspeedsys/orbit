//! The canonical encoding, the state hash, the state digest and the log hash (10.2), and the decoders. The byte strings
//! are also conformance vectors in `tests/vectors/encoding.json`.

mod doc_support;

use std::collections::BTreeMap;

use doc_support::*;
use orbit_core::doc::encode::*;
use orbit_core::doc::*;
use orbit_core::expr::KindRef;
use orbit_core::ids::*;
use orbit_core::sync::Notice;
use serde_json::json;

const I1: &str = "00000000000000000000000000000001";
const I2: &str = "00000000000000000000000000000002";
const I3: &str = "00000000000000000000000000000003";
const NIL: &str = "00000000000000000000000000000000";

/// Every op, and its bytes.
fn ops() -> Vec<(Op, String)> {
    let id = |n| ChangeId(n);
    vec![
        (
            Op::Insert {
                id: r(1),
                parent: Some(r(2)),
                after: Some(r(3)),
                kind: wall(),
                name: Some("a".into()),
                fields: BTreeMap::from([("w".into(), src("12'-6 1/2\"")), ("h".into(), src("@00000000000000000000000002.top"))]),
                note: Some("n".into()),
            },
            format!(r#"{{"Insert":{{"after":"{I3}","fields":{{"h":"@00000000000000000000000002.top","w":"12'-6 1/2\""}},"id":"{I1}","kind":"block:wall","name":"a","note":"n","parent":"{I2}"}}}}"#),
        ),
        (
            insert_kind(1, None, None, RecordKind::Defaults(KindRef::Defined(r(2))), ""),
            format!(r#"{{"Insert":{{"after":null,"fields":{{}},"id":"{I1}","kind":"defaults:@00000000000000000000000002","name":null,"note":null,"parent":null}}}}"#),
        ),
        (set(1, "w", "1m"), format!(r#"{{"SetField":{{"field":"w","id":"{I1}","value":"1m"}}}}"#)),
        (reset(1, "w"), format!(r#"{{"SetField":{{"field":"w","id":"{I1}","value":null}}}}"#)),
        (name(1, "a"), format!(r#"{{"SetName":{{"id":"{I1}","name":"a"}}}}"#)),
        (note(1, "n"), format!(r#"{{"SetNote":{{"id":"{I1}","note":"n"}}}}"#)),
        (mv(1, Some(2), None), format!(r#"{{"Move":{{"after":null,"id":"{I1}","parent":"{I2}"}}}}"#)),
        (del(1), format!(r#"{{"Delete":{{"id":"{I1}"}}}}"#)),
        (restore(1), format!(r#"{{"Restore":{{"id":"{I1}"}}}}"#)),
        (
            guard(id(2), del(1), ChangeId::NIL),
            format!(r#"{{"Guarded":{{"expect":"{I2}","op":{{"Delete":{{"id":"{I1}"}}}},"stamp":"{NIL}"}}}}"#),
        ),
    ]
}

/// Every adjustment, and its bytes.
fn adjustments() -> Vec<(Adjustment, String)> {
    use Adjustment::*;
    vec![
        (NoSuchRecord, r#""NoSuchRecord""#.into()),
        (Exists, r#""Exists""#.into()),
        (BadParent, r#""BadParent""#.into()),
        (BadName, r#""BadName""#.into()),
        (Cycle, r#""Cycle""#.into()),
        (AnchorMissing, r#""AnchorMissing""#.into()),
        (Renamed(r(1), "a_2".into()), format!(r#"{{"Renamed":["{I1}","a_2"]}}"#)),
        (OnTombstone, r#""OnTombstone""#.into()),
        (UnderDeleted, r#""UnderDeleted""#.into()),
        (GuardFailed, r#""GuardFailed""#.into()),
        (Undecodable, r#""Undecodable""#.into()),
        (Replaced(ChangeId(1)), format!(r#"{{"Replaced":"{I1}"}}"#)),
        (BaseMismatch, r#""BaseMismatch""#.into()),
    ]
}

fn change(ops: Vec<Op>) -> Change {
    Change {
        id: ChangeId(1),
        replica: ReplicaId(2),
        prev: ChangeId(3),
        base_seq: u64::MAX,
        base_hash: [0xab; 32],
        format: 1,
        apply_rev: 7,
        label: "set \u{e9}".into(),
        ops,
    }
}

fn change_text(ops: &str) -> String {
    let hash = "ab".repeat(32);
    format!(
        r#"{{"apply_rev":7,"base_hash":"{hash}","base_seq":18446744073709551615,"format":1,"id":"{I1}","label":"set é","ops":{ops},"prev":"{I3}","replica":"{I2}"}}"#
    )
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap()
}

#[test]
fn each_op_has_its_bytes() {
    for (op, expected) in ops() {
        let bytes = encode_ops(std::slice::from_ref(&op));
        assert_eq!(text(bytes.clone()), format!("[{expected}]"));
        assert_eq!(decode_ops(1, &bytes), Ok(vec![op]));
    }
    let (list, texts): (Vec<Op>, Vec<String>) = ops().into_iter().unzip();
    assert_eq!(text(encode_ops(&list)), format!("[{}]", texts.join(",")));
    assert_eq!(text(encode_ops(&[])), "[]");
}

#[test]
fn each_adjustment_has_its_bytes() {
    for (how, expected) in adjustments() {
        assert_eq!(text(encode_adjusted(&[(3, how)])), format!("[[3,{expected}]]"));
    }
    assert_eq!(text(encode_adjusted(&[])), "[]");
}

#[test]
fn a_change_has_its_bytes() {
    let change = change(vec![del(1)]);
    let bytes = encode_change(&change);
    assert_eq!(text(bytes.clone()), change_text(&format!(r#"[{{"Delete":{{"id":"{I1}"}}}}]"#)));
    assert_eq!(decode_change(&bytes), Ok(change));
}

#[test]
fn each_notice_round_trips() {
    let (mine, other) = (ChangeId(1), ChangeId(2));
    let at = Loc { record: r(3), field: Some("w".into()), tokens: Some((0, 4)) };
    let mut notices = vec![
        Notice::Overwrote { change: mine, op: 2, theirs: other },
        Notice::Overwritten { mine, by: other, at: at.clone() },
        Notice::DeletedUnseen { delete: mine, edit: other, at },
        Notice::Refused { change: mine, reason: "too \"large\"".into() },
        Notice::ReadOnly { why: "why".into() },
        Notice::Diverged { seq: 9, author: ReplicaId(4), their_rev: 1 },
    ];
    notices.extend(adjustments().into_iter().map(|(how, _)| Notice::Adjusted { change: mine, op: 0, how }));
    for notice in notices {
        assert_eq!(decode_notice(&encode_notice(&notice)), Ok(notice));
    }
    let bytes = encode_notice(&Notice::Overwrote { change: mine, op: 2, theirs: other });
    assert_eq!(text(bytes), format!(r#"{{"Overwrote":{{"change":"{I1}","op":2,"theirs":"{I2}"}}}}"#));
    assert!(decode_notice(b"{}").is_err());
}

#[test]
fn strings_escape_what_json_requires_and_nothing_else() {
    let note = "\" \\ / \u{8}\t\n\u{b}\u{c}\r\u{1}\u{1f}\u{7f} \u{e9} \u{2028} \u{1f3e0}";
    let bytes = encode_ops(&[Op::SetNote { id: r(1), note: Some(note.into()) }]);
    let expected = "\\\" \\\\ / \\b\\t\\n\\u000b\\f\\r\\u0001\\u001f\u{7f} \u{e9} \u{2028} \u{1f3e0}";
    assert_eq!(text(bytes.clone()), format!(r#"[{{"SetNote":{{"id":"{I1}","note":"{expected}"}}}}]"#));
    assert_eq!(decode_ops(1, &bytes), Ok(vec![Op::SetNote { id: r(1), note: Some(note.into()) }]));
}

/// By bytes, so upper case before lower and `_` between them, and a surrogate pair after everything in the basic plane.
#[test]
fn keys_are_sorted_by_their_bytes() {
    let op = with_fields(insert(1, None, None, ""), &[("\u{1f3e0}", "5"), ("b", "3"), ("\u{fffd}", "4"), ("_", "2"), ("B", "1")]);
    let bytes = text(encode_ops(&[op]));
    assert!(bytes.contains("{\"B\":\"1\",\"_\":\"2\",\"b\":\"3\",\"\u{fffd}\":\"4\",\"\u{1f3e0}\":\"5\"}"), "{bytes}");
}

/// Ops of a change that are no ops of format 1, each with the reason: the change is a no-op, and its bytes are kept.
fn bad_ops() -> Vec<(&'static str, String)> {
    let delete = format!(r#"{{"Delete":{{"id":"{I1}"}}}}"#);
    vec![
        ("an unknown op", r#"[{"Explode":{}}]"#.into()),
        ("not a list", r#"{"Delete":null}"#.into()),
        ("a number with a fraction", "[1.5]".into()),
        ("a missing member", format!(r#"[{{"SetField":{{"field":"w","id":"{I1}"}}}}]"#)),
        ("an unknown member", format!(r#"[{{"Delete":{{"id":"{I1}","why":"x"}}}}]"#)),
        ("an id in capitals", r#"[{"Delete":{"id":"0000000000000000000000000000000A"}}]"#.into()),
        ("a short id", r#"[{"Delete":{"id":"1"}}]"#.into()),
        ("a malformed kind", format!(r#"[{{"Insert":{{"after":null,"fields":{{}},"id":"{I1}","kind":"block:","name":null,"note":null,"parent":null}}}}]"#)),
        ("a guard over an insert", format!(r#"[{{"Guarded":{{"expect":"{I1}","op":{{"Insert":{{"after":null,"fields":{{}},"id":"{I1}","kind":"let","name":null,"note":null,"parent":null}}}},"stamp":"{I1}"}}}}]"#)),
        ("a guard over a guard", format!(r#"[{{"Guarded":{{"expect":"{I1}","op":{{"Guarded":{{"expect":"{I1}","op":{delete},"stamp":"{I1}"}}}},"stamp":"{I1}"}}}}]"#)),
        ("the mark of ops that did not decode", r#"[{"Undecodable":"x"}]"#.into()),
    ]
}

#[test]
fn ops_that_do_not_decode_are_kept_as_their_text() {
    for (why, ops) in bad_ops() {
        assert!(matches!(decode_ops(1, ops.as_bytes()), Err(DecodeError::Undecodable(_))), "{why}");
        let kept = vec![Op::Undecodable(ops.clone())];
        assert_eq!(decode_log_ops(1, ops.as_bytes()), Ok(kept.clone()), "{why}");
        assert_eq!(text(encode_ops(&kept)), ops, "{why}");

        assert!(decode_ops(1, &encode_ops(&kept)).is_err(), "{why}");

        let read = decode_change(change_text(&ops).as_bytes()).unwrap();
        assert_eq!(read, change(kept), "{why}");
        let written = encode_change(&read);
        assert_eq!(text(written.clone()), change_text(&serde_json::to_string(&ops).unwrap()), "{why}");
        assert_eq!(decode_change(&written), Ok(read), "{why}");
    }
    // Text that is not JSON at all, or that is but not in the canonical encoding.
    for ops in ["", "garbage", "[ ]", "[1e3]", "{\"b\":1,\"a\":2}"] {
        assert_eq!(decode_log_ops(1, ops.as_bytes()), Ok(vec![Op::Undecodable(ops.into())]));
    }
    assert!(decode_log_ops(1, &[0xff]).is_err());
}

/// A change made in memory with ops the format cannot state has the bytes, and so the log hash, of the one read back.
#[test]
fn ops_made_here_that_the_format_cannot_state_hash_as_they_are_read() {
    let mut deep = del(1);
    // Deeper than the 128 levels that serde_json reads.
    for _ in 0..200 {
        deep = guard(c(1), deep, c(1));
    }
    let kind = |kind| insert_kind(1, None, None, kind, "");
    for bad in [
        deep,
        guard(c(1), insert(1, None, None, ""), c(1)),
        kind(RecordKind::Section("".into())),
        kind(RecordKind::Block(KindRef::Builtin("@00000000000000000000000001".into()))),
    ] {
        let made = change(vec![del(2), bad]);
        assert!(!are_in_format(&made.ops));
        let read = decode_change(&encode_change(&made)).unwrap();
        assert!(matches!(&read.ops[..], [Op::Undecodable(_)]));
        assert_eq!(encode_change(&read), encode_change(&made));
        assert_eq!(encode_ops(&read.ops), encode_ops(&made.ops));
        assert_eq!(decode_log_ops(1, &encode_ops(&made.ops)), Ok(read.ops.clone()), "nor does the store read anything else");
        assert_eq!(Document::new(DOC).apply(&read), Document::new(DOC).apply(&made));
    }
}

/// Bytes that are no change at all.
fn no_changes() -> Vec<(&'static str, String)> {
    let good = change_text("[]");
    vec![
        ("nothing", String::new()),
        ("not JSON", "change".into()),
        ("not an object", "[]".into()),
        ("whitespace", good.replace(",\"id\"", ", \"id\"")),
        ("a final newline", good.clone() + "\n"),
        ("keys out of order", good.replace("\"apply_rev\":7,", "").replace("\"prev\"", "\"apply_rev\":7,\"prev\"")),
        ("a key twice", good.replace("{\"apply_rev\":7,", "{\"apply_rev\":7,\"apply_rev\":7,")),
        ("a needless escape", good.replace("set é", "set \\u00e9")),
        ("a number with a fraction", good.replace("\"apply_rev\":7", "\"apply_rev\":7.0")),
        ("a number out of range", good.replace("\"apply_rev\":7", "\"apply_rev\":65536")),
        ("a missing member", good.replace("\"apply_rev\":7,", "")),
        ("an unknown member", good.replace("\"format\":1,", "\"format\":1,\"from\":2,")),
        ("a short hash", good.replace("abab\"", "ab\"")),
        ("a hash in capitals", good.replace("abab\"", "abAB\"")),
        ("no format", good.replace("\"format\":1,", "")),
        ("no ops", good.replace("\"ops\":[],", "")),
        // A string is for ops that do not decode. These would be read from the log as the ops they are.
        ("no ops, as a string", change_text(r#""[]""#)),
        ("ops as a string", change_text(&serde_json::to_string(&format!(r#"[{{"Delete":{{"id":"{I1}"}}}}]"#)).unwrap())),
    ]
}

#[test]
fn bytes_that_are_no_change_are_refused() {
    assert!(decode_change(change_text("[]").as_bytes()).is_ok());
    for (why, bytes) in no_changes() {
        assert_ne!(bytes, change_text("[]"), "{why}");
        assert!(matches!(decode_change(bytes.as_bytes()), Err(DecodeError::Undecodable(_))), "{why}");
    }
}

/// A later format may be anything inside, so it is recognised before anything else is read.
#[test]
fn a_newer_format_is_told_from_a_malformed_change() {
    let newer = r#"{"format":2,"ops":{"packed":"zz"}}"#;
    assert_eq!(decode_change(newer.as_bytes()), Err(DecodeError::NewerFormat(2)));
    for decode in [decode_ops, decode_log_ops] {
        assert_eq!(decode(2, b"zz"), Err(DecodeError::NewerFormat(2)));
    }
    assert!(matches!(decode_ops(0, b"[]"), Err(DecodeError::Undecodable(_))));
}

#[test]
fn a_document_has_its_bytes() {
    let mut log = Log::of(vec![vec![group(1, None, None, "g"), with_fields(insert(2, Some(1), None, ""), &[("w", "1m")])]]);
    log.commit(vec![guard(c(1), reset(2, "w"), ChangeId(3)), del(2)]);
    let one = c(1).0;
    let two = c(2).0;
    let slot = |by: u128, touched: u128| format!(r#"{{"by":"{by:032x}","touched":"{touched:032x}"}}"#);
    let first = slot(one, one);
    let g = format!(r#"{{"after":null,"by":{{"live":{first},"name":{first},"note":{first},"place":{first}}},"deleted":false,"fields":{{}},"id":"{I1}","kind":"group","name":"g","note":null,"parent":null}}"#);
    let w = format!(r#"{{"slot":{},"value":null}}"#, slot(3, two));
    let b = format!(r#"{{"after":null,"by":{{"live":{},"name":{first},"note":{first},"place":{first}}},"deleted":true,"fields":{{"w":{w}}},"id":"{I2}","kind":"block:wall","name":null,"note":null,"parent":"{I1}"}}"#, slot(two, two));
    assert_eq!(text(encode_document(&log.doc)), format!(r#"{{"id":"00000000000000000000000000000d0c","records":[{g},{b}],"seq":2}}"#));
    assert_eq!(text(encode_record(&log.doc.records[&r(2)], None)), b);
}

/// Against values computed with another program (Python's `hashlib`) from the definitions of 10.2.
#[test]
fn hashes_agree_with_another_program() {
    assert_eq!(hex(&log_hash_start(DocId(1))), "e0cca2965509df678c8064f5e0b9076016fa752f88a6c749768db83479450cc5");
    assert_eq!(hex(&state_hash(&Document::new(DocId(1)))), "8ef091bf03abbd394ba2897144c7678a16c3f829f20f876c5b1be20c6eee9ac3");
    assert_eq!(state_digest(&Document::new(DocId(1))), [0; 32]);
    let change = Change { base_seq: 0, base_hash: [0; 32], ..change(vec![]) };
    assert_eq!(hex(&log_hash(&[1; 32], &change, &[(0, Adjustment::Exists)], &[2; 32])), "4e804eeda5a1af46c2dcd915542a400ae0ad76bc0afbd450786dd7f346646bbe");
}

#[test]
fn the_digest_is_a_sum_modulo_2_to_the_256() {
    let number = |low: u8| {
        let mut bytes = [0; 32];
        bytes[31] = low;
        bytes
    };
    let mut digest = StateDigest::default();
    digest.add(&[0xff; 32]);
    digest.add(&number(3));
    assert_eq!(digest.bytes(), number(2), "the carry runs through and out");
    digest.remove(&number(3));
    assert_eq!(digest.bytes(), [0xff; 32], "and the borrow");
    digest.add(&number(1));
    assert_eq!(digest, StateDigest::default());
    let mut mixed = [0; 32];
    (mixed[30], mixed[31]) = (0x01, 0x80);
    digest.add(&mixed);
    digest.add(&mixed);
    assert_eq!(digest.bytes()[30..], [0x03, 0x00]);
    digest.remove(&mixed);
    assert_eq!(digest.bytes(), mixed);
}

/// What the adjustments alone would miss: each of these is a state that differs in one thing.
#[test]
fn the_digest_sees_every_part_of_a_record() {
    let doc = Log::of(vec![vec![group(1, None, None, "g"), insert(2, None, Some(1), "a"), insert(3, None, Some(2), "b")]]).doc;
    let mut seen = vec![state_digest(&doc)];
    type Alter = fn(&mut Document);
    let alterations: [Alter; 9] = [
        |doc| doc.records.get_mut(&r(2)).unwrap().name = None,
        |doc| doc.records.get_mut(&r(2)).unwrap().note = Some(String::new()),
        |doc| doc.records.get_mut(&r(2)).unwrap().deleted = true,
        |doc| doc.records.get_mut(&r(2)).unwrap().kind = RecordKind::Group,
        |doc| doc.records.get_mut(&r(2)).unwrap().by.place.by = c(9),
        |doc| doc.records.get_mut(&r(2)).unwrap().by.place.touched = c(9),
        |doc| doc.records.get_mut(&r(2)).unwrap().parent = Some(r(1)),
        |doc| doc.order.get_mut(&None).unwrap().swap(1, 2),
        |doc| drop(doc.records.remove(&r(3))),
    ];
    for alter in alterations {
        let mut other = doc.clone();
        alter(&mut other);
        seen.push(state_digest(&other));
    }
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), alterations.len() + 1);
}

#[test]
fn hex_round_trips() {
    let hash: [u8; 32] = std::array::from_fn(|n| (n * 8) as u8);
    assert_eq!(unhex(&hex(&hash)), Some(hash));
    for bad in ["", "ab", &"g".repeat(64), &"A".repeat(64), &"é".repeat(32)] {
        assert_eq!(unhex(bad), None);
    }
}

#[test]
fn encoding_vectors() {
    let mut vectors = Vec::new();
    let mut accept = |name: String, ops: String| {
        let text = change_text(&ops);
        let canonical = String::from_utf8(encode_change(&decode_change(text.as_bytes()).unwrap())).unwrap();
        vectors.push(json!({ "name": name, "bytes": text, "reads": true, "canonical": canonical }));
    };
    for (n, (_, op)) in ops().into_iter().enumerate() {
        accept(format!("op_{n}"), format!("[{op}]"));
    }
    for (why, ops) in bad_ops() {
        accept(format!("undecodable ops: {why}"), ops);
    }
    for (why, bytes) in no_changes() {
        vectors.push(json!({ "name": format!("no change: {why}"), "bytes": bytes, "reads": false }));
    }
    check_vectors("encoding.json", vectors);
}
