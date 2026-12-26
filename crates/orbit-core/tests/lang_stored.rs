//! The stored form of a value against the text it was read from: what a reference through a group becomes (2.4), which
//! token of the text each stored token is (2.8), also where the parser mended a mistake, and what comes back from the
//! printer.

mod lang_common;

use lang_common::catalog::catalog;
use lang_common::doc::*;
use lang_common::{model, MODELS};
use orbit_core::diag::codes;
use orbit_core::doc::{Document, Op, Record, RecordKind};
use orbit_core::expr::{Node, RefRoot, Step};
use orbit_core::ids::{Loc, RecordId};
use orbit_core::lang::expr::lexer::{lex_value, Tok};
use orbit_core::lang::expr::text::{length_text, spell_id};
use orbit_core::lang::{parse_expr, print_with, resolve, typecheck, Bare, Span};
use orbit_core::value::{LenLit, Spelling};
use proptest::prelude::*;

/// `{w}` in a text is the id of the record `w`.
fn meant(doc: &Document, text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        let (name, after) = after.split_once('}').unwrap();
        out.push_str(before);
        out.push_str(&spell_id(named(doc, name).id));
        rest = after;
    }
    out + rest
}

fn set(doc: &mut Document, name: &str, key: &str, text: &str) {
    let id = named(doc, name).id;
    set_field(doc, id, key, text);
}

/// The text of each token of a field, as the source map has it.
fn tokens<'t>(b: &Bare, text: &'t str, name: &str, key: &str) -> Vec<&'t str> {
    let (_, spans) = &b.map.fields[&(named(&b.doc, name).id, key.into())];
    let slice = |s: &Span| &text[s.start as usize..s.end as usize];
    spans.iter().map(slice).collect()
}

/// The text that the only diagnostic with this code points at.
fn under<'t>(b: &Bare, text: &'t str, code: &str) -> &'t str {
    let mut found = b.diags.iter().filter(|d| d.code == code);
    let d = found
        .next()
        .unwrap_or_else(|| panic!("no {code} in {text}\n{}", told(b)));
    assert!(found.next().is_none(), "{text}\n{}", told(b));
    let at = b.map.locate(d.at.as_ref().unwrap()).unwrap();
    &text[at.start as usize..at.end as usize]
}

// ---- 2.4: a member of a group is a record, and a reference to it is its id ----

const GROUPS: &str =
    "group a {\n  group b {\n    box w\n    for j in 0..3 {\n      box q\n    }\n  }\n  box v\n}\n";

#[test]
fn a_path_through_groups_is_the_id_of_what_it_means() {
    for (path, want) in [
        ("a.v.top", "{v}.top"),
        ("a.b.w.top", "{w}.top"),
        ("a.b.q[0].top", "{q}[0].top"),
        ("(a).v.top", "{v}.top"),
        ("((a).b).w.top", "{w}.top"),
        ("((a.b.w)).top", "(({w})).top"),
        ("(a.b).w.top + 1m", "{w}.top + 1m"),
        ("max(a.v.top, a.b.w.top)", "max({v}.top, {w}.top)"),
        ("[a.b.q[i].top for i in 0..3]", "[{q}[i].top for i in 0..3]"),
        ("a.b.q[len(a.b.q) - 1].top", "{q}[len({q}) - 1].top"),
    ] {
        let text = format!("{GROUPS}let x = {path}\n");
        let b = good(&text);
        let want = meant(&b.doc, want);
        assert_eq!(stored(named(&b.doc, "x"), "value"), want, "{path}");
        // The way back: the path is written again, and is the same reference when it is read.
        let again = good(&plain(&printed(&b.doc)));
        assert_eq!(stored(named(&again.doc, "x"), "value"), want, "{path}");
        assert_eq!(canon(&canon(&text)), canon(&text));
    }
}

/// Which of several groups is meant is said by an index, and no id says that: the way stays.
#[test]
fn behind_an_index_the_steps_stay() {
    let text = "for i in 0..3 {\n  group g {\n    group h {\n      box w\n    }\n  }\n}\nlet x = g[0].h.w.top\nlet y = g[1].h.w.top\n";
    let b = good(text);
    let want = meant(&b.doc, "{g}[0].{h}.{w}.top");
    assert_eq!(stored(named(&b.doc, "x"), "value"), want);
    assert_eq!(canon(text), canon(&canon(text)));
    assert!(canon(text).contains("let x = g[0].h.w.top\n"));
}

/// A definition's inside is reached through an instance, which is no group.
#[test]
fn a_member_of_an_instance_keeps_its_instance() {
    let text = "define d {\n  group g {\n    box w\n  }\n}\nd one\ngroup k {\n  d two\n}\nlet x = one.g.w.top\nlet y = k.two.g.w.top\n";
    let b = good(text);
    let value = |n| stored(named(&b.doc, n), "value").to_string();
    assert_eq!(value("x"), meant(&b.doc, "{one}.{g}.{w}.top"));
    assert_eq!(value("y"), meant(&b.doc, "{two}.{g}.{w}.top"));
}

/// The document of a peer may hold the longer form. It means the same, and prints the same.
#[test]
fn the_longer_form_is_read_and_printed_alike() {
    let b = good("group g {\n  box w\n}\nlet x = g.w.top\n");
    let mut doc = b.doc.clone();
    set(&mut doc, "x", "value", &meant(&b.doc, "{g}.{w}.top"));
    let out = print_with(&doc, "test.oil", catalog());
    assert!(out.diags.is_empty(), "{:?}", out.diags);
    assert_eq!(
        plain(&out.base.text),
        canon("group g {\n  box w\n}\nlet x = g.w.top\n")
    );
}

#[test]
fn resolve_gives_the_tree_of_the_stored_form() {
    let b = good("group g {\n  box w\n}\nlet x = 0\n");
    let at = Loc {
        record: named(&b.doc, "x").id,
        field: Some("value".into()),
        tokens: None,
    };
    let (e, problems) = parse_expr("1m + (g.w.top)");
    assert!(problems.is_empty());
    let (e, found) = resolve(&e, &b.doc, &at, None, catalog());
    // A name in a stored value is one that had no target, and the note says that it has one now.
    let found: Vec<_> = found.iter().map(|d| d.code).collect();
    assert_eq!(found, [codes::N_NAME_LATE]);
    let Node::Binary(_, _, right) = &e.node else {
        panic!("{e:?}")
    };
    let Node::Ref(p) = &right.node else {
        panic!("{e:?}")
    };
    assert_eq!(p.root, RefRoot::Record(named(&b.doc, "w").id));
    assert_eq!(p.steps, [Step::Member("top".into())]);
    // The places are those of the text that was given.
    assert_eq!(right.tokens, (2, 9));
}

/// "The stored form of `g.w`" is one token, and the text has three for it: what is behind it does not move.
#[test]
fn the_tokens_behind_a_path_stay_where_they_are() {
    let text = format!("{GROUPS}let x = min(a.v.top, (a.b).w.top) + nothing\n");
    let b = read(&text);
    assert_eq!(under(&b, &text, codes::E_NAME_UNKNOWN), "nothing");
    assert_eq!(
        tokens(&b, &text, "x", "value"),
        ["min", "(", "a.v", ".", "top", ",", "(a.b).w", ".", "top", ")", "+", "nothing"]
    );
    // A mistake that the parser finds, behind a path in the same field.
    let text = format!("{GROUPS}let x = [a.v.top, a.b.w.top,]\n");
    let (b, d) = only(&text);
    let at = b.map.locate(d.at.as_ref().unwrap()).unwrap();
    assert_eq!(&text[at.start as usize - 1..at.start as usize + 2], "p,]");
    let text = format!("{GROUPS}let x = if a.v.top = 1m then 1 else 2\n");
    assert_eq!(under(&read(&text), &text, codes::E_PARSE), "=");
}

/// 2.8: `refs` has "every token that resolved to that record", so a rename finds the groups of a path too.
#[test]
fn a_rename_finds_every_word_of_a_path() {
    let text = format!("{GROUPS}let x = a.b.w.top - a.v.top\n");
    let b = good(&text);
    for (name, count) in [("a", 2), ("b", 1), ("w", 1), ("v", 1)] {
        let spans = &b.map.refs[&named(&b.doc, name).id];
        assert_eq!(spans.len(), count, "{name}");
        for s in spans {
            assert_eq!(&text[s.start as usize..s.end as usize], name);
        }
    }
}

/// 3.1, rule 1: from outside the loops round it, a block is a list. A group between the two does not hide that.
#[test]
fn a_block_of_a_group_in_a_loop_needs_an_index_of_the_group() {
    let inside =
        "for i in 0..3 {\n  group g {\n    box w\n    let y = w.top\n  }\n  let z = g.w.top\n}\n";
    good(inside);
    let (_, d) = only(&format!("{inside}let x = g.w.top\n"));
    assert_eq!(d.code, codes::E_REF_INDEX);
    assert!(d.message.contains("`g[…].w`"), "{}", d.message);
    // The same when only the id is there, as after a move of the referrer.
    let b = good(&format!("{inside}let x = 1m\n"));
    let at = Loc {
        record: named(&b.doc, "x").id,
        field: Some("value".into()),
        tokens: None,
    };
    let (e, _) = parse_expr(&meant(&b.doc, "{w}.top"));
    let (_, found) = typecheck(&e, &b.doc, &at, None, catalog());
    let found: Vec<_> = found.iter().map(|d| d.code).collect();
    assert_eq!(found, [codes::E_REF_INDEX]);
}

/// What a fix sets is what the document would hold if the author had written it.
#[test]
fn a_fix_sets_the_stored_form() {
    for text in [
        "group g {\n  box wide\n}\nlet x = g.wid.top\n",
        "group g {\n  box wide\n}\nlet extra = 1m\nlet x = g.wide.top - extar\n",
        "group g {\n  box wide\n}\nbox v { heigth: g.wide.height }\n",
    ] {
        let b = read(text);
        let ops = b.diags.iter().flat_map(|d| &d.fixes).flat_map(|f| &f.ops);
        let mut count = 0;
        for op in ops {
            if let Op::SetField { value: Some(v), .. } = op {
                count += 1;
                let two = format!("{}.@", spell_id(named(&b.doc, "g").id));
                assert!(!v.0.contains(&two), "{text}: {}", v.0);
            }
        }
        assert!(count > 0, "{text}\n{}", told(&b));
    }
}

// ---- 2.8: "one span per token of its canonical form", where the text has a mistake ----

#[test]
fn a_mended_mistake_moves_nothing_behind_it() {
    for (value, code, stored_as) in [
        (
            "min(1, 2,) + nothing",
            codes::E_PARSE,
            "min(1, 2) + nothing",
        ),
        ("[1, 2,] == nothing", codes::E_PARSE, "[1, 2] == nothing"),
        (
            "[[1,], [2,],] == nothing",
            codes::E_PARSE,
            "[[1], [2]] == nothing",
        ),
        (
            "{ a: 1, } == nothing",
            codes::E_PARSE,
            "{ a: 1 } == nothing",
        ),
        ("[1 = 2, nothing]", codes::E_PARSE, "[1 == 2, nothing]"),
        (
            "rect(1m, 1m, at = nothing)",
            codes::E_PARSE_FIELD,
            "rect(1m, 1m, at: nothing)",
        ),
        (
            "[(1 = 2), 3, nothing]",
            codes::E_PARSE,
            "[(1 == 2), 3, nothing]",
        ),
    ] {
        let text = format!("let x = {value}\n");
        let b = read(&text);
        assert!(b.diags.iter().any(|d| d.code == code), "{}", told(&b));
        assert_eq!(under(&b, &text, codes::E_NAME_UNKNOWN), "nothing", "{text}");
        let x = stored(named(&b.doc, "x"), "value");
        assert_eq!(x, stored_as);
        assert_eq!(map_faults(&b, &text), Vec::<String>::new(), "{text}");
    }
}

/// The mended text is the author's: parentheses that are not needed are no part of the mistake.
#[test]
fn a_mended_value_keeps_the_parentheses_of_its_author() {
    let b = read("let x = [(1 + 2), ((3)),]\n");
    assert_eq!(stored(named(&b.doc, "x"), "value"), "[(1 + 2), ((3))]");
}

#[test]
fn a_missing_comma_in_a_record_is_a_token_of_the_stored_form() {
    let text = "let x = [{ south: 1m\n  north: nothing.top }]\n";
    let b = read(text);
    assert_eq!(map_faults(&b, text), Vec::<String>::new(), "{}", told(&b));
    assert_eq!(under(&b, text, codes::E_NAME_UNKNOWN), "nothing.top");
}

/// The place behind a token: columns are characters, whatever the token is made of.
#[test]
fn a_column_behind_letters_outside_ascii() {
    for (text, at) in [
        ("let a = min(\"ééé\"\n", (1, 18)),
        ("let a = min(\"日本\", \"語\"\n", (1, 22)),
        ("let a = min(\"abc\"\n", (1, 18)),
        ("let a = \"é\" +\n", (1, 14)),
    ] {
        let (b, d) = only(text);
        let s = b.map.locate(d.at.as_ref().unwrap()).unwrap();
        assert_eq!((s.line, s.col), at, "{text}");
        // It is the same after the map has been given its real ids.
        assert_eq!(b.map.locate(d.at.as_ref().unwrap()), Some(s));
    }
}

#[test]
fn the_arguments_of_a_function_are_names_and_commas() {
    let text = "let f(a, bc) = a + bc\n";
    let b = good(text);
    assert_eq!(tokens(&b, text, "f", "args"), ["a", ",", "bc"]);
    let text = "let f(a, bc,) = a + bc\n";
    let b = read(text);
    assert_eq!(tokens(&b, text, "f", "args"), ["a", ",", "bc"]);
    assert_eq!(stored(named(&b.doc, "f"), "args"), "a, bc");
    // And in the map of the printed text.
    let b = good("let f(a, bc) = a + bc\n");
    let out = print_with(&b.doc, "test.oil", catalog());
    let (_, spans) = &out.map.fields[&(named(&b.doc, "f").id, "args".into())];
    let slice = |s: &Span| &out.base.text[s.start as usize..s.end as usize];
    assert_eq!(
        spans.iter().map(slice).collect::<Vec<_>>(),
        ["a", ",", "bc"]
    );
}

// ---- 2.4: text that cannot be read ----

#[test]
fn unreadable_text_of_several_lines_comes_back() {
    for bad in [
        "1 +\n  2 +",
        "\n",
        "a\n\nb +",
        "\"\n\\",
        "1 +\r\n2 +",
        "x\ty +",
        "invalid(\"a\"",
        "é\n日本 +",
    ] {
        let b = good("box v { height: 1m }\nparam p: Length = 1m\n");
        let mut doc = b.doc.clone();
        set(&mut doc, "v", "height", bad);
        let text = plain(&printed(&doc));
        let again = read(&text);
        assert_eq!(stored(named(&again.doc, "v"), "height"), bad, "{text}");
        assert_eq!(plain(&printed(&again.doc)), text);
        let mut doc = b.doc.clone();
        set(&mut doc, "p", "type", bad);
        let text = plain(&printed(&doc));
        let again = read(&text);
        assert_eq!(stored(named(&again.doc, "p"), "type"), bad, "{text}");
    }
}

// ---- 9.1: lengths ----

/// "The whole-inch digit is always printed when feet are" (13.9), since `12'-1/2"` is a subtraction.
#[test]
fn feet_and_a_fraction_read_back() {
    for n in 1..(3 * 12 * 16) {
        let lit = LenLit {
            num: n * 254,
            den: 16 * 10_000,
            spelling: Spelling::Marks,
        };
        let text = length_text(&lit);
        let (e, problems) = parse_expr(&text);
        assert!(problems.is_empty(), "{text}");
        let Node::Len(back) = &e.node else {
            panic!("{text}: {e:?}")
        };
        let same = i128::from(back.num) * i128::from(lit.den)
            == i128::from(lit.num) * i128::from(back.den);
        assert!(same, "{text}: {back:?}");
    }
}

// ---- 9.1: a clause goes on over a line end ----

#[test]
fn in_on_the_next_line() {
    for (text, want) in [
        (
            "for i\n  in 0..3 {\n  box b\n}\n",
            "for i in 0..3 {\n  box b\n}\n",
        ),
        (
            "for i // which\n  // note\n  in 0..3 {\n  box b\n}\n",
            "for i in 0..3 {",
        ),
        (
            "define d\n  in wall {\n  box b\n}\n",
            "define d in wall {\n  box b\n}\n",
        ),
        (
            "define d\n  in wall as window {\n}\n",
            "define d in wall as window {",
        ),
    ] {
        let b = good(text);
        let out = plain(&printed(&b.doc));
        assert!(out.contains(want), "{out}");
    }
}

// ---- 10.1: what is identified by its place ----

#[test]
fn a_container_is_identified_by_its_ordinal_with_or_without_a_body() {
    for (head, tail) in [
        ("for i in 0..3", ""),
        ("if true", ""),
        ("group", ""),
        ("if false {\n} else", ""),
    ] {
        let ids = |text: String| read(&text).ids;
        let empty = ids(format!("{head} {{\n}}{tail}\n"));
        let full = ids(format!("{head} {{\n  box b\n}}{tail}\n"));
        assert_eq!(empty[..], full[..empty.len()], "{head}");
    }
}

// ---- 9.5: fixes that leave no mistake ----

#[test]
fn the_fix_of_an_angle_for_a_direction_needs_the_other_clause() {
    let (_, d) = only("group g facing 30deg {}\n");
    assert_eq!(d.fixes.len(), 1);
    // An elevation takes `facing` and has no `rotated`; a group that is turned already has no place for another angle.
    let (_, d) = only("elevation e { facing: 30deg }\n");
    assert!(d.fixes.is_empty(), "{d:?}");
    assert!(!d.message.contains("rotated"), "{}", d.message);
    let b = read("group g facing 30deg rotated 10deg {}\n");
    let d = b.diags.iter().find(|d| d.code == codes::E_TYPE).unwrap();
    assert!(d.fixes.is_empty(), "{d:?}");
}

#[test]
fn a_message_has_the_article_of_its_kind() {
    let (_, d) = only("elevation e { facing: north, height: 1m }\n");
    assert!(d.message.contains("an elevation"), "{}", d.message);
}

// ---- Any damaged text ----

/// A record holds text that cannot be read, which has the tokens of what the author wrote and no canonical form.
fn unreadable(r: &Record, key: &str, text: &str) -> bool {
    if matches!((&r.kind, key), (_, "args" | "class" | "host" | "var")) {
        return false;
    }
    if r.kind == RecordKind::Param && key == "type" {
        let b = read(&format!("param p: {text} = 1m\n"));
        return b.diags.iter().any(|d| d.code.starts_with("E-PARSE"));
    }
    !parse_expr(text).1.is_empty()
}

fn map_faults(b: &Bare, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for ((id, key), (_, spans)) in &b.map.fields {
        let Some(r) = b.doc.records.get(id) else {
            continue;
        };
        let Some(v) = r.fields.get(key).and_then(|f| f.value.as_ref()) else {
            continue;
        };
        if unreadable(r, key, &v.0) {
            continue;
        }
        let found = lex_value(&v.0).tokens;
        if found.len() != spans.len() {
            out.push(format!("{key}: {} spans for `{}`", spans.len(), v.0));
            continue;
        }
        for (t, s) in found.iter().zip(spans) {
            let written = &text[s.start as usize..s.end as usize];
            let same = match &t.tok {
                Tok::Ident(w) => **w == *written || matches!(written, "!" | "&&" | "||"),
                // `.5` is read as `0.5`.
                Tok::Int(_) | Tok::Number(_) => {
                    let own = &v.0[t.span.start as usize..t.span.end as usize];
                    *own == *written || *own == format!("0{written}")
                }
                _ => true,
            };
            if !same {
                out.push(format!("{key}: `{written}` for {:?} of `{}`", t.tok, v.0));
            }
        }
    }
    out
}

fn bit() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec![
        "1", "2m", "(", ")", "[", "]", "{", "}", ",", ",", ",", ":", "=", "==", ".", "+", "-", "g",
        "w", "g.w", "g.h.v", "(g).w", "(g.h).v", "q[0]", "q[0].p", "min(", "if", "then", "else",
        "for", "in", "a: ", "top", "\"é\"", "nothing", "..", "not", "\n",
    ])
}

const WORLD: &str = "group g {\n  box w\n  group h {\n    box v\n  }\n}\nfor i in 0..3 {\n  group q {\n    box p\n  }\n}\n";

proptest! {
    #![proptest_config(ProptestConfig::with_cases(3000))]

    /// Whatever the parser mends and whatever becomes one id, each stored token has the span of the word it was.
    #[test]
    fn the_tokens_of_a_damaged_value_are_those_of_its_stored_form(bits in prop::collection::vec(bit(), 1..12)) {
        for head in ["let x = ", "let x = [1, ", "column x through ", "roof x { edges: { a: "] {
            let tail = match head {
                "let x = [1, " => ",]\n",
                "roof x { edges: { a: " => " b: 2, } }\n",
                _ => "\n",
            };
            let text = format!("{WORLD}{head}{}{tail}", bits.join(" "));
            let b = read(&text);
            prop_assert_eq!(map_faults(&b, &text), Vec::<String>::new(), "{}", text);
            for d in &b.diags {
                prop_assert!(d.at.as_ref().and_then(|l| b.map.locate(l)).is_some(), "{}\n{:?}", text, d);
            }
        }
    }

    /// The same for a slip anywhere in the models: a type, a clause, the arguments of a function.
    #[test]
    fn the_maps_of_damaged_models_fit(
        model_no in 0..MODELS.len(),
        at in any::<prop::sample::Index>(),
        gone in 0..3usize,
        new in prop::option::of(bit()),
    ) {
        let text = model(MODELS[model_no]);
        let mut chars: Vec<char> = text.chars().collect();
        // A whole model takes a while, so it is a piece with the slip in its middle.
        let at = at.index(chars.len());
        chars.splice(at..(at + gone).min(text.chars().count()), new.unwrap_or("").chars());
        let from = at.saturating_sub(400);
        let piece: String = chars[from..(at + 400).min(chars.len())].iter().collect();
        let b = read(&piece);
        prop_assert_eq!(map_faults(&b, &piece), Vec::<String>::new(), "{}", piece);
    }

    /// Any text a peer may send for a value comes back from the file as it was.
    #[test]
    fn any_unreadable_text_comes_back(bad in "[ -~\n\té]{0,24}") {
        if parse_expr(&bad).1.is_empty() {
            return Ok(());
        }
        let b = good("box v { height: 1m }\n");
        let mut doc = b.doc.clone();
        set(&mut doc, "v", "height", &bad);
        let text = plain(&printed(&doc));
        let again = read(&text);
        prop_assert_eq!(stored(named(&again.doc, "v"), "height"), &bad, "{}", text);
        prop_assert!(again.ids.iter().all(|id| *id != RecordId::NIL));
    }
}
