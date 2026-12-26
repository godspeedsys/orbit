//! The riser and going solver of 7.3 and the fitting of 7.6, against the cases of 7.10, the sweeps of 7.3 and 14, and
//! the figures 9.6 to 9.8 state about their stairs. What a case says about solids is tested where they are built.

use orbit_core::diag::{codes, Severity};
use orbit_core::kinds::stair::solve::*;
use orbit_core::num::{to_lattice, Rect2, RES, TOL, V2};
use orbit_core::rules::{rule_registry, Cmp, Measure};
use orbit_core::units::{parse_length, LengthFormat, UnitPolicy, UnitSystem};
use proptest::prelude::*;

const NOSING: f64 = 0.025;

fn profile(name: &str, shape: Shape) -> Profile {
    Profile::from_rules(&rule_registry(), name, shape).unwrap()
}

fn solve_as(name: &str, spec: &StairSpec) -> Result<Solved, Refusal> {
    solve(spec, &profile(name, spec.shape))
}

fn solved(name: &str, spec: &StairSpec) -> Solution {
    solve_as(name, spec)
        .unwrap_or_else(|r| panic!("{r:?}"))
        .solution
}

fn rise(h: f64) -> StairSpec {
    StairSpec::new(0.0, h)
}

fn shaped(shape: Shape, h: f64) -> StairSpec {
    StairSpec { shape, ..rise(h) }
}

fn space(width: f64, depth: f64) -> Option<Region> {
    Some(Region {
        width,
        depth,
        room: false,
    })
}

fn room(width: f64, depth: f64) -> Option<Region> {
    Some(Region {
        width,
        depth,
        room: true,
    })
}

/// To a tenth of a millimetre, as the specification prints.
#[track_caller]
fn near(got: f64, want: f64) {
    assert!((got - want).abs() < 0.00006, "{got} is not {want}");
}

/// To a millimetre.
#[track_caller]
fn near_mm(got: f64, want: f64) {
    assert!((got - want).abs() <= 0.00051, "{got} is not {want}");
}

/// Checks a solution from its elevations and flights alone, against the registry itself: the rules, the exact rise, and
/// that the parts of the stair join up. Returns the rules it breaks.
fn verify(name: &str, spec: &StairSpec, s: &Solution) -> Vec<String> {
    // The rise, exactly on the lattice.
    let (low, high) = (spec.from.min(spec.to), spec.from.max(spec.to));
    let z: Vec<i64> = s.elevations.iter().map(|z| to_lattice(*z)).collect();
    assert!(s
        .elevations
        .iter()
        .zip(&z)
        .all(|(e, k)| *e == *k as f64 * RES));
    assert_eq!(z.len(), s.risers as usize + 1);
    assert_eq!(z[0], to_lattice(low));
    assert_eq!(z[z.len() - 1], to_lattice(high));
    assert_eq!(
        to_lattice(f64::from(s.risers) * s.riser),
        to_lattice(high - low)
    );
    let steps: Vec<i64> = z.windows(2).map(|w| w[1] - w[0]).collect();
    let (least, most) = (*steps.iter().min().unwrap(), *steps.iter().max().unwrap());
    assert!(most - least <= 2);

    // The flights share out the risers and join at the landing.
    assert_eq!(s.flights.iter().map(|f| f.risers).sum::<u32>(), s.risers);
    let mut from = 0;
    for f in &s.flights {
        assert!(f.risers >= 2);
        assert_eq!(f.first, from);
        assert_eq!(f.treads(), (from + 1, f.risers - 1));
        assert!((f.run - f64::from(f.risers - 1) * s.going).abs() < 1e-12);
        assert_eq!(f.dir.length(), 1.0);
        from += f.risers;
    }
    let w = s.width;
    let extent = s.extent();
    match (s.shape, s.landing) {
        (Shape::Straight, None) => {
            near(extent.size().x, w);
            near(extent.size().y, s.plan_length);
        }
        (Shape::L, Some(l)) => {
            assert_eq!(l.surface, s.flights[0].risers);
            near(l.rect.size().x, w);
            near(l.rect.size().y, w);
            joins(&l.rect, s, w);
        }
        (Shape::U, Some(l)) => {
            assert_eq!(l.surface, s.flights[0].risers);
            near(l.rect.size().x, 2.0 * w + s.gap);
            near(l.rect.size().y, w);
            near(extent.size().y, s.plan_length);
            joins(&l.rect, s, w);
        }
        other => panic!("{other:?}"),
    }

    // The room it was given.
    if let Some(max) = spec.max_run {
        assert!(s.plan_length <= max + TOL);
    }
    assert_eq!(s.fit.is_some(), spec.within.is_some());
    if let (Some(r), Some(fit)) = (spec.within, s.fit) {
        let (a, b) = (fit.foot + extent.min, fit.foot + extent.max);
        assert!(a.x >= -TOL && b.x <= r.width + TOL, "{a:?} {b:?} in {r:?}");
        // The first tread's nosing is in front of the first riser, and it is part of the stair.
        assert!(fit.foot.y - s.nosing >= -TOL, "{fit:?}");
        assert!(a.y >= -TOL && b.y <= r.depth + TOL, "{a:?} {b:?} in {r:?}");
        near(b.y, r.depth);
        if r.room {
            assert!(fit.foot.y - s.nosing >= s.approach - TOL);
        }
    }

    // The rules.
    let owed = rule_registry().into_iter().filter(|r| {
        &*r.profile == name
            && r.when
                .iter()
                .all(|(k, v)| &**k == "shape" && &**v == s.shape.word())
    });
    let tallest = s
        .flights
        .iter()
        .map(|f| z[(f.first + f.risers) as usize] - z[f.first as usize])
        .max()
        .unwrap() as f64
        * RES;
    owed.filter_map(|r| {
        let got = match r.measure {
            Measure::RiserMax => most as f64 * RES,
            Measure::RiserMin => least as f64 * RES,
            Measure::RiserSpread => (most - least) as f64 * RES,
            Measure::GoingMin => s.going,
            Measure::StairWidth => w,
            Measure::FlightRise => tallest,
            Measure::LandingDepth if s.landing.is_some() => w,
            _ => return None,
        };
        let limit = r.limit.metres();
        let holds = match r.cmp {
            Cmp::AtMost => got <= limit + TOL,
            Cmp::AtLeast => got >= limit - TOL,
        };
        (!holds).then(|| r.id.to_string())
    })
    .collect()
}

/// Flight 1 arrives on an edge of the landing and flight 2 departs from one, each over its whole width.
fn joins(landing: &Rect2, s: &Solution, w: f64) {
    let on_edge = |p: V2| {
        let inside = p.x >= landing.min.x - 1e-9
            && p.x <= landing.max.x + 1e-9
            && p.y >= landing.min.y - 1e-9
            && p.y <= landing.max.y + 1e-9;
        let edge = [
            p.x - landing.min.x,
            p.x - landing.max.x,
            p.y - landing.min.y,
            p.y - landing.max.y,
        ];
        inside && edge.iter().any(|d| d.abs() < 1e-9)
    };
    let (a, b) = (&s.flights[0], &s.flights[1]);
    for side in [-w / 2.0, w / 2.0] {
        assert!(on_edge(a.at(a.run, side)));
        assert!(on_edge(b.at(0.0, side)));
        // Both flights lie outside the landing.
        assert!(a.at(a.run - 0.01, side).y < landing.min.y);
    }
    let into = b.at(0.01, 0.0);
    assert!(!on_edge(into));
    assert!(
        into.x < landing.min.x || into.x > landing.max.x || into.y < landing.min.y,
        "flight 2 runs over the landing"
    );
}

// ---- 7.10 ----

#[test]
fn stair_7_10_case_01_model_a() {
    // 9.6: `stair up from ground to loft`, 0 to 2.7 m, irc, metric.
    let spec = rise(2.7);
    let s = solved("irc", &spec);
    assert_eq!(s.risers, 15);
    near(s.riser, 0.180);
    near(s.going, 0.270);
    near(s.run, 3.78);
    assert_eq!(s.plan_length, s.run);
    assert_eq!(s.width, 1.0);
    near(s.clear_width, 0.880);
    assert!(s.comfortable && s.warning().is_none());
    assert_eq!(verify("irc", &spec, &s), [""; 0]);

    // Under the 250 mm loft floor.
    let f = &s.flights[0];
    let p = profile("irc", Shape::Straight);
    let start = s.pitch(f).unwrap().reaches(2.7 - 0.25 - p.headroom);
    near(start, 0.332);
    near(f.run - start, 3.448);
    // Where the zone reaches the underside its top is there, by the definition of the pitch plane.
    near(s.pitch(f).unwrap().at(start) + p.headroom, 2.45);
    // Tread 14 is 180 mm below the floor's top.
    near(2.7 - s.elevation(14).unwrap(), 0.180);
    assert_eq!(f.treads(), (1, 14));
    // The zone's top at the arrival edge.
    let top = s.pitch(f).unwrap().at(f.run) + p.headroom;
    near_mm(top, 4.749);
    // Against the north wall the underside is at 3.795 m: 1.095 m above the loft.
    near(3.795 - 2.7, 1.095);
    assert!(top < 5.52 && top > 3.795);
}

#[test]
fn stair_7_10_case_02_rise_sweep_irc() {
    for h in 300..=6000 {
        let spec = rise(f64::from(h) / 1000.0);
        match solve_as("irc", &spec) {
            Ok(s) => {
                assert!(h <= 3835, "{h}");
                assert!(s.solution.comfortable, "{h}");
                assert_eq!(verify("irc", &spec, &s.solution), [""; 0], "{h}");
                assert_eq!(s.solution.breaches(&profile("irc", spec.shape)), []);
            }
            Err(r) => {
                assert!(h > 3835, "{h}: {r:?}");
                assert_eq!(r.code, codes::E_STAIR_NOFIT);
                assert!(matches!(r.cause, Cause::FlightRise { .. }));
            }
        }
    }
}

#[test]
fn stair_7_10_case_02_rise_sweep_ibc() {
    for h in 300..=6000 {
        let spec = rise(f64::from(h) / 1000.0);
        match solve_as("ibc", &spec) {
            Ok(s) => {
                assert!(h <= 3657, "{h}");
                let uncomfortable = (356..=367).contains(&h);
                assert_eq!(s.solution.comfortable, !uncomfortable, "{h}");
                let warning = s.solution.warning();
                assert_eq!(warning.is_some(), uncomfortable);
                if let Some(d) = warning {
                    assert_eq!(d.code, codes::W_STAIR_COMFORT);
                    assert_eq!(d.severity, Severity::Warning);
                }
                assert_eq!(verify("ibc", &spec, &s.solution), [""; 0], "{h}");
            }
            Err(r) => {
                assert!(h > 3657, "{h}: {r:?}");
                assert!(matches!(r.cause, Cause::FlightRise { .. }));
            }
        }
    }
}

#[test]
fn rise_sweep_with_a_landing() {
    for (name, two_flights) in [("irc", 7670), ("ibc", 7315)] {
        for shape in [Shape::L, Shape::U] {
            for h in 300..=6000 {
                let spec = shaped(shape, f64::from(h) / 1000.0);
                match solve_as(name, &spec) {
                    Ok(s) => {
                        assert!(h >= 407, "{h}");
                        assert_eq!(verify(name, &spec, &s.solution), [""; 0], "{h}");
                        let first = s.solution.flights[0].risers;
                        assert_eq!(first, s.solution.risers.div_ceil(2));
                    }
                    Err(r) => {
                        assert!(h < 407, "{name} {h}: {r:?}");
                        assert_eq!(r.code, codes::E_STAIR_SHORT);
                    }
                }
            }
            // An odd count puts more than half of the rise in flight 1, so the limit is met a little below twice it.
            let tall = shaped(shape, f64::from(two_flights + 1) / 1000.0);
            assert!(matches!(
                solve_as(name, &tall).unwrap_err().cause,
                Cause::FlightRise { .. }
            ));
        }
    }
}

#[test]
fn the_naive_rule_fails_where_7_3_says_it_does() {
    // "Fewest risers, then clamp the going": out of the comfort band from 387 to 393 mm.
    let p = profile("irc", Shape::Straight);
    let failing: Vec<i32> = (300..=400)
        .filter(|h| {
            let h = f64::from(*h) / 1000.0;
            let r = h / (h / p.riser_max).ceil().max(2.0);
            let g = (COMFORT_TARGET - 2.0 * r).clamp(p.going_min, GOING_CAP);
            2.0 * r + g > COMFORT_BAND.1 + 1e-9
        })
        .collect();
    assert_eq!(failing, (387..=393).collect::<Vec<i32>>());
    assert_eq!(solved("irc", &rise(0.386)).risers, 2);
    assert_eq!(solved("irc", &rise(0.387)).risers, 3);
}

#[test]
fn stair_7_10_case_04_u_fitted() {
    // 9.7: `stair hall from first to second within rect(7ft, 10ft) facing north { shape: u, turn: left }`.
    let ft = 0.3048;
    let spec = StairSpec {
        module: UnitSystem::Imperial,
        within: space(7.0 * ft, 10.0 * ft),
        ..shaped(Shape::U, 9.5 * ft)
    };
    let s = solved("irc", &spec);
    assert_eq!(s.risers, 16);
    assert!((s.riser - 7.125 * 0.0254).abs() < 1e-12);
    near(s.going, 0.26805);
    near_mm(s.width, 1.017);
    assert_eq!(s.flights.len(), 2);
    for f in &s.flights {
        assert_eq!((f.risers, f.treads().1), (8, 7));
        near_mm(f.run, 1.876);
    }
    near_mm(10.0 * ft - s.width, 2.031);
    let fit = s.fit.unwrap();
    near_mm(fit.slack, 0.155);
    // The first riser, and with equal flights the arrival edge, stand in by the slack.
    near_mm(fit.foot.y, 0.155);
    let (a, b) = s.arrival().unwrap();
    near_mm(fit.foot.y + a.y, 0.155);
    // The eighth riser goes up to the landing and the ninth up from it.
    let l = s.landing.unwrap();
    assert_eq!(l.surface, 8);
    near(s.elevation(8).unwrap(), 9.5 * ft / 2.0);
    // Turning left, flight 1 climbs in the right-hand lane and flight 2 comes back in the left-hand one.
    near(fit.foot.x, 7.0 * ft - s.width / 2.0);
    near(fit.foot.x + (a.x + b.x) / 2.0, s.width / 2.0);
    assert_eq!(verify("irc", &spec, &s), [""; 0]);
}

#[test]
fn stair_7_10_case_05_u_that_cannot_fit() {
    let spec = StairSpec {
        within: space(2.4, 2.2),
        ..shaped(Shape::U, 2.7)
    };
    let r = solve_as("irc", &spec).unwrap_err();
    assert_eq!(r.code, codes::E_STAIR_NOFIT);
    let Cause::Length {
        needed,
        landing,
        approach,
        available,
        ..
    } = r.cause
    else {
        panic!("{r:?}")
    };
    // 14 risers, seven a flight.
    near(needed, 6.0 * 0.254);
    near(landing, 1.15);
    assert_eq!((approach, available), (0.0, 2.2));
    let d = r.into_diag();
    assert_eq!(d.severity, Severity::Error);
    assert!(
        d.message.contains("flight length of 1.53 m"),
        "{}",
        d.message
    );
    assert!(d.message.contains("2.20 m available"), "{}", d.message);
    // The length that would do is one of the options, and it does: 1.524 + 1.15 m and the 25 mm nosing.
    assert!(
        d.message.contains("a longer space, 2.70 m at least"),
        "{}",
        d.message
    );
    let longer = StairSpec {
        within: space(2.4, 2.70),
        ..spec
    };
    assert!(solve_as("irc", &longer).is_ok());
}

#[test]
fn stair_7_10_case_06_l() {
    let right = StairSpec {
        turn: Turn::Right,
        ..shaped(Shape::L, 2.7)
    };
    let s = solved("irc", &right);
    assert_eq!(
        (s.risers, s.flights[0].risers, s.flights[1].risers),
        (15, 8, 7)
    );
    let l = s.landing.unwrap().rect;
    near(l.min.y, 7.0 * 0.27);
    near(l.size().x, 1.0);
    near(l.size().y, 1.0);
    // Riser 9 rises from the landing's edge on the side of the turn.
    assert_eq!(s.flights[1].dir, V2::new(1.0, 0.0));
    near(s.flights[1].origin.x, 0.5);
    near(s.flights[1].origin.y, 7.0 * 0.27 + 0.5);
    near(s.run, 13.0 * 0.27);
    near(s.plan_length, 7.0 * 0.27 + 1.0);
    assert_eq!(verify("irc", &right, &s), [""; 0]);

    // The mirror image is the stair that turns left.
    let left = solved(
        "irc",
        &StairSpec {
            turn: Turn::Left,
            ..right
        },
    );
    let mirror = |p: V2| V2::new(-p.x, p.y);
    for (a, b) in s.flights.iter().zip(&left.flights) {
        assert_eq!((mirror(a.origin), mirror(a.dir)), (b.origin, b.dir));
        assert_eq!((a.first, a.risers, a.run), (b.first, b.risers, b.run));
    }
    let m = left.landing.unwrap().rect;
    assert_eq!((-l.max.x, -l.min.x), (m.min.x, m.max.x));
    assert_eq!((l.min.y, l.max.y), (m.min.y, m.max.y));
    assert_eq!(s.elevations, left.elevations);
}

#[test]
fn stair_7_10_case_08_model_c_hung() {
    // 9.8: from the plinth's top, 90 cm above a bed 50 cm below the stream at -4.2 m, to the living level.
    let from = -4.2 - 0.5 + 0.9;
    let spec = StairSpec {
        width: Some(1.1),
        ..StairSpec::new(from, 0.0)
    };
    let s = solved("none", &spec);
    near(s.rise, 3.8);
    assert_eq!(s.risers, 21);
    near_mm(s.riser, 0.181);
    near(s.going, 0.2681);
    let p = profile("none", Shape::Straight);
    near_mm(p.auto_tread_thickness(s.riser, true), 0.081);
    // `rules: none` owes nothing, and the numbers are those of irc.
    assert_eq!(s.breaches(&p), []);
    assert_eq!(verify("irc", &spec, &s), [""; 0]);

    // The hatch in the 400 mm tray is 3.63 m long.
    let f = &s.flights[0];
    let start = s.pitch(f).unwrap().reaches(-0.4 - p.headroom);
    let hatch = f.run - start;
    assert!((hatch - 3.63).abs() < 0.005, "{hatch}");
    // Pinned at its top at (6.6, 6) facing north, it ends 0.82 m short of the sill wall, whose inner face is at 1.55 m,
    // and its top approach stops 0.3 m short of the core, whose near face is at 7.4 m.
    let foot = s.origin_for(Pin::Top, V2::new(6.6, 6.0), V2::new(0.0, 1.0));
    near(foot.x, 6.6);
    near(foot.y, 6.0 - 20.0 * s.going);
    assert!((foot.y + start - 1.55 - 0.82).abs() < 0.005);
    near(s.approach, 1.1);
    near(7.4 - (6.0 + s.approach), 0.3);
    // The plinth, 1.2 m behind the foot, carries the whole bottom approach.
    assert!(NOSING + s.approach <= 1.2);
}

#[test]
fn stair_7_10_case_11_top_pin() {
    let at = V2::new(5.0, 2.0);
    let c = 0.5_f64.sqrt();
    for facing in [V2::new(0.0, 1.0), V2::new(1.0, 0.0), V2::new(-c, c)] {
        for shape in Shape::ALL {
            let mut foot = Vec::new();
            for h in [2.7, 3.0] {
                let s = solved("irc", &shaped(shape, h));
                let origin = s.origin_for(Pin::Top, at, facing);
                // The arrival edge's centre, from the foot along the stair's own axes.
                let (a, b) = s.arrival().unwrap();
                let own = (a + b) * 0.5;
                let there = origin - facing.perp() * own.x + facing * own.y;
                assert!((there - at).length() < 1e-12);
                assert_eq!(s.origin_for(Pin::Foot, at, facing), at);
                foot.push(origin);
            }
            // On a U it moves only by what one going grew.
            let least = if shape == Shape::U { 0.007 } else { 0.1 };
            assert!((foot[0] - foot[1]).length() > least);
        }
    }
    let s = solved("irc", &rise(3.0));
    assert_eq!(s.risers, 17);
    near(s.riser, 0.17647);
    near(s.going, 0.27706);
}

#[test]
fn stair_7_10_case_13_width() {
    let irc = profile("irc", Shape::Straight);
    let breach = |w: f64| {
        let spec = StairSpec {
            width: Some(w),
            ..rise(2.7)
        };
        let s = solved("irc", &spec);
        assert_eq!(s.width, w);
        let broken: Vec<String> = s.breaches(&irc).iter().map(|b| b.rule.into()).collect();
        assert_eq!(broken, verify("irc", &spec, &s));
        s.breaches(&irc)
    };
    let narrow = breach(0.9);
    assert_eq!(narrow.len(), 1);
    assert_eq!(narrow[0].rule, "stair.width.min");
    assert_eq!((narrow[0].measured, narrow[0].limit), (0.9, 0.9144));
    // 36 in passes however it was reached.
    assert_eq!(breach(36.0 * 0.0254), []);
    assert_eq!(breach(3.0 * 0.3048), []);

    for (rules, module, width) in [
        ("irc", UnitSystem::Metric, 1.0),
        ("irc", UnitSystem::Imperial, 0.9144),
        ("none", UnitSystem::Metric, 1.0),
        ("ibc", UnitSystem::Metric, 1.1176),
        ("ibc", UnitSystem::Imperial, 1.1176),
    ] {
        let s = solved(
            rules,
            &StairSpec {
                module,
                ..rise(2.7)
            },
        );
        near(s.width, width);
        near(s.approach, width);
    }
}

#[test]
fn stair_7_10_case_15_flight_rise() {
    let spec = StairSpec {
        riser_count: Some(23),
        ..rise(4.1)
    };
    let s = solved("irc", &spec);
    assert_eq!(s.risers, 23);
    let b = s.breaches(&profile("irc", Shape::Straight));
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].rule, "stair.flight.max");
    near(b[0].measured, 4.1);
    near_mm(b[0].limit, 3.835);
    assert_eq!(verify("irc", &spec, &s), ["stair.flight.max"]);
    // Not forced, it is refused, and the options are the shapes with a landing.
    let r = solve_as("irc", &rise(4.1)).unwrap_err();
    assert_eq!(r.code, codes::E_STAIR_NOFIT);
    assert_eq!(r.options[0], "`shape: l` or `u`");
    // The limit itself is allowed: 12 ft 7 in.
    assert!(solve_as("irc", &rise(151.0 * 0.0254)).is_ok());
}

#[test]
fn stair_7_10_case_16_open_risers() {
    let s = solved("irc", &rise(2.7));
    for name in ["irc", "ibc", "none"] {
        let p = profile(name, Shape::Straight);
        near(p.auto_tread_thickness(s.riser, true), 0.080);
        near(p.auto_tread_thickness(s.riser, false), 0.050);
        near(p.auto_tread_thickness(0.140, true), 0.050);
    }
    let gap = profile("irc", Shape::Straight).gap_max.unwrap();
    assert!(s.riser - 0.080 <= gap);
    near(s.riser - 0.050, 0.130);
    assert!(s.riser - 0.050 > gap + TOL);
}

#[test]
fn stair_7_10_case_19_u_fitted_to_a_room() {
    // Model C's tower.
    let spec = StairSpec {
        within: room(2.1, 4.3),
        ..shaped(Shape::U, 3.1)
    };
    let s = solved("irc", &spec);
    assert_eq!(s.risers, 17);
    near(s.riser, 0.18235);
    near(s.going, 0.26529);
    assert_eq!((s.flights[0].risers, s.flights[1].risers), (9, 8));
    near(s.width, 1.0);
    near(s.approach, 1.0);
    near_mm(s.flights[0].run, 2.122);
    let fit = s.fit.unwrap();
    near_mm(fit.slack, 0.178);
    near_mm(fit.foot.y, 1.178);
    // The arrival edge is one going further in.
    let (a, _) = s.arrival().unwrap();
    near(a.y, s.going);
    assert_eq!(verify("irc", &spec, &s), [""; 0]);

    let short = StairSpec {
        within: room(2.1, 3.3),
        ..spec.clone()
    };
    let r = solve_as("irc", &short).unwrap_err();
    assert_eq!(r.code, codes::E_STAIR_NOFIT);
    assert!(matches!(r.cause, Cause::Length { approach, .. } if (approach - 1.0).abs() < 1e-9));
    assert!(
        r.message.contains("1.00 m of approach at the foot"),
        "{}",
        r.message
    );
    // As a written rectangle it is room for the stair alone.
    let written = StairSpec {
        within: space(2.1, 3.3),
        ..spec
    };
    assert_eq!(solved("irc", &written).risers, 17);
}

#[test]
fn stair_7_10_case_20_too_short() {
    for name in ["irc", "ibc", "none"] {
        let r = solve_as(name, &rise(0.15)).unwrap_err();
        assert_eq!(r.code, codes::E_STAIR_SHORT);
        assert!(r.message.contains("0.15 m"), "{}", r.message);
        assert_eq!(
            solve_as(name, &rise(0.0)).unwrap_err().code,
            codes::E_STAIR_SHORT
        );
        // Two risers of 4 in are the least stair there is.
        assert_eq!(
            solve_as(name, &rise(0.203)).unwrap_err().code,
            codes::E_STAIR_SHORT
        );
        assert_eq!(solved(name, &rise(0.204)).risers, 2);
    }
    // A stair with a landing needs two risers a flight; the option is the shape that does not.
    let r = solve_as("irc", &shaped(Shape::U, 0.4)).unwrap_err();
    assert_eq!(r.code, codes::E_STAIR_SHORT);
    assert_eq!(r.options, ["`shape: straight`"]);
}

// ---- 7.3 and 7.6 ----

#[test]
fn the_example_message_of_7_3() {
    let spec = StairSpec {
        module: UnitSystem::Imperial,
        within: room(3.0, 3.2),
        ..rise(2.9)
    };
    let message = solve_as("irc", &spec).unwrap_err().into_diag().message;
    // An L of six and nine risers does fit: five goings, the landing and the approach in 3.10 m, and eight goings and
    // the landing in 2.95 m. A U does not: its flights would be 1.45 m wide, and so its landing 1.45 m deep.
    assert_eq!(
        message,
        "rise 2.90 m needs a run of 3.56 m at the minimum going, and the room it is fitted to must also hold 0.91 m of \
         approach at the foot; 3.20 m available; options: `shape: l`, or a longer room, 4.50 m at least"
    );
    // In a room 2 m wide and 4 m long it is the U that fits: eight risers a flight.
    let narrow = StairSpec {
        within: room(2.0, 4.0),
        ..spec
    };
    let r = solve_as("irc", &narrow).unwrap_err();
    assert_eq!(r.options[0], "`shape: u`");
}

/// `document { units: imperial, round: 1/16in }`.
fn feet_and_inches() -> UnitPolicy {
    UnitPolicy {
        primary: LengthFormat {
            system: UnitSystem::Imperial,
            ..METRIC_UNITS.primary
        },
        ..METRIC_UNITS
    }
}

#[test]
fn messages_are_in_the_units_of_the_project() {
    // The message of 7.3 again. 2.9 m is 114.17 in, 3.556 m is 140 in, and 3.2 m is 125.98 in: what there is prints
    // rounded down, and what is needed, 176.98 in with the approach and the nosing, rounded up.
    let spec = StairSpec {
        module: UnitSystem::Imperial,
        units: feet_and_inches(),
        within: room(3.0, 3.2),
        ..rise(2.9)
    };
    let r = solve_as("irc", &spec).unwrap_err();
    assert_eq!(
        r.into_diag().message,
        "rise 9'-6 3/16\" needs a run of 11'-8\" at the minimum going, and the room it is fitted to must also hold \
         3'-0\" of approach at the foot; 10'-5 15/16\" available; options: `shape: l`, or a longer room, 14'-9\" at least"
    );
    // The units change words and no dimension, and a stair remembers them for what is said about it later.
    let metric = StairSpec {
        module: UnitSystem::Imperial,
        ..rise(2.7)
    };
    let feet = StairSpec {
        units: feet_and_inches(),
        ..metric.clone()
    };
    let (a, b) = (solved("irc", &metric), solved("irc", &feet));
    assert_eq!(b.units, feet_and_inches());
    assert_eq!(
        Solution {
            units: METRIC_UNITS,
            ..b
        },
        a
    );
    // A second format is for drawings: a message names a length once.
    let dual = StairSpec {
        units: UnitPolicy {
            secondary: Some(METRIC_UNITS.primary),
            ..feet_and_inches()
        },
        ..spec
    };
    let d = solve_as("irc", &dual).unwrap_err().into_diag();
    assert!(!d.message.contains('['), "{}", d.message);
}

#[test]
fn no_message_of_an_imperial_project_has_a_metric_length() {
    type Edit<'a> = (&'a str, &'a dyn Fn(&mut StairSpec));
    let edits: [Edit; 8] = [
        ("9 1/2\"", &|s| s.riser_height = Some(9.5 * 0.0254)),
        // 106.299 in, to 1/64 as the difference matters here
        ("8'-10 19/64\"", &|s| s.run = Some(2.7)),
        ("5 7/8\"", &|s| s.to = 0.15),
        ("2'-5 1/2\"", &|s| {
            (s.shape, s.within) = (Shape::L, space(0.75, 5.0));
        }),
        ("14'-9 3/16\"", &|s| s.to = 4.5),
        ("6'-6 11/16\"", &|s| s.max_run = Some(2.0)),
        ("6'-6 11/16\" available", &|s| s.within = space(3.0, 2.0)),
        // two flights of 1.2 m and the 100 mm between them, 98.425 in, in 74.803 in
        ("8'-2 7/16\"; 6'-2 3/4\" available", &|s| {
            (s.shape, s.within, s.width) = (Shape::U, space(1.9, 4.0), Some(1.2));
        }),
    ];
    for (i, (shown, edit)) in edits.into_iter().enumerate() {
        let mut spec = StairSpec {
            units: feet_and_inches(),
            ..rise(2.7)
        };
        edit(&mut spec);
        let message = solve_as("irc", &spec).unwrap_err().into_diag().message;
        let metric = |word: &str| {
            let unit = word.trim_end_matches([',', ';', '.', ':', '`']);
            unit == "m" || unit.ends_with("mm")
        };
        assert!(!message.split(' ').any(metric), "{message}");
        assert!(message.contains(shown), "{i}: {shown} is not in {message}");
    }
    // The comfort warning too: risers of 150 mm, 5.906 in, are too low for goings of 254 mm.
    let steep = StairSpec {
        units: feet_and_inches(),
        going: Some(0.254),
        riser_count: Some(18),
        ..rise(2.7)
    };
    let s = solved("irc", &steep);
    let w = s.warning().unwrap().message;
    assert!(w.contains("18 risers of 5 29/32\""), "{w}");
    assert!(w.contains("a going of 10\""), "{w}");
}

#[test]
fn a_width_that_is_offered_can_be_typed_and_fits() {
    // A U that is pinned too wide for its space is offered the width that fits, as a literal of the language.
    let mut offered = 0;
    for units in [METRIC_UNITS, feet_and_inches()] {
        for wide in 0..60 {
            let width = 1.0 + f64::from(wide) * 0.0137;
            let spec = StairSpec {
                units,
                width: Some(width + 0.3),
                within: space(width, 6.0),
                ..rise(2.7)
            };
            let r = solve_as("irc", &spec).unwrap_err();
            let Some(text) = r.options.iter().find_map(|o| {
                let o = o.strip_prefix("`width: ")?;
                o.strip_suffix('`')
            }) else {
                continue;
            };
            let typed = parse_length(text).unwrap().metres();
            assert!((typed - width).abs() < 0.0005, "{text} for {width}");
            // To a tenth of a millimetre, metric text may round up; in inches it is rounded down.
            assert!(typed <= width + 0.000_051, "{text} for {width}");
            if units != METRIC_UNITS {
                assert!(typed <= width + 1e-9);
                let again = StairSpec {
                    width: Some(typed),
                    ..spec
                };
                solved("irc", &again);
            }
            offered += 1;
        }
    }
    assert!(offered >= 100, "{offered}");
}

#[test]
fn the_figures_of_the_other_levels() {
    // Model C's second storey, 3.1 m to 5.9 m, in the same tower.
    let spec = StairSpec {
        from: 3.1,
        to: 5.9,
        within: room(2.1, 4.3),
        ..shaped(Shape::U, 0.0)
    };
    let s = solved("irc", &spec);
    assert_eq!((s.risers, s.flights[0].risers), (16, 8));
    near(s.riser, 0.175);
    near(s.going, 0.280);
    assert_eq!(verify("irc", &spec, &s), [""; 0]);
}

#[test]
fn the_stair_climbs_from_the_lower_elevation() {
    let up = solved("irc", &StairSpec::new(-1.0, 1.7));
    assert_eq!(up, solved("irc", &StairSpec::new(1.7, -1.0)));
    near(up.elevation(0).unwrap(), -1.0);
}

#[test]
fn the_alternatives_are_ranked() {
    let s = solve_as("irc", &rise(2.7)).unwrap();
    let ranked: Vec<(u32, bool)> = s.ranked.iter().map(|c| (c.risers, c.comfortable)).collect();
    // 180.0, 168.8, 192.9, 158.8, 150.0 and 142.1 mm, 180 preferred.
    assert_eq!(
        ranked,
        [
            (15, true),
            (16, true),
            (14, true),
            (17, true),
            (18, true),
            (19, true)
        ]
    );
    assert_eq!(s.ranked[0].risers, s.solution.risers);
}

#[test]
fn pins_override_the_search() {
    let by = |edit: &dyn Fn(&mut StairSpec)| {
        let mut spec = rise(2.7);
        edit(&mut spec);
        solve_as("irc", &spec).map(|s| (s.solution.risers, s.solution.going, s.solution))
    };
    let (n, g, _) = by(&|s| s.riser_count = Some(14)).unwrap();
    assert_eq!(n, 14);
    near(g, 0.254);
    let (n, g, _) = by(&|s| s.going = Some(0.3)).unwrap();
    assert_eq!((n, g), (16, 0.3));
    let (n, _, _) = by(&|s| s.riser_height = Some(0.16875)).unwrap();
    assert_eq!(n, 16);
    // An exact run: 14 goings of 280 mm.
    let (n, g, s) = by(&|s| s.run = Some(3.92)).unwrap();
    assert_eq!(n, 15);
    near(g, 0.28);
    near(s.run, 3.92);
    // A bound on it brings the going down, and then the count.
    let (n, g, _) = by(&|s| s.max_run = Some(3.7)).unwrap();
    assert_eq!(n, 15);
    near(g, 3.7 / 14.0);
    let (n, _, _) = by(&|s| s.max_run = Some(3.4)).unwrap();
    assert_eq!(n, 14);
    // Count and run together leave the going to neither rule nor cap, and the rule reports it.
    let (_, g, s) = by(&|s| (s.riser_count, s.run) = (Some(15), Some(2.8))).unwrap();
    near(g, 0.2);
    let b = s.breaches(&profile("irc", Shape::Straight));
    assert_eq!(
        b.iter().map(|b| b.rule).collect::<Vec<_>>(),
        ["stair.going.min"]
    );
    assert!(s.warning().is_some());
}

#[test]
fn pins_that_cannot_hold_are_refused_with_the_numbers() {
    let refused = |edit: &dyn Fn(&mut StairSpec)| {
        let mut spec = rise(2.7);
        edit(&mut spec);
        solve_as("irc", &spec).unwrap_err()
    };
    let r = refused(&|s| s.riser_height = Some(0.175));
    assert_eq!(r.code, codes::E_STAIR_NOFIT);
    let Cause::RiserHeight { near: counts, .. } = &r.cause else {
        panic!("{r:?}")
    };
    assert_eq!(counts.iter().map(|c| c.0).collect::<Vec<_>>(), [15, 16]);
    assert!(r
        .message
        .contains("15 risers are 180.0 mm, 16 risers are 168.8 mm"));
    assert_eq!(r.options, ["leave out `riser_height`"]);

    // A count and a height that disagree.
    let r = refused(&|s| (s.riser_count, s.riser_height) = (Some(15), Some(0.17)));
    assert!(matches!(r.cause, Cause::RiserHeight { .. }));

    // Thirteen goings of 254 mm are the least run and eighteen of 345.8 mm the greatest considered.
    let r = refused(&|s| s.run = Some(3.0));
    assert!(matches!(r.cause, Cause::Run { nearest, .. } if (nearest - 13.0 * 0.254).abs() < 1e-9));
    let r = refused(&|s| s.run = Some(9.0));
    assert!(matches!(r.cause, Cause::Run { nearest, .. } if (nearest - 18.0 * 0.355).abs() < 1e-9));

    // A run longer than the space it is in.
    let r = refused(&|s| (s.run, s.max_run) = (Some(4.2), Some(4.0)));
    assert!(matches!(r.cause, Cause::Run { nearest, .. } if (nearest - 4.0).abs() < 1e-9));

    let r = refused(&|s| s.max_run = Some(3.0));
    assert!(matches!(r.cause, Cause::Length { .. }));
    assert!(
        r.options
            .iter()
            .any(|o| o == "a `max_run` of 3.31 m at least"),
        "{r:?}"
    );

    // A stated going that is too long for the space.
    let r = refused(&|s| (s.going, s.max_run) = (Some(0.35), Some(4.0)));
    assert!(r.message.contains("at the going it is given"));
    assert!(r.options.iter().any(|o| o == "leave out `going`"));
}

#[test]
fn values_no_stair_can_have_are_refused_by_name() {
    type Edit = fn(&mut StairSpec);
    let cases: [(&str, Edit); 19] = [
        ("from", |s| s.from = f64::NAN),
        ("to", |s| s.to = f64::INFINITY),
        ("to", |s| s.to = 9000.0),
        ("width", |s| s.width = Some(0.12)),
        ("width", |s| s.width = Some(-1.0)),
        ("gap", |s| s.gap = -0.1),
        ("nosing", |s| s.nosing = -0.01),
        ("nosing", |s| s.nosing = 0.051),
        ("nosing", |s| s.nosing = f64::NAN),
        ("riser_height", |s| s.riser_height = Some(0.0)),
        ("riser_height", |s| s.riser_height = Some(9000.0)),
        ("going", |s| s.going = Some(0.0)),
        ("run", |s| s.run = Some(f64::NAN)),
        ("max_run", |s| s.max_run = Some(-1.0)),
        ("within", |s| s.within = space(-1.0, 3.0)),
        ("riser_count", |s| s.riser_count = Some(0)),
        ("riser_count", |s| s.riser_count = Some(1)),
        ("riser_count", |s| s.riser_count = Some(u32::MAX)),
        ("landing_after", |s| {
            (s.shape, s.landing_after) = (Shape::L, Some(1))
        }),
    ];
    for (name, edit) in cases {
        let mut spec = rise(2.7);
        edit(&mut spec);
        let r = solve_as("irc", &spec).unwrap_err();
        assert_eq!((r.code, &r.cause), (codes::E_RANGE, &Cause::Input(name)));
        assert!(r.message.contains(name));
    }
}

#[test]
fn landing_after_moves_the_landing() {
    for (n1, tallest) in [(5, 10), (10, 10)] {
        let spec = StairSpec {
            landing_after: Some(n1),
            within: space(2.1, 4.3),
            ..shaped(Shape::U, 2.7)
        };
        let s = solved("irc", &spec);
        assert_eq!((s.flights[0].risers, s.flights[1].risers), (n1, 15 - n1));
        near(s.plan_length, f64::from(tallest - 1) * s.going + 1.0);
        // The arrival edge stands `n1 - n2` goings further in than the first riser.
        let fit = s.fit.unwrap();
        let (a, _) = s.arrival().unwrap();
        near(a.y, (2.0 * f64::from(n1) - 15.0) * s.going);
        near(fit.foot.y.min(fit.foot.y + a.y), fit.slack);
        assert_eq!(verify("irc", &spec, &s), [""; 0]);
    }
}

#[test]
fn an_l_moves_its_landing_only_when_it_must() {
    let l = |width, depth| StairSpec {
        within: space(width, depth),
        ..shaped(Shape::L, 2.7)
    };
    // Eight and seven risers: seven goings and a landing one way, six and the landing the other.
    let s = solved("irc", &l(3.0, 3.0));
    assert_eq!((s.flights[0].risers, s.flights[1].risers), (8, 7));
    // Turning left, the landing is in the far right corner.
    let fit = s.fit.unwrap();
    near(fit.foot.x, 2.5);
    near(fit.foot.y + s.landing.unwrap().rect.max.y, 3.0);
    // A shallow, wide space takes a short first flight: at most five goings of 254 mm.
    let spec = l(4.5, 2.3);
    let s = solved("irc", &spec);
    assert_eq!(s.flights[0].risers, 6);
    assert_eq!(verify("irc", &spec, &s), [""; 0]);
    // And one that is short both ways names the leg.
    let r = solve_as("irc", &l(2.2, 2.2)).unwrap_err();
    assert!(r.message.contains("flight length"), "{}", r.message);
}

#[test]
fn a_space_too_narrow_names_the_width() {
    let spec = StairSpec {
        within: space(1.8, 6.0),
        ..shaped(Shape::U, 2.7)
    };
    let r = solve_as("irc", &spec).unwrap_err();
    let Cause::Width { needed, available } = r.cause else {
        panic!("{r:?}")
    };
    near(needed, 2.0 * 0.9144 + 0.1);
    assert_eq!(available, 1.8);
    assert_eq!(
        r.options,
        ["`shape: straight` or `l`", "a wider space, 1.93 m at least"]
    );

    // The usual metre does not fit 0.95 m, and the irc minimum does.
    let spec = StairSpec {
        within: space(0.95, 6.0),
        ..rise(2.7)
    };
    let r = solve_as("irc", &spec).unwrap_err();
    assert!(matches!(r.cause, Cause::Width { .. }));
    assert_eq!(
        r.options,
        ["`width: 950.0mm`", "a wider space, 1.00 m at least"]
    );
}

#[test]
fn a_straight_stair_is_fitted_along_its_length() {
    let spec = StairSpec {
        within: space(1.4, 3.6),
        ..rise(2.7)
    };
    let s = solved("irc", &spec);
    // At 15 risers the going comes down to what fits, behind the nosing of the first tread.
    assert_eq!(s.risers, 15);
    near(s.going, (3.6 - 0.025) / 14.0);
    let fit = s.fit.unwrap();
    near(fit.slack, 0.025);
    near(fit.foot.x, 0.7);
    near(fit.foot.y, 0.025);
    // 14 goings of 254 mm and no nosing is 3.556 m. The nosing is named when it alone does not fit.
    let tight = |nosing| StairSpec {
        within: space(1.4, 3.56),
        nosing,
        ..rise(2.7)
    };
    assert_eq!(solved("irc", &tight(0.0)).risers, 15);
    let r = solve_as(
        "irc",
        &StairSpec {
            riser_count: Some(15),
            ..tight(0.025)
        },
    )
    .unwrap_err();
    assert!(
        r.message
            .contains("must also hold a nosing of 25.0 mm; 3.56 m available"),
        "{}",
        r.message
    );
    assert!(r
        .options
        .contains(&"a longer space, 3.59 m at least".to_string()));
    // With length to spare the slack is at the foot, and the arrival edge is on the far edge.
    let s = solved(
        "irc",
        &StairSpec {
            within: room(1.4, 6.0),
            ..rise(2.7)
        },
    );
    near(s.fit.unwrap().foot.y, 6.0 - 3.78);
    near(s.fit.unwrap().slack, 6.0 - 3.78 - 1.0);
}

#[test]
fn every_rule_a_pin_can_break_is_reported() {
    // (profile, shape, rise, risers, going, width, the rules broken)
    type Row = (
        &'static str,
        Shape,
        f64,
        u32,
        f64,
        f64,
        &'static [&'static str],
    );
    let rows: [Row; 10] = [
        ("irc", Shape::Straight, 2.7, 15, 0.27, 1.0, &[]),
        (
            "irc",
            Shape::Straight,
            2.7,
            13,
            0.27,
            1.0,
            &["stair.riser.max"],
        ),
        (
            "irc",
            Shape::Straight,
            2.7,
            15,
            0.25,
            1.0,
            &["stair.going.min"],
        ),
        ("irc", Shape::Straight, 2.7, 30, 0.30, 1.0, &[]),
        (
            "ibc",
            Shape::Straight,
            2.7,
            30,
            0.30,
            1.2,
            &["stair.riser.min"],
        ),
        (
            "ibc",
            Shape::Straight,
            2.7,
            15,
            0.28,
            1.2,
            &["stair.riser.max"],
        ),
        (
            "ibc",
            Shape::Straight,
            2.7,
            16,
            0.27,
            1.2,
            &["stair.going.min"],
        ),
        (
            "ibc",
            Shape::Straight,
            3.7,
            22,
            0.29,
            1.2,
            &["stair.flight.max"],
        ),
        (
            "irc",
            Shape::U,
            2.7,
            15,
            0.27,
            0.8,
            &["stair.width.min", "stair.landing.min"],
        ),
        ("none", Shape::U, 9.0, 20, 0.10, 0.5, &[]),
    ];
    for (name, shape, h, risers, going, width, broken) in rows {
        let spec = StairSpec {
            riser_count: Some(risers),
            going: Some(going),
            width: Some(width),
            ..shaped(shape, h)
        };
        let s = solved(name, &spec);
        let said: Vec<&str> = s
            .breaches(&profile(name, shape))
            .iter()
            .map(|b| b.rule)
            .collect();
        assert_eq!(said, broken, "{name} {h} m in {risers}");
        let mut measured = verify(name, &spec, &s);
        let mut said: Vec<String> = said.iter().map(|r| r.to_string()).collect();
        measured.sort();
        said.sort();
        assert_eq!(measured, said);
    }
}

#[test]
fn the_pitch_line_passes_through_the_nosings_of_every_flight() {
    for shape in Shape::ALL {
        let spec = StairSpec {
            from: 1.3,
            to: 4.2,
            ..shaped(shape, 0.0)
        };
        let s = solved("irc", &spec);
        for f in &s.flights {
            let (first, count) = f.treads();
            for k in 0..count {
                // Tread k of the flight has its nosing at `k·G − ν` and its top one riser above the last (7.4).
                let nose = f64::from(k) * s.going - NOSING;
                let top = s.elevation(first + k).unwrap();
                let pitch = s.pitch(f).unwrap().at(nose);
                assert!((pitch - top).abs() <= 3.0 * RES);
            }
            // `reaches` is its inverse, and with the headroom taken off it is the formula of 7.5.
            let line = s.pitch(f).unwrap();
            let at = line.reaches(5.0 - 2.032);
            assert!((line.at(at) + 2.032 - 5.0).abs() < 1e-9);
            let z = s.elevation(f.first).unwrap();
            let star = -NOSING + (5.0 - 2.032 - s.riser - z) * s.going / s.riser;
            assert!((at - star).abs() < 1e-9);
        }
        assert_eq!(s.elevation(s.risers + 1), None);
    }
}

#[test]
fn a_u_given_a_wide_space_is_offered_the_usual_width() {
    // Flights of 2.45 m would need a landing as deep, and leave no length for the goings.
    let spec = StairSpec {
        within: space(5.0, 3.2),
        ..shaped(Shape::U, 2.7)
    };
    let r = solve_as("irc", &spec).unwrap_err();
    assert!(matches!(r.cause, Cause::Length { landing, .. } if (landing - 2.45).abs() < 1e-9));
    assert!(r.options.iter().any(|o| o == "`width: 1000.0mm`"), "{r:?}");
    // Taken up, it stands in the middle of the space.
    let taken = StairSpec {
        width: Some(1.0),
        ..spec
    };
    let s = solved("irc", &taken);
    let (a, b) = (s.extent().min, s.extent().max);
    near(s.fit.unwrap().foot.x + (a.x + b.x) / 2.0, 2.5);
    assert_eq!(verify("irc", &taken, &s), [""; 0]);
}

// ---- Properties ----

fn any_spec() -> impl Strategy<Value = StairSpec> {
    let pins = (
        proptest::option::weighted(0.2, 0u32..40),
        proptest::option::weighted(0.1, 0.05f64..0.3),
        proptest::option::weighted(0.2, 0.15f64..0.45),
        proptest::option::weighted(0.1, 0.5f64..8.0),
        proptest::option::weighted(0.2, 0.0f64..8.0),
        proptest::option::weighted(0.2, 0u32..30),
        proptest::option::weighted(0.4, (0.3f64..6.0, 0.3f64..8.0, any::<bool>())),
    );
    let form = (
        0usize..3,
        any::<bool>(),
        any::<bool>(),
        proptest::option::weighted(0.4, 0.0f64..2.5),
        (0.0f64..0.5, 0.0f64..0.05),
    );
    ((-6.0f64..6.0, -6.0f64..6.0), form, pins).prop_map(
        |((from, to), (shape, left, metric, width, (gap, nosing)), pins)| {
            let (riser_count, riser_height, going, run, max_run, landing_after, within) = pins;
            StairSpec {
                units: METRIC_UNITS,
                from,
                to,
                module: if metric {
                    UnitSystem::Metric
                } else {
                    UnitSystem::Imperial
                },
                shape: Shape::ALL[shape],
                turn: if left { Turn::Left } else { Turn::Right },
                width,
                gap,
                nosing,
                riser_count,
                riser_height,
                going,
                run,
                max_run,
                landing_after,
                within: within.map(|(width, depth, room)| Region { width, depth, room }),
            }
        },
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4000))]

    /// 7.10 case 18, for the solver: a stair that verifies or a diagnostic, never a panic.
    #[test]
    fn stair_7_10_case_18_any_stair_is_solved_or_refused(spec in any_spec(), name in 0usize..2) {
        let name = ["irc", "ibc"][name];
        let p = profile(name, spec.shape);
        match solve(&spec, &p) {
            Ok(s) => {
                let broken = verify(name, &spec, &s.solution);
                let said: Vec<String> =
                    s.solution.breaches(&p).iter().map(|b| b.rule.to_string()).collect();
                for rule in &broken {
                    prop_assert!(said.contains(rule), "{} is not reported", rule);
                }
                prop_assert_eq!(broken.len(), said.len());
                // Only what the author pinned can break a rule.
                let pinned = |rule: &str| match rule {
                    "stair.width.min" | "stair.landing.min" => spec.width.is_some(),
                    "stair.going.min" => {
                        spec.going.is_some() || (spec.run.is_some() && spec.riser_count.is_some())
                    }
                    "stair.flight.max" => spec.riser_count.is_some(),
                    _ => spec.riser_count.is_some() || spec.riser_height.is_some(),
                };
                for rule in &broken {
                    prop_assert!(pinned(rule), "{} is broken by the solver", rule);
                }
                prop_assert_eq!(s.ranked.first().map(|c| c.risers), Some(s.solution.risers));
                if let Some(n) = spec.riser_count {
                    prop_assert_eq!(s.solution.risers, n);
                }
                if let Some(g) = spec.going {
                    prop_assert_eq!(s.solution.going, g);
                }
                if let Some(run) = spec.run {
                    prop_assert!((s.solution.plan_length - run).abs() <= TOL);
                }
                if let Some(r) = spec.riser_height {
                    prop_assert!((s.solution.riser - r).abs() <= TOL);
                }
            }
            Err(r) => {
                prop_assert!([codes::E_STAIR_NOFIT, codes::E_STAIR_SHORT, codes::E_RANGE].contains(&r.code));
                prop_assert!(!r.message.is_empty());
                prop_assert!(!r.message.contains("inf") && !r.message.contains("NaN"), "{}", r.message);
            }
        }
    }

    /// With nothing pinned the stair breaks no rule, wherever it starts.
    #[test]
    fn an_unpinned_stair_breaks_no_rule(
        from in -50.0f64..50.0,
        h in 0.41f64..3.65,
        shape in 0usize..3,
        ibc in any::<bool>(),
    ) {
        let name = if ibc { "ibc" } else { "irc" };
        let spec = StairSpec { from, to: from + h, ..shaped(Shape::ALL[shape], 0.0) };
        let s = solved(name, &spec);
        prop_assert_eq!(verify(name, &spec, &s), [""; 0]);
    }

    /// The two turns are mirror images, fitted or not.
    #[test]
    fn a_mirrored_stair_is_the_other_turn(spec in any_spec()) {
        let other = StairSpec {
            turn: if spec.turn == Turn::Left { Turn::Right } else { Turn::Left },
            ..spec.clone()
        };
        match (solve_as("irc", &spec), solve_as("irc", &other)) {
            (Ok(a), Ok(b)) => {
                let (a, b) = (a.solution, b.solution);
                prop_assert_eq!(&a.elevations, &b.elevations);
                for (f, g) in a.flights.iter().zip(&b.flights) {
                    prop_assert!((f.origin.x + g.origin.x).abs() < 1e-12);
                    prop_assert_eq!(f.origin.y, g.origin.y);
                }
                if let (Some(f), Some(g), Some(r)) = (a.fit, b.fit, spec.within) {
                    prop_assert!((f.foot.x + g.foot.x - r.width).abs() < 1e-12);
                    prop_assert_eq!(f.foot.y, g.foot.y);
                }
            }
            (Err(a), Err(b)) => prop_assert_eq!(a, b),
            _ => prop_assert!(false, "one turn solves and the other does not"),
        }
    }
}
