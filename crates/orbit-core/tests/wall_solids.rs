//! The solids of walls: what the joints leave of them (4.6), capped by what covers them (4.5, 6.6), with their finishes
//! (4.8). Every expected number is worked out from the plan and the slopes.

mod wall_util;

use orbit_core::diag::codes;
use orbit_core::kernel::{skin_with, Cell};
use orbit_core::kinds::wall::members::seg_tops;
use orbit_core::kinds::wall::tall_top;
use orbit_core::{MaterialId, RES, V3};
use wall_util::solids::*;
use wall_util::*;

/// What rounding to the lattice may do to the volume of walls of some tens of square metres.
const ROUNDING: f64 = 1.0e-4;

fn shell(w: f64, d: f64, top: f64) -> Wall {
    along(rect(w, d), 0.2).from_to(0.0, top)
}

fn top_faces(c: &Cell) -> usize {
    c.sides().filter(|(_, p)| p.n.z > 0.1).count()
}

#[test]
fn a_wall_without_a_cover_is_its_strips_up_to_the_nominal_top() {
    built_both_ways(&[shell(8.0, 6.0, 2.7)], &[], |b| {
        // 8 × 6 less 7.6 × 5.6.
        within(b.solids[0].volume(), 5.44 * 2.7, ROUNDING);
        assert_eq!(b.solids[0].segs.len(), 4);
        for i in 0..4 {
            assert_eq!(b.one(0, i).faces.len(), 6);
        }
        assert!(b.solids[0].partial.is_empty());
        assert!(b.solids[0].partial_cover(&b.plan.walls[0]).is_none());
    });
}

#[test]
fn segments_of_unequal_top_stop_at_their_own() {
    let w = shell(8.0, 6.0, 2.7).edge("north", None, Some(4.0));
    built_both_ways(&[w], &[], |b| {
        // The north wall goes on over both corners: 8 m long above the others.
        within(b.solids[0].volume(), 5.44 * 2.7 + 8.0 * 0.2 * 1.3, ROUNDING);
    });
}

/// 6.11 case 1: 8 × 6 m, plate 3.6, 9:12.
#[test]
fn eave_and_gable_walls_under_a_gable_have_the_closed_forms_of_6_6() {
    built_both_ways(
        &[shell(8.0, 6.0, 3.6)],
        &[gable(8.0, 6.0, 3.6, 0.75, 0.45)],
        |b| {
            let [south, east, north, west] = [0, 1, 2, 3].map(|i| b.one(0, i));
            // "3.60 m at the outer face, 3.75 m at the inner face of a 200 mm wall under 9:12"
            for (cell, outer, inner) in [(south, 0.0, 0.2), (north, 6.0, 5.8)] {
                assert_eq!(cell.faces.len(), 6);
                for x in [0.0, 8.0] {
                    within(b.height(cell, x, outer), 3.6, 2.0 * RES);
                }
                for x in [0.2, 7.8] {
                    within(b.height(cell, x, inner), 3.75, 2.0 * RES);
                }
                // ∫ (8 − 2y)(3.6 + 0.75y) dy from 0 to 0.2
                within(cell.volume(), 5.76 - 0.024 - 0.004, ROUNDING);
            }
            // "a gable wall is a pentagon"
            for (cell, x) in [(west, 0.0), (east, 8.0)] {
                assert_eq!(
                    (cell.faces.len(), top_faces(cell), cell.verts.len()),
                    (7, 2, 10)
                );
                within(b.height(cell, x, 3.0), 5.85, 2.0 * RES);
                within(b.height(cell, x, 0.0), 3.6, 2.0 * RES);
                // ∫ over x from 0 to 0.2 of 3.6 (6 − 2x) + 0.75 (9 − x²)
                within(cell.volume(), 5.67 - 0.144 - 0.002, ROUNDING);
            }
            assert!(b.solids[0].partial.is_empty());
        },
    );
}

#[test]
fn walls_under_a_shed_are_bevelled_or_follow_the_plane() {
    // The low side is the south; 1 in 4.
    let over = Under {
        plan: vec![(-1.0, -1.0), (9.0, -1.0), (9.0, 7.0), (-1.0, 7.0)],
        slopes: vec![Slope(3.0, 0.0, 0.25)],
    };
    let w = shell(8.0, 6.0, 3.0).edge("north", None, Some(4.5));
    built_both_ways(&[w], &[over], |b| {
        for i in 0..4 {
            assert_eq!(
                (b.one(0, i).faces.len(), top_faces(b.one(0, i))),
                (6, 1),
                "segment {i}"
            );
        }
        within(b.height(b.one(0, 0), 0.0, 0.0), 3.0, 2.0 * RES);
        within(b.height(b.one(0, 0), 0.2, 0.2), 3.05, 2.0 * RES);
        within(b.height(b.one(0, 2), 0.0, 6.0), 4.5, 2.0 * RES);
        within(b.height(b.one(0, 2), 0.2, 5.8), 4.45, 2.0 * RES);
        within(b.height(b.one(0, 1), 8.0, 0.0), 3.0, 2.0 * RES);
        within(b.height(b.one(0, 1), 8.0, 6.0), 4.5, 2.0 * RES);
        // The mean height over a plan that is the same about y = 3 is the one there.
        within(b.solids[0].volume(), 5.44 * 3.75, ROUNDING);
    });
}

#[test]
fn a_gambrel_gable_wall_is_one_cell_with_four_tops() {
    let over = Under {
        plan: vec![(-0.3, -0.3), (8.3, -0.3), (8.3, 6.3), (-0.3, 6.3)],
        slopes: vec![
            Slope(3.0, 0.0, 2.0),
            Slope(4.5, 0.0, 0.5),
            Slope(15.0, 0.0, -2.0),
            Slope(7.5, 0.0, -0.5),
        ],
    };
    built_both_ways(&[shell(8.0, 6.0, 3.0)], &[over], |b| {
        let west = b.one(0, 3);
        assert_eq!((west.faces.len(), top_faces(west)), (9, 4));
        // The break is where 3 + 2y = 4.5 + y/2, and the ridge at y = 3.
        within(b.height(west, 0.0, 1.0), 5.0, 2.0 * RES);
        within(b.height(west, 0.0, 3.0), 6.0, 2.0 * RES);
    });
}

#[test]
fn a_partition_gets_a_sloped_head() {
    // Both thinner than the shell, so they butt its inner faces, and the thinner of them butts the other.
    let along_x = wall(&[(0.2, 2.0), (4.0, 2.0)], 0.1).from_to(0.0, 5.1375);
    let along_y = wall(&[(4.0, 0.2), (4.0, 5.8)], 0.16).from_to(0.0, 5.85);
    let house = shell(8.0, 6.0, 3.6);
    built_both_ways(
        &[house, along_x, along_y],
        &[gable(8.0, 6.0, 3.6, 0.75, 0.45)],
        |b| {
            let cell = b.one(1, 0);
            assert_eq!((cell.faces.len(), top_faces(cell)), (6, 1));
            for (y, z) in [(1.95, 3.6 + 0.75 * 1.95), (2.05, 3.6 + 0.75 * 2.05)] {
                within(b.height(cell, 0.2, y), z, 4.0 * RES);
                within(b.height(cell, 3.92, y), z, 4.0 * RES);
            }
            // The mean height is the one at y = 2.
            within(cell.volume(), 3.72 * 0.1 * 5.1, ROUNDING);
            // Between the inner faces, y from 0.2 to 5.8: twice the integral of 3.6 + 0.75y up to 3.
            let half = 3.6 * 2.8 + 0.75 * (9.0 - 0.04) / 2.0;
            within(b.solids[2].volume(), 0.16 * 2.0 * half, ROUNDING);
        },
    );
}

/// What 4.6 rule 2 says of a partition as thick as the shell whose top under the roof is above the plate: it is ranked by its
/// nominal height, comes first, and shows on the outside of the house. An end given on the inner face does not.
#[test]
fn a_taller_partition_of_equal_thickness_runs_through_the_shell_unless_it_ends_on_its_face() {
    let p = wall(&[(0.2, 2.0), (4.0, 2.0)], 0.2).from_to(0.0, 5.175);
    let on_face = p.clone().on_face(0, 0, (0.2, 2.0), (1.0, 0.0));
    let over = [gable(8.0, 6.0, 3.6, 0.75, 0.45)];
    for (p, from) in [(p, 0.0), (on_face, 0.2)] {
        built_both_ways(&[shell(8.0, 6.0, 3.6), p], &over, |b| {
            within(b.solids[1].volume(), (4.0 - from) * 0.2 * 5.1, ROUNDING);
        });
    }
}

/// "A garden wall that runs out from under the eaves keeps its own top beyond them."
#[test]
fn a_wall_that_runs_out_from_under_its_cover_keeps_its_top_there() {
    let w = wall(&[(4.0, 3.0), (12.0, 3.0)], 0.2).from_to(0.0, 2.0);
    built_both_ways(&[w], &[gable(8.0, 6.0, 3.6, 0.75, 0.45)], |b| {
        // Under the ridge to x = 8.45: the mean height over 100 mm on either side is 5.85 − 0.75 · 0.05.
        let under = 4.45 * 0.2 * 5.8125;
        within(b.solids[0].volume(), under + 3.55 * 0.2 * 2.0, ROUNDING);
        assert_eq!(b.solids[0].partial, [0]);
        let d = b.solids[0].partial_cover(&b.plan.walls[0]).unwrap();
        assert_eq!(d.code, codes::W_CAP_PARTIAL);
        assert!(d.message.contains("`e0`"), "{}", d.message);
    });
}

#[test]
fn a_cover_below_the_top_of_a_wall_trims_it() {
    let over = Under {
        plan: vec![(-1.0, -1.0), (3.0, -1.0), (3.0, 1.0), (-1.0, 1.0)],
        slopes: vec![Slope(2.2, 0.0, 0.0)],
    };
    let w = wall(&[(0.0, 0.0), (5.0, 0.0)], 0.2);
    built_both_ways(&[w.clone()], &[over.clone()], |b| {
        within(
            b.solids[0].volume(),
            0.2 * (3.0 * 2.2 + 2.0 * 2.7),
            ROUNDING,
        );
        assert_eq!(b.solids[0].partial, [0]);
    });
    // One that lies elsewhere changes nothing.
    let away = Under {
        plan: over.plan.iter().map(|p| (p.0 + 20.0, p.1)).collect(),
        ..over
    };
    built_both_ways(&[w], &[away], |b| {
        assert_eq!(b.solids[0].segs[0].cells.len(), 1);
        within(b.solids[0].volume(), 5.0 * 0.2 * 2.7, ROUNDING);
        // It is not under the cover anywhere, so nothing is said.
        assert!(b.solids[0].partial.is_empty());
    });
}

/// Regions of a cover may overlap: the higher one wins, and no cell is built twice.
#[test]
fn several_covers_are_made_disjoint() {
    let over = |x0: f64, x1: f64, z: f64| Under {
        plan: vec![(x0, -1.0), (x1, -1.0), (x1, 1.0), (x0, 1.0)],
        slopes: vec![Slope(z, 0.0, 0.0)],
    };
    let w = wall(&[(0.0, 0.0), (10.0, 0.0)], 0.2).from_to(0.0, 2.0);
    for covers in [
        [over(-1.0, 5.0, 3.0), over(4.0, 11.0, 4.0)],
        [over(4.0, 11.0, 4.0), over(-1.0, 5.0, 3.0)],
    ] {
        built_both_ways(&[w.clone()], &covers, |b| {
            within(
                b.solids[0].volume(),
                0.2 * (4.0 * 3.0 + 6.0 * 4.0),
                ROUNDING,
            );
            assert!(b.solids[0].partial.is_empty());
        });
    }
}

#[test]
fn the_wall_is_built_as_high_as_its_cover_is_over_it() {
    let over = gable(8.0, 6.0, 3.6, 0.75, 0.45);
    for degrees in [0.0, 30.0] {
        let cover = [over.region(degrees)];
        let p = plan_at(
            &[shell(8.0, 6.0, 3.6), wall(&[(1.0, 1.0), (3.0, 1.0)], 0.2)],
            degrees,
        );
        let tall = |i: usize| {
            let m = &p.walls[i].member;
            tall_top(m, &seg_tops(m, |_| 0.0), &cover)
        };
        within(tall(0), 5.85, 4.0 * RES);
        within(tall(1), 3.6 + 0.75 * 1.1, 4.0 * RES);
        // A stated top above the cover stays: what becomes of it there is settled by 4.5 rule 3.
        let high = wall(&[(1.0, 1.0), (3.0, 1.0)], 0.2).from_to(0.0, 9.0);
        let m = plan_at(&[high], degrees).walls[0].member.clone();
        close(tall_top(&m, &[9.0], &cover), 9.0);
    }
}

// ---- Finishes (4.8) ----

/// The area of the skin of some cells by material, and by whether it is upright.
fn painted(cells: &[Cell], m: MaterialId) -> f64 {
    let skin = skin_with(cells, |_| CORE).unwrap();
    let pieces = skin.pieces.iter().filter(|p| p.material == m);
    pieces
        .map(|p| {
            let ring: Vec<V3> = p
                .ring
                .iter()
                .map(|i| skin.verts[*i as usize].to_v3())
                .collect();
            let sum = (1..ring.len() - 1).fold(V3::ZERO, |s, i| {
                s + (ring[i] - ring[0]).cross(ring[i + 1] - ring[0])
            });
            sum.length() / 2.0
        })
        .sum()
}

#[test]
fn the_two_faces_carry_their_finishes_and_the_rest_is_core() {
    built_both_ways(&[shell(8.0, 6.0, 2.7)], &[], |b| {
        let cells = b.cells(0);
        within(painted(&cells, OUTSIDE), 28.0 * 2.7, 1e-3);
        within(painted(&cells, INSIDE), 26.4 * 2.7, 1e-3);
        within(painted(&cells, CORE), 2.0 * 5.44, 1e-3);
    });
}

#[test]
fn an_end_that_shows_over_a_lower_corner_is_finished_like_the_face_it_carries_on() {
    let w = shell(8.0, 6.0, 2.7).edge("north", None, Some(4.0));
    built_both_ways(&[w], &[], |b| {
        // Above the others the north wall shows its outside, its inside and both ends, which are in the planes of the east
        // and the west face.
        let cells = b.cells(0);
        within(
            painted(&cells, OUTSIDE),
            28.0 * 2.7 + (8.0 + 0.4) * 1.3,
            1e-3,
        );
        within(painted(&cells, INSIDE), 26.4 * 2.7 + 8.0 * 1.3, 1e-3);
    });
}

#[test]
fn a_free_end_is_bare() {
    built_both_ways(&[wall(&[(0.0, 0.0), (5.0, 0.0)], 0.2)], &[], |b| {
        let cells = b.cells(0);
        within(painted(&cells, OUTSIDE), 5.0 * 2.7, 1e-3);
        within(painted(&cells, INSIDE), 5.0 * 2.7, 1e-3);
        within(painted(&cells, CORE), 2.0 * 0.2 * (5.0 + 2.7), 1e-3);
    });
}

/// A cover whose edge takes a tip of 0.4 mm off the corner of a wall leaves a piece no solid may have there: it is taken
/// out and listed.
#[test]
fn a_tip_too_thin_to_build_is_listed_as_dropped() {
    let over = Under {
        plan: vec![(-1.0, -5.0), (3.9996, -5.0), (3.9996, 5.0), (-1.0, 5.0)],
        slopes: vec![Slope(2.0, 0.0, 0.3)],
    };
    for degrees in [0.0, 30.0] {
        let b = build(
            &[wall(&[(0.0, 0.0), (4.0, 0.0)], 0.2)],
            &[over.clone()],
            degrees,
        );
        let s = &b.solids[0];
        assert!(!s.dropped.is_empty());
        let lost: f64 = s.dropped.iter().map(Cell::volume).sum();
        assert!(lost <= 0.0004 * 0.2 * 2.7 + 1e-6, "{lost}");
        // Nobody is told that the wall runs out from under its cover for that.
        assert!(s.partial.is_empty());
        within(
            s.volume() + lost,
            0.2 * (3.9996 * 2.0 + 0.0004 * 2.7),
            ROUNDING,
        );
    }
}
