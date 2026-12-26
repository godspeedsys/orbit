//! The joint solver on the join table of 4.6: every rule with planes worked out by hand, on the plan as written and on the
//! plan turned 30 degrees.

mod wall_util;

use orbit_core::diag::codes;
use orbit_core::kinds::wall::joints::{JoinClass, Jointed, Junctions, Miss};
use orbit_core::kinds::wall::members::{Justify, WallSide};
use wall_util::*;

const H: f64 = 2.7;

fn shell() -> Wall {
    along(rect(8.0, 6.0), 0.2)
}

// ---- One member ----

#[test]
fn a_free_end_is_square_and_meets_nothing() {
    both_ways(&[wall(&[(0.0, 0.0), (5.0, 0.0)], 0.2)], |p| {
        p.ends(0, 0, None, None);
        let band = p.band(0, 0);
        assert_eq!((band.z0, band.z1), (0.0, H));
        within(p.volume(0), 5.0 * 0.2 * H, 1e-4);
    });
}

#[test]
fn a_closed_rectangle_is_mitred_at_every_corner() {
    both_ways(&[shell()], |p| {
        // Each plane through an outer corner, at 45 degrees, its normal out of the segment.
        p.ends(
            0,
            0,
            Some(((-1.0, 1.0), 0.0, 0)),
            Some(((1.0, 1.0), 8.0, 0)),
        );
        p.ends(
            0,
            1,
            Some(((-1.0, -1.0), -8.0, 0)),
            Some(((-1.0, 1.0), -2.0, 0)),
        );
        p.ends(
            0,
            2,
            Some(((1.0, -1.0), 2.0, 0)),
            Some(((-1.0, -1.0), -6.0, 0)),
        );
        p.ends(
            0,
            3,
            Some(((1.0, 1.0), 6.0, 0)),
            Some(((1.0, -1.0), 0.0, 0)),
        );
        within(p.total(), (48.0 - 7.6 * 5.6) * H, 1e-4);
        assert_eq!(p.cells[0].len(), 4, "one convex cell per segment");
    });
}

#[test]
fn a_mitre_at_any_justification_and_angle() {
    // 100 mm each side of the path, or 200 mm on one side: the mitre is the same line, half way between the two legs.
    for justify in Justify::ALL {
        for turn in [-150.0, -90.0, -40.0, 5.0, 60.0, 90.0, 120.0, 160.0] {
            let to = turned(v(5.0, 0.0), turn);
            let w = wall(&[(-5.0, 0.0), (0.0, 0.0), (to.x, to.y)], 0.2).just(justify);
            both_ways(&[w], |p| {
                let n = turned(v(1.0, 0.0), turn / 2.0);
                p.ends(0, 0, None, Some(((n.x, n.y), 0.0, 0)));
                p.ends(0, 1, Some(((-n.x, -n.y), 0.0, 0)), None);
            });
        }
    }
}

#[test]
fn a_mitre_of_two_thicknesses_runs_from_corner_to_corner() {
    // West 0.3 m, the others 0.2 m, outside faces on the outline: inner corner (0.3, 0.2).
    both_ways(&[shell().edge("west", Some(0.3), None)], |p| {
        p.ends(
            0,
            0,
            Some(((-0.2, 0.3), 0.0, 0)),
            Some(((1.0, 1.0), 8.0, 0)),
        );
        p.ends(
            0,
            3,
            Some(((0.2, 0.3), 1.8, 0)),
            Some(((0.2, -0.3), 0.0, 0)),
        );
        within(p.total(), (48.0 - 7.5 * 5.6) * H, 1e-4);
    });
}

#[test]
fn collinear_segments_butt_square() {
    let p = path(&[(0.0, 0.0), (4.0, 0.0), (9.0, 0.0)], false, &["a", "b"]);
    both_ways(&[along(p, 0.2).edge("b", Some(0.3), None)], |p| {
        p.ends(0, 0, None, Some(((1.0, 0.0), 4.0, 0)));
        p.ends(0, 1, Some(((-1.0, 0.0), -4.0, 0)), None);
    });
}

#[test]
fn a_leg_higher_than_the_next_goes_on_over_the_corner() {
    // North 2.0 m, the others 2.7 m. Above it the east and the west leg end flush with its outer face.
    both_ways(&[shell().edge("north", None, Some(2.0))], |p| {
        let [low, high] = p.bands(0, 1) else {
            panic!("{:?}", p.bands(0, 1))
        };
        assert_eq!((low.z0, low.z1, high.z0, high.z1), (0.0, 2.0, 2.0, H));
        p.check(&low.end, Some(((-1.0, 1.0), -2.0, 0)));
        p.check(&high.end, Some(((0.0, 1.0), 6.0, 0)));
        assert_eq!(high.start, low.start);
        let [low, high] = p.bands(0, 3) else {
            panic!("{:?}", p.bands(0, 3))
        };
        p.check(&low.start, Some(((1.0, 1.0), 6.0, 0)));
        p.check(&high.start, Some(((0.0, 1.0), 6.0, 0)));
        assert_eq!(p.bands(0, 0).len(), 1);
        assert_eq!(p.bands(0, 2).len(), 1);
        // The ring to 2.0 m, and 0.7 m of a U whose legs are the full 6 m long.
        let u = 48.0 - 7.6 * 5.8;
        within(p.total(), (48.0 - 7.6 * 5.6) * 2.0 + u * 0.7, 1e-4);
    });
}

#[test]
fn a_path_that_ends_on_itself_butts_its_own_wall() {
    // Round three sides of a cupboard and back to 1 m along the first wall.
    let w = wall(
        &[(0.0, 0.0), (3.0, 0.0), (3.0, 2.0), (1.0, 2.0), (1.0, 0.1)],
        0.2,
    );
    both_ways(&[w], |p| {
        p.ends(0, 0, None, Some(((1.0, 1.0), 3.0, 0)));
        p.ends(
            0,
            3,
            Some(((1.0, 1.0), 3.0, 0)),
            Some(((0.0, -1.0), -0.1, 0)),
        );
    });
}

// ---- T-junctions ----

#[test]
fn a_wall_that_ends_in_another_butts_its_face() {
    // The stem's path ends on the centre line, on the near face, or up to 10 mm short of it: the cut is the same plane.
    for y in [0.0, 0.05, 0.1, 0.109] {
        let bar = wall(&[(0.0, 0.0), (8.0, 0.0)], 0.2);
        let stem = wall(&[(3.0, 4.0), (3.0, y)], 0.1);
        both_ways(&[bar, stem], |p| {
            p.ends(0, 0, None, None);
            p.ends(1, 0, None, Some(((0.0, -1.0), -0.1, 0)));
            // The same plane value, so that the contact is exact.
            let (cut, _) = p.band(1, 0).end.unwrap();
            let seg = &p.walls[0].member.segs[0];
            assert_eq!(
                cut.flipped(),
                orbit_core::kinds::wall::members::face_plane(seg, WallSide::Left)
            );
            assert!(p.crossings.iter().all(Vec::is_empty), "a T is no crossing");
        });
    }
}

#[test]
fn an_oblique_t_is_cut_along_the_face() {
    // At 45 degrees, its path ending on the near face: half its width stops short of the face and is made longer.
    let bar = wall(&[(0.0, 0.0), (8.0, 0.0)], 0.2);
    let stem = wall(&[(6.0, 3.1), (3.0, 0.1)], 0.2);
    both_ways(&[bar, stem], |p| {
        p.ends(1, 0, None, Some(((0.0, -1.0), -0.1, 0)));
        // The cut goes through the middle of the end, so the volume is that of the square one.
        within(p.volume(1), 18f64.sqrt() * 0.2 * H, 1e-4);
    });
}

#[test]
fn a_partition_ends_on_the_faces_it_is_given() {
    // `wall p from shell.south.inside to shell.north.inside at start(3m)`, thicker than the shell: it is still the
    // partition that stops.
    let p = wall(&[(3.0, 0.2), (3.0, 5.8)], 0.3)
        .on_face(0, 0, (4.0, 0.2), (0.0, 1.0))
        .on_face(1, 0, (4.0, 5.8), (0.0, -1.0));
    both_ways(&[shell(), p], |p| {
        p.ends(
            1,
            0,
            Some(((0.0, -1.0), -0.2, 0)),
            Some(((0.0, 1.0), 5.8, 0)),
        );
        for seg in 0..4 {
            assert!(p.band(0, seg).gaps.is_empty());
        }
        within(p.volume(1), 5.6 * 0.3 * H, 1e-4);
        within(p.volume(0), (48.0 - 42.56) * H, 1e-4);
    });
}

#[test]
fn an_end_on_the_face_of_something_that_is_no_wall_is_cut_by_it() {
    // A cliff that leans away in plan: the joint follows its face, at every height.
    let w = wall(&[(0.0, 0.0), (4.0, 0.0)], 0.2).on_face(1, 7, (4.0, 0.0), (-3.0, 1.0));
    both_ways(&[w], |p| {
        p.ends(0, 0, None, Some(((3.0, -1.0), 12.0, 7)));
    });
}

#[test]
fn a_wing_butts_its_host_at_both_ends() {
    let wing = path(
        &[(2.0, 0.0), (2.0, -1.2), (6.0, -1.2), (6.0, 0.0)],
        false,
        &["near", "outer", "far"],
    );
    let bay = along(wing, 0.25)
        .just(Justify::Outside)
        .on_face(0, 0, (0.0, 0.0), (0.0, -1.0))
        .on_face(1, 0, (0.0, 0.0), (0.0, -1.0));
    both_ways(&[shell(), bay], |p| {
        p.ends(
            1,
            0,
            Some(((0.0, 1.0), 0.0, 0)),
            Some(((1.0, -1.0), 3.2, 1)),
        );
        p.ends(
            1,
            2,
            Some(((-1.0, -1.0), -4.8, 1)),
            Some(((0.0, 1.0), 0.0, 0)),
        );
        assert!(p.band(0, 0).gaps.is_empty(), "the host is whole behind it");
    });
}

#[test]
fn a_thicker_stem_runs_through_and_splits_the_bar() {
    // Rank goes by thickness: the stem reaches the far face of the bar, and the bar is in two pieces beside it.
    let bar = wall(&[(0.0, 0.0), (8.0, 0.0)], 0.2);
    let stem = wall(&[(3.0, 4.0), (3.0, 0.0)], 0.3);
    both_ways(&[bar, stem], |p| {
        p.ends(1, 0, None, Some(((0.0, -1.0), 0.1, 0)));
        let band = p.band(0, 0);
        assert_eq!((band.start, band.end), (None, None));
        let [(gap, by)] = band.gaps.as_slice() else {
            panic!("{:?}", band.gaps)
        };
        assert_eq!((*by, gap.planes.len()), (inst(1), 2));
        // Travel is south, so its right is west.
        p.check_plane(&gap.planes[0], (-1.0, 0.0), -2.85);
        p.check_plane(&gap.planes[1], (1.0, 0.0), 3.15);
        within(p.total(), (8.0 * 0.2 + 3.9 * 0.3) * H, 1e-4);
        assert!(p.crossings.iter().all(Vec::is_empty), "still a T");
    });
}

// ---- Crossings ----

#[test]
fn a_crossing_splits_the_lower_in_rank_by_two_faces() {
    // By thickness, whichever comes first in the document.
    let thin = || wall(&[(0.0, 0.0), (8.0, 0.0)], 0.2);
    let thick = || wall(&[(3.0, -2.0), (3.0, 4.0)], 0.3);
    for (walls, t, k) in [([thin(), thick()], 0, 1), ([thick(), thin()], 1, 0)] {
        both_ways(&walls, |p| {
            p.ends(k, 0, None, None);
            let band = p.band(t, 0);
            assert_eq!((band.start, band.end), (None, None));
            let [(gap, by)] = band.gaps.as_slice() else {
                panic!("{:?}", band.gaps)
            };
            assert_eq!(*by, inst(k));
            p.check_plane(&gap.planes[0], (1.0, 0.0), 3.15);
            p.check_plane(&gap.planes[1], (-1.0, 0.0), -2.85);
            assert_eq!(p.cells[t].len(), 2);
            // The note says what was lost: 0.3 × 0.2 in plan.
            assert!(p.crossings[k].is_empty());
            let [c] = p.crossings[t].as_slice() else {
                panic!("{:?}", p.crossings)
            };
            assert_eq!((c.split, c.by), (inst(t), inst(k)));
            within(c.volume, 0.3 * 0.2 * H, 1e-9);
            let note = c.note("thick");
            assert_eq!(note.code, codes::N_WALL_CROSS);
            assert_eq!(
                note.message,
                "`thick` runs through this wall, which loses 0.162 m³ to it"
            );
        });
    }
}

#[test]
fn rank_goes_by_thickness_then_height_then_order() {
    let a = || wall(&[(0.0, 0.0), (8.0, 0.0)], 0.2);
    let b = || wall(&[(3.0, -2.0), (3.0, 4.0)], 0.2);
    let split = |walls: &[Wall]| -> usize {
        let p = plan(walls);
        p.check_disjoint();
        let split: Vec<usize> = (0..2)
            .filter(|w| !p.bands(*w, 0)[0].gaps.is_empty())
            .collect();
        assert_eq!(split.len(), 1);
        split[0]
    };
    assert_eq!(split(&[a(), b()]), 1, "the later in the document");
    assert_eq!(split(&[a(), b().from_to(0.0, 3.0)]), 0, "the lower");
    assert_eq!(
        split(&[
            Wall {
                thickness: 0.21,
                ..a()
            },
            b().from_to(0.0, 3.0)
        ]),
        1,
        "the thinner"
    );
    // Glazing, a parapet and a railing come after every wall, however thick, and in that order among themselves.
    let order = [
        JoinClass::Wall,
        JoinClass::Glazing,
        JoinClass::Parapet,
        JoinClass::Railing,
    ];
    for (i, first) in order.into_iter().enumerate() {
        for after in &order[i + 1..] {
            let thick = Wall {
                thickness: 0.5,
                ..a()
            }
            .from_to(0.0, 4.0)
            .class(*after);
            assert_eq!(
                split(&[thick, b().class(first)]),
                0,
                "{after:?} after {first:?}"
            );
        }
    }
}

#[test]
fn a_wall_through_a_corner_is_split_by_both_legs() {
    // From inside the shell out through its south-east corner, at 45 degrees; the shell outranks it.
    let through = wall(&[(6.0, 2.0), (10.0, -2.0)], 0.1);
    both_ways(&[shell(), through], |p| {
        let whole = 32f64.sqrt() * 0.1;
        // The band it loses lies between the two inner and the two outer faces. Along its middle that is √2 · 0.2 m, and
        // over its width the points of the two V's move together.
        within(p.volume(1), (whole - 0.2 * 2f64.sqrt() * 0.1) * H, 1e-4);
        assert_eq!(p.crossings[1].len(), 1);
        within(p.crossings[1][0].volume, 0.2 * 2f64.sqrt() * 0.1 * H, 1e-6);
        assert!((0..4).all(|s| p.band(0, s).gaps.is_empty()));
        assert!(p.covers(1.0, 8.02, -0.03) && p.covers(1.0, 7.78, 0.23));
    });
}

// ---- Corners of two members ----

/// Two walls from a common corner at the origin, one to the east, one at an angle.
fn arms(angle: f64, t: f64, s: f64) -> [Wall; 2] {
    let to = turned(v(5.0, 0.0), angle);
    [
        wall(&[(5.0, 0.0), (0.0, 0.0)], t),
        wall(&[(0.0, 0.0), (to.x, to.y)], s),
    ]
}

#[test]
fn two_members_of_equal_rank_mitre_like_one_path() {
    for angle in [30.0, 60.0, 90.0, 135.0, 170.0, -90.0, -20.0] {
        both_ways(&arms(angle, 0.2, 0.2), |p| {
            // The plane between the two, normal out of each.
            let n = turned(v(0.0, 1.0), angle / 2.0);
            let s = f64::signum(angle);
            p.ends(0, 0, None, Some(((n.x * s, n.y * s), 0.0, 1)));
            p.ends(1, 0, Some(((-n.x * s, -n.y * s), 0.0, 0)), None);
            let (a, b) = (p.band(0, 0).end.unwrap().0, p.band(1, 0).start.unwrap().0);
            assert_eq!(a.flipped(), b, "one plane, bit for bit");
        });
    }
}

#[test]
fn a_mitre_of_two_members_whatever_their_justification() {
    // One body north of its path, the other centred: outer corner (−0.1, 0), inner corner (0.1, 0.2).
    let a = wall(&[(5.0, 0.0), (0.0, 0.0)], 0.2).just(Justify::Right);
    let b = wall(&[(0.0, 0.0), (0.0, 5.0)], 0.2);
    both_ways(&[a, b], |p| {
        p.ends(0, 0, None, Some(((-1.0, 1.0), 0.1, 1)));
        p.ends(1, 0, Some(((1.0, -1.0), -0.1, 0)), None);
    });
}

#[test]
fn at_a_corner_of_two_thicknesses_the_thicker_runs_through() {
    // It runs on to the far face of the thinner one, so that the corner closes, and the thinner one butts its face.
    both_ways(&arms(90.0, 0.3, 0.2), |p| {
        p.ends(0, 0, None, Some(((-1.0, 0.0), 0.1, 1)));
        p.ends(1, 0, Some(((0.0, -1.0), -0.15, 0)), None);
        assert!(p.covers(1.0, -0.09, -0.14), "the outer corner is there");
        within(p.total(), (5.1 * 0.3 + 4.85 * 0.2) * H, 1e-4);
    });
}

#[test]
fn collinear_members_meet_end_to_end() {
    // Equal: a square joint at the end of the first. Unequal: the thinner butts the end of the thicker.
    for (t, s) in [(0.2, 0.2), (0.3, 0.2), (0.2, 0.3)] {
        both_ways(&arms(180.0, t, s), |p| {
            p.ends(0, 0, None, Some(((-1.0, 0.0), 0.0, 1)));
            p.ends(1, 0, Some(((1.0, 0.0), 0.0, 0)), None);
        });
    }
    // A gap of 8 mm is closed by the thinner, and an overlap of 50 mm is taken from it.
    for x in [-0.008, 0.05] {
        let thick = wall(&[(5.0, 0.0), (0.0, 0.0)], 0.3);
        both_ways(&[thick, wall(&[(x, 0.0), (-5.0, 0.0)], 0.2)], |p| {
            p.ends(1, 0, Some(((1.0, 0.0), 0.0, 0)), None);
        });
    }
}

#[test]
fn at_a_gentle_turn_the_thinner_butts_the_end_too() {
    // 20 degrees: running the thicker on to the far face of the other would make a splinter half a metre long.
    both_ways(&arms(160.0, 0.3, 0.2), |p| {
        p.ends(0, 0, None, Some(((-1.0, 0.0), 0.0, 1)));
        p.ends(1, 0, Some(((1.0, 0.0), 0.0, 0)), None);
    });
}

#[test]
fn a_wide_pane_that_carries_on_a_thin_wall_does_not_run_along_it() {
    // Two degrees off straight, 150 mm of glazing after 100 mm of wall: its shoulders stop at the wall's end. Its face
    // line would only reach the wall's side 0.7 m further on.
    let to = turned(v(5.0, 0.0), 178.0);
    let pane = wall(&[(0.0, 0.0), (to.x, to.y)], 0.15).class(JoinClass::Glazing);
    both_ways(&[wall(&[(5.0, 0.0), (0.0, 0.0)], 0.1), pane], |p| {
        p.ends(0, 0, None, Some(((-1.0, 0.0), 0.0, 1)));
        within(p.volume(1), 5.0 * 0.15 * H, 1e-3);
    });
}

#[test]
fn walls_that_lie_in_one_another_are_left_to_collide() {
    // Side by side over their length, 50 mm apart: there is no joint, and nothing is hidden from the verifier.
    for b in [
        wall(&[(1.0, 0.05), (4.0, 0.05)], 0.2),
        wall(&[(0.0, 0.0), (3.0, 0.0)], 0.1),
    ] {
        let p = plan(&[wall(&[(0.0, 0.0), (5.0, 0.0)], 0.2), b]);
        p.ends(0, 0, None, None);
        p.ends(1, 0, None, None);
    }
}

// ---- Three and more ----

#[test]
fn two_ends_and_a_third_make_a_t() {
    // Three equal walls from one point: the first two mitre, here square across, and the third butts both.
    let a = wall(&[(-5.0, 0.0), (0.0, 0.0)], 0.2);
    let b = wall(&[(0.0, 0.0), (5.0, 0.0)], 0.2);
    let c = wall(&[(0.0, 0.0), (0.0, 5.0)], 0.2);
    both_ways(&[a.clone(), b.clone(), c.clone()], |p| {
        p.ends(0, 0, None, Some(((1.0, 0.0), 0.0, 1)));
        p.ends(1, 0, Some(((-1.0, 0.0), 0.0, 0)), None);
        p.ends(2, 0, Some(((0.0, -1.0), -0.1, 0)), None);
        within(p.total(), (10.0 * 0.2 + 4.9 * 0.2) * H, 1e-4);
    });
    // In another order the corner comes first, and the last butts the leg across its way.
    both_ways(&[a, c, b], |p| {
        p.ends(0, 0, None, Some(((1.0, 1.0), 0.0, 1)));
        p.ends(1, 0, Some(((-1.0, -1.0), 0.0, 0)), None);
        assert_eq!(p.band(2, 0).end, None);
        p.check(&p.band(2, 0).start, Some(((-1.0, 0.0), -0.1, 1)));
        within(p.total(), (10.0 * 0.2 + 4.9 * 0.2) * H, 1e-4);
    });
}

#[test]
fn a_third_wall_at_the_very_edge_of_a_mitre_is_cut_by_both() {
    // The faces of the first two and their mitre go through one point, on the third. Found by `a_star_is_tiled`.
    let arm = |a: f64| {
        let to = turned(v(4.0, 0.0), a);
        wall(&[(0.0, 0.0), (to.x, to.y)], 0.2)
    };
    both_ways(
        &[
            arm(257.05612303691197),
            arm(106.78939755863905),
            arm(184.2868726174934),
        ],
        |p| {
            let band = p.band(2, 0);
            assert_eq!((band.start.is_some(), band.gaps.len()), (true, 1));
            assert_ne!(band.start.unwrap().1, band.gaps[0].1, "one by each");
        },
    );
}

#[test]
fn a_sharp_tip_is_cut_even_where_it_is_hardly_there() {
    // Three walls through nearly one point. Between the second and the third the first one reaches into a tip that is
    // thinner than the tolerance, and longer. Found by `walls_at_random`.
    let one = |a, b, t| wall(&[a, b], t).just(Justify::Outside).from_to(0.0, 2.5);
    let walls = [
        one(
            (5.468414791017451, 1.0528697213099976),
            (1.3918137285650125, 4.199496088142777),
            0.2420618203166157,
        ),
        one(
            (1.5170702319767002, 2.0100095780373435),
            (4.1069794639729045, 4.904123815775438),
            0.09970039916570775,
        ),
        one(
            (5.272281305819575, 5.465724425953553),
            (0.5719016032991964, 1.7475913867025368),
            0.17740878966074813,
        ),
    ];
    plan(&walls).check_disjoint();
}

#[test]
fn a_wall_into_the_inside_of_a_corner_has_a_pointed_end() {
    // From the middle of the room into the south-west corner of the shell, at 45 degrees: both inner faces cut it.
    both_ways(&[shell(), wall(&[(3.0, 3.0), (0.0, 0.0)], 0.1)], |p| {
        let band = p.band(1, 0);
        let (end, _) = band.end.unwrap();
        let [(gap, _)] = band.gaps.as_slice() else {
            panic!("{:?}", band.gaps)
        };
        let [other] = gap.planes.as_slice() else {
            panic!("{gap:?}")
        };
        // One is the end, the other a gap of a single plane, in either order.
        let south = turned(v(0.0, -1.0), p.degrees);
        let (a, b) = if end.n.xy().dot(south) > 0.9 {
            ((0.0, -1.0), (1.0, 0.0))
        } else {
            ((-1.0, 0.0), (0.0, 1.0))
        };
        p.check_plane(&end, a, -0.2);
        p.check_plane(other, b, 0.2);
        // The point reaches the corner itself: 2.8 · √2 long, less the two triangles beside the point.
        within(
            p.volume(1),
            (2.8 * 2f64.sqrt() * 0.1 - 0.05 * 0.05) * H,
            1e-4,
        );
    });
}

#[test]
fn a_wall_against_the_outside_of_a_corner_fits_round_it() {
    // From outside to the south-west corner, at 45 degrees: a notch, which no single plane makes.
    both_ways(&[shell(), wall(&[(-3.0, -3.0), (0.0, 0.0)], 0.2)], |p| {
        assert!(!p.band(1, 0).gaps.is_empty());
        // Its two sides go on until they reach the faces, 0.1 m past the corner; the corner takes a triangle.
        within(
            p.volume(1),
            (18f64.sqrt() * 0.2 + 0.1 * 0.2 - 0.1 * 0.1) * H,
            1e-4,
        );
        assert!(p.covers(1.0, 0.03, -0.04) && p.covers(1.0, -0.04, 0.03));
    });
    // 0.1 m further in, the corner stands 0.1 · √2 deep in it.
    both_ways(&[shell(), wall(&[(-3.0, -3.0), (0.1, 0.1)], 0.2)], |p| {
        let depth = 0.1 * 2f64.sqrt();
        // The part of the quadrant before the square end is a triangle of depth², but wider than the wall by its two tips.
        let lost = depth * depth - (depth - 0.1) * (depth - 0.1);
        within(p.volume(1), (3.1 * 2f64.sqrt() * 0.2 - lost) * H, 1e-4);
        assert!(
            !p.covers(1.0, 0.15, -0.15),
            "nothing is left beyond the corner"
        );
    });
}

#[test]
fn a_thick_wall_between_two_thin_ones_closes_both_corners() {
    // A thick wall ends where a thin one from the north and one from the south end too.
    let walls = [
        wall(&[(5.0, 0.0), (0.0, 0.0)], 0.3),
        wall(&[(0.0, 0.0), (0.0, 5.0)], 0.2),
        wall(&[(0.0, 0.0), (0.0, -5.0)], 0.1),
    ];
    both_ways(&walls, |p| {
        // To the far face of the thicker of the two.
        p.ends(0, 0, None, Some(((-1.0, 0.0), 0.1, 1)));
        p.ends(1, 0, Some(((0.0, -1.0), -0.15, 0)), None);
        p.ends(2, 0, Some(((0.0, 1.0), -0.15, 0)), None);
    });
}

#[test]
fn a_member_whose_corner_lies_in_a_thicker_wall() {
    // It comes from the south, turns inside the wall and goes on to the north-east.
    let thick = wall(&[(-5.0, 0.0), (5.0, 0.0)], 0.4);
    let bent = wall(&[(0.0, -4.0), (0.0, 0.0), (4.0, 4.0)], 0.1);
    both_ways(&[thick, bent], |p| {
        p.ends(1, 0, None, Some(((0.0, 1.0), -0.2, 0)));
        p.ends(1, 1, Some(((0.0, -1.0), -0.2, 0)), None);
        assert!(p.band(0, 0).gaps.is_empty());
    });
    // It comes from the south and goes back south: between the two legs its own mitre stays, below the wall.
    let vee = wall(&[(-2.0, -4.0), (0.0, 0.0), (2.0, -4.0)], 0.15).just(Justify::Right);
    both_ways(&[wall(&[(-5.0, 0.0), (5.0, 0.0)], 0.4), vee], |p| {
        let band = p.band(1, 0);
        let (end, by) = band.end.unwrap();
        let [(gap, other)] = band.gaps.as_slice() else {
            panic!("{:?}", band.gaps)
        };
        assert_eq!(gap.planes.len(), 1);
        let (wall, own) = if by == inst(0) {
            (end, gap.planes[0].flipped())
        } else {
            assert_eq!(*other, inst(0));
            (gap.planes[0].flipped(), end)
        };
        p.check_plane(&wall, (0.0, 1.0), -0.2);
        p.check_plane(&own, (1.0, 0.0), 0.0);
    });
}

#[test]
fn walls_that_end_at_a_mass_butt_its_side() {
    // `wall back from tower.east to core.west`, without the faces being named; and one that runs right through.
    let core = || mass(&[(4.0, -1.0), (7.0, -1.0), (7.0, 1.0), (4.0, 1.0)]);
    both_ways(&[wall(&[(0.0, 0.0), (4.0, 0.0)], 0.5), core()], |p| {
        p.ends(0, 0, None, Some(((1.0, 0.0), 4.0, 1)));
        assert!(p.joints[1].segs.is_empty(), "a mass has no joints");
    });
    both_ways(&[wall(&[(0.0, 0.0), (9.0, 0.0)], 0.5), core()], |p| {
        within(p.volume(0), 6.0 * 0.5 * H, 1e-4);
        assert_eq!(p.crossings[0].len(), 1);
    });
}

// ---- Bands ----

#[test]
fn two_stacked_storeys_never_cut_each_other() {
    let up = || shell().from_to(H, 5.4);
    both_ways(&[shell(), up()], |p| {
        for w in 0..2 {
            for s in 0..4 {
                assert!(p.band(w, s).gaps.is_empty());
                let (_, met) = p.band(w, s).start.unwrap();
                assert_eq!(met, inst(w));
            }
        }
        within(p.total(), (48.0 - 42.56) * 5.4, 1e-4);
    });
    // Tops and bases 0.5 mm out of line are in line.
    let p = plan(&[shell(), shell().from_to(H - 0.0005, 5.4)]);
    assert!((0..4).all(|s| p.bands(0, s).len() == 1 && p.bands(1, s).len() == 1));
}

#[test]
fn a_partition_upstairs_butts_a_two_storey_shell_over_its_own_height() {
    let p = wall(&[(3.0, 3.0), (3.0, 5.9)], 0.1).from_to(H, 5.4);
    both_ways(&[shell().from_to(0.0, 5.4), p], |p| {
        p.ends(1, 0, None, Some(((0.0, 1.0), 5.8, 0)));
        assert_eq!((p.band(1, 0).z0, p.band(1, 0).z1), (H, 5.4));
        assert!(
            (0..4).all(|s| p.band(0, s).z1 == 5.4),
            "the shell is not divided"
        );
    });
    // The other way round, a thick wall downstairs divides the shell at its own top.
    let q = wall(&[(3.0, 3.0), (3.0, 5.9)], 0.3);
    both_ways(&[shell().from_to(0.0, 5.4), q], |p| {
        let [low, high] = p.bands(0, 2) else {
            panic!("{:?}", p.bands(0, 2))
        };
        assert_eq!((low.z1, high.z0), (H, H));
        assert_eq!((low.gaps.len(), high.gaps.len()), (1, 0));
    });
}

#[test]
fn a_glazing_shaft_has_a_different_end_in_each_band() {
    // A tall shaft ends at a wall 0.4 m thick and 3 m high, on a second wall of 0.2 m from there to 4 m; free above.
    let shaft = wall(&[(5.0, 0.0), (0.0, 0.0)], 0.1)
        .from_to(0.0, 6.0)
        .class(JoinClass::Glazing);
    let low = wall(&[(0.0, -2.0), (0.0, 2.0)], 0.4).from_to(0.0, 3.0);
    let sill = wall(&[(0.0, -2.0), (0.0, 2.0)], 0.2).from_to(3.0, 4.0);
    both_ways(&[shaft, low, sill], |p| {
        let [a, b, c] = p.bands(0, 0) else {
            panic!("{:?}", p.bands(0, 0))
        };
        assert_eq!([a.z0, a.z1, b.z1, c.z1], [0.0, 3.0, 4.0, 6.0]);
        assert_eq!((a.z1, b.z1), (b.z0, c.z0));
        p.check(&a.end, Some(((-1.0, 0.0), -0.2, 1)));
        p.check(&b.end, Some(((-1.0, 0.0), -0.1, 2)));
        p.check(&c.end, None);
    });
}

#[test]
fn members_of_unequal_height_at_a_corner() {
    // Equal thickness: the taller runs through, and its end is one plane from bottom to top.
    let [a, b] = arms(90.0, 0.2, 0.2);
    both_ways(&[a.from_to(0.0, 2.0), b], |p| {
        p.ends(1, 0, Some(((0.0, -1.0), 0.1, 0)), None);
        p.ends(0, 0, None, Some(((-1.0, 0.0), -0.1, 1)));
    });
    // Equal tops from different bases: a mitre where both are, and below it the longer one closes the corner.
    let [a, b] = arms(90.0, 0.2, 0.2);
    both_ways(&[a, b.from_to(1.0, H)], |p| {
        let [low, high] = p.bands(0, 0) else {
            panic!("{:?}", p.bands(0, 0))
        };
        assert_eq!((low.z1, high.z0), (1.0, 1.0));
        p.check(&low.end, Some(((-1.0, 0.0), 0.1, 1)));
        p.check(&high.end, Some(((-1.0, 1.0), 0.0, 1)));
        p.ends(1, 0, Some(((1.0, -1.0), 0.0, 0)), None);
    });
}

#[test]
fn heights_closer_than_the_smallest_feature_make_one_band() {
    // Two partitions butt one wall, 0.5 mm apart in height; the wall between them is divided once, at the higher top.
    let long = wall(&[(0.0, 0.0), (8.0, 0.0)], 0.2).from_to(0.0, 4.0);
    let a = wall(&[(2.0, 0.0), (2.0, 3.0)], 0.3).from_to(0.0, 2.7);
    let b = wall(&[(5.0, 0.0), (5.0, 3.0)], 0.3).from_to(0.0, 2.7005);
    let p = plan(&[long, a, b]);
    p.check_disjoint();
    let [low, high] = p.bands(0, 0) else {
        panic!("{:?}", p.bands(0, 0))
    };
    assert_eq!((low.z1, high.z0, high.z1), (2.7005, 2.7005, 4.0));
    assert_eq!((low.gaps.len(), high.gaps.len()), (2, 0));
}

#[test]
fn joints_go_up_to_the_height_a_wall_is_built_to_under_a_roof() {
    // The shell states 2.7 m and rises to 5.9 m under its gable; the partition follows the roof to 4.5 m.
    let house = Wall {
        built: Some(5.9),
        ..shell()
    };
    let p = wall(&[(3.0, 3.0), (3.0, 5.9)], 0.1).from_to(0.0, 4.5);
    both_ways(&[house, p], |p| {
        p.ends(1, 0, None, Some(((0.0, 1.0), 5.8, 0)));
        assert_eq!(p.band(1, 0).z1, 4.5);
        for s in 0..4 {
            assert_eq!(p.band(0, s).z1, 5.9, "one cell from the floor to the roof");
        }
    });
}

#[test]
fn a_wall_inside_a_thicker_one_has_no_band_there() {
    // A stub across a thick wall, wholly inside it.
    let thick = wall(&[(-5.0, 0.0), (5.0, 0.0)], 0.6).from_to(0.0, 2.0);
    let stub = wall(&[(0.0, -0.2), (0.0, 0.2)], 0.1);
    let p = plan(&[thick, stub]);
    p.check_disjoint();
    let [band] = p.bands(1, 0) else {
        panic!("{:?}", p.bands(1, 0))
    };
    assert_eq!((band.z0, band.z1), (2.0, H));
}

// ---- Railings and parapets ----

#[test]
fn a_railing_never_changes_a_wall() {
    // At the corner of a wall's end and a railing the wall stays as it is, and the railing stops at its side.
    let w = wall(&[(5.0, 0.0), (0.0, 0.0)], 0.2);
    let rail = wall(&[(0.0, 0.0), (0.0, 5.0)], 0.04)
        .from_to(0.0, 1.0)
        .class(JoinClass::Railing);
    both_ways(&[w, rail], |p| {
        p.check(&p.bands(0, 0)[0].end, None);
        p.ends(1, 0, Some(((0.0, -1.0), -0.1, 0)), None);
    });
}

#[test]
fn a_parapet_butts_the_walls_it_runs_between() {
    let left = wall(&[(0.0, -1.0), (0.0, 1.0)], 0.2);
    let right = wall(&[(6.0, -1.0), (6.0, 1.0)], 0.2);
    let rim = wall(&[(0.05, 0.0), (5.95, 0.0)], 0.3)
        .from_to(0.0, 0.9)
        .class(JoinClass::Parapet);
    both_ways(&[rim, left, right], |p| {
        p.ends(
            0,
            0,
            Some(((-1.0, 0.0), -0.1, 1)),
            Some(((1.0, 0.0), 5.9, 2)),
        );
    });
}

// ---- What is far away ----

#[test]
fn the_joints_of_a_member_need_only_what_is_near() {
    let far = wall(&[(20.0, 0.0), (20.0, 5.0)], 0.3);
    let near = [shell(), wall(&[(3.0, 3.0), (3.0, 5.9)], 0.3)];
    let some = plan(&near);
    let all = plan(&[near[0].clone(), near[1].clone(), far]);
    assert_eq!(some.joints[..], all.joints[..2]);
}

#[test]
fn no_members_and_no_segments_are_no_trouble() {
    let none = Junctions::new(&[]);
    assert!(
        none.joints(0).segs.is_empty() && none.crossings(3).is_empty() && none.near(1).is_empty()
    );
    let mut empty = shell().member(0);
    empty.member.segs.clear();
    let jointed = [Jointed {
        member: &empty.member,
        class: JoinClass::Wall,
        tops: Vec::new(),
        built: None,
        ends: [None, None],
    }];
    assert!(Junctions::new(&jointed).joints(0).segs.is_empty());
}

/// What is worked out for one member is kept for the next, and it makes no difference which is asked first: not where ends
/// given on faces make three members outrank each other in a circle either.
#[test]
fn the_order_of_the_questions_does_not_matter() {
    let stub = |x: f64| wall(&[(x, 0.0), (x, 2.0)], 0.3);
    let plain = [
        shell(),
        stub(1.0),
        stub(3.0),
        wall(&[(0.0, 1.0), (8.0, 1.0)], 0.1),
    ];
    // The first is given on the second, the second is thicker than the third, the third thicker than the first.
    let circle = [
        wall(&[(-4.0, 0.0), (0.0, 0.0)], 0.1).on_face(1, 1, (-0.15, 0.0), (-1.0, 0.0)),
        wall(&[(0.0, 4.0), (0.0, 0.0)], 0.3),
        wall(&[(0.0, -4.0), (0.0, 0.0)], 0.2),
    ];
    for walls in [&plain[..], &circle[..]] {
        let forward = plan(walls);
        let members: Vec<_> = walls.iter().enumerate().map(|(i, w)| w.member(i)).collect();
        let jointed: Vec<Jointed> = walls
            .iter()
            .zip(&members)
            .map(|(w, m)| w.jointed(m))
            .collect();
        for first in 0..walls.len() {
            let all = Junctions::new(&jointed);
            assert_eq!(all.joints(first), forward.joints[first]);
            for i in (0..walls.len()).rev() {
                assert_eq!(all.crossings(i), forward.crossings[i]);
                assert_eq!(all.joints(i), forward.joints[i]);
            }
        }
    }
}

// ---- W-WALL-NEAR ----

#[test]
fn an_end_that_stops_short_is_reported() {
    // Between 10 mm and one thickness from the near face at y = 0.1.
    let bar = || wall(&[(0.0, 0.0), (8.0, 0.0)], 0.2);
    for (y, gap) in [
        (0.109, None),
        (0.111, Some(0.011)),
        (0.25, Some(0.15)),
        (0.3, Some(0.2)),
        (0.31, None),
    ] {
        let p = plan(&[bar(), wall(&[(3.0, 4.0), (3.0, y)], 0.1)]);
        let near = &p.near[1];
        assert_eq!(near.len(), usize::from(gap.is_some()), "{y}");
        let (Some(gap), Some(n)) = (gap, near.first()) else {
            continue;
        };
        close(n.gap, gap);
        assert_eq!(
            (n.end, n.other, n.face),
            (1, inst(0), Some((0, WallSide::Left)))
        );
        // One thickness of the bar: the other `justify` would bring the two together.
        assert_eq!(n.justify, gap == 0.2);
        assert!(p.near[0].is_empty());
    }
    let p = plan(&[bar(), wall(&[(3.0, 4.0), (3.0, 0.3)], 0.1)]);
    let w = p.near[1][0].warning("bar");
    assert_eq!(w.code, codes::W_WALL_NEAR);
    assert_eq!(
        w.message,
        "the end of this wall stops 200.0 mm short of `bar`, which is just its thickness: is its body on the wrong side \
         of its path?"
    );
}

#[test]
fn an_end_that_points_elsewhere_or_at_another_storey_is_not_near() {
    let bar = || wall(&[(0.0, 0.0), (8.0, 0.0)], 0.2);
    // Beside the wall and along it, more than a thickness from its face.
    assert!(plan(&[bar(), wall(&[(3.0, 0.31), (6.0, 0.31)], 0.2)]).near[1].is_empty());
    // Over it.
    assert!(
        plan(&[bar(), wall(&[(3.0, 4.0), (3.0, 0.2)], 0.2).from_to(H, 5.4)]).near[1].is_empty()
    );
    // On a face it was given.
    let given = wall(&[(3.0, 4.0), (3.0, 0.2)], 0.2).on_face(1, 5, (3.0, 0.2), (0.0, 1.0));
    assert!(plan(&[bar(), given]).near[1].is_empty());
}

/// "Its path end lies within T_SNAP of that member's nominal footprint", else "between 10 mm and one thickness away": the
/// distance is to the footprint, wherever that lies from the end. The bar's is y from -0.1 to 0.1, x from 0 to 8.
#[test]
fn an_end_is_near_whichever_way_the_other_wall_lies() {
    let bar = || wall(&[(0.0, 0.0), (8.0, 0.0)], 0.2);
    let diagonal = 0.05 * 2f64.sqrt();
    let (right, left) = (Some((0, WallSide::Right)), Some((0, WallSide::Left)));
    // from, to, the gap at each end, where the bar lies from there, and the face it would be joined to
    let cases = [
        // Past the far face: it is the face it came through that would stop it.
        (
            (3.0, 4.0),
            (3.0, -0.15),
            [None, Some((0.05, Miss::Past, left))],
        ),
        ((3.0, 4.0), (3.0, -0.31), [None, None]),
        (
            (3.0, -0.111),
            (3.0, 4.0),
            [Some((0.011, Miss::Past, left)), None],
        ),
        // Off the corner of the bar's end, and beside that end: in front of neither of its faces.
        (
            (8.05, 0.15),
            (8.05, 4.0),
            [Some((diagonal, Miss::Beside, None)), None],
        ),
        (
            (8.05, 0.05),
            (8.05, 4.0),
            [Some((0.05, Miss::Beside, None)), None],
        ),
        // In one line with the bar, 50 mm on: it is the bar's end that it looks at.
        (
            (8.05, 0.0),
            (12.0, 0.0),
            [Some((0.05, Miss::Ahead, None)), None],
        ),
        // Along the bar, on either side.
        (
            (3.0, 0.25),
            (6.0, 0.25),
            [
                Some((0.15, Miss::Beside, left)),
                Some((0.15, Miss::Beside, left)),
            ],
        ),
        (
            (6.0, -0.2),
            (12.0, -0.2),
            [Some((0.1, Miss::Beside, right)), None],
        ),
    ];
    for (from, to, want) in cases {
        for degrees in [0.0, 30.0] {
            let p = plan_at(&[bar(), wall(&[from, to], 0.2)], degrees);
            for (end, want) in want.into_iter().enumerate() {
                let got = p.near[1].iter().find(|n| n.end == end);
                let got = got.map(|n| (n.gap, n.miss, n.face, n.other));
                let (Some(got), Some(want)) = (got, want) else {
                    assert!(
                        got.is_none() && want.is_none(),
                        "{from:?} to {to:?}, end {end}: {got:?}"
                    );
                    continue;
                };
                close(got.0, want.0);
                assert_eq!(
                    (got.1, got.2, got.3),
                    (want.1, want.2, inst(0)),
                    "{from:?} to {to:?}"
                );
            }
        }
    }
    let say = |from, to| {
        plan(&[bar(), wall(&[from, to], 0.2)]).near[1][0]
            .warning("bar")
            .message
    };
    assert_eq!(
        say((3.0, 4.0), (3.0, -0.15)),
        "the end of this wall goes 50.0 mm past `bar`"
    );
    assert_eq!(
        say((8.05, 0.05), (8.05, 4.0)),
        "the start of this wall is 50.0 mm from `bar` and does not meet it"
    );
}

/// The same for one leg of another path, for a mass, and for the path's own first segment.
#[test]
fn an_end_is_near_a_leg_a_mass_and_its_own_path() {
    let p = plan(&[shell(), wall(&[(4.0, 3.0), (7.75, 3.0)], 0.1)]);
    // The inner face of the east wall is at x = 7.8.
    let [n] = p.near[1][..] else {
        panic!("{:?}", p.near)
    };
    close(n.gap, 0.05);
    assert_eq!(
        (n.end, n.miss, n.face),
        (1, Miss::Ahead, Some((1, WallSide::Left)))
    );

    let block = mass(&[(2.0, 0.0), (4.0, 0.0), (4.0, 1.0), (2.0, 1.0)]);
    let p = plan(&[block, wall(&[(3.0, 4.0), (3.0, 1.1)], 0.2)]);
    let [n] = p.near[1][..] else {
        panic!("{:?}", p.near)
    };
    close(n.gap, 0.1);
    assert_eq!(
        (n.end, n.miss, n.face, n.justify),
        (1, Miss::Ahead, None, false)
    );

    // A path that turns back and stops 50 mm short of its own first segment.
    let hook = [(0.0, 0.0), (6.0, 0.0), (6.0, 3.0), (3.0, 3.0), (3.0, 0.15)];
    let p = plan(&[wall(&hook, 0.2)]);
    let [n] = p.near[0][..] else {
        panic!("{:?}", p.near)
    };
    close(n.gap, 0.05);
    assert_eq!(
        (n.end, n.other, n.face),
        (1, inst(0), Some((0, WallSide::Left)))
    );
}
