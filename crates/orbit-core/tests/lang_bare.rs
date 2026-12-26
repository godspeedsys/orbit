//! Bare files: the identities of 10.1, comments, and the source map with its references.

mod lang_common;

use lang_common::catalog::catalog;
use lang_common::doc::*;
use lang_common::{model, MODELS};
use orbit_core::diag::codes;
use orbit_core::doc::{Record, RecordKind};
use orbit_core::ids::{DocId, RecordId};
use orbit_core::lang::expr::text::spell_id;
use orbit_core::lang::{bare, bare_with, Bare};
use proptest::prelude::*;

/// The ids in document order at the top of a file.
fn top(b: &Bare) -> Vec<RecordId> {
    b.doc.order[&None].clone()
}

fn id(b: &Bare, name: &str) -> RecordId {
    named(&b.doc, name).id
}

// ---- Identities (10.1) ----

#[test]
fn ids_are_a_function_of_the_text_and_the_name_of_the_file() {
    for m in MODELS {
        let text = model(m);
        let (a, b) = (read(&text), read(&text));
        assert_eq!(
            a.doc.records.keys().collect::<Vec<_>>(),
            b.doc.records.keys().collect::<Vec<_>>()
        );
        assert_eq!(a.ids, b.ids);
        let other = bare_with("other.oil", &text, catalog());
        assert_ne!(other.doc.id, a.doc.id);
        assert!(other.ids.iter().all(|id| !a.doc.records.contains_key(id)));
    }
}

#[test]
fn every_record_of_the_models_has_its_own_id() {
    for m in MODELS {
        let b = read(&model(m));
        let mut ids = b.ids.clone();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), b.ids.len());
        assert_eq!(ids.len(), b.doc.records.len());
        assert!(!ids.contains(&RecordId::NIL));
    }
}

#[test]
fn a_named_record_keeps_its_id_whatever_it_says_and_wherever_it_stands() {
    let a = read("let a = 1m\nbox b { height: 1m }\n");
    let b = read("box b { height: 2m, size: (1m, 1m) }\n\nlet x = 1m\nlet a = 7m\n");
    assert_eq!(id(&a, "a"), id(&b, "a"));
    assert_eq!(id(&a, "b"), id(&b, "b"));
    let c = read("group g {\n  box b\n}\n");
    assert_ne!(id(&a, "b"), id(&c, "b"));
}

#[test]
fn a_name_declared_twice_leaves_two_ids() {
    let b = read("let a = 1m\nlet a = 1m\nlet a = 1m\n");
    let ids = top(&b);
    assert_eq!(ids.len(), 3);
    assert!(ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2]);
    assert_eq!(ids[0], id(&read("let a = 1m\n"), "a"));
    assert!(b.diags.iter().all(|d| d.code == codes::E_NAME_DUP));
    // Of one name and one parent, in two scopes.
    let b = read("for i in 0..2 {\n  let a = 1m\n  box a\n}\n");
    assert_eq!(b.doc.records.len(), 3);
}

#[test]
fn an_unnamed_block_is_known_by_what_it_says() {
    let line = |n: usize| format!("window at {n}m\n");
    let five: String = (1..=5).map(line).collect();
    let a = read(&five);
    let b = read(&format!("window at 9m\n{five}"));
    assert_eq!(top(&b)[1..], top(&a)[..]);
    // One that changes becomes another one, and no other does.
    let c = read(&five.replace("3m", "8m"));
    let differ: Vec<usize> = (0..5).filter(|i| top(&a)[*i] != top(&c)[*i]).collect();
    assert_eq!(differ, [2]);
    // Two alike differ by their order.
    let d = read("window at 1m\nwindow at 1m\n");
    assert_eq!(top(&d)[0], top(&a)[0]);
    assert_ne!(top(&d)[0], top(&d)[1]);
}

#[test]
fn the_spacing_of_a_field_and_the_order_of_fields_are_not_content() {
    let a = read("window { width: 1m+2m, height: 1m }\nrequire 1<2\n");
    let b = read("window {\n  height: 1m\n  width: 1m + 2m\n}\n\n// why\nrequire 1 < 2\n");
    assert_eq!(top(&a), top(&b));
}

#[test]
fn a_loop_is_known_by_its_place_and_not_by_its_range_or_variable() {
    let a = read("for i in 0..3 {\n  box p at (i * 1m, 0)\n}\n");
    let b = read("for k in 0..9 {\n  box p at (k * 1m, 0)\n}\n");
    assert_eq!(a.ids, b.ids);
    let c = read("for i in 0..1 {\n  box q\n}\nfor k in 0..9 {\n  box p at (k * 1m, 0)\n}\n");
    assert_ne!(id(&c, "p"), id(&a, "p"));
}

#[test]
fn the_arms_of_an_if_and_unnamed_groups_too() {
    let a = read("if 1 < 2 {\n  box a\n} else {\n  box b\n}\ngroup {\n  box c\n}\n");
    let b = read("if 1 < 7 {\n  box a\n  box z\n} else {\n  box b { height: 1m }\n}\ngroup at (1m, 1m) {\n  box c\n}\n");
    for name in ["a", "b", "c"] {
        assert_eq!(id(&a, name), id(&b, name), "{name}");
    }
}

#[test]
fn a_reference_in_an_unnamed_block_is_content_by_id() {
    // Renaming what it names gives another record, so the content is another.
    let a = read("wall a\nwall b\nwindow in a\n");
    let b = read("wall a\nwall b\nwindow in b\n");
    assert_ne!(top(&a)[2], top(&b)[2]);
}

#[test]
fn a_record_that_is_written_with_its_id_keeps_it() {
    let one = spell_id(RecordId(77));
    let b = read(&format!("box {one}\nbox b on {one}\n"));
    assert_eq!(top(&b)[0], RecordId(77));
    assert_eq!(stored(named(&b.doc, "b"), "on"), one);
    assert!(b.diags.is_empty(), "{}", told(&b));
    // Of two with one id the first has it.
    let b = read(&format!("box {one}\nbox {one}\n"));
    assert_eq!(top(&b)[0], RecordId(77));
    assert_ne!(top(&b)[1], RecordId(77));
}

#[test]
fn the_header_says_which_document_it_is() {
    let b = read("//! orbit doc=0000000000000000000000000000002a\n\nlet a = 1m\n");
    assert_eq!(b.doc.id, DocId(42));
    for bad in ["zz", "00000000000000000000000000000000", "2a"] {
        let b = read(&format!("//! orbit doc={bad}\nlet a = 1m\n"));
        assert_eq!(b.doc.id, read("").doc.id, "{bad}");
    }
}

#[test]
fn bare_is_bare_with_the_built_in_kinds() {
    let doc = bare("m.oil", "let a = 1m\nlet b = a\n");
    let b = bare_with("m.oil", "let a = 1m\nlet b = a\n", catalog());
    assert_eq!(doc, b.doc);
}

// ---- The records ----

#[test]
fn the_nil_id_stands_for_a_statement_that_does_not_parse() {
    let b = read("let a = 1m\nlet = 3\nlet c = 1m\n");
    assert_eq!(b.ids.len(), 3);
    assert_eq!(b.ids[1], RecordId::NIL);
    assert_eq!(b.doc.records.len(), 2);
}

#[test]
fn records_have_their_parents_and_order() {
    let b = read("define d {\n  param p: Length = 1m\n  for i in 0..2 {\n    box x\n  }\n  symbol {\n    line from (0, 0) to (1m, 0)\n  }\n}\n");
    let d = id(&b, "d");
    let kids: Vec<&Record> = b.doc.order[&Some(d)]
        .iter()
        .map(|id| &b.doc.records[id])
        .collect();
    assert_eq!(kids[0].kind, RecordKind::Param);
    assert_eq!(kids[1].kind, RecordKind::For);
    assert_eq!(kids[2].kind, RecordKind::Section("symbol".into()));
    assert_eq!(named(&b.doc, "x").parent, Some(kids[1].id));
}

#[test]
fn of_a_field_given_twice_the_first_counts() {
    let b = read("chimney c { width: 1m, width: 2m }\n");
    assert_eq!(stored(named(&b.doc, "c"), "width"), "1m");
    assert_eq!(b.diags.len(), 1, "{}", told(&b));
}

// ---- The source map ----

fn texts<'a>(text: &'a str, spans: &[orbit_core::lang::Span]) -> Vec<&'a str> {
    spans
        .iter()
        .map(|s| &text[s.start as usize..s.end as usize])
        .collect()
}

#[test]
fn every_word_that_names_a_record_is_a_reference() {
    let text = "define d {\n  param w: Length = 1m\n  box b { height: w }\n}\n\
                d one { w: 2m }\nd two\ndefaults d { w: one.w }\nlet f(w) = w\nlet x = f(one.w) + f(two.b.top - two.b.top)\n";
    let b = good(text);
    let refs = |name: &str| b.map.refs.get(&id(&b, name)).map(|v| v.len()).unwrap_or(0);
    // Two blocks and the defaults have the kind.
    assert_eq!(refs("d"), 3);
    // `height: w`, `w: 2m`, `w:` in the defaults, and `one.w` twice. The argument of `f` is another `w`.
    let param = b
        .doc
        .records
        .values()
        .find(|r| r.kind == RecordKind::Param)
        .unwrap()
        .id;
    assert_eq!(b.map.refs[&param].len(), 5);
    assert_eq!(refs("one"), 2);
    assert_eq!(refs("two"), 2);
    assert_eq!(refs("f"), 2);
    assert_eq!(refs("b"), 2);
}

#[test]
fn the_text_of_a_reference_is_the_name_of_its_record() {
    for m in MODELS {
        let text = model(m);
        let b = read(&text);
        let mut count = 0;
        for (id, spans) in &b.map.refs {
            let r = &b.doc.records[id];
            let name = match r.kind {
                RecordKind::For => stored(r, "var").to_string(),
                _ => r.name.as_ref().unwrap().to_string(),
            };
            for word in texts(&text, spans) {
                assert_eq!(word, name, "{m}");
                count += 1;
            }
        }
        assert!(count > 10, "{m}: {count}");
        // The other way round: each id in the document stands in the map.
        let ids: usize = b
            .doc
            .records
            .values()
            .flat_map(|r| r.fields.values())
            .map(|f| f.value.as_ref().unwrap().0.matches('@').count())
            .sum();
        assert!(count >= ids, "{m}: {count} of {ids}");
    }
}

#[test]
fn names_and_statements_stand_where_the_map_says() {
    let text = "// note\nlet a = 1m\ngroup g {\n  box b on a_\n}\n";
    let b = read(text);
    assert_eq!(texts(text, &[b.map.names[&id(&b, "b")].clone()]), ["b"]);
    let whole = &b.map.statements[&id(&b, "a")];
    assert_eq!(
        texts(text, std::slice::from_ref(whole)),
        ["// note\nlet a = 1m"]
    );
    let (field, tokens) = &b.map.fields[&(id(&b, "b"), "on".into())];
    assert_eq!(texts(text, std::slice::from_ref(field)), ["on a_"]);
    assert_eq!(texts(text, tokens), ["a_"]);
}

#[test]
fn the_field_of_a_parameter_has_the_key_of_the_document() {
    let text = "define d {\n  param hand: left | right = left\n}\nd one { hand: up }\n";
    let b = read(text);
    let key = spell_id(id(&b, "hand"));
    let (field, _) = &b.map.fields[&(id(&b, "one"), key.as_str().into())];
    assert_eq!(texts(text, std::slice::from_ref(field)), ["hand: up"]);
    assert_eq!(place(&b.map, &b.diags[0]), "4:15 E-NAME-UNKNOWN");
}

// ---- Properties ----

/// Statements with a name each, none of which refers to another.
fn statement() -> impl Strategy<Value = String> {
    prop_oneof![
        (1..9u32).prop_map(|n| format!("window at {n}m\n")),
        (1..9u32).prop_map(|n| format!("box {{ height: {n}m }}\n")),
        (1..9u32).prop_map(|n| format!("require {n} < 3\n")),
        (1..9u32).prop_map(|n| format!("defaults wall {{ thickness: {n}m }}\n")),
    ]
}

proptest! {
    /// Any text gives a document, and the same one each time; the nodes, the ids and the records agree.
    #[test]
    fn any_text_gives_a_document(words in prop::collection::vec(prop::sample::select(vec![
        "let", "param", "define", "for", "if", "else", "group", "box", "wall", "require", "in", "on", "at", "a", "b",
        "self", "host", "=", ":", ",", "{", "}", "(", ")", "[", "]", ".", "..", "+", "-", "1m", "2", "\"s\"", "\n", "\n",
        "// c\n", "@00000000000000000000000001", "gable", "center", "left(", "Length", "|",
    ]), 0..60)) {
        let text = words.join(" ");
        let b = read(&text);
        let known = b.ids.iter().filter(|id| **id != RecordId::NIL).count();
        prop_assert_eq!(known, b.doc.records.len());
        prop_assert_eq!(&read(&text).doc, &b.doc);
        for r in b.doc.records.values() {
            prop_assert!(b.map.statements.contains_key(&r.id));
            prop_assert!(b.doc.order[&r.parent].contains(&r.id));
        }
        for d in &b.diags {
            let at = b.map.locate(d.at.as_ref().unwrap());
            prop_assert!(at.is_some(), "{:?}", d);
            let at = at.unwrap();
            prop_assert!(text.get(at.start as usize..at.end as usize).is_some(), "{:?}", at);
        }
    }

    /// "Inserting an unnamed window above five others changes no other window's id", nor does any other new statement.
    #[test]
    fn a_new_statement_changes_no_other_id(
        old in prop::collection::vec(statement(), 1..8),
        new in statement(),
        at in any::<prop::sample::Index>(),
    ) {
        let at = at.index(old.len() + 1);
        // One that says what another says counts on, so which of the two is the new one is not told apart.
        prop_assume!(!old.contains(&new));
        let before = top(&read(&old.concat()));
        let mut all = old.clone();
        all.insert(at, new);
        let mut after = top(&read(&all.concat()));
        after.remove(at);
        prop_assert_eq!(before, after);
    }
}

/// The id that is written for a statement without a name is the one its place gave it, and the next statement like it has
/// that place now.
#[test]
fn a_written_id_is_no_other_statement_s() {
    for text in ["wall", "group { wall w }"] {
        let b = read(&format!("{text}\n"));
        let first = b.ids[0].spelled();
        let word = text.split(' ').next().unwrap();
        let rest = text.strip_prefix(word).unwrap();
        let both = format!("{word} {first}{rest}\n{text}\n");
        let b = read(&both);
        let count = 2 * text.matches("wall").count() + 2 * text.matches("group").count();
        assert_eq!(b.doc.records.len(), count, "{both}");
        assert_eq!(b.ids[0].spelled(), first, "{both}");
    }
}
