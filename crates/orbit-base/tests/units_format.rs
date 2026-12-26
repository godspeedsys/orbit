//! The unit formats of 13.9 with the rounding of 13.7, row by row.

use orbit_base::num::T_ON;
use orbit_base::units::{
    format_area, format_elev, format_length, format_slope, LengthFormat, SlopeFormat, UnitPolicy,
    UnitSystem,
};

const MM: LengthFormat = LengthFormat {
    system: UnitSystem::Metric,
    metric_m: false,
    round_mm: 1.0,
    inch_den: 16,
    feet_zero: true,
};
const M: LengthFormat = LengthFormat {
    metric_m: true,
    ..MM
};
const FT: LengthFormat = LengthFormat {
    system: UnitSystem::Imperial,
    ..MM
};
/// `feet_zero: false`
const IN: LengthFormat = LengthFormat {
    feet_zero: false,
    ..FT
};

const INCH: f64 = 0.0254;

fn only(primary: LengthFormat) -> UnitPolicy {
    UnitPolicy {
        primary,
        secondary: None,
        slope: SlopeFormat::Ratio12,
    }
}

fn both(primary: LengthFormat, secondary: LengthFormat) -> UnitPolicy {
    UnitPolicy {
        secondary: Some(secondary),
        ..only(primary)
    }
}

fn lengths(format: LengthFormat, rows: &[(f64, &str)]) {
    for (metres, want) in rows {
        assert_eq!(format_length(*metres, &only(format)), *want, "{metres} m");
    }
}

fn elevations(format: LengthFormat, rows: &[(f64, &str)]) {
    for (metres, want) in rows {
        assert_eq!(format_elev(*metres, &only(format)), *want, "{metres} m");
    }
}

#[test]
fn units_13_9_checked_values() {
    lengths(
        FT,
        &[
            (3.81, "12'-6\""),
            (0.9, "2'-11 7/16\""),
            (12.345, "40'-6\""),
            (3.6703, "12'-0 1/2\""),
            (0.0127, "0'-0 1/2\""),
            (0.3046, "1'-0\""),
        ],
    );
    lengths(IN, &[(0.0127, "1/2\"")]);
}

#[test]
fn units_13_9_imperial_forms() {
    lengths(
        FT,
        &[
            (150.5 * INCH, "12'-6 1/2\""),
            (144.0 * INCH, "12'-0\""),
            (144.5 * INCH, "12'-0 1/2\""),
            (6.0 * INCH, "0'-6\""),
            (6.5 * INCH, "0'-6 1/2\""),
            (0.0, "0\""),
            (-150.5 * INCH, "-12'-6 1/2\""),
            (-6.0 * INCH, "-0'-6\""),
            (-0.5 * INCH, "-0'-0 1/2\""),
        ],
    );
    lengths(
        IN,
        &[
            (150.5 * INCH, "12'-6 1/2\""),
            (144.0 * INCH, "12'-0\""),
            (144.5 * INCH, "12'-0 1/2\""),
            (6.0 * INCH, "6\""),
            (6.5 * INCH, "6 1/2\""),
            (0.5 * INCH, "1/2\""),
            (0.0, "0\""),
            (-6.0 * INCH, "-6\""),
            (-0.5 * INCH, "-1/2\""),
        ],
    );
}

#[test]
fn units_13_9_rounding_carries() {
    for (format, below, foot) in [
        (FT, "0'-11 15/16\"", "1'-0\""),
        (IN, "11 15/16\"", "1'-0\""),
    ] {
        lengths(
            format,
            &[
                // 11 15/16" itself, and the tie above it at 11 31/32"
                (11.9375 * INCH, below),
                (11.968 * INCH, below),
                (11.96875 * INCH, foot),
                (11.99 * INCH, foot),
                (12.0 * INCH, foot),
            ],
        );
    }
    lengths(
        FT,
        &[
            (23.97 * INCH, "2'-0\""),
            (143.99 * INCH, "12'-0\""),
            (-11.99 * INCH, "-1'-0\""),
            (5.99 * INCH, "0'-6\""),
        ],
    );
    lengths(MM, &[(0.9996, "1000")]);
    lengths(M, &[(0.9996, "1.000"), (-9.9996, "-10.000")]);
}

#[test]
fn units_13_9_fractions_are_reduced() {
    let sixteenths = [
        "", " 1/16", " 1/8", " 3/16", " 1/4", " 5/16", " 3/8", " 7/16", " 1/2", " 9/16", " 5/8",
        " 11/16", " 3/4", " 13/16", " 7/8", " 15/16",
    ];
    for (n, part) in sixteenths.iter().enumerate() {
        let metres = (39.0 + n as f64 / 16.0) * INCH;
        assert_eq!(format_length(metres, &only(FT)), format!("3'-3{part}\""));
    }
}

#[test]
fn units_13_9_every_denominator() {
    // 1' 2 37/64"
    let metres = (14.0 + 37.0 / 64.0) * INCH;
    for (inch_den, want) in [
        (1, "1'-3\""),
        (2, "1'-2 1/2\""),
        (4, "1'-2 1/2\""),
        (8, "1'-2 5/8\""),
        (16, "1'-2 9/16\""),
        (32, "1'-2 19/32\""),
        (64, "1'-2 37/64\""),
    ] {
        lengths(LengthFormat { inch_den, ..FT }, &[(metres, want)]);
    }
    // What is no power of two up to 64 counts as the default.
    for inch_den in [0, 3, 10, 128, u32::MAX] {
        lengths(LengthFormat { inch_den, ..FT }, &[(metres, "1'-2 9/16\"")]);
    }
}

#[test]
fn units_13_9_metric_lengths() {
    lengths(
        MM,
        &[
            (3.81, "3810"),
            (0.0, "0"),
            (-0.0, "0"),
            (12.345, "12345"),
            (-0.25, "-250"),
            (-0.0001, "0"),
            (8191.0, "8191000"),
        ],
    );
    lengths(
        M,
        &[
            (3.81, "3.810"),
            (0.0, "0.000"),
            (0.005, "0.005"),
            (12.0, "12.000"),
            (-0.25, "-0.250"),
            (-0.0001, "0.000"),
        ],
    );
}

#[test]
fn units_13_9_metric_rounding_steps() {
    for (round_mm, mm, m) in [
        (1.0, "1237", "1.237"),
        (5.0, "1235", "1.235"),
        (10.0, "1240", "1.240"),
        // not steps: they count as 1
        (0.0, "1237", "1.237"),
        (-5.0, "1237", "1.237"),
        (f64::NAN, "1237", "1.237"),
    ] {
        lengths(LengthFormat { round_mm, ..MM }, &[(1.237, mm)]);
        lengths(LengthFormat { round_mm, ..M }, &[(1.237, m)]);
    }
    let five = LengthFormat {
        round_mm: 5.0,
        ..MM
    };
    lengths(five, &[(0.0025, "5"), (0.0024, "0"), (0.0975, "100")]);
}

/// 13.7: anything within `T_ON` of a tie rounds up, in both directions from zero.
#[test]
fn units_13_7_ties_round_up_within_the_allowance() {
    lengths(
        MM,
        &[
            (0.012_499_8, "13"),
            (0.0125, "13"),
            (0.012_500_8, "13"),
            (-0.012_499_8, "-13"),
            (0.0125 - 0.99 * T_ON, "13"),
            (0.0125 - 1.01 * T_ON, "12"),
        ],
    );
    let tie = 6.031_25 * INCH;
    lengths(
        IN,
        &[
            (tie, "6 1/16\""),
            (tie - 0.99 * T_ON, "6 1/16\""),
            (tie - 1.01 * T_ON, "6\""),
        ],
    );
}

/// The chain of model A in 13.7: both 3.1 m walls round up, and the later one gives a quantum back.
#[test]
fn units_13_7_a_chain_closes_in_quanta() {
    assert_eq!(FT.quantum(), INCH / 16.0);
    let (wall, window, overall) = (FT.quanta(3.1), FT.quanta(1.8), FT.quanta(8.0));
    assert_eq!(wall + window + wall, overall + 1);
    let texts = [wall, window, wall - 1, overall].map(|n| FT.print_quanta(n));
    assert_eq!(
        texts,
        ["10'-2 1/16\"", "5'-10 7/8\"", "10'-2\"", "26'-2 15/16\""]
    );
    assert_eq!(MM.quantum(), 0.001);
    assert_eq!(
        LengthFormat {
            round_mm: 5.0,
            ..MM
        }
        .quantum(),
        0.005
    );
    assert_eq!(
        LengthFormat {
            round_mm: 5.0,
            ..MM
        }
        .print_quanta(-3),
        "-15"
    );
}

#[test]
fn units_13_9_elevations() {
    for format in [MM, M] {
        elevations(
            format,
            &[
                (2.7, "+2.700"),
                (0.0, "±0.000"),
                (-0.0, "±0.000"),
                (-0.0001, "±0.000"),
                (-0.45, "-0.450"),
                (12.3456, "+12.346"),
            ],
        );
    }
    for format in [FT, IN] {
        elevations(
            format,
            &[
                (114.0 * INCH, "+9'-6\""),
                (0.0, "0'-0\""),
                (-0.0001, "0'-0\""),
                (6.0 * INCH, "+0'-6\""),
                (-0.5 * INCH, "-0'-0 1/2\""),
                (-18.0 * INCH, "-1'-6\""),
                (11.99 * INCH, "+1'-0\""),
            ],
        );
    }
}

#[test]
fn units_13_9_areas() {
    for (square_metres, metric, imperial) in [
        (12.345, "12.35 m²", "132.9 sq ft"),
        (0.0, "0.00 m²", "0.0 sq ft"),
        (100.0, "100.00 m²", "1076.4 sq ft"),
        (0.09290304, "0.09 m²", "1.0 sq ft"),
        (0.999, "1.00 m²", "10.8 sq ft"),
        // the f64 product is a hair under the tie at 12.355
        (3.5 * 3.53, "12.36 m²", "133.0 sq ft"),
        (-2.5, "-2.50 m²", "-26.9 sq ft"),
        (-0.0001, "0.00 m²", "0.0 sq ft"),
    ] {
        assert_eq!(format_area(square_metres, &only(MM)), metric);
        assert_eq!(format_area(square_metres, &only(FT)), imperial);
    }
}

#[test]
fn units_13_9_slopes() {
    let slope =
        |value: f64, slope: SlopeFormat| format_slope(value, &UnitPolicy { slope, ..only(MM) });
    for (rise, ratio, degrees, percent) in [
        (9.0 / 12.0, "9:12", "36.9°", "75%"),
        (10.0 / 12.0, "10:12", "39.8°", "83.3%"),
        (7.5 / 12.0, "7.5:12", "32.0°", "62.5%"),
        (1.0, "12:12", "45.0°", "100%"),
        (3.0, "36:12", "71.6°", "300%"),
        (1.0 / 12.0, "1:12", "4.8°", "8.3%"),
        (0.02, "0.24:12", "1.1°", "2%"),
        (0.0, "0:12", "0.0°", "0%"),
        (-0.0, "0:12", "0.0°", "0%"),
        (-0.5, "-6:12", "-26.6°", "-50%"),
        (0.700_207_538_209_709_8, "8.4:12", "35.0°", "70%"),
    ] {
        assert_eq!(slope(rise, SlopeFormat::Ratio12), ratio);
        assert_eq!(slope(rise, SlopeFormat::Degrees), degrees);
        assert_eq!(slope(rise, SlopeFormat::Percent), percent);
    }
}

#[test]
fn units_13_9_dual() {
    assert_eq!(format_length(3.81, &both(FT, MM)), "12'-6\" [3810]");
    assert_eq!(format_length(3.81, &both(MM, FT)), "3810 [12'-6\"]");
    assert_eq!(format_length(3.81, &both(M, FT)), "3.810 [12'-6\"]");
    assert_eq!(format_length(0.0, &both(FT, MM)), "0\" [0]");
    assert_eq!(format_elev(2.8956, &both(FT, MM)), "+9'-6\" [+2.896]");
    assert_eq!(format_elev(0.0, &both(MM, FT)), "±0.000 [0'-0\"]");
    assert_eq!(format_area(12.345, &both(MM, FT)), "12.35 m² [132.9 sq ft]");
    // A slope has one format, whatever the systems.
    assert_eq!(format_slope(0.75, &both(MM, FT)), "9:12");
}

/// No panic and no made-up size for a value that is not one.
#[test]
fn units_values_that_are_no_size_print_as_they_are() {
    for format in [MM, M, FT, IN] {
        let units = only(format);
        for (value, want) in [(f64::NAN, "NaN"), (f64::INFINITY, "inf")] {
            assert_eq!(format_length(value, &units), want);
            assert_eq!(format_elev(value, &units), want);
            assert!(format_area(value, &units).starts_with(want));
        }
        assert_eq!(format_length(-1e13, &units), "-10000000000000");
        // The largest and smallest arguments are safe too.
        for n in [i64::MIN, i64::MAX] {
            assert!(!format.print_quanta(n).is_empty());
        }
        assert_eq!(format.quanta(f64::NEG_INFINITY), -i64::MAX);
    }
    let degrees = UnitPolicy {
        slope: SlopeFormat::Degrees,
        ..only(MM)
    };
    assert_eq!(format_slope(f64::INFINITY, &degrees), "90.0°");
}
