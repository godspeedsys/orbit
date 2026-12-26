//! Adversarial review of the "doc" track: documents (2.6, 10.2, 10.3) and sync (10.6, 10.7).
//!
//! Every expectation here is worked out from the text of docs/ARCHITECTURE.md, by hand or by an oracle written in this
//! file, and never by asking the code under test what it thinks. The op builders and the `Peer` driver are shared with the
//! engineer's tests; they only spell ops and drive `next_request` / `handle`.

mod doc_support;
mod sync_support;

use std::collections::{BTreeMap, BTreeSet};

use doc_support::*;
use orbit_core::doc::encode::*;
use orbit_core::doc::*;
use orbit_core::expr::KindRef;
use orbit_core::ids::*;
use orbit_core::sync::*;
use sha2::{Digest, Sha256};
use sync_support::*;

// ------------------------------------------------------------------------------------------------------------------
// Helpers of this file
// ------------------------------------------------------------------------------------------------------------------

/// A small deterministic generator, so that a failure can be run again.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

/// A change that `Document::apply` takes as it is: `apply` does not look at the base.
fn plain_change(id: u128, ops: Vec<Op>) -> Change {
    Change {
        id: ChangeId(id),
        replica: ReplicaId(7),
        prev: ChangeId::NIL,
        base_seq: 0,
        base_hash: [0; 32],
        format: OP_FORMAT,
        apply_rev: APPLY_REV,
        label: String::new(),
        ops,
    }
}

/// 10.2, liveness: "a record is live when its own flag and every ancestor's flag are clear".
fn spec_live(doc: &Document, id: RecordId) -> bool {
    let mut at = Some(id);
    let mut steps = 0;
    while let Some(here) = at {
        let record = &doc.records[&here];
        if record.deleted {
            return false;
        }
        at = record.parent;
        steps += 1;
        assert!(steps <= doc.records.len(), "a cycle in the tree");
    }
    true
}

/// 10.2, scope: "`Group`, `Define` and `Section` records, and the root, open a body scope. `For`, `If` and `Else` records
/// are transparent to the names of blocks, groups and definitions, and are scopes for the `Let` records directly inside
/// them."
fn spec_scope(doc: &Document, id: RecordId) -> Option<RecordId> {
    let record = &doc.records[&id];
    if record.kind == RecordKind::Let {
        if let Some(parent) = record.parent {
            if matches!(doc.records[&parent].kind, RecordKind::For | RecordKind::If | RecordKind::Else) {
                return Some(parent);
            }
        }
    }
    let mut at = record.parent;
    while let Some(here) = at {
        let above = &doc.records[&here];
        if matches!(above.kind, RecordKind::Group | RecordKind::Define | RecordKind::Section(_)) {
            return Some(here);
        }
        at = above.parent;
    }
    None
}

fn spec_name(text: &str) -> bool {
    let mut chars = text.chars();
    let first = chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    first && text.chars().count() <= 64 && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// 9.1: `@` and exactly 26 characters of lower-case Crockford base 32, the first `0` to `7`.
fn spec_record_id(text: &str) -> bool {
    let Some(digits) = text.strip_prefix('@') else { return false };
    digits.len() == 26
        && digits.chars().all(|c| "0123456789abcdefghjkmnpqrstvwxyz".contains(c))
        && digits.chars().next().is_some_and(|c| ('0'..='7').contains(&c))
}

/// What 10.7 case 8 asks of every state: "`Document.order` consistent with `records`, names unique among live records of
/// each scope", with the rows of `BadParent` and `BadName` on top.
fn spec_check(doc: &Document) -> Result<(), String> {
    let mut placed = BTreeSet::new();
    for (parent, children) in &doc.order {
        for child in children {
            let Some(record) = doc.records.get(child) else { return Err(format!("{child:?} is in the order only")) };
            if record.parent != *parent {
                return Err(format!("{child:?} is listed under {parent:?}"));
            }
            if !placed.insert(*child) {
                return Err(format!("{child:?} is listed twice"));
            }
        }
    }
    let mut names: BTreeMap<(Option<RecordId>, Sym), RecordId> = BTreeMap::new();
    for (id, record) in &doc.records {
        if !placed.contains(id) {
            return Err(format!("{id:?} is not in the order"));
        }
        // No cycle: the walk to the root ends.
        let mut at = record.parent;
        let mut steps = 0;
        while let Some(here) = at {
            let Some(above) = doc.records.get(&here) else { return Err(format!("{id:?}: no such parent")) };
            at = above.parent;
            steps += 1;
            if steps > doc.records.len() {
                return Err(format!("{id:?} is its own ancestor"));
            }
        }
        let above = record.parent.map(|parent| &doc.records[&parent].kind);
        let barren = matches!(
            above,
            Some(RecordKind::Let | RecordKind::Param | RecordKind::Require | RecordKind::Defaults(_))
        );
        let else_ok = record.kind != RecordKind::Else || matches!(above, Some(RecordKind::If));
        let section_ok = !matches!(record.kind, RecordKind::Section(_)) || matches!(above, Some(RecordKind::Define));
        if barren || !else_ok || !section_ok {
            return Err(format!("{id:?} ({:?}) may not stand under {above:?}", record.kind));
        }
        for key in record.fields.keys() {
            if !(spec_name(key) || spec_record_id(key)) || key.len() > 64 {
                return Err(format!("{id:?} has the field key {key:?}"));
            }
        }
        if let Some(name) = &record.name {
            if !spec_name(name) {
                return Err(format!("{id:?} has the name {name:?}"));
            }
            if spec_live(doc, *id) {
                if let Some(other) = names.insert((spec_scope(doc, *id), name.clone()), *id) {
                    return Err(format!("{id:?} and {other:?} are both live and named {name:?} in one scope"));
                }
            }
        }
    }
    Ok(())
}

/// What a user sees of a document: the live records in document order with their names, set fields and notes.
fn visible(doc: &Document) -> String {
    fn walk(doc: &Document, parent: Option<RecordId>, out: &mut String) {
        for id in doc.children(parent) {
            let record = &doc.records[id];
            if record.deleted {
                continue;
            }
            out.push_str(&format!("({}:{}", id.0, record.name.as_deref().unwrap_or("-")));
            for (key, field) in &record.fields {
                if let Some(value) = &field.value {
                    out.push_str(&format!(" {key}={}", value.0));
                }
            }
            if let Some(note) = &record.note {
                out.push_str(&format!(" {note:?}"));
            }
            walk(doc, Some(*id), out);
            out.push(')');
        }
    }
    let mut out = String::new();
    walk(doc, None, &mut out);
    out
}

fn field(doc: &Document, id: u128, key: &str) -> Option<String> {
    Some(doc.records.get(&r(id))?.fields.get(key)?.value.as_ref()?.0.to_string())
}

fn sha(parts: &[&[u8]]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().into()
}

// ------------------------------------------------------------------------------------------------------------------
// 10.2: the table, by hand
// ------------------------------------------------------------------------------------------------------------------

/// Rows `BadParent`, `Exists`, `NoSuchRecord`, `Cycle`, `AnchorMissing`, and "`Move` whose `after` is the record itself".
#[test]
fn table_rows_by_hand() {
    use Adjustment::*;
    let mut doc = Document::new(DOC);
    let kinds = vec![
        group(1, None, None, "g"),
        insert_kind(2, None, Some(1), RecordKind::Let, "v"),
        insert_kind(3, None, Some(2), RecordKind::If, ""),
        insert_kind(4, Some(3), None, RecordKind::Else, ""),
        insert_kind(5, None, Some(3), RecordKind::Define, "d"),
        insert_kind(6, Some(5), None, RecordKind::Section("void".into()), ""),
        insert_kind(7, Some(5), Some(6), RecordKind::Param, "p"),
        insert_kind(8, None, Some(5), RecordKind::Require, ""),
        insert_kind(9, None, Some(8), RecordKind::Defaults(KindRef::Builtin("wall".into())), ""),
        insert(10, Some(1), None, "w"),
    ];
    assert_eq!(doc.apply(&plain_change(1, kinds)).adjusted, vec![]);
    assert_eq!(doc.seq, 1);

    let before = doc.clone();
    let bad = vec![
        // under a parent that never existed
        (insert(20, Some(99), None, "x"), BadParent),
        // under a Let, a Param, a Require, a Defaults
        (insert(20, Some(2), None, "x"), BadParent),
        (insert(20, Some(7), None, "x"), BadParent),
        (insert(20, Some(8), None, "x"), BadParent),
        (insert(20, Some(9), None, "x"), BadParent),
        // an Else under anything but an If; a Section under anything but a Define
        (insert_kind(20, None, None, RecordKind::Else, ""), BadParent),
        (insert_kind(20, Some(1), None, RecordKind::Else, ""), BadParent),
        (insert_kind(20, None, None, RecordKind::Section("void".into()), ""), BadParent),
        (insert_kind(20, Some(1), None, RecordKind::Section("void".into()), ""), BadParent),
        // the same for Move
        (mv(10, Some(99), None), BadParent),
        (mv(10, Some(2), None), BadParent),
        (mv(4, None, None), BadParent),
        (mv(4, Some(1), None), BadParent),
        (mv(6, None, None), BadParent),
        (mv(6, Some(1), None), BadParent),
        // an id that exists; an id that never existed
        (insert(10, None, None, "again"), Exists),
        (set(99, "w", "1m"), NoSuchRecord),
        (name(99, "n"), NoSuchRecord),
        (note(99, "n"), NoSuchRecord),
        (mv(99, None, None), NoSuchRecord),
        (del(99), NoSuchRecord),
        (restore(99), NoSuchRecord),
        (guard(ChangeId(1), del(99), ChangeId::NIL), NoSuchRecord),
        // its own ancestor
        (mv(1, Some(10), None), Cycle),
        (mv(1, Some(1), None), Cycle),
        // names and keys
        (name(10, ""), BadName),
        (name(10, "9a"), BadName),
        (name(10, "a-b"), BadName),
        (name(10, "é"), BadName),
        (name(10, &"a".repeat(65)), BadName),
        (set(10, "", "1m"), BadName),
        (set(10, "a b", "1m"), BadName),
        (set(10, &"k".repeat(65), "1m"), BadName),
        (set(10, "@8000000000000000000000000a", "1m"), BadName),
        (set(10, "@0000000000000000000000000i", "1m"), BadName),
        (set(10, "@0000000000000000000000000l", "1m"), BadName),
        (set(10, "@0000000000000000000000000o", "1m"), BadName),
        (set(10, "@0000000000000000000000000u", "1m"), BadName),
        (set(10, "@0000000000000000000000000A", "1m"), BadName),
        (set(10, "@000000000000000000000000a", "1m"), BadName),
        (set(10, "@00000000000000000000000000a", "1m"), BadName),
        (set(10, "0000000000000000000000000a", "1m"), BadName),
        // a guard that fails
        (guard(ChangeId(77), set(10, "w", "1m"), ChangeId::NIL), GuardFailed),
        (guard(ChangeId::NIL, name(10, "z"), ChangeId::NIL), GuardFailed),
    ];
    for (at, (op, how)) in bad.into_iter().enumerate() {
        let applied = doc.apply(&plain_change(100 + at as u128, vec![op.clone()]));
        assert_eq!(applied.adjusted, vec![(0, how)], "{op:?}");
        assert!(applied.inverse.is_empty(), "{op:?} did nothing, so there is nothing to undo");
        assert_eq!(doc.seq, 2, "a change that does nothing still counts");
        doc.seq = before.seq;
        assert_eq!(doc, before, "{op:?} is a no-op");
    }

    // Longest good name and key; a record id as a key.
    let long = "n".repeat(64);
    let applied = doc.apply(&plain_change(
        200,
        vec![name(10, &long), set(10, &"k".repeat(64), "1m"), set(10, &format!("@7{}", "z".repeat(25)), "2m"), name(1, "_")],
    ));
    assert_eq!(applied.adjusted, vec![(0, Replaced(ChangeId(1))), (3, Replaced(ChangeId(1)))]);

    // An anchor that is not a child of that parent: placed last. Behind itself: first.
    let applied = doc.apply(&plain_change(201, vec![insert(11, Some(1), Some(2), "y"), insert(12, Some(1), Some(12), "z")]));
    assert_eq!(applied.adjusted, vec![(0, AnchorMissing), (1, AnchorMissing)]);
    assert_eq!(doc.children(Some(r(1))), [r(10), r(11), r(12)]);
    let applied = doc.apply(&plain_change(202, vec![mv(12, Some(1), Some(12))]));
    assert_eq!(applied.adjusted, vec![(0, Replaced(ChangeId(201)))]);
    assert_eq!(doc.children(Some(r(1))), [r(12), r(10), r(11)]);
    // Two inserts behind one sibling: the later stands directly behind it; a run from one change stays together.
    doc.apply(&plain_change(203, vec![insert(13, Some(1), Some(12), ""), insert(14, Some(1), Some(13), "")]));
    doc.apply(&plain_change(204, vec![insert(15, Some(1), Some(12), ""), insert(16, Some(1), Some(15), "")]));
    assert_eq!(doc.children(Some(r(1))), [r(12), r(15), r(16), r(13), r(14), r(10), r(11)]);
    spec_check(&doc).unwrap();
}

/// "Each incoming record that collides takes the first free `name_2`, `name_3`, …, the base being shortened where needed
/// to keep 64 characters." With the suffix growing to three characters.
#[test]
fn suffixes_keep_64_characters_by_hand() {
    let long = "a".repeat(64);
    let mut doc = Document::new(DOC);
    let ops: Vec<Op> = (1..=11).map(|n| insert(n, None, None, &long)).collect();
    let applied = doc.apply(&plain_change(1, ops));
    let expected: Vec<(usize, Adjustment)> = (2..=11usize)
        .map(|n| {
            let suffix = format!("_{n}");
            let name = format!("{}{suffix}", "a".repeat(64 - suffix.len()));
            (n - 1, Adjustment::Renamed(r(n as u128), name.as_str().into()))
        })
        .collect();
    assert_eq!(applied.adjusted, expected);
    for record in doc.records.values() {
        assert_eq!(record.name.as_ref().unwrap().len(), 64);
    }
    spec_check(&doc).unwrap();
    // Undoing it all leaves eleven tombstones, each with the name it asked for.
    let undo = doc.apply(&plain_change(2, applied.inverse));
    assert!(undo.adjusted.iter().all(|(_, how)| !how.is_no_op()), "{:?}", undo.adjusted);
    assert!(doc.records.values().all(|record| record.deleted && record.name.as_deref() == Some(long.as_str())));
}

/// 10.2, the Let scopes: a `Let` directly inside a `For`, `If` or `Else` shares its name with nothing outside, and two of
/// them inside one control record do collide; blocks inside a control record collide with the body scope around it.
#[test]
fn control_records_are_transparent_to_blocks_and_scopes_for_lets() {
    use Adjustment::Renamed;
    let mut doc = Document::new(DOC);
    let applied = doc.apply(&plain_change(
        1,
        vec![
            insert_kind(1, None, None, RecordKind::Let, "x"),
            insert(2, None, Some(1), "w"),
            insert_kind(3, None, Some(2), RecordKind::For, ""),
            insert_kind(4, Some(3), None, RecordKind::Let, "x"),
            insert_kind(5, Some(3), Some(4), RecordKind::Let, "x"),
            insert(6, Some(3), Some(5), "w"),
            insert_kind(7, Some(3), Some(6), RecordKind::If, ""),
            insert_kind(8, Some(7), None, RecordKind::Let, "x"),
            insert_kind(9, Some(7), Some(8), RecordKind::Else, ""),
            insert_kind(10, Some(9), None, RecordKind::Let, "x"),
            insert(11, Some(9), Some(10), "w"),
            // A let inside a block inside a for is not "directly inside" the for: it is in the body scope.
            insert_kind(12, Some(6), None, RecordKind::Let, "x"),
        ],
    ));
    let expected = vec![
        (4, Renamed(r(5), "x_2".into())),
        (5, Renamed(r(6), "w_2".into())),
        (10, Renamed(r(11), "w_3".into())),
        (11, Renamed(r(12), "x_2".into())),
    ];
    assert_eq!(applied.adjusted, expected);
    spec_check(&doc).unwrap();

    // Moving the for into a group takes its blocks into the group's scope and leaves its lets alone.
    let applied = doc.apply(&plain_change(
        2,
        vec![group(20, None, None, "g"), insert(21, Some(20), None, "w_2"), mv(3, Some(20), Some(21))],
    ));
    // 6 (`w_2`) meets 21 (`w_2`): the first free is `w_2_2`. 11 (`w_3`) and 12 (`x_2`) meet nothing in the group. The
    // place of 3 was written by change 1.
    let said: BTreeSet<String> = applied.adjusted.iter().map(|how| format!("{how:?}")).collect();
    let expected = [(2usize, Adjustment::Replaced(ChangeId(1))), (2, Renamed(r(6), "w_2_2".into()))];
    assert_eq!(said, expected.iter().map(|how| format!("{how:?}")).collect::<BTreeSet<String>>());
    spec_check(&doc).unwrap();
    // And back: the three steps of the inverse leave every name as it was.
    doc.apply(&plain_change(3, applied.inverse));
    let name_of = |id: u128| doc.records[&r(id)].name.as_deref().map(str::to_string);
    assert_eq!((name_of(6), name_of(11), name_of(12), name_of(4), name_of(5)), (
        Some("w_2".into()),
        Some("w_3".into()),
        Some("x_2".into()),
        Some("x".into()),
        Some("x_2".into())
    ));
    assert_eq!(doc.records[&r(3)].parent, None);
    spec_check(&doc).unwrap();
}

/// 10.2: "`Guarded { expect, op, stamp }` looks at the writer of the slot `op` is about to overwrite, applies `op` only if
/// that writer is `expect`, and then sets the writer to `stamp` and the toucher to the current change."
/// 10.3: "the next undo down the stack finds the writer it expects: set, set, undo, undo returns to the start".
#[test]
fn guards_writers_and_touchers_by_hand() {
    let c = ChangeId;
    let mut doc = Document::new(DOC);
    doc.apply(&plain_change(1, vec![insert(1, None, None, "a")]));
    // A field never written has the nil writer: a guard that expects nil passes, one that expects anything else fails.
    let applied = doc.apply(&plain_change(2, vec![guard(ChangeId::NIL, set(1, "w", "1m"), c(50))]));
    assert_eq!(applied.adjusted, vec![]);
    assert_eq!(doc.records[&r(1)].fields["w"].slot, Slot { by: c(50), touched: c(2) });
    // The inverse of a guarded op: "expect: the writer the op left, stamp: the writer it found".
    assert_eq!(applied.inverse, vec![guard(c(50), reset(1, "w"), ChangeId::NIL)]);

    // set, set, undo, undo
    let mut doc = Document::new(DOC);
    doc.apply(&plain_change(1, vec![insert(1, None, None, "a"), set(1, "w", "1m")]));
    let first = doc.apply(&plain_change(2, vec![set(1, "w", "2m")]));
    assert_eq!(first.adjusted, vec![(0, Adjustment::Replaced(c(1)))]);
    assert_eq!(first.inverse, vec![guard(c(2), set(1, "w", "1m"), c(1))]);
    let second = doc.apply(&plain_change(3, vec![set(1, "w", "3m")]));
    assert_eq!(second.inverse, vec![guard(c(3), set(1, "w", "2m"), c(2))]);
    let undo_second = doc.apply(&plain_change(4, second.inverse.clone()));
    assert_eq!(doc.records[&r(1)].fields["w"].slot, Slot { by: c(2), touched: c(4) });
    // "Redo is the mirror image: Guarded { expect: w, op: (write C's content again), stamp: C }."
    assert_eq!(undo_second.inverse, vec![guard(c(2), set(1, "w", "3m"), c(3))]);
    doc.apply(&plain_change(5, first.inverse.clone()));
    assert_eq!(field(&doc, 1, "w").as_deref(), Some("1m"));
    assert_eq!(doc.records[&r(1)].fields["w"].slot, Slot { by: c(1), touched: c(5) });

    // "Delete of a deleted record: the flag does not change; the change still becomes the flag's writer and toucher, so
    // an undo of the earlier Delete finds its guard failed and does not bring the record back."
    let mut doc = Document::new(DOC);
    doc.apply(&plain_change(1, vec![insert(1, None, None, "a")]));
    let d1 = doc.apply(&plain_change(2, vec![del(1)]));
    assert_eq!(d1.inverse, vec![guard(c(2), restore(1), c(1))]);
    let d2 = doc.apply(&plain_change(3, vec![del(1)]));
    assert_eq!(d2.adjusted, vec![(0, Adjustment::Replaced(c(2)))]);
    assert_eq!(doc.records[&r(1)].by.live, Slot { by: c(3), touched: c(3) });
    // "a Delete for one that found the record already deleted, so undoing the second of two deletes hands the flag back
    // to the first"
    assert_eq!(d2.inverse, vec![guard(c(3), del(1), c(2))]);
    let mut early = doc.clone();
    let failed = early.apply(&plain_change(4, d1.inverse.clone()));
    assert_eq!(failed.adjusted, vec![(0, Adjustment::GuardFailed)]);
    assert!(early.records[&r(1)].deleted);
    doc.apply(&plain_change(4, d2.inverse));
    assert!(doc.records[&r(1)].deleted);
    assert_eq!(doc.records[&r(1)].by.live, Slot { by: c(2), touched: c(4) });
    doc.apply(&plain_change(5, d1.inverse));
    assert!(!doc.records[&r(1)].deleted);
    assert_eq!(doc.records[&r(1)].by.live, Slot { by: c(1), touched: c(5) });
}

/// 10.2: a `Guarded` over an `Insert` or over another `Guarded`, and a format that is not 1: "the whole change is a
/// no-op, on every replica alike".
#[test]
fn a_change_that_does_not_decode_is_a_no_op_as_a_whole() {
    let mut doc = Document::new(DOC);
    doc.apply(&plain_change(1, vec![insert(1, None, None, "a")]));
    let before = doc.clone();
    for (at, bad) in [
        guard(ChangeId(1), insert(2, None, None, "b"), ChangeId(1)),
        guard(ChangeId(1), guard(ChangeId(1), del(1), ChangeId(1)), ChangeId(1)),
    ]
    .into_iter()
    .enumerate()
    {
        // A good op before and behind it: neither takes effect.
        let ops = vec![set(1, "w", "1m"), bad, del(1)];
        let applied = doc.apply(&plain_change(10 + at as u128, ops));
        assert_eq!(applied.adjusted, vec![(0, Adjustment::Undecodable)]);
        assert!(applied.inverse.is_empty());
        doc.seq = before.seq;
        assert_eq!(doc, before);
    }
}

// ------------------------------------------------------------------------------------------------------------------
// 10.2: encoding and hashes from first principles
// ------------------------------------------------------------------------------------------------------------------

/// "UTF-8 JSON, object keys sorted, no insignificant whitespace, ids as 32 lowercase hex digits"; `h_0 = SHA-256(doc
/// id)`, `h_s = SHA-256(h_(s−1), canonical change s, canonical adjustments of s, d_s)`; `d_s` is "the sum modulo 2^256 of
/// SHA-256(canonical record) over all records". The bytes are written out here by hand.
#[test]
fn hashes_from_bytes_written_by_hand() {
    let zero = "0".repeat(32);
    let id = |n: u128| format!("{n:032x}");
    let h0 = sha(&[id(DOC.0).as_bytes()]);
    assert_eq!(log_hash_start(DOC), h0);

    let ops = vec![insert(1, None, None, "a"), insert(2, None, Some(1), "b"), set(1, "w", "1m"), name(2, "a")];
    let change = Change {
        id: ChangeId(0xc1),
        replica: ReplicaId(0xa),
        prev: ChangeId::NIL,
        base_seq: 0,
        base_hash: h0,
        format: 1,
        apply_rev: 1,
        label: "first \"edit\"\n".into(),
        ops,
    };
    let insert_text = |n: u128, after: &str, name: &str| {
        format!(
            "{{\"Insert\":{{\"after\":{after},\"fields\":{{}},\"id\":\"{}\",\"kind\":\"block:wall\",\"name\":\"{name}\",\"note\":null,\"parent\":null}}}}",
            id(n)
        )
    };
    let change_text = format!(
        "{{\"apply_rev\":1,\"base_hash\":\"{}\",\"base_seq\":0,\"format\":1,\"id\":\"{}\",\"label\":\"first \\\"edit\\\"\\n\",\"ops\":[{},{},{{\"SetField\":{{\"field\":\"w\",\"id\":\"{}\",\"value\":\"1m\"}}}},{{\"SetName\":{{\"id\":\"{}\",\"name\":\"a\"}}}}],\"prev\":\"{zero}\",\"replica\":\"{}\"}}",
        hex(&h0),
        id(0xc1),
        insert_text(1, "null", "a"),
        insert_text(2, &format!("\"{}\"", id(1)), "b"),
        id(1),
        id(2),
        id(0xa),
    );
    assert_eq!(String::from_utf8(encode_change(&change)).unwrap(), change_text);
    assert_eq!(decode_change(change_text.as_bytes()), Ok(change.clone()));

    let mut doc = Document::new(DOC);
    let mut digest = StateDigest::default();
    let mut hashes = Vec::new();
    let tracked = fold(&mut doc, &mut digest, &mut hashes, &change);
    // The rename of 2 to `a` collides with 1: `a_2`, by the same change.
    let adjusted_text = format!("[[3,{{\"Renamed\":[\"{}\",\"a_2\"]}}]]", id(2));
    assert_eq!(String::from_utf8(encode_adjusted(&tracked.applied.adjusted)).unwrap(), adjusted_text);

    let slot = format!("{{\"by\":\"{}\",\"touched\":\"{}\"}}", id(0xc1), id(0xc1));
    let record_text = |n: u128, after: &str, fields: &str, name: &str| {
        format!(
            "{{\"after\":{after},\"by\":{{\"live\":{slot},\"name\":{slot},\"note\":{slot},\"place\":{slot}}},\"deleted\":false,\"fields\":{{{fields}}},\"id\":\"{}\",\"kind\":\"block:wall\",\"name\":\"{name}\",\"note\":null,\"parent\":null}}",
            id(n)
        )
    };
    let one = record_text(1, "null", &format!("\"w\":{{\"slot\":{slot},\"value\":\"1m\"}}"), "a");
    let two = record_text(2, &format!("\"{}\"", id(1)), "", "a_2");
    assert_eq!(String::from_utf8(encode_record(&doc.records[&r(1)], None)).unwrap(), one);
    assert_eq!(String::from_utf8(encode_record(&doc.records[&r(2)], Some(r(1)))).unwrap(), two);

    // The sum modulo 2^256, with the hashes read as big-endian numbers, added here byte by byte.
    let (a, b) = (sha(&[one.as_bytes()]), sha(&[two.as_bytes()]));
    let mut sum = [0u8; 32];
    let mut carry = 0u32;
    for at in (0..32).rev() {
        let total = u32::from(a[at]) + u32::from(b[at]) + carry;
        sum[at] = (total % 256) as u8;
        carry = total / 256;
    }
    assert_eq!(state_digest(&doc), sum);
    assert_eq!(digest.bytes(), sum);
    let h1 = sha(&[&h0, change_text.as_bytes(), adjusted_text.as_bytes(), &sum]);
    assert_eq!(hashes, vec![h0, h1]);

    let doc_text = format!("{{\"id\":\"{}\",\"records\":[{one},{two}],\"seq\":1}}", id(DOC.0));
    assert_eq!(String::from_utf8(encode_document(&doc)).unwrap(), doc_text);
    assert_eq!(state_hash(&doc), sha(&[doc_text.as_bytes()]));
}

/// 10.2: "A change whose `base_hash` is not the folding replica's own hash at that sequence number, or whose `base_seq`
/// is not below its own sequence number, is folded as a no-op with the adjustment `BaseMismatch`."
#[test]
fn base_mismatch_by_hand() {
    let mut doc = Document::new(DOC);
    let mut digest = StateDigest::default();
    let mut hashes = vec![log_hash_start(DOC)];
    let make = |id: u128, base_seq: u64, base_hash: [u8; 32], ops: Vec<Op>| Change {
        base_seq,
        base_hash,
        ..plain_change(id, ops)
    };
    let first = make(1, 0, hashes[0], vec![insert(1, None, None, "a")]);
    assert_eq!(fold(&mut doc, &mut digest, &mut hashes, &first).applied.adjusted, vec![]);
    let good = doc.clone();
    let cases = [
        // its own sequence number, which is 2: not below
        make(2, 2, [0; 32], vec![del(1)]),
        make(2, 2, hashes[1], vec![del(1)]),
        make(2, u64::MAX, hashes[1], vec![del(1)]),
        // below, with the hash of another log
        make(2, 1, hashes[0], vec![del(1)]),
        make(2, 0, hashes[1], vec![del(1)]),
        make(2, 1, [7; 32], vec![del(1)]),
    ];
    for change in cases {
        let (mut doc, mut digest, mut hashes) = (good.clone(), digest, hashes.clone());
        let tracked = fold(&mut doc, &mut digest, &mut hashes, &change);
        assert_eq!(tracked.applied.adjusted, vec![(0, Adjustment::BaseMismatch)]);
        assert!(tracked.applied.inverse.is_empty() && tracked.records.is_empty());
        assert_eq!((doc.seq, &doc.records, &doc.order), (2, &good.records, &good.order));
        // It is in the log all the same, and the hash says so.
        let expected = sha(&[&hashes[1], &encode_change(&change), b"[[0,\"BaseMismatch\"]]", &digest.bytes()]);
        assert_eq!(hashes[2], expected);
    }
    // Both bases that are right.
    for (base, hash) in [(0, hashes[0]), (1, hashes[1])] {
        let (mut doc, mut digest, mut hashes) = (good.clone(), digest, hashes.clone());
        let tracked = fold(&mut doc, &mut digest, &mut hashes, &make(2, base, hash, vec![del(1)]));
        assert_eq!(tracked.applied.adjusted, vec![(0, Adjustment::Replaced(ChangeId(1)))]);
        assert!(doc.records[&r(1)].deleted);
    }
}

/// 10.2: a change is folded "on every replica alike", by whichever way its bytes came. `ops` travel and are stored as one
/// string (10.5 `log_changes.ops`, 10.6 "`ops` is stored as one string"), read with `decode_log_ops`; `decode_change`
/// reads the canonical change. Both must see the same change, or two replicas (or one replica before and after a restart)
/// fold one log to two states.
#[test]
fn ops_given_as_text_are_one_change_on_every_path() {
    let ops_text = String::from_utf8(encode_ops(&[del(1)])).unwrap();
    let h0 = hex(&log_hash_start(DOC));
    let zero = "0".repeat(32);
    // A change as a peer may write it: `ops` is a string, and the string holds perfectly good ops.
    let bytes = format!(
        "{{\"apply_rev\":1,\"base_hash\":\"{h0}\",\"base_seq\":0,\"format\":1,\"id\":\"{:032x}\",\"label\":\"\",\"ops\":{},\"prev\":\"{zero}\",\"replica\":\"{:032x}\"}}",
        0xc2,
        serde_json::to_string(&ops_text).unwrap(),
        0xb,
    );
    let Ok(read) = decode_change(bytes.as_bytes()) else {
        // Refusing the second spelling is as good an answer as reading it.
        return;
    };
    // What the store hands back for the same change after a restart: the `ops` column, read as the log is read.
    let stored = Change { ops: decode_log_ops(read.format, &encode_ops(&read.ops)).unwrap(), ..read.clone() };

    let base = Change { base_hash: log_hash_start(DOC), ..plain_change(0xc1, vec![insert(1, None, None, "a")]) };
    let run = |change: &Change| {
        let (mut doc, mut digest, mut hashes) = (Document::new(DOC), StateDigest::default(), Vec::new());
        fold(&mut doc, &mut digest, &mut hashes, &base);
        let tracked = fold(&mut doc, &mut digest, &mut hashes, change);
        (doc.records[&r(1)].deleted, tracked.applied.adjusted, hex(hashes.last().unwrap()))
    };
    assert_eq!(run(&read), run(&stored), "one change, two folds: as it was received, and as the store gives it back");
}

// ------------------------------------------------------------------------------------------------------------------
// 10.7 case 8: totality, with an oracle of this file
// ------------------------------------------------------------------------------------------------------------------

fn random_kind(rng: &mut Rng) -> RecordKind {
    let wall = KindRef::Builtin("wall".into());
    match rng.below(16) {
        0..=3 => RecordKind::Block(wall),
        4..=6 => RecordKind::Group,
        7..=8 => RecordKind::Let,
        9 => RecordKind::For,
        10 => RecordKind::If,
        11 => RecordKind::Else,
        12 => RecordKind::Define,
        13 => RecordKind::Section("void".into()),
        14 => RecordKind::Param,
        _ => RecordKind::Defaults(wall),
    }
}

fn random_op(rng: &mut Rng, changes: u128) -> Op {
    let id = |rng: &mut Rng| 1 + rng.below(10) as u128;
    let parent = |rng: &mut Rng| (rng.below(4) > 0).then(|| 1 + rng.below(10) as u128);
    let names = ["a", "a", "a_2", "b", "x", "", "1", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"];
    let keys = ["w", "h", "@00000000000000000000000001", "@9", "a b"];
    let write = |rng: &mut Rng| match rng.below(12) {
        0..=1 => {
            let value = (rng.below(4) > 0).then(|| src(&format!("{}m", rng.below(5))));
            Op::SetField { id: r(id(rng)), field: (*rng.pick(&keys)).into(), value }
        }
        2..=4 => Op::SetName { id: r(id(rng)), name: (rng.below(6) > 0).then(|| (*rng.pick(&names)).into()) },
        5 => Op::SetNote { id: r(id(rng)), note: (rng.below(3) > 0).then(|| "n".to_string()) },
        6..=8 => {
            let (id, parent) = (id(rng), parent(rng));
            mv(id, parent, (rng.below(3) > 0).then(|| 1 + rng.below(10) as u128))
        }
        9 => del(id(rng)),
        _ => restore(id(rng)),
    };
    match rng.below(10) {
        0..=3 => {
            let (id, parent) = (id(rng), parent(rng));
            let after = (rng.below(3) > 0).then(|| 1 + rng.below(10) as u128);
            let op = insert_kind(id, parent, after, random_kind(rng), rng.pick(&names));
            if rng.below(3) == 0 {
                with_fields(op, &[(*rng.pick(&keys), "1m"), ("h", "2m")])
            } else {
                op
            }
        }
        4..=7 => write(rng),
        _ => {
            let who = |rng: &mut Rng| ChangeId(rng.below(changes as usize + 1) as u128);
            let (expect, stamp) = (who(rng), who(rng));
            guard(expect, write(rng), stamp)
        }
    }
}

/// "Arbitrary op sequences, including malformed ones, never panic and always leave `Document.order` consistent with
/// `records`, names unique among live records of each scope." And beside it: the running digest is the digest, a change
/// read back from its bytes folds the same, a change that only records no-ops changes nothing, and the inverse of a
/// change puts content and writers back (10.3).
#[test]
fn totality_with_an_oracle_of_this_file() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for round in 0..1200 {
        let mut doc = Document::new(DOC);
        let mut digest = StateDigest::default();
        for n in 1..=14u128 {
            let ops: Vec<Op> = (0..1 + rng.below(4)).map(|_| random_op(&mut rng, n)).collect();
            let change = plain_change(n, ops);
            let before = doc.clone();
            let tracked = doc.apply_tracked(&change, &mut digest);
            if let Err(why) = spec_check(&doc) {
                panic!("round {round}, change {n}: {why}\n{:?}\nbefore: {}", change.ops, outline(&before));
            }
            assert_eq!(doc.seq, n as u64);
            assert_eq!(digest.bytes(), state_digest(&doc), "round {round}, change {n}: {:?}", change.ops);

            // The same change through its bytes, and without tracking.
            let read = decode_change(&encode_change(&change)).unwrap();
            let mut again = before.clone();
            assert_eq!(again.apply(&read), tracked.applied, "round {round}: {:?}", change.ops);
            assert_eq!(again, doc);

            // Every op that is recorded as a no-op, and no other remark: nothing but `seq` moved.
            let ops = change.ops.len();
            let silent = tracked.applied.adjusted.len() == ops && tracked.applied.adjusted.iter().all(|(_, how)| how.is_no_op());
            if silent {
                assert_eq!((&doc.records, &doc.order), (&before.records, &before.order), "{:?}", change.ops);
            }

            // 10.3: the inverse puts back content and writers of every record there was, in its place.
            let mut undone = doc.clone();
            let back = undone.apply(&plain_change(1000 + n, tracked.applied.inverse.clone()));
            assert!(
                back.adjusted.iter().all(|(_, how)| !how.is_no_op()),
                "round {round}, change {n}: the undo of {:?} is refused in part: {:?}",
                change.ops,
                back.adjusted
            );
            spec_check(&undone).unwrap();
            for (id, old) in &before.records {
                let new = &undone.records[id];
                let what = format!("round {round}, change {n}, record {}: {:?}", id.0, change.ops);
                assert_eq!((new.parent, &new.name, &new.note, new.deleted), (old.parent, &old.name, &old.note, old.deleted), "{what}");
                assert_eq!(
                    (new.by.name.by, new.by.place.by, new.by.live.by, new.by.note.by),
                    (old.by.name.by, old.by.place.by, old.by.live.by, old.by.note.by),
                    "{what}"
                );
                let keys: BTreeSet<&Sym> = old.fields.keys().chain(new.fields.keys()).collect();
                for key in keys {
                    let of = |record: &Record| {
                        record.fields.get(key).map_or((None, ChangeId::NIL), |field| (field.value.clone(), field.slot.by))
                    };
                    assert_eq!(of(new), of(old), "{what}, field {key}");
                }
            }
            for (parent, children) in &before.order {
                let now: Vec<RecordId> =
                    undone.children(*parent).iter().copied().filter(|id| before.records.contains_key(id)).collect();
                assert_eq!(&now, children, "round {round}, change {n}: order under {parent:?} after undoing {:?}", change.ops);
            }
            for (id, new) in &undone.records {
                assert!(before.records.contains_key(id) || new.deleted, "the undo of an insert leaves a tombstone");
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------------------------
// 10.3 and 10.6: the replica's undo stack
// ------------------------------------------------------------------------------------------------------------------

fn attached(ops: Vec<Op>) -> (MemoryHub, Peer) {
    let mut hub = MemoryHub::new();
    let mut a = Peer::new("a", 0xa1);
    a.edit(ops);
    a.sync(&mut hub);
    assert!(a.replica.state().pending.is_empty());
    (hub, a)
}

/// 10.3: "set, set, undo, undo returns to the start". The second of the two changes here has no effect (a rename to a
/// word that is no name, `BadName`), and it has been handed to a push that was lost, so it counts as sent. Rule 2: "the
/// undo takes effect locally at once, but it is held". The next undo then has to reach the change before it.
#[test]
fn undo_is_not_stuck_behind_a_sent_change_that_did_nothing() {
    let (mut hub, mut a) = attached(vec![insert(1, None, None, "a")]);
    a.edit(vec![set(1, "w", "1m")]);
    a.sync(&mut hub);
    assert_eq!(field(a.replica.optimistic(), 1, "w").as_deref(), Some("1m"));

    a.edit(vec![name(1, "9lives")]);
    hub.inject("a", Fault::LostRequest);
    a.step(&mut hub, None);
    let pending = &a.replica.state().pending;
    assert_eq!((pending.len(), pending[0].sent), (1, true));
    assert_eq!(outline(a.replica.optimistic()), "a{w=1m}");

    // The first undo takes back the rename that never was; the second the width.
    let first = a.undo();
    assert!(first.is_some());
    let second = a.undo();
    assert!(second.is_some());
    assert_eq!(
        field(a.replica.optimistic(), 1, "w"),
        None,
        "two changes, two undos: first {first:?}, second {second:?}, stack {:?}",
        a.replica.state().undo
    );
    hub.heal();
    a.sync(&mut hub);
    a.sync(&mut hub);
    assert_eq!(field(a.replica.confirmed(), 1, "w"), None);
}

/// The way a user gets there without doing anything odd: their move is on its way to the server when somebody else's
/// move arrives that makes it a cycle. Rebased over that, their change does nothing (`Cycle`), and until it is confirmed
/// (the connection is slow, or gone) undo does nothing either, however often it is pressed.
#[test]
fn undo_is_not_stuck_behind_a_sent_change_that_a_pull_made_a_no_op() {
    let mut hub = MemoryHub::new();
    let (mut a, mut b) = (Peer::new("a", 0xa1), Peer::new("b", 0xb1));
    a.edit(vec![group(1, None, None, "g"), group(2, None, Some(1), "h"), insert(3, None, Some(2), "x")]);
    a.sync(&mut hub);
    b.sync(&mut hub);
    a.edit(vec![set(3, "w", "1m")]);
    a.sync(&mut hub);
    // B puts g under h. A, not knowing, puts h under g; the push is lost.
    b.edit(vec![mv(1, Some(2), None)]);
    b.sync(&mut hub);
    a.edit(vec![mv(2, Some(1), None)]);
    assert_eq!(a.replica.optimistic().records[&r(2)].parent, Some(r(1)));
    hub.inject("a", Fault::LostRequest);
    a.step(&mut hub, None);
    // A hears of the server's head and pulls; its own change is still on its way.
    let head = hub.log(DOC).unwrap().len() as u64;
    a.replica.handle(Response::Head(Head { seq: head, format: OP_FORMAT }));
    hub.inject("a", Fault::LostRequest);
    hub.inject("a", Fault::LostRequest);
    a.step(&mut hub, None);
    a.step(&mut hub, None);
    a.step(&mut hub, None);
    let state = a.replica.state();
    if state.pending.len() != 1 || a.replica.optimistic().records[&r(1)].parent != Some(r(2)) {
        // The setup did not come about (the change was confirmed after all): nothing to show here.
        panic!("setup: pending {:?}, optimistic {}", state.pending.len(), outline(a.replica.optimistic()));
    }
    assert_eq!(a.replica.optimistic().records[&r(2)].parent, None, "A's move is a cycle now, and did nothing");
    assert_eq!(field(a.replica.optimistic(), 3, "w").as_deref(), Some("1m"));

    // Undo, undo: the move that did nothing, and the width.
    a.undo();
    a.undo();
    assert_eq!(
        field(a.replica.optimistic(), 3, "w"),
        None,
        "two undos and the width is still set: stack {:?}",
        a.replica.state().undo.iter().map(|entry| (entry.change, entry.inverse.len(), entry.confirmed, entry.undone)).collect::<Vec<_>>()
    );
}

/// The same after `attach`: every change of the local log is queued again as sent (10.5), so the last edit of a file,
/// if it happened to do nothing, blocks undo until the whole log has been pushed and pulled.
#[test]
fn undo_is_not_stuck_after_attach_behind_a_change_that_did_nothing() {
    let mut a = Peer::local("a", 0xa1);
    a.edit(vec![insert(1, None, None, "a")]);
    a.edit(vec![set(1, "w", "1m")]);
    a.edit(vec![del(7)]);
    a.attach();
    assert!(a.undo().is_some());
    assert!(a.undo().is_some());
    assert_eq!(field(a.replica.optimistic(), 1, "w"), None, "stack {:?}", a.replica.state().undo);
}

/// 10.6: "A change is at most 2,000 ops and 256 KiB encoded." 10.3: "Undo is a new change made of those guarded ops."
/// A change that is within both limits has to be undoable: here 2,000 `SetField`s of two characters each, about 160 KiB.
/// And whatever happens to it, the undo stack must go on to the change below.
#[test]
fn a_change_within_the_limits_can_be_undone() {
    let mut a = Peer::local("a", 0xa1);
    a.edit((1..=20).map(|n| insert(n, None, None, "")).collect());
    a.edit(vec![set(1, "w", "1m")]);
    let ops: Vec<Op> = (1..=20u128).flat_map(|id| (0..100).map(move |k| set(id, &format!("f{k}"), "1m"))).collect();
    assert_eq!(ops.len(), 2_000);
    let head = a.replica.state().head;
    a.edit(ops);
    let state = a.replica.state();
    assert_eq!(state.head, head + 1, "one change");
    let made = &state.log.last().unwrap().change;
    assert!(made.ops.len() <= MAX_CHANGE_OPS && encode_change(made).len() <= MAX_CHANGE_BYTES);
    let set_fields = |doc: &Document| {
        doc.records.values().flat_map(|record| record.fields.iter()).filter(|(key, field)| key.starts_with('f') && field.value.is_some()).count()
    };
    assert_eq!(set_fields(a.replica.optimistic()), 2_000);

    let report = a.undo().unwrap();
    assert_eq!(
        set_fields(a.replica.optimistic()),
        0,
        "the undo of a change of 2,000 ops did nothing: change {:?}, {} slots reported as not undone",
        report.change,
        report.not_undone.len()
    );
}

/// The other half: an undo that cannot be made must not bar the way to every change below it for ever.
#[test]
fn an_undo_that_cannot_be_made_does_not_block_the_stack() {
    let mut a = Peer::local("a", 0xa1);
    a.edit((1..=20).map(|n| insert(n, None, None, "")).collect());
    a.edit(vec![set(1, "w", "1m")]);
    let ops: Vec<Op> = (1..=20u128).flat_map(|id| (0..100).map(move |k| set(id, &format!("f{k}"), "1m"))).collect();
    a.edit(ops);
    for _ in 0..4 {
        if a.undo().is_none() {
            break;
        }
    }
    assert_eq!(field(a.replica.optimistic(), 1, "w"), None, "the change below a large one can never be undone");
}

/// 10.6: an action too large for one change "is split into consecutive changes labelled (1/n), and treating them as one
/// for undo is deferred": each part is a step of the undo stack, and each step has to work.
#[test]
fn every_part_of_a_split_action_can_be_undone() {
    let mut a = Peer::local("a", 0xa1);
    a.edit((1..=30).map(|n| insert(n, None, None, "")).collect());
    let start = visible(a.replica.optimistic());
    let ops: Vec<Op> = (1..=30u128).flat_map(|id| (0..100).map(move |k| set(id, &format!("f{k}"), "1m"))).collect();
    let head = a.replica.state().head;
    a.edit(ops);
    let parts = a.replica.state().head - head;
    assert!(parts >= 2, "3,000 ops are more than one change");
    for _ in 0..parts {
        a.undo().unwrap();
    }
    assert_eq!(visible(a.replica.optimistic()), start, "{parts} parts, {parts} undos");
}

/// An op of this file's choosing that has an effect on the document as the author sees it, on records the author may
/// touch. New records get ids from 100 up.
fn effective_op(rng: &mut Rng, doc: &Document, next_id: &mut u128, mine: &dyn Fn(RecordId) -> bool) -> Op {
    let all: Vec<RecordId> = doc.records.keys().copied().filter(|id| mine(*id)).collect();
    let live: Vec<RecordId> = all.iter().copied().filter(|id| spec_live(doc, *id)).collect();
    let dead: Vec<RecordId> = all.iter().copied().filter(|id| doc.records[id].deleted).collect();
    let holders: Vec<Option<RecordId>> = std::iter::once(None)
        .chain(live.iter().copied().filter(|id| doc.records[id].kind == RecordKind::Group).map(Some))
        .collect();
    let names = ["a", "b", "c", "d"];
    let place = |rng: &mut Rng, moving: Option<RecordId>| {
        // Not under itself or anything below it.
        let free: Vec<Option<RecordId>> = holders
            .iter()
            .copied()
            .filter(|holder| match (holder, moving) {
                (Some(holder), Some(moving)) => {
                    *holder != moving && !doc.ancestors(*holder).any(|above| above.id == moving)
                }
                _ => true,
            })
            .collect();
        let parent = *rng.pick(&free);
        let siblings = doc.children(parent);
        let after = (rng.below(3) > 0 && !siblings.is_empty()).then(|| *rng.pick(siblings));
        (parent, after)
    };
    let fresh = |rng: &mut Rng, next_id: &mut u128| {
        *next_id += 1;
        let (parent, after) = place(rng, None);
        let kind = if rng.below(3) == 0 { RecordKind::Group } else { wall() };
        Op::Insert {
            id: r(*next_id),
            parent,
            after,
            kind,
            name: Some((*rng.pick(&names)).into()),
            fields: Default::default(),
            note: None,
        }
    };
    if live.is_empty() {
        return fresh(rng, next_id);
    }
    let id = *rng.pick(&live);
    match rng.below(14) {
        0..=1 => fresh(rng, next_id),
        2..=5 => Op::SetField {
            id,
            field: (*rng.pick(&["w", "h"])).into(),
            value: (rng.below(5) > 0).then(|| src(&format!("{}m", 1 + rng.below(9)))),
        },
        6..=7 => Op::SetName { id, name: (rng.below(5) > 0).then(|| (*rng.pick(&names)).into()) },
        8 => Op::SetNote { id, note: (rng.below(4) > 0).then(|| format!("n{}", rng.below(9))) },
        9..=10 => {
            let (parent, after) = place(rng, Some(id));
            Op::Move { id, parent, after }
        }
        11..=12 => Op::Delete { id },
        _ => match dead.is_empty() {
            true => Op::Delete { id },
            false => Op::Restore { id: *rng.pick(&dead) },
        },
    }
}

/// Something that happens to a replica's connection between two edits: nothing, a push that is lost on the way out (the
/// change is then "sent"), a push whose answer is lost, a full sync, a restart.
fn weather(rng: &mut Rng, a: &mut Peer, hub: &mut MemoryHub) {
    match rng.below(8) {
        0..=2 => {}
        3 => {
            hub.inject("a", Fault::LostRequest);
            a.step(hub, None);
        }
        4 => {
            hub.inject("a", Fault::LostResponse);
            a.step(hub, None);
        }
        5 => {
            hub.heal();
            a.sync(hub);
        }
        6 => a.restart(),
        _ => {
            a.step(hub, None);
        }
    }
}

/// 10.3: "set, set, undo, undo returns to the start, as does insert, delete, undo, undo", and redo is the mirror image.
/// With nobody else writing, a stack of edits undone to the bottom shows the document of before, and redone to the top
/// the document of after, however the changes stood with the server meanwhile: unsent, sent and lost, sequenced and not
/// yet pulled, confirmed. Then everybody converges on it.
#[test]
fn a_stack_unwinds_and_rewinds_in_every_weather() {
    let mut rng = Rng(0x0123_4567_89AB_CDEF);
    for round in 0..400 {
        let mut hub = MemoryHub::new();
        // Somebody else made what there is, so the author's stack starts empty.
        let mut seed = Peer::new("seed", 0x5000);
        seed.edit(vec![
            group(1, None, None, "g"),
            insert(2, None, Some(1), "p"),
            insert(3, None, Some(2), "q"),
            insert(4, Some(1), None, "x"),
        ]);
        seed.sync(&mut hub);
        let mut a = Peer::new("a", 0xa000);
        a.sync(&mut hub);
        let start = visible(a.replica.optimistic());
        let mut next_id = 100;
        let edits = 1 + rng.below(6);
        let mut trace = Vec::new();
        for _ in 0..edits {
            let mut ops = Vec::new();
            // Each op is chosen against the document with the ones before it applied.
            let mut scratch = a.replica.optimistic().clone();
            for _ in 0..1 + rng.below(3) {
                let op = effective_op(&mut rng, &scratch, &mut next_id, &|_| true);
                scratch.apply(&plain_change(0xfff0 + ops.len() as u128, vec![op.clone()]));
                ops.push(op);
            }
            trace.push(format!("{ops:?}"));
            a.edit(ops);
            weather(&mut rng, &mut a, &mut hub);
        }
        let end = visible(a.replica.optimistic());
        assert_eq!(a.replica.state().undo.len(), edits);

        for step in 0..edits {
            let report = a.undo();
            assert!(report.is_some(), "round {round}: undo {step} of {edits}");
            assert!(report.unwrap().not_undone.is_empty(), "round {round}: nobody else wrote anything");
            weather(&mut rng, &mut a, &mut hub);
        }
        assert_eq!(visible(a.replica.optimistic()), start, "round {round}: undone to the bottom\n{}", trace.join("\n"));
        assert_eq!(a.undo(), None, "round {round}: nothing is left to undo");

        for step in 0..edits {
            let report = a.redo();
            assert!(report.is_some(), "round {round}: redo {step} of {edits}");
            assert!(report.unwrap().not_undone.is_empty(), "round {round}: nobody else wrote anything");
            weather(&mut rng, &mut a, &mut hub);
        }
        assert_eq!(visible(a.replica.optimistic()), end, "round {round}: redone to the top\n{}", trace.join("\n"));
        assert_eq!(a.redo(), None, "round {round}: nothing is left to redo");

        let mut peers = [a, Peer::new("b", 0xb000)];
        quiesce(&mut hub, &mut peers);
        assert_eq!(visible(peers[0].replica.confirmed()), end, "round {round}: confirmed\n{}", trace.join("\n"));
        assert_eq!(visible(peers[1].replica.confirmed()), end, "round {round}: the other replica");
        assert_converged(&hub, &peers);
    }
}

/// 10.7 case 6: "Undoing a change restores every slot no one else has written since, and nothing else." Here somebody
/// else writes, all the while, the fields and the note of one record that the undoing author never touches. Undone to the
/// bottom, everything of the author's is as it was at the start and everything of the other's is as they left it.
#[test]
fn undo_leaves_the_work_of_others_alone() {
    let mut rng = Rng(0xFEED_FACE_CAFE_F00D);
    for round in 0..300 {
        let mut hub = MemoryHub::new();
        let mut a = Peer::new("a", 0xa000);
        let mut b = Peer::new("b", 0xb000);
        a.edit(vec![
            group(1, None, None, "g"),
            insert(2, None, Some(1), "p"),
            insert(3, None, Some(2), "theirs"),
            insert(4, Some(1), None, "x"),
        ]);
        a.sync(&mut hub);
        b.sync(&mut hub);
        // What the author sees of their own: everything but record 3.
        let own = |doc: &Document| {
            let mut doc = doc.clone();
            let record = doc.records.get_mut(&r(3)).unwrap();
            record.fields.clear();
            record.note = None;
            visible(&doc)
        };
        let start = own(a.replica.optimistic());
        let mut next_id = 100;
        let edits = 1 + rng.below(5);
        let mut theirs: BTreeMap<&str, String> = BTreeMap::new();
        let mut foreign = |rng: &mut Rng, b: &mut Peer, hub: &mut MemoryHub| {
            if rng.below(2) == 0 {
                let key = *rng.pick(&["w", "h"]);
                let value = format!("{}cm", rng.below(90));
                b.edit(vec![set(3, key, &value)]);
                theirs.insert(key, value);
                if rng.below(2) == 0 {
                    hub.heal();
                    b.sync(hub);
                }
            }
        };
        for _ in 0..edits {
            let mut ops = Vec::new();
            let mut scratch = a.replica.optimistic().clone();
            for _ in 0..1 + rng.below(3) {
                let op = effective_op(&mut rng, &scratch, &mut next_id, &|id| id != r(3));
                scratch.apply(&plain_change(0xfff0 + ops.len() as u128, vec![op.clone()]));
                ops.push(op);
            }
            a.edit(ops);
            weather(&mut rng, &mut a, &mut hub);
            foreign(&mut rng, &mut b, &mut hub);
        }
        for _ in 0..edits {
            assert!(a.undo().is_some());
            weather(&mut rng, &mut a, &mut hub);
            foreign(&mut rng, &mut b, &mut hub);
        }
        let mut peers = [a, b];
        quiesce(&mut hub, &mut peers);
        let log = assert_converged(&hub, &peers);
        assert_eq!(own(&log.doc), start, "round {round}: the author's own work is undone");
        for (key, value) in &theirs {
            assert_eq!(field(&log.doc, 3, key).as_deref(), Some(value.as_str()), "round {round}: {key} of the other");
        }
        // Nobody wrote a slot the other wrote: no notice of an overwrite or of a guard that failed.
        for peer in &peers {
            for notice in peer.replica.notices() {
                let quiet = matches!(
                    notice,
                    Notice::Adjusted { how: Adjustment::Renamed(..) | Adjustment::AnchorMissing | Adjustment::OnTombstone | Adjustment::UnderDeleted, .. }
                        | Notice::DeletedUnseen { .. }
                );
                assert!(quiet, "round {round}: {} is told {notice:?}", peer.user);
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------------------------
// 10.6: notices, from the two definitions
// ------------------------------------------------------------------------------------------------------------------

/// "An op of `W` that lands on or under a tombstone whose flag was last *touched* by a `Delete` that `W`'s author had not
/// seen": the toucher and not the writer. B deletes a record. A, who has seen that, deletes it again and takes that back:
/// the flag's writer is B's delete once more, and its toucher is A's undo, which is a guarded `Delete` (10.3). B, who has
/// seen neither of A's changes, edits the record. By the writer B would be told nothing (it is B's own delete); by the
/// toucher both are told.
#[test]
fn deleted_unseen_reads_the_toucher_of_the_flag() {
    let mut hub = MemoryHub::new();
    let (mut a, mut b) = (Peer::new("a", 0xa1), Peer::new("b", 0xb1));
    a.edit(vec![insert(1, None, None, "x")]);
    a.sync(&mut hub);
    b.sync(&mut hub);
    b.edit(vec![del(1)]);
    b.sync(&mut hub);
    a.sync(&mut hub);
    a.edit(vec![del(1)]);
    a.sync(&mut hub);
    let undo = a.undo().unwrap().change.unwrap();
    a.sync(&mut hub);
    a.sync(&mut hub);
    // B has seen its own delete and nothing since.
    let edit = b.edit(vec![set(1, "w", "1m")]);
    b.sync(&mut hub);
    a.sync(&mut hub);
    b.sync(&mut hub);
    let peers = [a, b];
    let log = assert_converged(&hub, &peers);
    let flag = log.doc.records[&r(1)].by.live;
    assert!(log.doc.records[&r(1)].deleted);
    assert_eq!(flag.touched, undo, "the undo of the second delete touched the flag last");
    assert_ne!(flag.by, undo, "and handed the flag back to the first delete");
    let told = Notice::DeletedUnseen { delete: undo, edit, at: Loc { record: r(1), field: Some("w".into()), tokens: None } };
    for peer in &peers {
        assert!(peer.replica.notices().contains(&told), "{}: {:?}", peer.user, peer.replica.notices());
    }
}

/// The conflict table, "`Insert` or `Move` under a record another replica deleted: both, in either order:
/// `DeletedUnseen`", one level further down than the engineer's vectors: the insert goes under a child of the deleted
/// record, and the delete is of a grandparent.
#[test]
fn insert_under_a_descendant_of_a_deleted_record_tells_both_in_either_order() {
    for delete_first in [false, true] {
        let mut hub = MemoryHub::new();
        let (mut a, mut b) = (Peer::new("a", 0xa1), Peer::new("b", 0xb1));
        a.edit(vec![group(1, None, None, "g"), group(2, Some(1), None, "h"), group(3, Some(2), None, "k")]);
        a.sync(&mut hub);
        b.sync(&mut hub);
        let edit = a.edit(vec![insert(9, Some(3), None, "new")]);
        let delete = b.edit(vec![del(1)]);
        if delete_first {
            b.sync(&mut hub);
            a.sync(&mut hub);
        } else {
            a.sync(&mut hub);
            b.sync(&mut hub);
        }
        a.sync(&mut hub);
        b.sync(&mut hub);
        a.sync(&mut hub);
        let told = Notice::DeletedUnseen { delete, edit, at: Loc { record: r(9), field: None, tokens: None } };
        assert!(a.replica.notices().contains(&told), "delete first {delete_first}: a {:?}", a.replica.notices());
        assert!(b.replica.notices().contains(&told), "delete first {delete_first}: b {:?}", b.replica.notices());
    }
}

/// 10.6: "The author of change `D` had seen change `W` when `W` was sequenced at or before `D.base_seq`". A text import
/// carries the base of its export (10.4 step 5): a change the importing replica has long since pulled is still one the
/// author of the text had not seen. And one sequenced at exactly the base was seen.
#[test]
fn seen_is_at_or_before_the_base_and_nothing_later() {
    let mut hub = MemoryHub::new();
    let (mut a, mut b) = (Peer::new("a", 0xa1), Peer::new("b", 0xb1));
    a.edit(vec![insert(1, None, None, "x")]);
    a.sync(&mut hub);
    b.sync(&mut hub);
    let at_base = b.edit(vec![set(1, "w", "1m")]);
    b.sync(&mut hub);
    a.sync(&mut hub);
    let base = a.replica.state().head;
    assert_eq!(base, 2);
    let later = b.edit(vec![set(1, "h", "1m")]);
    b.sync(&mut hub);
    a.sync(&mut hub);
    assert_eq!(a.replica.state().head, 3);

    let import = a.replica.edit_based("import", vec![set(1, "w", "2m"), set(1, "h", "2m")], base);
    a.commit();
    a.sync(&mut hub);
    b.sync(&mut hub);
    let at = |key: &str| Loc { record: r(1), field: Some(key.into()), tokens: None };
    assert_eq!(a.replica.notices(), [Notice::Overwrote { change: import, op: 1, theirs: later }]);
    assert_eq!(b.replica.notices(), [Notice::Overwritten { mine: later, by: import, at: at("h") }]);
    let _ = at_base;
}

// ------------------------------------------------------------------------------------------------------------------
// 10.6: limits
// ------------------------------------------------------------------------------------------------------------------

/// How large a change can be and still be undone: the first count of small `SetField`s, and of `Delete`s, in one change
/// whose undo does nothing. There is none within the 2,000 ops a change may hold.
#[test]
fn the_largest_change_can_be_undone() {
    let refused = |count: usize, deletes: bool| {
        let mut a = Peer::local("a", 0xa1);
        for hundred in 0..20u128 {
            a.edit((1..=100).map(|n| insert(hundred * 100 + n, None, None, "")).collect());
        }
        let ops: Vec<Op> = match deletes {
            true => (1..=count as u128).map(del).collect(),
            false => (0..count).map(|k| set(1 + (k % 20) as u128, &format!("f{}", k / 20), "1m")).collect(),
        };
        let head = a.replica.state().head;
        a.edit(ops);
        assert_eq!(a.replica.state().head, head + 1, "one change");
        a.undo().unwrap().change.is_none()
    };
    for deletes in [false, true] {
        // The least count that is refused, by bisection: 1 is undone, 2,000 is not.
        let (mut good, mut bad) = (1, 2_000);
        if !refused(bad, deletes) {
            continue;
        }
        while bad - good > 1 {
            let middle = (good + bad) / 2;
            match refused(middle, deletes) {
                true => bad = middle,
                false => good = middle,
            }
        }
        panic!("deletes {deletes}: the smallest change whose undo is refused has {bad} ops");
    }
}

/// 10.6: "A change the server refuses for good (too large, or a `base_seq` beyond the server's head) is moved to
/// `local_refused`, reported, and the queue goes on without it." And 10.3: a held undo's "ops are then rebuilt from the
/// confirmed inverse". The confirmed inverse can be far larger than the change: here A's small change clears forty
/// fields that B, sequenced first, had filled with 60 KiB each, so the rebuilt undo is about 2.4 MiB, more than a push
/// may be. Whatever becomes of that undo, the edits A makes afterwards must still reach the server.
#[test]
fn an_undo_that_outgrows_a_push_does_not_stop_the_queue() {
    let mut hub = MemoryHub::new();
    let (mut a, mut b) = (Peer::new("a", 0xa1), Peer::new("b", 0xb1));
    a.edit(vec![insert(1, None, None, "x"), insert(2, None, Some(1), "y")]);
    a.sync(&mut hub);
    b.sync(&mut hub);
    let keys: Vec<String> = (0..40).map(|k| format!("k{k}")).collect();
    // B fills the fields, four to a change so that each is within 256 KiB.
    let big = "x".repeat(60 << 10);
    for four in keys.chunks(4) {
        b.edit(four.iter().map(|key| set(1, key, &big)).collect());
    }
    // A clears them, knowing nothing of that. The push is lost on the way, so the change counts as sent.
    a.edit(keys.iter().map(|key| reset(1, key)).collect());
    hub.inject("a", Fault::LostRequest);
    a.step(&mut hub, None);
    b.sync(&mut hub);
    // A takes it back: held, until the change is confirmed.
    let report = a.undo().unwrap();
    assert!(report.held);
    // And goes on working.
    let later = a.edit(vec![set(2, "w", "1m")]);
    hub.heal();
    for _ in 0..6 {
        a.sync(&mut hub);
        b.sync(&mut hub);
    }
    let sequenced: BTreeSet<ChangeId> = hub.log(DOC).unwrap().iter().map(|pulled| pulled.change.id).collect();
    let state = a.replica.state();
    let sizes: Vec<usize> = state.pending.iter().map(|pending| encode_change(&pending.change).len()).collect();
    assert!(
        sequenced.contains(&later),
        "an edit made after the undo never reaches the server: {} changes are pending, of {sizes:?} bytes, {} refused, next request {:?}",
        state.pending.len(),
        state.refused.len(),
        a.replica.next_request().map(|request| format!("{request:?}").chars().take(40).collect::<String>()),
    );
}

/// The server's half of the same: a change that is larger than a push may be is still a change that is too large, and is
/// refused, so that its sender can set it aside.
#[test]
fn the_hub_refuses_a_change_that_is_larger_than_a_push() {
    let mut hub = MemoryHub::new();
    hub.create(DOC, "t").unwrap();
    let huge = Change {
        base_hash: log_hash_start(DOC),
        ..plain_change(1, vec![Op::SetNote { id: r(1), note: Some("n".repeat(3 << 20)) }])
    };
    let small = Change { base_hash: log_hash_start(DOC), ..plain_change(2, vec![insert(1, None, None, "a")]) };
    let results = hub.push(DOC, &[huge, small]).unwrap();
    assert!(
        matches!(results.first(), Some(PushResult::Refused(_))),
        "a 3 MiB change is answered with {results:?}: its sender can never learn that it is refused"
    );
}

// ------------------------------------------------------------------------------------------------------------------
// 10.7 case 6 for the two slots the engineer's property leaves out: the name and the place
// ------------------------------------------------------------------------------------------------------------------

/// "Undoing a change restores every slot no one else has written since, and nothing else." One rename or one move of a
/// record, then changes by others that do anything at all except write that slot, then the undo. The name comes back
/// unless it is taken by now (then the record is suffixed, and that is recorded); the record goes back under its old
/// parent, behind its old predecessor if that is still there, unless that would make a cycle by now.
#[test]
fn undo_puts_back_a_name_or_a_place_that_nobody_else_wrote() {
    let mut rng = Rng(0xA5A5_5A5A_1234_8765);
    let (mut renames, mut moves) = (0, 0);
    for round in 0..4000 {
        let mut doc = Document::new(DOC);
        for n in 1..=6u128 {
            let ops: Vec<Op> = (0..1 + rng.below(4)).map(|_| random_op(&mut rng, n)).collect();
            doc.apply(&plain_change(n, ops));
        }
        let ids: Vec<RecordId> = doc.records.keys().copied().collect();
        if ids.is_empty() {
            continue;
        }
        let x = *rng.pick(&ids);
        let renaming = rng.below(2) == 0;
        let mine = if renaming {
            Op::SetName { id: x, name: (rng.below(5) > 0).then(|| (*rng.pick(&["a", "a_2", "b", "x", "q"])).into()) }
        } else {
            let parent = (rng.below(4) > 0).then(|| *rng.pick(&ids));
            Op::Move { id: x, parent, after: (rng.below(3) > 0).then(|| *rng.pick(&ids)) }
        };
        let slot = if renaming { SlotName::Name } else { SlotName::Place };
        let old = doc.records[&x].clone();
        let old_behind = doc.previous_sibling(x);
        let me = ChangeId(500);
        let applied = doc.apply(&plain_change(me.0, vec![mine.clone()]));
        if applied.adjusted.iter().any(|(_, how)| how.is_no_op()) {
            continue;
        }
        // The others: anything but a write of that slot of that record.
        for n in 600..600 + rng.below(4) as u128 {
            let ops: Vec<Op> = (0..1 + rng.below(3))
                .map(|_| random_op(&mut rng, 6))
                .filter(|op| op.target() != Some((x, slot.clone())))
                .collect();
            doc.apply(&plain_change(n, ops));
        }
        if doc.records[&x].slot(&slot).by != me {
            // Somebody's op forced a new name on it: the slot is theirs now.
            continue;
        }
        let before_undo = doc.clone();
        let undo = plain_change(700, applied.inverse.clone());
        let back = doc.apply(&undo);
        spec_check(&doc).unwrap();
        let at = undo.ops.iter().rposition(|op| op.target() == Some((x, slot.clone()))).unwrap();
        let said: Vec<&Adjustment> = back.adjusted.iter().filter(|(op, _)| *op == at).map(|(_, how)| how).collect();
        let what = format!("round {round}: {mine:?} undone by {:?}, which said {:?}", undo.ops, back.adjusted);
        assert!(!said.contains(&&Adjustment::GuardFailed), "{what}: nobody else wrote the slot");
        let record = &doc.records[&x];
        if renaming {
            renames += 1;
            let taken = old.name.as_ref().is_some_and(|name| {
                spec_live(&doc, x)
                    && doc.records.values().any(|other| {
                        other.id != x
                            && other.name.as_ref() == Some(name)
                            && spec_live(&doc, other.id)
                            && spec_scope(&doc, other.id) == spec_scope(&doc, x)
                    })
            });
            let forced = said.iter().any(|how| matches!(how, Adjustment::Renamed(id, _) if *id == x));
            if record.name == old.name {
                assert!(!taken && !forced, "{what}");
                assert_eq!(record.by.name.by, old.by.name.by, "{what}: the old writer comes back with the old name");
            } else {
                // Only a name that is taken by now may be withheld, and that is said.
                assert!(forced, "{what}: the name is {:?} and was {:?}", record.name, old.name);
                let rival = doc.records.values().any(|other| {
                    other.id != x
                        && other.name == old.name
                        && spec_live(&doc, other.id)
                        && spec_scope(&doc, other.id) == spec_scope(&doc, x)
                });
                assert!(rival, "{what}: {:?} was free", old.name);
            }
        } else {
            moves += 1;
            if said.contains(&&Adjustment::Cycle) {
                // The old parent stands under the record by now.
                let under = old.parent.is_some_and(|parent| {
                    parent == x || before_undo.ancestors(parent).any(|above| above.id == x)
                });
                assert!(under, "{what}: no cycle there");
                assert_eq!(record.parent, before_undo.records[&x].parent, "{what}");
                continue;
            }
            assert_eq!(record.parent, old.parent, "{what}");
            assert_eq!(record.by.place.by, old.by.place.by, "{what}: the old writer comes back with the old place");
            let siblings = doc.children(old.parent);
            let here = siblings.iter().position(|id| *id == x).unwrap();
            let anchor_there = old_behind.is_some_and(|behind| {
                behind != x && before_undo.records.get(&behind).is_some_and(|sibling| sibling.parent == old.parent)
            });
            match old_behind {
                None => assert_eq!(here, 0, "{what}: it was the first"),
                Some(behind) if anchor_there => assert_eq!(siblings[here - 1], behind, "{what}: behind {behind:?}"),
                Some(_) => assert_eq!(here, siblings.len() - 1, "{what}: its predecessor is gone, so last"),
            }
        }
    }
    assert!(renames > 300 && moves > 300, "{renames} renames and {moves} moves were tried");
}

/// The plain case of the limit above: select two thousand blocks, delete them, undo. One change of 2,000 `Delete`s is
/// about 100 KiB and well within the limits of 10.6; 10.3 says its undo is "a new change made of those guarded ops".
#[test]
fn deleting_two_thousand_records_can_be_undone() {
    let mut a = Peer::local("a", 0xa1);
    for hundred in 0..20u128 {
        a.edit((1..=100).map(|n| insert(hundred * 100 + n, None, None, "")).collect());
    }
    let live = |doc: &Document| doc.records.values().filter(|record| !record.deleted).count();
    assert_eq!(live(a.replica.optimistic()), 2_000);
    let head = a.replica.state().head;
    a.edit((1..=2_000).map(del).collect());
    let state = a.replica.state();
    let made = &state.log.last().unwrap().change;
    assert_eq!((state.head, made.ops.len()), (head + 1, 2_000), "one change");
    assert!(encode_change(made).len() <= MAX_CHANGE_BYTES);
    assert_eq!(live(a.replica.optimistic()), 0);

    let report = a.undo().unwrap();
    assert_eq!(
        live(a.replica.optimistic()),
        2_000,
        "undo after deleting 2,000 records brings none back: change {:?}, {} slots not undone",
        report.change,
        report.not_undone.len()
    );
}

/// The smaller sibling of the undo that outgrows a push: rebuilt from the confirmed inverse it is larger than a change
/// may be (five fields of 60 KiB) and smaller than a push. 10.6: such a change "is moved to `local_refused`, reported,
/// and the queue goes on without it".
#[test]
fn an_undo_that_outgrows_a_change_is_reported_and_the_queue_goes_on() {
    let mut hub = MemoryHub::new();
    let (mut a, mut b) = (Peer::new("a", 0xa1), Peer::new("b", 0xb1));
    a.edit(vec![insert(1, None, None, "x"), insert(2, None, Some(1), "y")]);
    a.sync(&mut hub);
    b.sync(&mut hub);
    let keys: Vec<String> = (0..5).map(|k| format!("k{k}")).collect();
    let big = "x".repeat(60 << 10);
    for two in keys.chunks(2) {
        b.edit(two.iter().map(|key| set(1, key, &big)).collect());
    }
    a.edit(keys.iter().map(|key| reset(1, key)).collect());
    hub.inject("a", Fault::LostRequest);
    a.step(&mut hub, None);
    b.sync(&mut hub);
    let report = a.undo().unwrap();
    assert!(report.held);
    let undo = report.change.unwrap();
    let later = a.edit(vec![set(2, "w", "1m")]);
    let mut peers = [a, b];
    quiesce(&mut hub, &mut peers);
    quiesce(&mut hub, &mut peers);
    let sequenced: BTreeSet<ChangeId> = hub.log(DOC).unwrap().iter().map(|pulled| pulled.change.id).collect();
    assert!(sequenced.contains(&later), "the queue goes on");
    let a = &peers[0];
    if !sequenced.contains(&undo) {
        let told = a.replica.notices().iter().any(|notice| matches!(notice, Notice::Refused { change, .. } if *change == undo));
        assert!(told, "the undo was dropped and nobody is told: {:?}", a.replica.notices().iter().map(|n| format!("{n:?}").chars().take(80).collect::<String>()).collect::<Vec<_>>());
        assert!(a.replica.refused().iter().any(|refused| refused.change.id == undo));
    }
    assert_converged(&hub, &peers);
}

// ------------------------------------------------------------------------------------------------------------------
// 10.7 cases 1, 2, 8 and 15 at once, with the op generator of this file
// ------------------------------------------------------------------------------------------------------------------

/// Three writers on ten shared record ids, with ops that are malformed, guarded at random and colliding in every way,
/// with undo and redo, lost and duplicated and late requests, and restarts. At rest: everybody holds the hub's fold,
/// which passes the oracle of this file, and a restart changes nothing.
#[test]
fn three_writers_with_malformed_ops_undo_and_faults_converge() {
    let mut rng = Rng(0x1357_9BDF_0246_8ACE);
    for round in 0..150 {
        let mut hub = MemoryHub::new();
        let mut peers = [Peer::new("a", 0xa000), Peer::new("b", 0xb000), Peer::new("c", 0xc000)];
        let names = ["a", "b", "c"];
        for _ in 0..40 {
            let who = rng.below(3);
            let peer = &mut peers[who];
            match rng.below(16) {
                0..=5 => {
                    let ops: Vec<Op> = (0..1 + rng.below(3)).map(|_| random_op(&mut rng, 12)).collect();
                    peer.edit(ops);
                }
                6..=7 => {
                    peer.undo();
                }
                8 => {
                    peer.redo();
                }
                9 => {
                    let fault = match rng.below(5) {
                        0 => Fault::LostRequest,
                        1 => Fault::LostResponse,
                        2 => Fault::Duplicate,
                        3 => Fault::Delay(1 + rng.below(4) as u64),
                        _ => Fault::Throttle { retry_after_ms: 10 },
                    };
                    hub.inject(names[who], fault);
                }
                10 => peer.restart(),
                11 => {
                    let kill = *rng.pick(&[Kill::BeforeCommit, Kill::BeforeSend, Kill::BeforeHandle, Kill::AfterHandle]);
                    peer.step(&mut hub, Some(kill));
                }
                12..=13 => {
                    peer.step(&mut hub, None);
                }
                _ => peer.sync(&mut hub),
            }
            if let Err(why) = spec_check(peer.replica.optimistic()).and(spec_check(peer.replica.confirmed())) {
                panic!("round {round}: {} holds a document that is not one: {why}", names[who]);
            }
        }
        quiesce(&mut hub, &mut peers);
        quiesce(&mut hub, &mut peers);
        let log = assert_converged(&hub, &peers);
        spec_check(&log.doc).unwrap();
        // The hub's log holds every change once.
        let ids: Vec<ChangeId> = hub.log(DOC).unwrap().iter().map(|pulled| pulled.change.id).collect();
        assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), ids.len(), "round {round}: a change is sequenced once");
        for peer in &mut peers {
            let before = (peer.confirmed(), peer.log_hash(), peer.replica.state().undo.clone());
            peer.restart();
            assert_eq!((peer.confirmed(), peer.log_hash(), peer.replica.state().undo.clone()), before, "round {round}");
        }
        assert_converged(&hub, &peers);
    }
}
