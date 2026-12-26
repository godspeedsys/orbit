//! The length literals of 2.2 and 9.1: every spelling, exactly, and every rejection with its error.

use orbit_base::units::{parse_length, LenLit, Spelling, UnitError};

/// Millimetres as an exact fraction, so a row can be checked by hand against 1 in = 25.4 mm.
fn mm(num: i64, den: i64, spelling: Spelling) -> LenLit {
    LenLit::new(num, den * 1000, spelling)
}

fn accepts(rows: &[(&str, LenLit)]) {
    for (text, want) in rows {
        assert_eq!(parse_length(text), Ok(*want), "{text}");
    }
}

fn rejects(error: UnitError, texts: &[&str]) {
    for text in texts {
        assert_eq!(parse_length(text), Err(error), "{text:?}");
    }
}

#[test]
fn units_2_2_every_listed_length() {
    accepts(&[
        ("3.5m", mm(3500, 1, Spelling::M)),
        ("3500mm", mm(3500, 1, Spelling::Mm)),
        ("350cm", mm(3500, 1, Spelling::Cm)),
        ("12ft 6in", mm(3810, 1, Spelling::FtIn)),
        ("6 1/2in", mm(1651, 10, Spelling::In)),
        ("12'6\"", mm(3810, 1, Spelling::Marks)),
        ("12'-6 1/2\"", mm(38227, 10, Spelling::Marks)),
    ]);
}

#[test]
fn units_9_1_every_listed_length() {
    accepts(&[
        ("3.5m", mm(3500, 1, Spelling::M)),
        ("1/16in", mm(254, 160, Spelling::In)),
        ("12ft 6in", mm(3810, 1, Spelling::FtIn)),
        ("6 1/2in", mm(1651, 10, Spelling::In)),
        ("12'", mm(36576, 10, Spelling::Marks)),
        ("6\"", mm(1524, 10, Spelling::Marks)),
        ("12'6\"", mm(3810, 1, Spelling::Marks)),
        ("12' 6\"", mm(3810, 1, Spelling::Marks)),
        ("12'-6\"", mm(3810, 1, Spelling::Marks)),
        ("12'-6 1/2\"", mm(38227, 10, Spelling::Marks)),
        ("12'-0 1/2\"", mm(36703, 10, Spelling::Marks)),
        ("6 1/2\"", mm(1651, 10, Spelling::Marks)),
        ("3/4\"", mm(1905, 100, Spelling::Marks)),
    ]);
}

#[test]
fn units_2_2_an_inch_is_exact_and_converted_once() {
    let inch = parse_length("1in").unwrap();
    assert_eq!((inch.num, inch.den), (127, 5000));
    assert_eq!(inch.metres(), 0.0254);
    let foot = parse_length("1ft").unwrap();
    assert_eq!((foot.num, foot.den), (381, 1250));
    assert_eq!(foot.metres(), 0.3048);
    // The nearest f64 to the decimal, not a sum of rounded parts.
    assert_eq!(parse_length("0.1m").unwrap().metres(), 0.1);
    assert_eq!(parse_length("2.7m").unwrap().metres(), 2.7);
    assert_eq!(parse_length("180mm").unwrap().metres(), 0.18);
    assert_eq!(parse_length("12'-6\"").unwrap().metres(), 3.81);
}

#[test]
fn units_9_1_numbers_and_fractions_before_each_unit() {
    accepts(&[
        ("1/2m", mm(500, 1, Spelling::M)),
        ("1/4cm", mm(5, 2, Spelling::Cm)),
        ("12.5mm", mm(25, 2, Spelling::Mm)),
        ("12.5ft", mm(3810, 1, Spelling::Ft)),
        ("1/2ft", mm(1524, 10, Spelling::Ft)),
        ("12.5'", mm(3810, 1, Spelling::Marks)),
        ("6.5in", mm(1651, 10, Spelling::In)),
        ("6.5\"", mm(1651, 10, Spelling::Marks)),
        ("3/2in", mm(381, 10, Spelling::In)),
        ("007mm", mm(7, 1, Spelling::Mm)),
        ("3.500m", mm(3500, 1, Spelling::M)),
        ("0mm", mm(0, 1, Spelling::Mm)),
    ]);
}

#[test]
fn units_9_1_compounds_beyond_the_listed_ones() {
    accepts(&[
        ("12ft 6 1/2in", mm(38227, 10, Spelling::FtIn)),
        ("12ft 1/2in", mm(36703, 10, Spelling::FtIn)),
        ("12ft 6.5in", mm(38227, 10, Spelling::FtIn)),
        ("12'6 1/2\"", mm(38227, 10, Spelling::Marks)),
        ("12' 6 1/2\"", mm(38227, 10, Spelling::Marks)),
        // Never printed this way (13.9), but it can mean one thing only.
        ("12'-1/2\"", mm(36703, 10, Spelling::Marks)),
        ("0'-6\"", mm(1524, 10, Spelling::Marks)),
        ("0'-0\"", mm(0, 1, Spelling::Marks)),
        // Twelve inches and more beside feet add up.
        ("5'-14\"", mm(18796, 10, Spelling::Marks)),
        // The joining hyphen is stated for feet and inches, whichever way they are written. Read as a subtraction,
        // these would silently be a foot short.
        ("12ft-6in", mm(3810, 1, Spelling::FtIn)),
        ("12ft-6 1/2in", mm(38227, 10, Spelling::FtIn)),
        ("12ft-1/2in", mm(36703, 10, Spelling::FtIn)),
    ]);
}

#[test]
fn units_9_1_every_sixty_fourth_is_exact() {
    for n in 1..64 {
        let want = LenLit::new(127 * n, 5000 * 64, Spelling::Marks);
        assert_eq!(parse_length(&format!("{n}/64\"")), Ok(want));
        let want = LenLit::new(127 * (64 * 126 + n), 5000 * 64, Spelling::Marks);
        assert_eq!(parse_length(&format!("10'-6 {n}/64\"")), Ok(want));
    }
}

#[test]
fn units_2_2_zero_needs_no_unit() {
    for text in ["0", "0.0", "-0"] {
        assert_eq!(parse_length(text), Ok(LenLit::ZERO), "{text}");
    }
}

#[test]
fn units_a_leading_minus_negates_the_whole_literal() {
    accepts(&[
        ("-3.5m", mm(-3500, 1, Spelling::M)),
        ("-12'-6\"", mm(-3810, 1, Spelling::Marks)),
        ("-1/2\"", mm(-127, 10, Spelling::Marks)),
    ]);
    rejects(UnitError::Syntax, &["--1m", "- 1m", "+1m", "-"]);
}

#[test]
fn units_e_unit_missing() {
    rejects(
        UnitError::Missing,
        &[
            "3.5",
            "3",
            "-3",
            "1/2",
            "6 1/2",
            "12'6",
            "12'-6",
            "12'-6 1/2",
            "12ft-6",
            "12ft 6",
            "12' 0",
        ],
    );
}

#[test]
fn units_e_unit_space() {
    rejects(
        UnitError::Space,
        &[
            "6 in",
            "3.5 m",
            "3 mm",
            "3 cm",
            "12 ft",
            "12 ft 6in",
            "12ft 6 in",
            "12ft-6 in",
            "6 1/2 in",
            "6 \"",
            "12 '",
            "12'-6 \"",
            "1/2  in",
        ],
    );
}

#[test]
fn units_e_parse() {
    rejects(
        UnitError::Syntax,
        &[
            // nothing, or no number
            "",
            " ",
            "m",
            "in",
            "\"",
            "'",
            "abc",
            "/2in",
            ".5m",
            "3.m",
            "3.",
            // white space around the literal, or inside it where 9.1 has none
            " 3m",
            "3m ",
            "1 /2in",
            "1/ 2in",
            "3 .5m",
            // units 9.1 does not have
            "3yd",
            "3 yd",
            "3km",
            "3M",
            "3MM",
            "3inch",
            "3 inches",
            "3 meters",
            "3mmm",
            "3m2",
            "3e2m",
            "3,5m",
            "3′",
            "6″",
            // a hyphen with spaces is subtraction
            "12' - 6\"",
            "12'- 6\"",
            "12' -6\"",
            "12'--6\"",
            "12'-",
            "12ft - 6in",
            "12ft- 6in",
            "12ft -6in",
            "12ft--6in",
            "12ft-",
            // a hyphen joins nothing but feet and inches
            "12ft-6ft",
            "12in-6in",
            "3m-20cm",
            // feet and inches in two styles, in the wrong order, or without the space
            "12ft 6\"",
            "12' 6in",
            "12'-6in",
            "12ft-6\"",
            "6in 12ft",
            "6\" 12'",
            "12ft6in",
            "12ft 6ft",
            "12' 6'",
            "12'-6\"-1\"",
            "3m 20cm",
            "6in 1/2in",
            // feet that are not whole beside inches
            "12.5ft 6in",
            "1/2' 6\"",
            "12.5'-6\"",
            // a mixed number is inches, with a proper fraction
            "6 1/2ft",
            "6 1/2'",
            "6 1/2m",
            "6 1/2mm",
            "6 3/2in",
            "6 2/2\"",
            // no such fraction
            "1/0in",
            "6 1/0in",
            "0/0",
            "1/2/3in",
            "1.5/2in",
            "1/2.5in",
        ],
    );
}

#[test]
fn units_a_literal_at_the_limits_of_an_i64_is_exact() {
    let max = LenLit::new(i64::MAX, 1, Spelling::M);
    assert_eq!(parse_length("9223372036854775807m"), Ok(max));
    assert_eq!(
        parse_length("0.000000000000000001m"),
        Ok(LenLit::new(1, 1_000_000_000_000_000_000, Spelling::M))
    );
    // Whole feet up there are not whole metres: 9223372036854775807 * 0.3048 = 2811283796833335665.97..., and with that
    // many digits before the point the nearest fraction that fits is a whole number.
    assert_eq!(
        parse_length("9223372036854775807ft"),
        Ok(LenLit::new(2_811_283_796_833_335_666, 1, Spelling::Ft))
    );
}

/// Beyond 9.2e18 m there is no `LenLit`, and no length either.
#[test]
fn units_a_literal_beyond_any_size_is_refused() {
    let long = "9".repeat(60);
    rejects(
        UnitError::Syntax,
        &[
            "9223372036854775808m",
            "30260406945717112885ft",
            &format!("{long}m"),
            &format!("{long}.5m"),
            &format!("1ft {long}in"),
            // a fraction is digits over digits; past 38 of them it is not read
            &format!("1/{long}in"),
            "170141183460469231731687303715884105727ft",
        ],
    );
}

/// 9.1 sets no limit to the digits of a decimal: what does not fit two `i64`s becomes the nearest fraction that does.
#[test]
fn units_9_1_any_number_of_digits_is_read() {
    let near = |text: &str, want: f64| {
        let got = parse_length(text).unwrap().metres();
        assert!(
            (got - want).abs() <= f64::EPSILON * want,
            "{text} is {got:e}, not {want:e}"
        );
    };
    let (nines, threes, zeros) = ("9".repeat(60), "3".repeat(60), "0".repeat(60));
    near(&format!("0.{nines}m"), 1.0);
    near(&format!("0.{threes}ft"), 0.1016);
    near(&format!("{zeros}.{threes}ft"), 0.1016);
    near(&format!("0.{threes}'"), 0.1016);
    near(&format!("12.{threes}mm"), 0.037 / 3.0);
    near(&format!("12ft 6.{threes}in"), (150.0 + 1.0 / 3.0) * 0.0254);
    near(&format!("12'-6.{threes}\""), (150.0 + 1.0 / 3.0) * 0.0254);
    near(
        "12ft 6 12345678901234567/98765432109876543in",
        (150.0 + 12345678901234567.0 / 98765432109876543.0) * 0.0254,
    );
    near(&format!("8191.{nines}m"), 8192.0);
    // Zeros at the end change nothing.
    assert_eq!(parse_length(&format!("2.7{zeros}m")), parse_length("2.7m"));
    // A calculator's 20 mm and 10 mm in inches differ from them by far less than the lattice.
    near("0.7874015748031497in", 0.02);
    near("0.39370078740157477in", 0.01);
}

/// Below 1e-19 m the nearest fraction is zero. That needs its unit like any other length: only a written `0` is exempt.
#[test]
fn units_a_length_too_small_to_hold_is_zero_but_not_a_bare_zero() {
    let tiny = format!("0.{}1", "0".repeat(60));
    let zero = LenLit::new(0, 1, Spelling::M);
    assert_eq!(parse_length(&format!("{tiny}m")), Ok(zero));
    assert_eq!(parse_length(&format!("-{tiny}m")), Ok(zero));
    rejects(UnitError::Missing, &[&tiny]);
}

/// The rounded rational has an exact spelling of its own, a fraction before the unit, so a printer (10.4) can always
/// write down what was stored: `units = metres / (127/5000)`.
#[test]
fn units_a_rounded_literal_can_be_written_as_a_fraction() {
    for text in [
        "0.7874015748031497in",
        "0.3333333333333333in",
        "123.4567890123456789in",
    ] {
        let read = parse_length(text).unwrap();
        let (num, den) = (i128::from(read.num) * 5000, i128::from(read.den) * 127);
        assert_eq!(
            parse_length(&format!("{num}/{den}in")),
            Ok(read),
            "{text} as {num}/{den}in"
        );
    }
}
