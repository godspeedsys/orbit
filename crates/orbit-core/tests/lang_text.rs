//! The canonical text of expressions: ids, lengths, the spacing of tokens, and trees that were built.

mod lang_common;

use orbit_core::expr::{Expr, Node};
use orbit_core::ids::RecordId;
use orbit_core::lang::expr::text::{canonical, expr_text, length_text, read_id, spell_id};
use orbit_core::lang::parse_expr;
use orbit_core::value::{LenLit, Spelling};
use proptest::prelude::*;

#[test]
fn ids_are_26_letters_of_crockford() {
    assert_eq!(spell_id(RecordId(0)), "@00000000000000000000000000");
    assert_eq!(spell_id(RecordId(31)), "@0000000000000000000000000z");
    assert_eq!(spell_id(RecordId(32)), "@00000000000000000000000010");
    assert_eq!(spell_id(RecordId(u128::MAX)), "@7zzzzzzzzzzzzzzzzzzzzzzzzz");
    for bad in [
        "",
        "@",
        "@0",
        "00000000000000000000000000",
        "@00000000000000000000000000 ",
        "@000000000000000000000000000",
    ] {
        assert_eq!(read_id(bad), None, "{bad:?}");
    }
}

#[test]
fn canonical_spacing() {
    for (text, want) in [
        ("1m+2m", "1m + 2m"),
        ("a  *  ( b-c )", "a * (b - c)"),
        ("-a", "-a"),
        ("a - -b", "a - -b"),
        ("a-b", "a - b"),
        ("not(a)", "not (a)"),
        ("f( a,b:c )", "f(a, b: c)"),
        ("a . b [ 0 ] . c", "a.b[0].c"),
        ("[ 1,2 ]", "[1, 2]"),
        ("[]", "[]"),
        ("{a:1}", "{ a: 1 }"),
        ("0 .. 3", "0..3"),
        ("a==b", "a == b"),
        ("a<=b", "a <= b"),
        ("a&b", "a & b"),
        ("(1m,-2m)", "(1m, -2m)"),
        ("if a then(b)else[c]", "if a then (b) else [c]"),
        ("[a for a in b if c]", "[a for a in b if c]"),
        ("9:12", "9:12"),
        ("a.f(1).g()", "a.f(1).g()"),
        ("\"a  b\"", "\"a  b\""),
    ] {
        assert_eq!(canonical(text), want, "{text}");
        assert_eq!(canonical(want), want);
    }
}

#[test]
fn a_length_keeps_its_spelling() {
    // Each literal says what it means and how it is written: the text of the tree is the text of the author.
    for text in [
        "3.5m",
        "0.05m",
        "12cm",
        "2.5mm",
        "6ft",
        "7in",
        "3/8in",
        "12'",
        "7\"",
        "12'-6\"",
        "12'-6 1/2\"",
        "3ft 4in",
    ] {
        let (e, problems) = parse_expr(text);
        assert!(problems.is_empty(), "{text}");
        assert_eq!(expr_text(&e), text);
    }
}

#[test]
fn a_length_that_its_unit_cannot_write_in_decimals_is_a_fraction() {
    let third = LenLit {
        num: 1,
        den: 3,
        spelling: Spelling::M,
    };
    let text = length_text(&third);
    let Node::Len(back) = parse_expr(&text).0.node else {
        panic!("{text}")
    };
    assert_eq!((back.num, back.den), (1, 3), "{text}");
}

#[test]
fn trees_have_the_parentheses_they_need_and_no_more() {
    for (text, want) in [
        ("((a + b)) * c", "(a + b) * c"),
        ("(a * b) + c", "a * b + c"),
        ("a - (b - c)", "a - (b - c)"),
        ("(a - b) - c", "a - b - c"),
        ("-(a + b)", "-(a + b)"),
        ("not (a or b)", "not (a or b)"),
        ("(if a then b else c) + d", "(if a then b else c) + d"),
        ("(a..b)", "a..b"),
        ("poly(a: (b), c)", "poly(a: b, c)"),
        ("[(a) for a in (b) if (c)]", "[a for a in b if c]"),
        ("{ k: (a) }", "{ k: a }"),
        ("a[(0)].b", "a[0].b"),
        ("#FF0000", "#FF0000"),
        ("#ff000080", "#FF000080"),
        ("30deg", "30deg"),
        ("55%", "55%"),
        ("7.5:12", "7.5:12"),
        ("true", "true"),
        ("\"a \\\"b\\\"\"", "\"a \\\"b\\\"\""),
    ] {
        let (e, problems) = parse_expr(text);
        assert!(problems.is_empty(), "{text}: {problems:?}");
        assert_eq!(expr_text(&e), want, "{text}");
    }
}

fn number(e: &Expr) -> f64 {
    match &e.node {
        Node::Lit(v) => match v {
            orbit_core::value::Value::Angle(x) | orbit_core::value::Value::Percent(x) => *x,
            v => panic!("{v:?}"),
        },
        n => panic!("{n:?}"),
    }
}

proptest! {
    #[test]
    fn an_id_reads_back(n in any::<u128>()) {
        let text = spell_id(RecordId(n));
        prop_assert_eq!(text.len(), 27);
        prop_assert_eq!(read_id(&text), Some(RecordId(n)));
    }

    /// Whatever its value and its spelling, a length is written so that the same fraction comes back.
    #[test]
    fn a_length_reads_back(num in 0i64..1_000_000, den in 1i64..10_000, i in 0..7usize) {
        let spelling = [
            Spelling::M, Spelling::Cm, Spelling::Mm, Spelling::Ft, Spelling::In, Spelling::FtIn, Spelling::Marks,
        ][i];
        let text = length_text(&LenLit { num, den, spelling });
        let (e, problems) = parse_expr(&text);
        prop_assert!(problems.is_empty(), "{}: {:?}", text, problems);
        let Node::Len(back) = e.node else { return Err(TestCaseError::fail(text)); };
        prop_assert_eq!(
            i128::from(back.num) * i128::from(den),
            i128::from(num) * i128::from(back.den),
            "{}", text
        );
    }

    #[test]
    fn angles_and_percentages_read_back(tenths in 0u32..36_000) {
        for unit in ["deg", "%"] {
            let source = format!("{}{unit}", f64::from(tenths) / 100.0);
            let (e, _) = parse_expr(&source);
            let again = parse_expr(&expr_text(&e)).0;
            prop_assert_eq!(number(&e).to_bits(), number(&again).to_bits(), "{}", source);
        }
    }
}
