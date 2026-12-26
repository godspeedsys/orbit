//! The property tests section 14 assigns to units.

use orbit_base::num::{RES, T_ON};
use orbit_base::units::{
    ceil_int, ceil_step, floor_int, floor_step, format_length, length_text, mod_step, parse_length,
    round_int, round_step, LenLit, LengthFormat, SlopeFormat, Spelling, UnitPolicy, UnitSystem,
};
use proptest::prelude::*;

fn only(primary: LengthFormat) -> UnitPolicy {
    UnitPolicy {
        primary,
        secondary: None,
        slope: SlopeFormat::Ratio12,
    }
}

fn formats() -> impl Strategy<Value = LengthFormat> {
    (
        prop_oneof![Just(UnitSystem::Metric), Just(UnitSystem::Imperial)],
        any::<bool>(),
        prop_oneof![Just(1.0), Just(5.0), Just(10.0)],
        0u32..=6,
        any::<bool>(),
    )
        .prop_map(
            |(system, metric_m, round_mm, bits, feet_zero)| LengthFormat {
                system,
                metric_m,
                round_mm,
                inch_den: 1 << bits,
                feet_zero,
            },
        )
}

/// Reads a printed length back. A metric dimension prints without its unit, so that is put back first.
fn reads_back(text: &str, format: &LengthFormat) -> f64 {
    let unit = match (format.system, format.metric_m) {
        (UnitSystem::Imperial, _) => "",
        (UnitSystem::Metric, true) => "m",
        (UnitSystem::Metric, false) => "mm",
    };
    parse_length(&format!("{text}{unit}")).unwrap().metres()
}

/// A length as an author types it, with its text times `k` in the same unit.
fn typed() -> impl Strategy<Value = (String, String, i64)> {
    let decimal = |thousandths: i64| format!("{}.{:03}", thousandths / 1000, thousandths % 1000);
    let unit = prop_oneof![
        Just("m"),
        Just("cm"),
        Just("mm"),
        Just("ft"),
        Just("in"),
        Just("'"),
        Just("\"")
    ];
    (1i64..100_000, 1i64..2_000, unit).prop_map(move |(n, k, unit)| {
        (
            format!("{}{unit}", decimal(n)),
            format!("{}{unit}", decimal(n * k)),
            k,
        )
    })
}

fn snap(x: f64) -> f64 {
    (x / RES).round() * RES
}

/// A grid lengths are typed on, in steps of 1/1280 mm, which measures all of these grids and all display quanta.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Grid(i64);

const TENTH_MM: Grid = Grid(128);
const THIRTY_SECOND: Grid = Grid(1016);
const SIXTY_FOURTH: Grid = Grid(508);
const GRIDS: [Grid; 3] = [TENTH_MM, THIRTY_SECOND, SIXTY_FOURTH];

impl Grid {
    fn metres(self, n: i64) -> f64 {
        (self.0 * n) as f64 / 1_280_000.0
    }
}

/// The pairs for which the claim of 13.7, "the same block at any position prints the same number", is false. `T_ON` is
/// 2.861 micrometres and two snapped ends move a length by up to `RES`, 0.954, so the text depends on position when a
/// length lies between 1.907 and 3.815 under a tie. These have lengths 3.125 under one; no other pair comes that near.
fn position_can_show(grid: Grid, f: &LengthFormat) -> bool {
    match f.system {
        UnitSystem::Metric => grid == SIXTY_FOURTH,
        UnitSystem::Imperial => grid == TENTH_MM && f.inch_den == 32,
    }
}

/// `position_can_show` against whole-number arithmetic: every multiple of every grid over a full period, by how far it
/// lies under the next tie of every format.
#[test]
fn units_13_7_where_position_can_show_in_the_text() {
    let format = |system, round_mm, inch_den| LengthFormat {
        system,
        metric_m: false,
        round_mm,
        inch_den,
        feet_zero: true,
    };
    let metric = [1i64, 5, 10].map(|mm| (format(UnitSystem::Metric, mm as f64, 16), 1280 * mm));
    let imperial = [1i64, 2, 4, 8, 16, 32, 64]
        .map(|den| (format(UnitSystem::Imperial, 1.0, den as u32), 32_512 / den));
    let step = 1.0 / 1_280_000.0;
    for grid in GRIDS {
        for (f, quantum) in metric.into_iter().chain(imperial) {
            assert!((f.quantum() - quantum as f64 * step).abs() < 1e-15);
            let decided_by_snaps = |n: &i64| {
                let under = (quantum / 2 - grid.0 * n).rem_euclid(quantum) as f64 * step;
                (under - T_ON).abs() <= RES
            };
            let found = (0..quantum).any(|n| decided_by_snaps(&n));
            assert_eq!(found, position_can_show(grid, &f), "{grid:?} in {f:?}");
            // And the claim does fail there. A length that is no whole number of lattice steps is stored as the one
            // below or the one above, by position; for some lengths the two print differently, and both are met.
            if found {
                let differ = |n: &i64| {
                    let steps = grid.metres(*n) / RES;
                    f.quanta(steps.floor() * RES) != f.quanta(steps.ceil() * RES)
                };
                let n = (0..200_000).filter(decided_by_snaps).find(differ);
                let length = grid.metres(n.unwrap());
                let mut quanta: Vec<i64> = (0..4000)
                    .map(|i| f64::from(i) * 1.371_37 - 3000.0)
                    .map(|at| f.quanta(snap(at + length) - snap(at)))
                    .collect();
                quanta.sort_unstable();
                quanta.dedup();
                assert_eq!(quanta.len(), 2, "{length} m in {f:?}");
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    /// Half a quantum, plus the `T_ON` by which 13.7 lets a length just under a tie round up (13.10 allows the same).
    #[test]
    fn units_14_parse_of_format_is_within_half_a_quantum(x in -8192.0..8192.0f64, f in formats()) {
        let text = format_length(x, &only(f));
        let back = reads_back(&text, &f);
        prop_assert!((back - x).abs() <= f.quantum() / 2.0 + T_ON + 1e-11, "{x} m: {text}");
        // What was printed is a fixed point.
        prop_assert_eq!(format_length(back, &only(f)), text);
    }

    #[test]
    fn units_every_whole_quantum_reads_back_as_itself(n in -10_000_000i64..10_000_000, f in formats()) {
        prop_assert_eq!(f.quanta(reads_back(&f.print_quanta(n), &f)), n);
    }

    #[test]
    fn units_inches_never_reach_twelve(x in 0.0..100.0f64, bits in 0u32..=6) {
        let f = LengthFormat {
            system: UnitSystem::Imperial,
            metric_m: false,
            round_mm: 1.0,
            inch_den: 1 << bits,
            feet_zero: true,
        };
        let text = format_length(x, &only(f));
        if let Some((_, inches)) = text.split_once("'-") {
            let whole = inches.split([' ', '"']).next().unwrap();
            prop_assert!(whole.parse::<u32>().unwrap() < 12, "{}", text);
        }
    }

    #[test]
    fn units_a_negative_length_prints_as_the_positive_one_with_a_minus(x in 0.02..100.0f64, f in formats()) {
        prop_assert_eq!(format_length(-x, &only(f)), format!("-{}", format_length(x, &only(f))));
    }

    /// The same block at random positions prints the same dimension text: its two ends snap to the lattice on their own.
    /// True for every pair of a typed grid and a format but those `position_can_show` names.
    #[test]
    fn units_14_position_does_not_change_the_text(
        n in 1i64..200_000,
        at in -4000.0..4000.0f64,
        f in formats(),
    ) {
        for grid in GRIDS {
            let length = grid.metres(n);
            let placed = snap(at + length) - snap(at);
            if position_can_show(grid, &f) {
                // Then the two texts are still neighbours.
                prop_assert!((f.quanta(placed) - f.quanta(length)).abs() <= 1);
            } else {
                prop_assert_eq!(format_length(placed, &only(f)), format_length(length, &only(f)));
            }
        }
    }

    /// An `f64` printed with a unit, as the builder of 9.9 writes it, reads back as the nearest `f64` to that decimal:
    /// itself in metres. The oracle is the decimal reader of the standard library.
    #[test]
    fn units_2_2_an_f64_with_a_unit_reads_back(x in -8192.0..8192.0f64, scale in 0i32..8) {
        let x = x * 10f64.powi(-scale);
        for (unit, exponent) in [("m", ""), ("cm", "e-2"), ("mm", "e-3")] {
            let want: f64 = format!("{x}{exponent}").parse().unwrap();
            prop_assert_eq!(parse_length(&format!("{x}{unit}")).unwrap().metres(), want, "{}{}", x, unit);
        }
        for (unit, metres) in [("ft", 0.3048), ("in", 0.0254)] {
            let read = parse_length(&format!("{x}{unit}")).unwrap().metres();
            prop_assert!((read - x * metres).abs() <= 2.0 * f64::EPSILON * (x * metres).abs());
        }
    }

    /// The literal a printer writes is the literal that was stored, spelling and all, whatever its size.
    #[test]
    fn units_10_4_a_literal_reads_back_from_its_own_text(
        num in any::<i64>(), den in 1i64.., small in 0..64u32, coarse in 0..64u32, kind in 0..7usize,
    ) {
        let spelling = [
            Spelling::M, Spelling::Cm, Spelling::Mm, Spelling::Ft, Spelling::In, Spelling::FtIn, Spelling::Marks,
        ][kind];
        let l = LenLit::new(num.max(-i64::MAX) >> small, (den >> coarse).max(1), spelling);
        let text = length_text(&l);
        // Feet and inches of many digits each add up beyond an `i128`; the nearest literal comes back then.
        if matches!(spelling, Spelling::FtIn | Spelling::Marks) && l.den > 1 << 40 {
            let read = parse_length(&text);
            prop_assert!(read.is_ok_and(|r| (r.metres() - l.metres()).abs() <= 1e-15 * l.metres().abs() + 1e-18), "{}", text);
        } else if l.num == 0 {
            prop_assert_eq!(parse_length(&text).map(|r| r.num), Ok(0), "{}", text);
        } else {
            prop_assert_eq!(parse_length(&text), Ok(l), "{}", text);
        }
    }

    /// Whether a decimal is read does not depend on its digits.
    #[test]
    fn units_9_1_every_decimal_is_read(
        text in "[0-9]{1,6}\\.[0-9]{1,50}",
        unit in prop_oneof![Just("m"), Just("cm"), Just("mm"), Just("ft"), Just("in"), Just("'"), Just("\"")],
    ) {
        let per_unit = match unit {
            "m" => 1.0,
            "cm" => 0.01,
            "mm" => 0.001,
            "ft" | "'" => 0.3048,
            _ => 0.0254,
        };
        let want = text.parse::<f64>().unwrap() * per_unit;
        let read = parse_length(&format!("{text}{unit}"));
        prop_assert!(read.is_ok(), "{}{}", text, unit);
        let off = (read.unwrap().metres() - want).abs();
        prop_assert!(off <= 2.0 * f64::EPSILON * want + 1e-19, "{}{} is off by {:e}", text, unit, off);
    }

    #[test]
    fn units_14_whole_quotients_count_as_whole((a, ka, k) in typed()) {
        let (a, ka) = (parse_length(&a).unwrap().metres(), parse_length(&ka).unwrap().metres());
        // Typed as a multiple, and computed as one.
        for total in [ka, k as f64 * a] {
            let q = total / a;
            prop_assert_eq!((floor_int(q), ceil_int(q), round_int(q)), (k, k, k));
            prop_assert_eq!(mod_step(total, a), 0.0);
            for f in [floor_step, ceil_step, round_step] {
                prop_assert_eq!(f(total, a), k as f64 * a);
            }
        }
    }

    #[test]
    fn units_2_2_steps_bracket_the_value(x in -1000.0..1000.0f64, step in 0.001..10.0f64) {
        let slack = 1e-9 * (x / step).abs().max(1.0) * step + 1e-9;
        let (lo, near, hi) = (floor_step(x, step), round_step(x, step), ceil_step(x, step));
        prop_assert!(lo <= x + slack && x <= hi + slack);
        prop_assert!(hi - lo <= step + slack);
        prop_assert!((near - x).abs() <= step / 2.0 + slack);
        let rest = mod_step(x, step);
        prop_assert!((0.0..step).contains(&rest));
        prop_assert!(rest == 0.0 || (lo + rest - x).abs() <= slack);
    }

    /// Any text at all is read or refused; it never panics.
    #[test]
    fn units_parse_never_panics(text in "\\PC*", near in "[-0-9./ '\"mcftin′]{0,14}") {
        let _ = parse_length(&text);
        let _ = parse_length(&near);
    }

    #[test]
    fn units_format_never_panics(x in any::<f64>(), round_mm in any::<f64>(), inch_den in any::<u32>()) {
        for system in [UnitSystem::Metric, UnitSystem::Imperial] {
            let f = LengthFormat { system, metric_m: true, round_mm, inch_den, feet_zero: true };
            prop_assert!(!format_length(x, &only(f)).is_empty());
        }
    }
}
