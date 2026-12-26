//! The tie-safe integer conversions of 2.2: `floor`, `ceil`, `round` and `mod`, with and without a step.

use orbit_base::units::{
    ceil_int, ceil_step, floor_int, floor_step, mod_step, parse_length, round_int, round_step,
};

fn m(text: &str) -> f64 {
    parse_length(text).unwrap().metres()
}

/// The six fixed cases of section 14.
const SIX: [(&str, &str, i64); 6] = [
    ("60cm", "20cm", 3),
    ("1.2m", "40cm", 3),
    ("14ft", "2ft", 7),
    ("8ft", "16in", 6),
    ("8.4m", "1.2m", 7),
    ("2.7m", "180mm", 15),
];

#[test]
fn units_14_the_six_fixed_cases() {
    for (a, b, k) in SIX {
        let q = m(a) / m(b);
        assert_eq!(floor_int(q), k, "floor({a} / {b})");
        assert_eq!(ceil_int(q), k, "ceil({a} / {b})");
        assert_eq!(round_int(q), k, "round({a} / {b})");
    }
}

#[test]
fn units_14_the_six_fixed_cases_with_a_step() {
    for (a, b, k) in SIX {
        let (a, b) = (m(a), m(b));
        let whole = k as f64 * b;
        assert_eq!(floor_step(a, b), whole);
        assert_eq!(ceil_step(a, b), whole);
        assert_eq!(round_step(a, b), whole);
        assert_eq!(mod_step(a, b), 0.0);
        assert_eq!(mod_step(-a, b), 0.0);
    }
}

/// Without the allowance the plain conversions miscount: the table would prove nothing if they did not.
#[test]
fn units_2_2_the_quotients_are_not_whole_in_f64() {
    assert_eq!((m("60cm") / m("20cm")).floor(), 2.0);
    assert_eq!((m("14ft") / m("2ft")).floor(), 6.0);
    assert_eq!((m("8ft") / m("16in")).ceil(), 7.0);
}

#[test]
fn units_2_2_conversions_table() {
    for (x, floor, ceil, round) in [
        (0.0, 0, 0, 0),
        (0.4, 0, 1, 0),
        (0.5, 0, 1, 1),
        (0.6, 0, 1, 1),
        (2.5, 2, 3, 3),
        (3.0, 3, 3, 3),
        // half up is toward +infinity, for negative numbers too
        (-0.4, -1, 0, 0),
        (-0.5, -1, 0, 0),
        (-0.6, -1, 0, -1),
        (-2.5, -3, -2, -2),
        // within and beyond the allowance of a whole number and of a tie
        (3.0 - 0.9e-9 * 3.0, 3, 3, 3),
        (3.0 + 0.9e-9 * 3.0, 3, 3, 3),
        (3.0 - 1e-7, 2, 3, 3),
        (3.0 + 1e-7, 3, 4, 3),
        (2.5 - 1e-9, 2, 3, 3),
        (2.5 - 1e-7, 2, 3, 2),
        (-3.0 + 1e-9, -3, -3, -3),
    ] {
        assert_eq!(floor_int(x), floor, "floor({x})");
        assert_eq!(ceil_int(x), ceil, "ceil({x})");
        assert_eq!(round_int(x), round, "round({x})");
    }
}

/// Between a million and 2.5e8 `e` is still the formula's, though it is large: 0.05 at fifty million.
#[test]
fn units_2_2_the_allowance_at_millions() {
    for (x, floor, ceil, round) in [
        (1_999_999.998_5, 2_000_000, 2_000_000, 2_000_000),
        (1_999_999.997_5, 1_999_999, 2_000_000, 2_000_000),
        (2_000_000.001_5, 2_000_000, 2_000_000, 2_000_000),
        (2_000_000.002_5, 2_000_000, 2_000_001, 2_000_000),
        (2_000_000.498_5, 2_000_000, 2_000_001, 2_000_001),
        (2_000_000.497_5, 2_000_000, 2_000_001, 2_000_000),
        (49_999_999.97, 50_000_000, 50_000_000, 50_000_000),
        (49_999_999.94, 49_999_999, 50_000_000, 50_000_000),
    ] {
        assert_eq!(floor_int(x), floor, "floor({x})");
        assert_eq!(ceil_int(x), ceil, "ceil({x})");
        assert_eq!(round_int(x), round, "round({x})");
    }
}

/// As 2.2 writes it, `e` would pass a half at 5e8 and one at 1e9, and a whole number would round to its neighbour.
#[test]
fn units_2_2_large_whole_numbers_are_themselves() {
    // From 2^52 on the next `f64` is a whole step or more away, and adding a half to an odd number rounds to its
    // neighbour: the conversions must not add to the number itself.
    let odd = 4_503_599_627_370_497.0;
    for x in [
        1e6,
        2.5e8,
        4e8,
        5e8,
        1e9,
        3e9,
        1e12,
        -4e8,
        -1e9,
        -3e9,
        odd,
        -odd,
        9_007_199_254_740_991.0,
    ] {
        assert_eq!(floor_int(x), x as i64);
        assert_eq!(ceil_int(x), x as i64);
        assert_eq!(round_int(x), x as i64);
    }
    // Halves just below 2^52 are fractions still.
    let half = 2_251_799_813_685_248.5;
    assert_eq!(floor_int(half), 2_251_799_813_685_248);
    assert_eq!(ceil_int(half), 2_251_799_813_685_249);
    assert_eq!(round_int(half), 2_251_799_813_685_249);
    assert_eq!(floor_int(f64::INFINITY), i64::MAX);
    assert_eq!(ceil_int(f64::NEG_INFINITY), i64::MIN);
    assert_eq!(round_int(f64::NAN), 0);
}

#[test]
fn units_2_2_steps_table() {
    let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-12, "{a} is not {b}");
    // `round(w, 1in)` of 9.3
    close(round_step(m("902mm"), m("1in")), m("36in"));
    close(round_step(m("6 1/2in"), m("1in")), m("7in"));
    close(floor_step(m("6 1/2in"), m("1in")), m("6in"));
    close(ceil_step(m("6 1/2in"), m("1in")), m("7in"));
    close(floor_step(-0.25, 0.1), -0.3);
    close(ceil_step(-0.25, 0.1), -0.2);
    // The multiples of a negative step are those of the positive one.
    close(floor_step(7.0, -2.0), 6.0);
    close(ceil_step(7.0, -2.0), 8.0);
    assert!(ceil_step(-0.1, 1.0).is_sign_positive(), "never -0");
    for f in [floor_step, ceil_step, round_step, mod_step] {
        assert!(f(1.0, 0.0).is_nan());
        assert!(f(0.0, 0.0).is_nan());
    }
}

#[test]
fn units_2_2_mod_table() {
    for (a, b, want) in [
        (7.0, 3.0, 1.0),
        (-7.0, 3.0, 2.0),
        (7.0, -3.0, -2.0),
        (-7.0, -3.0, -1.0),
        (6.0, 3.0, 0.0),
        (0.0, 3.0, 0.0),
        (0.5, 3.0, 0.5),
    ] {
        assert_eq!(mod_step(a, b), want, "mod({a}, {b})");
    }
    assert!((mod_step(m("1m"), m("30cm")) - 0.1).abs() < 1e-12);
}
