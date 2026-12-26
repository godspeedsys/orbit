//! The statement grammar of 9.2, a production at a time: what each accepts and what it refuses. The expression half of
//! the grammar is in `lang_expr.rs`.

#[path = "lang_common/mod.rs"]
mod common;

use common::*;
use orbit_core::diag::codes;
use orbit_core::ids::RecordId;
use orbit_core::kinds::RelWord;
use orbit_core::lang::ast::{Entry, Stmt, TypeExpr};
use orbit_core::lang::parse;

const A: &str = "@00000000000000000000000001";

/// Each text parses without a mistake to this outline.
fn check(table: &[(&str, &str)]) {
    for (text, want) in table {
        assert_eq!(outline(&clean(text).body).trim_end(), *want, "{text}");
    }
}

/// Each text gives exactly one diagnostic, and it is E-PARSE.
fn refuse(texts: &[&str]) {
    for text in texts {
        assert_eq!(one(text).code, codes::E_PARSE, "{text}");
    }
}

/// Each text gives one E-PARSE and is kept whole as a statement that does not parse.
fn refuse_whole(texts: &[&str]) {
    refuse(texts);
    for text in texts {
        let (ast, ..) = parse(text);
        assert_eq!(first(&ast).stmt, Stmt::Invalid((*text).into()), "{text}");
        assert_eq!(ast.body.entries.len(), 1, "{text}");
    }
}

// ---- file, item ----

#[test]
fn file() {
    check(&[
        ("", ""),
        ("\n\n// only a comment\n", ""),
        (
            "level a at 0\nlevel b at 3m",
            "level a <At 0>\nlevel b <At 3/1M>",
        ),
    ]);
    // A field is no item, and two items do not share a line.
    refuse(&["width: 3m", "level a at 0 }", "wall a, wall b"]);
}

#[test]
fn item_takes_every_kind_of_statement() {
    let text = "let a = 1\nparam b: Length\ndefine c { }\nfor i in 0..2 { }\nif a { }\nrequire a\ndefaults wall { }\nwall w";
    let ast = clean(text);
    let kinds: Vec<&str> = ast
        .body
        .items()
        .map(|i| match i.stmt {
            Stmt::Let { .. } => "let",
            Stmt::Param { .. } => "param",
            Stmt::Define { .. } => "define",
            Stmt::For { .. } => "for",
            Stmt::If { .. } => "if",
            Stmt::Require { .. } => "require",
            Stmt::Defaults { .. } => "defaults",
            Stmt::Block { .. } => "block",
            Stmt::Section { .. } | Stmt::Invalid(_) => "?",
        })
        .collect();
    assert_eq!(
        kinds,
        ["let", "param", "define", "for", "if", "require", "defaults", "block"]
    );
    refuse_whole(&["3m", "\"wall\"", "(a)", "else { }", "then", "self", "true"]);
}

// ---- let ----

#[test]
fn let_names_a_value_or_a_function() {
    check(&[
        ("let run = 3.5m", "let run = 7/2M"),
        ("let f(a) = a * 2", "let f(a) = (* a 2)"),
        ("let f(a, b) = a + b", "let f(a, b) = (+ a b)"),
        ("let f(\n  a,\n  b\n) = (a\n + b)", "let f(a, b) = (+ a b)"),
        ("let x = if a then b else c", "let x = (if a b c)"),
        ("let r = { a: 1 }", "let r = {a:1}"),
    ]);
    refuse_whole(&[
        "let",
        "let = 3",
        "let a 3",
        "let f( = 3",
        "let f() = 3",
        "let f(a b) = 3",
        "let 3 = a",
    ]);
    // The value alone is lost.
    let (ast, ..) = parse("let a = 1 +");
    assert_eq!(outline(&ast.body), "let a = INVALID<1 +>\n");
    refuse(&["let a =", "let a = 1 +", "let a = 1 2"]);
}

// ---- param and type ----

#[test]
fn param_has_a_type_a_default_and_a_body() {
    check(&[
        ("param w: Length", "param w: Length"),
        ("param w: Length = 3m", "param w: Length = 3/1M"),
        (
            "param w: Length = 3m { step: 5cm }",
            "param w: Length = 3/1M\n  step: 1/20Cm",
        ),
        (
            "param w: Length { doc: \"the width\", soft: (1m, 2m) }",
            "param w: Length\n  doc: \"the width\"\n  soft: (tuple 1/1M 2/1M)",
        ),
        (
            "param h: left | right = left { handed: true }",
            "param h: left | right = left\n  handed: true",
        ),
        (
            "param c: Int = 3 { choices: [1, 2, 3], any: true }",
            "param c: Int = 3\n  choices: [1 2 3]\n  any: true",
        ),
    ]);
    refuse_whole(&["param", "param w", "param w = 3m", "param w Length"]);
    // By the LL(2) rule this is a field.
    refuse(&["param : Length"]);
    refuse(&["param w: = 3m", "param w: Length =", "param w: Length 3m"]);
}

#[test]
fn types_of_every_form() {
    for (text, want) in [
        ("Length", "Length"),
        ("Length(40cm..2.4m)", "Length(2/5Cm..12/5M)"),
        (
            "Length(40cm..width - 10cm)",
            "Length(2/5Cm..(- width 1/10Cm))",
        ),
        ("Block", "Block"),
        ("Block(wall)", "Block(wall)"),
        ("List<Length>", "List<Length>"),
        ("List<List<Point>>", "List<List<Point>>"),
        ("List<(Length, Angle)>", "List<(Length, Angle)>"),
        ("(Length, Length)", "(Length, Length)"),
        ("(Length)", "(Length)"),
        ("left | right", "left | right"),
        ("Path | auto", "Path | auto"),
        ("a | (b, c) | List<d>", "a | (b, c) | List<d>"),
    ] {
        let Stmt::Param { ty, .. } = stmt(&format!("param p: {text}")) else {
            panic!("{text}")
        };
        assert_eq!(type_text(&ty.ty), want, "{text}");
    }
    for bad in [
        "",
        "|",
        "a |",
        "a | | b",
        "Length(",
        "Length()",
        "Length(1m..)",
        "Length(1m..2m..3m)",
        "List",
        "List<",
        "List<>",
        "List<a",
        "()",
        "(a,, b)",
        "3m",
        "a b",
        "Length(1m, 2m)",
    ] {
        let text = format!("param p: {bad}");
        assert_eq!(one(&text).code, codes::E_PARSE, "{text}");
        let (ast, ..) = parse(&text);
        let Stmt::Param { ty, .. } = &first(&ast).stmt else {
            panic!("{text}")
        };
        // The text of the type is kept, and the parameter with it.
        assert_eq!(ty.ty, TypeExpr::Invalid(bad.into()), "{text}");
    }
}

// ---- define and section ----

#[test]
fn define_has_a_host_a_class_and_a_body() {
    check(&[
        ("define bay { }", "define bay"),
        ("define bay in wall { }", "define bay in wall"),
        ("define lantern in roof { }", "define lantern in roof"),
        ("define hatch in floor { }", "define hatch in floor"),
        ("define lamp as fixture { }", "define lamp as fixture"),
        (
            "define bay in wall as window { width: 3m }",
            "define bay in wall as window\n  width: 3/1M",
        ),
    ]);
    refuse_whole(&[
        "define",
        "define { }",
        "define bay",
        "define bay in { }",
        "define bay as { }",
        "define bay as window in wall { }",
    ]);
    refuse(&["define bay in stair { }"]);
}

#[test]
fn section_of_every_word_in_a_define() {
    for word in ["void", "symbol", "data", "anchor", "clearance", "motion"] {
        check(&[
            (
                &format!("define a {{ {word} {{ }} }}"),
                &format!("define a\n  section {word}"),
            ),
            (
                &format!("define a {{\n  {word} n {{\n    x: 1\n    box b\n  }}\n}}"),
                &format!("define a\n  section {word} n\n    x: 1\n    box b"),
            ),
        ]);
        // Section words are reserved only there: outside they are kinds, and followed by a colon they are fields.
        check(&[
            (word, word),
            (
                &format!("define a {{ {word}: 1 }}"),
                &format!("define a\n  {word}: 1"),
            ),
        ]);
        refuse(&[
            &format!("define a {{ {word} }}"),
            &format!("define a {{ {word} 3 {{ }} }}"),
        ]);
    }
    // "Sections may stand in a `define` only": not under its `if`.
    assert!(one("define a { if b { void { } } }")
        .message
        .contains("body of the `define`"));
}

// ---- for, if ----

#[test]
fn for_runs_over_a_range_or_a_list() {
    check(&[
        ("for i in 0..4 { box b }", "for i in (.. 0 4)\n  box b"),
        (
            "for i in 0..n + 1 { box b }",
            "for i in (.. 0 (+ n 1))\n  box b",
        ),
        (
            "for p in [a, b] { box b at p }",
            "for p in [a b]\n  box b <At p>",
        ),
        ("for p in pts { }", "for p in pts"),
        (
            "for i in 0..2 { for j in 0..3 { box b } }",
            "for i in (.. 0 2)\n  for j in (.. 0 3)\n    box b",
        ),
    ]);
    refuse_whole(&[
        "for",
        "for i",
        "for in 0..4 { }",
        "for i 0..4 { }",
        "for i in 0..4",
        "for 3 in a { }",
    ]);
    refuse(&["for i in { }", "for i in 0.. { }", "for i in 0..2 { x: 3 }"]);
}

#[test]
fn if_has_an_else_or_a_chain() {
    check(&[
        ("if a { box b }", "if a\n  box b"),
        ("if a { } else { box b }", "if a\nelse\n  box b"),
        ("if a == b and c { }", "if (and (== a b) c)"),
        (
            "if a { } else if b { } else { box c }",
            "if a\nelse\n  if b\n  else\n    box c",
        ),
        // `else` may stand on a line of its own
        ("if a {\n}\nelse {\n}", "if a\nelse"),
        // a condition goes on inside parentheses
        ("if (a\n or b) { }", "if (or a b)"),
    ]);
    refuse_whole(&["if a", "if a { } else"]);
    refuse(&[
        "if { }",
        "if a + { }",
        "if a { } else b { }",
        "if a { } else { } else { }",
        "if a { x: 3 }",
    ]);
    let (ast, ..) = parse("if a { } else if b { } else { }");
    let Stmt::If { otherwise, .. } = &first(&ast).stmt else {
        panic!()
    };
    let arm = otherwise.as_ref().unwrap();
    assert!(arm.chained);
    assert_eq!((arm.id, ast.records), (RecordId(2), 4));
}

// ---- require, defaults ----

#[test]
fn require_has_a_condition_and_a_message() {
    check(&[
        ("require a <= b", "require (<= a b)"),
        (
            "require a <= b, \"too wide\"",
            "require (<= a b), \"too wide\"",
        ),
        (
            "require len(p) > 2 and all(q)",
            "require (and (> (len! p) 2) (all! q))",
        ),
    ]);
    refuse(&[
        "require",
        "require a,",
        "require a, \"b\", \"c\"",
        "require a \"b\"",
        "require , \"b\"",
    ]);
}

#[test]
fn defaults_has_a_kind_and_a_body() {
    check(&[
        (
            "defaults wall { thickness: 8in }",
            "defaults wall\n  thickness: 127/625In",
        ),
        ("defaults bay { }", "defaults bay"),
    ]);
    refuse_whole(&[
        "defaults",
        "defaults wall",
        "defaults { a: 1 }",
        "defaults 3 { }",
        "defaults wall w { }",
    ]);
}

// ---- block ----

#[test]
fn block_has_a_kind_a_name_clauses_and_a_body() {
    check(&[
        ("wall", "wall"),
        ("wall shell", "wall shell"),
        ("wall { height: 3m }", "wall\n  height: 3/1M"),
        ("wall shell { }", "wall shell"),
        (
            "window in shell.south at left(1m)",
            "window <In shell.south> <At (left! 1/1M)>",
        ),
        (
            "window w1 in s at p { a: 1 }",
            "window w1 <In s> <At p>\n  a: 1",
        ),
        (
            "group wing { width: 3m\n box b }",
            "group wing\n  width: 3/1M\n  box b",
        ),
        (
            "group g { group h { box b } }",
            "group g\n  group h\n    box b",
        ),
    ]);
    refuse_whole(&["wall a b", "wall 3m", "wall a 3m"]);
    refuse(&["wall \"shell\"", "wall a { } b"]);
}

/// A name or a kind may be the id of its record, where the printer could not write the name (2.4, 3.1).
#[test]
fn block_with_record_ids() {
    let text = format!("{A} b on {A}.top {{ {A}: 3 }}");
    let Stmt::Block {
        kind,
        clauses,
        body,
        ..
    } = stmt(&text)
    else {
        panic!()
    };
    assert_eq!((kind.id, &*kind.text), (Some(RecordId(1)), A));
    assert_eq!(sexp(&clauses[0].value.expr), "#1.top");
    let field = body.as_ref().unwrap().fields().next().unwrap();
    assert_eq!(
        (field.key.id, sexp(&field.value.expr).as_str()),
        (Some(RecordId(1)), "3")
    );
    refuse(&["@123 b on a"]);
}

// ---- clause ----

#[test]
fn clause_of_every_relation_word() {
    use RelWord::*;
    let table = [
        ("on", On),
        ("in", In),
        ("against", Against),
        ("at", At),
        ("along", Along),
        ("under", Under),
        ("joins", Joins),
        ("within", Within),
        ("facing", Facing),
        ("rotated", Rotated),
        ("of", Of),
        ("through", Through),
    ];
    for (text, word) in table {
        let Stmt::Block { clauses, .. } = stmt(&format!("box b {text} a.c + d {{ e: 1 }}")) else {
            panic!("{text}")
        };
        assert_eq!(clauses.len(), 1, "{text}");
        assert_eq!(
            (clauses[0].word, sexp(&clauses[0].value.expr).as_str()),
            (word, "(+ a.c d)")
        );
        // Without its value, and with one that does not end.
        refuse(&[
            &format!("box b {text}"),
            &format!("box b {text} {{ }}"),
            &format!("box b {text} a +"),
        ]);
        // Reserved only in clause position: with a colon it is a field, after a dot a member.
        check(&[(
            &format!("box b {{ {text}: a.{text} }}"),
            &format!("box b\n  {text}: a.{text}"),
        )]);
    }
}

#[test]
fn clause_from_to_is_one_clause() {
    check(&[(
        "wall w from a to b + c on g",
        "wall w <From a> <To (+ b c)> <On g>",
    )]);
    refuse(&[
        "wall w from a",
        "wall w to b",
        "wall w from a on g to b",
        "wall w from to b",
        "wall w from a to",
    ]);
}

#[test]
fn clause_through_takes_several_values() {
    check(&[
        ("chimney c through f", "chimney c <Through f>"),
        ("chimney c through f, r", "chimney c <Through [f r]>"),
        (
            "chimney c through f, g.a, r { a: 1 }",
            "chimney c <Through [f g.a r]>\n  a: 1",
        ),
        ("chimney c through [f, r]", "chimney c <Through [f r]>"),
    ]);
    refuse(&[
        "chimney c through f,",
        "chimney c through , f",
        "chimney c through f r",
        "chimney c on f, r",
    ]);
}

/// "A line that begins with a relation word not followed by a colon continues the previous statement" (9.1).
#[test]
fn clause_on_the_next_line_continues_the_statement() {
    check(&[
        (
            "wall a on g\n  from b\n  to c { d: 1 }",
            "wall a <On g> <From b> <To c>\n  d: 1",
        ),
        // In a body the same word with a colon is a field.
        (
            "group a {\n  box b\n  at: c\n}",
            "group a\n  box b\n  at: c",
        ),
        ("group a {\n  box b\n  at c\n}", "group a\n  box b <At c>"),
    ]);
    refuse(&["at (1m, 2m)", "let a = 3\non g", "wall a { b: 1 }\non g"]);
}

// ---- body, field ----

#[test]
fn body_separates_its_fields_by_commas_or_lines() {
    let want = "box b\n  x: 1\n  y: 2\n  z: 3";
    check(&[
        ("box b { x: 1, y: 2, z: 3 }", want),
        ("box b {\n  x: 1\n  y: 2\n  z: 3\n}", want),
        ("box b { x: 1, y: 2,\n  z: 3,\n}", want),
        ("box b { x: 1\n y: 2, z: 3 }", want),
    ]);
    refuse(&[
        "box b { x: 1 y: 2 }",
        "box b { , x: 1 }",
        "box b { x: 1,, y: 2 }",
        "box b { x: 1",
        "box b { 3 }",
    ]);
}

/// "The grammar is LL(2)": two tokens tell a field from a statement whatever its name is.
#[test]
fn field_may_have_any_name() {
    for name in [
        "section", "at", "on", "in", "for", "if", "let", "else", "void", "group", "wall", "self",
        "true", "none", "and",
    ] {
        check(&[(
            &format!("box b {{ {name}: 1 }}"),
            &format!("box b\n  {name}: 1"),
        )]);
    }
    // the value may be of any form
    check(&[
        (
            "box b { a: { c: 1, d: { e: 2 } } }",
            "box b\n  a: {c:1 d:{e:2}}",
        ),
        (
            "box b { a: if c then d else e, f: 1 }",
            "box b\n  a: (if c d e)\n  f: 1",
        ),
        (
            "box b { a: [\n  1,\n  2\n], c: d }",
            "box b\n  a: [1 2]\n  c: d",
        ),
        ("door d { swing: in }", "door d\n  swing: 'in"),
    ]);
    refuse(&[
        "box b { x: }",
        "box b { x: , y: 1 }",
        "box b { x: 1 + , y: 1 }",
        "box b { x }",
    ]);
}

/// A statement in the body of any other block is E-NEST and stays in the tree (9.2).
#[test]
fn body_of_a_block_holds_no_statements() {
    for text in [
        "wall a { box b { } }",
        "param p: Int { let a = 3 }",
        "defaults wall { for i in a { } }",
    ] {
        assert_eq!(one(text).code, codes::E_NEST, "{text}");
        let (ast, ..) = parse(text);
        let inner = first(&ast).stmt.bodies()[0];
        assert!(matches!(inner.entries[0], Entry::Item(_)), "{text}");
    }
    clean("group a { box b { } }");
    clean("define a {\n  box b { }\n  if c { box d { } }\n}");
}
