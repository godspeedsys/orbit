//! The lowest floor (4.7 rules 4 and 5), place by place: walls that stand on the level beside walls that come up from below,
//! which rooms a floor with an `at` takes when no wall says its top, and what is said when it takes none. Areas and corners
//! are worked out by hand; every plan is solved in four positions.

mod plan_support;

use orbit_core::diag::codes;
use orbit_core::ids::InstId;
use orbit_core::kernel::Region2;
use orbit_core::kinds::plan::{FloorOnLevel, FloorProblem, LevelSolved, MemberOpening, NoOutline};
use orbit_core::kinds::PlanMember;
use orbit_core::num::V2;
use orbit_core::value::Path2;
use plan_support::*;
use proptest::prelude::*;

type Pts<'a> = &'a [(f64, f64)];

const HOUSE: Pts = &[(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)];

fn total(s: &LevelSolved, floor: u128) -> f64 {
    parts(s, floor).iter().map(|p| area_of(p)).sum()
}

#[track_caller]
fn is_area(t: &Turn, s: &LevelSolved, floor: u128, want: f64) {
    let got = total(s, floor);
    assert!(
        (got - want).abs() < 1e-3,
        "{}: {got} m2 and not {want}: {:?}",
        t.name,
        s.problems
    );
}

#[track_caller]
fn one(s: &LevelSolved, floor: u128) -> std::sync::Arc<Path2> {
    assert_eq!(s.problems, []);
    let p = parts(s, floor);
    assert_eq!(p.len(), 1, "{p:?}");
    p[0].clone()
}

/// That no two of some floors lie over one another.
#[track_caller]
fn apart(t: &Turn, s: &LevelSolved) {
    let all: Vec<Region2> = s
        .plan
        .floors
        .iter()
        .map(|(_, p)| Region2::from_path(p).unwrap())
        .collect();
    for (i, a) in all.iter().enumerate() {
        for b in all.iter().skip(i + 1) {
            assert!(
                a.intersect(b).area() < 1e-3,
                "{}: two floors overlap",
                t.name
            );
        }
    }
}

fn dropped(f: FloorOnLevel, by: f64) -> FloorOnLevel {
    FloorOnLevel {
        top: f.top - by,
        ..f
    }
}

/// The four sides of the house as walls of their own, body inside, butted: south and north run through.
fn four() -> [WallSpec; 4] {
    [
        wall(1, &[(0.0, 0.0), (8.0, 0.0)]).body(Body::Left),
        wall(2, &[(8.0, 0.2), (8.0, 5.8)]).body(Body::Left),
        wall(3, &[(8.0, 6.0), (0.0, 6.0)]).body(Body::Left),
        wall(4, &[(0.0, 5.8), (0.0, 0.2)]).body(Body::Left),
    ]
}

// ---- Walls from below beside walls on the level ----

#[test]
fn a_downhill_wall_that_begins_lower_bounds_the_slab_on_its_side() {
    for t in TURNS {
        for top in [Some(2.7), None] {
            // With no top it is a stem wall, which ends at the ground level (4.5 rule 2).
            let mut walls = four();
            walls[0] = WallSpec {
                top,
                ..walls[0].clone().base(-1.0)
            };
            let s = on_ground(&members(&walls, &t), &[], &[auto(10, 0.0)]);
            let slab = one(&s, 10);
            is_outline(
                &t,
                &slab,
                &[(0.0, 0.2), (8.0, 0.2), (8.0, 6.0), (0.0, 6.0)],
                &[],
            );
            assert!(s.plan.regions[0].bounded_by.contains(&(InstId(1), 0)));
            assert_eq!(s.plan.regions[0].bounded_by.len(), 4);
        }
    }
}

#[test]
fn a_cellar_under_half_of_the_house() {
    // The cellar is the west half, 4.2 m to its outer face. Its floor above fits between its walls; the rest of the slab
    // is on grade, against the cellar's east wall and out under the walls of the house.
    for t in TURNS {
        let cellar = shell(1, 0.0, 0.0, 4.2, 6.0).base(-2.7);
        let m = members(&[cellar, shell(2, 0.0, 0.0, 8.0, 6.0)], &t);
        let s = on_ground(&m, &[], &[auto(10, 0.0)]);
        assert_eq!(s.problems, []);
        let two = parts(&s, 10);
        assert_eq!(two.len(), 2, "{}", t.name);
        is_area(&t, &s, 10, 3.8 * 5.6 + 3.8 * 6.0);
        apart(&t, &s);
        assert_eq!(s.plan.regions.len(), 2);
        // Each can be given to a floor of its own.
        let floors = [
            auto_at(10, 0.0, (1.0, 1.0), &t),
            auto_at(11, 0.0, (6.0, 1.0), &t),
        ];
        let s = on_ground(&m, &[], &floors);
        is_outline(
            &t,
            &one(&s, 10),
            &[(0.2, 0.2), (4.0, 0.2), (4.0, 5.8), (0.2, 5.8)],
            &[],
        );
        is_outline(
            &t,
            &one(&s, 11),
            &[(4.2, 0.0), (8.0, 0.0), (8.0, 6.0), (4.2, 6.0)],
            &[],
        );
    }
}

#[test]
fn an_upper_floor_carries_the_walls_that_stand_out_past_those_below() {
    // The upper storey is 1 m deeper to the south: a jetty.
    for t in TURNS {
        let up = shell(2, 0.0, -1.0, 8.0, 7.0).on(LOFT, 2.7);
        let m = members(&[shell(1, 0.0, 0.0, 8.0, 6.0), up.clone()], &t);
        let s = on_loft(&m, &[], &[auto(10, 2.7)]);
        assert_eq!(s.problems, [], "{}", t.name);
        is_area(&t, &s, 10, 7.6 * 5.6 + 8.0 * 1.0);
        apart(&t, &s);
        // An upper storey that stands within the lower one changes nothing of the floor under it, whatever its tops.
        for top in [None, Some(5.4)] {
            let inner = WallSpec {
                top,
                ..shell(2, 2.0, 1.0, 4.0, 3.0).on(LOFT, 2.7)
            };
            let m = members(&[shell(1, 0.0, 0.0, 8.0, 6.0), inner], &t);
            let s = on_loft(&m, &[], &[auto(10, 2.7)]);
            is_outline(
                &t,
                &one(&s, 10),
                &[(0.2, 0.2), (7.8, 0.2), (7.8, 5.8), (0.2, 5.8)],
                &[],
            );
            assert_eq!(s.plan.regions.len(), 1);
        }
    }
}

#[test]
fn an_upper_storey_that_stands_on_the_lower_adds_no_floor_of_its_own() {
    for t in TURNS {
        for (by, thickness) in [(0.0, 0.2), (0.05, 0.1), (0.0, 0.1), (-0.05, 0.3)] {
            let up = shell(2, by, by, 8.0 - 2.0 * by, 6.0 - 2.0 * by)
                .thick(thickness)
                .on(LOFT, 2.7);
            let part = wall(3, &[(5.0, 0.2), (5.0, 5.8)]).on(LOFT, 2.7).top(5.4);
            let m = members(&[shell(1, 0.0, 0.0, 8.0, 6.0), up, part], &t);
            let s = on_loft(&m, &[], &[auto(10, 2.7)]);
            is_outline(
                &t,
                &one(&s, 10),
                &[(0.2, 0.2), (7.8, 0.2), (7.8, 5.8), (0.2, 5.8)],
                &[],
            );
        }
    }
}

#[test]
fn a_retaining_wall_that_runs_on_from_a_corner_bounds_nothing_more() {
    for t in TURNS {
        let along = wall(2, &[(8.0, 6.0), (14.0, 6.0)])
            .body(Body::Left)
            .base(-1.0)
            .top(0.5);
        let m = members(&[shell(1, 0.0, 0.0, 8.0, 6.0), along], &t);
        let s = on_ground(&m, &[], &[auto(10, 0.0)]);
        is_outline(&t, &one(&s, 10), HOUSE, &[]);
    }
}

#[derive(Clone, Debug)]
struct Sloping {
    size: (f64, f64),
    below: [bool; 4],
    /// how far south and north walls run on past the corners
    past: f64,
    thickness: f64,
    turn: (f64, f64, f64),
}

fn sloping() -> impl Strategy<Value = Sloping> {
    (
        (2.0f64..9.0, 2.0f64..9.0),
        any::<[bool; 4]>(),
        prop_oneof![Just(0.0), 0.5f64..3.0],
        0.08f64..0.6,
        (0.0f64..6.3, -50.0f64..50.0, -50.0f64..50.0),
    )
        .prop_map(|(size, below, past, thickness, turn)| Sloping {
            size,
            below,
            past,
            thickness,
            turn,
        })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 96, failure_persistence: None, ..ProptestConfig::default() })]

    /// A house on a slope, its walls along centre lines: on each side the slab runs to the outer face of a wall that stands
    /// on the level, and to the inner face of one that comes up from below, whichever those are.
    #[test]
    fn a_house_on_a_slope(h in sloping()) {
        let ((w, d), off, far) = (h.size, h.thickness / 2.0, h.past);
        let t = Turn { name: "random", by: h.turn.0, to: V2::new(h.turn.1, h.turn.2) };
        let sides = [
            wall(1, &[(-far, 0.0), (w + far, 0.0)]),
            wall(2, &[(w, 0.0), (w, d)]),
            wall(3, &[(w + far, d), (-far, d)]),
            wall(4, &[(0.0, d), (0.0, 0.0)]),
        ];
        let walls: Vec<WallSpec> = sides
            .into_iter()
            .zip(h.below)
            .map(|(s, b)| if b { s.base(-1.0).top(2.4) } else { s.top(2.4) }.thick(h.thickness))
            .collect();
        let s = on_ground(&members(&walls, &t), &[], &[auto(10, 0.0)]);
        prop_assert_eq!(&s.problems, &[]);
        let out = |i: usize| if h.below[i] { -off } else { off };
        let want = (w + out(1) + out(3)) * (d + out(0) + out(2));
        let got = total(&s, 10);
        prop_assert!((got - want).abs() < 1e-3, "{} m2 and not {}", got, want);
        prop_assert_eq!(parts(&s, 10).len(), 1);
    }
}

// ---- Which rooms an `at` takes when no wall says its top ----

/// The house with a partition at x = 5 and a garage against its east wall, flush with it, and no top anywhere.
fn house_and_garage(t: &Turn) -> Vec<PlanMember> {
    members(
        &[
            shell(1, 0.0, 0.0, 8.0, 6.0),
            wall(2, &[(5.0, 0.2), (5.0, 5.8)]),
            wall(3, &[(8.0, 0.0), (12.0, 0.0), (12.0, 6.0), (8.0, 6.0)]).body(Body::Left),
        ],
        t,
    )
}

const GARAGE: Pts = &[(8.0, 0.0), (12.0, 0.0), (12.0, 6.0), (8.0, 6.0)];

#[test]
fn a_room_goes_with_what_is_behind_a_partition_and_not_with_the_garage() {
    for t in TURNS {
        let m = house_and_garage(&t);
        let low = dropped(auto_at(11, 0.0, (10.0, 3.0), &t), 0.15);
        // The kitchen, from x = 5, is between the two and nobody's `at` is in it.
        for main in [auto_at(10, 0.0, (1.0, 1.0), &t), auto(10, 0.0)] {
            for floors in [[main.clone(), low.clone()], [low.clone(), main.clone()]] {
                let s = on_ground(&m, &[], &floors);
                assert_eq!(s.problems, [], "{}", t.name);
                is_outline(&t, &one(&s, 10), HOUSE, &[]);
                is_outline(&t, &one(&s, 11), GARAGE, &[]);
            }
        }
        // One floor alone still runs under all of it, with an `at` or without.
        for f in [auto(10, 0.0), auto_at(10, 0.0, (10.0, 3.0), &t)] {
            let s = on_ground(&m, &[], &[f]);
            is_outline(
                &t,
                &one(&s, 10),
                &[(0.0, 0.0), (12.0, 0.0), (12.0, 6.0), (0.0, 6.0)],
                &[],
            );
        }
        // Two in the house: the partition is what is between them, and it goes to the higher.
        let floors = [
            dropped(auto_at(10, 0.0, (1.0, 1.0), &t), 0.1),
            auto_at(11, 0.0, (6.0, 1.0), &t),
        ];
        let s = on_ground(&m, &[], &floors);
        assert_eq!(s.problems, [], "{}", t.name);
        is_area(&t, &s, 10, 4.9 * 6.0);
        is_area(&t, &s, 11, 7.1 * 6.0);
        apart(&t, &s);
    }
}

#[test]
fn a_written_garage_slab_leaves_the_house_to_the_other_floor() {
    for t in TURNS {
        let m = house_and_garage(&t);
        let drive = written(11, -0.15, rect(8.0, 0.0, 4.0, 6.0, &t));
        for main in [auto(10, 0.0), auto_at(10, 0.0, (1.0, 1.0), &t)] {
            let s = on_ground(&m, &[], &[main, drive.clone()]);
            is_outline(&t, &one(&s, 10), HOUSE, &[]);
            apart(&t, &s);
        }
    }
}

#[test]
fn an_open_mouth_makes_one_region_of_two_rooms() {
    for t in TURNS {
        let m = house_and_garage(&t);
        let mouth = MemberOpening {
            member: InstId(1),
            seg: 1,
            from: 1.0,
            to: 4.0,
            bottom: 0.0,
            top: None,
        };
        let floors = [
            auto_at(10, 0.0, (6.0, 1.0), &t),
            auto_at(11, -0.15, (10.0, 3.0), &t),
        ];
        let s = on_ground(&m, &[mouth], &floors);
        let why = NoOutline::SameRegion {
            first: InstId(10),
            over: None,
        };
        assert_eq!(
            s.problems,
            [FloorProblem {
                floor: InstId(11),
                why
            }],
            "{}",
            t.name
        );
        let d = s.problems[0].diag(|i| format!("f{}", i.0));
        assert_eq!(d.code, codes::E_FLOOR_DUP);
        assert!(
            d.message.contains("`f11`") && d.message.contains("`f10`"),
            "{}",
            d.message
        );
        assert!(d.notes.iter().all(|n| !n.1.contains("give each an `at`")));
    }
}

#[test]
fn an_upper_floor_over_a_partition_says_which_wall_is_to_divide_it() {
    // Rule 3: the floor runs over a wall with no top. Two that ask for its two sides are told so.
    for t in TURNS {
        let m = members(
            &[
                shell(1, 0.0, 0.0, 8.0, 6.0),
                wall(2, &[(4.0, 0.2), (4.0, 5.8)]),
            ],
            &t,
        );
        let floors = [
            auto_at(10, 2.7, (1.0, 1.0), &t),
            auto_at(11, 2.7, (7.0, 1.0), &t),
        ];
        let s = on_loft(&m, &[], &floors);
        let why = NoOutline::SameRegion {
            first: InstId(10),
            over: Some(InstId(2)),
        };
        assert_eq!(
            s.problems,
            [FloorProblem {
                floor: InstId(11),
                why
            }],
            "{}",
            t.name
        );
        let d = s.problems[0].diag(|i| format!("b{}", i.0));
        assert_eq!(d.code, codes::E_FLOOR_DUP);
        assert!(d.message.contains("`b2`"), "{}", d.message);
        assert!(d.notes[0].1.contains("`top` of `b2`"), "{:?}", d.notes);
    }
}

#[test]
fn an_upper_floor_over_a_house_and_its_garage_has_no_notch_at_the_corners() {
    for t in TURNS {
        let s = on_loft(&house_and_garage(&t), &[], &[auto(10, 2.7)]);
        is_outline(
            &t,
            &one(&s, 10),
            &[(0.2, 0.2), (11.8, 0.2), (11.8, 5.8), (0.2, 5.8)],
            &[],
        );
    }
}

// ---- Places within places ----

#[test]
fn a_court_that_no_floor_asks_for_is_left_open() {
    for t in TURNS {
        let hall = shell(1, 0.0, 0.0, 10.0, 8.0).top(3.0);
        let court = shell(2, 4.0, 3.0, 2.0, 2.0).top(3.0);
        let m = members(&[hall, court], &t);
        let s = on_ground(&m, &[], &[auto_at(10, 0.0, (1.0, 1.0), &t)]);
        let outer = [(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
        // Out under the walls of the court, to their far faces.
        let hole: Pts = &[(4.2, 3.2), (4.2, 4.8), (5.8, 4.8), (5.8, 3.2)];
        is_outline(&t, &one(&s, 10), &outer, &[hole]);
        // The floor that takes everything takes it too.
        let s = on_ground(&m, &[], &[auto(10, 0.0)]);
        is_area(&t, &s, 10, 80.0);
    }
}

#[test]
fn a_floor_round_a_room_in_the_inner_corner_of_an_l() {
    // The room's own floor reaches the inner corner of the L, (4, 4), from which the outside runs out. The floor round it
    // goes round the other three sides and touches itself at that corner, which no path does, so it is in parts that lie
    // against one another.
    for t in TURNS {
        let house = ring(
            1,
            &[
                (0.0, 0.0),
                (8.0, 0.0),
                (8.0, 4.0),
                (4.0, 4.0),
                (4.0, 8.0),
                (0.0, 8.0),
            ],
        );
        let room = shell(2, 1.9, 1.9, 2.1, 2.1);
        let m = members(&[house, room], &t);
        let floors = [
            auto_at(10, 0.0, (3.0, 3.0), &t),
            auto_at(11, -0.1, (1.0, 1.0), &t),
        ];
        let s = on_ground(&m, &[], &floors);
        assert_eq!(s.problems, [], "{}", t.name);
        is_outline(
            &t,
            &one(&s, 10),
            &[(1.9, 1.9), (4.0, 1.9), (4.0, 4.0), (1.9, 4.0)],
            &[],
        );
        is_area(&t, &s, 11, 48.0 - 2.1 * 2.1);
        apart(&t, &s);
        for p in parts(&s, 11) {
            assert!(p.normalise().is_ok(), "{}", t.name);
        }
        // Where they lie against one another there is no edge to stand a parapet on.
        for (floor, free) in &s.plan.free_edges {
            assert_eq!(free, &[], "{}: {floor:?}", t.name);
        }
    }
}

// ---- The point ----

#[test]
fn an_at_on_the_outer_corner_or_face_is_in_the_region() {
    for t in TURNS {
        let m = house_and_garage(&t);
        for at in [(0.0, 0.0), (0.0, 3.0), (5.0, 3.0), (4.95, 0.1), (3.0, 6.0)] {
            let s = on_ground(&m, &[], &[auto_at(10, 0.0, at, &t)]);
            assert_eq!(s.problems, [], "{} {at:?}", t.name);
            is_area(&t, &s, 10, 72.0);
        }
    }
}

#[test]
fn an_at_in_no_region_says_so() {
    let name = |i: InstId| format!("b{}", i.0);
    for t in TURNS {
        let garden = wall(2, &[(20.0, 0.0), (20.0, 6.0)]);
        let m = members(&[shell(1, 0.0, 0.0, 8.0, 6.0).top(5.4), garden], &t);
        // Beside the house; and in the garden wall, which has no slab under it.
        for (at, wall) in [((12.0, -9.0), None), ((20.0, 3.0), Some(InstId(2)))] {
            let s = on_ground(&m, &[], &[auto_at(10, 0.0, at, &t)]);
            let why = NoOutline::Elsewhere { wall };
            assert_eq!(
                s.problems,
                [FloorProblem {
                    floor: InstId(10),
                    why
                }],
                "{}",
                t.name
            );
            let d = s.problems[0].diag(name);
            assert_eq!(d.code, codes::E_FLOOR_OUTLINE);
            assert!(d.message.contains("`at` of `b10`"), "{}", d.message);
            assert!(!d.message.contains("no walls enclose"), "{}", d.message);
            assert_eq!(d.message.contains("`b2`"), wall.is_some(), "{}", d.message);
        }
        // An upper floor fits inside the walls, so a point on one is in no region.
        let s = on_loft(&m, &[], &[auto_at(10, 2.7, (0.1, 3.0), &t)]);
        let why = NoOutline::Elsewhere {
            wall: Some(InstId(1)),
        };
        assert_eq!(
            s.problems,
            [FloorProblem {
                floor: InstId(10),
                why
            }],
            "{}",
            t.name
        );
    }
}

// ---- Ends that stand half clear of a corner ----

#[test]
fn a_wall_that_meets_the_corner_of_a_butted_house_leaves_no_tab() {
    for t in TURNS {
        let mut walls: Vec<WallSpec> = four().into_iter().map(|w| w.top(3.0)).collect();
        walls.push(wall(5, &[(8.0, 0.0), (12.0, 0.0), (12.0, 6.0), (8.0, 6.0)]).top(3.0));
        let floors = [
            auto_at(10, 0.0, (1.0, 1.0), &t),
            auto_at(11, -0.15, (10.0, 3.0), &t),
        ];
        let s = on_ground(&members(&walls, &t), &[], &floors);
        is_outline(&t, &one(&s, 10), HOUSE, &[]);
        is_outline(
            &t,
            &one(&s, 11),
            &[(8.0, -0.1), (12.1, -0.1), (12.1, 6.1), (8.0, 6.1)],
            &[],
        );
    }
}
