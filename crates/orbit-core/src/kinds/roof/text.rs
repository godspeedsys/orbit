//! Work package: Roof. Lengths in the messages of the roof solver, in the units of the document.
//!
//! A metric document reads metres with their unit (`message_metres`), an imperial one feet and inches as its primary
//! format prints them. The secondary format of a drawing is for drawings, and is left out.

use crate::num::V2;
use crate::units::{
    format_length, message_metres, LengthFormat, SlopeFormat, UnitPolicy, UnitSystem,
};

/// What a roof speaks when nobody says otherwise.
pub const METRIC: UnitPolicy = UnitPolicy {
    primary: LengthFormat {
        system: UnitSystem::Metric,
        metric_m: true,
        round_mm: 1.0,
        inch_den: 16,
        feet_zero: false,
    },
    secondary: None,
    slope: SlopeFormat::Ratio12,
};

/// A length or an elevation.
pub(super) fn say(metres: f64, units: &UnitPolicy) -> String {
    say_to(metres, 3, units)
}

/// The same with another number of places in a metric text. A length too small to be seen in inches is told in metres, and
/// so is what is no length at all.
pub(super) fn say_to(metres: f64, places: u32, units: &UnitPolicy) -> String {
    let lost = metres != 0.0 && units.primary.quanta(metres) == 0;
    if units.primary.system == UnitSystem::Metric || lost || !metres.is_finite() {
        return message_metres(metres, places);
    }
    let primary = UnitPolicy {
        secondary: None,
        ..*units
    };
    format_length(metres, &primary)
}

/// A plan point of the project.
pub(super) fn spot(q: V2, units: &UnitPolicy) -> String {
    match units.primary.system {
        UnitSystem::Metric => format!("({:.3}, {:.3})", q.x, q.y),
        UnitSystem::Imperial => format!("({}, {})", say(q.x, units), say(q.y, units)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FT: f64 = 0.3048;

    fn imperial(den: u32) -> UnitPolicy {
        UnitPolicy {
            primary: LengthFormat {
                system: UnitSystem::Imperial,
                inch_den: den,
                ..METRIC.primary
            },
            secondary: Some(METRIC.primary),
            slope: SlopeFormat::Ratio12,
        }
    }

    #[test]
    fn a_length_is_told_in_the_units_of_the_document() {
        for (metres, metric, feet) in [
            (18.0 * FT, "5.486 m", "18'-0\""),
            (0.1, "0.100 m", "3 15/16\""),
            (-2.5 * FT, "-0.762 m", "-2'-6\""),
            (0.0, "0.000 m", "0\""),
            // Less than half a sixteenth, and no length.
            (0.0005, "0.001 m", "0.001 m"),
            (f64::NAN, "NaN m", "NaN m"),
        ] {
            assert_eq!(say(metres, &METRIC), metric);
            assert_eq!(say(metres, &imperial(16)), feet);
        }
        assert_eq!(say_to(0.1, 1, &METRIC), "0.1 m");
        assert_eq!(say_to(0.1, 1, &imperial(4)), "4\"");
    }

    #[test]
    fn a_place_in_a_plan() {
        let q = V2::new(6.0 * FT, -0.5 * FT);
        assert_eq!(spot(q, &METRIC), "(1.829, -0.152)");
        assert_eq!(spot(q, &imperial(16)), "(6'-0\", -6\")");
    }
}
