//! The tree keeps the comments and blank lines of the text (9.1), and the source map says where every record, field, name
//! and token stands (2.8).

#[path = "lang_common/mod.rs"]
mod common;

use common::*;
use orbit_core::ids::{Loc, RecordId};
use orbit_core::lang::ast::{Body, Entry, Item, Stmt, Trivia};
use orbit_core::lang::expr::lexer::{lex, Comment};
use orbit_core::lang::{parse, SourceMap, Span};
use proptest::prelude::*;

fn texts(comments: &[Comment]) -> Vec<&str> {
    comments.iter().map(|c| c.text.trim()).collect()
}

fn item(body: &Body, n: usize) -> &Item {
    body.items().nth(n).unwrap()
}

// ---- Comments and blank lines ----

/// "A comment directly above a statement, or trailing it on the same line, belongs to that statement."
#[test]
fn comments_above_and_behind_a_statement() {
    let ast = clean("// one\n// two\nwall a on g // three\nwall b on g");
    let t = &item(&ast.body, 0).trivia;
    assert_eq!(texts(t.attached()), ["one", "two"]);
    assert_eq!(texts(t.detached()), [] as [&str; 0]);
    assert_eq!(t.note().unwrap(), "one\ntwo\nthree");
    assert_eq!(item(&ast.body, 1).trivia, Trivia::default());
    assert_eq!(item(&ast.body, 1).trivia.note(), None);
}

#[test]
fn a_blank_line_detaches_a_comment() {
    let ast = clean("// free\n\n// mine\nwall a\n\n\n// free too\n\nwall b");
    let t = &item(&ast.body, 0).trivia;
    assert_eq!(
        (texts(t.detached()), texts(t.attached())),
        (vec!["free"], vec!["mine"])
    );
    assert_eq!(t.note().unwrap(), "mine");
    let t = &item(&ast.body, 1).trivia;
    assert_eq!(
        (texts(t.detached()), t.attached().len()),
        (vec!["free too"], 0)
    );
    assert_eq!((t.leading[0].blank, t.blank), (2, 1));
    assert_eq!(t.note(), None);
}

#[test]
fn blank_lines_between_entries_are_counted() {
    let ast = clean("level a at 0\nlevel b at 1\n\nlevel c at 2\n\n\nbox d {\n  x: 1\n\n  y: 2\n}");
    let blanks: Vec<u32> = ast.body.items().map(|i| i.trivia.blank).collect();
    assert_eq!(blanks, [0, 0, 1, 2]);
    let fields: Vec<u32> = item(&ast.body, 3).stmt.bodies()[0]
        .fields()
        .map(|f| f.trivia.blank)
        .collect();
    assert_eq!(fields, [0, 1]);
}

/// "A comment at the end of a body belongs to the body's owner."
#[test]
fn comments_in_a_body() {
    let text = "group a { // open\n  // above x\n  x: 1 // behind x\n  // above b\n  box b\n  // end\n} // behind a\n// last";
    let ast = clean(text);
    let a = item(&ast.body, 0);
    let body = a.stmt.bodies()[0];
    assert_eq!(&*body.open.as_ref().unwrap().text, " open");
    assert_eq!(texts(&body.end), ["end"]);
    assert_eq!(&*a.trivia.trailing.as_ref().unwrap().text, " behind a");
    let x = body.fields().next().unwrap();
    assert_eq!(
        (
            texts(&x.trivia.leading),
            x.trivia.trailing.as_ref().unwrap().text.trim()
        ),
        (vec!["above x"], "behind x")
    );
    assert_eq!(texts(&item(body, 0).trivia.leading), ["above b"]);
    assert_eq!(texts(&ast.body.end), ["last"]);
}

#[test]
fn comments_inside_a_statement() {
    let ast =
        clean("let p = [ // points\n  1, // one\n  2\n] // done\nwall a on g // where\n  at b");
    let t = &item(&ast.body, 0).trivia;
    assert_eq!(texts(&t.inner), ["points", "one"]);
    assert_eq!(&*t.trailing.as_ref().unwrap().text, " done");
    assert_eq!(texts(&item(&ast.body, 1).trivia.inner), ["where"]);
}

#[test]
fn comments_round_an_else() {
    let ast = clean("if a {\n} // behind\n// above\nelse { // open\n  // end\n}");
    let Stmt::If { otherwise, .. } = &item(&ast.body, 0).stmt else {
        panic!()
    };
    let arm = otherwise.as_ref().unwrap();
    assert_eq!(texts(&arm.trivia.leading), ["behind", "above"]);
    assert_eq!(&*arm.body.open.as_ref().unwrap().text, " open");
    assert_eq!(texts(&arm.body.end), ["end"]);
}

/// The first line of an exported text (10.4).
#[test]
fn the_header_is_no_statements_comment() {
    let ast = clean("//! orbit doc=7ab\nwall a");
    assert_eq!(ast.doc_id(), Some("7ab"));
    assert_eq!(item(&ast.body, 0).trivia.note(), None);
    // Any other first line is a comment, and so is a header further down.
    let ast = clean("// orbit doc=7ab\nwall a");
    assert_eq!(
        (ast.doc_id(), item(&ast.body, 0).trivia.leading.len()),
        (None, 1)
    );
    let ast = clean("wall a\n//! orbit doc=7ab\nwall b");
    assert_eq!(
        (ast.doc_id(), item(&ast.body, 1).trivia.leading.len()),
        (None, 1)
    );
}

/// Every comment of a tree in the order of the text.
fn all(body: &Body, out: &mut Vec<Comment>) {
    let trivia = |t: &Trivia, inside: &mut Vec<Comment>, out: &mut Vec<Comment>| {
        out.extend(t.leading.iter().cloned());
        out.extend(t.inner.iter().cloned());
        out.append(inside);
        out.extend(t.trailing.iter().cloned());
    };
    out.extend(body.open.iter().cloned());
    for e in &body.entries {
        let mut inside = Vec::new();
        match e {
            Entry::Field(f) => trivia(&f.trivia, &mut inside, out),
            Entry::Item(i) => {
                if let Stmt::If {
                    then,
                    otherwise: Some(o),
                    ..
                } = &i.stmt
                {
                    all(then, &mut inside);
                    let mut arm = Vec::new();
                    all(&o.body, &mut arm);
                    trivia(&o.trivia, &mut arm, &mut inside);
                } else {
                    i.stmt.bodies().iter().for_each(|b| all(b, &mut inside));
                }
                trivia(&i.trivia, &mut inside, out);
            }
        }
    }
    out.extend(body.end.iter().cloned());
}

#[test]
fn no_comment_of_a_model_is_lost() {
    for name in MODELS {
        let text = model(name);
        let ast = clean(&text);
        let mut kept: Vec<Comment> = ast.header.iter().cloned().collect();
        all(&ast.body, &mut kept);
        kept.sort_by_key(|c| c.span);
        let written: Vec<Comment> = lex(&text).comments.into_iter().map(|(_, c)| c).collect();
        assert!(!written.is_empty(), "{name}");
        assert_eq!(kept, written, "{name}");
    }
}

/// A valid file with a comment, a blank line or nothing at every place one may stand.
fn commented() -> impl Strategy<Value = String> {
    let places = "^wall a on g^\n^if b {^\n^box c {^\n^x: 1^\n^y: [^\n1,^\n2^\n]^\n^}^\n^}^\n^else {^\n^let d = 1^\n^}^\n^";
    let holes = places.matches('^').count();
    prop::collection::vec(0u8..4, holes).prop_map(move |fill| {
        let mut out = String::new();
        for (n, part) in places.split('^').enumerate() {
            out.push_str(part);
            match fill.get(n) {
                Some(1) if part.ends_with('\n') || part.is_empty() => {
                    out.push_str(&format!("// own {n}\n"))
                }
                Some(2) if part.ends_with('\n') => out.push('\n'),
                Some(1 | 3) if !part.ends_with('\n') && !part.is_empty() => {
                    out.push_str(&format!(" // behind {n}"))
                }
                _ => {}
            }
        }
        out
    })
}

proptest! {
    /// Wherever a comment stands, the tree has it once, and the statements are the same as without it.
    #[test]
    fn comments_survive_wherever_they_stand(text in commented()) {
        let ast = clean(&text);
        let mut kept = Vec::new();
        all(&ast.body, &mut kept);
        kept.sort_by_key(|c| c.span);
        let written: Vec<Comment> = lex(&text).comments.into_iter().map(|(_, c)| c).collect();
        prop_assert_eq!(kept, written, "{}", text);
        let want = "wall a <On g>\nif b\n  box c\n    x: 1\n    y: [1 2]\nelse\n  let d = 1\n";
        prop_assert_eq!(outline(&ast.body), want);
    }
}

// ---- The source map ----

fn under<'t>(text: &'t str, s: &Span) -> &'t str {
    &text[s.start as usize..s.end as usize]
}

fn field<'t>(text: &'t str, map: &SourceMap, id: u128, key: &str) -> (&'t str, Vec<&'t str>) {
    let (span, tokens) = &map.fields[&(RecordId(id), key.into())];
    (
        under(text, span),
        tokens.iter().map(|t| under(text, t)).collect(),
    )
}

/// Records are numbered in source order, a record before its children, an `else` its own: the order of `TextBase.idmap`.
#[test]
fn records_are_numbered_in_source_order() {
    let text = "group a {\n  box b\n  if c { box d } else { box e }\n}\nbox f";
    let (ast, map, _) = parse(text);
    assert_eq!(ast.records, 7);
    let starts: Vec<(u128, &str)> = map
        .statements
        .iter()
        .map(|(id, s)| (id.0, under(text, s).split(['\n', ' ']).next().unwrap()))
        .collect();
    let want = [
        (0, "group"),
        (1, "group"),
        (2, "box"),
        (3, "if"),
        (4, "box"),
        (5, "else"),
        (6, "box"),
        (7, "box"),
    ];
    assert_eq!(starts, want);
    let names: Vec<(u128, &str)> = map
        .names
        .iter()
        .map(|(id, s)| (id.0, under(text, s)))
        .collect();
    assert_eq!(names, [(1, "a"), (2, "b"), (4, "d"), (6, "e"), (7, "f")]);
    assert!(map.refs.is_empty());
}

/// "the whole statement, comment included"
#[test]
fn a_statement_has_its_comments() {
    let text = "// free\n\n// mine\nwall a on g // too\nwall b";
    let (_, map, _) = parse(text);
    let s = &map.statements[&RecordId(1)];
    assert_eq!(under(text, s), "// mine\nwall a on g // too");
    assert_eq!((s.line, s.col), (3, 1));
    assert_eq!(under(text, &map.statements[&RecordId(2)]), "wall b");
}

#[test]
fn every_field_has_its_span_and_its_tokens() {
    let text = "chimney c on a.b through f, r {\n  width: 2 * w\n}";
    let (_, map, _) = parse(text);
    assert_eq!(field(text, &map, 1, "on"), ("on a.b", vec!["a", ".", "b"]));
    assert_eq!(
        field(text, &map, 1, "width"),
        ("width: 2 * w", vec!["2", "*", "w"])
    );
    // The brackets that are not written have empty spans: the tokens are those of `[f, r]`.
    assert_eq!(
        field(text, &map, 1, "through"),
        ("through f, r", vec!["", "f", ",", "r", ""])
    );

    let text =
        "let f(a, b) = a + b\nparam p: Length(1m..2m) = 1m { doc: \"d\" }\nrequire p > 1m, \"no\"";
    let (_, map, _) = parse(text);
    assert_eq!(field(text, &map, 1, "args"), ("a, b", vec!["a", ",", "b"]));
    assert_eq!(
        field(text, &map, 1, "value"),
        ("a + b", vec!["a", "+", "b"])
    );
    assert_eq!(field(text, &map, 2, "type").0, "Length(1m..2m)");
    assert_eq!(field(text, &map, 2, "default"), ("1m", vec!["1m"]));
    assert_eq!(field(text, &map, 2, "doc"), ("doc: \"d\"", vec!["\"d\""]));
    assert_eq!(field(text, &map, 3, "cond").0, "p > 1m");
    assert_eq!(field(text, &map, 3, "message").0, "\"no\"");

    let text = "define d in wall as window { }\nfor i in 0..3 { }\nif a { }";
    let (_, map, _) = parse(text);
    assert_eq!(field(text, &map, 1, "host"), ("in wall", vec!["wall"]));
    assert_eq!(field(text, &map, 1, "class"), ("as window", vec!["window"]));
    assert_eq!(field(text, &map, 2, "var").0, "i");
    assert_eq!(field(text, &map, 2, "in"), ("0..3", vec!["0", "..", "3"]));
    assert_eq!(field(text, &map, 3, "cond").0, "a");
}

#[test]
fn locate_gives_tokens_a_field_or_a_statement() {
    let text = "box b {\n  x: aa + bb * c\n}";
    let (_, map, _) = parse(text);
    let at = |key: Option<&str>, tokens| {
        let loc = Loc {
            record: RecordId(1),
            field: key.map(Into::into),
            tokens,
        };
        map.locate(&loc)
            .map(|s| (under(text, &s).to_string(), s.line, s.col))
    };
    assert_eq!(
        at(Some("x"), Some((2, 5))).unwrap(),
        ("bb * c".into(), 2, 11)
    );
    // An empty range is the place behind the token before it.
    assert_eq!(at(Some("x"), Some((5, 5))).unwrap(), ("".into(), 2, 17));
    assert_eq!(at(Some("x"), Some((0, 0))).unwrap(), ("".into(), 2, 3));
    assert_eq!(
        at(Some("x"), None).unwrap(),
        ("x: aa + bb * c".into(), 2, 3)
    );
    // A field that is not written, and no field: the statement.
    assert_eq!(at(Some("y"), None).unwrap().0, text);
    assert_eq!(at(None, None).unwrap().0, text);
    let nowhere = Loc {
        record: RecordId(9),
        field: None,
        tokens: None,
    };
    assert_eq!(map.locate(&nowhere), None);
}

#[test]
fn columns_count_characters() {
    let text = "// é\nlet a = \"größe\" + * 2";
    let (_, map, diags) = parse(text);
    let s = map.locate(diags[0].at.as_ref().unwrap()).unwrap();
    assert_eq!((s.line, s.col, under(text, &s)), (2, 19, "*"));
    // A byte order mark is no column.
    let (_, map, _) = parse("\u{feff}wall a");
    assert_eq!(map.names[&RecordId(1)].col, 6);
}

#[test]
fn rekey_puts_in_the_file_and_the_ids() {
    let text = "box a { x: 1 }\nbox b { x: 2 }";
    let (_, map, _) = parse(text);
    let real = map.rekey("house.oil", &|id| {
        (id != RecordId(2)).then(|| RecordId(id.0 + 100))
    });
    assert_eq!(
        real.statements.keys().map(|i| i.0).collect::<Vec<_>>(),
        [100, 101]
    );
    assert_eq!(real.names.keys().map(|i| i.0).collect::<Vec<_>>(), [101]);
    assert!(real.statements.values().all(|s| &*s.file == "house.oil"));
    let (span, tokens) = &real.fields[&(RecordId(101), "x".into())];
    assert_eq!((under(text, span), &*tokens[0].file), ("x: 1", "house.oil"));
    assert_eq!(real.fields.len(), 1);
}

/// In the models every span is the text it should be: names are words, and a field's tokens lie inside it in order.
#[test]
fn the_maps_of_the_models_fit_their_text() {
    for name in MODELS {
        let text = model(name);
        let (ast, map, _) = parse(&text);
        assert_eq!(map.statements.len(), ast.records as usize + 1);
        for s in map.names.values() {
            assert!(under(&text, s)
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_'));
        }
        for ((id, key), (span, tokens)) in &map.fields {
            let whole = &map.statements[id];
            assert!(
                whole.start <= span.start && span.end <= whole.end,
                "{name} {key}"
            );
            let mut end = span.start;
            for t in tokens {
                assert!(t.start >= end && t.end <= span.end, "{name} {key}");
                end = t.end;
                // Line and column lead to the same byte.
                let line = text
                    .split_inclusive('\n')
                    .take(t.line as usize - 1)
                    .map(str::len)
                    .sum::<usize>();
                let col = text[line..]
                    .char_indices()
                    .nth(t.col as usize - 1)
                    .map_or(text.len() - line, |(i, _)| i);
                assert_eq!(line + col, t.start as usize, "{name} {key}");
            }
        }
    }
}
