//! The lexical rules of 9.1: length literals in all spellings, the other literals, comments and line ends.

#[path = "lang_common/mod.rs"]
mod common;

use orbit_core::diag::codes;
use orbit_core::ids::RecordId;
use orbit_core::lang::expr::lexer::{lex, Tok, P};
use orbit_core::value::{LenLit, Spelling};
use proptest::prelude::*;

/// The tokens of a text that has no lexical mistake.
fn toks(text: &str) -> Vec<Tok> {
    let l = lex(text);
    assert!(l.problems.is_empty(), "{text}: {:?}", l.problems);
    l.tokens.into_iter().map(|t| t.tok).collect()
}

fn len(num: i64, den: i64, spelling: Spelling) -> Tok {
    Tok::Len(LenLit { num, den, spelling })
}

/// `n / d` inches.
fn inches(n: i64, d: i64, spelling: Spelling) -> Tok {
    Tok::Len(LenLit::new(n * 127, d * 5000, spelling))
}

fn id(word: &str) -> Tok {
    Tok::Ident(word.into())
}

// ---- Lengths ----

#[test]
fn lengths_in_every_spelling() {
    use Spelling::*;
    let table = [
        // a number immediately followed by a unit
        ("3.5m", len(7, 2, M)),
        ("3500mm", len(7, 2, Mm)),
        ("350cm", len(7, 2, Cm)),
        ("0m", len(0, 1, M)),
        ("12ft", inches(144, 1, Ft)),
        ("6in", inches(6, 1, In)),
        ("6.5in", inches(13, 2, In)),
        // a fraction
        ("1/16in", inches(1, 16, In)),
        ("3/4m", len(3, 4, M)),
        // a compound
        ("12ft 6in", inches(150, 1, FtIn)),
        ("6 1/2in", inches(13, 2, In)),
        ("12ft 6 1/2in", inches(301, 2, FtIn)),
        ("12ft 1/2in", inches(289, 2, FtIn)),
        ("9ft  6in", inches(114, 1, FtIn)),
        // marks
        ("12'", inches(144, 1, Marks)),
        ("6\"", inches(6, 1, Marks)),
        ("12'6\"", inches(150, 1, Marks)),
        ("12' 6\"", inches(150, 1, Marks)),
        ("12'-6\"", inches(150, 1, Marks)),
        ("12'-6 1/2\"", inches(301, 2, Marks)),
        ("12'-0 1/2\"", inches(289, 2, Marks)),
        ("12'6 1/2\"", inches(301, 2, Marks)),
        ("6 1/2\"", inches(13, 2, Marks)),
        ("3/4\"", inches(3, 4, Marks)),
        ("12'-3/4\"", inches(579, 4, Marks)),
        // the hyphen rule holds for the spelling in letters too
        ("12ft-6in", inches(150, 1, FtIn)),
    ];
    for (text, want) in table {
        assert_eq!(toks(text), [want], "{text}");
    }
}

/// "All lengths" of 2.2, and the ones that are equal are the same rational.
#[test]
fn one_length_is_one_rational_however_it_is_spelled() {
    let of = |text: &str| match toks(text)[..] {
        [Tok::Len(l)] => (l.num, l.den),
        ref t => panic!("{text}: {t:?}"),
    };
    let twelve_six = [
        "12ft 6in", "12'6\"", "12' 6\"", "12'-6\"", "12.5ft", "150in", "150\"", "3.81m", "381cm",
        "3810mm",
    ];
    for text in twelve_six {
        assert_eq!(of(text), (381, 100), "{text}");
    }
    assert_eq!(of("3.500m"), of("3.5m"));
}

#[test]
fn a_hyphen_between_feet_and_inches_belongs_to_the_literal_and_with_spaces_it_subtracts() {
    let feet = inches(144, 1, Spelling::Marks);
    let six = inches(6, 1, Spelling::Marks);
    let minus = || Tok::Punct(P::Minus);
    for text in ["12' - 6\"", "12' -6\"", "12'- 6\""] {
        assert_eq!(toks(text), [feet.clone(), minus(), six.clone()], "{text}");
    }
    // What follows the hyphen is not inches.
    assert_eq!(toks("12'-x"), [feet.clone(), minus(), id("x")]);
    assert_eq!(
        toks("12'-6'"),
        [feet.clone(), minus(), inches(72, 1, Spelling::Marks)]
    );
    assert_eq!(toks("12'-6m"), [feet, minus(), len(6, 1, Spelling::M)]);
    assert_eq!(
        toks("3m-1m"),
        [len(3, 1, Spelling::M), minus(), len(1, 1, Spelling::M)]
    );
}

#[test]
fn feet_and_inches_on_two_lines_or_behind_a_comma_are_two_lengths() {
    let (f, i) = (
        inches(12, 1, Spelling::Marks),
        inches(6, 1, Spelling::Marks),
    );
    assert_eq!(toks("1'\n6\""), [f.clone(), i.clone()]);
    assert_eq!(toks("1', 6\""), [f.clone(), Tok::Punct(P::Comma), i]);
    assert_eq!(
        toks("1/4\", 1'"),
        [inches(1, 4, Spelling::Marks), Tok::Punct(P::Comma), f]
    );
}

#[test]
fn a_quote_mark_after_a_digit_is_never_a_string() {
    assert_eq!(toks("6\"abc"), [inches(6, 1, Spelling::Marks), id("abc")]);
    // Inside a string a digit does not matter.
    assert_eq!(toks("\"Box 12\""), [Tok::Str("Box 12".into())]);
    // Not a length: the mark is an error and not the start of a string.
    let l = lex("w1\" + 2m");
    assert_eq!(l.problems.len(), 1);
    assert_eq!(l.tokens[1].tok, Tok::Bad);
    assert_eq!(l.tokens.last().unwrap().tok, len(2, 1, Spelling::M));
}

/// A fraction without a unit is a division, and so is one whose first part is not a number.
#[test]
fn a_fraction_is_a_length_only_with_its_unit() {
    let slash = || Tok::Punct(P::Slash);
    assert_eq!(toks("9/12"), [Tok::Int(9), slash(), Tok::Int(12)]);
    assert_eq!(
        toks("w/16in"),
        [id("w"), slash(), inches(16, 1, Spelling::In)]
    );
    assert_eq!(
        toks("1 / 16in"),
        [Tok::Int(1), slash(), inches(16, 1, Spelling::In)]
    );
    assert_eq!(toks("3m/2"), [len(3, 1, Spelling::M), slash(), Tok::Int(2)]);
    assert_eq!(
        toks("1/0in"),
        [Tok::Int(1), slash(), inches(0, 1, Spelling::In)]
    );
}

/// The problem of a text that has one: its code, the text it marks and the text it proposes for it.
fn problem(text: &str) -> (&'static str, String, Option<String>) {
    let l = lex(text);
    assert_eq!(l.problems.len(), 1, "{text}: {:?}", l.problems);
    let p = &l.problems[0];
    (
        p.code,
        p.span.of(text).into(),
        p.edit.as_ref().map(|(_, new)| new.clone()),
    )
}

#[test]
fn a_space_before_the_unit_is_e_unit_space_and_the_length_is_still_read() {
    use Spelling::*;
    let table = [
        ("6 in", inches(6, 1, In), "6in"),
        ("3.5 m", len(7, 2, M), "3.5m"),
        ("80 cm", len(4, 5, Cm), "80cm"),
        ("6 mm", len(3, 500, Mm), "6mm"),
        ("12 ft", inches(144, 1, Ft), "12ft"),
        ("6 1/2 in", inches(13, 2, In), "6 1/2in"),
        ("1/16 in", inches(1, 16, In), "1/16in"),
        ("12 ft 6 in", inches(150, 1, FtIn), "12ft 6in"),
        ("12ft 6 in", inches(150, 1, FtIn), "12ft 6in"),
        ("12 ft 6in", inches(150, 1, FtIn), "12ft 6in"),
    ];
    for (text, want, fixed) in table {
        assert_eq!(
            problem(text),
            (codes::E_UNIT_SPACE, text.into(), Some(fixed.into()))
        );
        assert_eq!(lex(text).tokens[0].tok, want, "{text}");
        assert_eq!(lex(text).tokens.len(), 1, "{text}");
        // The proposal is the same length without a problem.
        assert_eq!(toks(fixed), [want], "{fixed}");
    }
    assert_eq!(problem("35 deg").2.unwrap(), "35deg");
}

/// `in` is a unit and a relation word.
#[test]
fn in_after_a_number_is_a_clause_when_a_value_follows() {
    assert_eq!(toks("0 in shell.south").len(), 5);
    assert_eq!(toks("0 in shell.south")[1], id("in"));
    assert_eq!(toks("i in 0 in [a]")[3], id("in"));
    for text in [
        "6 in",
        "6 in,",
        "6 in)",
        "6 in + x",
        "6 in facing north",
        "6 in and y",
    ] {
        assert_eq!(problem(text).0, codes::E_UNIT_SPACE, "{text}");
    }
    // The key of a field is no unit.
    assert_eq!(toks("3 m: 4")[1], id("m"));
}

#[test]
fn units_written_out_and_unknown_units() {
    for (text, fixed) in [
        ("12feet", "12ft"),
        ("12 feet", "12ft"),
        ("6 inches", "6in"),
        ("1 inch", "1in"),
        ("3.5 meters", "3.5m"),
        ("20 centimetres", "20cm"),
        ("35 degrees", "35deg"),
    ] {
        assert_eq!(
            problem(text),
            (codes::E_PARSE, text.into(), Some(fixed.into()))
        );
        assert_eq!(lex(text).tokens.len(), 1);
    }
    for text in [
        "3.5x", "2x4", "3km", "1e3", "12ft6in", "10:12m", "10:12:3", "9:12\"",
    ] {
        assert_eq!(problem(text), (codes::E_PARSE, text.into(), None), "{text}");
        assert_eq!(lex(text).tokens[0].tok, Tok::Bad, "{text}");
    }
    assert_eq!(problem("35\u{b0}").2.unwrap(), "deg");
}

#[test]
fn marks_and_letters_do_not_mix_in_one_length() {
    for text in ["12' 6in", "12'-6in", "12ft 6\"", "12ft-6\""] {
        let (code, at, fixed) = problem(text);
        assert_eq!((code, &*at), (codes::E_PARSE, text));
        assert_eq!(
            toks(&fixed.unwrap()),
            [inches(150, 1, Spelling::Marks)],
            "{text}"
        );
    }
}

#[test]
fn a_literal_that_does_not_fit_is_an_error() {
    for text in [
        "99999999999999999999m",
        "99999999999999999999",
        "123456789012345678901234567890123456789012m",
    ] {
        assert_eq!(problem(text).0, codes::E_PARSE, "{text}");
        assert_eq!(lex(text).tokens[0].tok, Tok::Bad, "{text}");
    }
    // A nanometre fits.
    assert_eq!(toks("0.000000001m"), [len(1, 1_000_000_000, Spelling::M)]);
    // 9.1 sets no limit to the digits after the point: `parse_length` takes the nearest fraction that fits.
    assert_eq!(toks("0.00000000000000000001m"), [len(0, 1, Spelling::M)]);
    let metres = |text: &str| match toks(text)[..] {
        [Tok::Len(l)] => l.metres(),
        ref t => panic!("{text}: {t:?}"),
    };
    assert_eq!(
        metres("0.3333333333333333333333333333333333333333m"),
        1.0 / 3.0
    );
}

/// 9.1 writes a whole number and a fraction for inches only, and the fraction of `6 1/2in` is below one. `parse_length`
/// says so, and the lexer takes its word.
#[test]
fn a_mixed_number_is_a_proper_one_of_inches() {
    for text in ["6 3/2in", "6 1/2ft", "6 1/2 m", "12' 6 4/2\""] {
        let l = lex(text);
        assert_eq!(l.problems.last().unwrap().code, codes::E_PARSE, "{text}");
        assert_eq!(l.tokens.len(), 1, "{text}");
        assert_eq!(l.tokens[0].tok, Tok::Bad, "{text}");
    }
}

// ---- The other literals ----

#[test]
fn numbers_angles_percentages_and_ratios() {
    let table = [
        ("0", Tok::Int(0)),
        ("42", Tok::Int(42)),
        ("9223372036854775807", Tok::Int(i64::MAX)),
        ("3.0", Tok::Number(3.0)),
        ("0.25", Tok::Number(0.25)),
        ("35deg", Tok::Angle(35f64.to_radians())),
        ("22.5deg", Tok::Angle(22.5f64.to_radians())),
        ("55%", Tok::Percent(0.55)),
        ("12.5%", Tok::Percent(0.125)),
        ("10:12", Tok::Ratio(10.0, 12.0)),
        ("7.5:12", Tok::Ratio(7.5, 12.0)),
        ("1:50", Tok::Ratio(1.0, 50.0)),
        ("12:7.5", Tok::Ratio(12.0, 7.5)),
    ];
    for (text, want) in table {
        assert_eq!(toks(text), [want], "{text}");
    }
    assert_eq!(
        problem(".5"),
        (codes::E_PARSE, ".".into(), Some("0.".into()))
    );
    assert_eq!(problem("(.5m").2.unwrap(), "0.");
    assert_eq!(problem("1/2deg").0, codes::E_PARSE);
}

#[test]
fn a_ratio_has_no_spaces_and_a_range_is_not_a_decimal() {
    let colon = || Tok::Punct(P::Colon);
    assert_eq!(toks("10 :12"), [Tok::Int(10), colon(), Tok::Int(12)]);
    assert_eq!(toks("10: 12"), [Tok::Int(10), colon(), Tok::Int(12)]);
    assert_eq!(
        toks("0..4"),
        [Tok::Int(0), Tok::Punct(P::DotDot), Tok::Int(4)]
    );
    assert_eq!(toks("40cm..2.4m").len(), 3);
    assert_eq!(toks("1.5..2.5").len(), 3);
}

#[test]
fn colours_have_six_or_eight_digits() {
    let color = |text: &str| match toks(&format!("color: {text}"))[..] {
        [_, _, Tok::Color(c)] => c,
        ref t => panic!("{t:?}"),
    };
    assert_eq!(color("#8B2E1E"), [0x8b, 0x2e, 0x1e, 0xff]);
    assert_eq!(color("#8b2e1e80"), [0x8b, 0x2e, 0x1e, 0x80]);
    assert_eq!(problem("color: #fff").2.unwrap(), "#ffffff");
    for text in [
        "color: #8B2E1",
        "color: #8B2E1E8",
        "color: #red",
        "(#12345)",
    ] {
        assert_eq!(problem(text).0, codes::E_PARSE, "{text}");
    }
    // On a line of its own inside brackets it is still a colour.
    assert_eq!(toks("[\n#8B2E1E,\n#000000]").len(), 5);
}

#[test]
fn strings_have_two_escapes_and_end_on_their_line() {
    let string = |text: &str| match &toks(text)[..] {
        [Tok::Str(s)] => s.clone(),
        t => panic!("{t:?}"),
    };
    assert_eq!(string("\"\""), "");
    assert_eq!(string("\"Starter house\""), "Starter house");
    assert_eq!(string(r#""a \"b\" \\ c""#), r#"a "b" \ c"#);
    assert_eq!(string("\"// no comment { ' \""), "// no comment { ' ");
    assert_eq!(string("\"Größe 6 m²\""), "Größe 6 m²");
    // Any other escape is a mistake, and the backslash is kept.
    let (code, at, fixed) = problem(r#""a\nb""#);
    assert_eq!(
        (code, &*at, &*fixed.unwrap()),
        (codes::E_PARSE, "\\", "\\\\")
    );
    assert_eq!(lex(r#""a\nb""#).tokens[0].tok, Tok::Str("a\\nb".into()));
    // A string that is not closed gives back the brackets at the end of the line.
    let l = lex("title: \"Starter house }\nlevel a");
    assert_eq!(l.problems.len(), 1);
    assert_eq!(l.tokens[2].tok, Tok::Str("Starter house".into()));
    assert_eq!(l.tokens[3].tok, Tok::Punct(P::RBrace));
    assert_eq!(l.tokens[4].tok, id("level"));
    // Single quotes.
    assert_eq!(problem("'it is \"so\"'").2.unwrap(), r#""it is \"so\"""#);
    assert_eq!(problem("a ' b").0, codes::E_PARSE);
}

#[test]
fn a_record_id_has_exactly_26_characters_of_crockford_base_32() {
    let zero = "0".repeat(25);
    let table = [
        (format!("@{zero}0"), 0),
        (format!("@{zero}1"), 1),
        (format!("@{zero}z"), 31),
        (format!("@{}10", "0".repeat(24)), 32),
        ("@7zzzzzzzzzzzzzzzzzzzzzzzzz".into(), u128::MAX),
    ];
    for (text, want) in table {
        assert_eq!(toks(&text), [Tok::Id(RecordId(want))], "{text}");
    }
    // The whole alphabet, most significant first.
    let by_hand = "0123456789abcdefghjkmnpqrs".chars().fold(0u128, |n, c| {
        n * 32 + "0123456789abcdefghjkmnpqrstvwxyz".find(c).unwrap() as u128
    });
    assert_eq!(
        toks("@0123456789abcdefghjkmnpqrs"),
        [Tok::Id(RecordId(by_hand))]
    );
    for bad in [
        "@".into(),
        format!("@{zero}"),
        format!("@{zero}00"),
        format!("@8{zero}"),
        format!("@{zero}i"),
        format!("@{zero}l"),
        format!("@{zero}o"),
        format!("@{zero}u"),
        format!("@{zero}Z"),
        format!("@{zero}-"),
    ] {
        assert_eq!(problem(&bad).0, codes::E_PARSE, "{bad}");
        assert_eq!(lex(&bad).tokens[0].tok, Tok::Bad, "{bad}");
    }
}

// ---- Words and marks ----

#[test]
fn identifiers_and_punctuation() {
    assert_eq!(toks("_a1 B_2 f2"), [id("_a1"), id("B_2"), id("f2")]);
    let table = [
        ("(", P::LParen),
        (")", P::RParen),
        ("[", P::LBracket),
        ("]", P::RBracket),
        ("{", P::LBrace),
        ("}", P::RBrace),
        (",", P::Comma),
        (":", P::Colon),
        (".", P::Dot),
        ("..", P::DotDot),
        ("+", P::Plus),
        ("-", P::Minus),
        ("*", P::Star),
        ("&", P::Amp),
        ("|", P::Pipe),
        ("=", P::Assign),
        ("==", P::EqEq),
        ("!=", P::NotEq),
        ("<", P::Lt),
        ("<=", P::Le),
        (">", P::Gt),
        (">=", P::Ge),
    ];
    for (text, want) in table {
        assert_eq!(toks(text), [Tok::Punct(want)], "{text}");
    }
    // The `>` of a list type does not run into the `=` of its default.
    assert_eq!(
        toks("List<Length>=[]")[2..5],
        [id("Length"), Tok::Punct(P::Gt), Tok::Punct(P::Assign)]
    );
    assert_eq!(toks("a >=b")[1], Tok::Punct(P::Ge));
}

#[test]
fn operators_of_other_languages_are_corrected() {
    for (text, fixed, word) in [
        ("a && b", " and ", "and"),
        ("a || b", " or ", "or"),
        ("!a", "not ", "not"),
    ] {
        assert_eq!(problem(text).2.unwrap(), fixed);
        assert!(lex(text).tokens.iter().any(|t| t.tok == id(word)), "{text}");
    }
    assert!(lex("a % b").problems[0].message.contains("mod(a, b)"));
    assert_eq!(
        problem("a; b"),
        (codes::E_PARSE, ";".into(), Some("\n".into()))
    );
    assert!(lex("a; b").tokens[1].first);
    for text in [
        "a ? b",
        "a \\ b",
        "a ~ b",
        "\u{201c}a",
        "12\u{2032}",
        "a \u{2212} b",
        "`",
    ] {
        let l = lex(text);
        assert_eq!(l.problems.len(), 1, "{text}");
        assert!(l.problems[0].hard);
    }
}

// ---- Comments and line ends ----

#[test]
fn comments_keep_their_text_place_and_blank_lines() {
    let l = lex("// one\n\n\n//two  \nlevel a // three\n  // four\n");
    let seen: Vec<_> = l
        .comments
        .iter()
        .map(|(next, c)| (*next, &*c.text, c.own_line, c.blank))
        .collect();
    assert_eq!(
        seen,
        [
            (0, " one", true, 0),
            (0, "two", true, 2),
            (2, " three", false, 0),
            (2, " four", true, 0)
        ]
    );
    assert!(l.problems.is_empty());
}

#[test]
fn a_comment_with_another_sign_is_e_comment_and_is_kept() {
    let (code, at, fixed) = problem("# a comment");
    assert_eq!(
        (code, &*at, &*fixed.unwrap()),
        (codes::E_COMMENT, "#", "//")
    );
    assert_eq!(&*lex("# a comment").comments[0].1.text, " a comment");
    // Six hexadecimal digits at the start of a line are a comment: no statement begins with a colour.
    assert_eq!(problem("#decade").0, codes::E_COMMENT);
    assert_eq!(problem("## Title").1, "##");
    assert_eq!(problem("wall a on g # why").0, codes::E_COMMENT);
    assert_eq!(problem("/ one slash").0, codes::E_COMMENT);
    let l = lex("/* one\n   two */ wall a");
    assert_eq!(l.problems[0].code, codes::E_COMMENT);
    let texts: Vec<&str> = l.comments.iter().map(|(_, c)| c.text.trim()).collect();
    assert_eq!(texts, ["one", "two"]);
    assert_eq!(l.tokens.len(), 2);
    assert!(l.tokens[0].first);
    // Never closed.
    assert_eq!(lex("wall a /* b").tokens.len(), 2);
}

#[test]
fn tokens_know_their_line_blank_lines_and_indentation() {
    let l = lex("\u{feff}a b\r\n\r\n  c\td\n");
    let seen: Vec<_> = l
        .tokens
        .iter()
        .map(|t| (t.first, t.blank, t.indent))
        .collect();
    assert_eq!(
        seen,
        [(true, 0, 0), (false, 0, 0), (true, 1, 2), (false, 0, 2)]
    );
    assert!(l.problems.is_empty());
    assert_eq!(lex("\n\na").tokens[0].blank, 2);
    assert!(lex("").tokens.is_empty());
}

// ---- Properties ----

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Every spelling of `feet` and `n / d` inches is the same exact rational.
    #[test]
    fn spellings_agree(feet in 0i64..2000, n in 0i64..12, sixteenths in 1i64..16) {
        let want = LenLit::new((feet * 192 + n * 16 + sixteenths) * 127, 16 * 5000, Spelling::Marks);
        for text in [
            format!("{feet}'-{n} {sixteenths}/16\""),
            format!("{feet}' {n} {sixteenths}/16\""),
            format!("{feet}'{n} {sixteenths}/16\""),
            format!("{feet}ft {n} {sixteenths}/16in"),
            format!("{}/16in", feet * 192 + n * 16 + sixteenths),
        ] {
            let got = toks(&text);
            prop_assert_eq!(got.len(), 1, "{}", text);
            let Tok::Len(l) = got[0] else { panic!("{text}") };
            prop_assert_eq!((l.num, l.den), (want.num, want.den), "{}", text);
        }
    }

    /// A metric decimal is exact: `n` ten-thousandths of a metre.
    #[test]
    fn decimals_are_exact(n in 0i64..100_000_000) {
        let text = format!("{}.{:04}m", n / 10_000, n % 10_000);
        let want = LenLit::new(n, 10_000, Spelling::M);
        prop_assert_eq!(toks(&text), vec![len(want.num, want.den, Spelling::M)]);
    }

    /// Any text gives tokens and comments in order, inside the text, that cover everything but white space.
    #[test]
    fn any_text_is_covered(text in "[ -~\n\t\u{b0}é²]{0,80}") {
        let l = lex(&text);
        let mut spans: Vec<_> = l.tokens.iter().map(|t| t.span).chain(l.comments.iter().map(|(_, c)| c.span)).collect();
        spans.sort();
        let mut end = 0;
        for s in spans {
            prop_assert!(s.start >= end && s.end >= s.start && (s.end as usize) <= text.len());
            let gap = text.get(end as usize..s.start as usize);
            prop_assert!(gap.is_some_and(|g| g.chars().all(|c| c.is_whitespace() || ";*/".contains(c))), "{:?}", gap);
            end = s.end;
        }
        prop_assert!(l.comments.iter().all(|(n, _)| *n as usize <= l.tokens.len()));
        for p in &l.problems {
            prop_assert!(text.get(p.span.start as usize..p.span.end as usize).is_some());
        }
    }
}
