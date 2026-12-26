//! What a document can hold and its text cannot say plainly: unreadable text in the places where the grammar wants a word,
//! statements deeper than the parser reads, and kinds that are no words. The first reads back as it is; the others are left
//! out and reported, so that the text always reads back as the records of its id map.

mod doc_support;
mod lang_common;
mod lang_import_support;

use doc_support::{group, insert, insert_kind, r, set, with_fields, DOC};
use lang_common::catalog::catalog;
use lang_import_support::{edit, exported, imported};
use orbit_core::diag::codes;
use orbit_core::doc::*;
use orbit_core::expr::KindRef;
use orbit_core::ids::*;
use orbit_core::lang::{bare_with, print_with};

fn of(ops: Vec<Op>) -> Document {
    let mut doc = Document::new(DOC);
    let done = edit(&mut doc, ops);
    assert!(
        !done.adjusted.iter().any(|(_, how)| how.is_no_op()),
        "{:?}",
        done.adjusted
    );
    doc
}

fn field(doc: &Document, record: RecordId, key: &str) -> Option<String> {
    let field = doc.records[&record].fields.get(key)?;
    field.value.as_ref().map(|v| v.0.to_string())
}

#[test]
fn unreadable_text_where_a_word_belongs_reads_back() {
    let block = |k: &str| RecordKind::Block(KindRef::Builtin(k.into()));
    let bad = ["1 +", "a b", "", "a\"b", "p\nq", "\\", "if", "3m"];
    let cases: [(&str, RecordKind, &[(&str, &str)]); 4] = [
        ("args", RecordKind::Let, &[("value", "1m")]),
        ("var", RecordKind::For, &[("in", "0..3")]),
        ("class", RecordKind::Define, &[]),
        ("host", RecordKind::Define, &[("class", "door")]),
    ];
    for (key, kind, others) in cases {
        for text in bad {
            let one = with_fields(insert_kind(1, None, None, kind.clone(), "x"), others);
            let doc = of(vec![
                one,
                set(1, key, text),
                insert_kind(2, None, Some(1), block("wall"), "w"),
            ]);
            let base = exported(&doc);
            assert_eq!(base.idmap, [r(1), r(2)], "{key} {text:?}\n{}", base.text);
            let read = bare_with("m.oil", &base.text, catalog());
            let there = read.doc.children(None)[0];
            assert_eq!(
                field(&read.doc, there, key).as_deref(),
                Some(text),
                "{key}\n{}",
                base.text
            );
            assert_eq!(
                imported(&doc, &base, &(base.text.clone() + "\n")).ops,
                [],
                "{key} {text:?}"
            );
        }
    }
}

/// `depth` groups in each other, with a wall in the innermost.
fn nested(depth: u128) -> Document {
    let mut ops: Vec<Op> = (1..=depth)
        .map(|i| group(i, (i > 1).then(|| i - 1), None, ""))
        .collect();
    ops.push(insert(depth + 1, Some(depth), None, "deep"));
    of(ops)
}

#[test]
fn what_stands_too_deep_is_left_out_and_reported() {
    let shown = |doc: &Document| {
        let out = print_with(doc, "m.oil", catalog());
        let told: Vec<_> = out
            .diags
            .iter()
            .map(|d| (d.code, d.at.as_ref().unwrap().record))
            .collect();
        (out.base.idmap.len() as u128, told)
    };
    let (all, told) = shown(&nested(40));
    assert_eq!((all, told), (41, vec![]));

    // The first depth at which something is missing: from there on it is always as many statements that are shown.
    let limit = (41..80)
        .find(|n| shown(&nested(*n)).0 < n + 1)
        .expect("there is a limit");
    for depth in [limit, limit + 1, limit + 20] {
        let doc = nested(depth);
        let (count, told) = shown(&doc);
        assert_eq!(count, shown(&nested(limit)).0, "{depth}");
        assert_eq!(
            told,
            [(codes::E_DEPTH, r(count + 1))],
            "the outermost says it for all, at {depth}"
        );
        // The rest is a document that can be edited, and what is not shown is not touched.
        let base = exported(&doc);
        let read = bare_with("m.oil", &base.text, catalog());
        assert!(
            read.diags.iter().all(|d| d.code != codes::E_DEPTH),
            "{:?}",
            read.diags
        );
        let out = imported(&doc, &base, &(base.text.clone() + "wall new\n"));
        assert!(matches!(&out.ops[..], [Op::Insert { .. }]), "{:?}", out.ops);
    }
}

#[test]
fn a_kind_that_is_no_word_is_left_out_and_reported() {
    for kind in ["let", "a", "group", "if", "not"] {
        let odd = insert_kind(
            2,
            None,
            Some(1),
            RecordKind::Block(KindRef::Builtin(kind.into())),
            "odd",
        );
        let inner = insert(3, Some(2), None, "inner");
        let doc = of(vec![
            insert(1, None, None, "w"),
            odd,
            inner,
            insert(4, None, Some(2), "z"),
        ]);
        let out = print_with(&doc, "m.oil", catalog());
        let read = bare_with("m.oil", &out.base.text, catalog());
        assert_eq!(
            read.doc.records.len(),
            out.base.idmap.len(),
            "{kind}\n{}",
            out.base.text
        );
        if out.base.idmap.contains(&r(2)) {
            // `a` is a word like any other.
            assert_eq!(kind, "a");
            continue;
        }
        assert_eq!(out.base.idmap, [r(1), r(4)], "{kind}\n{}", out.base.text);
        let told: Vec<_> = out
            .diags
            .iter()
            .map(|d| (d.code, d.at.as_ref().unwrap().record))
            .collect();
        assert_eq!(told, [(codes::E_KIND_UNKNOWN, r(2))], "{kind}");
        assert!(imported(&doc, &out.base, &(out.base.text.clone() + "\n"))
            .ops
            .is_empty());
    }
}
