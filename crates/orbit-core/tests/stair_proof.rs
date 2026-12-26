//! Stairs with everything round them, built with the kernel and judged by the checker: the zone, support, rule and
//! railing cases of 7.10. A case that must be refuted is refuted for the reason the case gives, and for no other.

mod stair_util;

use orbit_base::bundle::ObligationClass::{self, *};
use orbit_base::bundle::{ClearanceKind, ClearanceRow, ProofBundle};
use orbit_core::kernel::Solid;
use orbit_core::kinds::stair::flight::*;
use orbit_core::kinds::stair::plan::corners;
use orbit_core::kinds::stair::rail::*;
use orbit_core::kinds::stair::rail_solids::*;
use orbit_core::kinds::stair::solids::*;
use orbit_core::kinds::stair::solve::*;
use orbit_core::kinds::stair::zones::*;
use orbit_core::num::{Frame, P3i, Rect2, RES, V2, V3};
use orbit_core::value::Path2;
use proptest::prelude::*;
use stair_util::*;

const AT: V2 = V2::new(2.0, 3.0);

fn site(support: Support, shape: Shape, turn: Turn) -> Site {
    let l = build(
        "irc",
        &shaped(shape, turn, support, 2.7),
        &form(support, false),
    );
    Site::new(l, AT, V2::new(0.8, 0.6))
}

fn model_a() -> Site {
    Site {
        frame: build_a().frame(Pin::Foot, AT, EAST),
        ..Site::new(build_a(), AT, EAST)
    }
}

fn build_a() -> StairLayout {
    build(
        "irc",
        &StairSpec::new(0.0, 2.7),
        &form(Support::Stringers, false),
    )
}

/// Every refusal is of this class and says this.
#[track_caller]
fn assert_refused(h: &House, class: ObligationClass, says: &str) {
    let no = refused(&h.bundle());
    let prefix = format!("{class:?} ");
    assert!(!no.is_empty(), "accepted");
    assert!(
        no.iter()
            .all(|n| n.starts_with(&prefix) && n.contains(says)),
        "{}",
        no.join("\n")
    );
}

#[test]
fn stair_7_10_case_01_model_a() {
    let h = House::new(model_a());
    let b = h.bundle();
    assert_accepted(&h);
    // Not by default: the zones, the rules, the support of the stair and the well were each judged.
    let r = orbit_check::check(&b);
    let judged = |class, says: &str| {
        let mut rows = r.verdicts.iter().filter(|v| v.0 == class);
        assert!(rows.any(|v| v.3.contains(says)), "{class:?} {says}");
    };
    judged(L1, "3 zones valid");
    judged(R1, "9 rules measured");
    judged(S1, "reach the ground");
    judged(G5, "0.8620 m³ within its bound");
}

/// The starter house of 9.6 as far as its stair meets it: walls 200 mm thick round 8 m by 6 m, a gable roof of 9 in 12 from
/// 3.6 m at the outer faces of the eave walls to a ridge along y = 3, and the loft floor between the walls. The stair is
/// at x = 2 m facing east, with the middle of it at the given y.
fn starter(y: f64) -> Site {
    let l = build_a();
    let frame = l.frame(Pin::Foot, V2::new(2.0, y), EAST);
    let mut s = Site::new(l, V2::ZERO, EAST);
    s.frame = frame;
    // Its own x is to the south and its own y to the east.
    s.floors = Some(rect(y - 5.8, 0.2 - 2.0, y - 0.2, 7.8 - 2.0));
    for (a, b) in [(5.8, 6.0), (0.0, 0.2)] {
        s.walls.push(Standing {
            plan: corners(&rect(y - b, 0.2 - 2.0, y - a, 7.8 - 2.0)).to_vec(),
            low: 0.0,
            high: 3.6,
        });
    }
    // Sections in the plane of y and z, carried along x.
    let section = Frame {
        origin: V3::ZERO,
        x: V3::Y,
        y: V3::Z,
        z: V3::X,
    };
    let along = |pts: &[(f64, f64)], x0: f64, x1: f64| {
        let path = Path2 {
            pts: pts.iter().map(|(y, z)| V2::new(*y, *z)).collect(),
            closed: true,
            ..Path2::default()
        };
        Solid::prism_in(&section, &path, x0, x1, None).unwrap()
    };
    let (eave, ridge) = (3.6, 3.6 + 0.75 * 3.0);
    let gable = [
        (0.0, 0.0),
        (6.0, 0.0),
        (6.0, eave),
        (3.0, ridge),
        (0.0, eave),
    ];
    let south = [
        (0.0, eave),
        (3.0, ridge),
        (3.0, ridge + 0.25),
        (0.0, eave + 0.25),
    ];
    let north = south.map(|(y, z)| (6.0 - y, z));
    let north = [north[1], north[0], north[3], north[2]];
    let parts = [
        along(&gable, 0.0, 0.2),
        along(&gable, 7.8, 8.0),
        along(&south, 0.0, 8.0),
        along(&north, 0.0, 8.0),
    ];
    s.things = vec![Solid {
        cells: parts.into_iter().flat_map(|p| p.cells).collect(),
    }];
    s
}

#[test]
fn stair_7_10_case_01_model_a_under_its_roof() {
    // The clear width reaches 440 mm to each side of the stair's middle. There the roof's underside is over the ridge's
    // slope: 5.52 m under the ridge, and 3.795 m against the north wall. The zone's top at the arrival edge is one
    // nosing of slope and the headroom over the loft: 4.749 m.
    let underside = |y: f64| 3.6 + 0.75 * (6.0 - y).min(y);
    let top: f64 = 2.7 + 0.18 / 0.27 * 0.025 + 2.032;
    assert!((underside(3.0 + 0.44) - 5.52).abs() < 1e-9);
    assert!((underside(5.3 + 0.44) - 3.795).abs() < 1e-9);
    assert!((top - 4.749).abs() < 5e-4);
    assert_accepted(&House::new(starter(3.0)));
    // Against the north wall everything but the headroom holds, handrail on the wall included.
    let h = House::new(starter(5.3));
    assert_eq!(h.runs[0][0].carrier, Carrier::Wall);
    let no = refused(&h.bundle());
    assert_eq!(no.len(), 1, "{no:?}");
    assert!(
        no[0].starts_with("L1 ") && no[0].contains("Refuted"),
        "{no:?}"
    );
    assert!((underside(5.74) - 2.7 - 1.095).abs() < 1e-9);
    // It needs its middle where the underside at the zone's edge is as high as the zone's top at the arrival: 1.532 m in
    // from the eave, and with 440 mm more at 1.972 m. On from there the top approach is level and no higher than that.
    let limit = 6.0 - ((top - 3.6) / 0.75 + 0.44);
    for (off, passes) in [(-0.01, true), (0.01, false)] {
        let no = refused(&House::new(starter(limit + off)).bundle());
        assert_eq!(no.is_empty(), passes, "{no:?}");
        assert!(no.iter().all(|n| n.starts_with("L1 ")), "{no:?}");
    }
}

#[test]
fn stair_7_10_case_21_a_foot_under_a_roof_is_measured_to_the_ground() {
    // The roof is over the foot, and the loft over the lower part of the flight. The first riser is 180 mm all the same,
    // and even with the others: one from anything higher would refute R1.
    let site = starter(3.0);
    let h = House::new(site.clone());
    let b = h.bundle();
    let r = orbit_check::check(&b);
    assert!(r.accepted);
    // 20 mm less ground makes that riser 200 mm, and the limit names it.
    let mut low = site.clone();
    low.ground = Some(-0.02);
    let no = refused(&House::new(low).bundle());
    let riser =
        |n: &String| n.starts_with("R1 ") && n.contains("riser 1") && n.contains("200.0 mm");
    assert!(no.iter().any(riser), "{no:?}");
    let mut none = site;
    none.ground = None;
    let no = refused(&House::new(none).bundle());
    assert!(no.iter().any(|n| n.starts_with("R1 ")), "{no:?}");
    assert!(
        no.iter().all(|n| n.contains("starts from nothing")),
        "{no:?}"
    );
}

/// 7.2 and 7.4 on flights of one tread, where the cells show one nosing line: the slope of the pitch plane is R/G.
#[test]
fn the_handrail_of_a_flight_of_one_tread() {
    let house = |rail: f64, nosing: f64| {
        let spec = StairSpec {
            nosing,
            ..shaped(Shape::L, Turn::Right, Support::Stringers, 0.53)
        };
        let l = build("irc", &spec, &form(Support::Stringers, false));
        assert!(l.flights.iter().all(|f| f.treads.len() == 1));
        let mut s = Site::new(l, AT, V2::new(0.8, 0.6));
        s.slabs = vec![slab(0.53, 0.05)];
        s.rail = Some(rail);
        House::new(s)
    };
    // The limits are 34 in and 38 in, and a guard needs 36 in, for any nosing.
    for nosing in [0.0, 0.025, 0.050] {
        for rail in [0.9144, 0.9650] {
            assert_accepted(&house(rail, nosing));
        }
        assert_refused(&house(0.9660, nosing), R1, "stair.handrail.max");
    }
    // The slope is read off the headroom zone, which must rise as the 7.4 plane does for a nosing of 50 mm at most.
    // One that rises by a whole riser more passes for a zone (12.3), but the handrail is not measured from it.
    let h = house(0.9650, 0.025);
    let s = h.site.layout.solution.clone();
    let zone = |b: &ProofBundle| {
        let flat = |z: &ClearanceRow| z.kind == ClearanceKind::Headroom { flight: 0 };
        b.clearances.iter().position(flat).unwrap()
    };
    let mut b = h.bundle();
    let at = zone(&b);
    // Through the first nosing still, at `-nosing` along the flight.
    let slope = 1.8 * s.riser / (s.going + s.nosing);
    let mut l = h.site.layout.clone();
    l.zones[1].cells[0].line = Incline {
        z: s.riser + slope * s.nosing,
        slope,
    };
    let of = |role: &str| material(role, l.support);
    let place = Place {
        frame: &h.site.frame,
        inst: STAIR,
        material: &of,
    };
    let built = l.clearances(&place).unwrap();
    b.clearances[at].cells = built[1].cells.iter().map(|c| row(c, 0)).collect();
    let no = refused(&b);
    assert!(
        no.iter().any(
            |n| n.starts_with("R1 ") && n.contains("does not rise by its riser over its going")
        ),
        "{no:?}"
    );
}

#[test]
fn stair_7_10_case_03_a_well_of_another_length_is_refuted() {
    // 10 mm short at its low end: the zone runs into the slab.
    let mut h = House::new(model_a());
    h.crossings[0].well.as_mut().unwrap().parts[0].min.y += 0.010;
    assert_refused(&h, L1, "deck0");
    // 300 mm longer there: more than the zones allow. The guard has moved with it, or it would stand over the hole.
    let mut site = model_a();
    site.guards = false;
    let mut h = House::new(site);
    h.crossings[0].well.as_mut().unwrap().parts[0].min.y -= 0.300;
    let no = refused(&h.bundle());
    assert_eq!(no.len(), 1, "{no:?}");
    assert!(no[0].starts_with("G5 "), "{no:?}");
}

#[test]
fn stair_7_10_case_08_model_c_hangs_by_its_rods() {
    let spec = StairSpec {
        width: Some(1.1),
        ..StairSpec::new(-3.8, 0.0)
    };
    let l = build("none", &spec, &form(Support::Hung, true));
    let mut site = Site::new(l, V2::ZERO, NORTH);
    site.frame = site.layout.frame(Pin::Top, V2::new(5.6, 1.0), NORTH);
    site.rules = "none";
    site.slabs = vec![slab(0.0, 0.4)];
    site.mount = [Mount::None; 2];
    site.guards = false;
    let h = House::new(site);
    assert_accepted(&h);
    // Without its pair of rods a tread has no support, and every other tread keeps its own. The first tread stands
    // 100 mm clear of the ground, so that is true of it as well.
    for index in [1, 7, 20] {
        let mut h = House::new(h.site.clone());
        for p in h.stair.parts.iter_mut().filter(|p| &*p.role == "rod") {
            p.solid.cells.retain(|c| c.tag.index != index);
        }
        let no = refused(&h.bundle());
        // Tread 20 also touches the edge of the hatch with its sides and its back.
        if index == 20 {
            assert!(no.is_empty(), "{no:?}");
            continue;
        }
        assert_eq!(no.len(), 1, "{no:?}");
        assert!(no[0].starts_with("S1 "), "{no:?}");
        assert!(
            no[0].contains(&format!("tread {index},")) || no[0].contains(&format!("tread {index}"))
        );
    }
}

#[test]
fn stair_7_10_case_09_a_solid_stair_on_its_slab() {
    for shape in Shape::ALL {
        let h = House::new(site(Support::Solid, shape, Turn::Left));
        assert_accepted(&h);
    }
    // Also where the soffit leaves the slab less than a millimetre before the end of step 1.
    let mut close = 0;
    for mm in (1000..3300).step_by(5) {
        let spec = StairSpec {
            nosing: 0.0,
            ..StairSpec::new(0.0, f64::from(mm) / 1000.0)
        };
        let Ok(s) = solve(&spec, &profile("irc", Shape::Straight)) else {
            continue;
        };
        let k = s.solution.riser / s.solution.going;
        let leaves = 0.15 * (1.0 + k * k).sqrt() / k;
        if (0.0..0.000_9).contains(&(s.solution.going - leaves)) {
            close += 1;
            let l = build("irc", &spec, &form(Support::Solid, false));
            assert_accepted(&House::new(Site::new(l, AT, V2::new(0.8, 0.6))));
        }
    }
    assert!(close > 0);
}

/// Two stairs of one shape, one over the other in one shaft through three levels. Each is built with what the other has
/// cut and where it stands.
fn tower(support: Support, shape: Shape, turn: Turn, infill: Infill) -> (House, House) {
    let spec = shaped(shape, turn, support, 2.7);
    let above = StairSpec {
        from: 2.7,
        to: 5.4,
        ..spec.clone()
    };
    let [mut low, mut up] = [spec, above].map(|spec| {
        let l = build("irc", &spec, &form(support, false));
        let mut s = Site::new(l, AT, V2::new(0.8, 0.6));
        s.slabs = vec![slab(2.7, 0.25), slab(5.4, 0.25)];
        s.infill = infill;
        s
    });
    up.ids = 1000;
    low.others = up.layout.standing();
    up.others = low.layout.standing();
    up.openings = low.layout.well(&low.slabs[0]).unwrap().openings();
    (House::new(low), House::new(up))
}

#[test]
fn stair_7_10_case_12_stacked_u_stairs() {
    for support in Support::ALL {
        for turn in [Turn::Left, Turn::Right] {
            for infill in [Infill::usual(support), Infill::Rails] {
                let (low, up) = tower(support, Shape::U, turn, infill);
                // The guard of the lower well leaves out where the upper flight starts; that of the upper one has no
                // stair in its way.
                let by_stair = |h: &House| {
                    let omitted = &h.guards[0].plan.omitted;
                    omitted.iter().any(|o| o.why == OmitReason::Stair)
                };
                assert!(by_stair(&low) && !by_stair(&up));
                let b = low.bundle_with(&[&up]);
                assert_eq!(refused(&b), [""; 0], "{support:?} {turn:?} {infill:?}");
                // Both wells were bounded, and the zones of both stairs were held against everything there is.
                let r = orbit_check::check(&b);
                for id in [low.site.id(STAIR), up.site.id(STAIR)] {
                    let of = |class| {
                        let mut rows = r.verdicts.iter().filter(move |v| v.0 == class);
                        rows.any(|v| v.1.contains(&id))
                    };
                    assert!(of(L1) && of(R1) && of(G5));
                }
                assert_eq!(b.claims.len(), 2);
            }
        }
    }
}

#[test]
fn stacked_l_and_straight_stairs_are_proven_too() {
    for support in Support::ALL {
        for shape in [Shape::Straight, Shape::L] {
            for turn in [Turn::Left, Turn::Right] {
                let (low, up) = tower(support, shape, turn, Infill::usual(support));
                let no = refused(&low.bundle_with(&[&up]));
                assert_eq!(no, [""; 0], "{support:?} {shape:?} {turn:?}");
            }
        }
    }
}

#[test]
fn a_landing_has_no_post_where_the_floor_is_open_under_it() {
    let posts = |h: &House| {
        let mut all = cells(&h.stair);
        all.retain(|c| &*c.tag.role == "post");
        all
    };
    let (low, up) = tower(Support::Solid, Shape::U, Turn::Left, Infill::Balusters);
    // The lower landing stands on the ground. The upper one is over the lower, whose zone and well are all that is under
    // it: it hangs between its flights.
    assert_eq!((posts(&low).len(), posts(&up).len()), (4, 0));
    // Built as if it were alone its posts stand in the zone of the lower landing, and the proof says so.
    let mut alone = up.site.clone();
    alone.others.clear();
    alone.openings.clear();
    let alone = House::new(alone);
    assert_eq!(posts(&alone).len(), 4);
    let no = refused(&low.bundle_with(&[&alone]));
    assert!(
        no.iter()
            .any(|n| n.starts_with("L1 ") && n.contains("post")),
        "{no:?}"
    );

    // Where the opening is under a part of the landing, the posts beside it stay, and one in the way of the guard round
    // it moves in or is left out. The landing is 2 m by 1 m and more: its corners are at x = -1.6 and 0.5.
    let landing = up.site.layout.landing.as_ref().unwrap().rect;
    let mut s = up.site.clone();
    s.others.clear();
    s.openings = vec![Standing {
        plan: corners(&rect(
            landing.min.x - 0.5,
            landing.min.y - 0.5,
            landing.min.x + 0.5,
            landing.max.y + 0.5,
        ))
        .to_vec(),
        low: 2.45,
        high: 2.7,
    }];
    let half = House::new(s.clone());
    assert_eq!(posts(&half).len(), 2);
    // An opening in another floor changes nothing.
    s.openings[0].low = 5.15;
    s.openings[0].high = 5.4;
    assert_eq!(posts(&House::new(s.clone())).len(), 4);
    // Nor does a stair that ends below the floor; one that passes there does.
    let zone = |low, high| Standing {
        plan: s.openings[0].plan.clone(),
        low,
        high,
    };
    s.others = vec![zone(0.0, 2.7)];
    assert_eq!(posts(&House::new(s.clone())).len(), 4);
    s.others = vec![zone(0.0, 2.8)];
    assert_eq!(posts(&House::new(s)).len(), 2);
}

#[test]
fn stair_7_10_case_14_a_foot_on_the_wrong_slab_is_refuted() {
    // Its `from` is 40 mm above the slab it stands over, and its first riser measures that much more: 190 mm where the
    // others are 150, which is no higher than the profile allows but not even.
    let spec = StairSpec {
        riser_count: Some(18),
        ..StairSpec::new(0.04, 2.74)
    };
    let l = build("irc", &spec, &form(Support::Stringers, false));
    let mut site = Site::new(l, AT, EAST);
    site.ground = Some(0.0);
    let no = refused(&House::new(site).bundle());
    assert!(
        no.iter()
            .any(|n| n.starts_with("R1 ") && n.contains("stair.riser.even")),
        "{no:?}"
    );
}

#[test]
fn stair_7_10_case_16_open_risers() {
    let with = |thick| {
        let form = Form {
            tread_thickness: thick,
            ..form(Support::Stringers, true)
        };
        House::new(Site::new(
            build("irc", &StairSpec::new(0.0, 2.7), &form),
            AT,
            EAST,
        ))
    };
    // 80 mm by itself, which leaves 100.
    let h = with(None);
    assert!((h.site.layout.riser_gap().unwrap() - 0.100).abs() < 1e-5);
    assert_accepted(&h);
    let h = with(Some(0.050));
    assert!((h.site.layout.riser_gap().unwrap() - 0.130).abs() < 1e-5);
    assert_refused(&h, R1, "stair.gap.max");
}

#[test]
fn stair_7_10_case_17_every_support_with_every_railing() {
    for support in Support::ALL {
        for shape in Shape::ALL {
            for turn in [Turn::Left, Turn::Right] {
                for infill in Infill::ALL {
                    let mut s = site(support, shape, turn);
                    s.infill = infill;
                    assert_accepted(&House::new(s));
                }
                // On a wall along the outer side of flight 1, and with no railing at all.
                let mut s = site(support, shape, turn);
                let x = if turn == Turn::Left {
                    s.layout.solution.width / 2.0 + 0.01
                } else {
                    -s.layout.solution.width / 2.0 - 0.11
                };
                let plan = corners(&rect(x, -0.5, x + 0.1, 5.0)).to_vec();
                for (low, high) in [(0.0, 2.45), (2.7, 5.1)] {
                    s.walls.push(Standing {
                        plan: plan.clone(),
                        low,
                        high,
                    });
                }
                let h = House::new(s);
                let outer = usize::from(turn == Turn::Left);
                assert_eq!(h.runs[outer][0].carrier, Carrier::Wall);
                assert_accepted(&h);
                let mut s = site(support, shape, turn);
                s.mount = [Mount::None; 2];
                assert_accepted(&House::new(s));
            }
        }
    }
}

#[test]
fn stair_7_10_case_21_without_a_ground_the_stair_is_refuted() {
    let mut site = model_a();
    site.ground = None;
    let no = refused(&House::new(site).bundle());
    assert!(no.iter().any(|n| n.starts_with("R1 ")), "{no:?}");
    assert!(
        no.iter().all(|n| n.contains("starts from nothing")),
        "{no:?}"
    );
}

#[test]
fn a_stair_hung_from_nothing_is_refuted() {
    // Under an open sky the rods go up to the arrival level and hold on to nothing.
    let spec = StairSpec::new(0.0, 2.7);
    let l = build("irc", &spec, &form(Support::Hung, true));
    let mut s = Site::new(l, AT, EAST);
    s.slabs.clear();
    s.mount = [Mount::None; 2];
    let no = refused(&House::new(s).bundle());
    assert!(no.iter().any(|n| n.starts_with("S1 ")), "{no:?}");
}

#[test]
fn a_floor_passed_on_the_way_has_its_well_and_its_guard() {
    for support in Support::ALL {
        let spec = StairSpec {
            nosing: if support == Support::Solid {
                0.0
            } else {
                0.025
            },
            ..StairSpec::new(0.0, 3.5)
        };
        let l = build("irc", &spec, &form(support, false));
        let mut s = Site::new(l, AT, V2::new(0.8, 0.6));
        s.slabs.push(slab(1.6, 0.2));
        let h = House::new(s);
        assert_eq!(h.guards.len(), 2);
        assert_eq!(h.guards.iter().filter(|g| g.well.arrives).count(), 1);
        assert_accepted(&h);
    }
}

#[test]
fn the_posts_of_a_landing_keep_clear_of_a_guard_below() {
    // The landing is 2.3 m above a floor whose well ends at its edge: the guard there stands 50 to 90 mm back from the
    // edge, under the landing, where the two near posts would be.
    let spec = StairSpec {
        landing_after: Some(12),
        ..shaped(Shape::L, Turn::Right, Support::Solid, 2.929)
    };
    let l = build("irc", &spec, &form(Support::Solid, false));
    let top = l.landing.as_ref().unwrap().top;
    let mut s = Site::new(l, AT, V2::new(0.8, 0.6));
    s.slabs.push(slab(0.45, 0.2));
    assert!(top - 0.45 > 1.3);
    let h = House::new(s);
    let mut posts = h.of("post");
    posts.retain(|c| c.tag.inst == STAIR);
    assert_eq!(posts.len(), 4);
    assert_accepted(&h);
}

#[test]
fn a_floor_at_the_height_of_a_landings_structure_is_refuted() {
    // 7.5 derives a well from the zones alone. A floor whose top is 60 mm under the walking surface of the landing is in
    // no zone there, so nothing is cut from it where the landing's own structure is, and the two collide.
    let mut s = site(Support::Stringers, Shape::U, Turn::Left);
    let landing = s.layout.landing.as_ref().unwrap();
    s.slabs.push(slab(landing.top - 0.06, 0.2));
    let no = refused(&House::new(s).bundle());
    assert!(
        no.iter()
            .any(|n| n.starts_with("C1 ") && n.contains("landing")),
        "{no:?}"
    );
}

#[test]
fn the_well_and_its_bound_begin_at_the_same_lattice_step() {
    // A zone that is less than `TOL` deep in a floor does not collide with it (12), so nothing is cut (7.5). `TOL` is 64
    // steps of the lattice: each of the steps round it is tried, and round `T_IN`, where the well once began.
    let spec = StairSpec {
        landing_after: Some(4),
        ..shaped(Shape::U, Turn::Left, Support::Stringers, 3.4)
    };
    let l = build("irc", &spec, &form(Support::Stringers, false));
    let landing = l.landing.as_ref().unwrap().top;
    for zone in [l.base(), landing] {
        for steps in [31, 32, 33, 48, 62, 63, 64, 65, 66, 80] {
            let top = P3i::snap(V3::Z * (zone + 2.032)).0[2];
            let mut s = Site::new(l.clone(), AT, V2::new(0.8, 0.6));
            s.slabs = vec![Slab {
                top: 3.4,
                underside: f64::from(i32::try_from(top - steps).unwrap()) * RES,
            }];
            let well = l.well(&s.slabs[0]).unwrap();
            // The approach at the foot is all of its zone that is in front of the first nosing.
            let nosing = -l.solution.nosing;
            let cut = if zone == l.base() {
                let first = |p: &&Rect2| p.min.x < 0.0 && p.max.x > 0.0;
                well.parts
                    .iter()
                    .filter(first)
                    .any(|p| p.min.y < nosing - 0.1)
            } else {
                well.parts.contains(&l.landing.as_ref().unwrap().rect)
            };
            assert_eq!(cut, steps >= 64, "{steps} steps in");
            assert_accepted(&House::new(s));
        }
    }
}

#[test]
fn flights_a_hair_apart_leave_no_film_of_floor() {
    // Below `T_IN`, 32 steps of the lattice, the flights are taken to touch; from there on the strip between is cut.
    for support in Support::ALL {
        for steps in [1, 5, 25, 31, 32, 33, 40, 100, 1000] {
            let gap = f64::from(steps) * RES;
            let spec = StairSpec {
                gap,
                ..shaped(Shape::U, Turn::Right, support, 2.7)
            };
            let l = build("irc", &spec, &form(support, false));
            assert_eq!(l.solution.gap, if steps <= 32 { 0.0 } else { gap });
            // The harness asserts that nothing of the floor is dropped.
            assert_accepted(&House::new(Site::new(l, AT, V2::new(0.8, 0.6))));
        }
    }
}

fn judge(any: &random::Any) -> Result<(), TestCaseError> {
    if let Some(site) = any.site() {
        let no = refused(&House::new(site).bundle());
        prop_assert!(no.is_empty(), "{}", no.join("\n"));
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(120))]

    /// 7.10 case 18: any legal stair, in any direction, mirrored or not, through one floor or two and beside a wall, is
    /// accepted with everything it is built with.
    #[test]
    fn stair_7_10_case_18_any_legal_stair_is_proven(any in random::any_site()) {
        judge(&any)?;
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(6000))]

    #[test]
    #[ignore = "a heavier sweep of case 18: about four minutes"]
    fn many_legal_stairs_are_proven(any in random::any_site()) {
        judge(&any)?;
    }
}
