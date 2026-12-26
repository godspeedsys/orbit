//! Adversarial tests of the stair solids, railings, zones and wells (7.4, 7.5, 7.7, 7.10): what the engineer's own
//! tests did not try. Expected values are computed here from the formulas of section 7, not read back from the code.

mod stair_util;

use orbit_core::ids::InstId;
use orbit_core::kernel::{separate, Cell, Separation};
use orbit_core::kinds::stair::flight::*;
use orbit_core::kinds::stair::plan::corners;
use orbit_core::kinds::stair::rail::*;
use orbit_core::kinds::stair::rail_solids::*;
use orbit_core::kinds::stair::solids::*;
use orbit_core::kinds::stair::solve::*;
use orbit_core::kinds::stair::zones::*;
use orbit_core::num::{Rect2, TOL, V2, V3};
use orbit_core::units::UnitSystem;
use proptest::prelude::*;
use stair_util::*;

const AT: V2 = V2::new(2.0, 3.0);

fn dir() -> V2 {
    V2::new(0.8, 0.6)
}

/// A house as `House::new` builds it, but with the heights, the mounts and the guard's infill given.
fn house_with(site: Site, heights: &Heights, guard_infill: Infill) -> House {
    let l = &site.layout;
    let of = |role: &str| material(role, l.support);
    let place = |inst| Place {
        frame: &site.frame,
        inst,
        material: &of,
    };
    let crossings = l.crossings(&site.slabs);
    let stair = l.structure(&place(STAIR), &crossings).unwrap();
    let beside = Beside {
        above: &crossings,
        walls: &site.walls,
    };
    let runs =
        [0, 1].map(|i| l.stair_rail(RailSide::BOTH[i], site.mount[i], heights, &site.walls));
    let rails = [0, 1].map(|i| {
        l.railing(&place(RAILS[i]), &runs[i], site.infill, &beside)
            .unwrap()
    });
    let guards = crossings
        .iter()
        .filter(|_| site.guards)
        .filter_map(|c| c.well.clone())
        .enumerate()
        .map(|(i, well)| {
            let plan = l.well_guard(&well, heights, &site.walls, &[]);
            let id = InstId(GUARD + i as u128);
            let built = l
                .railing(&place(id), &plan.runs, guard_infill, &beside)
                .unwrap();
            Guard { well, plan, built }
        })
        .collect();
    let zones = l.clearances(&place(STAIR)).unwrap();
    House {
        crossings,
        stair,
        runs,
        rails,
        guards,
        zones,
        site,
    }
}

/// The walls of a storey: from `low` to `high`, each a rectangle of the own frame.
fn storey_walls(site: &mut Site, plans: &[Rect2]) {
    let mut slabs = site.slabs.clone();
    slabs.sort_by(|a, b| a.top.total_cmp(&b.top));
    for plan in plans {
        let mut low = site.layout.base();
        for s in &slabs {
            site.walls.push(Standing {
                plan: corners(plan).to_vec(),
                low,
                high: s.underside,
            });
            low = s.top;
        }
        site.walls.push(Standing {
            plan: corners(plan).to_vec(),
            low,
            high: low + 2.4,
        });
    }
}

fn collect(failures: &mut Vec<String>, what: String, h: &House) {
    let no = refused(&h.bundle());
    if !no.is_empty() {
        failures.push(format!("{what}:\n    {}", no.join("\n    ")));
    }
}

#[track_caller]
fn none(failures: Vec<String>) {
    assert!(
        failures.is_empty(),
        "{} refused:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

// ---- A stair in the room it is made for ----

/// 7.6, 9.7, 9.8: a U stair stands in a shaft, with a wall along the outer side of each flight and one behind the
/// landing. Every random site of the engineer has at most one wall, beside the whole outline. Here the three walls
/// stand at one distance from the stair, from touching it to just out of reach of a wall handrail.
#[test]
fn attack_a_u_stair_in_its_shaft_is_proven() {
    let mut failures = Vec::new();
    for support in Support::ALL {
        for turn in [Turn::Left, Turn::Right] {
            for d in [0.0, 0.010, 0.050, 0.099, 0.101, 0.150] {
                let l = build(
                    "irc",
                    &shaped(Shape::U, turn, support, 2.7),
                    &form(support, false),
                );
                let o = Rect2::from_points(l.outline.iter().copied());
                let t = 0.15;
                let mut site = Site::new(l, AT, dir());
                let far = o.max.y + d;
                storey_walls(
                    &mut site,
                    &[
                        rect(o.min.x - d - t, -1.6, o.min.x - d, far + t),
                        rect(o.max.x + d, -1.6, o.max.x + d + t, far + t),
                        rect(o.min.x - d, far, o.max.x + d, far + t),
                    ],
                );
                collect(
                    &mut failures,
                    format!("{support:?} {turn:?} walls {d} m off"),
                    &House::new(site),
                );
            }
        }
    }
    none(failures);
}

/// The same for an L in the corner of a room: a wall along the outer side of flight 1, on behind the landing, and one
/// along the outer side of flight 2.
#[test]
fn attack_an_l_stair_in_a_corner_is_proven() {
    let mut failures = Vec::new();
    for support in Support::ALL {
        for turn in [Turn::Left, Turn::Right] {
            for d in [0.0, 0.010, 0.050, 0.099, 0.101, 0.150] {
                let l = build(
                    "irc",
                    &shaped(Shape::L, turn, support, 2.7),
                    &form(support, false),
                );
                let o = Rect2::from_points(l.outline.iter().copied());
                let w = l.solution.width;
                let t = 0.15;
                let mut site = Site::new(l, AT, dir());
                let far = o.max.y + d;
                // The outer side of flight 1 is the one away from the turn.
                let side = if turn == Turn::Right {
                    rect(-w / 2.0 - d - t, -1.6, -w / 2.0 - d, far + t)
                } else {
                    rect(w / 2.0 + d, -1.6, w / 2.0 + d + t, far + t)
                };
                let back = if turn == Turn::Right {
                    rect(-w / 2.0 - d, far, o.max.x + 1.6, far + t)
                } else {
                    rect(o.min.x - 1.6, far, w / 2.0 + d, far + t)
                };
                storey_walls(&mut site, &[side, back]);
                collect(
                    &mut failures,
                    format!("{support:?} {turn:?} walls {d} m off"),
                    &House::new(site),
                );
            }
        }
    }
    none(failures);
}

/// A straight stair between two walls, as in a corridor.
#[test]
fn attack_a_straight_stair_between_two_walls_is_proven() {
    let mut failures = Vec::new();
    for support in Support::ALL {
        for d in [0.0, 0.010, 0.050, 0.099, 0.101, 0.150] {
            let l = build(
                "irc",
                &shaped(Shape::Straight, Turn::Left, support, 2.7),
                &form(support, false),
            );
            let o = Rect2::from_points(l.outline.iter().copied());
            let t = 0.15;
            let mut site = Site::new(l, AT, dir());
            storey_walls(
                &mut site,
                &[
                    rect(o.min.x - d - t, -1.6, o.min.x - d, o.max.y + 1.6),
                    rect(o.max.x + d, -1.6, o.max.x + d + t, o.max.y + 1.6),
                ],
            );
            collect(
                &mut failures,
                format!("{support:?} walls {d} m off"),
                &House::new(site),
            );
        }
    }
    none(failures);
}

// ---- Low rises ----

/// 7.3, 7.10 case 18: the engineer's random rises start at 420 mm. A stair of two or three risers is a stair too.
#[test]
fn attack_low_rises_are_proven() {
    let mut failures = Vec::new();
    for support in Support::ALL {
        for mm in (205..=440).step_by(15) {
            let rise = f64::from(mm) / 1000.0;
            let spec = shaped(Shape::Straight, Turn::Left, support, rise);
            let p = profile("irc", Shape::Straight);
            let Ok(solved) = solve(&spec, &p) else {
                continue;
            };
            assert!(solved.solution.breaches(&p).is_empty());
            for open in [false, true] {
                let l = layout(&solved.solution, &form(support, open), &p).unwrap();
                let mut site = Site::new(l, AT, dir());
                site.slabs = vec![slab(rise, (rise / 2.0).min(0.25))];
                collect(
                    &mut failures,
                    format!("{support:?} rise {mm} open {open}"),
                    &House::new(site),
                );
            }
        }
    }
    none(failures);
}

// ---- What an author may state ----

/// 7.4: any tread thickness from thin to as thick as the riser, with closed risers, on every support and shape.
#[test]
fn attack_a_stated_tread_thickness_is_proven() {
    let mut failures = Vec::new();
    for support in [Support::Stringers, Support::Hung] {
        for shape in Shape::ALL {
            for t in [0.012, 0.020, 0.030, 0.100, 0.150, 0.180] {
                let spec = shaped(shape, Turn::Left, support, 2.7);
                let p = profile("irc", shape);
                let s = solve(&spec, &p).unwrap().solution;
                let f = Form {
                    tread_thickness: Some(t),
                    ..form(support, false)
                };
                let l = layout(&s, &f, &p).unwrap();
                collect(
                    &mut failures,
                    format!("{support:?} {shape:?} tread {t}"),
                    &House::new(Site::new(l, AT, dir())),
                );
            }
        }
    }
    none(failures);
}

/// 7.7: `rail: { height: }` within the limits of the handrail and of the guard, and the heights of an imperial module
/// (36 in for both), which no test of the engineer builds.
#[test]
fn attack_stated_and_imperial_rail_heights_are_proven() {
    let mut failures = Vec::new();
    for support in Support::ALL {
        for shape in Shape::ALL {
            let l = build(
                "irc",
                &shaped(shape, Turn::Right, support, 2.7),
                &form(support, false),
            );
            let p = profile("irc", shape);
            let stated = [None, Some(0.9144), Some(0.930), Some(0.9652)];
            for (h, module) in stated.into_iter().flat_map(|h| {
                [(h, UnitSystem::Metric), (h, UnitSystem::Imperial)]
            }) {
                let heights = Heights::new(h, &p, module);
                // What 7.7 says of the defaults.
                if h.is_none() {
                    let (rail, guard) = match module {
                        UnitSystem::Metric => (0.9, 1.0),
                        UnitSystem::Imperial => (0.9144, 0.9144),
                    };
                    assert_eq!((heights.rail, heights.guard), (rail, guard));
                }
                for infill in Infill::ALL {
                    let mut site = Site::new(l.clone(), AT, dir());
                    site.infill = infill;
                    let house = house_with(site, &heights, infill);
                    collect(
                        &mut failures,
                        format!("{support:?} {shape:?} {h:?} {module:?} {infill:?}"),
                        &house,
                    );
                }
            }
        }
    }
    none(failures);
}

/// 7.7, 7.10 case 17: `railing: left`, `right` and `both` (posts whatever stands beside) and a wall rail on each side,
/// with a wall on that side.
#[test]
fn attack_every_railing_mode_on_every_side_is_proven() {
    let mut failures = Vec::new();
    for support in Support::ALL {
        for shape in Shape::ALL {
            for turn in [Turn::Left, Turn::Right] {
                let l = build(
                    "irc",
                    &shaped(shape, turn, support, 2.7),
                    &form(support, false),
                );
                for mounts in [
                    [Mount::Posts, Mount::None],
                    [Mount::None, Mount::Posts],
                    [Mount::Posts, Mount::Posts],
                ] {
                    let mut site = Site::new(l.clone(), AT, dir());
                    site.mount = mounts;
                    collect(
                        &mut failures,
                        format!("{support:?} {shape:?} {turn:?} {mounts:?}"),
                        &House::new(site),
                    );
                }
            }
        }
    }
    none(failures);
}

// ---- The gap of a U ----

/// 7.6: any gap between the flights of a U, from none to a wide one, by way of those under a millimetre and those under
/// the 35 mm of the errata.
#[test]
fn attack_any_gap_of_a_u_is_proven() {
    let mut failures = Vec::new();
    for support in Support::ALL {
        for gap in [0.0, 0.0005, 0.002, 0.012, 0.034, 0.036, 0.060, 0.300, 1.0] {
            let spec = StairSpec {
                gap,
                ..shaped(Shape::U, Turn::Left, support, 2.7)
            };
            let l = build("irc", &spec, &form(support, false));
            collect(
                &mut failures,
                format!("{support:?} gap {gap}"),
                &House::new(Site::new(l, AT, dir())),
            );
        }
    }
    none(failures);
}

// ---- Rods (7.7) ----

/// 7.7: "one hanger rod at each end of each tread", for every rise and every thickness of the floor above: under the
/// floor it ends at the underside, in the well at the floor's top. Where the well begins is `s*` of 7.5.
#[test]
fn attack_every_tread_of_a_straight_hung_stair_has_two_rods() {
    let p = profile("irc", Shape::Straight);
    let mut bad = Vec::new();
    for mm in (2300..=3800).step_by(7) {
        let rise = f64::from(mm) / 1000.0;
        let spec = StairSpec::new(0.0, rise);
        let Ok(solved) = solve(&spec, &p) else {
            continue;
        };
        let s = &solved.solution;
        let l = layout(s, &form(Support::Hung, true), &p).unwrap();
        for thick in [0.1, 0.25, 0.4] {
            let floor = slab(l.arrival_level(), thick);
            let rods = l.rods(&l.crossings(&[floor]));
            // 7.5, from first principles.
            let start = -s.nosing + (floor.underside - 2.032 - s.riser) * s.going / s.riser;
            for i in 1..s.risers {
                let mine: Vec<&Rod> = rods.iter().filter(|r| r.index == i).collect();
                if mine.len() != 2 {
                    bad.push(format!("rise {mm} slab {thick}: tread {i} has {} rods", mine.len()));
                    continue;
                }
                for r in mine {
                    let (lo, hi) = (r.s - ROD / 2.0, r.s + ROD / 2.0);
                    let want = if hi <= start + 1e-9 {
                        floor.underside
                    } else if lo >= start - 1e-9 {
                        floor.top
                    } else {
                        bad.push(format!("rise {mm} slab {thick}: a rod of tread {i} is half in the well"));
                        continue;
                    };
                    if (r.z.1 - want).abs() > 1e-9 || (r.z.0 - f64::from(i) * s.riser).abs() > 2e-6 {
                        bad.push(format!("rise {mm} slab {thick}: tread {i} rod {:?}, want top {want}", r.z));
                    }
                    // Its outer face is in the side plane, and it is 12 mm square.
                    let out = r.w.0.abs().max(r.w.1.abs());
                    if (out - s.width / 2.0).abs() > 1e-12 || ((r.w.1 - r.w.0) - 0.012).abs() > 1e-12 {
                        bad.push(format!("rise {mm}: tread {i} rod across {:?}", r.w));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

// ---- The rail of a hung stair (7.7) ----

/// 7.7, the table of the side margin: on a hung stair "the rail, at 20 to 50, is carried by a 12 by 12 bracket from
/// each rod". Model C's stair with its railing left on: every tread has a rod on each side. The rods beside the hatch end
/// at the floor's top, below the rail, where the table says nothing: there a post on the tread takes the bracket's place,
/// so each rail is carried once at every tread.
#[test]
fn attack_the_rail_of_a_hung_stair_has_a_bracket_from_each_rod() {
    let spec = StairSpec {
        width: Some(1.1),
        ..StairSpec::new(-3.8, 0.0)
    };
    let l = build("irc", &spec, &form(Support::Hung, true));
    let mut site = Site::new(l, AT, dir());
    site.slabs = vec![slab(0.0, 0.4)];
    let h = House::new(site);
    assert_accepted(&h);
    let s = &h.site.layout.solution;
    let rods = h.site.layout.rods(&h.crossings);
    assert_eq!(rods.len() as u32, 2 * (s.risers - 1));
    let along = h.site.frame.vector(V3::Y);
    for (rail, side) in h.rails.iter().zip(["left", "right"]) {
        let all = cells(&rail.envelope);
        let mut at: Vec<f64> = all
            .iter()
            .filter(|c| matches!(&*c.tag.role, "bracket" | "post"))
            .map(|c| {
                let (a, b) = c.extent(along);
                (a + b) / 2.0
            })
            .collect();
        at.sort_by(f64::total_cmp);
        let origin = along.dot(h.site.frame.origin);
        let treads: Vec<u32> = at
            .iter()
            .map(|y| ((y - origin) / s.going).floor() as u32 + 1)
            .collect();
        let want: Vec<u32> = (1..s.risers).collect();
        assert_eq!(
            treads, want,
            "the {side} rail has brackets or posts at these treads only; the last {} goings of it, {:.2} m, hang free",
            want.len() - treads.len(),
            (want.len() - treads.len()) as f64 * s.going,
        );
    }
}

/// The engineer's resolution for the inner lane of a hung U, where the rods are left out: "The inner rail then stands on
/// posts on the treads." Flight 1 has inner rods under the floor and none in the well, so its inner rail must have a
/// bracket or a post at every tread.
#[test]
fn attack_the_inner_rail_of_a_hung_u_is_carried_at_every_tread() {
    let l = build(
        "irc",
        &shaped(Shape::U, Turn::Right, Support::Hung, 2.7),
        &form(Support::Hung, true),
    );
    let h = House::new(Site::new(l, AT, dir()));
    assert_accepted(&h);
    let s = &h.site.layout.solution;
    let first = &h.site.layout.flights[0];
    let along = h.site.frame.vector(V3::Y);
    let origin = along.dot(h.site.frame.origin);
    // The turn is to the right, so the inner side of flight 1 is its right.
    let all = cells(&h.rails[1].envelope);
    let mut treads: Vec<u32> = all
        .iter()
        .filter(|c| c.tag.part == 1 && matches!(&*c.tag.role, "bracket" | "post"))
        .map(|c| {
            let (a, b) = c.extent(along);
            (((a + b) / 2.0 - origin) / s.going).floor() as u32 + 1
        })
        .collect();
    treads.sort_unstable();
    treads.dedup();
    let want: Vec<u32> = first.treads.iter().map(|t| t.index).collect();
    assert_eq!(
        treads,
        want,
        "the inner rail of flight 1 is carried at these treads only, and hangs free over {:.2} m",
        (want.len() - treads.len()) as f64 * s.going + s.going / 2.0,
    );
}

// ---- Brackets of a wall rail (7.7) ----

/// 7.7: the brackets "reach from the rail to the wall's face ... so the rail is in contact with the wall it is mounted
/// on". A stair runs along a partition, storey by storey, as in 7.10 case 10; three metres beyond the partition stands
/// the outer wall of the house, one block over both storeys (9.7). The rail is mounted on the partition, 50 mm away,
/// so every bracket is 60 mm long, and the far wall changes nothing.
#[test]
fn attack_a_bracket_reaches_the_wall_its_rail_is_mounted_on_and_no_other() {
    let mut failures = Vec::new();
    for support in Support::ALL {
        let l = build(
            "irc",
            &shaped(Shape::Straight, Turn::Left, support, 2.7),
            &form(support, false),
        );
        let half = l.solution.width / 2.0;
        let near_face = half + 0.050;
        let build_site = |far: bool| {
            let mut site = Site::new(l.clone(), AT, dir());
            storey_walls(&mut site, &[rect(near_face, -1.0, near_face + 0.1, 6.0)]);
            if far {
                site.walls.push(Standing {
                    plan: corners(&rect(half + 3.0, -1.0, half + 3.2, 6.0)).to_vec(),
                    low: 0.0,
                    high: 5.4,
                });
            }
            site
        };
        let (plain, with_far) = (House::new(build_site(false)), House::new(build_site(true)));
        assert_eq!(with_far.runs[1][0].carrier, Carrier::Wall);
        let right = with_far.site.frame.vector(V3::X);
        // From the handrail's outer face to the partition: its margin of 7.7 (10 mm; 16 mm on a hung stair) and the
        // 50 mm beyond the stair's side.
        let inset = if support == Support::Hung { 0.016 } else { 0.010 };
        let lengths = |h: &House| -> Vec<f64> {
            let all = cells(&h.rails[1].envelope);
            let brackets = all.iter().filter(|c| &*c.tag.role == "bracket");
            brackets
                .map(|c| {
                    let (a, b) = c.extent(right);
                    b - a
                })
                .collect()
        };
        for (what, h) in [("without", &plain), ("with", &with_far)] {
            let long: Vec<f64> = lengths(h)
                .into_iter()
                .filter(|len| (len - (inset + 0.050)).abs() > 1e-4)
                .collect();
            if !long.is_empty() {
                failures.push(format!(
                    "{support:?} {what} the far wall: brackets {long:?} m long, not {}",
                    inset + 0.050
                ));
            }
            collect(&mut failures, format!("{support:?} {what} the far wall"), h);
        }
    }
    none(failures);
}

// ---- Stacked stairs (7.10 case 12) ----

/// 7.10 case 12: "Stacked U over three levels in one shaft: ... no collision". The engineer's test holds the lower
/// stair's solids against the upper stair's solids and zones. The other half is here: the upper stair's solids against
/// the lower stair's zones (L1 of the lower stair is checked against every solid in the model, 7.5).
#[test]
fn attack_stair_7_10_case_12_the_upper_stair_keeps_out_of_the_lower_stairs_zones() {
    let mut failures = Vec::new();
    for support in Support::ALL {
        for shape in [Shape::U] {
            let lower = House::new(Site::new(
                build("irc", &shaped(shape, Turn::Left, support, 2.7), &form(support, false)),
                AT,
                dir(),
            ));
            let spec = StairSpec {
                from: 2.7,
                to: 5.4,
                ..shaped(shape, Turn::Left, support, 2.7)
            };
            let mut up = Site::new(build("irc", &spec, &form(support, false)), AT, dir());
            up.slabs.push(slab(2.7, 0.25));
            // What the kind of the upper stair is told of the lower one: the opening in the floor it starts from, and
            // where the lower stair stands.
            up.openings = lower.guards[0].well.openings();
            up.others = lower.site.layout.standing();
            let upper = House::new(up);
            // The lower stair with its rails, and the guard of its well as it is built beside the upper stair.
            let others = upper.site.layout.standing();
            let of = |role: &str| material(role, support);
            let place = Place {
                frame: &lower.site.frame,
                inst: InstId(GUARD),
                material: &of,
            };
            let l = &lower.site.layout;
            let guard = l.well_guard(&lower.guards[0].well, &lower.site.heights(), &[], &others);
            let beside = Beside {
                above: &lower.crossings,
                walls: &[],
            };
            let guard = l
                .railing(&place, &guard.runs, Infill::Balusters, &beside)
                .unwrap();
            let mut one = cells(&lower.stair);
            one.extend(lower.rails.iter().flat_map(|r| cells(&r.envelope)));
            one.extend(cells(&guard.envelope));
            let two = upper.cells();
            let low_zones: Vec<Cell> = lower.zones.iter().flat_map(|z| z.cells.clone()).collect();
            if let Some(pair) = apart(&two, &low_zones) {
                failures.push(format!("{support:?} {shape:?}: upper solid in a lower zone: {pair}"));
            }
            let up_zones: Vec<Cell> = upper.zones.iter().flat_map(|z| z.cells.clone()).collect();
            if let Some(pair) = apart(&one, &up_zones) {
                failures.push(format!("{support:?} {shape:?}: lower solid in an upper zone: {pair}"));
            }
            if let Some(pair) = apart(&one, &two) {
                failures.push(format!("{support:?} {shape:?}: solids collide: {pair}"));
            }
        }
    }
    none(failures);
}

// ---- The rule cases of 7.10 that no test of the engineer puts to the checker ----

/// 7.10 case 13: "a 900 mm stair under `irc` is refuted by `stair.width.min` (914.4 mm); a `36in` stair passes", measured
/// from the cells of each support, in a frame that is not square to the lattice.
#[test]
fn attack_stair_7_10_case_13_the_width_is_measured_from_the_cells() {
    let mut failures = Vec::new();
    for support in Support::ALL {
        for (width, passes) in [(0.900, false), (0.9144, true)] {
            let spec = StairSpec {
                width: Some(width),
                ..shaped(Shape::Straight, Turn::Left, support, 2.7)
            };
            let p = profile("irc", Shape::Straight);
            let s = solve(&spec, &p).unwrap().solution;
            let l = layout(&s, &form(support, false), &p).unwrap();
            let no = refused(&House::new(Site::new(l, AT, V2::new(0.28, 0.96))).bundle());
            if passes && !no.is_empty() {
                failures.push(format!("{support:?} 36 in:\n    {}", no.join("\n    ")));
            }
            if !passes && !(no.len() == 1 && no[0].starts_with("R1 ") && no[0].contains("stair.width.min")) {
                failures.push(format!("{support:?} 900 mm:\n    {}", no.join("\n    ")));
            }
        }
    }
    none(failures);
}

/// 7.10 case 15: "a 4.1 m straight flight forced with `riser_count: 23` measures 4.1 m from floor to floor and is refuted
/// by `stair.flight.max` (3.835 m)", and by nothing else: it is built whole and sound.
#[test]
fn attack_stair_7_10_case_15_a_flight_that_rises_too_far_is_refuted_by_its_rule_alone() {
    let mut failures = Vec::new();
    for support in Support::ALL {
        let spec = StairSpec {
            riser_count: Some(23),
            ..shaped(Shape::Straight, Turn::Left, support, 4.1)
        };
        let p = profile("irc", Shape::Straight);
        let s = solve(&spec, &p).unwrap().solution;
        let l = layout(&s, &form(support, false), &p).unwrap();
        let no = refused(&House::new(Site::new(l, AT, dir())).bundle());
        if !(no.len() == 1 && no[0].starts_with("R1 ") && no[0].contains("stair.flight.max") && no[0].contains("4100")) {
            failures.push(format!("{support:?}:\n    {}", no.join("\n    ")));
        }
    }
    none(failures);
}

// ---- Where a zone only just enters a floor (7.5) ----

/// 7.5: the well is cut where a zone enters the slab's height range, and nowhere else. The underside of the floor is
/// moved in steps of 10 micrometres through each height at which a zone begins to enter it: the top of the bottom
/// approach's zone, of the landing's, and of flight 1's at its upper end. Whatever is cut, the house is accepted.
#[test]
fn attack_a_floor_whose_underside_is_at_the_top_of_a_zone_is_proven() {
    let mut failures = Vec::new();
    let h = 2.032;
    for (shape, after) in [(Shape::Straight, None), (Shape::U, Some(4)), (Shape::L, Some(4))] {
        let spec = StairSpec {
            landing_after: after,
            ..shaped(shape, Turn::Left, Support::Stringers, 3.4)
        };
        let l = build("irc", &spec, &form(Support::Stringers, false));
        let s = l.solution.clone();
        let k = s.riser / s.going;
        let landing = l.landing.as_ref().map(|l| l.top);
        let mut heights = vec![h];
        if let Some(top) = landing {
            heights.push(top + h);
            heights.push(top + k * s.nosing + h);
        }
        for at in heights {
            for step in -12..=6 {
                let underside = at + f64::from(step) * 0.000_010;
                let mut site = Site::new(l.clone(), AT, dir());
                site.slabs = vec![Slab {
                    top: 3.4,
                    underside,
                }];
                collect(
                    &mut failures,
                    format!("{shape:?} underside {underside:.6} ({step:+} x 10 um from {at:.4})"),
                    &House::new(site),
                );
            }
        }
    }
    none(failures);
}

// ---- A floor passed on the way (7.5) ----

/// 7.5, errata: "In every crossed floor, each flight zone that meets the slab is cut". The engineer's random sites leave
/// out every floor from 500 mm under a landing to a riser over it. Here a floor 200 mm thick is moved past an L and a U
/// in steps of 50 mm. A floor that lies wholly under the landing's structure, or whose underside is above the first
/// tread of flight 2 with all that carries it, shares no height with the part of the stair that 7.5 cuts no well for,
/// and the house must be accepted.
#[test]
fn attack_a_floor_under_or_over_a_landing_is_proven() {
    let mut failures = Vec::new();
    for support in Support::ALL {
        for shape in [Shape::L, Shape::U] {
            let spec = StairSpec {
                landing_after: Some(6),
                ..shaped(shape, Turn::Right, support, 3.6)
            };
            let l = build("irc", &spec, &form(support, false));
            let landing = l.landing.clone().unwrap();
            let riser = l.solution.riser;
            // All that is built under the first tread of flight 2: a stringer 250 mm under the pitch line, or a waist.
            let under_two = landing.top + riser - 0.40;
            let lowest = landing.underside.min(under_two);
            for i in 0..=46 {
                let top = 0.5 + f64::from(i) * 0.05;
                let mid = slab(top, 0.2);
                let below = mid.top <= lowest - 0.01;
                let above = mid.underside >= landing.top + riser + 0.01;
                // Room for the guard of the floor under the next one.
                if !(below || above) || mid.top > 3.6 - 0.25 - 1.2 {
                    continue;
                }
                let mut site = Site::new(l.clone(), AT, dir());
                site.slabs.push(mid);
                collect(
                    &mut failures,
                    format!(
                        "{support:?} {shape:?} floor top {top:.2}, landing {:.3} to {:.3}",
                        landing.underside, landing.top
                    ),
                    &House::new(site),
                );
            }
        }
    }
    none(failures);
}

// ---- The pitch plane of a short flight ----

/// 7.2: a handrail is measured "from the flight's pitch plane", which 7.4 defines once: through the nosings, at the slope
/// R/G. An L of four risers has two flights of one tread each. With `rail: { height: 960mm }`, inside the 34 to 38 in of
/// `irc`, its rails are legal and the stair must be accepted.
#[test]
fn attack_the_handrail_of_a_flight_of_one_tread_is_measured_from_its_pitch_plane() {
    let mut failures = Vec::new();
    for support in [Support::Stringers, Support::Hung] {
        let spec = shaped(Shape::L, Turn::Right, support, 0.53);
        let p = profile("irc", Shape::L);
        let l = build("irc", &spec, &form(support, false));
        assert!(l.flights.iter().all(|f| f.treads.len() == 1));
        let mut site = Site::new(l, AT, dir());
        site.slabs = vec![slab(0.53, 0.05)];
        let heights = Heights::new(Some(0.960), &p, UnitSystem::Metric);
        assert!(p.handrail.0 <= 0.960 && 0.960 <= p.handrail.1 && p.guard_min <= 0.960);
        // The rail as built is 960 mm above the plane of 7.4 at both of its ends.
        let house = house_with(site, &heights, Infill::Balusters);
        let run = &house.runs[0][0];
        let s = &house.site.layout.solution;
        for (point, along) in [(run.path[0], -s.nosing), (run.path[1], s.going)] {
            let pitch = s.riser + s.riser / s.going * (along + s.nosing);
            assert!((point.top - pitch - 0.960).abs() < 1e-9);
        }
        collect(&mut failures, format!("{support:?}"), &house);
    }
    none(failures);
}

// ---- Wider random sites ----

/// How a random wall stands.
#[derive(Clone, Copy, Debug)]
enum Rise {
    /// from each floor to the next, and a storey above the last
    Storeys,
    /// on the ground, this high
    Low(f64),
    /// on the last floor only
    Upper,
    /// under the first floor only
    Lower,
}

#[derive(Clone, Debug)]
struct Wide {
    rules: &'static str,
    spec: StairSpec,
    form: Form,
    deck: f64,
    facing: f64,
    mirrored: bool,
    at: (f64, f64),
    infill: Infill,
    guard_infill: Infill,
    mounts: [Mount; 2],
    height: Option<f64>,
    imperial: bool,
    /// the edge of the outline it is beside, how far off, from where to where along it, how it stands
    walls: Vec<(usize, f64, f64, f64, Rise)>,
}

fn wide() -> impl Strategy<Value = Wide> {
    let spec = (
        (-5.0f64..5.0, 0.21f64..3.8),
        (0usize..3, any::<bool>(), 0usize..2),
        proptest::option::weighted(0.4, 0.92f64..2.4),
        (
            prop_oneof![Just(0.0), Just(0.1), 0.0f64..0.6],
            prop_oneof![Just(0.0), Just(0.025), 0.0f64..=0.05],
        ),
        proptest::option::weighted(0.3, 2u32..14),
        proptest::option::weighted(0.3, 0.255f64..0.355),
    );
    let style = (
        (0usize..3, any::<bool>(), 0usize..4, 0usize..4),
        proptest::option::weighted(0.4, 0.012f64..0.2),
        (0.05f64..0.5, -3.2f64..3.2, any::<bool>()),
        (-900.0f64..900.0, -900.0f64..900.0),
        (0usize..3, 0usize..3),
        (proptest::option::weighted(0.3, 0.9144f64..0.9652), any::<bool>()),
    );
    let rise = prop_oneof![
        Just(Rise::Storeys),
        Just(Rise::Storeys),
        (0.3f64..1.3).prop_map(Rise::Low),
        Just(Rise::Upper),
        Just(Rise::Lower),
    ];
    let wall = (
        0usize..12,
        prop_oneof![Just(0.0), Just(0.1), 0.0f64..0.3],
        -0.5f64..1.5,
        -0.5f64..1.5,
        rise,
    );
    let walls = proptest::collection::vec(wall, 0..4);
    (spec, style, walls).prop_map(|(spec, style, walls)| {
        let ((from, rise), (shape, left, rules), width, (gap, nosing), after, going) = spec;
        let ((support, open, infill, guard_infill), thick, (deck, facing, mirrored), at, mounts, (height, imperial)) =
            style;
        let support = Support::ALL[support];
        let turn = if left { Turn::Left } else { Turn::Right };
        let plain = shaped(Shape::ALL[shape], turn, support, 1.0);
        let all = [Mount::Auto, Mount::Posts, Mount::None];
        let rules = ["irc", "ibc"][rules];
        Wide {
            rules,
            spec: StairSpec {
                from,
                to: from + rise,
                width,
                gap,
                nosing: if support == Support::Solid { 0.0 } else { nosing },
                landing_after: after,
                going,
                ..plain
            },
            form: Form {
                tread_thickness: thick,
                ..form(support, open)
            },
            deck,
            facing,
            mirrored,
            at,
            infill: Infill::ALL[infill],
            guard_infill: Infill::ALL[guard_infill],
            mounts: [all[mounts.0], all[mounts.1]],
            // Under `ibc` no one height is both a handrail's and a guard's.
            height: height.filter(|_| rules == "irc"),
            imperial,
            walls,
        }
    })
}

impl Wide {
    fn house(&self) -> Option<House> {
        let p = profile(self.rules, self.spec.shape);
        let s = solve(&self.spec, &p).ok()?.solution;
        if !s.breaches(&p).is_empty() {
            return None;
        }
        let l = layout(&s, &self.form, &p).ok()?;
        // An open riser with a stated thickness may leave more than the gap rule allows: no legal stair.
        if l.riser_gap().is_some_and(|g| g > 0.1 + 1e-9) {
            return None;
        }
        let facing = V2::new(self.facing.cos(), self.facing.sin());
        let mut site = Site::new(l, V2::new(self.at.0, self.at.1), facing);
        site.rules = self.rules;
        site.infill = self.infill;
        site.mount = self.mounts;
        if self.mirrored {
            site.frame.x = -site.frame.x;
        }
        let (z0, z1) = (site.layout.base(), site.layout.arrival_level());
        site.slabs = vec![slab(z1, self.deck.min((z1 - z0) / 2.0))];
        let deck = site.slabs[0];
        let outline = site.layout.outline.clone();
        let n = outline.len();
        let own: Vec<Rect2> = site
            .layout
            .flights
            .iter()
            .map(|f| f.rect)
            .chain(site.layout.landing.iter().map(|l| l.rect))
            .chain(site.layout.zones.iter().flat_map(|z| z.cells.iter().map(|c| c.rect)))
            .collect();
        let mut placed: Vec<Rect2> = Vec::new();
        let zone_points = site.layout.zones.iter().flat_map(|z| z.cells.iter().flat_map(|c| corners(&c.rect)));
        let plan_box = Rect2::from_points(zone_points.chain(outline.iter().copied()));
        let plan_box = Rect2 {
            min: plan_box.min - V2::new(1.9, 1.9),
            max: plan_box.max + V2::new(1.9, 1.9),
        };
        let well_parts: Vec<Rect2> = site.layout.well(&deck).map_or(Vec::new(), |w| w.parts);
        for (edge, off, a, b, rise) in &self.walls {
            let (p, q) = (outline[edge % n], outline[(edge + 1) % n]);
            let along = (q - p).normalized().unwrap();
            let out = -along.perp();
            let len = (q - p).length();
            let (t0, t1) = (a.min(*b) * len, a.max(*b) * len + 0.3);
            let wall = Rect2::from_points([
                p + along * t0 + out * *off,
                p + along * t1 + out * (*off + 0.12),
            ]);
            // Clear of the stair, of its zones, and of the walls there are, by more than a sliver.
            let grown = Rect2 {
                min: wall.min - V2::new(0.02, 0.02),
                max: wall.max + V2::new(0.02, 0.02),
            };
            if own.iter().any(|r| shares(r, &wall)) || placed.iter().any(|r| shares(r, &grown)) {
                continue;
            }
            // On the floors as the harness builds them: inside their plan, and not wholly over the well.
            if wall.min.x < plan_box.min.x || wall.min.y < plan_box.min.y || wall.max.x > plan_box.max.x || wall.max.y > plan_box.max.y {
                continue;
            }
            let size = wall.size();
            let open: f64 = well_parts.iter().map(|p| orbit_core::kinds::stair::plan::common_area(p, &wall)).sum();
            let over_well = open > size.x * size.y - 1e-4;
            placed.push(wall);
            let plan = corners(&wall).to_vec();
            let mut add = |low: f64, high: f64| {
                if high - low > 0.05 {
                    site.walls.push(Standing {
                        plan: plan.clone(),
                        low,
                        high,
                    });
                }
            };
            match rise {
                Rise::Storeys => {
                    add(z0, deck.underside);
                    if !over_well {
                        add(deck.top, deck.top + 2.4);
                    }
                }
                Rise::Low(h) => add(z0, (z0 + h).min(deck.underside)),
                Rise::Upper if over_well => {}
                Rise::Upper => add(deck.top, deck.top + 2.4),
                Rise::Lower => add(z0, deck.underside),
            }
        }
        let module = if self.imperial {
            UnitSystem::Imperial
        } else {
            UnitSystem::Metric
        };
        let heights = Heights::new(self.height, &p, module);
        Some(house_with(site, &heights, self.guard_infill))
    }
}

fn cases(default: u32) -> u32 {
    std::env::var("ATTACK_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::with_cases(cases(150)) })]

    /// 7.10 case 18 over more of what an author may write than the engineer's sites have: stated tread thickness and rail
    /// height, an imperial module, every railing mode, every infill of the guard, wide stairs and wide gaps, and up to
    /// three walls anywhere round the outline, storey-high, low, or on one storey only.
    #[test]
    fn attack_stair_7_10_case_18_wider_legal_sites_are_proven(any in wide()) {
        if let Some(h) = any.house() {
            let no = refused(&h.bundle());
            prop_assert!(no.is_empty(), "{}", no.join("\n"));
        }
    }
}

#[allow(dead_code)]
fn apart(a: &[Cell], b: &[Cell]) -> Option<String> {
    for x in a {
        for y in b {
            if x.aabb().grown(TOL).overlaps(&y.aabb()) && !matches!(separate(x, y), Separation::Apart(_)) {
                return Some(format!("{:?} and {:?}", x.tag, y.tag));
            }
        }
    }
    None
}

#[allow(dead_code)]
fn unused(_: V3, _: &Well) {}

// ---- No input makes the stair panic ----

/// Everything a site is built from, with every error taken as a refusal: only a panic fails.
fn try_build(spec: &StairSpec, rules: &str, f: &Form, thickness: f64, facing: V2, infill: Infill) -> Option<usize> {
    let p = Profile::from_rules(&orbit_core::rules::rule_registry(), rules, spec.shape)?;
    let s = solve(spec, &p).ok()?.solution;
    let l = layout(&s, f, &p).ok()?;
    let frame = l.frame(Pin::Foot, AT, facing);
    let of = |role: &str| material(role, l.support);
    let place = |inst| Place {
        frame: &frame,
        inst,
        material: &of,
    };
    let slabs = [slab(l.arrival_level(), thickness)];
    let crossings = l.crossings(&slabs);
    let mut count = 0;
    if let Ok(e) = l.structure(&place(STAIR), &crossings) {
        count += cells(&e).len();
    }
    let beside = Beside {
        above: &crossings,
        walls: &[],
    };
    let h = Heights::new(None, &p, UnitSystem::Metric);
    for (i, side) in RailSide::BOTH.into_iter().enumerate() {
        let runs = l.stair_rail(side, Mount::Auto, &h, &[]);
        if let Ok(b) = l.railing(&place(RAILS[i]), &runs, infill, &beside) {
            count += cells(&b.envelope).len();
        }
    }
    for c in &crossings {
        if let Some(well) = &c.well {
            let plan = l.well_guard(well, &h, &[], &[]);
            if let Ok(b) = l.railing(&place(InstId(GUARD)), &plan.runs, infill, &beside) {
                count += cells(&b.envelope).len();
            }
            let _ = well.region(&frame);
        }
    }
    let _ = l.clearances(&place(STAIR));
    let _ = l.stair_row(&frame, STAIR, &RAILS);
    let _ = l.standing();
    Some(count)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: cases(1500), failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn attack_no_input_makes_the_stair_panic(
        rise in prop_oneof![0.001f64..0.3, 0.3f64..4.0, 4.0f64..15.0],
        width in prop_oneof![Just(None), (0.05f64..4.0).prop_map(Some)],
        shape in prop_oneof![Just(Shape::Straight), Just(Shape::L), Just(Shape::U)],
        right in any::<bool>(),
        support in prop_oneof![Just(Support::Stringers), Just(Support::Solid), Just(Support::Hung)],
        nosing in prop_oneof![Just(0.0), 0.0f64..0.05],
        count in prop_oneof![Just(None), (1u32..90).prop_map(Some)],
        going in prop_oneof![Just(None), (0.02f64..1.5).prop_map(Some)],
        after in prop_oneof![Just(None), (0u32..90).prop_map(Some)],
        gap in prop_oneof![Just(0.1), 0.0f64..3.0],
        thick in prop_oneof![Just(None), (0.0005f64..0.5).prop_map(Some)],
        open in any::<bool>(),
        rules in prop_oneof![Just("none"), Just("irc"), Just("ibc")],
        slab_thickness in 0.01f64..3.0,
        angle in 0.0f64..6.2832,
        infill in prop_oneof![Just(Infill::Balusters), Just(Infill::Panel), Just(Infill::Rails), Just(Infill::None)],
        from in prop_oneof![Just(0.0), -50.0f64..50.0],
    ) {
        let spec = StairSpec {
            shape,
            turn: if right { Turn::Right } else { Turn::Left },
            width,
            nosing: if support == Support::Solid { 0.0 } else { nosing },
            riser_count: count,
            going,
            landing_after: after,
            gap,
            ..StairSpec::new(from, from + rise)
        };
        let f = Form { support, open_risers: open, tread_thickness: thick };
        let _ = try_build(&spec, rules, &f, slab_thickness, V2::new(angle.cos(), angle.sin()), infill);
    }
}
