//! Runs of glazing: bays, mullions, rails and panes, their corners and their ends (4.6, 8.2). Every test runs on the plan as
//! drawn and on the plan turned 30 degrees; the expected numbers are worked out by hand from the parameters.

mod wall_util;

use orbit_core::diag::codes;
use orbit_core::eval::HostForm;
use orbit_core::kernel::{contact, Solid};
use orbit_core::kinds::opening::Materials;
use orbit_core::MaterialId;
use orbit_core::{Plane, V3};
use wall_util::frames::*;
use wall_util::solids::*;
use wall_util::*;

const EPS: f64 = 1e-5;

#[track_caller]
fn same(got: &[[f64; 2]], want: &[[f64; 2]]) {
    assert_eq!(got.len(), want.len(), "got {got:?}, want {want:?}");
    for (g, w) in got.iter().zip(want) {
        assert!(
            (g[0] - w[0]).abs() < EPS && (g[1] - w[1]).abs() < EPS,
            "got {got:?}, want {want:?}"
        );
    }
}

fn axis(boxes: &[[[f64; 2]; 3]], i: usize) -> Vec<[f64; 2]> {
    boxes.iter().map(|b| b[i]).collect()
}

/// The area of what runs show at a height.
fn area_at(g: &Glazed, runs: impl IntoIterator<Item = usize>, z: f64) -> f64 {
    let cells = runs
        .into_iter()
        .flat_map(|i| g.solids[i].cells.clone())
        .collect();
    let cut = Plane::through(V3::Z * z, V3::Z);
    Solid { cells }.section(&cut).area()
}

// ---- Bays ----

#[test]
fn a_run_of_n_bays_has_n_panes_and_n_plus_1_mullions() {
    for n in 1..=9usize {
        let l = 1.2 * n as f64;
        glazed_both_ways(&[glass(&[(0.0, 0.0), (l, 0.0)])], &[], |g| {
            let run = &g.glazing[0];
            assert_eq!((run.bay_count(), run.bays.len()), (n, 1));
            close(run.length(), l);
            close(run.bays[0].width, 1.2);
            close(run.area(&[2.7]), l * 2.7);
            // On each bay line a mullion 50 mm wide; the outer two stand inside the ends of the run.
            let w = 0.05;
            let line = |i: usize| match i {
                0 => [0.0, w],
                i if i == n => [l - w, l],
                i => [1.2 * i as f64 - w / 2.0, 1.2 * i as f64 + w / 2.0],
            };
            let mullions = g.boxes(0, 0, "mullion");
            let lines: Vec<[f64; 2]> = (0..=n).map(line).collect();
            same(&axis(&mullions, 0), &lines);
            same(&axis(&mullions, 1), &vec![[0.0, 0.1]; n + 1]);
            same(&axis(&mullions, 2), &vec![[0.0, 2.7]; n + 1]);
            // One pane between each two, 24 mm thick in the middle of the depth, between the two rails.
            let panes = g.boxes(0, 0, "glass");
            let between: Vec<[f64; 2]> = lines.windows(2).map(|p| [p[0][1], p[1][0]]).collect();
            same(&axis(&panes, 0), &between);
            same(&axis(&panes, 1), &vec![[0.038, 0.062]; n]);
            same(&axis(&panes, 2), &vec![[0.05, 2.65]; n]);
            // A rail at the foot and one at the head of each bay.
            let rails = g.boxes(0, 0, "rail");
            assert_eq!(rails.len(), 2 * n);
            for (i, bay) in between.iter().enumerate() {
                same(&axis(&rails[2 * i..2 * i + 2], 0), &[*bay, *bay]);
                same(&axis(&rails[2 * i..2 * i + 2], 1), &[[0.0, 0.1]; 2]);
                same(
                    &axis(&rails[2 * i..2 * i + 2], 2),
                    &[[0.0, 0.05], [2.65, 2.7]],
                );
            }
        });
    }
}

#[test]
fn the_count_of_bays_is_the_length_over_the_width_rounded() {
    // `n = max(1, round(L / bays))`, halves up.
    for (l, bays, n) in [
        (8.2, 1.1, 7),
        (5.4, 1.1, 5),
        (6.0, 1.2, 5),
        (0.5, 1.2, 1),
        (1.8, 1.2, 2),
        (1.79, 1.2, 1),
        (3.0, 1.2, 3),
        (3.6, 1.2, 3),
    ] {
        let run = glass(&[(0.0, 0.0), (l, 0.0)]).bays(bays);
        glazed_both_ways(&[run], &[], |g| {
            let b = &g.glazing[0].bays[0];
            assert_eq!(b.count, n, "{l} by {bays}");
            close(b.width, l / n as f64);
            assert_eq!(b.lines.len(), n + 1);
            for (i, line) in b.lines.iter().enumerate() {
                close(*line, l * i as f64 / n as f64);
            }
        });
    }
}

#[test]
fn rails_stand_at_their_heights_above_the_sill() {
    let run = glass(&[(0.0, 0.0), (2.4, 0.0)])
        .rails(&[2.0, 1.1])
        .sill(0.3)
        .from_to(1.0, 4.0);
    glazed_both_ways(&[run], &[], |g| {
        // The foot of the run is at 1.3; the middles of the rails are at 2.4 and 3.3.
        let up = [[1.3, 1.35], [2.375, 2.425], [3.275, 3.325], [3.95, 4.0]];
        let rails = g.boxes(0, 0, "rail");
        same(&axis(&rails[..4], 2), &up);
        same(&axis(&rails[4..], 2), &up);
        let panes = g.boxes(0, 0, "glass");
        let between = [[1.35, 2.375], [2.425, 3.275], [3.325, 3.95]];
        same(&axis(&panes[..3], 2), &between);
        let m = g.boxes(0, 0, "mullion");
        assert!(m.iter().all(|b| (b[2][0] - 1.3).abs() < EPS));
    });
}

#[test]
fn what_leaves_no_room_for_a_pane_is_refused() {
    let l = |l: f64| glass(&[(0.0, 0.0), (l, 0.0)]);
    let lay = |r: &Run| r.lay(&r.wall.member(0));
    let code = |r: Run| lay(&r).unwrap_err().code;
    assert_eq!(code(l(5.0).bays(0.069)), codes::E_RANGE);
    assert_eq!(code(l(5.0).bays(f64::NAN)), codes::E_RANGE);
    assert_eq!(code(l(5.0).sill(-0.1)), codes::E_RANGE);
    assert_eq!(code(l(5.0).rails(&[0.09])), codes::E_RANGE);
    assert_eq!(code(l(5.0).rails(&[1.0, 1.06])), codes::E_RANGE);
    assert_eq!(code(l(0.1)), codes::E_RANGE);
    let mut thin = l(5.0);
    thin.mullion = 0.0;
    assert_eq!(code(thin), codes::E_THIN);
    // Fifty bays of 100 mm: the outer two lose half a mullion and keep a pane of 25 mm. With 72 they would keep none.
    assert!(lay(&l(5.0).bays(0.1)).is_ok());
    assert_eq!(code(l(5.0).bays(0.07)), codes::E_RANGE);
    assert!(lay(&l(5.0).rails(&[0.095])).is_ok());
    // What depends on the head is known when the head is.
    let low = l(5.0).from_to(0.0, 0.11);
    let tall = l(5.0).rails(&[2.62]);
    for r in [low, tall] {
        let g = lay(&r).unwrap();
        let p = plan(&[r.wall.clone()]);
        let e = g.solid(&[r.wall.top], &p.joints[0], &[], &[]).unwrap_err();
        assert_eq!(e.code, codes::E_RANGE, "{}", e.message);
    }
}

#[test]
fn parts_have_the_material_of_the_frame_or_of_the_glass() {
    glazed_both_ways(&[glass(&[(0.0, 0.0), (3.6, 0.0), (3.6, 2.4)])], &[], |g| {
        let materials = Materials {
            frame: MaterialId(1),
            leaf: MaterialId(2),
            glass: MaterialId(3),
        };
        let parts = g.solids[0].parts(&materials);
        let kinds: Vec<(u16, &str, MaterialId, usize)> = parts
            .iter()
            .map(|p| (p.piece, &*p.role, p.material, p.solid.cells.len()))
            .collect();
        let (frame, pane) = (materials.frame, materials.glass);
        // Three bays and two: a mullion on every line, the one at the corner in two halves.
        assert_eq!(
            kinds,
            [
                (0, "mullion", frame, 4),
                (0, "rail", frame, 6),
                (0, "glass", pane, 3),
                (1, "mullion", frame, 3),
                (1, "rail", frame, 4),
                (1, "glass", pane, 2),
            ]
        );
    });
}

// ---- Corners ----

#[test]
fn a_corner_of_the_path_has_one_post_made_of_two_halves() {
    // Outside of a square corner, turning left: the outer corner of the post is 50 mm past the vertex on both sides.
    glazed_both_ways(&[glass(&[(0.0, 0.0), (3.6, 0.0), (3.6, 2.4)])], &[], |g| {
        let halves = [g.boxes(0, 0, "mullion"), g.boxes(0, 1, "mullion")];
        let [first, second] = &halves;
        same(&[first[3][0], second[0][0]], &[[3.55, 3.65], [-0.05, 0.05]]);
        // The post is the square of 100 by 100 mm, beside the five mullions of 50 by 100 mm.
        let cells = g.solids[0].role("mullion").cloned().collect();
        let cut = Plane::through(V3::Z, V3::Z);
        let area = Solid { cells }.section(&cut).area();
        within(area, 0.01 + 5.0 * 0.005, 1e-5);
        // The panes next to the corner reach from the mullion to the post.
        same(&axis(&g.boxes(0, 0, "glass")[2..], 0), &[[2.425, 3.55]]);
        same(&axis(&g.boxes(0, 1, "glass")[..1], 0), &[[0.05, 1.175]]);
    });
}

#[test]
fn a_glass_corner_has_no_post_and_no_overlap() {
    let run = glass(&[(0.0, 0.0), (3.6, 0.0), (3.6, 2.4)]).no_posts();
    glazed_both_ways(&[run], &[], |g| {
        // 3 + 2 bays, and one mullion less than with a post on each side of the corner.
        assert_eq!(g.boxes(0, 0, "mullion").len(), 3);
        assert_eq!(g.boxes(0, 1, "mullion").len(), 2);
        // The panes run on to the mitre: 12 mm past the vertex on the outside of the glass.
        let panes = [g.boxes(0, 0, "glass"), g.boxes(0, 1, "glass")];
        same(
            &[panes[0][2][0], panes[1][0][0]],
            &[[2.425, 3.612], [-0.012, 1.175]],
        );
        // They touch in the mitre: 24 mm across at 45 degrees, from the rail at the foot to that at the head.
        let near = |c: &&orbit_core::kernel::Cell| {
            let p = turned(v(3.6, 0.0), g.plan.degrees);
            openings::inside(c, (p + turned(v(-0.001, 0.0), g.plan.degrees)).with_z(1.0))
                || openings::inside(c, (p + turned(v(0.0, 0.001), g.plan.degrees)).with_z(1.0))
        };
        let met: Vec<_> = g.solids[0].role("glass").filter(near).collect();
        let [a, b] = met.as_slice() else {
            panic!("{} panes at the corner", met.len())
        };
        let c = contact(a, b).expect("glass to glass");
        within(c.area, 0.024 * 2f64.sqrt() * 2.6, 1e-5);
    });
}

#[test]
fn two_runs_that_meet_make_the_corner_one_run_would() {
    for posts in [true, false] {
        let set = |r: Run| if posts { r } else { r.no_posts() };
        let one = set(glass(&[(0.0, 0.0), (3.6, 0.0), (3.6, 2.4)]));
        let a = set(glass(&[(0.0, 0.0), (3.6, 0.0)]));
        let b = set(glass(&[(3.6, 0.0), (3.6, 2.4)]));
        for degrees in [0.0, 30.0] {
            let (one, two) = (
                glazed(&[one.clone()], &[], degrees),
                glazed(&[a.clone(), b.clone()], &[], degrees),
            );
            for role in ["mullion", "rail", "glass"] {
                for seg in 0..2 {
                    let (x, y) = (one.boxes(0, seg, role), two.boxes(seg, 0, role));
                    for i in 0..3 {
                        same(&axis(&y, i), &axis(&x, i));
                    }
                }
            }
            within(volume(&two.all()), volume(&one.all()), 1e-7);
        }
    }
}

#[test]
fn a_closed_run_has_a_corner_at_every_vertex() {
    for (posts, per_side) in [(true, 4), (false, 2)] {
        let run = glass_along(rect(3.6, 3.6));
        let run = if posts { run } else { run.no_posts() };
        glazed_both_ways(&[run], &[], |g| {
            for seg in 0..4 {
                assert_eq!(g.boxes(0, seg, "mullion").len(), per_side);
                assert_eq!(g.boxes(0, seg, "glass").len(), 3);
                assert_eq!(g.boxes(0, seg, "rail").len(), 6);
            }
            // The head rail is a closed ring 100 mm wide.
            within(area_at(g, [0], 2.69), 3.7 * 3.7 - 3.5 * 3.5, 1e-5);
        });
    }
}

#[test]
fn corners_of_any_angle_are_filled_and_disjoint() {
    for degrees in [20.0f64, 45.0, 60.0, 90.0, 120.0, 150.0, 170.0] {
        let t = degrees.to_radians();
        let end = (3.6 + 3.0 * t.cos(), 3.0 * t.sin());
        for posts in [true, false] {
            for turn in [1.0, -1.0] {
                let run = glass(&[(0.0, 0.0), (3.6, 0.0), (end.0, turn * end.1)]);
                let run = if posts { run } else { run.no_posts() };
                for at in [0.0, 30.0] {
                    let g = glazed(&[run.clone()], &[], at);
                    // The rail at the head is the whole of the nominal strips, whatever the angle.
                    let strips = g.plan.strips();
                    let area: f64 = strips.iter().map(|s| shoelace(s)).sum();
                    within(area_at(&g, [0], 2.69), area, 2e-5);
                }
            }
        }
    }
}

// ---- Ends ----

#[test]
fn a_run_that_ends_at_a_wall_shortens_its_last_pane_and_keeps_its_bays() {
    // The wall is 400 mm thick, its middle on the end of the path: its face is 200 mm inside the run.
    let run = glass(&[(0.0, 0.0), (6.0, 0.0)]);
    let w = wall(&[(6.0, -2.0), (6.0, 2.0)], 0.4);
    glazed_both_ways(&[run], &[w], |g| {
        assert_eq!(g.glazing[0].bays[0].count, 5);
        let m = g.boxes(0, 0, "mullion");
        let lines = [
            [0.0, 0.05],
            [1.175, 1.225],
            [2.375, 2.425],
            [3.575, 3.625],
            [4.775, 4.825],
            [5.75, 5.8],
        ];
        same(&axis(&m, 0), &lines);
        same(&axis(&g.boxes(0, 0, "glass")[4..], 0), &[[4.825, 5.75]]);
    });
}

#[test]
fn a_mullion_too_near_to_an_end_is_the_one_at_the_end() {
    // The face of the wall is 1.23 m from the last line but one: at 4.77, inside the mullion at 4.8.
    let run = glass(&[(0.0, 0.0), (6.0, 0.0)]);
    let w = wall(&[(6.0, -2.0), (6.0, 2.0)], 2.46);
    glazed_both_ways(&[run], &[w], |g| {
        let m = g.boxes(0, 0, "mullion");
        assert_eq!(m.len(), 5);
        assert!((m[4][0][1] - 4.77).abs() < EPS);
        assert_eq!(g.boxes(0, 0, "glass").len(), 4);
    });
}

#[test]
fn a_shaft_meets_what_is_beside_it_in_each_band_of_heights() {
    // As in `a_glazing_shaft_has_a_different_end_in_each_band`: a wall 0.4 thick to 3 m, one of 0.2 to 4 m, free above.
    let run = glass(&[(5.0, 0.0), (0.0, 0.0)]).from_to(0.0, 6.0);
    let low = wall(&[(0.0, -2.0), (0.0, 2.0)], 0.4).from_to(0.0, 3.0);
    let high = wall(&[(0.0, -2.0), (0.0, 2.0)], 0.2).from_to(3.0, 4.0);
    glazed_both_ways(&[run], &[low, high], |g| {
        let last: Vec<[[f64; 2]; 3]> = g
            .boxes(0, 0, "mullion")
            .into_iter()
            .filter(|b| b[0][0] > 4.0)
            .collect();
        same(&axis(&last, 0), &[[4.75, 4.8], [4.85, 4.9], [4.95, 5.0]]);
        same(&axis(&last, 2), &[[0.0, 3.0], [3.0, 4.0], [4.0, 6.0]]);
        // The last bay is closed by a rail on the head of each wall it goes on over, and glass is under it.
        let rails: Vec<[[f64; 2]; 3]> = g
            .boxes(0, 0, "rail")
            .into_iter()
            .filter(|b| b[0][0] > 3.7)
            .collect();
        let mut up = axis(&rails, 2);
        up.sort_by(|a, b| a[0].total_cmp(&b[0]));
        same(&up, &[[0.0, 0.05], [3.0, 3.05], [4.0, 4.05], [5.95, 6.0]]);
    });
}

// ---- The head ----

#[test]
fn the_head_is_one_level_face_a_roof_can_bear_on() {
    // Model C: a flat roof on the shaft bears on half of its top at least (12.3 F3). It has all of it.
    for posts in [true, false] {
        let run = glass(&[(0.0, 0.0), (4.0, 0.0), (4.0, 3.0)]).from_to(0.0, 8.3);
        let run = if posts { run } else { run.no_posts() };
        glazed_both_ways(&[run], &[], |g| {
            let top: f64 = g.solids[0]
                .cells
                .iter()
                .flat_map(|c| c.sides().map(move |(f, p)| (c, f, p)))
                .filter(|(c, f, p)| {
                    p.n.z > 0.999 && c.ring(f).all(|v| (v.to_v3().z - 8.3).abs() < 1e-5)
                })
                .map(|(c, f, _)| {
                    let ring: Vec<_> = c.ring(f).map(|p| p.to_v3().xy()).collect();
                    shoelace(&ring).abs()
                })
                .sum();
            // The two strips of a corner: 4.05 + 3.05 outside, 3.95 + 2.95 inside, 100 mm wide.
            within(top, 0.1 * (4.0 + 3.0), 1e-5);
        });
    }
}

// ---- Faces ----

#[test]
fn a_face_counts_its_bays_from_the_left_as_seen_from_outside() {
    // Cut at different lines from either side: 5 bays over 6 m with the two outer mullions inside.
    glazed_both_ways(&[glass(&[(0.0, 0.0), (6.0, 0.0)])], &[], |g| {
        let want = [0.025, 1.2, 2.4, 3.6, 4.8, 5.975];
        for name in ["right", "left"] {
            let (face, _, _) = g.face(0, name);
            let HostForm::Framed {
                bays,
                depth,
                mullion,
            } = &face.host
            else {
                panic!("{:?}", face.host)
            };
            close(*depth, 0.1);
            close(*mullion, 0.05);
            assert_eq!(bays.len(), 6);
            for (b, w) in bays.iter().zip(want) {
                close(*b, w);
            }
            close(face.extent.x, 6.0);
            close(face.extent.y, 2.7);
        }
    });
}
