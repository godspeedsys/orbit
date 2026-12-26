//! Adversarial review of the units track (2.2, 9.1, 13.7, 13.9, section 14).
//!
//! Every expected value here is worked out without the code under test: by hand, by exact integer arithmetic, or by the
//! standard library's correctly rounded decimal reader. Tests whose name ends in `_finding` failed on the code as it was
//! reviewed; all of them are regression tests now.

use std::collections::BTreeSet;

use orbit_base::num::RES;
use orbit_base::units::{
    ceil_int, floor_int, format_elev, format_length, mod_step, parse_length, round_int, LenLit,
    LengthFormat, SlopeFormat, Spelling, UnitPolicy, UnitSystem,
};

const MM: LengthFormat = LengthFormat {
    system: UnitSystem::Metric,
    metric_m: false,
    round_mm: 1.0,
    inch_den: 16,
    feet_zero: true,
};
const FT: LengthFormat = LengthFormat {
    system: UnitSystem::Imperial,
    ..MM
};

fn only(primary: LengthFormat) -> UnitPolicy {
    UnitPolicy {
        primary,
        secondary: None,
        slope: SlopeFormat::Ratio12,
    }
}

/// A fixed sequence of 64-bit numbers (a linear congruential generator), so every run tries the same inputs.
struct Seq(u64);

impl Seq {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 11
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Findings
// ---------------------------------------------------------------------------------------------------------------------

/// 9.1: "a number or a fraction immediately followed by `m`, `cm`, `mm`, `ft` or `in`" is a length. Nothing limits the
/// digits. `parse_length` answers `Syntax` (`E-PARSE`) whenever the exact rational does not fit two `i64`s, which is the
/// case for most decimals with 16 places in `in`, `ft` and `mm`: among them the shortest text of 1/3, 1/6 and 1/7 as an
/// `f64`. Whether one is read depends on the factors of its digits: `0.6666666666666666ft` is read and
/// `0.3333333333333333ft` is not.
#[test]
fn attack_9_1_a_long_decimal_is_still_a_length_finding() {
    let mut refused = Vec::new();
    for (number, unit, metres_per_unit) in [
        // 20 mm and 10 mm turned into inches on a calculator (20 / 25.4, 10 / 25.4)
        ("0.7874015748031497", "in", 0.0254),
        ("0.39370078740157477", "in", 0.0254),
        ("0.3333333333333333", "in", 0.0254),
        ("3.3333333333333335", "in", 0.0254),
        ("0.6666666666666666", "\"", 0.0254),
        ("0.5555555555555556", "in", 0.0254),
        ("0.3333333333333333", "ft", 0.3048),
        ("2.8333333333333333", "ft", 0.3048),
        ("0.16666666666666666", "'", 0.3048),
        ("1.1666666666666667", "mm", 0.001),
        ("0.14285714285714285", "mm", 0.001),
        ("0.1234567890123456789", "m", 1.0),
    ] {
        let text = format!("{number}{unit}");
        let want = number.parse::<f64>().unwrap() * metres_per_unit;
        match parse_length(&text) {
            // Read at all, and to within a few units in the last place: no rounding policy is prescribed here.
            Ok(read) if (read.metres() - want).abs() <= 4.0 * f64::EPSILON * want => {}
            other => refused.push(format!("{text}: {other:?}")),
        }
    }
    assert!(
        refused.is_empty(),
        "well-formed literals not read: {refused:#?}"
    );
    // The same lottery, side by side: both are 16 places of feet.
    assert_eq!(
        parse_length("0.6666666666666666ft").is_ok(),
        parse_length("0.3333333333333333ft").is_ok()
    );
}

/// 2.2: "Literals are exact rationals ... and are converted to `f64` once." `LenLit::metres` rounds twice when the
/// numerator or the denominator is above 2^53 (once in `num as f64`, once in the division), so the result is not the
/// nearest `f64` to the literal. The oracle is the standard library, which reads a decimal correctly rounded.
#[test]
fn attack_2_2_a_literal_becomes_the_nearest_f64_finding() {
    let mut wrong = Vec::new();
    for number in [
        "5.7991987333896845",
        "6.9680847064423469",
        "7.9033204769446379",
        "3.7633707156449603",
        "0.9843231841967981",
    ] {
        let want: f64 = number.parse().unwrap();
        let got = parse_length(&format!("{number}m")).unwrap().metres();
        if got != want {
            wrong.push(format!("{number}m is {got:e}, nearest is {want:e}"));
        }
    }
    // Feet with fourteen digits. The exact metres are the digits times 3048, four more places down.
    for number in [
        "38.914102484971",
        "96.812899930646",
        "54.898027364842",
        "25.624867322431",
    ] {
        let digits: u128 = number.replace('.', "").parse().unwrap();
        let places = number.len() - number.find('.').unwrap() - 1 + 4;
        let product = format!("{:0width$}", digits * 3048, width = places + 1);
        let (whole, fraction) = product.split_at(product.len() - places);
        let want: f64 = format!("{whole}.{fraction}").parse().unwrap();
        let got = parse_length(&format!("{number}ft")).unwrap().metres();
        if got != want {
            wrong.push(format!("{number}ft is {got:e}, nearest is {want:e}"));
        }
    }
    // The same through the constructor alone: 3.7633707156449603 as the fraction the builder makes of it (9.9).
    let built = LenLit::new(37_633_707_156_449_603, 10_000_000_000_000_000, Spelling::M);
    if built.metres() != 3.763_370_715_644_960_3 {
        wrong.push(format!(
            "LenLit 37633707156449603/10^16 is {:e}",
            built.metres()
        ));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The consequence of the same double rounding: an `f64` printed in its shortest form with a unit (what `{x}m` gives,
/// and what the builder's `decimal(x)` relies on, 9.9) does not read back as itself.
#[test]
fn attack_2_2_an_f64_printed_with_its_unit_reads_back_finding() {
    let mut seq = Seq(12345);
    let (mut differ, mut first) = (0, String::new());
    let total = 20_000;
    for _ in 0..total {
        // 1 m to 20 m: at most 17 significant digits, so the exact rational always fits.
        let x = 1.0 + (seq.next() as f64 / (1u64 << 53) as f64) * 19.0;
        let text = format!("{x}m");
        let back = parse_length(&text).map(|read| read.metres());
        if back != Ok(x) {
            differ += 1;
            if first.is_empty() {
                first = format!("{text} reads back as {back:?}");
            }
        }
    }
    assert_eq!(differ, 0, "{differ} of {total} differ; the first: {first}");
}

/// 2.2: "`floor(x)` is `floor(x + e)`, `ceil(x)` is `ceil(x − e)` and `round(x)` rounds half up after adding `e`, with
/// `e = 1e-9 · max(1, |x|)`". The formula only breaks where `e` reaches a half (5e8). The code stops `e` at 1e-3, so
/// from a million up it gives other answers than the formula, where the formula is still sound.
#[test]
fn attack_2_2_the_allowance_is_the_formula_below_5e8_finding() {
    // e = 0.002 at two million.
    // floor: 1999999.9985 + 0.002 = 2000000.0005
    assert_eq!(floor_int(1_999_999.998_5), 2_000_000);
    // ceil: 2000000.0015 - 0.002 = 1999999.9995
    assert_eq!(ceil_int(2_000_000.001_5), 2_000_000);
    // round: 2000000.4985 + 0.002 + 0.5 = 2000001.0005
    assert_eq!(round_int(2_000_000.498_5), 2_000_001);
    // e = 0.05 at fifty million: 49999999.97 + 0.05 = 50000000.02
    assert_eq!(floor_int(49_999_999.97), 50_000_000);
}

/// 9.1: "A hyphen with no spaces between feet and inches is part of the literal; with spaces it is subtraction." The
/// rule is stated for feet and inches, not for the marks alone, so `12ft-6in` is the literal 12 ft 6 in. The code
/// refuses it; a lexer that then falls back to `12ft - 6in` gives 11.5 ft without a word.
#[test]
fn attack_9_1_a_hyphen_joins_feet_and_inches_in_words_too_finding() {
    assert_eq!(
        parse_length("12ft-6in"),
        Ok(LenLit::new(381, 100, Spelling::FtIn))
    );
}

/// 13.7 and section 14: "the same block at any position prints the same number". The formula 13.7 gives cannot keep that
/// promise at the default metric quantum of 1 mm, for a length typed in sixty-fourths of an inch: 11 33/64 in is
/// 292.496875 mm, 3.125 micrometres under the tie at 292.5, against `T_ON` of 2.861, and the two lattice snaps move it by
/// up to 0.954. The code follows the formula, so this records what it does: two neighbouring numbers, never a third. All
/// pairs of grid and format for which this happens are found in `units_13_7_where_position_can_show_in_the_text`. If the
/// spec changes the allowance of 13.7, this test changes with it.
#[test]
fn attack_13_7_position_does_not_change_millimetres_finding() {
    let snap = |x: f64| (x / RES).round() * RES;
    let texts = |sixty_fourths: f64| {
        let length = sixty_fourths / 64.0 * 0.0254;
        (0..4000)
            .map(|i| -3000.0 + f64::from(i) * 1.371_37)
            .map(|at| format_length(snap(at + length) - snap(at), &only(MM)))
            .collect::<BTreeSet<_>>()
    };
    let set = |texts: &[&str]| texts.iter().map(|t| t.to_string()).collect::<BTreeSet<_>>();
    assert_eq!(texts(737.0), set(&["292", "293"]));
    assert_eq!(texts(1057.0), set(&["419", "420"]));
    // The thirty-seconds beside them keep the promise: 292.1 mm and 292.89375 mm.
    assert_eq!(texts(736.0), set(&["292"]));
    assert_eq!(texts(738.0), set(&["293"]));
}

// ---------------------------------------------------------------------------------------------------------------------
// Regression tests (these always passed)
// ---------------------------------------------------------------------------------------------------------------------

/// `N = floor((|L| + T_ON) / q + 1/2)` in exact integer arithmetic, for `L` a multiple of 2^-40 m given as that
/// multiple, and `q = q_num / q_den` metres. `T_ON` is 3 · 2^-20 m.
fn exact_quanta(l_units: u128, q_num: u128, q_den: u128) -> u128 {
    let a = l_units + 3 * (1u128 << 20);
    (2 * a * q_den + (1u128 << 40) * q_num) / ((1u128 << 41) * q_num)
}

/// 13.9, written out again from the text: feet `N div (12·den)`, inches `(N mod (12·den)) div den`, the rest reduced.
fn imperial_by_the_book(n: u128, den: u128, feet_zero: bool, negative: bool) -> String {
    if n == 0 {
        return "0\"".to_string();
    }
    let (feet, inches) = (n / (12 * den), (n % (12 * den)) / den);
    let (mut top, mut bottom) = (n % den, den);
    while top != 0 && top % 2 == 0 {
        top /= 2;
        bottom /= 2;
    }
    let feet_shown = feet > 0 || feet_zero;
    let mut text = String::new();
    if negative {
        text.push('-');
    }
    if feet_shown {
        text.push_str(&format!("{feet}'-"));
    }
    if top == 0 {
        text.push_str(&format!("{inches}"));
    } else if feet_shown || inches > 0 {
        text.push_str(&format!("{inches} {top}/{bottom}"));
    } else {
        text.push_str(&format!("{top}/{bottom}"));
    }
    text.push('"');
    text
}

fn metric_by_the_book(n: u128, step: u128, metres: bool, negative: bool) -> String {
    let mm = n * step;
    let sign = if negative && n > 0 { "-" } else { "" };
    if metres {
        format!("{sign}{}.{:03}", mm / 1000, mm % 1000)
    } else {
        format!("{sign}{mm}")
    }
}

/// Every format of 13.9 against exact arithmetic, on lengths that `f64` holds exactly: random ones up to the size of
/// the world, and lattice points on both sides of random ties.
#[test]
fn attack_13_7_rounding_agrees_with_exact_arithmetic() {
    let mut seq = Seq(0x5EED);
    let mut formats = Vec::new();
    for step in [1u128, 5, 10] {
        for metres in [false, true] {
            let format = LengthFormat {
                metric_m: metres,
                round_mm: step as f64,
                ..MM
            };
            formats.push((format, step, 1000u128));
        }
    }
    for bits in 0..=6u32 {
        for feet_zero in [false, true] {
            let format = LengthFormat {
                inch_den: 1 << bits,
                feet_zero,
                ..FT
            };
            formats.push((format, 127, 5000u128 << bits));
        }
    }
    let two_40 = (1u64 << 40) as f64;
    let mut checked = 0;
    for (format, q_num, q_den) in formats {
        let mut samples: Vec<u128> = Vec::new();
        // Random lengths at several scales, as multiples of 2^-40 m below 8192 m.
        for scale in [22, 30, 36, 44, 53] {
            for _ in 0..300 {
                samples.push(u128::from(seq.next() % (1u64 << scale)));
            }
        }
        // Lattice points round random ties: the tie at (N + 1/2) q, then thirteen neighbours.
        for _ in 0..300 {
            let n = u128::from(seq.next() % 4_000_000);
            let near = ((2 * n + 1) * q_num * (1u128 << 20) + q_den) / (2 * q_den);
            for j in 0..13u128 {
                samples.push((near + j).saturating_sub(6) << 20);
            }
        }
        for units in samples {
            let length = units as f64 / two_40;
            assert_eq!((length * two_40) as u128, units, "not exact in f64");
            let n = exact_quanta(units, q_num, q_den);
            for negative in [false, true] {
                let signed = if negative { -length } else { length };
                let want = match format.system {
                    UnitSystem::Metric => metric_by_the_book(n, q_num, format.metric_m, negative),
                    UnitSystem::Imperial => imperial_by_the_book(
                        n,
                        u128::from(format.inch_den),
                        format.feet_zero,
                        negative && n > 0,
                    ),
                };
                assert_eq!(
                    format_length(signed, &only(format)),
                    want,
                    "{signed:e} m ({units} · 2^-40) in {format:?}"
                );
                let quanta = i128::from(format.quanta(signed));
                assert_eq!(quanta.unsigned_abs(), n);
                assert_eq!(quanta < 0, negative && n > 0);
                checked += 1;
            }
        }
    }
    assert!(checked > 100_000);
}

/// 13.9 rows worked by hand that the delivered tables do not have.
#[test]
fn attack_13_9_more_rows_by_hand() {
    // 1 m is 39.3700787 in: 3 ft 3 in and 0.3700787 in over.
    for (inch_den, want) in [
        (1, "3'-3\""),      // 39.37 rounds to 39
        (2, "3'-3 1/2\""),  // 0.74 halves
        (4, "3'-3 1/4\""),  // 1.48 quarters
        (8, "3'-3 3/8\""),  // 2.96 eighths
        (16, "3'-3 3/8\""), // 5.92 sixteenths
        (32, "3'-3 3/8\""), // 11.84 thirty-seconds
        (64, "3'-3 3/8\""), // 23.69 sixty-fourths
    ] {
        let format = LengthFormat { inch_den, ..FT };
        assert_eq!(format_length(1.0, &only(format)), want);
    }
    // 2.54 m is 100 in exactly.
    assert_eq!(format_length(2.54, &only(FT)), "8'-4\"");
    // 0.3047 m is 11.99606 in: 767.7 sixty-fourths, which carries into the foot.
    let fine = LengthFormat {
        inch_den: 64,
        feet_zero: false,
        ..FT
    };
    assert_eq!(format_length(0.3047, &only(fine)), "1'-0\"");
    assert_eq!(format_length(-0.3047, &only(fine)), "-1'-0\"");
    // 0.3 m is 11.811 in: 755.9 sixty-fourths, 11 in and 52/64.
    assert_eq!(format_length(0.3, &only(fine)), "11 13/16\"");
    // A tie in centimetres rounds up; a tenth of a millimetre under it does not.
    let centimetres = LengthFormat {
        round_mm: 10.0,
        ..MM
    };
    assert_eq!(format_length(1.235, &only(centimetres)), "1240");
    assert_eq!(format_length(1.2349, &only(centimetres)), "1230");
    assert_eq!(format_length(-1.235, &only(centimetres)), "-1240");
    // Elevations: 2.7 m is 106.2992 in, 8 ft 10 in and 4.79 sixteenths.
    let dual = UnitPolicy {
        secondary: Some(FT),
        ..only(MM)
    };
    assert_eq!(format_elev(2.7, &dual), "+2.700 [+8'-10 5/16\"]");
    assert_eq!(format_elev(-2.8956, &only(FT)), "-9'-6\"");
    let no_feet = LengthFormat {
        feet_zero: false,
        ..FT
    };
    // "Elevations are signed lengths with feet always printed", whatever `feet_zero` says.
    assert_eq!(format_elev(0.1524, &only(no_feet)), "+0'-6\"");
    assert_eq!(format_elev(0.0, &only(no_feet)), "0'-0\"");
}

/// 13.9: the imperial forms are "exactly what the lexer reads back". Every printed text, read as a literal, is the
/// exact rational `n / den` inches, in marks.
#[test]
fn attack_13_9_every_printed_form_reads_back_exactly() {
    let mut seq = Seq(7);
    for bits in 0..=6u32 {
        for feet_zero in [false, true] {
            let format = LengthFormat {
                inch_den: 1 << bits,
                feet_zero,
                ..FT
            };
            let small = 0..=(13i64 << bits);
            let random = (0..300).map(|_| (seq.next() % 30_000_000) as i64);
            for n in small.chain(random.collect::<Vec<_>>()) {
                for n in [n, -n] {
                    let text = format.print_quanta(n);
                    let want = LenLit::new(127 * n, 5000 << bits, Spelling::Marks);
                    assert_eq!(parse_length(&text), Ok(want), "{text}");
                }
            }
        }
    }
}

/// Section 14: "`floor`, `ceil` and `round` of `(k·a) / a` give `k` for random lengths `a` typed in any unit". The
/// delivered property types both lengths in one unit; here the two are typed in different units, as in four of the six
/// fixed cases.
#[test]
fn attack_14_whole_quotients_in_mixed_units() {
    let metres = |text: &str| parse_length(text).unwrap().metres();
    let mut seq = Seq(2024);
    let mut ks: Vec<u64> = (1..=400).collect();
    ks.extend((0..600).map(|_| 1 + seq.next() % 900_000));
    for k in ks {
        for (total, one) in [
            (format!("{k}in"), "25.4mm".to_string()),
            (format!("{k}ft"), "12in".to_string()),
            (format!("{k}'"), "304.8mm".to_string()),
            (format!("{k}ft"), "0.3048m".to_string()),
            (format!("{k}m"), "100cm".to_string()),
            (format!("{}mm", k * 127), "5in".to_string()),
            (format!("{k}/16in"), "1.5875mm".to_string()),
            (format!("{}mm", k * 100), "0.1m".to_string()),
            (format!("{}cm", k * 30), "0.3m".to_string()),
            (format!("{}in", k * 16), "1ft 4in".to_string()),
            (format!("{}.{}m", k / 10, k % 10), "100mm".to_string()),
        ] {
            let (a, b) = (metres(&total), metres(&one));
            let q = a / b;
            let k = k as i64;
            assert_eq!(
                (floor_int(q), ceil_int(q), round_int(q)),
                (k, k, k),
                "{total} / {one}"
            );
            assert_eq!(mod_step(a, b), 0.0, "mod({total}, {one})");
        }
    }
}
