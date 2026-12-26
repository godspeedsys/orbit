//! 10.4, the merging text import: every case as a vector. They are also in `tests/vectors/import/`, from which
//! `the_stored_vectors_hold` runs them back as another implementation would.

mod doc_support;
mod lang_common;
mod lang_import_support;

use doc_support::{check_vectors, del, insert, mv, name, set, unname, vector_path};
use lang_common::catalog::catalog;
use lang_import_support::*;
use orbit_core::doc::encode::*;
use orbit_core::doc::*;
use orbit_core::expr::KindRef;
use orbit_core::ids::*;
use orbit_core::lang::{import_with, Imported, TextBase};
use serde_json::{json, Value};

/// A text without its header.
fn body(text: &str) -> &str {
    text.split_once("\n\n").map_or("", |(_, rest)| rest)
}

/// Ids in a stored text as short numbers.
fn short(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, tail)) = rest.split_once('@') {
        let id = (1..0x400)
            .map(RecordId)
            .find(|id| tail.starts_with(&id.spelled()[1..]));
        out.push_str(before);
        out.push('@');
        rest = tail;
        if let Some(id) = id {
            out.push_str(&format!("{:x}", id.0));
            rest = &tail[26..];
        }
    }
    out + rest
}

/// An op in a line.
fn said(op: &Op) -> String {
    let at = |p: &Option<RecordId>, a: &Option<RecordId>| {
        let under = p.map(|p| format!(" in {:x}", p.0)).unwrap_or_default();
        under + &a.map(|a| format!(" after {:x}", a.0)).unwrap_or_default()
    };
    match op {
        Op::Insert {
            id,
            parent,
            after,
            kind,
            name,
            fields,
            note,
        } => {
            let kind = match kind {
                RecordKind::Block(KindRef::Builtin(k)) => k.to_string(),
                RecordKind::Block(KindRef::Defined(d)) => format!("@{:x}", d.0),
                k => k.to_text(),
            };
            let name = name.as_ref().map(|n| format!(" {n}")).unwrap_or_default();
            let mut fields: String = fields
                .iter()
                .map(|(k, v)| format!(" {}={}", short(k), short(&v.0)))
                .collect();
            if let Some(n) = note {
                fields.push_str(&format!(" // {n}"));
            }
            format!(
                "insert {:x}{}: {kind}{name}{fields}",
                id.0,
                at(parent, after)
            )
        }
        Op::SetField { id, field, value } => {
            let value = value.as_ref().map(|v| format!("= {}", short(&v.0)));
            format!(
                "set {:x}.{} {}",
                id.0,
                short(field),
                value.unwrap_or("reset".into())
            )
        }
        Op::SetName { id, name } => format!("name {:x} {}", id.0, name.as_deref().unwrap_or("-")),
        Op::SetNote { id, note } => format!("note {:x} {}", id.0, note.as_deref().unwrap_or("-")),
        Op::Move { id, parent, after } => format!("move {:x}{}", id.0, at(parent, after)),
        Op::Delete { id } => format!("delete {:x}", id.0),
        other => panic!("an import makes no {other:?}"),
    }
}

fn place(l: &Loc) -> String {
    let field = l.field.as_ref().map(|f| format!(".{}", short(f)));
    format!("{:x}{}", l.record.0, field.unwrap_or_default())
}

struct Case {
    name: &'static str,
    /// The first text. Its records get the ids 1, 2, 3 and so on, by change 1.
    start: &'static str,
    /// What others do before the text comes back, as change 2.
    theirs: Vec<Op>,
    /// The edited text. New records get the ids from 100.
    text: &'static str,
    /// What comes out, an op to a line.
    ops: &'static [&'static str],
    /// `record.field by change` of what both have changed
    both: &'static [&'static str],
    left: &'static [&'static str],
    /// The text of the document afterwards, when it is another than the edited one.
    after: Option<&'static str>,
}

/// A case in which the text is up to date.
fn fresh(
    name: &'static str,
    start: &'static str,
    text: &'static str,
    ops: &'static [&'static str],
) -> Case {
    Case {
        name,
        start,
        theirs: vec![],
        text,
        ops,
        both: &[],
        left: &[],
        after: None,
    }
}

struct Run {
    log: Vec<Change>,
    base: TextBase,
    now: Document,
    text: String,
    out: Imported,
}

fn header(text: &str) -> String {
    format!("//! orbit doc={:032x}\n\n{text}", 0xd0c)
}

fn run(case: &Case) -> Run {
    let mut doc = Document::new(DocId(0xd0c));
    let empty = exported(&doc);
    let start = import_with(&doc, &empty, case.start, &mut Ids(1), catalog())
        .unwrap_or_else(|d| panic!("{}\n{d:#?}", case.name));
    let mut log = vec![change(0xc1, start.ops)];
    doc.apply(&log[0]);
    let base = exported(&doc);
    assert_eq!(
        body(&base.text),
        case.start,
        "{}: the start is canonical",
        case.name
    );
    if !case.theirs.is_empty() {
        log.push(change(0xc2, case.theirs.clone()));
        let done = doc.apply(&log[1]);
        let nothing = done.adjusted.iter().any(|(_, how)| how.is_no_op());
        assert!(!nothing, "{}: {:?}", case.name, done.adjusted);
    }
    let text = header(case.text);
    let out = import_with(&doc, &base, &text, &mut Ids(0x100), catalog())
        .unwrap_or_else(|d| panic!("{}\n{d:#?}", case.name));
    Run {
        log,
        base,
        now: doc,
        text,
        out,
    }
}

fn check(case: &Case) -> Run {
    let run = run(case);
    let name = case.name;
    let ops: Vec<String> = run.out.ops.iter().map(said).collect();
    assert_eq!(ops, case.ops, "{name}: the ops");
    let both = run
        .out
        .both_changed
        .iter()
        .map(|(l, c)| format!("{} by {:x}", place(l), c.0));
    assert_eq!(
        both.collect::<Vec<_>>(),
        case.both,
        "{name}: changed on both sides"
    );
    let left: Vec<String> = run.out.left_alone.iter().map(place).collect();
    assert_eq!(left, case.left, "{name}: left alone");
    assert_eq!(run.out.base_seq, 1, "{name}: what the author had seen");

    let mut after = run.now.clone();
    after.apply(&change(0xc3, run.out.ops.clone()));
    after.check().unwrap();
    let text = exported(&after).text;
    assert_eq!(
        body(&text),
        case.after.unwrap_or(case.text),
        "{name}: the document afterwards"
    );

    // "Importing the same text twice yields an empty second change."
    let again = import_with(&after, &run.out.base, &run.text, &mut Ids(0x200), catalog()).unwrap();
    assert!(again.ops.is_empty(), "{name}: {:?}", again.ops);
    assert_eq!(again.base.idmap, run.out.base.idmap, "{name}");
    run
}

fn vector(case: &Case, run: &Run) -> Value {
    let text = |bytes: Vec<u8>| serde_json::from_slice::<Value>(&bytes).unwrap();
    let ids = |ids: &[RecordId]| {
        ids.iter()
            .map(|id| json!(format!("{:032x}", id.0)))
            .collect::<Vec<_>>()
    };
    let field = |l: &Loc| l.field.as_ref().map(|f| f.to_string());
    let both = |(l, c): &(Loc, ChangeId)| {
        json!([
            format!("{:032x}", l.record.0),
            field(l),
            format!("{:032x}", c.0)
        ])
    };
    let left = |l: &Loc| json!([format!("{:032x}", l.record.0), field(l)]);
    let out = &run.out;
    json!({
        "name": case.name,
        "changes": run.log.iter().map(|c| text(encode_change(c))).collect::<Vec<_>>(),
        "base": { "seq": run.base.seq, "text": run.base.text, "ids": ids(&run.base.idmap) },
        "text": run.text,
        "first_id": format!("{:032x}", 0x100),
        "ops": text(encode_ops(&out.ops)),
        "both_changed": out.both_changed.iter().map(both).collect::<Vec<_>>(),
        "left_alone": out.left_alone.iter().map(left).collect::<Vec<_>>(),
        "new_base": { "seq": out.base.seq, "ids": ids(&out.base.idmap) },
    })
}

/// Every step of 10.4 with a text that nobody else has written into, and case 5 of 10.7.
fn plain_cases() -> Vec<Case> {
    vec![
        fresh(
            "the same text",
            "wall a { height: 3m }\nwall b\n",
            "wall a { height: 3m }\nwall b\n",
            &[],
        ),
        fresh(
            "a field is written, one reset and one added",
            "wall a { height: 3m, size: 1m }\nwall b\n",
            "wall a { height: 4m }\nwall b { size: 2m }\n",
            &["set 1.height = 4m", "set 1.size reset", "set 2.size = 2m"],
        ),
        fresh(
            "a spelling of a length is kept",
            "wall a { height: 3m }\n",
            "wall a { height: 12'-6\" }\n",
            &["set 1.height = 12'-6\""],
        ),
        fresh(
            "a statement is added between two",
            "wall a\nwall b\n",
            "wall a\nbox x { size: 1m }\nwall b\n",
            &["insert 100 after 1: box x size=1m"],
        ),
        fresh(
            "a statement is taken out",
            "wall a\nwall b\nwall c\n",
            "wall a\nwall c\n",
            &["delete 2"],
        ),
        fresh(
            "a group is taken out with all that is in it",
            "group g {\n  wall a\n  wall b\n}\n\nwall c\n",
            "wall c\n",
            &["delete 1"],
        ),
        fresh(
            "a group is taken out and one of its members kept",
            "group g {\n  wall a\n  wall b\n}\n\nwall c\n",
            "wall b\nwall c\n",
            &["delete 1", "move 3"],
        ),
        fresh(
            "two siblings change places",
            "wall a\nwall b\n",
            "wall b\nwall a\n",
            &["move 1 after 2"],
        ),
        fresh(
            "the last sibling comes first",
            "wall a\nwall b\nwall c\nwall d\n",
            "wall d\nwall a\nwall b\nwall c\n",
            &["move 4"],
        ),
        fresh(
            "unnamed siblings change places",
            "wall { size: 1m }\nwall { size: 2m }\nwall { size: 3m }\n",
            "wall { size: 2m }\nwall { size: 3m }\nwall { size: 1m }\n",
            &["move 1 after 3"],
        ),
        fresh(
            "a rename touches no field that mentions the block",
            "wall a\nbox x on a.top { size: a.height * 2 }\n",
            "wall b\nbox x on b.top { size: b.height * 2 }\n",
            &["name 1 b"],
        ),
        fresh(
            "a renamed group keeps its children",
            "group g {\n  wall a\n  wall b { size: 1m }\n}\n\nbox x on g.a.top\n",
            "group h {\n  wall a\n  wall b { size: 1m }\n}\n\nbox x on h.a.top\n",
            &["name 1 h"],
        ),
        fresh(
            "a renamed definition keeps its uses",
            "define d {\n  param w: length = 1m\n  box b { size: w }\n}\n\nd one { w: 2m }\n",
            "define e {\n  param w: length = 1m\n  box b { size: w }\n}\n\ne one { w: 2m }\n",
            &["name 1 e"],
        ),
        fresh(
            "a renamed parameter keeps the arguments",
            "define d {\n  param w: length = 1m\n  box b { size: w }\n}\n\nd one { w: 2m }\n",
            "define d {\n  param v: length = 1m\n  box b { size: v }\n}\n\nd one { v: 2m }\n",
            &["name 2 v"],
        ),
        fresh(
            "an unnamed block gets a name",
            "wall a\nwall { size: 1m }\n",
            "wall a\nwall b { size: 1m }\n",
            &["name 2 b"],
        ),
        fresh(
            "a block loses its name",
            "wall a\nwall b { size: 1m }\n",
            "wall a\nwall { size: 1m }\n",
            &["name 2 -"],
        ),
        fresh(
            "two names are rotated with what they name",
            "wall a { size: 1m }\nbox b { size: 2m }\n",
            "wall b { size: 1m }\nbox a { size: 2m }\n",
            &["name 1 -", "name 2 -", "name 1 b", "name 2 a"],
        ),
        fresh(
            "a changed kind is another block",
            "wall w1 { size: 1m }\nwall z\n",
            "box w1 { size: 1m }\nwall z\n",
            &["delete 1", "insert 100: box w1 size=1m"],
        ),
        fresh(
            "a block is wrapped in a loop",
            "wall a\nwall b { size: 1m }\n",
            "wall a\n\nfor i in 0..3 {\n  wall b { size: 1m }\n}\n",
            &["insert 100 after 1: for in=0..3 var=i", "move 2 in 100"],
        ),
        fresh(
            "a block is wrapped in an `if` and changed",
            "wall a\nwall b { size: 1m }\n",
            "wall a\n\nif true {\n  wall b { size: 2m }\n}\n",
            &[
                "insert 100 after 1: if cond=true",
                "move 2 in 100",
                "set 2.size = 2m",
            ],
        ),
        fresh(
            "a loop is taken away from round its body",
            "for i in 0..3 {\n  wall b { size: 1m }\n}\n",
            "wall b { size: 1m }\n",
            &["delete 1", "move 2"],
        ),
        fresh(
            "a block moves to another group",
            "group g {\n  wall a { size: 1m }\n  wall b\n}\n\ngroup h {\n  wall c\n}\n",
            "group g {\n  wall b\n}\n\ngroup h {\n  wall c\n  wall a { size: 1m }\n}\n",
            &["move 2 in 4 after 5"],
        ),
        fresh(
            "an unnamed block moves to another group",
            "group g {\n  wall { size: 1m }\n  wall b\n}\n\ngroup h {\n  wall c\n}\n",
            "group g {\n  wall b\n}\n\ngroup h {\n  wall c\n  wall { size: 1m }\n}\n",
            &["move 2 in 4 after 5"],
        ),
        fresh(
            "a body of a loop is edited",
            "for i in 0..3 {\n  let x = i * 1m\n  wall at x\n}\n",
            "for i in 0..3 {\n  let x = i * 2m\n  wall at x + 1m\n  box at x\n}\n",
            &[
                "insert 100 in 1 after 3: box at=@2",
                "set 2.value = @1 * 2m",
                "set 3.at = @2 + 1m",
            ],
        ),
        fresh(
            "a loop variable is renamed",
            "for i in 0..3 {\n  wall at i * 1m\n}\n",
            "for k in 0..3 {\n  wall at k * 1m\n}\n",
            &["set 1.var = k"],
        ),
        fresh(
            "helpers of one name in two loops",
            "for i in 0..3 {\n  let x = i * 1m\n}\n\nfor i in 0..4 {\n  let x = i * 1m\n}\n",
            "for i in 0..3 {\n  let x = i * 1m\n}\n\nfor i in 0..4 {\n  let x = i * 5m\n}\n",
            &["set 4.value = @3 * 5m"],
        ),
        fresh(
            "an `else` is added and a block put into it",
            "if true {\n  wall a\n  wall b\n}\n",
            "if true {\n  wall a\n} else {\n  wall b\n}\n",
            &["insert 100 in 1 after 2: else", "move 3 in 100"],
        ),
        fresh(
            "one more of several equal blocks",
            "wall { size: 1m }\nwall { size: 1m }\n",
            "wall { size: 1m }\nwall { size: 1m }\nwall { size: 1m }\n",
            &["insert 100 after 2: wall size=1m"],
        ),
        fresh(
            "a comment is written, one changed and one taken away",
            "wall a\n\n// old\nwall b\n\n// gone\nwall c\n",
            "// new\nwall a\n\n// other\nwall b\nwall c\n",
            &["note 1 new", "note 2 other", "note 3 -"],
        ),
        fresh(
            "a name that the printer made up becomes the block's own",
            "wall { size: 1m }\nwall a\n",
            "wall { size: 1m }\nwall a\nbox x on a.top\n",
            &["insert 100 after 2: box x on=@2.top"],
        ),
        fresh(
            "a reference to a new block",
            "wall a on c.top\n",
            "wall a on b.top\nbox b\n",
            &["insert 100 after 1: box b", "set 1.on = @100.top"],
        ),
        fresh(
            "all of 10.4 step 5 in its order",
            "wall a\nwall b\nwall c { size: 1m }\nwall { size: 7m }\n",
            "wall c { size: 2m }\nwall b\nbox x\n\n// seven\nwall d { size: 7m }\n",
            &[
                "delete 1",
                "insert 100 after 3: box x",
                "move 2 after 3",
                "name 4 d",
                "set 3.size = 2m",
                "note 4 seven",
            ],
        ),
        Case {
            after: Some("wall a { size: 1m }\nwall a_2 { size: 2m }\n"),
            ..fresh(
                "one name twice",
                "wall a { size: 1m }\n",
                "wall a { size: 1m }\nwall a { size: 2m }\n",
                &["insert 100 after 1: wall a size=2m"],
            )
        },
    ]
}

/// The three-way merge: `theirs` came after the text was exported.
fn stale_cases() -> Vec<Case> {
    let stale = |name, start, theirs, text, ops, both, left, after| Case {
        name,
        start,
        theirs,
        text,
        ops,
        both,
        left,
        after: Some(after),
    };
    let ab = "wall a { height: 3m }\nwall b\n";
    let groups = "group g {\n  wall a\n}\n\ngroup h {\n  wall b\n}\n";
    vec![
        stale(
            "10.7 case 4: one field, changed on both sides",
            "wall shell { thickness: 1m }\n",
            vec![set(1, "thickness", "2m")],
            "wall shell { thickness: 3m }\n",
            &["set 1.thickness = 3m"],
            &["1.thickness by c2"],
            &[],
            "wall shell { thickness: 3m }\n",
        ),
        stale(
            "the same value on both sides",
            ab,
            vec![set(1, "height", "4m")],
            "wall a { height: 4m }\nwall b\n",
            &["set 1.height = 4m"],
            &[],
            &[],
            "wall a { height: 4m }\nwall b\n",
        ),
        stale(
            "a field that the text did not touch is left alone",
            ab,
            vec![set(1, "height", "4m")],
            "wall a { height: 3m }\nwall b { size: 1m }\n",
            &["set 2.size = 1m"],
            &[],
            &["1.height"],
            "wall a { height: 4m }\nwall b { size: 1m }\n",
        ),
        stale(
            "a block that the text never saw is not deleted",
            ab,
            vec![insert(9, None, Some(1), "new")],
            "wall b\n",
            &["delete 1"],
            &[],
            &[],
            "wall new\nwall b\n",
        ),
        stale(
            "a new block goes behind the one that the text has before it",
            ab,
            vec![insert(9, None, Some(2), "new")],
            "wall a { height: 3m }\nwall b\nbox x\n",
            &["insert 100 after 2: box x"],
            &[],
            &[],
            "wall a { height: 3m }\nwall b\nbox x\nwall new\n",
        ),
        stale(
            "a deleted block that others have edited",
            ab,
            vec![set(1, "height", "4m")],
            "wall b\n",
            &["delete 1"],
            &["1.height by c2"],
            &[],
            "wall b\n",
        ),
        stale(
            "a deleted group into which others have put a block",
            "group g {\n  wall a\n}\n\nwall b\n",
            vec![insert(9, Some(1), Some(2), "new")],
            "wall b\n",
            &["delete 1"],
            &["9 by c2"],
            &[],
            "wall b\n",
        ),
        stale(
            "a deleted group out of which others have taken a block",
            "group g {\n  wall a\n}\n\nwall b\n",
            vec![mv(2, None, Some(3))],
            "wall b\n",
            &["delete 1"],
            &["2 by c2"],
            &[],
            "wall b\nwall a\n",
        ),
        stale(
            "a deleted group into which others have put a block of the text",
            "group g {\n  wall a\n}\n\nwall b\n",
            vec![mv(3, Some(1), Some(2))],
            "wall b\n",
            &["delete 1", "move 3"],
            &["3 by c2"],
            &[],
            "wall b\n",
        ),
        stale(
            "an edited block that others have deleted",
            ab,
            vec![del(1)],
            "wall a { height: 5m }\nwall b\n",
            &["set 1.height = 5m"],
            &["1.height by c2"],
            &[],
            "wall b\n",
        ),
        stale(
            "an untouched block that others have deleted",
            ab,
            vec![del(1)],
            "wall a { height: 3m }\nwall b { size: 1m }\n",
            &["set 2.size = 1m"],
            &[],
            &["1"],
            "wall b { size: 1m }\n",
        ),
        stale(
            "a block renamed on both sides",
            ab,
            vec![name(1, "theirs")],
            "wall mine { height: 3m }\nwall b\n",
            &["name 1 mine"],
            &["1 by c2"],
            &[],
            "wall mine { height: 3m }\nwall b\n",
        ),
        stale(
            "a block that others have renamed is found and left alone",
            ab,
            vec![name(1, "theirs")],
            "wall a { height: 4m }\nwall b\n",
            &["set 1.height = 4m"],
            &[],
            &["1"],
            "wall theirs { height: 4m }\nwall b\n",
        ),
        stale(
            "a name that others have given to another block",
            ab,
            vec![insert(9, None, Some(2), "x")],
            "wall a { height: 3m }\nwall x\n",
            &["name 2 x"],
            &["2 by c2"],
            &[],
            "wall a { height: 3m }\nwall x_2\nwall x\n",
        ),
        stale(
            "a name that others have taken away",
            ab,
            vec![unname(2)],
            "wall a { height: 4m }\nwall b\n",
            &["set 1.height = 4m"],
            &[],
            &["2"],
            "wall a { height: 4m }\nwall\n",
        ),
        stale(
            "a block moved by others is left where it is",
            groups,
            vec![mv(2, Some(3), Some(4))],
            "group g {\n  wall a { size: 1m }\n}\n\ngroup h {\n  wall b\n}\n",
            &["set 2.size = 1m"],
            &[],
            &["2"],
            "group g {}\n\ngroup h {\n  wall b\n  wall a { size: 1m }\n}\n",
        ),
        stale(
            "a block moved on both sides",
            groups,
            vec![mv(2, Some(3), Some(4))],
            "wall a\ngroup g {}\n\ngroup h {\n  wall b\n}\n",
            &["move 2"],
            &["2 by c2"],
            &[],
            "wall a\ngroup g {}\n\ngroup h {\n  wall b\n}\n",
        ),
        stale(
            "two groups that each side puts into the other",
            "group g {}\ngroup h {}\n",
            vec![mv(1, Some(2), None)],
            "group g {\n  group h {}\n}\n",
            &["move 2 in 1"],
            &["2 by c2"],
            &["1"],
            "group h {\n  group g {}\n}\n",
        ),
        stale(
            "a block put into a group that others have deleted",
            groups,
            vec![del(3)],
            "group g {}\n\ngroup h {\n  wall b\n  wall a\n}\n",
            &["move 2 in 3 after 4"],
            &["2 by c2"],
            &["3"],
            "group g {}\n",
        ),
        stale(
            "a rename by others does not make a field look edited",
            "wall a\nbox x on a.top\n",
            vec![name(1, "theirs")],
            "wall a\nbox x on a.top { size: 1m }\n",
            &["set 2.size = 1m"],
            &[],
            &["1"],
            "wall theirs\nbox x on theirs.top { size: 1m }\n",
        ),
    ]
}

#[test]
fn an_import_makes_the_smallest_change() {
    plain_cases().iter().for_each(|case| drop(check(case)));
}

#[test]
fn an_import_against_a_stale_base_is_a_merge() {
    stale_cases().iter().for_each(|case| drop(check(case)));
}

#[test]
fn the_vectors_are_those_that_are_stored() {
    let of = |cases: Vec<Case>| cases.iter().map(|case| vector(case, &run(case))).collect();
    check_vectors("import/edits.json", of(plain_cases()));
    check_vectors("import/merges.json", of(stale_cases()));
}

fn number(text: &Value) -> u128 {
    u128::from_str_radix(text.as_str().unwrap(), 16).unwrap()
}

/// From the files alone.
#[test]
fn the_stored_vectors_hold() {
    let mut count = 0;
    for file in ["import/edits.json", "import/merges.json"] {
        let text = std::fs::read_to_string(vector_path(file)).unwrap();
        for v in serde_json::from_str::<Vec<Value>>(&text).unwrap() {
            let name = &v["name"];
            let mut doc = Document::new(DocId(0xd0c));
            for c in v["changes"].as_array().unwrap() {
                doc.apply(&decode_change(c.to_string().as_bytes()).unwrap());
            }
            let ids = |v: &Value| {
                v.as_array()
                    .unwrap()
                    .iter()
                    .map(number)
                    .map(RecordId)
                    .collect::<Vec<_>>()
            };
            let base = TextBase {
                path: "model.oil".into(),
                text: v["base"]["text"].as_str().unwrap().into(),
                idmap: ids(&v["base"]["ids"]),
                seq: v["base"]["seq"].as_u64().unwrap(),
            };
            let mut fresh = Ids(number(&v["first_id"]));
            let out = import_with(
                &doc,
                &base,
                v["text"].as_str().unwrap(),
                &mut fresh,
                catalog(),
            )
            .unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&encode_ops(&out.ops)).unwrap(),
                v["ops"],
                "{name}"
            );
            assert_eq!(out.base.idmap, ids(&v["new_base"]["ids"]), "{name}");
            assert_eq!(
                out.base.seq,
                v["new_base"]["seq"].as_u64().unwrap(),
                "{name}"
            );
            // Every entry: the record, the field or `null`, and of the first list the change.
            let entry = |l: &Loc| {
                let field = l.field.as_ref().map(|f| f.to_string());
                vec![json!(format!("{:032x}", l.record.0)), json!(field)]
            };
            let both = out.both_changed.iter().map(|(l, by)| {
                let mut all = entry(l);
                all.push(json!(format!("{:032x}", by.0)));
                Value::from(all)
            });
            assert_eq!(Value::from_iter(both), v["both_changed"], "{name}");
            let left = out.left_alone.iter().map(entry);
            assert_eq!(Value::from_iter(left), v["left_alone"], "{name}");
            count += 1;
        }
    }
    assert_eq!(count, plain_cases().len() + stale_cases().len());
}
