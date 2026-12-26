//! Mistakes: the rows of 9.5 the parser reports, their fixes, and "one mistake gives one error and the rest of the file
//! still parses". Text that does not parse is kept as it is written (10.4).

#[path = "lang_common/mod.rs"]
mod common;

use common::*;
use orbit_core::diag::{codes, Diag};
use orbit_core::doc::Op;
use orbit_core::ids::RecordId;
use orbit_core::lang::ast::{Entry, Stmt};
use orbit_core::lang::expr::lexer::lex;
use orbit_core::lang::{parse, SourceMap};
use proptest::prelude::*;

/// The text with the only fix of its only diagnostic applied, when that sets a field.
fn mended(text: &str) -> String {
    let (_, map, diags) = parse(text);
    assert_eq!(diags.len(), 1, "{text}: {:?}", faults(text));
    apply(text, &map, &diags[0]).unwrap_or_else(|| panic!("no fix: {text}"))
}

fn apply(text: &str, map: &SourceMap, d: &Diag) -> Option<String> {
    let [fix] = &d.fixes[..] else {
        return None;
    };
    let [Op::SetField {
        id,
        field,
        value: Some(value),
    }] = &fix.ops[..]
    else {
        return None;
    };
    let (span, _) = &map.fields[&(*id, field.clone())];
    let (from, to) = (span.start as usize, span.end as usize);
    let rest = text[from..to].strip_prefix(&**field).map(str::trim_start);
    let new = match rest {
        Some(r) if r.starts_with([':', '=']) || d.code == codes::E_PARSE_FIELD => {
            format!("{field}: {}", value.0)
        }
        Some(_) => {
            // `through a, b` is written without its brackets, and may be written with them.
            format!("{field} {}", value.0)
        }
        None => value.0.to_string(),
    };
    Some(format!("{}{new}{}", &text[..from], &text[to..]))
}

// ---- The rows of 9.5 ----

/// `width = 3m` in a body
#[test]
fn e_parse_field() {
    let text = "box b { width = 3m, depth: 2m }";
    let d = one(text);
    assert_eq!(d.code, codes::E_PARSE_FIELD);
    assert_eq!(set(&d), ("width".into(), "3m".into()));
    assert_eq!(d.fixes[0].title, "write `width: 3m`");
    assert_eq!(mended(text), "box b { width: 3m, depth: 2m }");
    // The field is read nevertheless.
    assert_eq!(
        outline(&parse(text).0.body),
        "box b\n  width: 3/1M\n  depth: 2/1M\n"
    );
}

/// The other ways to write a field without its colon.
#[test]
fn e_parse_field_for_a_missing_colon() {
    for (text, fixed) in [
        ("box b { width 3m }", "box b { width: 3m }"),
        (
            "stair s { top stream, width: 1m }",
            "stair s { top: stream, width: 1m }",
        ),
        ("box b { at (1m, 2m) }", "box b { at: (1m, 2m) }"),
        ("define d { width = 3m }", "define d { width: 3m }"),
        (
            "box b {\n  material oak\n  width: 1m\n}",
            "box b {\n  material: oak\n  width: 1m\n}",
        ),
    ] {
        assert_eq!(one(text).code, codes::E_PARSE_FIELD, "{text}");
        assert_eq!(mended(text), fixed);
        clean(fixed);
    }
}

/// `# a comment`
#[test]
fn e_comment() {
    let text = "# the shell\nwall shell on g";
    let d = one(text);
    assert_eq!(d.code, codes::E_COMMENT);
    assert_eq!(marks(text), [(codes::E_COMMENT, "# the shell".to_string())]);
    assert_eq!(d.fixes.len(), 1);
    let [Op::SetNote { id, note }] = &d.fixes[0].ops[..] else {
        panic!("{d:?}")
    };
    assert_eq!((*id, note.as_deref()), (RecordId(1), Some("the shell")));
    // Behind a statement, and above a `/* */`.
    assert_eq!(one("wall shell on g # why").fixes.len(), 1);
    assert_eq!(one("/* why */\nwall shell on g").fixes.len(), 1);
    assert_eq!(one("/* why\n so */\nwall shell on g").fixes.len(), 1);
    // Inside a value it is part of the note too, and the value is not touched.
    let d = one("let p = [1, # one\n  2]");
    assert!(matches!(&d.fixes[0].ops[..], [Op::SetNote { note: Some(n), .. }] if &**n == "one"));
    // A comment that belongs to no statement has no op that would write it again.
    assert_eq!(one("# free\n\nwall shell on g").fixes, []);
}

/// `6 in` with a space (9.1).
#[test]
fn e_unit_space() {
    for (text, fixed) in [
        ("box b { width: 6 in }", "box b { width: 6in }"),
        ("wall a at (1m, 6 in) on g", "wall a at (1m, 6in) on g"),
        ("let a = 12 ft 6 in", "let a = 12ft 6in"),
        ("param a: Length = 3.5 m", "param a: Length = 3.5m"),
        ("param a: Length(40 cm..2m)", "param a: Length(40cm..2m)"),
    ] {
        assert_eq!(one(text).code, codes::E_UNIT_SPACE, "{text}");
        assert_eq!(mended(text), fixed);
        clean(fixed);
    }
}

/// `window w1 in shell.south { … }` written inside the body of `wall shell`.
#[test]
fn e_nest_moves_the_statement_out() {
    let d = one("wall shell on g {\n  height: 3m\n  window w1 at left(1m) { width: 1m }\n}");
    assert_eq!(d.code, codes::E_NEST);
    let (wall, window) = (RecordId(1), RecordId(2));
    assert_eq!(d.at.as_ref().unwrap().record, window);
    let ops = &d.fixes[0].ops;
    let moved = Op::Move {
        id: window,
        parent: None,
        after: Some(wall),
    };
    assert_eq!(ops[0], moved);
    let Op::SetField { id, field, value } = &ops[1] else {
        panic!()
    };
    assert_eq!(
        (*id, &**field, &*value.as_ref().unwrap().0),
        (window, "in", "shell")
    );
    // Any other kind stands `on` it.
    let ops = one("floor slab { box b { } }").fixes[0].ops.clone();
    assert!(matches!(&ops[1], Op::SetField { field, .. } if &**field == "on"));
    // It says where it stands already: the row of 9.5 as it is written.
    assert_eq!(
        one("wall shell { window w1 in shell.south { width: 1m } }").fixes[0]
            .ops
            .len(),
        1
    );
    // A block without a name cannot be named.
    assert_eq!(one("wall { box b { } }").fixes[0].ops.len(), 1);
    // The new parent is what holds the block.
    let d = one("group g { wall w { box b { } } }");
    let Op::Move { parent, after, .. } = &d.fixes[0].ops[0] else {
        panic!()
    };
    assert_eq!((*parent, *after), (Some(RecordId(1)), Some(RecordId(2))));
}

#[test]
fn a_field_given_twice_is_e_param_both() {
    assert_eq!(
        marks("box b { x: 1, y: 2, x: 3 }"),
        [(codes::E_PARAM_BOTH, "x".to_string())]
    );
    // Clauses and fields are the same thing (9.2).
    assert_eq!(
        marks("box b on g { on: h }"),
        [(codes::E_PARAM_BOTH, "on".to_string())]
    );
}

/// Spellings of other languages, and the text each fix gives.
#[test]
fn values_written_as_in_other_languages() {
    for (text, fixed) in [
        ("let a = b && c", "let a = b and c"),
        ("let a = b || c", "let a = b or c"),
        ("let a = !b", "let a = not b"),
        ("let a = 'oak'", "let a = \"oak\""),
        ("let a = \u{201c}oak\u{201d}", "let a = \"oak\""),
        ("let a = .5", "let a = 0.5"),
        ("let a = (b = c)", "let a = (b == c)"),
        ("let a = [b, c,]", "let a = [b, c]"),
        ("box b { w: 12 feet }", "box b { w: 12ft }"),
        ("box b { w: 12' 6in }", "box b { w: 12'-6\" }"),
        ("box b { c: #fff }", "box b { c: #ffffff }"),
        ("box b { r: 35 degrees }", "box b { r: 35deg }"),
    ] {
        let got = mended(text);
        clean(&got);
        assert_eq!(
            outline(&clean(&got).body),
            outline(&clean(fixed).body),
            "{text}: {got}"
        );
    }
}

// ---- Where each mistake is reported, and how ----

/// One text for each diagnostic of the lexer and the parser: `line:col: CODE message`.
#[test]
fn every_mistake_has_its_place_and_its_words() {
    let table = [
        ("level a at 0\n)", "2:1: E-PARSE expected a statement, found `)`"),
        ("wall a, wall b", "1:7: E-PARSE a statement ends at the end of its line; only fields are separated by commas"),
        ("wall a { } b", "1:12: E-PARSE a statement ends at the end of its line: `b` begins on a line of its own"),
        ("else { }", "1:1: E-PARSE this `else` has no `if` before it"),
        ("at (1m, 2m)", "1:1: E-PARSE `at` continues the statement above it, which cannot take a clause here"),
        ("}", "1:1: E-PARSE this `}` closes nothing"),
        ("wall a }", "1:8: E-PARSE this `}` closes nothing"),
        ("self", "1:1: E-PARSE a statement cannot begin with the reserved word `self`"),
        ("width: 3m", "1:1: E-PARSE `width: …` is a field, and a field stands in the body of a block"),
        ("for i in a { x: 1 }", "1:14: E-PARSE a field does not depend on an `if` or a `for`: write it in the body of its block, as `x: if … then … else …`"),
        ("x = 3m", "1:1: E-PARSE a value is named with `let`: `let x = …`"),
        ("wall a {", "1:8: E-PARSE this `{` is never closed"),
        ("wall a\n{ x: 1 }", "2:1: E-PARSE the `{` of a body stands on the last line of its statement"),
        ("wall a x: 1 }", "1:8: E-PARSE the `{` of the body is missing"),
        ("box b { { x: 1 }", "1:9: E-PARSE a body has one `{`"),
        ("box b { x: 1,, y: 2 }", "1:14: E-PARSE nothing stands before this comma"),
        ("box b { x }", "1:11: E-PARSE expected a colon and a value: a field is written `name: value`, found `}`"),
        ("box b { x: }", "1:12: E-PARSE expected a value, found `}`"),
        ("box b { x 1 }", "1:9: E-PARSE-FIELD a field is written with a colon: `x: …`"),
        ("box b { x = 1 }", "1:9: E-PARSE-FIELD a field is written with a colon: `x: …`"),
        ("box b { at p }", "1:9: E-PARSE-FIELD in a body a relation is a field: `at: …`"),
        ("box b { x: 1 y: 2 }", "1:14: E-PARSE expected the end of the value of `x`, found `y`"),
        ("box b { x: 1, x: 2 }", "1:15: E-PARAM-BOTH `x` is given twice"),
        ("box b { x: 1; y: 2 }", "1:13: E-PARSE a statement or a field ends at the end of its line, not at a `;`"),
        ("wall a { box b { } }", "1:10: E-NEST a statement cannot stand in the body of a `wall`: only the file, a `group`, a `define`, a `for` and an `if` hold statements"),
        ("defaults wall { let a = 1 }", "1:17: E-NEST a statement cannot stand in the body of a `defaults wall`: only the file, a `group`, a `define`, a `for` and an `if` hold statements"),
        ("wall \"a\"", "1:6: E-PARSE a name is a word without quotes, of letters, digits and `_`"),
        ("wall a b", "1:8: E-PARSE expected a clause, a body or the end of the line, found `b`"),
        ("wall a on", "1:8: E-PARSE expected the value of `on`, found the end of the text"),
        ("wall a on b c", "1:13: E-PARSE expected the end of the value of `on`, found `c`"),
        ("wall a from b", "1:8: E-PARSE `from` is followed by `to`: `from a to b`"),
        ("wall a to b", "1:8: E-PARSE `to` needs a `from` before it: `from a to b`"),
        ("let", "1:4: E-PARSE expected a name after `let`, found the end of the text"),
        ("let a", "1:6: E-PARSE expected `=`, found the end of the text"),
        ("let f() = 1", "1:7: E-PARSE expected the name of an argument, found `)`"),
        ("let for = 1", "1:5: E-PARSE `for` is a reserved word and cannot be a name"),
        ("let a = ", "1:8: E-PARSE expected the value, found the end of the text"),
        ("let a = 1 2", "1:11: E-PARSE expected the end of the value, found `2`"),
        ("let a = 1 +\n  2", "1:12: E-PARSE an expression goes on over a line end only inside parentheses or brackets"),
        ("let a = (1, 2", "1:14: E-PARSE expected `,` or `)`, found the end of the text"),
        ("let a = 1)", "1:10: E-PARSE expected the end of the value, found `)`"),
        ("let a = (1 2)", "1:12: E-PARSE expected `,` or `)`, found `2`"),
        ("let a = [1,]", "1:11: E-PARSE a list does not end with a comma"),
        ("let a = ()", "1:10: E-PARSE a tuple has two values or more"),
        ("let a = f(x = 1)", "1:13: E-PARSE-FIELD a label ends with a colon: `x: …`"),
        ("let a = (x = 1)", "1:12: E-PARSE a comparison is written `==`"),
        ("let a = a < b < c", "1:15: E-PARSE comparisons do not chain: write `a < b and b < c`"),
        ("let a = 1..2..3", "1:13: E-PARSE a range has two ends"),
        ("let a = not not b", "1:13: E-PARSE `not` binds less tightly than this: put it in parentheses"),
        ("let a = --b", "1:10: E-PARSE a second `-` needs parentheses: `-(-x)`"),
        ("let a = {}", "1:10: E-PARSE expected a name and a colon, found `}`"),
        ("let a = { b: 1, b: 2 }", "1:17: E-PARAM-BOTH `b` is given twice"),
        ("let a = if b then c", "1:20: E-PARSE expected `else`, found the end of the text"),
        ("let a = b.", "1:11: E-PARSE expected a name after `.`, found the end of the text"),
        ("let a = b[]", "1:11: E-PARSE expected a value, found `]`"),
        ("let a = 3(b)", "1:10: E-PARSE only a function or a method is called with `(`"),
        ("let a = [x for in y]", "1:16: E-PARSE expected the name of the variable, found `in`"),
        ("let a = then", "1:9: E-PARSE expected a value, found `then`"),
        ("param a", "1:8: E-PARSE expected `:` and the type of the parameter, found the end of the text"),
        ("param a:", "1:9: E-PARSE expected a type, found the end of the text"),
        ("param a: Length(", "1:17: E-PARSE expected a value, found the end of the text"),
        ("param a: List", "1:14: E-PARSE expected `<` and the type of the items, found the end of the text"),
        ("param a: 3", "1:10: E-PARSE expected a type, found `3`"),
        ("define d", "1:9: E-PARSE expected `{`, found the end of the text"),
        ("define d in stair { }", "1:13: E-PARSE a kind is hosted in `wall`, `roof` or `floor`, not in `stair`"),
        ("define d { if a { void { } } }", "1:19: E-PARSE the `void` section stands in the body of the `define`, not under an `if` or a `for`: put those inside it"),
        ("define d { void }", "1:17: E-PARSE expected a name or `{`, found `}`"),
        ("for in a { }", "1:5: E-PARSE expected the name of the loop variable, found `in`"),
        ("for i a { }", "1:7: E-PARSE expected `in`, found `a`"),
        ("for for i in a { }", "1:5: E-PARSE expected the name of the loop variable, found `for`"),
        ("if a", "1:5: E-PARSE expected `{`, found the end of the text"),
        ("if { }", "1:4: E-PARSE expected a value, found `{`"),
        ("require", "1:8: E-PARSE expected the condition, found the end of the text"),
        ("defaults { }", "1:10: E-PARSE expected a kind after `defaults`, found `{`"),
        ("let a = 6 in", "1:9: E-UNIT-SPACE a unit follows its number without a space: `6in`"),
        ("let a = 3km", "1:9: E-PARSE `km` is not a unit: a length ends in `m`, `cm`, `mm`, `ft` or `in`, an angle in `deg`"),
        ("let a = 12' 6in", "1:9: E-PARSE a length uses marks or letters, not both: `12'-6\"` or `12ft 6in`"),
        ("let a = 12 feet", "1:9: E-PARSE `feet` is written `ft`: `12ft`"),
        ("let a = 99999999999999999999m", "1:9: E-PARSE this length is larger than can be kept"),
        ("let a = 99999999999999999999", "1:9: E-PARSE this number is too large"),
        ("let a = 1:2:3", "1:9: E-PARSE a ratio is two plain numbers, as in `10:12` or `1:50`"),
        ("let a = .5", "1:9: E-PARSE a number starts with a digit"),
        ("let a = \"b", "1:9: E-PARSE this string is not closed: a string ends with `\"` on the same line"),
        ("let a = 'b'", "1:9: E-PARSE a string is written in double quotes"),
        ("let a = 'b", "1:9: E-PARSE `'` is the foot mark, directly after a number; a string is written in double quotes"),
        ("let a = \"\\n\"", "1:9: E-PARSE the only escapes in a string are `\\\"` and `\\\\`"),
        ("let a = #12", "1:9: E-PARSE a colour is `#` and 6 or 8 hexadecimal digits"),
        ("let a = #fff", "1:9: E-PARSE a colour is `#` and 6 or 8 hexadecimal digits"),
        ("# b", "1:1: E-COMMENT a comment starts with `//`"),
        ("/* b */", "1:1: E-COMMENT a comment runs from `//` to the end of its line"),
        ("let a = @12", "1:9: E-PARSE a record id is `@` and exactly 26 characters of lower-case Crockford base 32 (`0` to `9`, `a` to `z` without `i`, `l`, `o` and `u`), the first `0` to `7`"),
        ("let a = b % c", "1:11: E-PARSE there is no `%` operator: `%` is only the percent mark, directly after a number; use `mod(a, b)`"),
        ("let a = b && c", "1:11: E-PARSE the operator is written `and`, not `&&`"),
        ("let a = !b", "1:9: E-PARSE the operator is written `not`, not `!`"),
        ("wall a;", "1:7: E-PARSE a statement or a field ends at the end of its line, not at a `;`"),
        ("let a = $", "1:9: E-PARSE `$` has no meaning here"),
        ("let a = “b”", "1:9: E-PARSE a string is written in straight double quotes"),
        ("let a = “b", "1:9: E-PARSE `“` is not a quote mark of the language; write `'` for feet, `\"` for inches and strings"),
        ("let a = 35°", "1:9: E-PARSE an angle is written with `deg`"),
        ("let a = 1/2deg", "1:9: E-PARSE an angle is a whole number or a decimal followed by `deg`"),
    ];
    for (text, want) in table {
        assert_eq!(faults(text), [want], "{text}");
    }
}

// ---- Recovery ----

const AROUND: (&str, &str) = ("level a at 0\n", "\nwall z on a { height: 3m }");

/// Mistakes of every kind between two good statements: one error, and both neighbours are read.
#[test]
fn one_mistake_gives_one_error_and_its_neighbours_are_read() {
    for bad in [
        "wall w on",
        "wall w on a.",
        "wall w on (a",
        "wall w on a)",
        "wall w on a }",
        "wall w on a { height: }",
        "wall w on a { height: 3m",
        "wall w on a height: 3m }",
        "wall w on a { { height: 3m }",
        "wall w on a { { height: 3m } }",
        "wall w on a { height: [1, 2 }",
        "wall w on a { height: (1m + ), top: b }",
        "wall w on a { height: 3 4 }",
        "wall w on a { ? }",
        "wall w on a ; ",
        "wall w from (1m, 2m) (3m, 4m)",
        "let x",
        "let x = ",
        "let x = 3 +",
        "let x = \"open",
        "for i in 0..3 box b }",
        "for i in 0..3 {\n  box b",
        "if a {\n  box b on c.\n}",
        "define d in {\n  width: 3m\n}",
        "group g {\n  wall v on (a\n  wall u on a\n}",
        "param p: Length( = 3m",
        "x = 3m",
        "width: 3m",
        "3m",
        "$",
    ] {
        let text = format!("{}{bad}{}", AROUND.0, AROUND.1);
        let found = faults(&text);
        assert_eq!(found.len(), 1, "{bad}:\n{}", found.join("\n"));
        let shown = outline(&parse(&text).0.body);
        assert!(shown.starts_with("level a <At 0>\n"), "{bad}:\n{shown}");
        assert!(
            shown.ends_with("\nwall z <On a>\n  height: 3/1M\n"),
            "{bad}:\n{shown}"
        );
    }
}

#[test]
fn two_mistakes_give_two_errors_in_source_order() {
    let text = "wall a on\nwall b on g\nwall c { x: 1 +, y: 2 * }\n)";
    let lines: Vec<String> = faults(text)
        .iter()
        .map(|f| f.split(':').next().unwrap().into())
        .collect();
    assert_eq!(lines, ["1", "3", "3", "4"]);
}

/// "Unparseable statements are kept verbatim": the text, comments and line ends included.
#[test]
fn a_statement_that_does_not_parse_is_kept_as_it_is_written() {
    for bad in [
        "let 3   =  x",
        "define  bay ",
        "define d as { // why\n    width:  3m // three\n  }",
    ] {
        let text = format!("level a at 0\n{bad}\nlevel b at 1");
        let (ast, _, diags) = parse(&text);
        assert_eq!(diags.len(), 1, "{bad}: {:?}", faults(&text));
        let Entry::Item(item) = &ast.body.entries[1] else {
            panic!()
        };
        assert_eq!(item.stmt, Stmt::Invalid(bad.trim_end().into()));
        assert_eq!(item.span.of(&text), bad.trim_end());
        assert_eq!(ast.body.entries.len(), 3, "{bad}");
    }
}

/// A value that does not parse costs that value, not its statement.
#[test]
fn a_value_that_does_not_parse_is_kept_in_its_field() {
    let text = "box b on g {\n  x: 1 +  * 2 // why\n  y: 2\n}";
    let (ast, ..) = parse(text);
    assert_eq!(
        outline(&ast.body),
        "box b <On g>\n  x: INVALID<1 +  * 2>\n  y: 2\n"
    );
    let fields: Vec<_> = first(&ast).stmt.bodies()[0].fields().collect();
    assert_eq!(
        fields[0].trivia.trailing.as_ref().unwrap().text.trim(),
        "why"
    );
}

#[test]
fn a_brace_that_is_never_closed_is_found_by_the_indentation() {
    let text = "group g {\n  wall w on a {\n    height: 3m\n  box b on a\n}\nlevel z at 0";
    assert_eq!(faults(text), ["2:15: E-PARSE this `{` is never closed"]);
    let want = "group g\n  wall w <On a>\n    height: 3/1M\n  box b <On a>\nlevel z <At 0>\n";
    assert_eq!(outline(&parse(text).0.body), want);
}

#[test]
fn a_brace_that_is_missing_is_put_where_it_belongs() {
    let want = "wall w <On a>\n  height: 3/1M\n  top: b\nlevel z <At 0>\n";
    for text in [
        "wall w on a height: 3m, top: b }\nlevel z at 0",
        "wall w on a\n  height: 3m\n  top: b\n}\nlevel z at 0",
        "wall w on a\n{\n  height: 3m\n  top: b\n}\nlevel z at 0",
    ] {
        assert_eq!(one(text).code, codes::E_PARSE);
        assert_eq!(outline(&parse(text).0.body), want, "{text}");
    }
}

#[test]
fn a_bracket_that_is_never_closed_ends_with_its_line() {
    let text = "let p = [\n  (1m, 2m),\n  (3m, 4m)\nlevel z at 0\nlevel y at 1";
    assert_eq!(faults(text).len(), 1);
    let shown = outline(&parse(text).0.body);
    assert!(
        shown.ends_with("level z <At 0>\nlevel y <At 1>\n"),
        "{shown}"
    );
}

/// No text exhausts the stack.
#[test]
fn nesting_is_limited() {
    for (open, close) in [
        ("group g {\n", "}\n"),
        ("if a {\n", "}\n"),
        ("box b { ", "} "),
    ] {
        let text = format!("{}{}level z at 0", open.repeat(3000), close.repeat(3000));
        let (_, _, diags) = parse(&text);
        assert!(!diags.is_empty());
        assert!(!parse(&open.repeat(3000)).2.is_empty());
    }
    parse(&format!("if a {{ }}{}", " else if a { }".repeat(3000)));
    parse(&format!("param p: {}", "List<".repeat(3000)));
    parse(&"}".repeat(3000));
    clean(&format!("{}{}", "group g {\n".repeat(40), "}\n".repeat(40)));
}

// ---- The models with one mistake ----

/// Every text a model gives when one token is dropped has one error or none, and the statements round it are read.
#[test]
fn a_model_without_one_of_its_tokens_has_at_most_one_error() {
    for name in MODELS {
        let text = model(name);
        let whole = clean(&text);
        let each = |e: &Entry| match e {
            Entry::Item(i) => (i.span, i.span.of(&text).to_string()),
            Entry::Field(_) => panic!(),
        };
        let statements: Vec<_> = whole.body.entries.iter().map(each).collect();
        for t in &lex(&text).tokens {
            let (from, to) = (t.span.start as usize, t.span.end as usize);
            let cut = format!("{}{}", &text[..from], &text[to..]);
            let found = faults(&cut);
            assert!(
                found.len() <= 1,
                "{name} without {:?} at {from}:\n{}",
                &text[from..to],
                found.join("\n")
            );
            let (ast, ..) = parse(&cut);
            let left: Vec<&str> = ast.body.items().map(|i| i.span.of(&cut)).collect();
            for (n, (_, s)) in statements.iter().enumerate() {
                // The first word of a statement may make it part of the one above.
                let near = statements
                    .get(n + 1)
                    .is_some_and(|(next, _)| next.start == t.span.start);
                let hit = statements[n].0.contains(t.span) || near;
                assert!(
                    hit || left.contains(&s.as_str()),
                    "{name} without {:?} at {from} lost {s}",
                    &text[from..to]
                );
            }
        }
    }
}

/// The same for one character, line ends included.
#[test]
fn a_model_without_one_of_its_characters_has_at_most_one_error() {
    for name in MODELS {
        let text = model(name);
        for (i, c) in text.char_indices() {
            let cut = format!("{}{}", &text[..i], &text[i + c.len_utf8()..]);
            let found = faults(&cut);
            assert!(
                found.len() <= 1,
                "{name} without {c:?} at {i}:\n{}",
                found.join("\n")
            );
        }
    }
}

/// A character that means nothing before any token gives one error. A token written twice gives one or none, save where
/// a second brace moves the end of a body.
#[test]
fn a_model_with_one_token_too_many_has_one_error() {
    for name in MODELS {
        let text = model(name);
        for t in &lex(&text).tokens {
            let (from, to) = (t.span.start as usize, t.span.end as usize);
            let token = &text[from..to];
            let found = faults(&format!("{}$ {}", &text[..from], &text[from..]));
            assert_eq!(
                found.len(),
                1,
                "{name}, `$` before {token} at {from}:\n{}",
                found.join("\n")
            );
            let found = faults(&format!("{}{token} {}", &text[..from], &text[from..]));
            let most = if matches!(token, "{" | "}") { 2 } else { 1 };
            assert!(
                found.len() <= most,
                "{name}, {token} twice at {from}:\n{}",
                found.join("\n")
            );
        }
    }
}

/// A file of nothing but mistakes is read in one pass: with work that grows with the square of its length this test
/// would take minutes.
#[test]
fn a_file_of_mistakes_is_read_to_its_end() {
    for (part, times) in [
        ("wall a $ ", 40_000),
        ("wall a x: 1 }\n", 4_000),
        ("x: 1 +, ", 8_000),
        ("}\n", 40_000),
        ("group g {\n", 40_000),
        ("(", 40_000),
        ("\"", 40_000),
        ("# c\n", 40_000),
    ] {
        assert!(!parse(&part.repeat(times)).2.is_empty(), "{part}");
    }
}

// ---- Any text ----

fn soup() -> impl Strategy<Value = String> {
    let words = vec![
        "let", "param", "define", "for", "if", "else", "require", "defaults", "group", "wall",
        "box", "void", "a", "b", "x", "on", "in", "at", "from", "to", "through", "as", "and",
        "not", "then", "3", "2m", "6 in", "9:12", "\"s\"", "\"", "'", "(", ")", "[", "]", "{", "{",
        "}", "}", ",", ":", ":", ".", "..", "+", "-", "*", "=", "==", "<", ">", "|", "&&", ";",
        "// c\n", "# c\n", "/*", "*/", "\n", "\n", "\n  ", "@", "$", "é",
    ];
    prop::collection::vec(prop::sample::select(words), 0..40).prop_map(|w| w.join(" "))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1024))]

    /// Any text gives a tree and a map and never a panic, every diagnostic has its place, and a fix that sets a field
    /// sets one the map knows to a value without a mistake.
    #[test]
    fn any_text_parses(text in prop_oneof![soup(), "\\PC{0,60}"]) {
        let (ast, map, diags) = parse(&text);
        for d in &diags {
            let at = map.locate(d.at.as_ref().unwrap());
            prop_assert!(at.is_some(), "{:?}", d);
            let at = at.unwrap();
            prop_assert!(text.get(at.start as usize..at.end as usize).is_some(), "{:?} {:?}", d, at);
            for op in d.fixes.iter().flat_map(|f| &f.ops) {
                if let Op::SetField { id, field, value: Some(v) } = op {
                    prop_assert!(d.code == codes::E_NEST || map.fields.contains_key(&(*id, field.clone())));
                    prop_assert!(!v.0.contains('\n'));
                }
            }
        }
        // A statement that was given up has been reported.
        let given_up = ast.items().iter().any(|i| matches!(i.stmt, Stmt::Invalid(_)));
        prop_assert!(!given_up || !diags.is_empty());
        // Parsing is a function of the text.
        prop_assert_eq!(parse(&text), (ast, map, diags));
    }
}
