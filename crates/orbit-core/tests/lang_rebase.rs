//! The row that `--base` rebuilds (10.4, step 2): "its id map is rebuilt by matching that text against a fresh export of
//! the current document by resolved content, and a node that matches more than one record is refused by name".
//!
//! What is right is known here, for each test exports a text, keeps its row, lets others go on, and asks for the row again.

mod doc_support;
mod lang_common;
mod lang_import_support;

use std::collections::BTreeSet;

use doc_support::{
    check_vectors, del, insert, insert_kind, mv, name, set, unname, vector_path, with_fields,
};
use lang_common::catalog::catalog;
use lang_import_support::*;
use orbit_core::diag::{codes, Diag};
use orbit_core::doc::encode::{decode_change, encode_change};
use orbit_core::doc::*;
use orbit_core::expr::KindRef;
use orbit_core::ids::*;
use orbit_core::lang::{import_with, parse, rebase_with, TextBase};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use serde_json::{json, Value};

/// A document with the records 1, 2, 3 and so on in the order of the text, and its export.
fn from(text: &str) -> (Document, TextBase) {
    let mut doc = Document::new(DocId(0xd0c));
    let first = import_with(&doc, &exported(&doc), text, &mut Ids(1), catalog());
    let first = first.unwrap_or_else(|d| panic!("{text}\n{d:#?}"));
    edit(&mut doc, first.ops);
    let base = exported(&doc);
    (doc, base)
}

/// A text, what others did to its document since, and the numbers of its records; none where it is refused.
struct Case {
    name: &'static str,
    start: &'static str,
    theirs: Vec<Op>,
    row: Option<&'static [u128]>,
}

/// Every one of these histories leaves something by which each statement is known, or two records that are as good.
fn cases() -> Vec<Case> {
    let hung = |id: u128, face: &str, width: &str| {
        let kind = RecordKind::Block(KindRef::Builtin("box".into()));
        let host = format!("{}.{face}", RecordId(1).spelled());
        with_fields(
            insert_kind(id, None, Some(1), kind, ""),
            &[("on", &host), ("width", width)],
        )
    };
    let wall = |id: u128, name: &str, height: &str| {
        with_fields(insert(id, None, None, name), &[("height", height)])
    };
    let twice = "wall { size: 1m }\nwall { size: 1m }\nbox z\n";
    let hosted = "wall shell\nbox on shell.south { width: 1m }\n";
    let all: Vec<(&'static str, &'static str, Vec<Op>, Option<&'static [u128]>)> = vec![
        // Names that others gave, one mentioning the next and one mentioned before it stands there.
        (
            "a chain of renames",
            "box g\nwall a on g { height: 1m }\nbox b on a.top\n",
            vec![name(1, "x"), name(2, "y"), name(3, "z")],
            Some(&[1, 2, 3]),
        ),
        (
            "a rename that is mentioned further up",
            "wall a { height: h }\nlet h = 3m\nwall z\n",
            vec![name(1, "x"), name(2, "y")],
            Some(&[1, 2, 3]),
        ),
        (
            "two that mention each other",
            "wall a { height: b.height }\nwall b { width: a.width }\n",
            vec![name(1, "x"), name(2, "y")],
            Some(&[1, 2]),
        ),
        (
            "a renamed definition",
            "define hung in wall {\n  param w: Length = 1m\n}\nhung h1 { w: 2m }\nhung h2 { w: 3m }\n",
            vec![name(1, "sash"), name(3, "x")],
            Some(&[1, 2, 3, 4]),
        ),
        (
            "a renamed group and what is in it",
            "group g {\n  wall a { height: 1m }\n}\nbox b on g.a { size: 1m }\n",
            vec![name(1, "x"), name(2, "y"), name(3, "z")],
            Some(&[1, 2, 3]),
        ),
        // A name and a value.
        (
            "the only wall, renamed and edited",
            "box g\nwall a on g { height: 1m }\n",
            vec![name(2, "x"), set(2, "height", "2m")],
            Some(&[1, 2]),
        ),
        (
            "nothing left of it",
            "wall a { height: 1m }\nbox z\n",
            vec![name(1, "x"), set(1, "height", "2m")],
            None,
        ),
        (
            "two walls with one content, one of them renamed",
            "wall a { height: 1m }\nwall b { height: 1m }\n",
            vec![name(1, "x")],
            Some(&[1, 2]),
        ),
        (
            "two walls with one content, both renamed",
            "wall a { height: 1m }\nwall b { height: 1m }\n",
            vec![name(1, "x"), name(2, "y")],
            None,
        ),
        // Names that went to another record.
        (
            "the name went to a new wall",
            "wall a { height: 1m }\nbox z\n",
            vec![name(1, "x"), wall(9, "a", "2m")],
            None,
        ),
        (
            "deleted, and the name went to a new wall",
            "wall a { height: 1m }\nbox z\n",
            vec![del(1), wall(9, "a", "2m")],
            None,
        ),
        (
            "two names changed places",
            "wall a { height: 1m }\nwall b { height: 2m }\n",
            vec![name(1, "x"), name(2, "a"), name(1, "b")],
            None,
        ),
        (
            "a named block that was only edited",
            "wall a { height: 1m }\nwall b { height: 2m }\n",
            vec![set(1, "height", "5m"), wall(9, "n", "6m")],
            Some(&[1, 2]),
        ),
        // Deleted ones.
        (
            "a host and one of what it hosts",
            "wall shell\nbox on shell.south\nbox on shell.north\n",
            vec![del(1), del(3)],
            Some(&[1, 2, 3]),
        ),
        (
            "a deleted group",
            "group g {\n  wall a { height: 1m }\n  wall { size: 2m }\n}\nbox b on g.a\n",
            vec![del(1), name(2, "x")],
            Some(&[1, 2, 3, 4]),
        ),
        (
            "moved, renamed and deleted",
            "group g {\n  wall a { height: 1m }\n}\nbox z\n",
            vec![mv(2, None, None), name(2, "x"), del(2)],
            Some(&[1, 2, 3]),
        ),
        (
            "edited and then deleted, with a new one there",
            hosted,
            vec![set(2, "width", "3m"), del(2), hung(9, "north", "2m")],
            Some(&[1, 2]),
        ),
        (
            "edited, with one there that was deleted before",
            hosted,
            vec![hung(9, "north", "7m"), del(9), set(2, "width", "3m")],
            Some(&[1, 2]),
        ),
        (
            "both have as much of it",
            hosted,
            vec![set(2, "width", "3m"), del(2), hung(9, "south", "2m")],
            None,
        ),
        (
            "two without names, both edited",
            "wall shell\nbox on shell.south { width: 1m }\nbox on shell.north { width: 1m }\n",
            vec![set(2, "width", "3m"), set(3, "width", "4m")],
            Some(&[1, 2, 3]),
        ),
        (
            "two without names, both edited beyond recognition",
            "wall shell\nbox { height: 1m }\nbox { height: 2m }\n",
            vec![set(2, "height", "3m"), set(3, "height", "4m")],
            None,
        ),
        // Statements that say the same.
        ("the first of two", twice, vec![del(1)], Some(&[1, 2, 3])),
        ("the second of two", twice, vec![del(2)], Some(&[1, 2, 3])),
        ("both", twice, vec![del(1), del(2)], Some(&[1, 2, 3])),
        ("one of two got a name", twice, vec![name(1, "x")], Some(&[1, 2, 3])),
        ("one of two was edited", twice, vec![set(1, "size", "2m")], None),
        (
            "a third",
            twice,
            vec![with_fields(insert(9, None, None, ""), &[("size", "1m")])],
            None,
        ),
        (
            "a third with a name",
            twice,
            vec![with_fields(insert(9, None, None, "x"), &[("size", "1m")])],
            None,
        ),
    ];
    all.into_iter()
        .map(|(name, start, theirs, row)| Case {
            name,
            start,
            theirs,
            row,
        })
        .collect()
}

fn list(ids: &[RecordId]) -> Vec<Value> {
    ids.iter()
        .map(|id| json!(format!("{:032x}", id.0)))
        .collect()
}

fn step(change: &Change) -> Value {
    serde_json::from_slice(&encode_change(change)).unwrap()
}

/// The history of a case, and what becomes of its text, as a vector.
fn checked(case: &Case) -> Value {
    let Case {
        name,
        start,
        theirs,
        row: want,
    } = case;
    let mut doc = Document::new(DocId(0xd0c));
    let first = import_with(&doc, &exported(&doc), start, &mut Ids(1), catalog()).unwrap();
    let mut log = vec![change(0xc1, first.ops)];
    doc.apply(&log[0]);
    let row = exported(&doc);
    for (n, op) in theirs.iter().enumerate() {
        log.push(change(0xc2 + n as u128, vec![op.clone()]));
        let done = doc.apply(&log[n + 1]);
        let nothing = done.adjusted.iter().any(|(_, how)| how.is_no_op());
        assert!(!nothing, "{name}: {:?}", done.adjusted);
        doc.check().unwrap();
    }
    let changes: Vec<Value> = log.iter().map(step).collect();
    let found = rebase_with(&doc, &row.text, "model.oil", catalog());
    let mut out = json!({ "name": name, "changes": changes, "text": row.text });
    match (found, want) {
        (Ok(found), Some(want)) => {
            let want: Vec<RecordId> = want.iter().copied().map(RecordId).collect();
            assert_eq!(found.idmap, want, "{name}");
            assert_eq!((found.seq, &found.text), (0, &row.text), "{name}");
            out["ids"] = list(&want).into();
        }
        (Err(d), None) => {
            assert!(
                !d.is_empty() && d.iter().all(|d| d.code == codes::E_IMPORT_BASE),
                "{name}: {d:#?}"
            );
            out["refused"] = codes::E_IMPORT_BASE.into();
        }
        (Ok(found), None) => panic!("{name}: not refused, but {:x?}", found.idmap),
        (Err(d), Some(_)) => panic!("{name}: {d:#?}"),
    }
    out
}

#[test]
fn each_history_gives_the_row_or_a_refusal() {
    check_vectors("import/rebase.json", cases().iter().map(checked).collect());
}

/// What an import refuses, with the codes and the lines of the text that the diagnostics are at; line 0 is the file.
#[test]
fn what_an_import_refuses() {
    let (_, base) = from("wall a { height: 1m }\nbox b on a.top\n");
    let mut other = base.clone();
    other.idmap.reverse();
    let edited = |from: &str, to: &str| {
        assert_eq!(base.text.matches(from).count(), 1, "{from}");
        base.text.replace(from, to)
    };
    let cases = [
        (
            "a value that does not parse",
            &base,
            edited("1m", "1m +"),
            vec![("E-PARSE", 3)],
        ),
        (
            "a brace that is not closed",
            &base,
            edited("1m }", "1m"),
            vec![("E-PARSE", 3)],
        ),
        (
            "a statement in the body of a wall",
            &base,
            edited("height: 1m", "box c {}"),
            vec![("E-NEST", 3)],
        ),
        (
            "a text of another document",
            &base,
            edited("0d0c", "0bad"),
            vec![("E-IMPORT-BASE", 0)],
        ),
        (
            "a row that does not fit",
            &other,
            edited("1m", "2m"),
            vec![("E-IMPORT-BASE", 0)],
        ),
    ];
    let mut out = Vec::new();
    for (name, row, text, want) in cases {
        let mut doc = Document::new(DocId(0xd0c));
        let start = "wall a { height: 1m }\nbox b on a.top\n";
        let first = import_with(&doc, &exported(&doc), start, &mut Ids(1), catalog()).unwrap();
        let first = change(0xc1, first.ops);
        doc.apply(&first);
        let found = import_with(&doc, row, &text, &mut Ids(0x100), catalog()).unwrap_err();
        let (_, map, _) = parse(&text);
        let line = |d: &Diag| match &d.at {
            Some(at) if at.record != RecordId::NIL => map.locate(at).map_or(0, |s| s.line),
            _ => 0,
        };
        let found: Vec<(&str, u32)> = found.iter().map(|d| (d.code, line(d))).collect();
        assert_eq!(found, want, "{name}");
        out.push(json!({
            "name": name,
            "changes": [step(&first)],
            "base": { "text": row.text, "ids": list(&row.idmap), "seq": row.seq },
            "text": text,
            "refused": want.iter().map(|(code, line)| json!([code, line])).collect::<Vec<_>>(),
        }));
    }
    check_vectors("import/refusals.json", out);
}

/// From the files alone, as another implementation would.
#[test]
fn the_stored_refusals_and_rows_hold() {
    let number = |v: &Value| u128::from_str_radix(v.as_str().unwrap(), 16).unwrap();
    let ids = |v: &Value| -> Vec<RecordId> {
        let all = v.as_array().unwrap().iter();
        all.map(number).map(RecordId).collect()
    };
    let read = |file: &str| {
        let text = std::fs::read_to_string(vector_path(file)).unwrap();
        let all: Vec<Value> = serde_json::from_str(&text).unwrap();
        let with_doc = all.into_iter().map(|v| {
            let mut doc = Document::new(DocId(0xd0c));
            for c in v["changes"].as_array().unwrap() {
                doc.apply(&decode_change(c.to_string().as_bytes()).unwrap());
            }
            (doc, v)
        });
        with_doc.collect::<Vec<_>>()
    };
    let rows = read("import/rebase.json");
    assert_eq!(rows.len(), cases().len());
    for (doc, v) in rows {
        let found = rebase_with(&doc, v["text"].as_str().unwrap(), "model.oil", catalog());
        match found {
            Ok(row) => assert_eq!(row.idmap, ids(&v["ids"]), "{}", v["name"]),
            Err(d) => assert_eq!(json!(d[0].code), v["refused"], "{}", v["name"]),
        }
    }
    let refusals = read("import/refusals.json");
    assert_eq!(refusals.len(), 5);
    for (doc, v) in refusals {
        let base = TextBase {
            path: "model.oil".into(),
            text: v["base"]["text"].as_str().unwrap().into(),
            idmap: ids(&v["base"]["ids"]),
            seq: v["base"]["seq"].as_u64().unwrap(),
        };
        let text = v["text"].as_str().unwrap();
        let d = import_with(&doc, &base, text, &mut Ids(0x100), catalog()).unwrap_err();
        let found: Vec<&str> = d.iter().map(|d| d.code).collect();
        let want = v["refused"].as_array().unwrap().iter();
        let want: Vec<&str> = want.map(|r| r[0].as_str().unwrap()).collect();
        assert_eq!(found, want, "{}", v["name"]);
    }
}

/// The search must not take the square of a long text, also when others have been everywhere.
#[test]
fn a_long_base_text_is_found_in_time() {
    let line = |i: u32| match i % 3 {
        0 => format!("wall w{i} {{ height: {}m, size: {i}m }}\n", i % 7 + 1),
        1 => format!("box on w{}.top {{ size: {i}m }}\n", i - 1),
        _ => format!("box b{i} on w{}.top {{ size: {i}m }}\n", i - 2),
    };
    let (mut doc, row) = from(&(0..1500).map(line).collect::<String>());
    let ops = (1..=1500u128).filter_map(|id| match id % 9 {
        1 => Some(name(id, &format!("n{id}"))),
        2 | 3 => Some(set(id, "size", "9999m")),
        4 => Some(set(id, "height", "99m")),
        5 => Some(del(id)),
        _ => None,
    });
    let ops = ops.collect();
    edit(&mut doc, ops);
    let start = std::time::Instant::now();
    let found = rebase_with(&doc, &row.text, "model.oil", catalog());
    assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
    println!("{:?}", start.elapsed());
    assert_eq!(found.unwrap().idmap, row.idmap);
}

/// Of statements that fall with another only that one is refused.
#[test]
fn a_refusal_names_the_statement_that_is_to_blame() {
    let (mut doc, row) = from("wall a { height: 1m }\nbox b on a.top\nbox { size: a.height }\n");
    edit(
        &mut doc,
        vec![name(1, "x"), set(1, "height", "2m"), name(2, "y")],
    );
    let d = rebase_with(&doc, &row.text, "model.oil", catalog()).unwrap_err();
    assert_eq!(d.len(), 1, "{d:#?}");
    assert!(d[0].message.starts_with("`wall a`"), "{}", d[0].message);
}

const START: &str = "\
level g at 0
let h = 3m
wall a on g { height: h }
wall b on g { height: 2m }
window in a.south { width: 1m }
window in a.north { width: 1m }
group k {
  wall c on b.top { height: h * 2 }
  box on c.top { size: (1m, 1m, 1m) }
}
for i in 0..3 {
  box d on g at (i * 1m, 0m) { size: (1m, 1m, h) }
}
box e on k.c { size: (2m, 2m, 2m) }
";

/// The blocks of `START`, and the numbers of two that others make.
fn theirs() -> impl Strategy<Value = Op> {
    let block = prop::sample::select(vec![1u128, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 20, 21]);
    let size = prop::sample::select(vec!["1m", "2m", "7m", "8m"]);
    let key = prop::sample::select(vec!["height", "width", "size"]);
    let names = prop::sample::select(vec!["a", "b", "c", "e", "n", "m"]);
    let body = prop::option::weighted(0.4, Just(7u128));
    let host = prop::sample::select(vec![1u128, 3, 4]);
    prop_oneof![
        3 => (block.clone(), key, size.clone()).prop_map(|(i, k, v)| set(i, k, v)),
        3 => (block.clone(), names.clone()).prop_map(|(i, n)| name(i, n)),
        1 => block.clone().prop_map(unname),
        2 => (block.clone(), body.clone(), prop::option::of(block.clone())).prop_map(|(i, p, a)| mv(i, p, a)),
        3 => block.clone().prop_map(del),
        3 => (20u128..22, body, prop::option::of(block), prop::option::of(names), host, size, any::<bool>()).prop_map(
            |(i, p, a, n, host, size, wall)| {
                let word = if wall { "wall" } else { "window" };
                let kind = RecordKind::Block(KindRef::Builtin(word.into()));
                let face = format!("{}{}", RecordId(host).spelled(), if wall { "" } else { ".south" });
                let own = if wall { [("on", &*face), ("height", size)] } else { [("in", &*face), ("width", size)] };
                with_fields(insert_kind(i, p, a, kind, n.unwrap_or("")), &own)
            }
        ),
    ]
}

/// The row that comes back is the one that was lost, or the text is refused. A statement can be taken for another record in
/// two cases, in which nothing in the document tells them apart: that record says all that the statement does, or it
/// has the name of the statement and no less of its content than the true one has now, which has lost the name.
fn row_or_refusal(later: Vec<Op>) -> Result<(), TestCaseError> {
    let (mut now, row) = from(START);
    let then = now.clone();
    for op in &later {
        edit(&mut now, vec![op.clone()]);
    }
    let Ok(found) = rebase_with(&now, &row.text, "model.oil", catalog()) else {
        return Ok(());
    };
    prop_assert_eq!(found.idmap.len(), row.idmap.len());
    let says = |doc: &Document, id: &RecordId| {
        let fields = doc.records[id].fields.iter();
        let fields = fields.filter_map(|(k, f)| Some((k.clone(), f.value.clone()?)));
        fields.collect::<Vec<_>>()
    };
    let name = |doc: &Document, id: &RecordId| doc.records[id].name.clone();
    for (id, was) in found.idmap.iter().zip(&row.idmap).filter(|(a, b)| a != b) {
        let own = says(&then, was);
        let shares = |id| says(&now, id).iter().filter(|f| own.contains(f)).count();
        let named = name(&now, id) == name(&then, was) && name(&now, was) != name(&then, was);
        prop_assert_eq!(&now.records[id].kind, &then.records[was].kind);
        prop_assert!(
            own.iter().all(|f| says(&now, id).contains(f))
                || named && name(&then, was).is_some() && shares(id) >= shares(was),
            "{:x} for {:x}\n{:#?}",
            id.0,
            was.0,
            Shown(now)
        );
    }
    let once: BTreeSet<&RecordId> = found.idmap.iter().collect();
    prop_assert_eq!(once.len(), row.idmap.len());
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 400, rng_seed: RngSeed::Fixed(104), failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn a_lost_row_comes_back_or_is_refused(later in prop::collection::vec(theirs(), 1..5)) {
        row_or_refusal(later)?;
    }

    /// Whatever a document holds and whatever became of it, nothing falls over, and an import against the row of a text
    /// that nobody has edited changes nothing but names that the printer made up.
    #[test]
    fn any_document_takes_its_old_text(doc in document(), later in ops(0..5)) {
        let row = exported(&doc.0);
        let mut now = doc.0.clone();
        later.into_iter().for_each(|op| {
            edit(&mut now, vec![op]);
        });
        if let Ok(found) = rebase_with(&now, &row.text, "model.oil", catalog()) {
            prop_assert_eq!(found.idmap.len(), row.idmap.len());
            let out = import_with(&now, &found, &row.text, &mut Ids(FRESH), catalog()).unwrap();
            // "Apart from the `SetName` of synthesised names" (14).
            let named = |op: &Op| matches!(op, Op::SetName { id, name: Some(_) } if now.records[id].name.is_none());
            prop_assert!(out.ops.iter().all(named), "{:#?}\n{:#?}", out.ops, Shown(now));
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 50000, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    #[ignore = "a long run"]
    fn a_lost_row_comes_back_or_is_refused_at_length(later in prop::collection::vec(theirs(), 1..8)) {
        row_or_refusal(later)?;
    }
}

/// Histories of `START` for which long runs once found a wrong row. Each gives the true row or is refused, except two.
/// Those are a known limit: the row names a block that its author never saw. In the first a new block has the name of the
/// statement and as much of its content as the true one, in the second a deleted one says all that the statement does.
#[test]
fn what_long_runs_have_found() {
    let on = RecordId(1).spelled();
    let south = format!("{}.south", RecordId(3).spelled());
    let wall = |parent: Option<u128>, called: &str, height: &str| {
        with_fields(
            insert(20, parent, None, called),
            &[("height", height), ("on", &on)],
        )
    };
    let window = || {
        let mut op = with_fields(
            insert(20, None, None, ""),
            &[("in", &south), ("width", "1m")],
        );
        if let Op::Insert { kind, .. } = &mut op {
            *kind = RecordKind::Block(KindRef::Builtin("window".into()));
        }
        op
    };
    let histories = [
        vec![name(9, "e"), mv(12, Some(7), None), set(12, "height", "1m")],
        vec![
            del(8),
            wall(Some(7), "c", "1m"),
            unname(8),
            set(8, "height", "1m"),
        ],
        vec![
            name(8, "a"),
            set(8, "height", "1m"),
            wall(Some(7), "c", "1m"),
            mv(8, None, None),
        ],
        vec![name(4, "a"), wall(None, "b", "7m"), set(4, "height", "7m")],
        vec![
            del(4),
            name(4, "c"),
            set(4, "width", "1m"),
            wall(None, "b", "7m"),
        ],
        vec![set(5, "width", "2m"), window(), set(20, "size", "1m")],
        vec![
            mv(4, Some(7), None),
            set(8, "height", "1m"),
            wall(None, "c", "1m"),
            del(7),
        ],
        vec![
            set(8, "height", "1m"),
            del(7),
            name(4, "c"),
            wall(None, "", "2m"),
        ],
        vec![
            name(4, "a"),
            set(4, "height", "7m"),
            wall(None, "", "2m"),
            set(20, "width", "1m"),
            del(20),
        ],
    ];
    let mut wrong = Vec::new();
    for (at, later) in histories.into_iter().enumerate() {
        let (mut now, row) = from(START);
        for op in later {
            edit(&mut now, vec![op]);
        }
        match rebase_with(&now, &row.text, "model.oil", catalog()) {
            Ok(found) if found.idmap != row.idmap => {
                let pairs = found.idmap.iter().zip(&row.idmap).filter(|(a, b)| a != b);
                wrong.push((at, pairs.map(|(a, b)| (a.0, b.0)).collect::<Vec<_>>()));
            }
            _ => {}
        }
    }
    assert_eq!(wrong, [(3, vec![(20, 4)]), (8, vec![(20, 4)])]);
}
