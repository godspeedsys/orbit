//! Work package: foundation. Implements 7.2: the rule profiles and the rule registry.

use serde::{Deserialize, Serialize};

use crate::ids::Sym;
use crate::units::LenLit;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleDef {
    // "stair.riser.max", "irc", "stair"
    pub id: Sym,
    pub profile: Sym,
    pub class: Sym,
    /// facts the subject must have (12.1): ("shape", "spiral"), ("tag", "egress")
    pub when: Vec<(Sym, Sym)>,
    pub measure: Measure,
    pub cmp: Cmp,
    pub limit: LenLit,
    /// true: the checker measures it itself; false: attested by the core
    pub checked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cmp {
    AtMost,
    AtLeast,
}

/// each is a formula over the bundle's stair row or cells (12.3 R1)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Measure {
    RiserMax,
    RiserMin,
    RiserSpread,
    GoingMin,
    WalkGoingMin,
    StairWidth,
    FlightRise,
    LandingDepth,
    HandrailHeight,
    GuardHeight,
    Gap,
    FloorGuard,
    DoorClear,
}

fn rule(
    profile: &str,
    id: &str,
    when: &[(&str, &str)],
    measure: Measure,
    cmp: Cmp,
    limit: LenLit,
    checked: bool,
) -> RuleDef {
    let class = id.split('.').next().unwrap_or(id);
    RuleDef {
        id: id.into(),
        profile: profile.into(),
        class: class.into(),
        when: when
            .iter()
            .map(|(k, v)| (Sym::from(*k), Sym::from(*v)))
            .collect(),
        measure,
        cmp,
        limit,
        checked,
    }
}

/// The rule registry: the rows of 7.2 for the profiles `irc` and `ibc`. Profile `none` has no rows.
///
/// A rule applies when every fact in `when` holds, so a limit that is different on a spiral is written once for each of
/// the other shapes. `stair.headroom` is obligation L1 and not a measurement: see [`headroom`]. A spiral is not
/// permitted under `ibc`, which the stair kind reports; there is no row for it.
///
/// Two parts of the `irc` spiral row are open, for the owner of the specification to settle before spirals are built
/// (after I4). "All treads identical" is marked checked in 7.2, but no [`Measure`] can state it, so it has no row here
/// and nothing owes it yet. "Clear width" is written with [`Measure::StairWidth`], which is the extent of the tread and
/// stringer cells and not a clear width.
pub fn rule_registry() -> Vec<RuleDef> {
    use Cmp::*;
    use Measure::*;
    let inch = |n| LenLit::inches(n, 1);
    let mut rules = Vec::new();

    for shape in ["straight", "l", "u"] {
        let when = [("shape", shape)];
        rules.push(rule(
            "irc",
            "stair.riser.max",
            &when,
            RiserMax,
            AtMost,
            LenLit::inches(31, 4),
            true,
        ));
        rules.push(rule(
            "irc",
            "stair.going.min",
            &when,
            GoingMin,
            AtLeast,
            inch(10),
            true,
        ));
        rules.push(rule(
            "irc",
            "stair.width.min",
            &when,
            StairWidth,
            AtLeast,
            inch(36),
            true,
        ));
        rules.push(rule(
            "ibc",
            "stair.riser.max",
            &when,
            RiserMax,
            AtMost,
            inch(7),
            true,
        ));
        rules.push(rule(
            "ibc",
            "stair.going.min",
            &when,
            GoingMin,
            AtLeast,
            inch(11),
            true,
        ));
        rules.push(rule(
            "ibc",
            "stair.width.min",
            &when,
            StairWidth,
            AtLeast,
            inch(44),
            true,
        ));
    }
    let spiral = [("shape", "spiral")];
    rules.push(rule(
        "irc",
        "stair.riser.max",
        &spiral,
        RiserMax,
        AtMost,
        LenLit::inches(19, 2),
        true,
    ));
    rules.push(rule(
        "irc",
        "stair.walk.min",
        &spiral,
        WalkGoingMin,
        AtLeast,
        LenLit::inches(27, 4),
        true,
    ));
    rules.push(rule(
        "irc",
        "stair.width.min",
        &spiral,
        StairWidth,
        AtLeast,
        inch(26),
        true,
    ));

    rules.push(rule(
        "ibc",
        "stair.riser.min",
        &[],
        RiserMin,
        AtLeast,
        inch(4),
        true,
    ));
    for (profile, flight, landing, guard) in [
        ("irc", LenLit::feet_inches(12, 7), inch(36), inch(36)),
        ("ibc", LenLit::feet_inches(12, 0), inch(44), inch(42)),
    ] {
        rules.push(rule(
            profile,
            "stair.riser.even",
            &[],
            RiserSpread,
            AtMost,
            LenLit::inches(3, 8),
            true,
        ));
        rules.push(rule(
            profile,
            "stair.flight.max",
            &[],
            FlightRise,
            AtMost,
            flight,
            true,
        ));
        rules.push(rule(
            profile,
            "stair.landing.min",
            &[],
            LandingDepth,
            AtLeast,
            landing,
            true,
        ));
        rules.push(rule(
            profile,
            "stair.handrail.min",
            &[],
            HandrailHeight,
            AtLeast,
            inch(34),
            true,
        ));
        rules.push(rule(
            profile,
            "stair.handrail.max",
            &[],
            HandrailHeight,
            AtMost,
            inch(38),
            true,
        ));
        rules.push(rule(
            profile,
            "stair.guard.min",
            &[],
            GuardHeight,
            AtLeast,
            guard,
            true,
        ));
        rules.push(rule(
            profile,
            "stair.gap.max",
            &[],
            Gap,
            AtMost,
            inch(4),
            false,
        ));
        rules.push(rule(
            profile,
            "floor.guard",
            &[],
            FloorGuard,
            AtLeast,
            guard,
            false,
        ));
    }

    let hinged = ("motion", "hinged");
    rules.push(rule(
        "irc",
        "door.clear.min",
        &[("tag", "egress"), hinged],
        DoorClear,
        AtLeast,
        inch(32),
        true,
    ));
    rules.push(rule(
        "ibc",
        "door.clear.min",
        &[hinged],
        DoorClear,
        AtLeast,
        inch(32),
        true,
    ));
    rules
}

/// The `stair.headroom` row of 7.2, which L1 is proved at: 6 ft 8 in, and 6 ft 6 in on a spiral under `irc`. Under
/// `rules: none` the `irc` height applies.
pub fn headroom(profile: &str, shape: &str) -> LenLit {
    match (profile, shape) {
        ("ibc", _) => LenLit::feet_inches(6, 8),
        (_, "spiral") => LenLit::feet_inches(6, 6),
        _ => LenLit::feet_inches(6, 8),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(profile: &str, id: &str, facts: &[(&str, &str)]) -> Vec<f64> {
        let holds = |k: &str, v: &str| facts.contains(&(k, v));
        rule_registry()
            .iter()
            .filter(|r| {
                &*r.profile == profile && &*r.id == id && r.when.iter().all(|(k, v)| holds(k, v))
            })
            .map(|r| r.limit.metres())
            .collect()
    }

    #[test]
    fn one_limit_applies_to_each_stair() {
        assert_eq!(
            limits("irc", "stair.riser.max", &[("shape", "u")]),
            [0.19685]
        );
        assert_eq!(
            limits("irc", "stair.riser.max", &[("shape", "spiral")]),
            [0.2413]
        );
        assert_eq!(
            limits("ibc", "stair.riser.max", &[("shape", "straight")]),
            [0.1778]
        );
        assert_eq!(
            limits("irc", "stair.width.min", &[("shape", "straight")]),
            [0.9144]
        );
        assert_eq!(
            limits("irc", "stair.riser.min", &[("shape", "straight")]),
            [0.0; 0]
        );
        assert_eq!(
            limits("ibc", "stair.riser.min", &[("shape", "straight")]),
            [0.1016]
        );
        assert_eq!(
            limits("irc", "stair.flight.max", &[("shape", "l")]),
            [3.8354]
        );
        assert_eq!(headroom("irc", "straight").metres(), 2.032);
    }

    #[test]
    fn a_door_owes_its_clear_width_when_it_is_hinged() {
        assert_eq!(
            limits("irc", "door.clear.min", &[("motion", "hinged")]),
            [0.0; 0]
        );
        assert_eq!(
            limits(
                "irc",
                "door.clear.min",
                &[("motion", "hinged"), ("tag", "egress")]
            ),
            [0.8128]
        );
        assert_eq!(
            limits("ibc", "door.clear.min", &[("motion", "hinged")]),
            [0.8128]
        );
        assert_eq!(
            limits("ibc", "door.clear.min", &[("motion", "none")]),
            [0.0; 0]
        );
    }
}
