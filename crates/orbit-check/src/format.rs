//! Work package: Verification. Implements the checker's own formatter of 13.9, for D1 (13.10).
//!
//! It is written from 13.9 alone and never calls the formatter of `orbit-base::units`, which prints what it checks. All
//! the arithmetic after the one rounding is on whole quanta.
#![cfg_attr(not(test), allow(dead_code))] // D1 is its only caller, and is not written yet.

use orbit_base::num::T_ON;
use orbit_base::units::{LengthFormat, SlopeFormat, UnitPolicy, UnitSystem};

const INCH: f64 = 0.0254;
const SQUARE_FOOT: f64 = 0.3048 * 0.3048;

/// The quantum of a format in metres: its metric rounding, or one part of an inch.
pub fn quantum(f: &LengthFormat) -> f64 {
    match f.system {
        UnitSystem::Metric => f.round_mm / 1000.0,
        UnitSystem::Imperial => INCH / f64::from(f.inch_den.max(1)),
    }
}

/// `N = floor((|L| + T_ON) / q + 1/2)` with the sign of `L` (13.7).
pub fn quanta(metres: f64, f: &LengthFormat) -> i64 {
    let n = ((metres.abs() + T_ON) / quantum(f) + 0.5).floor() as i64;
    if metres < 0.0 {
        -n
    } else {
        n
    }
}

/// A whole number of thousandths, as a decimal with three places.
fn thousandths(n: u64) -> String {
    format!("{}.{:03}", n / 1000, n % 1000)
}

/// Whole millimetres in `n` metric quanta.
fn millimetres(n: u64, f: &LengthFormat) -> u64 {
    (n as f64 * f.round_mm).round() as u64
}

/// Feet and inches without a sign. `feet`: print the feet even when there are none.
fn feet_inches(n: u64, f: &LengthFormat, feet: bool) -> String {
    let den = u64::from(f.inch_den.max(1));
    let (ft, rest) = (n / (12 * den), n % (12 * den));
    let (inches, mut top) = (rest / den, rest % den);
    let mut bottom = den;
    // The denominator is a power of two (13.9), so halving reduces the fraction fully.
    while top != 0 && top % 2 == 0 && bottom % 2 == 0 {
        top /= 2;
        bottom /= 2;
    }
    let fraction = if top == 0 {
        String::new()
    } else {
        format!("{top}/{bottom}")
    };
    let with_feet = feet || ft > 0;
    let inches = match (with_feet || inches > 0 || top == 0, fraction.is_empty()) {
        (true, true) => format!("{inches}\""),
        (true, false) => format!("{inches} {fraction}\""),
        (false, _) => format!("{fraction}\""),
    };
    if with_feet {
        format!("{ft}'-{inches}")
    } else {
        inches
    }
}

/// The text of a whole number of quanta.
pub fn print(n: i64, f: &LengthFormat) -> String {
    let size = n.unsigned_abs();
    let text = match f.system {
        UnitSystem::Metric if f.metric_m => thousandths(millimetres(size, f)),
        UnitSystem::Metric => millimetres(size, f).to_string(),
        // Zero is `0"` (13.9), whatever `feet_zero` says.
        UnitSystem::Imperial => feet_inches(size, f, f.feet_zero && size > 0),
    };
    if n < 0 {
        format!("-{text}")
    } else {
        text
    }
}

fn dual(units: &UnitPolicy, one: impl Fn(&LengthFormat) -> String) -> String {
    match &units.secondary {
        Some(second) => format!("{} [{}]", one(&units.primary), one(second)),
        None => one(&units.primary),
    }
}

pub fn length(metres: f64, units: &UnitPolicy) -> String {
    dual(units, |f| print(quanta(metres, f), f))
}

pub fn elevation(metres: f64, units: &UnitPolicy) -> String {
    dual(units, |f| {
        let n = quanta(metres, f);
        let size = n.unsigned_abs();
        let sign = match (n.signum(), f.system) {
            (1, _) => "+",
            (-1, _) => "-",
            (_, UnitSystem::Metric) => "±",
            (_, UnitSystem::Imperial) => "",
        };
        match f.system {
            UnitSystem::Metric => format!("{sign}{}", thousandths(millimetres(size, f))),
            UnitSystem::Imperial => format!("{sign}{}", feet_inches(size, f, true)),
        }
    })
}

/// A decimal with a fixed number of places, rounded half up on the magnitude. The allowance keeps a value that is a tie
/// in exact arithmetic from falling to the lower side by the last bit of its quotient.
fn decimal(value: f64, places: u32) -> String {
    let unit = 10u64.pow(places);
    let n = (value.abs() * unit as f64 + 0.5 + 1.0e-9).floor() as u64;
    let sign = if value < 0.0 && n > 0 { "-" } else { "" };
    if places == 0 {
        return format!("{sign}{n}");
    }
    let width = places as usize;
    format!("{sign}{}.{:0width$}", n / unit, n % unit)
}

/// The same without trailing zeros.
fn shortest(value: f64, places: u32) -> String {
    let text = decimal(value, places);
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').into()
    } else {
        text
    }
}

/// Square metres with two decimals or square feet with one.
pub fn area(square_metres: f64, units: &UnitPolicy) -> String {
    dual(units, |f| match f.system {
        UnitSystem::Metric => decimal(square_metres, 2),
        UnitSystem::Imperial => decimal(square_metres / SQUARE_FOOT, 1),
    })
}

pub fn slope(rise_over_run: f64, units: &UnitPolicy) -> String {
    match units.slope {
        SlopeFormat::Ratio12 => format!("{}:12", shortest(12.0 * rise_over_run, 2)),
        SlopeFormat::Degrees => format!("{}°", decimal(libm::atan(rise_over_run).to_degrees(), 1)),
        SlopeFormat::Percent => format!("{}%", shortest(100.0 * rise_over_run, 1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn metric(round_mm: f64, metric_m: bool) -> LengthFormat {
        LengthFormat {
            system: UnitSystem::Metric,
            metric_m,
            round_mm,
            inch_den: 16,
            feet_zero: true,
        }
    }

    fn imperial(inch_den: u32, feet_zero: bool) -> LengthFormat {
        LengthFormat {
            system: UnitSystem::Imperial,
            inch_den,
            feet_zero,
            ..metric(1.0, false)
        }
    }

    fn only(primary: LengthFormat) -> UnitPolicy {
        UnitPolicy {
            primary,
            secondary: None,
            slope: SlopeFormat::Ratio12,
        }
    }

    #[test]
    fn the_checked_values_of_13_9() {
        for (metres, zero, text) in [
            (3.81, true, "12'-6\""),
            (0.9, true, "2'-11 7/16\""),
            (12.345, true, "40'-6\""),
            (3.6703, true, "12'-0 1/2\""),
            (0.0127, true, "0'-0 1/2\""),
            (0.0127, false, "1/2\""),
            (0.3046, true, "1'-0\""),
            (0.3048 * 12.0, true, "12'-0\""),
            (0.1524, true, "0'-6\""),
            (0.1524, false, "6\""),
            (0.1651, false, "6 1/2\""),
            (0.0, true, "0\""),
            (0.0, false, "0\""),
            (-3.8227, true, "-12'-6 1/2\""),
            (-0.0127, false, "-1/2\""),
            (0.3175, false, "1'-0 1/2\""),
        ] {
            assert_eq!(length(metres, &only(imperial(16, zero))), text, "{metres}");
        }
    }

    #[test]
    fn imperial_fractions_are_reduced() {
        for (parts, text) in [
            (1, "0'-0 1/64\""),
            (2, "0'-0 1/32\""),
            (48, "0'-0 3/4\""),
            (63, "0'-0 63/64\""),
            (64, "0'-1\""),
            (12 * 64 + 8, "1'-0 1/8\""),
        ] {
            assert_eq!(print(parts, &imperial(64, true)), text);
        }
    }

    #[test]
    fn metric_lengths() {
        for (metres, mm, m) in [
            (3.81, "3810", "3.810"),
            (0.0005, "1", "0.001"),
            (0.0004, "0", "0.000"),
            (-1.25, "-1250", "-1.250"),
            (12.0, "12000", "12.000"),
        ] {
            assert_eq!(length(metres, &only(metric(1.0, false))), mm);
            assert_eq!(length(metres, &only(metric(1.0, true))), m);
        }
        for (q, text) in [(1.0, "2933"), (5.0, "2935"), (10.0, "2930")] {
            assert_eq!(length(2.933, &only(metric(q, false))), text);
        }
        // A tie goes up, also when the snap has moved it down by a lattice step or two.
        assert_eq!(length(2.9325 - 2.0e-6, &only(metric(5.0, false))), "2935");
        assert_eq!(length(2.9325 - 2.0e-6, &only(metric(1.0, false))), "2933");
        assert_eq!(length(2.9325 - 4.0e-6, &only(metric(1.0, false))), "2932");
    }

    #[test]
    fn elevations_areas_slopes_and_dual() {
        let (m, i) = (only(metric(1.0, false)), only(imperial(16, false)));
        for (metres, a, b) in [
            (2.7, "+2.700", "+8'-10 5/16\""),
            (0.0, "±0.000", "0'-0\""),
            (-0.15, "-0.150", "-0'-5 7/8\""),
            (2.8956, "+2.896", "+9'-6\""),
            (0.0001, "±0.000", "0'-0\""),
        ] {
            assert_eq!(
                (elevation(metres, &m), elevation(metres, &i)),
                (a.into(), b.into())
            );
        }
        assert_eq!(area(12.345, &m), "12.35");
        assert_eq!(area(12.0, &m), "12.00");
        assert_eq!(area(100.0 * SQUARE_FOOT, &i), "100.0");
        assert_eq!(area(0.25 * SQUARE_FOOT, &i), "0.3");
        let both = UnitPolicy {
            secondary: Some(metric(1.0, false)),
            ..only(imperial(16, true))
        };
        assert_eq!(length(3.81, &both), "12'-6\" [3810]");
        let slopes = |s: SlopeFormat, v: f64| slope(v, &UnitPolicy { slope: s, ..m });
        assert_eq!(slopes(SlopeFormat::Ratio12, 0.75), "9:12");
        assert_eq!(slopes(SlopeFormat::Ratio12, 8.5 / 12.0), "8.5:12");
        assert_eq!(slopes(SlopeFormat::Degrees, 0.75), "36.9°");
        assert_eq!(slopes(SlopeFormat::Degrees, 1.0), "45.0°");
        assert_eq!(slopes(SlopeFormat::Percent, 0.02), "2%");
        assert_eq!(slopes(SlopeFormat::Percent, 0.0125), "1.3%");
    }

    /// Reads an imperial text back into parts of an inch.
    fn read(text: &str, den: i64) -> i64 {
        let (sign, text) = match text.strip_prefix('-') {
            Some(rest) => (-1, rest),
            None => (1, text),
        };
        let (feet, rest) = text.split_once("'-").unwrap_or(("0", text));
        let mut n = feet.parse::<i64>().unwrap() * 12 * den;
        for word in rest.trim_end_matches('"').split(' ') {
            n += match word.split_once('/') {
                Some((a, b)) => a.parse::<i64>().unwrap() * den / b.parse::<i64>().unwrap(),
                None => word.parse::<i64>().unwrap() * den,
            };
        }
        sign * n
    }

    proptest! {
        #[test]
        fn a_text_is_its_number(n in -200_000i64..200_000, power in 0u32..7, zero in any::<bool>()) {
            let f = imperial(1 << power, zero);
            let text = print(n, &f);
            prop_assert_eq!(read(&text, 1 << power), n, "{}", text);
            prop_assert!(!text.contains("'-1/") && !text.contains(" 0/"));
        }

        /// 13.10: a value is within half a quantum of what is printed for it, but for the allowance.
        #[test]
        fn a_number_is_near_its_length(metres in -500.0..500.0f64, power in 0u32..7, q in prop::sample::select(vec![1.0, 5.0, 10.0])) {
            for f in [imperial(1 << power, true), metric(q, false)] {
                let off = (quanta(metres, &f) as f64 * quantum(&f) - metres).abs();
                prop_assert!(off <= quantum(&f) / 2.0 + T_ON + 1e-9);
            }
        }
    }
}
