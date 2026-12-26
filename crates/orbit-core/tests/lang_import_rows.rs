//! 10.4 beyond single merges: what is refused, a base row over several imports, `--base` and `--replace`, the models, and
//! imports among replicas that share a hub, with the notices of 10.6.

mod doc_support;
mod lang_common;
mod lang_import_support;
mod sync_support;

use std::collections::BTreeSet;
use std::time::Instant;

use doc_support::{del, group, insert, insert_kind, mv, name, r, set, wall, with_fields, DOC};
use lang_common::catalog::catalog;
use lang_common::{doc::canon, model, MODELS};
use lang_import_support::{edit, exported, imported, try_import, Ids as Fresh};
use orbit_core::diag::{codes, Diag};
use orbit_core::doc::*;
use orbit_core::expr::KindRef;
use orbit_core::ids::*;
use orbit_core::lang::{import, import_with, parse, rebase, rebase_with, Imported, TextBase};
use orbit_core::sync::{MemoryHub, Notice};
use proptest::prelude::*;
use sync_support::*;

fn body(text: &str) -> &str {
    text.split_once("\n\n").map_or("", |(_, rest)| rest)
}

/// A document of a text, its records numbered from 1.
fn from(text: &str) -> Document {
    let mut doc = Document::new(DOC);
    let base = exported(&doc);
    let out = import_with(&doc, &base, text, &mut Fresh(1), catalog()).unwrap();
    edit(&mut doc, out.ops);
    doc
}

fn codes_of(d: &[Diag]) -> Vec<&'static str> {
    d.iter().map(|d| d.code).collect()
}

fn refused(out: Result<Imported, Vec<Diag>>) -> Vec<Diag> {
    out.expect_err("it is refused")
}

// ---- What is refused ----

/// 10.4 step 1: "A syntax error stops here: nothing is imported, the diagnostics are reported". When the statement parses
/// again it is still the record that it was, for the row has not changed.
#[test]
fn a_statement_stops_parsing_and_later_parses_again() {
    let mut doc = from("wall a { height: 3m }\nwall b on a.top\n");
    let base = exported(&doc);
    let broken = base
        .text
        .replace("height: 3m", "height: 3m +")
        .replace("wall b", "wall c");
    let diags = refused(try_import(&doc, &base, &broken));
    assert!(diags.iter().all(|d| d.code.starts_with("E-")), "{diags:?}");
    // They say where, by the map of the text.
    let (_, map, _) = parse(&broken);
    assert_eq!(map.locate(diags[0].at.as_ref().unwrap()).unwrap().line, 3);

    let whole = broken.replace("3m +", "3m + 1m");
    let out = imported(&doc, &base, &whole);
    assert_eq!(out.ops, [name(2, "c"), set(1, "height", "3m + 1m")]);
    edit(&mut doc, out.ops);
    assert_eq!(exported(&doc).text, whole);
}

#[test]
fn every_statement_that_does_not_parse_is_reported_and_nothing_imported() {
    let doc = from("wall a\nwall b\n");
    let base = exported(&doc);
    for (text, lines) in [
        ("wall a\nwall b\nwall c {\n", vec![3]),
        ("wall a {{ }}\nwall b\n", vec![1]),
        ("let = 3m\nwall a\nlet x =\nwall b\n", vec![1, 3]),
        (
            "wall a {\n  wall w\n  param p: length\n}\nwall b\n",
            vec![2, 3],
        ),
    ] {
        let (_, map, all) = parse(text);
        let diags = refused(try_import(&doc, &base, text));
        assert_eq!(diags.len(), all.len(), "{text}");
        let at = diags
            .iter()
            .map(|d| map.locate(d.at.as_ref().unwrap()).unwrap().line);
        assert_eq!(
            at.collect::<BTreeSet<_>>(),
            lines.into_iter().collect(),
            "{text}"
        );
    }
}

/// A document can hold what the grammar refuses, for `apply` knows only what may stand where. The text of it can still be
/// edited.
#[test]
fn a_mistake_that_the_document_itself_has_is_no_obstacle() {
    let mut doc = Document::new(DOC);
    // A `param` belongs into a definition.
    let param = with_fields(
        insert_kind(1, None, None, RecordKind::Param, "p"),
        &[("type", "length")],
    );
    edit(&mut doc, vec![param, insert(2, None, Some(1), "w")]);
    let base = exported(&doc);
    let (_, _, there) = parse(&base.text);

    let out = imported(
        &doc,
        &base,
        &base.text.replace("wall w", "wall w { size: 1m }"),
    );
    assert_eq!(out.ops, [set(2, "size", "1m")]);
    let again = base.text.clone() + "wall {{\n";
    let diags = refused(try_import(&doc, &base, &again));
    let (_, _, all) = parse(&again);
    assert_eq!(
        diags.len(),
        all.len() - there.len(),
        "only what is new: {diags:?}"
    );
}

#[test]
fn a_text_of_another_document_is_refused() {
    let doc = from("wall a\n");
    let base = exported(&doc);
    let other = base.text.replace("0d0c", "0bad");
    let diags = refused(try_import(&doc, &base, &other));
    assert_eq!(codes_of(&diags), [codes::E_IMPORT_BASE]);
    assert!(diags[0].message.contains("0bad"), "{}", diags[0].message);
    // Without the line it is a text like any other.
    assert!(imported(&doc, &base, body(&base.text)).ops.is_empty());
}

#[test]
fn a_row_that_does_not_fit_its_text_is_refused() {
    let doc = from("wall a\nbox b\n");
    let base = exported(&doc);
    let swapped = vec![base.idmap[1], base.idmap[0]];
    for idmap in [
        vec![],
        vec![base.idmap[0]],
        swapped,
        vec![r(1), RecordId::NIL],
        vec![r(1), r(1)],
    ] {
        let broken = TextBase {
            idmap,
            ..base.clone()
        };
        let diags = refused(try_import(&doc, &broken, &base.text));
        assert_eq!(codes_of(&diags), [codes::E_IMPORT_BASE]);
    }
}

// ---- Names and ids ----

/// 2.4: "importing that text gives the record the name through an ordinary `SetName`".
#[test]
fn a_name_that_the_printer_made_up_is_set() {
    let mut doc = Document::new(DOC);
    let on = with_fields(
        insert(2, None, Some(1), "b"),
        &[("on", &format!("{}.top", r(1).spelled()))],
    );
    edit(&mut doc, vec![insert(1, None, None, ""), on]);
    let base = exported(&doc);
    assert_eq!(body(&base.text), "wall wall_1\nwall b on wall_1.top\n");
    let out = imported(&doc, &base, &base.text);
    assert_eq!(out.ops, [name(1, "wall_1")]);
    assert!(out.both_changed.is_empty() && out.left_alone.is_empty());
}

#[test]
fn a_record_written_with_an_id_keeps_it_when_it_is_free() {
    let mut doc = from("wall a\nwall gone\n");
    edit(&mut doc, vec![del(2)]);
    let base = exported(&doc);
    let (free, taken) = (r(0x77).spelled(), r(2).spelled());
    let text = format!("wall a\ndefine {free} {{}}\n{free}\ndefine {taken} {{}}\n{taken}\n");
    let out = imported(&doc, &base, &text);
    edit(&mut doc, out.ops.clone());
    let kind = |id: u128| doc.records[&r(id)].kind.clone();
    assert_eq!(kind(0x77), RecordKind::Define);
    assert_eq!(kind(2), wall());
    // The second definition got another id, and what is of its kind follows it.
    let other = out.ops.iter().find_map(|op| match op {
        Op::Insert {
            id,
            kind: RecordKind::Define,
            ..
        } if *id != r(0x77) => Some(*id),
        _ => None,
    });
    let uses = |d: RecordId| {
        let kind = RecordKind::Block(KindRef::Defined(d));
        doc.records.values().filter(|r| r.kind == kind).count()
    };
    assert_eq!((uses(r(0x77)), uses(other.unwrap()), uses(r(2))), (1, 1, 0));
}

/// The ids of new records come from the source, but never one that is in use.
#[test]
fn no_new_record_takes_the_id_of_another() {
    let doc = from("wall a\nwall b\n");
    let base = exported(&doc);
    let text = base.text.clone() + "box c\nbox d\n";
    let out = import_with(&doc, &base, &text, &mut Fresh(0), catalog()).unwrap();
    let new = out.ops.iter().map(|op| match op {
        Op::Insert { id, .. } => id.0,
        op => panic!("{op:?}"),
    });
    assert_eq!(new.collect::<Vec<_>>(), [3, 4]);
    // Nor one that the text itself gives to a statement further down.
    let text = format!(
        "{}box c\n{} x\ndefine {} {{}}\n",
        base.text,
        r(3).spelled(),
        r(3).spelled()
    );
    let out = import_with(&doc, &base, &text, &mut Fresh(0), catalog()).unwrap();
    let ids: BTreeSet<_> = out.base.idmap.iter().collect();
    assert_eq!(ids.len(), 5);
    assert_eq!(out.base.idmap.last(), Some(&r(3)));
}

/// The plain functions use the kinds of the program itself.
#[test]
fn the_short_forms_read_the_same() {
    let doc = from("wall a\nwall b\n");
    let base = exported(&doc);
    let out = import(&doc, &base, "wall b\nwall a\n", &mut Fresh(9)).unwrap();
    assert_eq!(out.ops, [mv(1, None, Some(2))]);
    assert_eq!(
        rebase(&doc, &base.text, "model.oil").unwrap().idmap,
        base.idmap
    );
}

// ---- A row over several imports ----

/// 10.7 case 5: "importing `T1` and then `T2` yields, the second time, exactly the difference between them".
#[test]
fn two_imports_one_after_the_other() {
    let mut doc = from("wall a\nwall b\n");
    let base = exported(&doc);
    let one = imported(&doc, &base, "wall a { size: 1m }\nwall b\nbox x\n");
    edit(&mut doc, one.ops);
    let two = imported(
        &doc,
        &one.base,
        "wall a { size: 1m }\nbox x\nwall b { size: 2m }\n",
    );
    let x = *one.base.idmap.last().unwrap();
    assert_eq!(two.ops, [mv(2, None, Some(x.0)), set(2, "size", "2m")]);
}

/// What was left alone stays so at the next import, and the next notices are still about the time of the export.
#[test]
fn a_row_stays_stale_until_the_text_says_what_the_document_does() {
    let mut doc = from("wall a { height: 1m }\nwall b\n");
    let base = exported(&doc);
    edit(&mut doc, vec![set(1, "height", "2m")]);
    let one = imported(&doc, &base, "wall a { height: 1m }\nwall b { size: 1m }\n");
    assert_eq!((one.left_alone.len(), one.base.seq), (1, 1));
    edit(&mut doc, one.ops);
    let two = imported(
        &doc,
        &one.base,
        "wall a { height: 1m }\nwall b { size: 2m }\n",
    );
    assert_eq!(
        (two.ops, two.left_alone.len(), two.base_seq),
        (vec![set(2, "size", "2m")], 1, 1)
    );
    // An export at last shows it.
    let base = exported(&doc);
    assert_eq!(
        (base.seq, imported(&doc, &base, &base.text).ops.len()),
        (3, 0)
    );
}

/// An import that was undone before it was sent leaves ids in the row that no document has.
#[test]
fn a_row_can_name_records_that_never_were() {
    let doc = from("wall a\n");
    let base = exported(&doc);
    let one = imported(&doc, &base, "wall a\ngroup g {\n  wall x\n}\n");
    let ids = one.base.idmap.clone();
    // The document has not seen it. What nobody touches stays away.
    let two = imported(
        &doc,
        &one.base,
        "wall a { size: 1m }\ngroup g {\n  wall x\n}\n",
    );
    assert_eq!(two.ops, [set(1, "size", "1m")]);
    assert_eq!(two.left_alone.len(), 1);
    // What is needed comes back, as itself, and it is said.
    let three = imported(
        &doc,
        &one.base,
        "wall a\ngroup g {\n  wall x { size: 1m }\n}\n",
    );
    let back: Vec<RecordId> = three
        .ops
        .iter()
        .map(|op| {
            op.target().map_or_else(
                || match op {
                    Op::Insert { id, .. } => *id,
                    op => panic!("{op:?}"),
                },
                |(id, _)| id,
            )
        })
        .collect();
    assert_eq!(back, ids[1..]);
    assert_eq!(three.both_changed.len(), 2);
}

// ---- `--replace` and `--base` ----

/// `--replace` "makes the document equal the text, matching against a fresh export".
#[test]
fn replacing_makes_the_document_equal_the_text() {
    let mut doc = from("wall a { height: 1m }\ngroup g {\n  wall b\n}\n");
    edit(
        &mut doc,
        vec![set(1, "height", "2m"), insert(9, None, Some(1), "new")],
    );
    let text = "wall a { height: 1m }\nwall b\n";
    let out = imported(&doc, &exported(&doc), text);
    assert!(out.both_changed.is_empty() && out.left_alone.is_empty());
    edit(&mut doc, out.ops);
    assert_eq!(body(&exported(&doc).text), text);
    assert!(doc.is_live(r(3)), "`b` is the wall that it was");
}

fn rebased(doc: &Document, text: &str) -> TextBase {
    rebase_with(doc, text, "model.oil", catalog()).unwrap_or_else(|d| panic!("{text}\n{d:#?}"))
}

#[test]
fn a_base_text_finds_its_records_again() {
    let start = "wall a { height: 1m }\nwall { size: 7m }\n\ngroup g {\n  wall b\n}\n\nif true {\n  box c\n}\n";
    let mut doc = from(start);
    let base = exported(&doc);
    // As it was exported, and written by hand.
    assert_eq!(rebased(&doc, &base.text), base);
    let loose = base
        .text
        .replace("  wall b", "      wall   b // here")
        .replace("7m", "7m  ");
    assert_eq!(rebased(&doc, &loose).idmap, base.idmap);

    // After any edit that leaves something to know each by.
    for (what, ops) in [
        ("fields", vec![set(1, "height", "2m"), set(4, "size", "3m")]),
        ("a new block", vec![insert(9, None, Some(1), "new")]),
        ("a rename", vec![name(1, "z")]),
        ("a renamed group", vec![name(3, "h")]),
        ("a move", vec![mv(4, None, None)]),
        (
            "another order",
            vec![mv(1, None, Some(3)), mv(2, None, Some(5))],
        ),
        ("a deleted block", vec![del(1)]),
        ("a deleted group", vec![del(3)]),
        ("a deleted unnamed block", vec![del(2)]),
    ] {
        let mut now = doc.clone();
        edit(&mut now, ops);
        let found = rebased(&now, &base.text);
        assert_eq!(found.idmap, base.idmap, "{what}");
        // Nobody knows when it was exported.
        assert_eq!(found.seq, 0, "{what}");
    }

    // And the import against it is the merge that the lost row would have made.
    edit(&mut doc, vec![set(1, "height", "2m")]);
    let text = base.text.replace("wall b", "wall b { size: 1m }");
    let out = imported(&doc, &rebased(&doc, &base.text), &text);
    assert_eq!(
        (out.ops, out.left_alone.len(), out.base_seq),
        (vec![set(4, "size", "1m")], 1, 0)
    );
}

/// "A node that matches more than one record is refused by name."
#[test]
fn a_base_text_that_fits_two_records_is_refused() {
    let mut doc = from("wall { size: 1m }\nwall z\n");
    edit(
        &mut doc,
        vec![with_fields(insert(9, None, Some(1), ""), &[("size", "1m")])],
    );
    let twins = rebase_with(&doc, "wall { size: 1m }\nwall z\n", "m.oil", catalog()).unwrap_err();
    assert_eq!(codes_of(&twins), [codes::E_IMPORT_BASE]);
    assert!(twins[0].message.contains("`wall`") && twins[0].message.contains("more than one"));
    // All of them are no riddle, for their order says which is which.
    assert_eq!(
        rebased(&doc, "wall { size: 1m }\nwall { size: 1m }\nwall z\n").idmap,
        [r(1), r(9), r(2)]
    );

    // Deleted ones too: a name can have been given to two, one after the other.
    let mut twice = from("wall a { size: 1m }\nwall z\n");
    let next = with_fields(insert(9, None, Some(1), "a"), &[("size", "2m")]);
    edit(&mut twice, vec![del(1), next, del(9)]);
    let found = |size: &str| {
        let text = format!("wall a {{ size: {size} }}\nwall z\n");
        rebase_with(&twice, &text, "m.oil", catalog()).map(|b| b.idmap)
    };
    assert_eq!(found("2m").unwrap(), [r(9), r(2)]);
    assert_eq!(codes_of(&found("3m").unwrap_err()), [codes::E_IMPORT_BASE]);

    let stranger = rebase_with(&doc, "wall z\nbox q\n", "m.oil", catalog()).unwrap_err();
    assert_eq!(codes_of(&stranger), [codes::E_IMPORT_BASE]);
    assert!(
        stranger[0].message.contains("`box q`"),
        "{}",
        stranger[0].message
    );
    let broken = rebase_with(&doc, "wall z {{\n", "m.oil", catalog()).unwrap_err();
    assert!(!broken.is_empty());
}

// ---- The models ----

/// Statement by statement: every one taken out and put back is found again, and the text is a fixed point.
#[test]
fn the_models_come_through() {
    for model_name in MODELS {
        let source = model(model_name);
        let doc = from(&source);
        let base = exported(&doc);
        assert_eq!(body(&base.text), canon(&source), "{model_name}");
        assert_eq!(
            imported(&doc, &base, &(base.text.clone() + "\n")).ops,
            [],
            "{model_name}"
        );
        // Written by hand it is the same.
        let mut out = imported(&doc, &base, &source);
        assert_eq!(out.ops, [], "{model_name}");

        // Any one line changed is one record edited.
        let mut texts = base.text.match_indices("m }").step_by(3);
        for (at, _) in texts.by_ref().take(12) {
            let mut text = base.text.clone();
            text.insert_str(at + 1, " * 2");
            out = imported(&doc, &base, &text);
            let touched: BTreeSet<_> = out
                .ops
                .iter()
                .filter_map(|op| op.target())
                .map(|t| t.0)
                .collect();
            assert_eq!(
                (out.ops.len(), touched.len()),
                (1, 1),
                "{model_name}\n{:?}",
                out.ops
            );
        }
    }
}

/// The matching must not be quadratic in the length of a text of like statements.
#[test]
fn a_long_text_is_matched_in_time() {
    let line = |i: usize| match i % 3 {
        0 => format!("wall w{i} {{ size: {}m }}\n", i % 7 + 1),
        1 => "wall { size: 1m }\n".to_string(),
        _ => format!("box on w{}.top {{ size: {i}m }}\n", i - 2),
    };
    let text: String = (0..3000).map(line).collect();
    let doc = from(&text);
    let base = exported(&doc);
    // Every tenth line goes to the front, and one is new.
    let (front, back): (Vec<_>, Vec<_>) = (0..3000).partition(|i| i % 10 == 0);
    let edited: String = front
        .iter()
        .chain(&back)
        .map(|i| line(*i))
        .collect::<String>()
        + "wall new\n";
    let start = Instant::now();
    let out = imported(&doc, &base, &edited);
    assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
    let moves = out
        .ops
        .iter()
        .filter(|op| matches!(op, Op::Move { .. }))
        .count();
    // One of the 300 is first already.
    assert_eq!((moves, out.ops.len()), (299, 300));
}

/// Very many equal statements are paired by their number, but not where the text is as it was.
#[test]
fn thousands_of_equal_blocks() {
    let text = "wall { size: 1m }\n".repeat(1500);
    let doc = from(&text);
    let base = exported(&doc);
    let edited = "box b\n".to_string() + &text + "wall { size: 1m }\nbox c\n";
    let out = imported(&doc, &base, &edited);
    assert!(
        out.ops.iter().all(|op| matches!(op, Op::Insert { .. })),
        "{:?}",
        &out.ops[..4]
    );
    assert_eq!(out.ops.len(), 3);
    let middle = text[..18 * 700].to_string() + "box b\n" + &text[18 * 701..];
    let out = imported(&doc, &base, &middle);
    assert_eq!(out.ops[0], del(701));
    assert_eq!(out.ops.len(), 2);
}

// ---- Among replicas ----

/// A peer who works on a text beside the document.
struct Author {
    peer: Peer,
    row: TextBase,
}

impl Author {
    fn import(&mut self, text: &str) -> Imported {
        let doc = self.peer.replica.optimistic().clone();
        let mut out = import_with(&doc, &self.row, text, &mut self.peer.ids, catalog()).unwrap();
        self.peer
            .replica
            .edit_based(&out.label, out.ops.clone(), out.base_seq);
        self.peer.commit();
        out.base.seq = out.base.seq.min(self.peer.replica.confirmed().seq);
        self.row = out.base.clone();
        out
    }
}

/// 10.7 case 4: "an export at sequence 10, a collaborator's `SetField` on `shell.thickness` at 12, and an import of the old
/// text with its own edit of that field. The import's change carries `base_seq` 10, both authors receive `Overwrote` and
/// `Overwritten`, and `--dry-run` lists the field as changed on both sides."
#[test]
fn the_stale_text_of_10_7_case_4() {
    let mut hub = MemoryHub::new();
    let (mut ann, mut bob) = (Peer::new("ann", 0xa000), Peer::new("bob", 0xb000));
    ann.edit(vec![
        with_fields(insert(1, None, None, "shell"), &[("thickness", "1m")]),
        insert(2, None, Some(1), "other"),
    ]);
    for n in 2..=10 {
        ann.edit(vec![set(2, "size", &format!("{n}m"))]);
    }
    ann.sync(&mut hub);
    bob.sync(&mut hub);
    let row = exported(ann.replica.confirmed());
    assert_eq!(row.seq, 10);
    let mut ann = Author { peer: ann, row };

    bob.edit(vec![set(2, "size", "20m")]);
    let theirs = bob.edit(vec![set(1, "thickness", "2m")]);
    bob.sync(&mut hub);
    ann.peer.sync(&mut hub);
    assert_eq!(ann.peer.replica.confirmed().seq, 12);

    let text = ann.row.text.replace("thickness: 1m", "thickness: 3m");
    let out = ann.import(&text);
    let field = Loc {
        record: r(1),
        field: Some("thickness".into()),
        tokens: None,
    };
    let size = Loc {
        record: r(2),
        field: Some("size".into()),
        tokens: None,
    };
    assert_eq!(out.both_changed, [(field, theirs)]);
    assert_eq!(out.left_alone, [size]);
    assert_eq!(
        (out.ops, out.base_seq),
        (vec![set(1, "thickness", "3m")], 10)
    );

    ann.peer.sync(&mut hub);
    bob.sync(&mut hub);
    let log = hub.log(DOC).unwrap();
    let mine = &log.last().unwrap().change;
    assert_eq!((mine.base_seq, log.len()), (10, 13));
    assert!(ann.peer.replica.notices().iter().any(
        |n| matches!(n, Notice::Overwrote { change, theirs: t, .. } if *change == mine.id && *t == theirs)
    ));
    assert!(bob.replica.notices().iter().any(
        |n| matches!(n, Notice::Overwritten { mine: m, by, .. } if *m == theirs && *by == mine.id)
    ));
    assert_eq!(ann.peer.confirmed(), bob.confirmed());
    assert_eq!(ann.peer.confirmed(), "shell{thickness=3m} other{size=20m}");
}

fn small_op() -> impl Strategy<Value = Op> {
    let id = 1u128..9;
    let size = |id: u128, n: u32| set(id, "size", &format!("{n}m"));
    prop_oneof![
        4 => (id.clone(), 1..5u32).prop_map(move |(i, n)| size(i, n)),
        2 => (id.clone(), 0..4usize).prop_map(|(i, n)| name(i, ["p", "q", "s", "t"][n])),
        2 => (id.clone(), prop::option::of(1u128..5), prop::option::of(id.clone())).prop_map(|(i, p, a)| mv(i, p, a)),
        1 => id.prop_map(del),
        1 => (20u128..24, prop::option::of(1u128..5)).prop_map(|(i, p)| insert(i, p, None, "new")),
    ]
}

type Rounds = Vec<(Vec<Op>, Vec<Op>)>;

fn rounds() -> impl Strategy<Value = Rounds> {
    let ops = |n| prop::collection::vec(small_op(), n);
    prop::collection::vec((ops(0..4), ops(1..4)), 1..4)
}

/// Stale imports in the mix: the replicas converge, and an edit of the other side that is gone afterwards has left a notice
/// in their file.
fn converge(rounds: Rounds) -> Result<(), TestCaseError> {
    let mut hub = MemoryHub::new();
    let (mut ann, mut bob) = (Peer::new("ann", 0xa000), Peer::new("bob", 0xb000));
    let groups = (1..5).map(|i| group(i, None, None, ""));
    ann.edit(
        groups
            .chain((5..9).map(|i| insert(i, Some(i - 4), None, "")))
            .collect(),
    );
    ann.sync(&mut hub);
    let row = exported(ann.replica.confirmed());
    let mut ann = Author { peer: ann, row };
    for (mine, theirs) in rounds {
        // The author edits what the text says, while the other side goes on.
        let mut seen = Document::new(DOC);
        let start = import_with(
            &seen,
            &exported(&seen),
            &ann.row.text,
            &mut Fresh(1),
            catalog(),
        )
        .unwrap();
        edit(&mut seen, start.ops);
        // Only groups hold statements.
        let group = |p: &Option<RecordId>| {
            p.filter(|p| {
                seen.records
                    .get(p)
                    .is_some_and(|r| r.kind == RecordKind::Group)
            })
        };
        let mine = mine
            .into_iter()
            .map(|op| match op {
                Op::Move { id, parent, after } => Op::Move {
                    id,
                    parent: group(&parent),
                    after,
                },
                Op::Insert {
                    id,
                    parent,
                    after,
                    kind,
                    name,
                    fields,
                    note,
                } => Op::Insert {
                    id,
                    parent: group(&parent),
                    after,
                    kind,
                    name,
                    fields,
                    note,
                },
                op => op,
            })
            .collect();
        edit(&mut seen, mine);
        let text = exported(&seen).text;
        bob.sync(&mut hub);
        let ids: Vec<ChangeId> = theirs.into_iter().map(|op| bob.edit(vec![op])).collect();
        bob.sync(&mut hub);
        ann.peer.sync(&mut hub);
        let before = ann.peer.replica.confirmed().clone();
        let out = ann.import(&text);
        ann.peer.sync(&mut hub);
        bob.sync(&mut hub);
        prop_assert_eq!(ann.peer.confirmed(), bob.confirmed());

        let after = bob.replica.confirmed();
        let told: BTreeSet<ChangeId> = bob
            .replica
            .notices()
            .iter()
            .filter_map(|n| match n {
                Notice::Overwritten { mine, .. } => Some(*mine),
                Notice::DeletedUnseen { edit, .. } => Some(*edit),
                _ => None,
            })
            .collect();
        for record in before.records.values().filter(|r| before.is_live(r.id)) {
            let Some(size) = record
                .fields
                .get("size")
                .filter(|f| ids.contains(&f.slot.by))
            else {
                continue;
            };
            let now = &after.records[&record.id];
            let kept = after.is_live(record.id) && now.fields["size"].value == size.value;
            prop_assert!(
                kept || told.contains(&size.slot.by),
                "{:?}\n{:#?}\n{}",
                record.id,
                out,
                text
            );
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 60, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn stale_imports_converge_and_are_told(rounds in rounds()) {
        converge(rounds)?;
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 5000, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    #[ignore = "a long run"]
    fn stale_imports_converge_and_are_told_at_length(rounds in rounds()) {
        converge(rounds)?;
    }
}
