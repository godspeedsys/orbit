//! The canonical printer: the text of every statement, comments, names that cannot be written, the maps of an export, and
//! the round trip of the three models and of generated documents.

mod lang_common;

use std::collections::BTreeMap;

use lang_common::catalog::catalog;
use lang_common::doc::*;
use lang_common::{model, MODELS};
use orbit_core::diag::codes;
use orbit_core::doc::{keys, Document, Op, Record, RecordKind};
use orbit_core::expr::ExprSrc;
use orbit_core::ids::{DocId, KindRef, RecordId, Sym};
use orbit_core::lang::expr::text::spell_id;
use orbit_core::lang::{check, print, print_mapped, print_with, Printed};
use proptest::prelude::*;

fn full(doc: &Document) -> Printed {
    print_with(doc, "test.oil", catalog())
}

/// Checks that the text is a fixed point, that the records it names are those of the document, and that every span the
/// printer gives is the one that reading its text gives.
fn proves_itself(doc: &Document) -> String {
    let p = full(doc);
    let text = p.base.text.clone();
    let b = read(&text);
    assert_eq!(b.ids.len(), p.base.idmap.len(), "nodes of\n{text}");
    let back: BTreeMap<RecordId, RecordId> = b
        .ids
        .iter()
        .copied()
        .zip(p.base.idmap.iter().copied())
        .collect();
    assert!(
        !back.contains_key(&RecordId::NIL),
        "a statement does not parse in\n{text}\n{}",
        told(&b)
    );
    assert_eq!(back.len(), b.ids.len());
    for (id, old) in &back {
        let (new, old) = (&b.doc.records[id], &doc.records[old]);
        assert_eq!(
            new.parent.map(|p| back[&p]),
            parent(doc, old),
            "parent in\n{text}"
        );
        let kind = match &new.kind {
            RecordKind::Block(KindRef::Defined(d)) => {
                RecordKind::Block(KindRef::Defined(back.get(d).copied().unwrap_or(*d)))
            }
            RecordKind::Defaults(KindRef::Defined(d)) => {
                RecordKind::Defaults(KindRef::Defined(back.get(d).copied().unwrap_or(*d)))
            }
            k => k.clone(),
        };
        assert_eq!(kind, old.kind, "kind in\n{text}");
    }
    let real = |id: &RecordId| back.get(id).copied().unwrap_or(*id);
    // The refs of the text, by the records of the document.
    let mut refs = BTreeMap::new();
    for (id, spans) in &b.map.refs {
        refs.insert(real(id), spans.clone());
    }
    let same = |a: &BTreeMap<RecordId, Vec<orbit_core::lang::Span>>| -> Vec<(RecordId, u32, u32)> {
        let all = a
            .iter()
            .flat_map(|(id, v)| v.iter().map(|s| (*id, s.start, s.end)));
        all.collect()
    };
    // A bare file does not know the records that `@id` means, so there only what it does read is compared.
    let opaque = text.lines().skip(1).any(|l| l.contains('@'));
    let (ours, theirs) = (same(&p.map.refs), same(&refs));
    if opaque {
        let odd = theirs
            .iter()
            .find(|r| text.as_bytes()[r.1 as usize] != b'@' && !ours.contains(r));
        assert_eq!(odd, None, "refs in\n{text}");
    } else {
        assert_eq!(ours, theirs, "refs in\n{text}");
    }
    let names: BTreeMap<_, _> = b
        .map
        .names
        .iter()
        .map(|(id, s)| (real(id), s.clone()))
        .collect();
    assert_eq!(p.map.names, names, "names in\n{text}");
    let whole: BTreeMap<_, _> = b
        .map
        .statements
        .iter()
        .map(|(id, s)| (real(id), s.clone()))
        .collect();
    assert_eq!(p.map.statements, whole, "statements in\n{text}");
    let again = printed(&b.doc);
    if p.map
        .names
        .values()
        .any(|s| text.as_bytes()[s.start as usize] == b'@')
    {
        // A bare file has no place for a name that cannot be written: the record it reads has none, and may get one.
        assert_eq!(printed(&read(&again).doc), again, "not a fixed point");
    } else {
        assert_eq!(again, text, "not a fixed point");
    }
    text
}

/// The parent as the text shows it: the arms of one `if` are one.
fn parent(doc: &Document, r: &Record) -> Option<RecordId> {
    let p = r.parent?;
    if doc.records[&p].kind != RecordKind::Else {
        return Some(p);
    }
    let up = doc.records[&p].parent;
    let first = doc.order[&up].iter().find(|id| {
        let r = &doc.records[id];
        r.kind == RecordKind::Else && !r.deleted
    });
    first.copied()
}

// ---- The models ----

#[test]
fn the_models_print_and_read_back() {
    for m in MODELS {
        let b = read(&model(m));
        let text = proves_itself(&b.doc);
        let (p, q) = (full(&b.doc), read(&text));
        let spans = |m: &orbit_core::lang::SourceMap| {
            m.fields
                .iter()
                .filter(|((_, k), _)| !k.is_empty() && !k.starts_with('@'))
                .map(|(_, v)| v.clone())
                .collect::<Vec<_>>()
        };
        let by_place = |mut v: Vec<(orbit_core::lang::Span, Vec<orbit_core::lang::Span>)>| {
            v.sort_by_key(|(s, _)| (s.start, s.end));
            v
        };
        assert_eq!(by_place(spans(&p.map)), by_place(spans(&q.map)), "{m}");
        // Nothing the author said about it is lost, and nothing is added.
        let again = read(&text);
        let of = |b: &orbit_core::lang::Bare| {
            b.diags
                .iter()
                .map(|d| (d.code, d.message.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(of(&again), of(&b), "{m}");
        assert!(full(&b.doc).diags.is_empty(), "{m}");
    }
}

#[test]
fn the_models_have_no_mistake() {
    let codes: Vec<Vec<&str>> = MODELS
        .iter()
        .map(|m| read(&model(m)).diags.iter().map(|d| d.code).collect())
        .collect();
    // Two of them use a name that 3.1 warns of: `wall bay` and `hatch: rubble`.
    let mut all = codes.concat();
    all.sort_unstable();
    assert_eq!(all, [codes::W_SHADOW, codes::W_SHADOW_BUILTIN]);
}

#[test]
fn every_comment_of_the_models_is_kept() {
    for m in MODELS {
        let source = model(m);
        let text = printed(&read(&source).doc);
        let words = |t: &str| -> Vec<String> {
            let lines = t.lines().filter(|l| !l.starts_with("//! orbit"));
            let comment =
                lines.filter_map(|l| l.split_once("//").map(|(_, c)| c.trim().to_string()));
            let mut all: Vec<String> = comment.filter(|c| !c.is_empty()).collect();
            all.sort();
            all
        };
        assert_eq!(words(&text), words(&source), "{m}");
    }
}

// ---- The text of each statement ----

#[test]
fn canonical_statements() {
    for (source, want) in [
        ("let   a=1m", "let a = 1m"),
        ("let f( a,b )=a+b*2", "let f(a, b) = a + b * 2"),
        ("param p:Length", "param p: Length"),
        (
            "param p:Length( 1m..2m )=1m {step:5cm,doc:\"x\"}",
            "param p: Length(1m..2m) = 1m { doc: \"x\", step: 5cm }",
        ),
        ("param p: left|right=left", "param p: left | right = left"),
        ("define d{}", "define d {}"),
        (
            "define d in wall as window{}",
            "define d in wall as window {}",
        ),
        ("for i in 0..3{}", "for i in 0..3 {}"),
        ("if 1<2{}", "if 1 < 2 {}"),
        ("if 1<2{}else{}", "if 1 < 2 {} else {}"),
        (
            "if 1<2{}else if 2<3{}else{}",
            "if 1 < 2 {} else if 2 < 3 {} else {}",
        ),
        ("require 1<2", "require 1 < 2"),
        ("require 1<2,\"no\"", "require 1 < 2, \"no\""),
        (
            "defaults wall{thickness:20cm}",
            "defaults wall { thickness: 20cm }",
        ),
        ("group g{}", "group g {}"),
        ("group{}", "group {}"),
        ("box b{}", "box b"),
        ("box", "box"),
        (
            "box { height:1m, size:(1m,1m) }",
            "box { size: (1m, 1m), height: 1m }",
        ),
        (
            "box b rotated 30deg at (1m,2m)",
            "box b at (1m, 2m) rotated 30deg",
        ),
        (
            "wall w from (0,0) to (1m,0)",
            "wall w from (0, 0) to (1m, 0)",
        ),
        ("let x=-(1m+2m)*2", "let x = -(1m + 2m) * 2"),
        (
            "let x=[a*2 for a in 0..3 if a>1]",
            "let x = [a * 2 for a in 0..3 if a > 1]",
        ),
        (
            "let x=if 1<2 then 1m else 2m",
            "let x = if 1 < 2 then 1m else 2m",
        ),
        ("let x={a:1,b:2}", "let x = { a: 1, b: 2 }"),
        (
            "let x=poly(a:(0,0),(1m,0),(1m,1m))",
            "let x = poly(a: (0, 0), (1m, 0), (1m, 1m))",
        ),
        (
            "let x=not true or 1:50==1:50",
            "let x = not true or 1:50 == 1:50",
        ),
    ] {
        let b = read(&format!("{source}\n"));
        assert_eq!(
            plain(&proves_itself(&b.doc)),
            format!("{want}\n"),
            "{source}\n{}",
            told(&b)
        );
    }
}

#[test]
fn literal_spellings_are_kept() {
    let source = "let a = 12'-6\"\nlet b = 1/4in\nlet c = 3.50m\nlet d = 7' 6 1/2\"\nlet e = #aabbcc\nlet f = 9:12\nlet g = 50%\n";
    let out = canon(source);
    for word in ["12'-6\"", "1/4in", "3.50m", "9:12", "50%"] {
        assert!(out.contains(word), "{word} in\n{out}");
    }
    assert_eq!(canon(&out), out);
}

#[test]
fn a_list_after_through_has_no_brackets() {
    let head = "level g at 0\nfloor a on g\nfloor b on g\n";
    let out = canon(&format!("{head}chimney c through [a, b]\n"));
    assert_eq!(out, format!("{head}chimney c through a, b\n"));
    assert_eq!(canon(&out), out);
    let out = canon(&format!("{head}chimney c through a\n"));
    assert_eq!(out, format!("{head}chimney c through a\n"));
}

#[test]
fn a_body_that_is_too_long_for_a_line_is_broken() {
    let short = "chimney c { width: 1m, depth: 1m }\n";
    assert_eq!(canon(short), short);
    let long = "window w { width: 1m + 1m + 1m + 1m + 1m, height: 1m + 1m + 1m + 1m + 1m, sill: 1m + 1m + 1m + 1m + 1m }\n";
    let out = canon(long);
    assert_eq!(out.lines().count(), 5, "{out}");
    assert_eq!(canon(&out), out);
}

#[test]
fn an_empty_line_stands_round_what_takes_several() {
    assert_eq!(
        canon("let a = 1m\ngroup g {\nbox b\n}\nlet c = 1m\n\n\n\nlet d = 1m\n"),
        "let a = 1m\n\ngroup g {\n  box b\n}\n\nlet c = 1m\nlet d = 1m\n"
    );
}

#[test]
fn a_condition_that_would_take_the_body_is_wrapped() {
    let mut doc = good("if 1 < 2 {}\nparam p: Path = rect(1m, 1m)\n").doc;
    let id = doc.order[&None][0];
    set_field(&mut doc, id, keys::COND, "a == { a: 1 }");
    let text = plain(&proves_itself(&doc));
    assert_eq!(
        text,
        "if (a == { a: 1 }) {}\nparam p: Path = rect(1m, 1m)\n"
    );
}

#[test]
fn a_clause_that_would_change_the_one_before_it_is_a_field() {
    let mut doc = good("level g at 0\nbox b on g\n").doc;
    let id = named(&doc, "b").id;
    set_field(&mut doc, id, "on", "a * 2");
    set_field(&mut doc, id, "in", "if true then 1m else 2m");
    let text = plain(&proves_itself(&doc));
    assert_eq!(
        text,
        "level g at 0\nbox b on a * 2 { in: if true then 1m else 2m }\n"
    );
}

// ---- Comments ----

#[test]
fn comments_stay_with_their_statements() {
    let source = "// one\n// two\nlet a = 1m\n\n//\n// after an empty one\ngroup g {\n  // inside\n  box b\n}\n";
    let b = good(source);
    assert_eq!(named(&b.doc, "a").note.as_deref(), Some("one\ntwo"));
    assert_eq!(named(&b.doc, "b").note.as_deref(), Some("inside"));
    let text = plain(&proves_itself(&b.doc));
    assert_eq!(text, source);
}

#[test]
fn a_comment_behind_a_statement_goes_above_it() {
    let out = canon("let a = 1m // why\nlet b = 1m\n");
    assert_eq!(out, "// why\nlet a = 1m\nlet b = 1m\n");
}

#[test]
fn a_comment_at_the_end_is_kept() {
    let out = canon("let a = 1m\n\n// the end\n");
    assert!(out.contains("// the end"), "{out}");
    assert_eq!(canon(&out), out);
}

#[test]
fn the_arms_of_an_if_have_comments() {
    let source = "if 1 < 2 {\n  box a\n}\n// otherwise\nelse {\n  box b\n}\n";
    let b = read(source);
    assert!(b.diags.is_empty(), "{}", told(&b));
    let text = proves_itself(&b.doc);
    assert!(text.contains("// otherwise"), "{text}");
}

#[test]
fn a_note_of_any_text_is_a_comment() {
    for note in [
        "",
        " two  spaces ",
        "/ slash",
        "a\n\nb",
        "! orbit doc=1",
        "tab\there",
        "a\rb",
        "ünï → 木",
    ] {
        let mut doc = good("let a = 1m\nlet b = a\n").doc;
        let id = named(&doc, "b").id;
        let note = Some(note.into());
        edit(&mut doc, vec![Op::SetNote { id, note }]);
        proves_itself(&doc);
    }
}

// ---- Names that cannot be written (2.4) ----

fn rename(doc: &mut Document, from: &str, to: Option<&str>) -> RecordId {
    let id = named(doc, from).id;
    set_name(doc, id, to);
    id
}

#[test]
fn a_shadowed_block_of_a_group_is_written_with_its_path() {
    let mut doc = good("group g {\n  box w\n}\nbox v\nlet x = v.top\n").doc;
    let (w, x) = (named(&doc, "w").id, named(&doc, "x").id);
    set_field(&mut doc, x, "value", &format!("{}.top", spell_id(w)));
    let p = full(&doc);
    assert!(p.base.text.contains("let x = g.w.top"), "{}", p.base.text);
    assert!(p.diags.is_empty());
    // Each word of the path names its own record, or a rename would replace the path.
    let of = |id: RecordId| {
        let spans = p.map.refs[&id].iter();
        spans
            .map(|s| &p.base.text[s.start as usize..s.end as usize])
            .collect::<Vec<_>>()
    };
    assert_eq!(of(w), ["w"]);
    assert_eq!(of(named(&doc, "g").id), ["g"]);
    proves_itself(&doc);
}

#[test]
fn a_reference_that_nothing_spells_is_an_id_with_a_warning() {
    // The outer `a` is hidden where the inner one stands.
    let mut doc = good("let a = 1m\ngroup g {\n  let c = 2m\n  let x = a\n}\n").doc;
    let outer = named(&doc, "a").id;
    rename(&mut doc, "c", Some("a"));
    let p = full(&doc);
    assert!(
        p.base
            .text
            .contains(&format!("let x = {}", spell_id(outer))),
        "{}",
        p.base.text
    );
    assert_eq!(p.diags.len(), 1);
    assert_eq!(p.diags[0].code, codes::W_REF_OPAQUE);
    let at = p.map.locate(p.diags[0].at.as_ref().unwrap()).unwrap();
    assert_eq!(
        &p.base.text[at.start as usize..at.end as usize],
        spell_id(outer)
    );
    // With the rename of the fix the name can be written.
    let doc = apply(&doc, &p.diags[0].fixes[0]);
    let p = full(&doc);
    assert!(p.diags.is_empty());
    assert!(p.base.text.contains("let x = a_2"), "{}", p.base.text);
}

#[test]
fn an_unnamed_block_that_is_referred_to_gets_a_name() {
    let mut doc = good("box v\nbox b on v\nbox box_1\n").doc;
    rename(&mut doc, "v", None);
    let text = plain(&proves_itself(&doc));
    assert_eq!(text, "box box_2\nbox b on box_2\nbox box_1\n");
}

#[test]
fn a_reserved_name_is_not_written() {
    let mut doc = good("box v\nbox b on v\n").doc;
    let id = rename(&mut doc, "v", Some("if"));
    let text = proves_itself(&doc);
    assert!(text.contains(&format!("box {}\n", spell_id(id))), "{text}");
}

#[test]
fn a_stored_use_of_a_built_in_is_not_captured() {
    let mut doc = good("let x = mid((0, 0), (1m, 1m))\nlet y(a, b) = a\nlet z = y(1m, 2m)\n").doc;
    let y = rename(&mut doc, "y", Some("mid"));
    let text = proves_itself(&doc);
    assert!(text.contains("let x = mid("), "{text}");
    assert!(
        text.contains(&format!("let {}(a, b) = a", spell_id(y))),
        "{text}"
    );
    assert!(
        text.contains(&format!("let z = {}(1m, 2m)", spell_id(y))),
        "{text}"
    );
}

#[test]
fn a_reference_to_what_is_deleted_is_its_id() {
    let mut doc = good("level g at 0\nfloor f on g\n").doc;
    let id = named(&doc, "g").id;
    delete(&mut doc, id);
    let p = full(&doc);
    assert_eq!(
        plain(&p.base.text),
        format!("floor f on {}\n", spell_id(id))
    );
    // The check reports it, so the printer does not.
    assert!(p.diags.is_empty());
}

#[test]
fn text_that_cannot_be_read_is_kept() {
    let mut doc = good("chimney c { width: 1m }\nlet x = 1m\nparam p: Length = 1m\n").doc;
    let (c, x, p) = (
        named(&doc, "c").id,
        named(&doc, "x").id,
        named(&doc, "p").id,
    );
    set_field(&mut doc, c, "width", "1m + \"a");
    set_field(&mut doc, x, "value", ") } //");
    set_field(&mut doc, p, "type", "List<");
    let text = proves_itself(&doc);
    for want in [
        "width: invalid(\"1m + \\\"a\")",
        "let x = invalid(\") } //\")",
        "param p: invalid(\"List<\") = 1m",
    ] {
        assert!(text.contains(want), "{want} in\n{text}");
    }
    let again = read(&text).doc;
    assert_eq!(stored(named(&again, "c"), "width"), "1m + \"a");
    assert_eq!(stored(named(&again, "p"), "type"), "List<");
}

#[test]
fn several_else_records_are_one_arm() {
    let mut doc = good("if 1 < 2 {} else {\n  box a\n}\nif 2 < 3 {} else {\n  box b\n}\n").doc;
    let ifs: Vec<RecordId> = doc.order[&None].clone();
    let [first] = doc.order[&Some(ifs[0])][..] else {
        panic!("one arm");
    };
    let [other] = doc.order[&Some(ifs[1])][..] else {
        panic!("one arm");
    };
    let (parent, after) = (Some(ifs[0]), Some(first));
    edit(
        &mut doc,
        vec![Op::Move {
            id: other,
            parent,
            after,
        }],
    );
    let text = plain(&full(&doc).base.text);
    assert_eq!(
        text,
        "if 1 < 2 {} else {\n  box a\n  box b\n}\n\nif 2 < 3 {}\n"
    );
}

// ---- The header, and the functions without a catalogue ----

#[test]
fn the_header_has_the_id_of_the_document() {
    let mut doc = good("let a = 1m\n").doc;
    doc.id = DocId(0x18f3c2e);
    let text = printed(&doc);
    assert!(
        text.starts_with("//! orbit doc=000000000000000000000000018f3c2e\n"),
        "{text}"
    );
    assert_eq!(read(&text).doc.id, doc.id);
    doc.id = DocId(0);
    assert_eq!(printed(&doc), "let a = 1m\n");
}

#[test]
fn print_and_print_mapped_agree() {
    let mut doc = good("let a = 1m\nlet b = a\n").doc;
    doc.seq = 7;
    let (base, map) = print_mapped(&doc, "dir/m.oil");
    assert_eq!(base.text, print(&doc));
    assert_eq!(base.path, "dir/m.oil");
    assert_eq!(base.seq, 7);
    assert_eq!(base.idmap, doc.order[&None]);
    assert!(map.statements.values().all(|s| &*s.file == "dir/m.oil"));
}

#[test]
fn an_empty_document_prints() {
    let doc = read("").doc;
    let text = printed(&doc);
    assert_eq!(plain(&text), "");
    assert_eq!(printed(&read(&text).doc), text);
}

// ---- Generated documents (14) ----

/// Source texts, right and wrong ones, of a few names so that they hide each other.
fn source(depth: u32) -> BoxedStrategy<String> {
    let name = || prop::sample::select(vec!["a", "b", "c", "center", "mid", "gable"]);
    let value = || {
        prop_oneof![
            Just("1m".to_string()),
            Just("0".into()),
            Just("2.5".into()),
            Just("(1m, 2m)".into()),
            Just("[a, b]".into()),
            Just("gable".into()),
            Just("mid(a, b)".into()),
            Just("1m +".into()),
            Just("{ a: b, c: 1 }".into()),
            Just("if a > b then a else c".into()),
            Just("[a * i for i in 0..3]".into()),
            name().prop_map(String::from),
            (name(), name()).prop_map(|(a, b)| format!("{a}.{b}")),
            (name(), name()).prop_map(|(a, b)| format!("{a} * 2 + -{b}")),
            (name(), 0..3).prop_map(|(a, n)| format!("{a}[{n}].top")),
        ]
    };
    let note = prop_oneof![4 => Just(String::new()), 1 => Just("// a note\n".to_string())];
    let leaf = prop_oneof![
        (name(), value()).prop_map(|(n, v)| format!("let {n} = {v}\n")),
        (name(), value()).prop_map(|(n, v)| format!("let {n}(p) = {v}\n")),
        (name(), value()).prop_map(|(n, v)| format!("param {n}: Length = {v}\n")),
        (name(), value()).prop_map(|(n, v)| format!("box {n} {{ height: {v}, hieght: 2m }}\n")),
        (name(), value()).prop_map(|(n, v)| format!("wall {n} on a {{ thickness: {v} }}\n")),
        (value(), value()).prop_map(|(a, b)| format!("wall from {a} to {b}\n")),
        (name(), name()).prop_map(|(a, b)| format!("{a} {b}\n")),
        value().prop_map(|v| format!("require {v}, \"x\"\n")),
        value().prop_map(|v| format!("defaults wall {{ height: {v} }}\n")),
        value().prop_map(|v| format!("window in {v}\n")),
        Just("let = \n".to_string()),
    ];
    let leaf = (note, leaf).prop_map(|(n, s)| n + &s);
    if depth == 0 {
        return leaf.boxed();
    }
    let body = || prop::collection::vec(source(depth - 1), 0..4).prop_map(|v| v.concat());
    prop_oneof![
        5 => leaf,
        1 => (name(), body()).prop_map(|(n, b)| format!("group {n} {{\n{b}}}\n")),
        1 => body().prop_map(|b| format!("group {{\n{b}}}\n")),
        1 => (name(), body()).prop_map(|(n, b)| format!("define {n} {{\n{b}}}\n")),
        1 => (name(), body()).prop_map(|(n, b)| format!("for {n} in 0..3 {{\n{b}}}\n")),
        1 => (value(), body(), body()).prop_map(|(v, a, b)| format!("if {v} {{\n{a}}} else {{\n{b}}}\n")),
        1 => (value(), body()).prop_map(|(v, a)| format!("if {v} {{\n{a}}}\n")),
    ]
    .boxed()
}

/// What a record of a generated document is made of.
#[derive(Clone, Debug)]
struct Seed {
    kind: u8,
    parent: prop::sample::Index,
    name: Option<u8>,
    fields: Vec<(u8, u8, prop::sample::Index, prop::sample::Index)>,
    note: Option<&'static str>,
    deleted: bool,
}

fn seed() -> impl Strategy<Value = Seed> {
    let index = any::<prop::sample::Index>;
    let field = (0..12u8, 0..18u8, index(), index());
    (
        0..14u8,
        index(),
        prop::option::weighted(0.8, 0..7u8),
        prop::collection::vec(field, 0..4),
        prop::option::weighted(0.15, prop::sample::select(vec!["n", "n\n\nm", "  x"])),
        prop::bool::weighted(0.1),
    )
        .prop_map(|(kind, parent, name, fields, note, deleted)| Seed {
            kind,
            parent,
            name,
            fields,
            note,
            deleted,
        })
}

/// The document that a log of inserts and deletes leads to: `apply` keeps the names of each live scope apart, everything
/// else is as it comes.
fn build(seeds: &[Seed]) -> Document {
    let id = |i: usize| RecordId(0x1000 + i as u128);
    let mut doc = Document::new(DocId(9));
    let mut depth: BTreeMap<RecordId, usize> = BTreeMap::new();
    for (i, s) in seeds.iter().enumerate() {
        let nests = |r: &&Record| {
            !matches!(
                r.kind,
                RecordKind::Let
                    | RecordKind::Param
                    | RecordKind::Require
                    | RecordKind::Defaults(_)
                    | RecordKind::Block(_)
            ) && depth[&r.id] < 6
        };
        let holders: Vec<RecordId> = doc.records.values().filter(nests).map(|r| r.id).collect();
        let at = s.parent.index(holders.len() + 1);
        let parent = holders.get(at).copied();
        let under = parent.map(|p| doc.records[&p].kind.clone());
        let defines: Vec<RecordId> = of_kind(&doc, &RecordKind::Define)
            .iter()
            .map(|r| r.id)
            .collect();
        let kind = match s.kind {
            0 | 1 => RecordKind::Let,
            2 => RecordKind::Param,
            3 => RecordKind::Define,
            4 => RecordKind::For,
            5 => RecordKind::If,
            6 if under == Some(RecordKind::If) => RecordKind::Else,
            7 => RecordKind::Require,
            8 => RecordKind::Defaults(KindRef::Builtin("wall".into())),
            9 => RecordKind::Group,
            10 if !defines.is_empty() => {
                RecordKind::Block(KindRef::Defined(defines[s.parent.index(defines.len())]))
            }
            11 => RecordKind::Block(KindRef::Builtin("wall".into())),
            _ => RecordKind::Block(KindRef::Builtin("box".into())),
        };
        let names = ["a", "b", "c", "center", "mid", "gable", "if"];
        let name = s.name.map(|n| names[n as usize]);
        let must = matches!(
            kind,
            RecordKind::Let | RecordKind::Param | RecordKind::Define
        );
        let may = must || matches!(kind, RecordKind::Block(_) | RecordKind::Group);
        let own = format!("n{i}");
        let name: Option<String> = match name {
            Some(n) if may => Some(n.into()),
            None if must => Some(own),
            _ => None,
        };
        let value = |(_, v, a, b): &(u8, u8, prop::sample::Index, prop::sample::Index)| {
            let (a, b) = (
                spell_id(id(a.index(seeds.len()))),
                spell_id(id(b.index(seeds.len() + 1))),
            );
            match v {
                0 => a,
                1 => format!("{a} + 1m"),
                2 => format!("{a}.top"),
                3 => format!("[{a}, {b}]"),
                4 => format!("if {a} > 0 then 1m else {b}"),
                5 => "1m".into(),
                6 => "auto".into(),
                7 => "3m +".into(),
                8 => String::new(),
                9 => "center".into(),
                10 => "gable".into(),
                11 => "x y".into(),
                12 => format!("{{ a: {a}, b: 1 }}"),
                13 => "a * 2".into(),
                14 => format!("{a}[0].{b}"),
                15 => format!("mid({a}, {b})"),
                16 => format!("{a}({b})"),
                _ => format!("[{a} * c for c in {b}]"),
            }
        };
        let mut fields: BTreeMap<Sym, ExprSrc> = BTreeMap::new();
        let mut put = |key: &str, value: String| {
            fields.insert(key.into(), ExprSrc(value.into()));
        };
        let first = s.fields.first().map_or_else(|| "1m".into(), value);
        let second = s.fields.get(1).map(value);
        match kind {
            RecordKind::Let => put(keys::VALUE, first),
            RecordKind::Param => {
                put(keys::TYPE, "Length".into());
                second.map(|v| put(keys::DEFAULT, v)).unwrap_or(());
            }
            RecordKind::For => {
                put(keys::VAR, ["i", "a", "mid"][i % 3].into());
                put(keys::IN, first);
            }
            RecordKind::If => put(keys::COND, first),
            RecordKind::Require => {
                put(keys::COND, first);
                second.map(|v| put(keys::MESSAGE, v)).unwrap_or(());
            }
            RecordKind::Define | RecordKind::Else => {}
            _ => {
                for f in &s.fields {
                    let key = [
                        "on", "in", "at", "from", "to", "along", "through", "height", "material",
                        "size", "edges", "odd",
                    ][f.0 as usize];
                    put(key, value(f));
                }
            }
        }
        let mut ops = vec![Op::Insert {
            id: id(i),
            parent,
            after: doc.children(parent).last().copied(),
            kind,
            name: name.map(Into::into),
            fields,
            note: s.note.map(Into::into),
        }];
        if s.deleted {
            ops.push(Op::Delete { id: id(i) });
        }
        edit(&mut doc, ops);
        depth.insert(id(i), parent.map_or(0, |p| depth[&p] + 1));
    }
    doc
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 400, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn printing_what_was_read_is_a_fixed_point(parts in prop::collection::vec(source(3), 0..8)) {
        let b = read(&parts.concat());
        let once = printed(&b.doc);
        prop_assert_eq!(&printed(&read(&once).doc), &once);
        // Canonical text has no mistake of syntax that the source did not have.
        let ids = full(&b.doc).base.idmap;
        prop_assert_eq!(ids.len(), b.ids.iter().filter(|id| **id != RecordId::NIL).count());
    }

    /// A fix is made of ops that can be applied, and the text of what they give is canonical like any other.
    #[test]
    fn every_fix_can_be_applied(parts in prop::collection::vec(source(2), 0..5)) {
        let b = read(&parts.concat());
        for fix in b.diags.iter().flat_map(|d| &d.fixes) {
            let doc = apply(&b.doc, fix);
            check(&doc, catalog());
            let text = printed(&doc);
            prop_assert_eq!(&printed(&read(&text).doc), &text, "{}", fix.title);
        }
    }

    #[test]
    fn a_generated_document_proves_itself(seeds in prop::collection::vec(seed(), 0..14)) {
        let doc = build(&seeds);
        proves_itself(&doc);
        // The checks never fail on it either.
        check(&doc, catalog());
    }
}
