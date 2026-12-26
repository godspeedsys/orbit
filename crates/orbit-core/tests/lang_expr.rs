//! The expression grammar of 9.2, a production at a time: what each accepts and what it refuses.

#[path = "lang_common/mod.rs"]
mod common;

use common::*;
use orbit_core::diag::codes;
use orbit_core::expr::{Expr, Node};
use orbit_core::ids::RecordId;
use orbit_core::lang::expr::lexer::lex_value;
use orbit_core::lang::parse_expr;
use proptest::prelude::*;

const A: &str = "@00000000000000000000000001";
const B: &str = "@00000000000000000000000002";

fn check(table: &[(&str, &str)]) {
    for (text, want) in table {
        assert_eq!(tree(text), *want, "{text}");
    }
}

/// Texts that give one error, whose whole text is kept.
fn refuse(texts: &[&str]) {
    for text in texts {
        let (e, diags) = parse_expr(text);
        assert_eq!(diags.len(), 1, "{text}: {diags:?}");
        assert_eq!(diags[0].code, codes::E_PARSE, "{text}");
        let Node::Invalid(kept) = &e.node else {
            panic!("{text}: {e:?}")
        };
        assert_eq!(&**kept, *text);
    }
}

// ---- primary ----

#[test]
fn primary_literals() {
    check(&[
        ("3", "3"),
        ("3.5", "3.5"),
        ("12'-6\"", "381/100Marks"),
        ("35deg", "35deg"),
        ("55%", "0.55pct"),
        ("10:12", "10:12"),
        ("\"egress\"", "\"egress\""),
        ("true", "true"),
        ("false", "false"),
        (A, "#1"),
    ]);
    // The text is one value, so a `#` at its start is no comment.
    assert_eq!(tree("#8B2E1E"), "#8b2e1eff");
    assert_eq!(tree("[#8B2E1E]"), "[#8b2e1eff]");
    assert_eq!(tree("a\n/ b"), "(/ a b)");
    refuse(&["#8B2E1"]);
}

#[test]
fn primary_words() {
    check(&[
        ("shell", "shell"),
        ("self", "SELF"),
        ("host", "HOST"),
        ("parent", "PARENT"),
        ("view", "VIEW"),
        ("auto", "'auto"),
        ("none", "'none"),
        // the value of a door's `swing` (8.2)
        ("in", "'in"),
        // relation words are reserved only in clause position
        ("at", "at"),
        ("to", "to"),
        ("on + of", "(+ on of)"),
    ]);
    refuse(&["then", "else", "for", "and", "or", "", "+", ")", ","]);
}

#[test]
fn primary_parentheses_and_tuples() {
    check(&[
        ("(a)", "a"),
        ("((a))", "a"),
        ("(a, b)", "(tuple a b)"),
        ("(5.5m, 55%)", "(tuple 11/2M 0.55pct)"),
        ("(1m, 2m, 3m)", "(tuple 1/1M 2/1M 3/1M)"),
        ("(a) + (b, c)", "(+ a (tuple b c))"),
        // line ends inside brackets do not count
        ("(a,\n b)", "(tuple a b)"),
    ]);
    refuse(&["()", "(a", "(a b)", "a)", "(, a)", "(a: 1, b: 2)"]);
}

#[test]
fn primary_lists_and_comprehensions() {
    check(&[
        ("[]", "[]"),
        ("[a]", "[a]"),
        ("[0, 1, 4, 5]", "[0 1 4 5]"),
        ("[[a], []]", "[[a] []]"),
        ("[i * 2 for i in 0..4]", "[(* i 2) for i in (.. 0 4)]"),
        (
            "[p.x for p in pts if p.x > 0]",
            "[p.x for p in pts if (> p.x 0)]",
        ),
        ("[a, if c then b else d]", "[a (if c b d)]"),
    ]);
    refuse(&[
        "[a",
        "[a b]",
        "[a for in b]",
        "[a for i of b]",
        "[a for i in b, c]",
        "[a, b for i in c]",
        "[a for i in b if]",
    ]);
}

#[test]
fn primary_records() {
    check(&[
        ("{ frame: oak }", "{frame:oak}"),
        (
            "{ north: { kind: gable }, south: { pitch: 6:12 } }",
            "{north:{kind:gable} south:{pitch:6:12}}",
        ),
        ("{ at: (1m, 2m), if: 3 }", "{at:(tuple 1/1M 2/1M) if:3}"),
    ]);
    refuse(&[
        "{}",
        "{ a }",
        "{ a: }",
        "{ a: 1",
        "{ a: 1 b: 2 }",
        "{ 1: a }",
        "{ \"a\": 1 }",
    ]);
    let (_, diags) = parse_expr("{ a: 1, a: 2 }");
    assert_eq!(diags[0].code, codes::E_PARAM_BOTH);
}

#[test]
fn primary_conditions() {
    check(&[
        ("if a then b else c", "(if a b c)"),
        ("if a then b else c + 1", "(if a b (+ c 1))"),
        ("(if a then b else c) + 1", "(+ (if a b c) 1)"),
        ("if a then b else if c then d else e", "(if a b (if c d e))"),
        (
            "if hand == left then -30deg else 180deg",
            "(if (== hand left) (neg 30deg) 180deg)",
        ),
    ]);
    refuse(&[
        "if a",
        "if a then b",
        "if then b else c",
        "if a then b else",
        "if a { b }",
    ]);
}

// ---- postfix ----

#[test]
fn postfix_members_indices_and_calls() {
    check(&[
        ("main.east.inside", "main.east.inside"),
        ("tray1.at", "tray1.at"),
        ("self.width", "SELF.width"),
        ("parent.host.thickness", "PARENT.host.thickness"),
        ("post[2].top", "post[2].top"),
        ("q[i - 1][j]", "q[(- i 1)][j]"),
        ("up.tread[3]", "up.tread[3]"),
        ("p[len(p) - 1]", "p[(- (len! p) 1)]"),
        ("center()", "(center!)"),
        ("left(1m)", "(left! 1/1M)"),
        (
            "rect(7ft, 10ft, at: (1ft, 2ft))",
            "(rect! 2667/1250Ft 381/125Ft at:(tuple 381/1250Ft 381/625Ft))",
        ),
        // labelled and positional arguments interleave in one ordered list
        (
            "poly(south: a, east: b, c, d)",
            "(poly! south:a east:b c d)",
        ),
        ("tray1.at(3m, 80cm)", "(tray1.at! 3/1M 4/5Cm)"),
        (
            "shell.outline.edge(west, from: 0, to: 2m)",
            "(shell.outline.edge! west from:0 to:2/1M)",
        ),
        (
            "rect(a, b).inset(c).reversed()",
            "(((rect! a b).inset! c).reversed!)",
        ),
    ]);
    refuse(&[
        "a.",
        "a.1",
        "a[",
        "a[]",
        "a[1",
        "f(",
        "f(a",
        "f(a b)",
        "f(a:)",
        "a.b.\"c\"",
    ]);
    // Only a name is called.
    refuse(&[
        "self(a)",
        "(a, b)(c)",
        "f(a)(b)",
        "p[1](a)",
        "3(a)",
        "a.b[0](c)",
    ]);
}

/// A member or an index of a computed value has no node of its own: it is a method (`Expr::member` of the builder does
/// the same), and an index is the method `[]`.
#[test]
fn postfix_on_a_computed_value() {
    check(&[
        ("rect(a, b).area", "((rect! a b).area!)"),
        ("tray1.at(a, b).x", "((tray1.at! a b).x!)"),
        ("(p - q).x", "((- p q).x!)"),
        (
            "rect(a, b).points[0].x",
            "((((rect! a b).points!).[]! 0).x!)",
        ),
        ("[a, b][i]", "([a b].[]! i)"),
    ]);
    let built = orbit_core::build::rect(1, 2).member("area");
    assert_eq!(sexp(&built), "((rect! 1 2).area!)");
}

/// The stored form writes every reference to a record as its id (2.4).
#[test]
fn postfix_on_record_ids() {
    let text = format!("{A}.{B}.top");
    assert_eq!(tree(&text), "#1.#2.top");
    // a `let` function is called by its id
    assert_eq!(tree(&format!("{A}(1, x: {B})")), "(#1! 1 x:#2)");
    assert_eq!(tree(&format!("{A}.at(1m, 2m)")), "(#1.at! 1/1M 2/1M)");
    refuse(&[&format!("{A}.{B}(1)"), &format!("f(a).{A}")]);
}

// ---- operators ----

#[test]
fn unary_minus_binds_to_one_postfix() {
    check(&[
        ("-a", "(neg a)"),
        ("-a.b(c)", "(neg (a.b! c))"),
        ("-4.2m", "(neg 21/5M)"),
        ("a - -b", "(- a (neg b))"),
        ("-a * b", "(* (neg a) b)"),
        ("a * -b", "(* a (neg b))"),
        ("-(-a)", "(neg (neg a))"),
    ]);
    refuse(&["--a", "a - - -b", "-", "-not a"]);
}

#[test]
fn levels_bind_as_the_grammar_nests_them() {
    check(&[
        // mul over add, left to right
        ("a + b * c", "(+ a (* b c))"),
        ("a - b - c", "(- (- a b) c)"),
        ("a / b / c", "(/ (/ a b) c)"),
        ("a / b * c", "(* (/ a b) c)"),
        ("a - b & c + d", "(+ (& (- a b) c) d)"),
        // add over range over comparison
        ("0..n + 1", "(.. 0 (+ n 1))"),
        ("a..b == c..d", "(== (.. a b) (.. c d))"),
        ("a + b <= 2 * c", "(<= (+ a b) (* 2 c))"),
        // comparison over not over and over or
        ("not a == b", "(not (== a b))"),
        ("not a and b", "(and (not a) b)"),
        ("a and not b or c", "(or (and a (not b)) c)"),
        ("a or b and c or d", "(or (or a (and b c)) d)"),
        ("a < b and b < c", "(and (< a b) (< b c))"),
        ("a == b", "(== a b)"),
        ("a != b", "(!= a b)"),
        ("a > b", "(> a b)"),
        ("a >= b", "(>= a b)"),
        ("(a or b) and c", "(and (or a b) c)"),
    ]);
}

#[test]
fn operators_need_both_sides_and_comparisons_do_not_chain() {
    refuse(&[
        "a +", "* a", "a and", "or a", "a ..", ".. a", "a ==", "a b", "not",
    ]);
    refuse(&[
        "a < b < c",
        "a == b == c",
        "a < b == c",
        "not a < b < c",
        "0..1..2",
        "a == not b",
        "not not a",
    ]);
}

#[test]
fn an_assignment_in_brackets_is_read_as_a_comparison_or_a_label() {
    let (e, diags) = parse_expr("(a = b)");
    assert_eq!(
        (sexp(&e).as_str(), diags.len(), diags[0].code),
        ("(== a b)", 1, codes::E_PARSE)
    );
    let (e, diags) = parse_expr("rect(w, d, at = p)");
    assert_eq!(
        (sexp(&e).as_str(), diags.len(), diags[0].code),
        ("(rect! w d at:p)", 1, codes::E_PARSE_FIELD)
    );
}

/// The text without the comma before its last bracket.
fn want_text(text: &str) -> String {
    let (head, tail) = text.rsplit_once(',').unwrap();
    format!("{head}{tail}")
}

#[test]
fn a_comma_before_a_closing_bracket_is_read_past() {
    for (text, want) in [
        ("(a, b,)", "(tuple a b)"),
        ("[a,]", "[a]"),
        ("f(a,)", "(f! a)"),
        ("{ a: 1, }", "{a:1}"),
    ] {
        let (e, diags) = parse_expr(text);
        assert_eq!((sexp(&e).as_str(), diags.len()), (want, 1), "{text}");
        // The canonical form has no such comma (2.4), so the place is the one in front of the bracket and holds nothing.
        let bracket = lex_value(want_text(text).as_str()).tokens.len() as u32 - 1;
        let tokens = diags[0].at.as_ref().unwrap().tokens;
        assert_eq!(tokens, Some((bracket, bracket)), "{text}");
        assert_eq!(e.tokens, (0, bracket + 1), "{text}");
    }
}

// ---- What a caller relies on ----

/// "a token range within its field" (2.4).
#[test]
fn every_node_has_its_token_range() {
    //                      0 12  3 4 5 6 7 8  9 10
    let (e, _) = parse_expr("rect(a, b + c * 2, at: d)");
    assert_eq!(e.tokens, (0, 14));
    let Node::Call { args, .. } = &e.node else {
        panic!()
    };
    let ranges: Vec<_> = args.iter().map(|(_, e)| e.tokens).collect();
    assert_eq!(ranges, [(2, 3), (4, 9), (12, 13)]);
    let Node::Binary(_, b, product) = &args[1].1.node else {
        panic!()
    };
    assert_eq!((b.tokens, product.tokens), ((4, 5), (6, 9)));
    // Parentheses belong to the range of what they enclose.
    let (e, _) = parse_expr("(a + b) * c");
    let Node::Binary(_, sum, _) = &e.node else {
        panic!()
    };
    assert_eq!((e.tokens, sum.tokens), ((0, 7), (0, 5)));
}

#[test]
fn a_diagnostic_points_at_the_tokens_of_the_nil_record() {
    let range = |text: &str| {
        let (_, diags) = parse_expr(text);
        let at = diags[0].at.clone().unwrap();
        assert_eq!((at.record, at.field), (RecordId::NIL, None));
        at.tokens.unwrap()
    };
    assert_eq!(range("a + * b"), (2, 3));
    assert_eq!(range("a + 6 in"), (2, 3));
    // behind the last token
    assert_eq!(range("a + "), (2, 2));
    assert_eq!(range("(a, b"), (4, 4));
    assert_eq!(range(""), (0, 0));
}

/// `invalid("…")` is how text that does not parse is printed; the parser stores back the same text (2.4).
#[test]
fn invalid_text_comes_back_as_it_was() {
    let of = |text: &str| {
        let (e, diags) = parse_expr(text);
        assert!(diags.is_empty(), "{text}");
        match e.node {
            Node::Invalid(t) => t.to_string(),
            n => panic!("{n:?}"),
        }
    };
    assert_eq!(of(r#"invalid("1 +")"#), "1 +");
    assert_eq!(of(r#"invalid("a \"b\" \\")"#), r#"a "b" \"#);
    // Only the whole field: elsewhere it is a call of an unknown function.
    assert_eq!(tree(r#"invalid("a") + 1"#), r#"(+ (invalid! "a") 1)"#);
    assert_eq!(tree("invalid(a)"), "(invalid! a)");
}

#[test]
fn an_expression_may_run_over_lines_when_it_is_not_in_a_file() {
    assert_eq!(tree("a\n+ b // why\n"), "(+ a b)");
}

/// No text exhausts the stack, and what is refused for its size is kept.
#[test]
fn depth_and_length_are_limited() {
    refuse(&[
        &format!("{}a{}", "(".repeat(5000), ")".repeat(5000)),
        &"[".repeat(5000),
    ]);
    refuse(&[
        &format!("a{}", " + a".repeat(5000)),
        &format!("f(){}", ".g()".repeat(5000)),
    ]);
    refuse(&["if a then ".repeat(3000).trim_end()]);
    // What an author may write is far inside the limits.
    tree(&format!("{}a{}", "(".repeat(60), ")".repeat(60)));
    tree(&format!("a{}", " + a".repeat(400)));
    // The steps of one path are a list and have no limit.
    tree(&format!("a{}", ".b".repeat(5000)));
}

// ---- Properties ----

/// Writes a tree with the fewest parentheses the grammar allows.
fn write(e: &Expr, min: u8) -> String {
    use orbit_core::expr::{BinOp::*, UnOp};
    let args = |v: &[(Option<std::sync::Arc<str>>, Expr)]| {
        let one = |(l, e): &(Option<std::sync::Arc<str>>, Expr)| match l {
            Some(l) => format!("{l}: {}", write(e, 1)),
            None => write(e, 1),
        };
        v.iter().map(one).collect::<Vec<_>>().join(", ")
    };
    let (level, text) = match &e.node {
        Node::Binary(op, a, b) => {
            let level = match op {
                Or => 1,
                And => 2,
                Eq | Ne | Lt | Le | Gt | Ge => 4,
                Add | Sub | Inter => 6,
                Mul | Div => 7,
            };
            let left = if level == 4 { 5 } else { level };
            let text = format!(
                "{} {} {}",
                write(a, left),
                operator(*op),
                write(b, level + 1)
            );
            (level, text)
        }
        Node::Range(a, b) => (5, format!("{}..{}", write(a, 6), write(b, 6))),
        Node::Unary(UnOp::Not, a) => (3, format!("not {}", write(a, 4))),
        Node::Unary(UnOp::Neg, a) => (8, format!("-{}", write(a, 9))),
        Node::If(c, a, b) => (
            0,
            format!(
                "if {} then {} else {}",
                write(c, 1),
                write(a, 1),
                write(b, 1)
            ),
        ),
        Node::Tuple(v) => {
            let v: Vec<String> = v.iter().map(|e| write(e, 1)).collect();
            (9, format!("({})", v.join(", ")))
        }
        Node::Method {
            recv,
            name,
            args: a,
        } => (9, format!("{}.{name}({})", write(recv, 9), args(a))),
        Node::Call { args: a, .. } => (9, format!("f({})", args(a))),
        _ => (9, sexp(e)),
    };
    // A condition may stand unbracketed only where nothing follows it, so it is always bracketed inside another tree.
    if level < min {
        format!("({text})")
    } else {
        text
    }
}

fn any_expr() -> impl Strategy<Value = Expr> {
    use orbit_core::expr::{BinOp::*, Callee, RefPath, RefRoot, UnOp};
    let of = |node| Expr {
        node,
        tokens: (0, 0),
    };
    let leaf = prop_oneof![
        (0i64..100).prop_map(move |n| of(Node::Lit(orbit_core::value::Value::Int(n)))),
        "[a-e]".prop_map(move |s| {
            of(Node::Ref(RefPath {
                root: RefRoot::Missing(s.as_str().into()),
                steps: vec![],
            }))
        }),
    ];
    leaf.prop_recursive(6, 40, 3, move |inner| {
        let pair = (inner.clone(), inner.clone());
        let op = prop::sample::select(vec![Or, And, Eq, Ne, Lt, Le, Gt, Ge, Add, Sub, Inter, Mul, Div]);
        let args = prop::collection::vec((prop::option::of("[p-t]"), inner.clone()), 0..3)
            .prop_map(|v| v.into_iter().map(|(l, e)| (l.map(|l| l.as_str().into()), e)).collect::<Vec<_>>());
        prop_oneof![
            4 => (op, pair.clone()).prop_map(move |(op, (a, b))| of(Node::Binary(op, a.into(), b.into()))),
            1 => pair.prop_map(move |(a, b)| of(Node::Range(a.into(), b.into()))),
            1 => inner.clone().prop_map(move |a| of(Node::Unary(UnOp::Not, a.into()))),
            1 => inner.clone().prop_map(move |a| of(Node::Unary(UnOp::Neg, a.into()))),
            1 => (inner.clone(), inner.clone(), inner.clone())
                .prop_map(move |(a, b, c)| of(Node::If(a.into(), b.into(), c.into()))),
            1 => prop::collection::vec(inner.clone(), 2..4).prop_map(move |v| of(Node::Tuple(v))),
            1 => args.clone().prop_map(move |args| of(Node::Call { callee: Callee::Builtin("f".into()), args })),
            1 => (inner, args).prop_map(move |(r, args)| of(Node::Method { recv: r.into(), name: "m".into(), args })),
        ]
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// A tree written with the fewest parentheses reads back as the same tree: precedence and associativity.
    #[test]
    fn a_written_tree_reads_back(e in any_expr()) {
        let text = write(&e, 0);
        prop_assert_eq!(tree(&text), sexp(&e), "{}", text);
    }

    /// So does the one the core writes, and its text is canonical.
    #[test]
    fn the_text_of_a_tree_reads_back(e in any_expr()) {
        use orbit_core::lang::expr::text::{canonical, expr_text};
        let text = expr_text(&e);
        prop_assert_eq!(tree(&text), sexp(&e), "{}", text);
        prop_assert_eq!(canonical(&text), text);
    }

    /// Any run of tokens gives a tree or one error with its text; never a panic. The ranges stay inside the text.
    #[test]
    fn any_tokens_give_a_tree_or_an_error(words in prop::collection::vec(prop::sample::select(vec![
        "a", "f", "self", "if", "then", "else", "for", "in", "not", "and", "or", "auto", "3", "2m", "9:12", "\"s\"",
        "(", ")", "[", "]", "{", "}", ",", ":", ".", "..", "+", "-", "*", "/", "&", "=", "==", "<", ">=", "|", "\n",
    ]), 0..14)) {
        let text = words.join(" ");
        let (e, diags) = parse_expr(&text);
        let invalid = matches!(e.node, Node::Invalid(_));
        prop_assert!(!invalid || !diags.is_empty(), "{}", text);
        prop_assert!(e.tokens.0 <= e.tokens.1 && e.tokens.1 as usize <= words.len());
    }
}
