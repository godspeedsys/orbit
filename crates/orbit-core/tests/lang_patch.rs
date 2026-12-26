//! One op on the text of a bare file (2.8): "each op replaces one field's span or one statement's span, or inserts a
//! printed statement, and nothing else in the file is touched". Every expected text is written out.

mod lang_common;
mod lang_import_support;
mod lang_patch_support;

use lang_common::catalog::catalog;
use lang_common::model;
use lang_patch_support::*;
use orbit_core::diag::codes;
use orbit_core::doc::*;
use orbit_core::expr::{ExprSrc, KindRef};
use orbit_core::ids::*;
use orbit_core::lang::{patch, patch_all, patch_with};

/// The statement with a name, or the `n`th one, counted from 0, for `#n`.
fn at(text: &str, what: &str) -> RecordId {
    let b = bare(text);
    if let Some(n) = what.strip_prefix('#') {
        return b.ids[n.parse::<usize>().unwrap()];
    }
    let mut found = b.doc.records.values();
    let found = found.find(|r| r.name.as_deref() == Some(what));
    found.unwrap_or_else(|| panic!("no {what} in {text}")).id
}

/// A value as the document of the text stores it: `$name$` is the id of a statement.
fn stored(text: &str, value: &str) -> ExprSrc {
    let mut out = value.to_string();
    while let Some(i) = out.find('$') {
        let j = i + 1 + out[i + 1..].find('$').unwrap();
        let id = at(text, &out[i + 1..j]).spelled();
        out.replace_range(i..=j, &id);
    }
    ExprSrc(out.into())
}

fn set(text: &str, what: &str, field: &str, value: Option<&str>) -> Op {
    let value = value.map(|v| stored(text, v));
    Op::SetField {
        id: at(text, what),
        field: field.into(),
        value,
    }
}

fn name(text: &str, what: &str, new: Option<&str>) -> Op {
    Op::SetName {
        id: at(text, what),
        name: new.map(Sym::from),
    }
}

fn note(text: &str, what: &str, new: Option<&str>) -> Op {
    Op::SetNote {
        id: at(text, what),
        note: new.map(String::from),
    }
}

/// Into a statement (`""` is the file), behind another (`""` is first).
fn place(text: &str, parent: &str, after: &str) -> (Option<RecordId>, Option<RecordId>) {
    let of = |w: &str| (!w.is_empty()).then(|| at(text, w));
    (of(parent), of(after))
}

fn moved(text: &str, what: &str, parent: &str, after: &str) -> Op {
    let (parent, after) = place(text, parent, after);
    Op::Move {
        id: at(text, what),
        parent,
        after,
    }
}

fn delete(text: &str, what: &str) -> Op {
    Op::Delete { id: at(text, what) }
}

fn block(kind: &str) -> RecordKind {
    RecordKind::Block(KindRef::Builtin(kind.into()))
}

const NEW: RecordId = RecordId(0x1000);

fn insert(
    text: &str,
    (parent, after): (&str, &str),
    kind: RecordKind,
    name: Option<&str>,
    fields: &[(&str, &str)],
    note: Option<&str>,
) -> Op {
    let (parent, after) = place(text, parent, after);
    let fields = fields.iter().map(|(k, v)| ((*k).into(), stored(text, v)));
    Op::Insert {
        id: NEW,
        parent,
        after,
        kind,
        name: name.map(Sym::from),
        fields: fields.collect(),
        note: note.map(String::from),
    }
}

#[track_caller]
fn gives(text: &str, op: Op, want: &str) {
    let got = patched(text, &[op]);
    assert_eq!(
        got, want,
        "\n--- from\n{text}\n--- got\n{got}\n--- want\n{want}"
    );
}

// ---- SetField ----

#[test]
fn a_value_is_replaced_where_it_stands() {
    for (text, what, field, value, want) in [
        // A clause, a body field, a field of one of many, spacing and comments as the author has them.
        (
            "wall  a   on g  { height:   2m }\nlevel g at 0\n",
            "a",
            "height",
            "3m",
            "wall  a   on g  { height:   3m }\nlevel g at 0\n",
        ),
        (
            "box b at (1m, 2m) // here\n",
            "b",
            "at",
            "(3m, 2m)",
            "box b at (3m, 2m) // here\n",
        ),
        (
            "box b {\n  size: 1m // wide\n  // of oak\n  material: a\n}\n",
            "b",
            "size",
            "2m",
            "box b {\n  size: 2m // wide\n  // of oak\n  material: a\n}\n",
        ),
        (
            "wall w from (0, 0) to (1m, 0)\n",
            "w",
            "to",
            "(2m, 0)",
            "wall w from (0, 0) to (2m, 0)\n",
        ),
        (
            "let a = 1m\nlet  b=a * 2 // twice\n",
            "b",
            "value",
            "$a$ * 3",
            "let a = 1m\nlet  b=a * 3 // twice\n",
        ),
        // The other statements.
        (
            "let f(x, y) = x\n",
            "f",
            "args",
            "x, y, z",
            "let f(x, y, z) = x\n",
        ),
        (
            "define d {\n  param p: Length = 1m\n}\n",
            "p",
            "default",
            "2m",
            "define d {\n  param p: Length = 2m\n}\n",
        ),
        (
            "define d {\n  param p: Length = 1m\n}\n",
            "p",
            "type",
            "Int",
            "define d {\n  param p: Int = 1m\n}\n",
        ),
        (
            "define d in Face as window {}\n",
            "d",
            "class",
            "door",
            "define d in Face as door {}\n",
        ),
        (
            "for i in 0..3 {\n  box b\n}\n",
            "#0",
            "in",
            "0..4",
            "for i in 0..4 {\n  box b\n}\n",
        ),
        (
            "if 1 < 2 {\n  box b\n}\n",
            "#0",
            "cond",
            "2 < 1",
            "if 2 < 1 {\n  box b\n}\n",
        ),
        (
            "require 1 < 2, \"so\"\n",
            "#0",
            "message",
            "\"no\"",
            "require 1 < 2, \"no\"\n",
        ),
        (
            "defaults wall { height: 1m, thickness: 2m }\n",
            "#0",
            "height",
            "3m",
            "defaults wall { height: 3m, thickness: 2m }\n",
        ),
        // The value of a clause that is a list has no brackets.
        (
            "chimney c through a, b\nfloor a\nfloor b\n",
            "c",
            "through",
            "[$b$, $a$]",
            "chimney c through b, a\nfloor a\nfloor b\n",
        ),
    ] {
        gives(text, set(text, what, field, Some(value)), want);
    }
}

#[test]
fn a_value_that_no_clause_can_hold_goes_into_the_body() {
    // `from` and `to` are one clause: neither stands alone.
    let text = "level g at 0\nstair s from g to 3m\n";
    gives(
        text,
        set(text, "s", "to", None),
        "level g at 0\nstair s { from: g }\n",
    );
    // `at { … }` would be the body.
    let text = "box b at 1m\n";
    let got = patched(text, &[set(text, "b", "at", Some("{ a: 1 }"))]);
    assert!(got.contains("{ a: 1 }"), "{got}");
}

#[test]
fn a_new_field_joins_the_others() {
    for (text, what, field, value, want) in [
        // Fields on one line stay on it.
        (
            "box b { size: 1m }\n",
            "b",
            "height",
            "2m",
            "box b { size: 1m, height: 2m }\n",
        ),
        (
            "box b { size: 1m, height: 1m } // so\n",
            "b",
            "tilt",
            "2deg",
            "box b { size: 1m, height: 1m, tilt: 2deg } // so\n",
        ),
        // One to a line stay so, behind a comment too.
        (
            "box b {\n    size: 1m // wide\n}\n",
            "b",
            "height",
            "2m",
            "box b {\n    size: 1m // wide\n    height: 2m\n}\n",
        ),
        (
            "box b {\n  size: 1m,\n}\n",
            "b",
            "height",
            "2m",
            "box b {\n  size: 1m,\n  height: 2m\n}\n",
        ),
        // No body, an empty one, one with statements alone.
        (
            "box b // so\n",
            "b",
            "size",
            "1m",
            "box b { size: 1m } // so\n",
        ),
        ("box b {}\n", "b", "size", "1m", "box b { size: 1m }\n"),
        (
            "box b {\n}\n",
            "b",
            "size",
            "1m",
            "box b {\n  size: 1m\n}\n",
        ),
        (
            "box b {\n  door d {}\n}\n",
            "b",
            "size",
            "1m",
            "box b {\n  size: 1m\n  door d {}\n}\n",
        ),
        // A relation is a clause, behind the others.
        (
            "level g at 0\nbox b { size: 1m }\n",
            "b",
            "on",
            "$g$",
            "level g at 0\nbox b on g { size: 1m }\n",
        ),
        (
            "level g at 0\nbox b on g { size: 1m }\n",
            "b",
            "at",
            "(1m, 2m)",
            "level g at 0\nbox b on g at (1m, 2m) { size: 1m }\n",
        ),
        (
            "level g at 0\nbox\n",
            "#1",
            "on",
            "$g$",
            "level g at 0\nbox on g\n",
        ),
        // What the other statements have places for.
        ("let f = 1m\n", "f", "args", "x", "let f(x) = 1m\n"),
        (
            "define d {\n  param p: Length { doc: \"x\" }\n}\n",
            "p",
            "default",
            "1m",
            "define d {\n  param p: Length = 1m { doc: \"x\" }\n}\n",
        ),
        (
            "define d {}\n",
            "d",
            "class",
            "door",
            "define d as door {}\n",
        ),
        (
            "define d as door {}\n",
            "d",
            "host",
            "Face",
            "define d in Face as door {}\n",
        ),
        (
            "require 1 < 2\n",
            "#0",
            "message",
            "\"no\"",
            "require 1 < 2, \"no\"\n",
        ),
    ] {
        gives(text, set(text, what, field, Some(value)), want);
    }
}

#[test]
fn a_field_goes_without_a_trace() {
    for (text, what, field, want) in [
        (
            "box b { size: 1m, height: 2m, tilt: 3deg }\n",
            "b",
            "size",
            "box b { height: 2m, tilt: 3deg }\n",
        ),
        (
            "box b { size: 1m, height: 2m, tilt: 3deg }\n",
            "b",
            "height",
            "box b { size: 1m, tilt: 3deg }\n",
        ),
        (
            "box b { size: 1m, height: 2m, tilt: 3deg }\n",
            "b",
            "tilt",
            "box b { size: 1m, height: 2m }\n",
        ),
        ("box b { size: 1m }\nbox c\n", "b", "size", "box b\nbox c\n"),
        (
            "box b {\n  size: 1m\n  height: 2m\n}\n",
            "b",
            "size",
            "box b {\n  height: 2m\n}\n",
        ),
        // The comment on its line stays.
        (
            "box b {\n  size: 1m // wide\n  height: 2m\n}\n",
            "b",
            "size",
            "box b {\n  // wide\n  height: 2m\n}\n",
        ),
        (
            "level g at 0\nbox b on g at 1m { size: 1m }\n",
            "b",
            "on",
            "level g at 0\nbox b at 1m { size: 1m }\n",
        ),
        (
            "level g at 0\nbox b on g // so\n",
            "b",
            "on",
            "level g at 0\nbox b // so\n",
        ),
        (
            "wall w\n  from (0, 0) to (1m, 0)\n  at 2m\n",
            "w",
            "at",
            "wall w\n  from (0, 0) to (1m, 0)\n",
        ),
        ("let f(x) = 1m\n", "f", "args", "let f = 1m\n"),
        (
            "define d in Face as door {}\n",
            "d",
            "host",
            "define d as door {}\n",
        ),
        (
            "define d in Face as door {}\n",
            "d",
            "class",
            "define d in Face {}\n",
        ),
        (
            "require 1 < 2, \"no\"\n",
            "#0",
            "message",
            "require 1 < 2\n",
        ),
        (
            "define d {\n  param p: Length = 1m\n}\n",
            "p",
            "default",
            "define d {\n  param p: Length\n}\n",
        ),
    ] {
        gives(text, set(text, what, field, None), want);
    }
}

/// A field that is given twice has one value in the document, and one in the text after an edit of it.
#[test]
fn a_field_given_twice_is_left_once() {
    let text = "box b { size: 1m, height: 2m, size: 3m }\n";
    gives(
        text,
        set(text, "b", "size", Some("4m")),
        "box b { size: 4m, height: 2m }\n",
    );
}

#[test]
fn a_comment_inside_a_value_is_kept() {
    let text = "box b {\n  size: [\n    1m, // one\n    2m,\n  ]\n}\n";
    let got = patched(text, &[set(text, "b", "size", Some("3m"))]);
    assert_eq!(got, "// one\nbox b {\n  size: 3m\n}\n");
}

#[test]
fn a_statement_keeps_what_it_cannot_be_without() {
    for (text, field) in [
        ("let a = 1m\n", "value"),
        ("require 1 < 2\n", "cond"),
        ("for i in 0..2 {}\n", "in"),
        ("if 1 < 2 {}\n", "cond"),
    ] {
        let (code, message) = refused(text, &[set(text, "#0", field, None)]);
        assert_eq!(code, codes::E_PATCH);
        assert!(
            message.contains(&format!("not complete without its `{field}`")),
            "{message}"
        );
    }
    let text = "require 1 < 2\n";
    let (code, message) = refused(text, &[set(text, "#0", "height", Some("1m"))]);
    assert_eq!(
        (code, &*message),
        (
            codes::E_PATCH,
            "a statement of this kind has no place for `height`"
        )
    );
}

// ---- SetName ----

/// "`SetName` patches the declaration token and every token in the file that resolves to the record."
#[test]
fn a_rename_rewrites_every_reference() {
    let text = "\
// The wall a stands on g.
level g at 0
wall  a on g { height: 2m, tags: [\"a\"] } // a
wall b on a { height: a.top - g.at }
define post { param a: Length }
group k {
  box a
  box c at a.south
}
roof r on [a, b] { a: 1 }
for i in 0..2 { box s at (a.length * i, 0) }
";
    let want = "\
// The wall a stands on g.
level g at 0
wall  north on g { height: 2m, tags: [\"a\"] } // a
wall b on north { height: north.top - g.at }
define post { param a: Length }
group k {
  box a
  box c at a.south
}
roof r on [north, b] { a: 1 }
for i in 0..2 { box s at (north.length * i, 0) }
";
    let wall = Op::SetName {
        id: bare(text).ids[1],
        name: Some("north".into()),
    };
    gives(text, wall, want);
}

#[test]
fn a_rename_of_what_statements_are_made_of() {
    // A definition: the word that a statement begins with.
    let text = "define post { param h: Length }\npost p { h: 1m }\ndefaults post { h: 2m }\n";
    gives(
        text,
        name(text, "post", Some("pole")),
        "define pole { param h: Length }\npole p { h: 1m }\ndefaults pole { h: 2m }\n",
    );
    // A parameter: the keys of the instances.
    gives(
        text,
        name(text, "h", Some("rise")),
        "define post { param rise: Length }\npost p { rise: 1m }\ndefaults post { rise: 2m }\n",
    );
    // A function, and a value.
    let text = "let f(x) = x * 2\nlet a = f(1m)\nbox b { size: f(a) }\n";
    gives(
        text,
        name(text, "f", Some("twice")),
        "let twice(x) = x * 2\nlet a = twice(1m)\nbox b { size: twice(a) }\n",
    );
    // A loop variable is a field.
    let text = "for i in 0..2 {\n  box b at i * 1m { size: i * 2m }\n}\n";
    gives(
        text,
        set(text, "#0", "var", Some("n")),
        "for n in 0..2 {\n  box b at n * 1m { size: n * 2m }\n}\n",
    );
    // Every word of a path.
    let text = "group g {\n  wall w\n}\nbox b on g.w\n";
    gives(
        text,
        name(text, "g", Some("h")),
        "group h {\n  wall w\n}\nbox b on h.w\n",
    );
    gives(
        text,
        name(text, "w", Some("v")),
        "group g {\n  wall v\n}\nbox b on g.v\n",
    );
}

#[test]
fn a_name_comes_and_goes() {
    let text = "level g at 0\nbox on g { size: 1m }\nbox b\ngroup { box c }\n";
    gives(
        text,
        name(text, "#1", Some("a")),
        "level g at 0\nbox a on g { size: 1m }\nbox b\ngroup { box c }\n",
    );
    gives(
        text,
        name(text, "b", None),
        "level g at 0\nbox on g { size: 1m }\nbox\ngroup { box c }\n",
    );
    gives(
        text,
        name(text, "#3", Some("k")),
        "level g at 0\nbox on g { size: 1m }\nbox b\ngroup k { box c }\n",
    );
    // One that is named somewhere is declared by its id from then on.
    let text = "wall a\nbox b on a\n";
    let id = at(text, "a").spelled();
    gives(
        text,
        name(text, "a", None),
        &format!("wall {id}\nbox b on {id}\n"),
    );
    // And a value may be the first to name one.
    let text = "wall\nbox b\n";
    let id = at(text, "#0").spelled();
    gives(
        text,
        set(text, "b", "on", Some("$#0$")),
        &format!("wall {id}\nbox b on {id}\n"),
    );
}

/// "It is refused with `E-RENAME-CAPTURE` when the new name, resolved at any of those sites by the rules of 3.1, would mean
/// a different record or be shadowed there."
#[test]
fn a_rename_that_would_be_captured_is_refused() {
    for (text, what, new, why) in [
        ("a sibling has it", "a", "b", "wall a\nwall b\n"),
        (
            "a closer one shadows it",
            "a",
            "c",
            "wall a\ngroup g {\n  wall c\n  box b on a\n}\n",
        ),
        (
            "it would shadow",
            "b",
            "a",
            "wall a\ngroup g {\n  wall b\n  box c on a\n}\n",
        ),
        (
            "a loop variable shadows it",
            "a",
            "i",
            "let a = 1m\nfor i in 0..2 { box b { size: a } }\n",
        ),
        (
            "a parameter shadows it",
            "a",
            "p",
            "let a = 1m\nlet f(p) = p + a\n",
        ),
        (
            "a kind is made of it",
            "post",
            "wall",
            "define post {}\nwall w\npost p\n",
        ),
    ]
    .map(|(why, what, new, text)| (text, what, new, why))
    {
        let (code, message) = refused(text, &[name(text, what, Some(new))]);
        assert_eq!(code, codes::E_RENAME_CAPTURE, "{why}: {message}");
    }
    let text = "wall a\nwall b\n";
    let (_, message) = refused(text, &[name(text, "a", Some("b"))]);
    assert_eq!(
        message,
        "`b` is the name of another statement in this scope"
    );
}

#[test]
fn a_name_that_is_none_is_refused() {
    let text = "wall a\nlet b = 1m\n";
    for (what, new) in [
        ("a", "1a"),
        ("a", "a b"),
        ("a", ""),
        ("b", "if"),
        ("a", "at"),
    ] {
        let (code, message) = refused(text, &[name(text, what, Some(new))]);
        assert_eq!(code, codes::E_PATCH, "{new}: {message}");
        assert!(message.contains("name"), "{message}");
    }
}

/// The record that a name was missing is made: the text says so by itself.
#[test]
fn a_name_may_be_what_others_were_waiting_for() {
    let text = "box b on a\nwall c\n";
    let b = bare(text);
    let op = name(text, "c", Some("a"));
    let new = patch_with(text, &b.doc, &b.map, &op, catalog()).unwrap();
    assert_eq!(new, "box b on a\nwall a\n");
    assert_eq!(bare(&new).diags, []);
}

// ---- SetNote ----

#[test]
fn a_note_is_the_comment_of_its_statement() {
    for (text, what, new, want) in [
        (
            "box a\nbox b\n",
            "b",
            Some("New."),
            "box a\n// New.\nbox b\n",
        ),
        ("// Old.\nbox a\n", "a", Some("New."), "// New.\nbox a\n"),
        ("box a // Old.\n", "a", Some("New."), "box a // New.\n"),
        ("// Old.\nbox a\nbox b\n", "a", None, "box a\nbox b\n"),
        ("box a // Old.\nbox b\n", "a", None, "box a\nbox b\n"),
        (
            "// One.\n// Two.\nbox a\n",
            "a",
            Some("One.\nThree."),
            "// One.\n// Three.\nbox a\n",
        ),
        (
            "// One.\nbox a\n",
            "a",
            Some("One.\nTwo.\nThree."),
            "// One.\n// Two.\n// Three.\nbox a\n",
        ),
        ("# Old.\nbox a\n", "a", Some("Old."), "// Old.\nbox a\n"),
        (
            "group g {\n  // Old.\n  box a\n}\n",
            "a",
            Some("New.\nLines."),
            "group g {\n  // New.\n  // Lines.\n  box a\n}\n",
        ),
        // What stands in the statement stays there.
        (
            "// Old.\nbox a {\n  size: 1m // wide\n}\n",
            "a",
            Some("New.\nLines.\nwide"),
            "// New.\n// Lines.\nbox a {\n  size: 1m // wide\n}\n",
        ),
        // And what stands free above it too.
        (
            "// Free.\n\n// Old.\nbox a\n",
            "a",
            Some("Free.\n\nNew.\nLines."),
            "// Free.\n\n// New.\n// Lines.\nbox a\n",
        ),
    ] {
        gives(text, note(text, what, new), want);
    }
}

// ---- Insert ----

#[test]
fn a_statement_goes_behind_the_one_it_names() {
    let text = "\
// The ground.
level g at 0 // so

// Free.

wall a on g
";
    let op = |place| {
        insert(
            text,
            place,
            block("box"),
            Some("n"),
            &[("on", "$g$"), ("size", "1m")],
            Some("New."),
        )
    };
    gives(
        text,
        op(("", "g")),
        "\
// The ground.
level g at 0 // so
// New.
box n on g { size: 1m }

// Free.

wall a on g
",
    );
    gives(
        text,
        op(("", "a")),
        "\
// The ground.
level g at 0 // so

// Free.

wall a on g
// New.
box n on g { size: 1m }
",
    );
    let first = patched(text, &[op(("", ""))]);
    assert!(first.ends_with(text), "{first}");
    assert!(
        first.starts_with("// New.\nbox n on g { size: 1m }\n"),
        "{first}"
    );
}

#[test]
fn a_statement_goes_into_a_body() {
    let new =
        |text: &str, after: &str| insert(text, ("a", after), block("door"), Some("n"), &[], None);
    for (text, after, want) in [
        ("wall a\n", "", "wall a {\n  door n {}\n}\n"),
        ("wall a {}\n", "", "wall a {\n  door n {}\n}\n"),
        ("wall a {\n}\n", "", "wall a {\n  door n {}\n}\n"),
        (
            "wall a { height: 1m }\n",
            "",
            "wall a {\n  height: 1m\n  door n {}\n}\n",
        ),
        (
            "wall a { door b {} }\n",
            "b",
            "wall a {\n  door b {}\n  door n {}\n}\n",
        ),
        (
            "wall a {\n    door b {} // so\n}\n",
            "b",
            "wall a {\n    door b {} // so\n    door n {}\n}\n",
        ),
        (
            "wall a {\n  height: 1m\n\n  door b {}\n}\n",
            "",
            "wall a {\n  height: 1m\n  door n {}\n\n  door b {}\n}\n",
        ),
        (
            "group g {\n  wall a\n}\n",
            "",
            "group g {\n  wall a {\n    door n {}\n  }\n}\n",
        ),
    ] {
        gives(text, new(text, after), want);
    }
}

#[test]
fn every_kind_of_statement_can_go_in() {
    use RecordKind::*;
    let text = "define d {\n  param p: Length\n}\n";
    for (parent, after, kind, name, fields, line) in [
        ("", "d", Let, Some("n"), vec![("value", "1m")], "let n = 1m"),
        (
            "",
            "d",
            Let,
            Some("n"),
            vec![("args", "x"), ("value", "x")],
            "let n(x) = x",
        ),
        (
            "",
            "d",
            Block(KindRef::Defined(at(text, "d"))),
            Some("n"),
            vec![],
            "d n",
        ),
        ("", "d", Group, Some("n"), vec![], "group n {}"),
        (
            "",
            "d",
            Define,
            Some("n"),
            vec![("class", "door")],
            "define n as door {}",
        ),
        (
            "",
            "d",
            Defaults(KindRef::Builtin("wall".into())),
            None,
            vec![("height", "1m")],
            "defaults wall { height: 1m }",
        ),
        (
            "",
            "d",
            For,
            None,
            vec![("var", "i"), ("in", "0..2")],
            "for i in 0..2 {}",
        ),
        ("", "d", If, None, vec![("cond", "1 < 2")], "if 1 < 2 {}"),
        (
            "",
            "d",
            Require,
            None,
            vec![("cond", "1 < 2"), ("message", "\"no\"")],
            "require 1 < 2, \"no\"",
        ),
    ] {
        let want = format!("{text}{line}\n");
        gives(
            text,
            insert(text, (parent, after), kind, name, &fields, None),
            &want,
        );
    }
    let param = insert(
        text,
        ("d", "p"),
        Param,
        Some("n"),
        &[("type", "Int"), ("default", "1")],
        None,
    );
    gives(
        text,
        param,
        "define d {\n  param p: Length\n  param n: Int = 1\n}\n",
    );
}

#[test]
fn an_else_goes_behind_its_if() {
    let text = "if 1 < 2 {\n  box a\n} // so\nbox b\n";
    let other = insert(text, ("#0", "a"), RecordKind::Else, None, &[], None);
    let got = patched(text, &[other]);
    assert!(got.starts_with("if 1 < 2 {\n  box a\n} else {}"), "{got}");
    // `else if` is an `else` with one `if` in it, and has no room for a second statement.
    let text = "if 1 < 2 {\n  box a\n} else if 2 < 3 {\n  box b\n}\n";
    let b = bare(text);
    let other = b
        .doc
        .records
        .values()
        .find(|r| r.kind == RecordKind::Else)
        .unwrap()
        .id;
    let inner = b.doc.children(Some(other))[0];
    let op = Op::Insert {
        id: NEW,
        parent: Some(other),
        after: Some(inner),
        kind: block("box"),
        name: Some("n".into()),
        fields: Default::default(),
        note: None,
    };
    gives(
        text,
        op,
        "\
if 1 < 2 {
  box a
} else {
  if 2 < 3 {
    box b
  }
  box n
}
",
    );
}

// ---- Delete ----

#[test]
fn a_statement_goes_with_its_lines() {
    for (text, what, want) in [
        ("box a\nbox b\nbox c\n", "b", "box a\nbox c\n"),
        (
            "box a\n\n// Of b.\nbox b { size: 1m } // so\n\nbox c\n",
            "b",
            "box a\n\nbox c\n",
        ),
        ("box a\n", "a", ""),
        ("box a\nbox b", "b", "box a\n"),
        ("group g {\n  box a\n}\n", "a", "group g {\n}\n"),
        ("group g { box a }\n", "a", "group g { }\n"),
        (
            "wall w {\n  height: 1m\n\n  door d {}\n}\n",
            "d",
            "wall w {\n  height: 1m\n}\n",
        ),
        ("group g {\n  box a\n  box b\n}\nbox c\n", "g", "box c\n"),
        // A comment that stands free belongs to no statement (2.8).
        (
            "// The boxes.\n\nbox a\nbox b\n",
            "a",
            "// The boxes.\n\nbox b\n",
        ),
    ] {
        let b = bare(text);
        let op = delete(text, what);
        let got = patch_with(text, &b.doc, &b.map, &op, catalog()).unwrap();
        assert_eq!(got, want, "{text}");
    }
}

#[test]
fn an_else_goes_alone() {
    let text = "if 1 < 2 {\n  box a\n} else {\n  box b\n}\nbox c\n";
    let b = bare(text);
    let other = b
        .doc
        .records
        .values()
        .find(|r| r.kind == RecordKind::Else)
        .unwrap()
        .id;
    gives(
        text,
        Op::Delete { id: other },
        "if 1 < 2 {\n  box a\n}\nbox c\n",
    );
}

/// The name of a statement that is gone stays where it was used, and is the mistake there that it is.
#[test]
fn a_reference_to_what_is_deleted_stays() {
    let text = "wall a\nbox b on a\n";
    let new = patched(text, &[delete(text, "a")]);
    assert_eq!(new, "box b on a\n");
    let codes: Vec<&str> = bare(&new).diags.iter().map(|d| d.code).collect();
    assert_eq!(codes, [codes::E_NAME_UNKNOWN]);
}

/// Unless the name would mean something else from then on.
#[test]
fn a_reference_does_not_pass_to_another_statement() {
    let text = "wall a\ngroup g {\n  wall a\n  box b on a\n}\n";
    let b = bare(text);
    let inner = b.ids[2];
    let new = patch_with(text, &b.doc, &b.map, &Op::Delete { id: inner }, catalog()).unwrap();
    assert_eq!(
        new,
        format!("wall a\ngroup g {{\n  box b on {}\n}}\n", inner.spelled())
    );
}

// ---- Move ----

#[test]
fn a_statement_moves_with_its_comments() {
    let text = "\
// First.
box a { size: 1m } // one
box b {
  // Kept as it is.
  size:   2m
}

group g {
  box c
}
";
    gives(
        text,
        moved(text, "a", "", "b"),
        "\
box b {
  // Kept as it is.
  size:   2m
}
// First.
box a { size: 1m } // one

group g {
  box c
}
",
    );
    gives(
        text,
        moved(text, "b", "g", "c"),
        "\
// First.
box a { size: 1m } // one

group g {
  box c
  box b {
    // Kept as it is.
    size:   2m
  }
}
",
    );
    gives(
        text,
        moved(text, "c", "", ""),
        "\
box c
// First.
box a { size: 1m } // one
box b {
  // Kept as it is.
  size:   2m
}

group g {
}
",
    );
}

/// The move carries what the same edit writes in the statement.
#[test]
fn a_moved_statement_is_edited_too() {
    let text = "box a { size: 1m }\ngroup g {\n  box b\n}\n";
    let ops = [
        set(text, "a", "size", Some("2m")),
        name(text, "a", Some("n")),
        moved(text, "a", "g", "b"),
        note(text, "a", Some("Moved.")),
    ];
    assert_eq!(
        patched(text, &ops),
        "group g {\n  box b\n  // Moved.\n  box n { size: 2m }\n}\n"
    );
}

/// A name that means the same from the new place is written so there.
#[test]
fn a_move_writes_the_path_that_is_needed() {
    let text = "group g {\n  wall w\n  box b on w\n}\n";
    gives(
        text,
        moved(text, "b", "", "g"),
        "group g {\n  wall w\n}\nbox b on g.w\n",
    );
}

#[test]
fn a_move_that_no_text_can_show_is_refused() {
    let text = "for i in 0..2 {\n  box b at i * 1m\n}\n";
    let (code, message) = refused(text, &[moved(text, "b", "", "#0")]);
    assert_eq!(
        (code, &*message),
        (
            codes::E_PATCH,
            "`i` cannot be named from there: it stands in another block"
        )
    );
    let text = "group g {\n  group h {}\n}\n";
    let (code, message) = refused(text, &[moved(text, "g", "h", "")]);
    assert_eq!(
        (code, &*message),
        (codes::E_PATCH, "a statement cannot stand inside itself")
    );
}

// ---- Restore, Guarded, Undecodable ----

/// A deleted record is not in a bare document; a document that still has it can bring it back.
#[test]
fn restore_writes_the_statement_again() {
    let text = "box a\nwall b { height: 2m }\nbox c on b\n";
    let b = bare(text);
    let id = at(text, "b");
    let gone = after(&b.doc, &[Op::Delete { id }]);
    let without = "box a\nbox c on b\n";
    let mut map = bare(without).map;
    // The map of the text without the wall, by the ids that the document has.
    let old = bare(without).ids;
    let ids = [at(text, "a"), at(text, "c")];
    for (old, new) in old.iter().zip(ids) {
        let s = map.statements.remove(old).unwrap();
        map.statements.insert(new, s);
    }
    let new = patch_with(without, &gone, &map, &Op::Restore { id }, catalog()).unwrap();
    assert_eq!(new, text);
}

#[test]
fn a_guarded_op_writes_only_what_it_expects() {
    let text = "box a { size: 1m }\n";
    // The inverse that `apply` gives is a guarded op.
    let b = bare(text);
    let (id, field) = (at(text, "a"), Sym::from("size"));
    let op = set(text, "a", "size", Some("2m"));
    let mut doc = b.doc.clone();
    let undo = doc.apply(&lang_import_support::change(1, vec![op])).inverse;
    let new = patched(text, &[set(text, "a", "size", Some("2m"))]);
    assert_eq!(new, "box a { size: 2m }\n");
    let map = bare(&new).map;
    let back = patch_all(&new, &doc, &map, &undo, catalog()).unwrap();
    assert_eq!(back, text);
    // The other text has another value now, and the undo does nothing.
    let other = "box a { size: 3m }\n";
    let doc = after(
        &doc,
        &[Op::SetField {
            id,
            field,
            value: Some(ExprSrc("3m".into())),
        }],
    );
    let d = patch_all(other, &doc, &bare(other).map, &undo, catalog()).unwrap_err();
    assert_eq!(d.code, codes::E_PATCH);
    assert_eq!(
        d.message,
        "something else has been written there since, and that is kept"
    );
}

#[test]
fn an_op_of_another_version_is_refused() {
    let (code, message) = refused("box a\n", &[Op::Undecodable("x".into())]);
    assert_eq!(code, codes::E_PATCH);
    assert!(message.contains("cannot be read"), "{message}");
}

// ---- The file ----

#[test]
fn line_ends_and_the_first_line_stay() {
    let text = "box a\r\nbox b {\r\n  size: 1m\r\n}\r\n";
    gives(
        text,
        set(text, "b", "height", Some("2m")),
        "box a\r\nbox b {\r\n  size: 1m\r\n  height: 2m\r\n}\r\n",
    );
    let new = insert(text, ("", "a"), block("box"), Some("n"), &[], None);
    gives(
        text,
        new,
        "box a\r\nbox n\r\nbox b {\r\n  size: 1m\r\n}\r\n",
    );
    gives(text, delete(text, "a"), "box b {\r\n  size: 1m\r\n}\r\n");
    let new = |text| insert(text, ("", ""), block("box"), Some("n"), &[], None);
    let text = "\u{feff}box a\n";
    let got = patched(text, &[new(text)]);
    assert!(got.starts_with("\u{feff}box n\n"), "{got:?}");
    gives("", new(""), "box n\n");
    gives(
        "box a",
        insert("box a", ("", "a"), block("box"), Some("n"), &[], None),
        "box a\nbox n",
    );
}

/// The statement with a mistake in it that nothing asks for stays as it is, wherever the edit is.
#[test]
fn a_text_with_a_mistake_can_be_edited() {
    let text = "box a { size: 1m }\n?? what\nbox b { size: 1m + }\n";
    gives(
        text,
        set(text, "a", "size", Some("2m")),
        "box a { size: 2m }\n?? what\nbox b { size: 1m + }\n",
    );
    gives(
        text,
        set(text, "b", "size", Some("2m")),
        "box a { size: 1m }\n?? what\nbox b { size: 2m }\n",
    );
    gives(
        text,
        moved(text, "b", "", ""),
        "box b { size: 1m + }\nbox a { size: 1m }\n?? what\n",
    );
    // Also in a body that is laid out again.
    let text = "group g { ?? }\n";
    let new = insert(text, ("g", ""), block("box"), Some("n"), &[], None);
    let got = patched(text, &[new]);
    assert!(got.contains("??") && got.contains("box n"), "{got}");
}

#[test]
fn a_map_of_another_text_is_refused() {
    let b = bare("box a\n");
    let op = delete("box a\n", "a");
    let d = patch_with("box a\nbox b\n", &b.doc, &b.map, &op, catalog()).unwrap_err();
    assert_eq!(d.code, codes::E_PATCH);
}

#[test]
fn an_edit_that_changes_nothing_gives_the_same_text() {
    for name in lang_common::MODELS {
        let text = model(name);
        assert_eq!(patched(&text, &[]), text);
        let b = bare(&text);
        for r in b.doc.records.values() {
            for (field, f) in &r.fields {
                let op = Op::SetField {
                    id: r.id,
                    field: field.clone(),
                    value: f.value.clone(),
                };
                let new = patch_with(&text, &b.doc, &b.map, &op, catalog()).unwrap();
                assert_eq!(new, text, "{field}");
            }
        }
    }
}

/// The same with the kinds of the program itself.
#[test]
fn patch_uses_the_kinds_of_the_program() {
    let text = "let a = 1m // so\nlet b = a\n";
    let b = bare(text);
    let new = patch(text, &b.doc, &b.map, &name(text, "a", Some("c"))).unwrap();
    assert_eq!(new, "let c = 1m // so\nlet b = c\n");
}

/// In the body of a block two words alone are no statement (9.2): one that comes there, or loses its last clause there,
/// gets a body.
#[test]
fn a_statement_without_a_clause_in_a_block_gets_a_body() {
    let text = "box o {\n  height: 1m\n}\nbox a // Mine.\nbox c\n";
    let b = bare(text);
    let ids = b.doc.children(None).to_vec();
    let op = Op::Move {
        id: ids[1],
        parent: Some(ids[0]),
        after: None,
    };
    let new = patch(text, &b.doc, &b.map, &op).unwrap();
    assert_eq!(
        new,
        "box o {\n  height: 1m\n  box a {} // Mine.\n}\nbox c\n"
    );

    let text = "box o {\n  box a on c // Mine.\n}\nbox c\n";
    let b = bare(text);
    let o = b.doc.children(None)[0];
    let op = Op::SetField {
        id: b.doc.children(Some(o))[0],
        field: "on".into(),
        value: None,
    };
    let new = patch(text, &b.doc, &b.map, &op).unwrap();
    assert_eq!(new, "box o {\n  box a {} // Mine.\n}\nbox c\n");
}
