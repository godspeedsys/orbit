//! Level plans (4.7): what walls enclose, and the outline each floor of a level gets. Every plan is solved as drawn, off
//! the lattice, turned 30 degrees and turned obliquely far from the origin; the corners expected are worked out by hand.

mod plan_support;

use orbit_core::diag::{codes, Severity};
use orbit_core::ids::InstId;
use orbit_core::kernel::PathError;
use orbit_core::kinds::plan::{
    level_plan, FloorOnLevel, LevelInput, LevelSolved, MemberOpening, NoOutline,
};
use orbit_core::kinds::PlanMember;
use orbit_core::num::V2;
use plan_support::*;

type Pts<'a> = &'a [(f64, f64)];

const SHELL: Pts = &[(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)];
const INNER: Pts = &[(0.2, 0.2), (7.8, 0.2), (7.8, 5.8), (0.2, 5.8)];

/// The outline of a floor that must have exactly one part and no complaint.
#[track_caller]
fn only(s: &LevelSolved, floor: u128) -> std::sync::Arc<orbit_core::value::Path2> {
    assert_eq!(s.problems, []);
    let p = parts(s, floor);
    assert_eq!(p.len(), 1, "{p:?}");
    p[0].clone()
}

fn near(a: V2, b: V2) -> bool {
    (a - b).length() < 1e-4
}

fn house(top: Option<f64>) -> WallSpec {
    WallSpec {
        top,
        ..shell(1, 0.0, 0.0, 8.0, 6.0)
    }
}

// ---- One rectangle ----

#[test]
fn a_rectangle_of_four_walls_encloses_one_region() {
    for t in TURNS {
        let m = members(&[house(Some(3.6))], &t);
        // Rule 3: an upper floor fits against the inside faces.
        let up = on_loft(&m, &[], &[auto(10, 2.7)]);
        let deck = only(&up, 10);
        is_outline(&t, &deck, INNER, &[]);
        assert_eq!(labels(&deck), ["south", "east", "north", "west"]);
        assert_eq!(up.plan.regions.len(), 1);
        assert_eq!(up.plan.regions[0].outline, deck);
        assert_eq!(up.plan.level, LOFT);
        let one = InstId(1);
        assert_eq!(
            up.plan.regions[0].bounded_by,
            [(one, 0), (one, 1), (one, 2), (one, 3)]
        );
        assert_eq!(up.plan.interior, []);

        // Rule 4: the lowest runs out under the walls.
        let down = on_ground(&m, &[], &[auto(10, 0.0)]);
        let slab = only(&down, 10);
        is_outline(&t, &slab, SHELL, &[]);
        assert_eq!(labels(&slab), ["south", "east", "north", "west"]);
    }
}

#[test]
fn an_outer_wall_with_an_automatic_top_bounds_the_floor_at_its_head() {
    for t in TURNS {
        let m = members(&[house(None)], &t);
        let s = on_loft(&m, &[], &[auto(10, 2.7)]);
        is_outline(&t, &only(&s, 10), INNER, &[]);
        assert_eq!(s.plan.interior, []);
    }
}

#[test]
fn an_outline_runs_on_the_very_faces_of_the_walls() {
    // Not a lattice step beside them: the plane of the slab's edge is then that of the wall's face.
    let t = TURNS[2];
    let s = on_loft(&members(&[house(Some(3.6))], &t), &[], &[auto(10, 2.7)]);
    let deck = only(&s, 10);
    for (p, want) in deck.pts.iter().zip(INNER) {
        assert!((*p - t.of(v(want.0, want.1))).length() < 1e-12, "{p:?}");
    }
}

#[test]
fn four_separate_walls_close_their_corners() {
    // Drawn corner to corner along their centre lines, 200 mm thick. Each end goes on to the far face of the other, so
    // the slab under them has whole corners.
    let four = |short: f64| {
        [
            wall(1, &[(0.0, 0.0), (8.0, 0.0)]),
            wall(2, &[(8.0, short), (8.0, 6.0 - short)]),
            wall(3, &[(8.0, 6.0), (0.0, 6.0)]),
            wall(4, &[(0.0, 6.0 - short), (0.0, short)]),
        ]
        .map(|w| w.top(3.6))
    };
    let inner = [(0.1, 0.1), (7.9, 0.1), (7.9, 5.9), (0.1, 5.9)];
    let outer = [(-0.1, -0.1), (8.1, -0.1), (8.1, 6.1), (-0.1, 6.1)];
    for t in TURNS {
        // The same with the two side walls 8 mm short of the faces they should reach.
        for short in [0.0, 0.1, 0.108] {
            let m = members(&four(short), &t);
            is_outline(
                &t,
                &only(&on_loft(&m, &[], &[auto(10, 2.7)]), 10),
                &inner,
                &[],
            );
            is_outline(
                &t,
                &only(&on_ground(&m, &[], &[auto(10, 0.0)]), 10),
                &outer,
                &[],
            );
        }
    }
}

#[test]
fn walls_that_meet_at_an_oblique_corner_close_it() {
    // A right-angled triangle with legs of 6 m, its three walls apart. Inside 100 mm of each centre line.
    let r = 2f64.sqrt();
    for t in TURNS {
        let m = members(
            &[
                wall(1, &[(0.0, 0.0), (6.0, 0.0)]).top(3.6),
                wall(2, &[(6.0, 0.0), (0.0, 6.0)]).top(3.6),
                wall(3, &[(0.0, 6.0), (0.0, 0.0)]).top(3.6),
            ],
            &t,
        );
        let s = on_loft(&m, &[], &[auto(10, 2.7)]);
        let far = 6.0 - 0.1 - 0.1 * r;
        is_outline(
            &t,
            &only(&s, 10),
            &[(0.1, 0.1), (far, 0.1), (0.1, far)],
            &[],
        );
    }
}

// ---- L, T and U ----

/// (outer corners, the same moved 200 mm in)
const PLANS: [(&str, Pts, Pts); 3] = [
    (
        "L",
        &[
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 4.0),
            (5.0, 4.0),
            (5.0, 9.0),
            (0.0, 9.0),
        ],
        &[
            (0.2, 0.2),
            (9.8, 0.2),
            (9.8, 3.8),
            (4.8, 3.8),
            (4.8, 8.8),
            (0.2, 8.8),
        ],
    ),
    (
        "T",
        &[
            (4.0, 0.0),
            (7.0, 0.0),
            (7.0, 5.0),
            (11.0, 5.0),
            (11.0, 9.0),
            (0.0, 9.0),
            (0.0, 5.0),
            (4.0, 5.0),
        ],
        &[
            (4.2, 0.2),
            (6.8, 0.2),
            (6.8, 5.2),
            (10.8, 5.2),
            (10.8, 8.8),
            (0.2, 8.8),
            (0.2, 5.2),
            (4.2, 5.2),
        ],
    ),
    (
        "U",
        &[
            (0.0, 0.0),
            (12.0, 0.0),
            (12.0, 8.0),
            (8.0, 8.0),
            (8.0, 4.0),
            (4.0, 4.0),
            (4.0, 8.0),
            (0.0, 8.0),
        ],
        &[
            (0.2, 0.2),
            (11.8, 0.2),
            (11.8, 7.8),
            (8.2, 7.8),
            (8.2, 3.8),
            (3.8, 3.8),
            (3.8, 7.8),
            (0.2, 7.8),
        ],
    ),
];

#[test]
fn l_t_and_u_plans() {
    for (name, outer, inner) in PLANS {
        for t in TURNS {
            for top in [Some(5.4), None] {
                let m = members(
                    &[WallSpec {
                        top,
                        ..ring(1, outer)
                    }],
                    &t,
                );
                println!("{name} {}", t.name);
                is_outline(
                    &t,
                    &only(&on_loft(&m, &[], &[auto(10, 2.7)]), 10),
                    inner,
                    &[],
                );
                is_outline(
                    &t,
                    &only(&on_ground(&m, &[], &[auto(10, 0.0)]), 10),
                    outer,
                    &[],
                );
            }
        }
    }
}

// ---- Partitions ----

#[test]
fn a_partition_with_no_top_is_covered_and_a_tall_one_divides() {
    for t in TURNS {
        // From inside face to inside face, and from centre line to centre line of the shell: the same plan.
        for (y0, y1) in [(0.2, 5.8), (0.1, 5.9), (0.208, 5.795)] {
            let p = wall(2, &[(5.0, y0), (5.0, y1)]);
            let m = members(&[house(Some(3.6)), p.clone()], &t);
            let s = on_loft(&m, &[], &[auto(10, 2.7)]);
            is_outline(&t, &only(&s, 10), INNER, &[]);
            assert_eq!(s.plan.interior, [(InstId(2), 0)]);
            assert_eq!(s.plan.regions.len(), 1);
            // It is not round the region: the floor lies on it.
            assert!(s.plan.regions[0]
                .bounded_by
                .iter()
                .all(|(i, _)| *i == InstId(1)));

            let m = members(&[house(Some(3.6)), p.top(3.6)], &t);
            let s = on_loft(&m, &[], &[auto(10, 2.7)]);
            assert_eq!(s.problems, []);
            assert_eq!(s.plan.interior, []);
            let two = parts(&s, 10);
            assert_eq!(two.len(), 2);
            assert_eq!(s.plan.regions.len(), 2);
            let mut halves = two;
            halves.sort_by(|a, b| area_of(b).total_cmp(&area_of(a)));
            is_outline(
                &t,
                &halves[0],
                &[(0.2, 0.2), (4.9, 0.2), (4.9, 5.8), (0.2, 5.8)],
                &[],
            );
            is_outline(
                &t,
                &halves[1],
                &[(5.1, 0.2), (7.8, 0.2), (7.8, 5.8), (5.1, 5.8)],
                &[],
            );
            for r in &s.plan.regions {
                assert!(r.bounded_by.contains(&(InstId(2), 0)));
            }
        }
    }
}

#[test]
fn a_partition_stands_on_the_lowest_floor_whatever_its_top() {
    for t in TURNS {
        for top in [None, Some(3.6)] {
            let p = WallSpec {
                top,
                ..wall(2, &[(5.0, 0.2), (5.0, 5.8)])
            };
            let m = members(&[house(Some(3.6)), p], &t);
            let s = on_ground(&m, &[], &[auto(10, 0.0)]);
            is_outline(&t, &only(&s, 10), SHELL, &[]);
        }
    }
}

#[test]
fn partitions_that_meet_leave_no_post_in_the_floor() {
    // A wall across the house with others against both of its sides, not opposite one another, and a crossing.
    for t in TURNS {
        let m = members(
            &[
                house(Some(3.6)),
                wall(2, &[(0.2, 3.0), (7.8, 3.0)]),
                wall(3, &[(2.5, 3.1), (2.5, 5.8)]),
                wall(4, &[(4.0, 0.2), (4.0, 2.9)]).thick(0.1),
                wall(5, &[(6.0, 0.2), (6.0, 5.8)]),
            ],
            &t,
        );
        let s = on_loft(&m, &[], &[auto(10, 2.7)]);
        is_outline(&t, &only(&s, 10), INNER, &[]);
        assert_eq!(
            s.plan.interior,
            [2, 3, 4, 5].map(|i| (InstId(i), 0)).to_vec()
        );
    }
}

#[test]
fn a_room_in_the_middle_is_covered_and_a_shaft_is_a_hole() {
    let room = shell(2, 3.0, 2.0, 2.0, 2.0);
    for t in TURNS {
        let m = members(&[house(Some(3.6)), room.clone()], &t);
        let s = on_loft(&m, &[], &[auto(10, 2.7)]);
        is_outline(&t, &only(&s, 10), INNER, &[]);
        assert_eq!(s.plan.interior.len(), 4);

        let m = members(&[house(Some(3.6)), room.clone().top(3.6)], &t);
        let s = on_loft(
            &m,
            &[],
            &[
                auto_at(10, 2.7, (1.0, 1.0), &t),
                auto_at(11, 2.7, (4.0, 3.0), &t),
            ],
        );
        assert_eq!(s.problems, []);
        let hole: Pts = &[(3.0, 2.0), (3.0, 4.0), (5.0, 4.0), (5.0, 2.0)];
        is_outline(&t, &parts(&s, 10)[0], INNER, &[hole]);
        is_outline(
            &t,
            &parts(&s, 11)[0],
            &[(3.2, 2.2), (4.8, 2.2), (4.8, 3.8), (3.2, 3.8)],
            &[],
        );
    }
}

#[test]
fn a_wall_that_is_outer_for_a_part_of_its_length() {
    // An L in two rectangles: the long west wall runs up beside both, the wall between them (y = 4) is inside as far as
    // x = 5 and outside from there on.
    let walls = |top: Option<f64>| {
        [
            wall(1, &[(0.0, 9.0), (0.0, 0.0), (10.0, 0.0), (10.0, 4.0)]),
            wall(2, &[(0.0, 4.0), (10.0, 4.0)]),
            wall(3, &[(5.0, 4.0), (5.0, 9.0), (0.0, 9.0)]),
        ]
        .map(|w| WallSpec { top, ..w })
    };
    let whole: Pts = &[
        (0.1, 0.1),
        (9.9, 0.1),
        (9.9, 3.9),
        (4.9, 3.9),
        (4.9, 8.9),
        (0.1, 8.9),
    ];
    for t in TURNS {
        let s = on_loft(&members(&walls(None), &t), &[], &[auto(10, 2.7)]);
        is_outline(&t, &only(&s, 10), whole, &[]);
        assert_eq!(s.plan.interior, [(InstId(2), 0)]);
        let s = on_loft(&members(&walls(Some(3.0)), &t), &[], &[auto(10, 2.7)]);
        assert_eq!(parts(&s, 10).len(), 2);
    }
}

#[test]
fn a_wall_between_two_houses_whose_end_shows_outside() {
    // The wall between runs out to the street; the fronts stop against its two sides. A floor over both must not run out
    // through its end.
    for t in TURNS {
        let m = members(
            &[
                wall(1, &[(4.0, 0.0), (4.0, 6.0)]),
                wall(2, &[(3.9, 0.1), (0.1, 0.1), (0.1, 5.9), (3.9, 5.9)]),
                wall(3, &[(4.1, 0.1), (7.9, 0.1), (7.9, 5.9), (4.1, 5.9)]),
            ],
            &t,
        );
        let s = on_loft(&m, &[], &[auto(10, 2.7)]);
        is_outline(&t, &only(&s, 10), INNER, &[]);
        assert_eq!(s.plan.interior, [(InstId(1), 0)]);
    }
}

// ---- Masses ----

#[test]
fn a_mass_bounds_every_floor_that_it_passes() {
    let breast: Pts = &[(3.0, 5.0), (4.5, 5.0), (4.5, 5.8), (3.0, 5.8)];
    let core: Pts = &[(3.0, 2.0), (5.0, 2.0), (5.0, 4.0), (3.0, 4.0)];
    for t in TURNS {
        let mut m = members(&[house(Some(3.6))], &t);
        m.push(mass(7, breast, 0.0, 6.0, &t));
        let s = on_loft(&m, &[], &[auto(10, 2.7)]);
        let notched = [
            (0.2, 0.2),
            (7.8, 0.2),
            (7.8, 5.8),
            (4.5, 5.8),
            (4.5, 5.0),
            (3.0, 5.0),
            (3.0, 5.8),
            (0.2, 5.8),
        ];
        let deck = only(&s, 10);
        is_outline(&t, &deck, &notched, &[]);
        // Numbered along the wall's travel, east to west, wherever the outline starts.
        let names = labels(&deck);
        let at = |n: &str| t.back(deck.pts[names.iter().position(|l| *l == n).unwrap()]);
        assert!(near(at("north_1"), v(7.8, 5.8)), "{names:?}");
        assert!(near(at("north_2"), v(3.0, 5.8)), "{names:?}");
        assert!(s.plan.regions[0].bounded_by.contains(&(InstId(7), 0)));

        let mut m = members(&[house(Some(3.6))], &t);
        m.push(mass(7, core, 0.0, 6.0, &t));
        let s = on_loft(&m, &[], &[auto(10, 2.7)]);
        let hole: Pts = &[(3.0, 2.0), (3.0, 4.0), (5.0, 4.0), (5.0, 2.0)];
        is_outline(&t, &only(&s, 10), INNER, &[hole]);
        // It stands on the ground slab.
        let s = on_ground(&m, &[], &[auto(10, 0.0)]);
        is_outline(&t, &only(&s, 10), SHELL, &[]);
        // Founded below it, it rises through, and the walls that stand on the level still say where the slab ends.
        m[1].base = -0.4;
        let s = on_ground(&m, &[], &[auto(10, 0.0)]);
        is_outline(&t, &only(&s, 10), SHELL, &[hole]);
    }
}

// ---- Wings and openings ----

/// A 10 by 8 m house with a bay 4 m wide and 1.2 m proud of its south side, and the mouth between them.
fn bay(top: Option<f64>, t: &Turn) -> (Vec<PlanMember>, MemberOpening) {
    let main = shell(1, 0.0, 0.0, 10.0, 8.0).top(5.0);
    let bay = WallSpec {
        labels: ["near", "outer", "far", "-"].map(Some).to_vec(),
        body: Body::Left,
        top,
        ..wall(2, &[(3.0, 0.0), (3.0, -1.2), (7.0, -1.2), (7.0, 0.0)])
    };
    let mouth = MemberOpening {
        member: InstId(1),
        seg: 0,
        from: 3.2,
        to: 6.8,
        bottom: 0.0,
        top,
    };
    (members(&[main, bay], t), mouth)
}

#[test]
fn a_floor_runs_through_the_mouth_of_an_open_wing() {
    for t in TURNS {
        let (m, mut mouth) = bay(Some(5.0), &t);
        // Through the host's whole height, as for a wing as tall as its host.
        mouth.top = None;
        let through = [
            (0.2, 0.2),
            (3.2, 0.2),
            (3.2, -1.0),
            (6.8, -1.0),
            (6.8, 0.2),
            (9.8, 0.2),
            (9.8, 7.8),
            (0.2, 7.8),
        ];
        let s = on_loft(&m, &[mouth], &[auto(10, 2.7)]);
        let deck = only(&s, 10);
        is_outline(&t, &deck, &through, &[]);
        let mut names = labels(&deck);
        names.sort();
        assert_eq!(
            names,
            ["east", "far", "near", "north", "outer", "south_1", "south_2", "west"]
        );
        let at = names_at(&deck, &t);
        assert!(near(at("south_1"), v(0.2, 0.2)) && near(at("south_2"), v(6.8, 0.2)));

        let outer = [
            (0.0, 0.0),
            (3.0, 0.0),
            (3.0, -1.2),
            (7.0, -1.2),
            (7.0, 0.0),
            (10.0, 0.0),
            (10.0, 8.0),
            (0.0, 8.0),
        ];
        let s = on_ground(&m, &[mouth], &[auto(10, 0.0)]);
        is_outline(&t, &only(&s, 10), &outer, &[]);
        assert_eq!(s.plan.regions.len(), 1);
    }
}

fn names_at<'a>(p: &'a orbit_core::value::Path2, t: &'a Turn) -> impl Fn(&str) -> V2 + 'a {
    move |n| {
        let i = p.labels.iter().position(|l| l.as_deref() == Some(n));
        t.back(p.pts[i.unwrap()])
    }
}

#[test]
fn a_mouth_lets_a_floor_through_only_where_it_is_as_high_as_the_floor() {
    let inner: Pts = &[(0.2, 0.2), (9.8, 0.2), (9.8, 7.8), (0.2, 7.8)];
    let t = TURNS[0];
    // (the top of the mouth, whether a slab from 2.45 to 2.7 m passes)
    for (top, passes) in [(2.4, false), (2.6, false), (2.7, true), (3.0, true)] {
        let (m, mouth) = bay(Some(5.0), &t);
        let s = on_loft(
            &m,
            &[MemberOpening {
                top: Some(top),
                ..mouth
            }],
            &[auto(10, 2.7)],
        );
        assert_eq!(parts(&s, 10).len(), if passes { 1 } else { 2 }, "{top}");
        if !passes {
            assert!(parts(&s, 10).iter().any(|p| same_ring(
                &p.pts,
                &inner.iter().map(|(x, y)| v(*x, *y)).collect::<Vec<_>>()
            )));
        }
    }
    // One that starts at the floor's top, a way out to a balcony, leaves the wall under it to bound the floor.
    let m = members(&[house(Some(6.0))], &t);
    let door = MemberOpening {
        member: InstId(1),
        seg: 2,
        from: 3.0,
        to: 5.0,
        bottom: 2.7,
        top: Some(4.8),
    };
    is_outline(
        &t,
        &only(&on_loft(&m, &[door], &[auto(10, 2.7)]), 10),
        INNER,
        &[],
    );
    // On the lowest level an opening in an outer wall takes nothing from the slab under it.
    let door = MemberOpening {
        bottom: 0.0,
        top: Some(2.1),
        ..door
    };
    is_outline(
        &t,
        &only(&on_ground(&m, &[door], &[auto(10, 0.0)]), 10),
        SHELL,
        &[],
    );
}

/// The house, 5 m high, and a garage against its west side, 4 by 5 m and closed.
fn garage(main: Option<f64>, wing: Option<f64>, t: &Turn) -> Vec<PlanMember> {
    let garage = WallSpec {
        body: Body::Left,
        top: wing,
        ..wall(2, &[(0.0, 5.5), (-4.0, 5.5), (-4.0, 0.5), (0.0, 0.5)])
    };
    members(&[house(main), garage], t)
}

#[test]
fn a_garage_slab_with_its_own_drop_lies_beside_the_main_slab() {
    let beside: Pts = &[(-4.0, 0.5), (0.0, 0.5), (0.0, 5.5), (-4.0, 5.5)];
    let both: Pts = &[
        (0.0, 0.0),
        (8.0, 0.0),
        (8.0, 6.0),
        (0.0, 6.0),
        (0.0, 5.5),
        (-4.0, 5.5),
        (-4.0, 0.5),
        (0.0, 0.5),
    ];
    for t in TURNS {
        let m = garage(Some(5.0), Some(2.4), &t);
        let s = on_ground(&m, &[], &[auto(10, 0.0)]);
        is_outline(&t, &only(&s, 10), both, &[]);
        assert_eq!(s.plan.regions.len(), 2);

        // The wall between them stands on the higher slab, whichever is written first.
        let main = auto_at(10, 0.0, (4.0, 3.0), &t);
        let low = FloorOnLevel {
            top: -0.1,
            ..auto_at(11, 0.0, (-2.0, 3.0), &t)
        };
        for floors in [[main.clone(), low.clone()], [low.clone(), main.clone()]] {
            let s = on_ground(&m, &[], &floors);
            is_outline(&t, &only(&s, 10), SHELL, &[]);
            is_outline(&t, &only(&s, 11), beside, &[]);
        }
        // One `at` is enough: the other takes the rest.
        let s = on_ground(&m, &[], &[auto(10, 0.0), low.clone()]);
        is_outline(&t, &only(&s, 10), SHELL, &[]);
        is_outline(&t, &only(&s, 11), beside, &[]);

        // Raised, its top is above the base of the walls round it, which therefore pass it (rule 1): it fits between.
        let high = FloorOnLevel { top: 0.1, ..low };
        let s = on_ground(&m, &[], &[main, high]);
        is_outline(&t, &only(&s, 10), SHELL, &[]);
        let between = [(-3.8, 0.7), (0.0, 0.7), (0.0, 5.3), (-3.8, 5.3)];
        is_outline(&t, &only(&s, 11), &between, &[]);
    }
}

#[test]
fn two_floors_in_one_region_are_refused() {
    let t = TURNS[0];
    // Both are in the house, with nothing between them: not even an `at` each tells them apart.
    let m = garage(None, Some(2.4), &t);
    let floors = [
        auto_at(10, 0.0, (4.0, 3.0), &t),
        auto_at(11, 0.0, (2.0, 3.0), &t),
    ];
    let s = on_ground(&m, &[], &floors);
    assert_eq!(parts(&s, 10).len(), 1);
    assert_eq!(s.problems.len(), 1);
    assert_eq!(s.problems[0].floor, InstId(11));
    assert_eq!(
        s.problems[0].why,
        NoOutline::SameRegion {
            first: InstId(10),
            over: None
        }
    );
    assert_eq!(
        s.problems[0].diag(|i| format!("f{}", i.0)).code,
        codes::E_FLOOR_DUP
    );
    // One in the garage is in another room, although the house says no top (rule 5: "a garage slab with its own `drop`
    // beside the main slab").
    let floors = [floors[0].clone(), auto_at(11, 0.0, (-2.0, 3.0), &t)];
    let s = on_ground(&m, &[], &floors);
    is_outline(&t, &only(&s, 10), SHELL, &[]);
    let beside: Pts = &[(-4.0, 0.5), (0.0, 0.5), (0.0, 5.5), (-4.0, 5.5)];
    is_outline(&t, &only(&s, 11), beside, &[]);
}

// ---- Which members reach the floor (rule 1) ----

/// Three storeys: 0, 2.7 and 5.4 m.
fn on_third(members: &[PlanMember], floors: &[FloorOnLevel]) -> LevelSolved {
    level_plan(&LevelInput {
        level: InstId(1002),
        elevation: 5.4,
        storeys: &[5.4, 0.0, 2.7],
        members,
        openings: &[],
        floors,
    })
}

#[test]
fn a_wing_of_one_storey_is_not_taken_for_a_wall_of_the_third() {
    for t in TURNS {
        let m = garage(Some(8.0), None, &t);
        let s = on_third(&m, &[auto(10, 5.4)]);
        is_outline(&t, &only(&s, 10), INNER, &[]);
        assert_eq!(s.plan.regions.len(), 1);
        // The second storey's floor lies over both.
        let s = on_loft(&m, &[], &[auto(10, 2.7)]);
        assert_eq!(parts(&s, 10).len(), 2);
    }
}

#[test]
fn which_tops_reach_a_floor() {
    let t = TURNS[0];
    // A slab from 2.45 to 2.7 m, and 5.15 to 5.4 m. (base, top, level, whether the walls bound it)
    for (base, top, third, reaches) in [
        (0.0, Some(2.45), false, true),
        (0.0, Some(2.44), false, false),
        (0.0, Some(2.7), false, true),
        (0.0, None, false, true),
        (0.0, None, true, false),
        (2.7, None, true, true),
        (0.0, Some(5.2), true, true),
        (0.0, Some(5.1), true, false),
        // It stands on the floor, and says nothing of a floor below it.
        (2.7, Some(5.4), false, false),
        // Founded below the ground, with no top: it stops at the ground.
        (-0.5, None, false, false),
    ] {
        let m = members(
            &[WallSpec {
                top,
                base,
                ..shell(1, 0.0, 0.0, 8.0, 6.0)
            }],
            &t,
        );
        let s = if third {
            on_third(&m, &[auto(10, 5.4)])
        } else {
            on_loft(&m, &[], &[auto(10, 2.7)])
        };
        assert_eq!(!parts(&s, 10).is_empty(), reaches, "{base} {top:?} {third}");
    }
}

#[test]
fn a_per_edge_top_counts_for_its_edge() {
    let t = TURNS[0];
    let mut m = members(&[house(Some(3.6))], &t);
    // The east wall stops at 2 m, so the loft is open there.
    m[0].segs[1].top = Some(2.0);
    let s = on_loft(&m, &[], &[auto(10, 2.7)]);
    let [p] = s.problems.as_slice() else {
        panic!("{s:?}")
    };
    let NoOutline::Open { short, gap } = &p.why else {
        panic!("{p:?}")
    };
    assert_eq!(short.len(), 1);
    assert_eq!(short[0].0, InstId(1));
    assert!((short[0].1 - 0.45).abs() < 1e-9);
    // Between the mitred ends of the north and south walls: 5.6 m at the inside face.
    let (a, b) = gap.unwrap();
    assert!(((b - a).length() - 5.6).abs() < 1e-6, "{a:?} {b:?}");
}

#[test]
fn walls_on_a_lower_datum_bound_the_lowest_floor() {
    // A terrace 300 mm down that is no storey: its walls pass the slab, which fits between them.
    let t = TURNS[2];
    let m = members(&[house(Some(2.7)).on(InstId(1003), -0.3)], &t);
    let s = on_ground(&m, &[], &[auto(10, 0.0)]);
    is_outline(&t, &only(&s, 10), INNER, &[]);
}

#[test]
fn walls_upstairs_alone_carry_their_own_floor() {
    let t = TURNS[2];
    let m = members(&[house(None).on(LOFT, 2.7)], &t);
    let s = on_loft(&m, &[], &[auto(10, 2.7)]);
    is_outline(&t, &only(&s, 10), SHELL, &[]);
    // Walls that stand on another level say nothing here.
    let s = on_ground(&m, &[], &[auto(10, 0.0)]);
    assert_eq!(s.problems.len(), 1);
}

// ---- What a slab under walls leaves out ----

#[test]
fn a_garden_wall_in_line_with_the_house_gets_no_slab() {
    for t in TURNS {
        let m = members(
            &[
                wall(1, &[(-3.0, 0.0), (14.0, 0.0)]).body(Body::Left),
                wall(2, &[(8.0, 0.0), (8.0, 6.0), (0.0, 6.0), (0.0, 0.0)]).body(Body::Left),
                // One that turns off from a corner, and one that stands free.
                wall(3, &[(8.0, 6.0), (12.0, 9.0)]),
                wall(4, &[(10.0, 2.0), (10.0, 5.0)]),
            ],
            &t,
        );
        let s = on_ground(&m, &[], &[auto(10, 0.0)]);
        is_outline(&t, &only(&s, 10), SHELL, &[]);
    }
}

// ---- Which regions a floor takes (rule 5) ----

#[test]
fn a_written_outline_is_taken_as_it_is_and_leaves_the_rest() {
    for t in TURNS {
        let m = members(
            &[
                house(Some(3.6)),
                wall(2, &[(5.0, 0.2), (5.0, 5.8)]).top(3.6),
            ],
            &t,
        );
        let west = rect(0.2, 0.2, 4.7, 5.6, &t);
        let s = on_loft(&m, &[], &[auto(10, 2.7), written(11, 2.7, west)]);
        let left = [(5.1, 0.2), (7.8, 0.2), (7.8, 5.8), (5.1, 5.8)];
        is_outline(&t, &only(&s, 10), &left, &[]);
        let w = only(&s, 11);
        is_outline(
            &t,
            &w,
            &[(0.2, 0.2), (4.9, 0.2), (4.9, 5.8), (0.2, 5.8)],
            &[],
        );
        assert_eq!(labels(&w), ["south", "east", "north", "west"]);
        // One that covers a part of the region only does not take it: the two collide, and the proof says so.
        let half = rect(0.2, 0.2, 2.0, 5.6, &t);
        let s = on_loft(&m, &[], &[auto(10, 2.7), written(11, 2.7, half)]);
        assert_eq!(parts(&s, 10).len(), 2);
    }
}

#[test]
fn two_automatic_floors_need_an_at_each() {
    let t = TURNS[0];
    let m = members(&[house(Some(3.6))], &t);
    let s = on_loft(&m, &[], &[auto(10, 2.7), auto(11, 2.7)]);
    assert_eq!(parts(&s, 10).len(), 1);
    assert_eq!(parts(&s, 11).len(), 0);
    let d = s.problems[0].diag(|i| format!("f{}", i.0));
    assert_eq!((d.code, d.severity), (codes::E_FLOOR_DUP, Severity::Error));
    assert_eq!(d.subject, Some(InstId(11)));
    assert!(
        d.message.contains("`f11`") && d.message.contains("`f10`"),
        "{}",
        d.message
    );
    assert!(d.notes[0].1.contains("`at`"));
}

#[test]
fn a_floor_for_which_nothing_is_left() {
    let t = TURNS[0];
    let m = members(&[house(Some(3.6))], &t);
    let s = on_loft(&m, &[], &[auto(10, 2.7), auto_at(11, 2.7, (1.0, 1.0), &t)]);
    assert_eq!(parts(&s, 11).len(), 1);
    assert_eq!(s.problems.len(), 1);
    assert_eq!(s.problems[0].why, NoOutline::NothingLeft);
    let d = s.problems[0].diag(|i| format!("f{}", i.0));
    assert_eq!(d.code, codes::E_FLOOR_OUTLINE);
}

#[test]
fn a_written_outline_that_is_no_region() {
    let t = TURNS[0];
    let bow = path(&[(0.0, 0.0), (4.0, 4.0), (4.0, 0.0), (0.0, 4.0)], &t);
    let open = orbit_core::value::Path2 {
        closed: false,
        ..rect(0.0, 0.0, 2.0, 2.0, &t)
    };
    let s = on_loft(&[], &[], &[written(10, 2.7, bow), written(11, 2.7, open)]);
    assert!(matches!(
        s.problems[0].why,
        NoOutline::Path(PathError::SelfIntersection { .. })
    ));
    assert_eq!(s.problems[1].why, NoOutline::Path(PathError::Open));
    assert!(s
        .problems
        .iter()
        .all(|p| p.diag(|_| "f".into()).code == codes::E_PATH));
    assert_eq!(s.plan.floors, []);
}

// ---- Leaks ----

#[test]
fn a_floor_that_leaks_names_the_gap() {
    for t in TURNS {
        // The south wall stops 1.5 m short of the east one.
        let walls = [
            wall(1, &[(0.0, 0.0), (6.4, 0.0)]).body(Body::Left).top(3.6),
            wall(2, &[(8.0, 0.0), (8.0, 6.0), (0.0, 6.0), (0.0, 0.0)])
                .body(Body::Left)
                .top(3.6),
        ];
        let m = members(&walls, &t);
        for f in [auto(10, 2.7), auto_at(10, 2.7, (4.0, 3.0), &t)] {
            let s = on_loft(&m, &[], &[f]);
            let [p] = s.problems.as_slice() else {
                panic!("{s:?}")
            };
            let NoOutline::Open { short, gap } = &p.why else {
                panic!("{p:?}")
            };
            assert_eq!(short, &[]);
            let (a, b) = gap.unwrap();
            // From the end of the wall, x = 6.4, to the inside face of the other, x = 7.8.
            assert!(((b - a).length() - 1.4).abs() < 1e-6);
            for p in [a, b].map(|p| t.back(p)) {
                assert!((-1e-6..=0.2 + 1e-6).contains(&p.y), "{p:?}");
            }
            let d = p.diag(|_| "deck".into());
            assert!(d.message.contains("1.400 m"), "{}", d.message);
        }
    }
}

#[test]
fn a_gap_over_the_snap_distance_leaks_and_one_under_it_does_not() {
    let t = TURNS[2];
    for (gap, open) in [(0.009, false), (0.0099, false), (0.012, true), (0.05, true)] {
        let m = members(
            &[wall(
                1,
                &[
                    (0.2 + gap, 0.0),
                    (8.0, 0.0),
                    (8.0, 6.0),
                    (0.0, 6.0),
                    (0.0, 0.0),
                ],
            )
            .body(Body::Left)
            .top(3.6)],
            &t,
        );
        let s = on_loft(&m, &[], &[auto(10, 2.7)]);
        assert_eq!(!s.problems.is_empty(), open, "{gap}");
        if let Some(p) = s.problems.first() {
            let NoOutline::Open {
                gap: Some((a, b)), ..
            } = p.why
            else {
                panic!("{p:?}")
            };
            assert!(((b - a).length() - gap).abs() < 1e-6);
        }
    }
}

#[test]
fn walls_that_fall_short_are_named_with_how_much() {
    let t = TURNS[0];
    let m = members(
        &[
            house(Some(2.0)),
            wall(2, &[(5.0, 0.2), (5.0, 5.8)]).top(1.2),
        ],
        &t,
    );
    let s = on_loft(&m, &[], &[auto(10, 2.7)]);
    let NoOutline::Open { short, gap } = &s.problems[0].why else {
        panic!()
    };
    // The underside is at 2.45 m.
    assert_eq!(
        short.iter().map(|s| s.0).collect::<Vec<_>>(),
        [InstId(1), InstId(2)]
    );
    assert!((short[0].1 - 0.45).abs() < 1e-9 && (short[1].1 - 1.25).abs() < 1e-9);
    assert_eq!(*gap, None);
    let d = s.problems[0].diag(|i| format!("w{}", i.0));
    assert!(
        d.message.contains("`w1` stops 0.450 m below it"),
        "{}",
        d.message
    );
}

#[test]
fn a_level_with_nothing_on_it() {
    let s = on_ground(&[], &[], &[]);
    assert_eq!(
        (s.plan.regions.len(), s.plan.floors.len(), s.problems.len()),
        (0, 0, 0)
    );
    let s = on_ground(&[], &[], &[auto(10, 0.0)]);
    assert_eq!(
        s.problems[0].why,
        NoOutline::Open {
            short: vec![],
            gap: None
        }
    );
    // The regions of a level are there without a floor to ask for them.
    let s = on_loft(&members(&[house(Some(3.6))], &TURNS[0]), &[], &[]);
    assert_eq!(s.plan.regions.len(), 1);
}

// ---- Walls a hair out of line ----

#[test]
fn walls_out_of_line_by_less_than_a_feature_give_an_outline_a_slab_can_have() {
    for t in TURNS {
        // Two south walls whose inside faces are out of line, as 8 in beside 200 mm leaves them.
        for step in [2e-6, 1e-5, 1e-4, 4e-4, 9e-4] {
            let m = members(
                &[
                    wall(1, &[(0.0, 0.0), (4.0, 0.0)]).body(Body::Left).top(3.6),
                    wall(2, &[(4.0, step), (8.0, step)])
                        .body(Body::Left)
                        .top(3.6),
                    wall(3, &[(8.0, 0.0), (8.0, 6.0), (0.0, 6.0), (0.0, 0.0)])
                        .body(Body::Left)
                        .top(3.6),
                ],
                &t,
            );
            let s = on_loft(&m, &[], &[auto(10, 2.7)]);
            let deck = only(&s, 10);
            assert!(orbit_core::kernel::Solid::prism(&deck, 2.45, 2.7).is_ok());
            let area = area_of(&deck);
            let most = 7.6 * 5.6;
            assert!(
                area <= most + 1e-4 && area >= most - 7.6 * step - 1e-4,
                "{step} {area}"
            );
            // Nowhere past the face of either wall.
            for p in &deck.pts {
                assert!(t.back(*p).y > 0.2 - 1e-5, "{step} {:?}", t.back(*p));
            }
        }
    }
}

#[test]
fn a_crack_between_two_walls_is_no_region() {
    let t = TURNS[0];
    // A lining 8 mm off the house wall, closed at both ends.
    let m = members(
        &[
            house(Some(3.6)),
            wall(2, &[(0.2, 0.258), (7.8, 0.258)]).thick(0.1).top(3.6),
        ],
        &t,
    );
    let s = on_loft(&m, &[], &[auto(10, 2.7)]);
    let room = [(0.2, 0.308), (7.8, 0.308), (7.8, 5.8), (0.2, 5.8)];
    is_outline(&t, &only(&s, 10), &room, &[]);
}
