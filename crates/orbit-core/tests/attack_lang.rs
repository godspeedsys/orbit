//! Adversarial tests of the language track: the lexer, the parser, bare documents, names, types, the printer and the
//! source map. Each test names the sentence of `docs/ARCHITECTURE.md` it holds the code to, and its expected values are
//! worked out from that sentence by hand, never copied from what the code prints.
//!
//! The first part holds the tests that found a defect; the second part holds the attacks the code withstood, kept as
//! regression tests.

mod lang_common;

use std::collections::BTreeSet;

use lang_common::catalog::catalog;
use lang_common::doc::*;
use lang_common::{clean, model, outline, MODELS};
use orbit_core::diag::Fix;
use orbit_core::doc::{Document, Op};
use orbit_core::expr::{BinOp, Node};
use orbit_core::ids::RecordId;
use orbit_core::lang::check::check;
use orbit_core::lang::expr::lexer::{lex, lex_value, Tok};
use orbit_core::lang::expr::text::spell_id;
use orbit_core::lang::{bare_with, parse_expr, print_with, Bare, Span};

// ---- Helpers ----

/// Sets the stored text of a field, as a change that did not come from text does.
fn set(doc: &mut Document, name: &str, key: &str, text: &str) {
    let id = named(doc, name).id;
    set_field(doc, id, key, text);
}

/// The text under the diagnostic of that code.
fn under<'t>(b: &Bare, text: &'t str, code: &str) -> &'t str {
    let d = b.diags.iter().find(|d| d.code == code);
    let d = d.unwrap_or_else(|| panic!("no {code} in\n{}", told(b)));
    let at = b.map.locate(d.at.as_ref().unwrap()).unwrap();
    &text[at.start as usize..at.end as usize]
}

/// The ids of the records of a text, in source order.
fn ids(file: &str, text: &str) -> Vec<RecordId> {
    bare_with(file, text, catalog()).ids
}

/// The line and the column, in characters, of a byte of a text. Both count from 1.
fn line_col(text: &str, start: u32) -> (u32, u32) {
    let before = &text[..start as usize];
    let line = before.matches('\n').count() as u32 + 1;
    let from = before.rfind('\n').map_or(0, |i| i + 1);
    let col = before[from..].chars().filter(|c| *c != '\u{feff}').count() as u32 + 1;
    (line, col)
}

/// What is wrong with the source map of a text, by the words of 2.8: spans are "bytes in the file" with their line and
/// column, a name span holds the name, a reference span holds the name of what it means, and a field has "one span per
/// token of its canonical form".
fn map_faults(text: &str) -> Vec<String> {
    let b = read(text);
    let mut out = Vec::new();
    let span = |what: String, s: &Span| -> Vec<String> {
        let (from, to) = (s.start as usize, s.end as usize);
        if from > to || to > text.len() || !text.is_char_boundary(from) || !text.is_char_boundary(to) {
            return vec![format!("{what}: {s:?} is no span of the text")];
        }
        let mut out = Vec::new();
        if line_col(text, s.start) != (s.line, s.col) {
            let (line, col) = line_col(text, s.start);
            out.push(format!("{what}: says {}:{}, and the text has it at {line}:{col}", s.line, s.col));
        }
        if &*s.file != "test.oil" {
            out.push(format!("{what}: file {:?}", s.file));
        }
        out
    };
    let slice = |s: &Span| text.get(s.start as usize..s.end as usize).unwrap_or("");
    for (id, s) in &b.map.statements {
        out.extend(span(format!("statement {id:?}"), s));
    }
    for (id, s) in &b.map.names {
        out.extend(span(format!("name {id:?}"), s));
        let name = b.doc.records.get(id).and_then(|r| r.name.clone());
        if name.as_deref() != Some(slice(s)) {
            out.push(format!("the name span of {name:?} holds {:?}", slice(s)));
        }
    }
    for (id, spans) in &b.map.refs {
        let r = b.doc.records.get(id);
        let name = r.and_then(|r| r.name.clone());
        let var = r.and_then(|r| r.fields.get("var")).and_then(|f| f.value.clone());
        for s in spans {
            out.extend(span(format!("reference to {id:?}"), s));
            let got = slice(s);
            if r.is_some() && name.as_deref() != Some(got) && var.as_ref().map(|v| &*v.0) != Some(got) {
                out.push(format!("a reference to {name:?} holds {got:?}"));
            }
        }
    }
    for ((id, key), (whole, tokens)) in &b.map.fields {
        out.extend(span(format!("field {key}"), whole));
        let mut last = 0;
        for t in tokens {
            out.extend(span(format!("token of {key}"), t));
            if t.start < last {
                out.push(format!("the tokens of {key} are out of order"));
            }
            last = t.end;
        }
        let stored = b.doc.records.get(id).and_then(|r| r.fields.get(key));
        let counted = !key.is_empty();
        if let Some(v) = stored.and_then(|f| f.value.clone()).filter(|_| counted) {
            let count = lex_value(&v.0).tokens.len();
            if count != tokens.len() {
                out.push(format!(
                    "field {key}: {} token spans, and its stored form {:?} has {count} tokens",
                    tokens.len(),
                    v.0
                ));
            }
        }
    }
    for id in b.ids.iter().filter(|id| **id != RecordId::NIL) {
        if !b.map.statements.contains_key(id) {
            out.push(format!("no statement span for {id:?}"));
        }
    }
    for d in &b.diags {
        match d.at.as_ref().and_then(|l| b.map.locate(l)) {
            None => out.push(format!("{} has no place", d.code)),
            Some(s) => out.extend(span(format!("{} {:?}", d.code, d.message), &s)),
        }
    }
    out
}

// =====================================================================================================================
// Part 1: defects. Every test here fails on the code as delivered.
// =====================================================================================================================

/// 2.4: "**Every reference to something the author declared is an id.** That holds for a block, …" and `Step::Child` is
/// "a record of a definition's body seen from outside". A group is no definition: its member is one record with one id,
/// and `g.w` is only how the printer writes that id where the bare name is out of scope ("it writes a qualified path
/// where one exists (`g.w`)").
#[test]
fn a_reference_to_a_group_member_is_stored_as_the_members_id() {
    let b = good("group g {\n  box w\n}\nbox v on g.w\n");
    let w = spell_id(named(&b.doc, "w").id);
    assert_eq!(stored(named(&b.doc, "v"), "on"), w);
}

/// 2.4, the round-trip property: "for every reachable document `d`, importing `print(d)` into `d` yields an empty
/// change". A document whose field holds the member's id (`orbit set`, the builder, or a `Move` of `w` into the group
/// all make one) prints `g.w`; reading that back must give the same field, not another spelling of it.
#[test]
fn print_then_read_keeps_a_reference_to_a_group_member() {
    let b = good("group g {\n  box w\n}\nbox v on g.w\n");
    let w = spell_id(named(&b.doc, "w").id);
    let mut doc = b.doc.clone();
    set(&mut doc, "v", "on", &w);
    let text = plain(&printed(&doc));
    assert!(text.contains("box v on g.w\n"), "{text}");
    let again = good(&text);
    assert_eq!(stored(named(&again.doc, "v"), "on"), w);
}

/// A consequence of the two-id form: the reference dies with the group although its target lives. 2.4: "Names are
/// presentation"; a reference is the id of what it means, and that record is live here (10.2: "A record is live when its
/// own flag and every ancestor's flag are clear").
#[test]
fn a_reference_to_a_live_block_does_not_dangle_when_its_old_group_goes() {
    let b = good("group g {\n  box w\n}\nbox v on g.w\n");
    let (g, w) = (named(&b.doc, "g").id, named(&b.doc, "w").id);
    let moved = Fix {
        title: "move w out and delete g".into(),
        ops: vec![
            Op::Move {
                id: w,
                parent: None,
                after: Some(g),
            },
            Op::Delete { id: g },
        ],
    };
    let doc = apply(&b.doc, &moved);
    let found: Vec<String> = check(&doc, catalog())
        .iter()
        .map(|d| format!("{} {}", d.code, d.message))
        .collect();
    assert!(found.is_empty(), "{found:?}\n{}", printed(&doc));
}

/// 9.1: "marks: … `12'-0 1/2"` …. The formatter always prints `12'-6 1/2"`." The units rule states the forms, "which are
/// also exactly what the lexer reads back (9.1)": "**the whole-inch digit is always printed when feet are**
/// (`12'-0 1/2"`, never `12'-1/2"`)"; its checked value is "3.6703 m is `12'-0 1/2"`".
#[test]
fn feet_and_a_fraction_of_an_inch_keep_the_whole_inch_digit() {
    assert_eq!(canon("let n = 12'-0 1/2\"\n"), "let n = 12'-0 1/2\"\n");
    // The same value however it was typed.
    assert_eq!(canon("let n = 144 1/2\"\n"), "let n = 12'-0 1/2\"\n");
    assert_eq!(canon("let n = 1'-0 1/16\"\n"), "let n = 1'-0 1/16\"\n");
}

/// 2.2: "Comparison requires equal dimensions." Whether two values may be compared cannot depend on which of them stands
/// on the left. (`compare` in `typecheck.rs` tests `fits(a) && similar || fits(b)`, so the guard holds for one side.)
#[test]
fn equality_is_typed_the_same_from_both_sides() {
    let doc = "level ground at 0\nwall shell on ground along rect(8m, 6m)\nbox bx on ground\n";
    let verdict = |a: &str, b: &str| {
        let found = codes(&format!("{doc}let t = {a} == {b}\n"));
        assert!(found.len() <= 1, "{a} == {b}: {found:?}");
        found.first().map(|c| c.split(' ').nth(1).unwrap().to_string())
    };
    let mut uneven = Vec::new();
    for (a, b) in [
        ("slope(35deg)", "35deg"),
        ("left(1m)", "1m"),
        ("bx.sw", "(1m, 2m)"),
        ("toward(bx.sw)", "30deg"),
    ] {
        let (one, other) = (verdict(a, b), verdict(b, a));
        if one != other {
            uneven.push(format!("`{a} == {b}` gives {one:?}, and `{b} == {a}` gives {other:?}"));
        }
    }
    assert!(uneven.is_empty(), "{}", uneven.join("\n"));
}

/// 9.1: "Statements end at a newline. A line that begins with a relation word not followed by a colon continues the
/// previous statement". `in` is a relation word, and the rule names no kind of statement.
#[test]
fn a_line_that_begins_with_in_continues_a_for() {
    let broken = clean("for i\n  in 0..3 {\n  box b\n}\n");
    let whole = clean("for i in 0..3 {\n  box b\n}\n");
    assert_eq!(outline(&broken.body), outline(&whole.body));
}

/// The same rule for the header of a definition (9.4: `define casement in wall as window {`).
#[test]
fn a_line_that_begins_with_in_continues_a_define() {
    let broken = clean("define casement\n  in wall as window {\n  param width: Length = 90cm\n}\n");
    let whole = clean("define casement in wall as window {\n  param width: Length = 90cm\n}\n");
    assert_eq!(outline(&broken.body), outline(&whole.body));
}

/// 10.1: "An unnamed record that has children (`for`, `if`, `else`, an unnamed group) is `H(parent id, kind, ordinal
/// among its unnamed siblings of that kind)`, so editing a loop's range does not re-identify what is inside it. A `for` is
/// identified this way and never by its variable." The rule goes by the kind of the record, and a loop whose body is
/// still empty is a `for` too: giving it its first statement, or editing its range, must not change its id.
#[test]
fn a_for_with_an_empty_body_is_identified_by_its_ordinal_too() {
    let first = |text: &str| ids("test.oil", text)[0];
    let empty = first("for i in 0..3 { }\n");
    assert_eq!(empty, first("for i in 0..9 { }\n"), "its range was edited");
    assert_eq!(empty, first("for j in 0..3 { }\n"), "its variable was renamed");
    assert_eq!(empty, first("for i in 0..3 {\n  box b\n}\n"), "it got its first statement");
}

/// The same for the other records the sentence names.
#[test]
fn an_if_and_an_unnamed_group_with_empty_bodies_are_identified_by_their_ordinal_too() {
    let first = |text: &str| ids("test.oil", text)[0];
    assert_eq!(first("if true { }\n"), first("if false { }\n"));
    assert_eq!(first("if true { }\n"), first("if true {\n  box b\n}\n"));
    assert_eq!(first("group { }\n"), first("group at (1m, 1m) { }\n"));
    assert_eq!(first("group { }\n"), first("group {\n  box b\n}\n"));
}

/// 2.8: `SourceMap.fields` holds "the field, and one span per token of its canonical form", which is what lets "a `Loc`
/// map to an exact line and column in the author's own file". A trailing comma is reported (`E-PARSE`) and left out of
/// the stored form, but its span stays in the map, so every later diagnostic of the field points one token to the left.
#[test]
fn a_trailing_comma_does_not_move_the_diagnostics_behind_it() {
    for text in [
        "let a = min(1, 2,) + nothing\n",
        "let a = [1, 2,] == nothing\n",
        "let a = (1m, 2m,) + nothing\n",
    ] {
        let b = read(text);
        assert_eq!(under(&b, text, "E-NAME-UNKNOWN"), "nothing", "{text}");
    }
}

/// The same sentence for the `args` of a function (2.6: "`args` (*syntax*: the argument names)"): the stored form
/// `a, b` has three tokens.
#[test]
fn the_arguments_of_a_function_have_one_span_for_each_token() {
    let b = good("let f(a, b) = a + b\n");
    let f = named(&b.doc, "f");
    let tokens = lex_value(stored(f, "args")).tokens.len();
    assert_eq!(tokens, 3, "{:?}", stored(f, "args"));
    let (_, spans) = &b.map.fields[&(f.id, "args".into())];
    assert_eq!(spans.len(), tokens);
}

/// 2.8: "a `Loc` maps to an exact line and column in the author's own file". `Span.col` counts characters
/// (`sourcemap.rs`; `columns_count_characters` in `lang_tree.rs`), but the place behind a token is found by adding the
/// token's length in bytes.
#[test]
fn the_column_behind_a_token_with_letters_outside_ascii_counts_characters() {
    // l e t _ a _ = _ m i n ( " é é é " : 17 characters, so what is missing is missing at column 18.
    let text = "let a = min(\"ééé\"\n";
    let (b, d) = only(text);
    assert_eq!(d.code, "E-PARSE");
    let at = b.map.locate(d.at.as_ref().unwrap()).unwrap();
    assert_eq!(at.start as usize, text.len() - 1);
    assert_eq!((at.line, at.col), (1, 18));
}

/// 2.4: "`Invalid(text)`: field text that the reader's grammar cannot parse (it can arrive by sync from a malformed or
/// newer peer). It … prints as `invalid("…")`, which the parser stores back as the same text."
#[test]
fn text_that_does_not_parse_comes_back_as_the_same_text() {
    for bad in ["1 +", "a \"b", "back\\slash", "x\ny", "1 +\n  2 +"] {
        let b = good("box v { height: 1m }\n");
        let mut doc = b.doc.clone();
        set(&mut doc, "v", "height", bad);
        let text = plain(&printed(&doc));
        let again = read(&text);
        assert_eq!(stored(named(&again.doc, "v"), "height"), bad, "printed as:\n{text}");
    }
}

/// 2.8: fixes are "machine-applicable", and 9.5 builds the loop of correcting from diagnostics on them. A fix that is
/// offered must not trade its mistake for another one. The fix of `facing 30deg` writes `rotated 30deg` whatever the kind
/// is; an `elevation` takes no `rotated` (its `facing` is its own parameter of type `Dir`), so the fix leaves `E-RELATION`.
#[test]
fn the_fix_of_facing_with_an_angle_leaves_no_mistake() {
    let (b, d) = only("elevation e facing 30deg\n");
    for fix in &d.fixes {
        let text = plain(&printed(&apply(&b.doc, fix)));
        let again = read(&text);
        assert!(again.diags.is_empty(), "the fix {:?} gives\n{text}{}", fix.title, told(&again));
    }
}

// =====================================================================================================================
// Part 2: attacks the code withstood.
// =====================================================================================================================

// ---- 9.1 and 2.2: literals ----

/// 2.2: "Literals are exact rationals (1 in is exactly 0.0254 m)". Each value is worked out by hand in metres.
#[test]
fn lengths_are_exact_rationals_of_a_metre() {
    let table: [(&str, i128, i128); 14] = [
        ("3.5m", 7, 2),
        ("350cm", 7, 2),
        ("3500mm", 7, 2),
        // 150 in * 0.0254
        ("12ft 6in", 381, 100),
        ("12'6\"", 381, 100),
        ("12' 6\"", 381, 100),
        ("12'-6\"", 381, 100),
        ("12ft-6in", 381, 100),
        // 6.5 in * 0.0254
        ("6 1/2in", 1651, 10000),
        ("6 1/2\"", 1651, 10000),
        // 150.5 in * 0.0254
        ("12'-6 1/2\"", 38227, 10000),
        // 144.5 in * 0.0254; the units rule says "3.6703 m is `12'-0 1/2\"`"
        ("12'-0 1/2\"", 36703, 10000),
        // 0.0254 / 16
        ("1/16in", 127, 80000),
        // 0.75 in * 0.0254
        ("3/4\"", 381, 20000),
    ];
    for (text, num, den) in table {
        let l = lex_value(text);
        assert!(l.problems.is_empty(), "{text}: {:?}", l.problems);
        let [token] = l.tokens.as_slice() else {
            panic!("{text}: {:?}", l.tokens);
        };
        let Tok::Len(len) = &token.tok else {
            panic!("{text}: {:?}", token.tok);
        };
        assert_eq!(i128::from(len.num) * den, num * i128::from(len.den), "{text}: {len:?}");
    }
}

/// 9.1: "A hyphen with no spaces between feet and inches is part of the literal; with spaces it is subtraction."
#[test]
fn a_hyphen_with_spaces_is_subtraction() {
    let (one, diags) = parse_expr("12'-6\"");
    assert!(diags.is_empty() && matches!(one.node, Node::Len(_)), "{one:?}");
    let (two, diags) = parse_expr("12' - 6\"");
    assert!(diags.is_empty(), "{diags:?}");
    let Node::Binary(BinOp::Sub, a, b) = &two.node else {
        panic!("{two:?}");
    };
    assert!(matches!(a.node, Node::Len(_)) && matches!(b.node, Node::Len(_)));
}

/// 9.1: "`6 in` with a space is `E-UNIT-SPACE`", and the relation word `in` after a number is no unit.
#[test]
fn a_unit_behind_a_space_is_reported_and_the_clause_in_is_not() {
    assert_eq!(codes("box b { height: 6 in }\n"), ["1:17 E-UNIT-SPACE"]);
    let clause = lex("window at 0 in shell.south\n");
    assert!(clause.problems.is_empty(), "{:?}", clause.problems);
    assert!(clause.tokens.iter().any(|t| t.tok == Tok::Int(0)));
}

/// 9.1: a record id is "`@` followed by exactly 26 characters of lower-case Crockford base 32 …, so the first character
/// is `0` to `7`. Any other spelling is not an id (`E-PARSE` in text".
#[test]
fn only_one_spelling_is_a_record_id() {
    let id = |text: &str| {
        let l = lex_value(text);
        (matches!(l.tokens.first().map(|t| &t.tok), Some(Tok::Id(_))), l.problems.len())
    };
    assert_eq!(id("@00000000000000000000000001"), (true, 0));
    assert_eq!(id("@7zzzzzzzzzzzzzzzzzzzzzzzzz"), (true, 0));
    for bad in [
        "@80000000000000000000000000",  // the two spare high bits are not zero
        "@0000000000000000000000000i",  // i is no Crockford letter
        "@0000000000000000000000000l",
        "@0000000000000000000000000o",
        "@0000000000000000000000000u",
        "@0000000000000000000000000A",  // lower case only
        "@0000000000000000000000000",   // 25 characters
        "@000000000000000000000000001", // 27 characters
    ] {
        let (is_id, problems) = id(bad);
        assert!(!is_id && problems > 0, "{bad}");
    }
}

// ---- 10.1: the ids of a bare file ----

/// 10.1: a bare file "gets deterministic ids, a pure function of its text. The root is the hash of the file's name."
#[test]
fn ids_are_a_function_of_the_text_and_of_the_files_name() {
    let text = model("starter");
    assert_eq!(ids("a.oil", &text), ids("a.oil", &text));
    let (a, b) = (ids("a.oil", "box a\n"), ids("b.oil", "box a\n"));
    assert_ne!(a, b);
    // Ids cannot collide.
    let many: String = (0..300).map(|i| format!("box {{ height: {}m }}\n", i % 7)).collect();
    let all = ids("a.oil", &many);
    assert_eq!(all.iter().collect::<BTreeSet<_>>().len(), 300);
}

/// 10.1: "editing a loop's range does not re-identify what is inside it. A `for` is identified this way and never by its
/// variable."
#[test]
fn editing_a_loop_re_identifies_nothing_inside_it() {
    let was = ids("t.oil", "for i in 0..3 {\n  box { height: 1m }\n  box named\n}\n");
    assert_eq!(was.len(), 3);
    assert_eq!(was, ids("t.oil", "for i in 0..9 {\n  box { height: 1m }\n  box named\n}\n"));
    assert_eq!(was, ids("t.oil", "for j in 0..3 {\n  box { height: 1m }\n  box named\n}\n"));
    // An `if` and an unnamed group are records of the same sort.
    let was = ids("t.oil", "if true {\n  box { height: 1m }\n}\n");
    assert_eq!(was, ids("t.oil", "if false {\n  box { height: 1m }\n}\n"));
    let was = ids("t.oil", "group {\n  box { height: 1m }\n}\n");
    assert_eq!(was, ids("t.oil", "group at (1m, 1m) {\n  box { height: 1m }\n}\n"));
}

/// 10.1: "inserting an unnamed window above five others changes no other window's id."
#[test]
fn an_unnamed_block_inserted_above_five_others_changes_no_other_id() {
    let head = "level ground at 0\nwall shell on ground along rect(8m, 6m)\n";
    let five: String = (1..=5)
        .map(|i| format!("window in shell.south at left({i}m)\n"))
        .collect();
    let was = ids("t.oil", &format!("{head}{five}"));
    let now = ids("t.oil", &format!("{head}window in shell.north at center\n{five}"));
    assert_eq!(was.len(), 7);
    assert_eq!(now.len(), 8);
    assert_eq!(&was[..2], &now[..2]);
    assert_eq!(&was[2..], &now[3..]);
    assert!(!was.contains(&now[2]));
}

/// 10.1: a name "declared twice, which is `E-NAME-DUP` and still leaves each record its own id"; 3.1 rule 6:
/// "`E-NAME-DUP` on the later one; … and references mean the first."
#[test]
fn a_name_declared_twice_leaves_each_record_its_own_id() {
    let text = "box a { height: 1m }\nbox a { height: 2m }\nbox v on a\n";
    let b = read(text);
    assert_eq!(codes(text), ["2:1 E-NAME-DUP"]);
    assert_ne!(b.ids[0], b.ids[1]);
    assert_eq!(stored(named(&b.doc, "v"), "on"), spell_id(b.ids[0]));
}

// ---- 3.1: names ----

/// 3.1 rule 1: a control scope "holds exactly the loop variable and the `let`s declared directly in it, visible only
/// inside it"; it "is opened by a `for` and by each arm of an `if`".
#[test]
fn the_let_of_one_arm_is_not_seen_from_the_other() {
    let text = "if true {\n  let k = 1m\n  box a { height: k }\n} else {\n  box b2 { height: k }\n}\n";
    // Line 5 is `  box b2 { height: k }`: the `k` is its 20th character.
    assert_eq!(codes(text), ["5:20 E-NAME-UNKNOWN"]);
    good("if true {\n  let k = 1m\n  box a { height: k }\n} else {\n  let k = 2m\n  box b2 { height: k }\n}\n");
}

/// 3.1 rule 1: "Two sibling loops may therefore both use `i`, and a helper `let` may be declared in each."
#[test]
fn two_sibling_loops_use_one_variable_and_one_helper_name() {
    let text = "for i in 0..3 {\n  let k = i * 1m\n  box p { height: k + 1m }\n}\nfor i in 0..3 {\n  let k = i * 2m\n  box q { height: k + 1m }\n}\n";
    let b = good(text);
    // Each `k` means the `let` of its own loop.
    let lets: Vec<RecordId> = b
        .doc
        .records
        .values()
        .filter(|r| r.name.as_deref() == Some("k"))
        .map(|r| r.id)
        .collect();
    assert_eq!(lets.len(), 2);
    let uses = |name: &str| {
        let r = b.doc.records.values().find(|r| r.name.as_deref() == Some(name)).unwrap();
        let text = stored(r, "height").to_string();
        let own = lets.iter().filter(|id| b.doc.records[*id].parent == r.parent);
        let own = own.filter(|id| text.contains(&spell_id(**id))).count();
        let any = lets.iter().filter(|id| text.contains(&spell_id(**id))).count();
        (own, any)
    };
    assert_eq!((uses("p"), uses("q")), ((1, 1), (1, 1)));
}

/// 3.1 rule 1: "Anywhere else `p` is a list and is indexed … Too few indices for where the referrer stands is
/// `E-REF-INDEX`"; "`g.w` reaches the block named `w` inside the named group".
#[test]
fn a_block_made_by_a_loop_is_a_list_from_outside_it() {
    let loop_ = "for i in 0..3 {\n  box p { height: 1m }\n}\n";
    assert_eq!(codes(&format!("{loop_}box q on p\n")), ["4:10 E-REF-INDEX"]);
    good(&format!("{loop_}box q on p[0]\n"));
    // Inside the iteration that declares it, `p` is that iteration's own instance.
    good("for i in 0..3 {\n  box p { height: 1m }\n  box r on p\n}\n");
    // Through a group the rule is the same.
    let group = "group g {\n  for i in 0..3 {\n    box p { height: 1m }\n  }\n}\n";
    assert_eq!(codes(&format!("{group}box q on g.p\n")), ["6:10 E-REF-INDEX"]);
    good(&format!("{group}box q on g.p[0]\n"));
}

/// 3.1 rule 5: "**Call syntax never means a block:** `f(…)` resolves among the `let` functions in scope and the built-ins
/// only." 9.3: "The complete list; anything else is `E-NAME-UNKNOWN`."
#[test]
fn call_syntax_never_means_a_block_or_a_value() {
    assert_eq!(codes("box b\nlet c = b(1)\n"), ["2:9 E-NAME-UNKNOWN"]);
    assert_eq!(codes("let a = 3\nlet c = a(1)\n"), ["2:9 E-NAME-UNKNOWN"]);
    assert_eq!(codes("let c = hypot(3m, 4m)\n"), ["1:9 E-NAME-UNKNOWN"]);
    // A `let` that is no function does not capture the built-in it is named like; it draws the warning where it stands.
    assert_eq!(codes("let rect = 3\nlet r = rect(1m, 2m)\n"), ["1:1 W-SHADOW-BUILTIN"]);
}

/// 3.1 rule 3: "both arms of `if c then a else b` are read with the type expected of the whole, and the operand across
/// `==` or `!=` from an enum-typed value is read as that enum".
#[test]
fn the_expected_type_carries_through_an_if_and_across_an_equality() {
    let head = "level ground at 0\nwall shell on ground along rect(8m, 6m)\n";
    good(&format!("{head}let steep = true\nroof r on shell {{ shape: if steep then gable else hip }}\n"));
    let door = format!("{head}door d in shell.south {{ style: cased }}\n");
    good(&format!("{door}if d.style == cased {{\n  box b\n}}\n"));
    good(&format!("{door}if cased != d.style {{\n  box b\n}}\n"));
    assert_eq!(
        codes(&format!("{door}if d.style == \"cased\" {{\n  box b\n}}\n")),
        ["4:15 E-ENUM-QUOTED"]
    );
}

/// 3.1: "a record that arrives by sync, by `orbit set` or by the builder is checked exactly as one that arrives by
/// import." The stored document of each text has the mistakes the text has.
#[test]
fn a_stored_document_has_the_mistakes_its_text_has() {
    let head = "level ground at 0\nlevel loft at 2.7m\nwall shell on ground along rect(8m, 6m) { height: 2.7m }\nlet run = 6m\n";
    for (text, want) in [
        ("box b { height: nothing }\n", "E-NAME-UNKNOWN"),
        ("box b { height: 3 }\n", "E-UNIT-MISSING"),
        ("window in shell.south { width: width }\n", "E-NAME-SELF"),
        ("roof r on shell { shape: \"gable\" }\n", "E-ENUM-QUOTED"),
        ("box b { height: loft }\n", "E-TYPE-ELEV"),
        ("window on shell.south\n", "E-RELATION"),
        ("rof r on shell\n", "E-KIND-UNKNOWN"),
        ("box b { height: 1m, top: 2m }\n", "E-PARAM-BOTH"),
        ("for i in 0..3 {\n  box p { height: 1m }\n}\nbox q on p\n", "E-REF-INDEX"),
        ("let a = 1\nbox a\n", "E-NAME-DUP"),
        ("roof r on shell { pitch: 9/12 }\n", "E-TYPE"),
        ("window in shell.front\n", "E-ANCHOR"),
        ("box b { height: floor(run / 1.2) * 1m }\n", "E-TYPE"),
    ] {
        let b = read(&format!("{head}{text}"));
        let from_text: Vec<&str> = b.diags.iter().map(|d| d.code).collect();
        let from_doc: Vec<&str> = check(&b.doc, catalog()).iter().map(|d| d.code).collect();
        assert_eq!(from_text, [want], "{text}");
        assert_eq!(from_doc, [want], "{text}");
    }
}

// ---- 9.5: the fixes ----

/// 9.5: "`width: 3.5` | `E-UNIT-MISSING`; fix `3.5m` when the document is metric, `3.5ft` when imperial", and five more
/// rows of the table, each with the text its fix must give.
#[test]
fn the_fixes_of_the_table_give_the_text_the_table_says() {
    let head = "level ground at 0\nwall shell on ground along rect(8m, 6m)\n";
    let last = |text: String| text.lines().last().unwrap().to_string();
    let metric = format!("document {{ units: metric }}\n{head}window in shell.south {{ width: 3.5 }}\n");
    assert_eq!(last(fixed(&metric)), "window in shell.south { width: 3.5m }");
    let imperial = format!("document {{ units: imperial }}\n{head}window in shell.south {{ width: 3.5 }}\n");
    assert_eq!(last(fixed(&imperial)), "window in shell.south { width: 3.5ft }");
    for (wrong, right) in [
        ("window in shell.south { height: width * 2 }", "window in shell.south { height: self.width * 2 }"),
        ("roof top on shell { shape: \"gable\" }", "roof top on shell { shape: gable }"),
        ("roof top on shell { pitch: 9/12 }", "roof top on shell { pitch: 9:12 }"),
        ("rof top on shell", "roof top on shell"),
        ("window on shell.south", "window in shell.south"),
    ] {
        assert_eq!(last(fixed(&format!("{head}{wrong}\n"))), right);
    }
}

// ---- 2.4 and 2.8: the printer and the source map ----

/// 2.4: "If it does not (the target is shadowed, …) it writes … the literal `@id`, which is valid OIL, with
/// `W-REF-OPAQUE` and a rename fix."
#[test]
fn a_shadowed_target_is_written_by_its_id_with_a_rename_as_the_fix() {
    let b = good("let k = 1m\nfor i in 0..2 {\n  let j = 2m\n  box p { height: k }\n}\n");
    let outer = spell_id(b.ids[0]);
    let mut doc = b.doc.clone();
    let j = named(&doc, "j").id;
    // A rename that did not come from the text: the inner `let` now hides the outer one where `p` stands.
    set_name(&mut doc, j, Some("k"));
    let out = print_with(&doc, "test.oil", catalog());
    assert!(out.base.text.contains(&format!("box p {{ height: {outer} }}")), "{}", out.base.text);
    let [d] = out.diags.as_slice() else {
        panic!("{:?}", out.diags);
    };
    assert_eq!(d.code, "W-REF-OPAQUE");
    assert!(d.fixes.iter().any(|f| matches!(f.ops.as_slice(), [Op::SetName { .. }])));
}

/// 2.4: "If the target is unnamed, the printer writes a synthesised name (`window_3`) for it at both the declaration and
/// the use". The name it makes up must not be one that is taken.
#[test]
fn an_unnamed_target_gets_a_name_that_is_free() {
    let b = good("box a\nbox box_1\nbox v on a\n");
    let mut doc = b.doc.clone();
    let a = named(&doc, "a").id;
    set_name(&mut doc, a, None);
    let text = plain(&printed(&doc));
    let again = good(&text);
    // Three blocks with three names, and `v` stands on the one that was `a`, the first of the text.
    let names: BTreeSet<String> = again
        .doc
        .records
        .values()
        .filter_map(|r| r.name.as_ref().map(|n| n.to_string()))
        .collect();
    assert_eq!(names.len(), 3, "{text}");
    assert!(names.contains("box_1") && names.contains("v"));
    assert_eq!(stored(named(&again.doc, "v"), "on"), spell_id(again.ids[0]));
}

/// 2.8: spans are "bytes in the file" with a line and a column, `names` holds "the name token of each named statement",
/// `refs` "every token that resolved to that record", `fields` "one span per token of its canonical form". Checked on
/// the three models, as written, with Windows line ends, and as the printer writes them.
#[test]
fn the_source_maps_of_the_models_say_where_things_are() {
    for name in MODELS {
        let text = model(name);
        assert_eq!(map_faults(&text), Vec::<String>::new(), "{name}");
        let windows = text.replace('\n', "\r\n");
        assert_eq!(map_faults(&windows), Vec::<String>::new(), "{name} with CRLF");
        assert_eq!(map_faults(&canon(&text)), Vec::<String>::new(), "{name} printed");
    }
}

/// The same on texts with mistakes, letters outside ASCII, a byte order mark and tabs: every diagnostic has a place, and
/// the place is where the text has it.
#[test]
fn diagnostics_point_into_the_text() {
    for (text, code, want) in [
        ("// é\nbox b { label: \"é\", height: 3 }\n", "E-UNIT-MISSING", "3"),
        ("box b { label: \"日本語\", height: nothing }\n", "E-NAME-UNKNOWN", "nothing"),
        ("\u{feff}box b { height: 3 }\n", "E-UNIT-MISSING", "3"),
        ("box b {\r\n  height: 3\r\n}\r\n", "E-UNIT-MISSING", "3"),
        ("box b {\n\theight: 3\n}\n", "E-UNIT-MISSING", "3"),
        ("let a = [1,\n  2,\n  nothing]\n", "E-NAME-UNKNOWN", "nothing"),
        ("let a = 12'-6 1/2\" + nothing\n", "E-NAME-UNKNOWN", "nothing"),
        ("let a = 12ft 6in + nothing\n", "E-NAME-UNKNOWN", "nothing"),
        ("let a = [1, // c\n 2] == nothing\n", "E-NAME-UNKNOWN", "nothing"),
        ("column c through nothing, other\n", "E-NAME-UNKNOWN", "nothing"),
        ("if true {\n  box a\n} else if other {\n  box b\n}\n", "E-NAME-UNKNOWN", "other"),
    ] {
        let b = read(text);
        assert_eq!(under(&b, text, code), want, "{text}");
        assert_eq!(map_faults(text), Vec::<String>::new(), "{text}");
    }
}

// ---- Arbitrary text ----

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// One to three edits of the kind a slip of the hand or a model makes.
fn mutate(rng: &mut Rng, text: &str) -> String {
    const BITS: &[&str] = &[
        "{", "}", "(", ")", "[", "]", ",", ":", ".", "..", "\"", "'", "@", "#", "\n", " ", "-", "/", "//", "=", "==",
        "in", "on", "at", "for", "if", "else", "let", "param", "define", "group", "self", "host", "1", "0", "m",
        "12'-6\"", "1/2", "é", "\u{feff}", "\r", "\t", "|", "<", ">", "&", "*", "+", "%", "auto", "none", "not", "then",
        "@00000000000000000000000001", "invalid(\"", "\\", "9:12", "through", "to", "from", "as", "void", "symbol",
        "require", "defaults",
    ];
    let mut chars: Vec<char> = text.chars().collect();
    for _ in 0..1 + rng.below(3) {
        if chars.is_empty() {
            break;
        }
        let at = rng.below(chars.len());
        match rng.below(6) {
            0 => {
                chars.remove(at);
            }
            1 => {
                let bit = BITS[rng.below(BITS.len())];
                for (i, c) in bit.chars().enumerate() {
                    chars.insert(at + i, c);
                }
            }
            2 => {
                let to = rng.below(chars.len());
                chars.swap(at, to);
            }
            3 => {
                let len = rng.below(40).min(chars.len() - at);
                chars.drain(at..at + len);
            }
            4 => {
                let len = rng.below(40).min(chars.len() - at);
                let piece: Vec<char> = chars[at..at + len].to_vec();
                let to = rng.below(chars.len());
                for (i, c) in piece.into_iter().enumerate() {
                    chars.insert(to + i, c);
                }
            }
            _ => chars.truncate(at),
        }
    }
    chars.into_iter().collect()
}

/// No text makes the reader or the printer panic, every diagnostic has a place in the text, and for a text without a
/// syntax error "`print` after that import is a fixed point" (2.4). The texts are the models and one file that uses every
/// statement form, each damaged in one to three places; the seed is fixed, so a failure repeats.
#[test]
fn damaged_text_is_read_and_printed_without_a_panic() {
    let mut seeds: Vec<String> = MODELS.iter().map(|m| model(m)).collect();
    seeds.push(
        "define casement in wall as window {\n  param width: Length(40cm..2.4m) = 90cm { step: 5cm }\n  param hand: left | right = left { handed: true }\n  let depth = min(host.thickness, 12cm)\n  let hinge_x = if hand == left then 0 else width\n  require width <= 2 * 1m, \"m\"\n  void { profile: rect(width, 1m) }\n  solid frame {\n    shape: box(width, depth, 1m) - box(width - 2cm, depth, 1m, at: (1cm, 0, 1cm))\n    material: timber\n  }\n  symbol { line from (0, 0) to (width, 0) { pen: outline } }\n}\nlevel ground at 0\nwall shell on ground along rect(8m, 6m) { height: 2.7m }\nfor i in 0..3 {\n  casement in shell.south at spread(i, 3) { hand: right }\n  box p { height: (i + 1) * 1m }\n}\ngroup g at (1m, 1m) {\n  box w on p[0]\n}\nbox v on g.w { height: 12'-6 1/2\" }\nif len(p) > 2 {\n  box q\n} else if true {\n  box r\n} else {\n  box s\n}\n"
            .to_string(),
    );
    let syntax = ["E-PARSE", "E-PARSE-FIELD", "E-COMMENT", "E-UNIT-SPACE", "E-NEST"];
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut wrong = Vec::new();
    for round in 0..1500 {
        let seed: Vec<char> = seeds[round % seeds.len()].chars().collect();
        let from = rng.below(seed.len());
        let len = 200 + rng.below(1500);
        let piece: String = seed[from..(from + len).min(seed.len())].iter().collect();
        let text = mutate(&mut rng, &piece);
        let outcome = std::panic::catch_unwind(|| {
            let b = read(&text);
            let lost = b.diags.iter().filter(|d| d.at.as_ref().and_then(|l| b.map.locate(l)).is_none());
            let lost = lost.count();
            let clean = !b.diags.iter().any(|d| syntax.contains(&d.code));
            let first = plain(&printed(&b.doc));
            let second = canon(&first);
            (lost, clean && first != second)
        });
        match outcome {
            Err(_) => wrong.push(format!("round {round}: a panic on\n{text}")),
            Ok((lost, moved)) => {
                if lost > 0 {
                    wrong.push(format!("round {round}: {lost} diagnostics without a place in\n{text}"));
                }
                if moved {
                    wrong.push(format!("round {round}: the printed text is no fixed point for\n{text}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} of 1500:\n{}", wrong.len(), wrong[..wrong.len().min(3)].join("\n---\n"));
}

/// No depth of nesting and no length of chain exhausts the stack; what is too deep is one mistake, with a place.
#[test]
fn nesting_of_any_depth_is_a_mistake_and_no_crash() {
    const N: usize = 100_000;
    let cases = [
        format!("let a = {}1{}\n", "(".repeat(N), ")".repeat(N)),
        format!("let a = {}\n", "[".repeat(N)),
        format!("let a = {}\n", "{a: ".repeat(N)),
        format!("let a = {}1\n", "- ".repeat(N)),
        format!("let a = {}true\n", "not ".repeat(N)),
        format!("let a = 1{}\n", " + 1".repeat(N)),
        format!("let a = b{}\n", ".c".repeat(N)),
        format!("let a = {}1{}\n", "min(".repeat(N), ")".repeat(N)),
        format!("let a = {}1\n", "if true then 1 else ".repeat(N)),
        format!("{}{}\n", "group {\n".repeat(N), "}\n".repeat(N)),
        format!("{}{}\n", "for i in 0..1 {\n".repeat(N), "}\n".repeat(N)),
        "}\n".repeat(N),
        "box b {\n".repeat(500),
    ];
    for text in cases {
        let b = read(&text);
        let start: String = text.chars().take(24).collect();
        assert!(!b.diags.is_empty(), "{start:?}");
        for d in &b.diags {
            assert!(d.at.as_ref().and_then(|l| b.map.locate(l)).is_some(), "{start:?}: {}", d.code);
        }
        let _ = printed(&b.doc);
    }
    // What is long and not deep is no mistake: a list of a hundred thousand items.
    good(&format!("let a = [{}1]\n", "1, ".repeat(N)));
}
