//! Section 5.3, the operations on one cell: `from_planes`, `split`, `volume`, `centroid`, `aabb`, on inputs along the axes
//! and oblique; and the checkers of 5.5 on cells that break each invariant.

mod kernel_util;

use std::collections::BTreeSet;

use kernel_util::*;
use orbit_core::kernel::tol::{MIN_FEATURE, RES, T_ON, WORLD_MAX};
use orbit_core::kernel::{check, Cell, ConvexRegion, FaceOrigin, Solid};
use orbit_core::num::{Frame, P3i, Plane, V2, V3};
use proptest::prelude::*;

fn box_planes(f: &Frame, lo: [f64; 3], hi: [f64; 3]) -> Vec<Plane> {
    vec![
        plane(f, [-1.0, 0.0, 0.0], -lo[0]),
        plane(f, [1.0, 0.0, 0.0], hi[0]),
        plane(f, [0.0, -1.0, 0.0], -lo[1]),
        plane(f, [0.0, 1.0, 0.0], hi[1]),
        plane(f, [0.0, 0.0, -1.0], -lo[2]),
        plane(f, [0.0, 0.0, 1.0], hi[2]),
    ]
}

fn one(c: Cell) -> Solid {
    Solid { cells: vec![c] }
}

#[test]
fn from_planes_gives_a_box() {
    for (name, f) in frames() {
        let c = Cell::from_planes(&box_planes(&f, [1.0, 2.0, 0.5], [4.0, 4.5, 3.0])).unwrap();
        assert_eq!(
            (c.verts.len(), c.faces.len(), c.planes.len()),
            (8, 6, 6),
            "{name}"
        );
        assert_eq!(check::k1(&c), Ok(()), "{name}");
        assert_volume(&one(c.clone()), 3.0 * 2.5 * 2.5, name);
        let centre = f.point(V3::new(2.5, 3.25, 1.75));
        assert!((c.centroid() - centre).length() < RES, "{name}");
        assert!(
            (c.surface_area() - 2.0 * (7.5 + 7.5 + 6.25)).abs() < 1e-4,
            "{name}"
        );
    }
}

#[test]
fn from_planes_gives_a_tetrahedron_and_a_wedge() {
    for (name, f) in frames() {
        // The corner tetrahedron with legs 2, 3 and 6 has a sixth of the box's volume and its centroid at a quarter.
        let mut planes = box_planes(&f, [0.0; 3], [50.0; 3]);
        planes.push(plane(&f, [1.0 / 2.0, 1.0 / 3.0, 1.0 / 6.0], 1.0));
        let c = Cell::from_planes(&planes).unwrap();
        assert_eq!((c.verts.len(), c.faces.len()), (4, 4), "{name}");
        assert_volume(&one(c.clone()), 6.0, name);
        assert!(
            (c.centroid() - f.point(V3::new(0.5, 0.75, 1.5))).length() < 2.0 * RES,
            "{name}"
        );

        // A gable of span 6, rise 2 and length 5.
        let wedge = Cell::from_planes(&[
            plane(&f, [0.0, 0.0, -1.0], 0.0),
            plane(&f, [0.0, -1.0, 0.0], 0.0),
            plane(&f, [0.0, 1.0, 0.0], 5.0),
            plane(&f, [-2.0, 0.0, 3.0], 0.0),
            plane(&f, [2.0, 0.0, 3.0], 12.0),
        ])
        .unwrap();
        assert_eq!((wedge.verts.len(), wedge.faces.len()), (6, 5), "{name}");
        assert_volume(&one(wedge), 30.0, name);
    }
}

#[test]
fn from_planes_removes_redundant_planes_and_keeps_the_numbers_of_the_rest() {
    for (name, f) in frames() {
        let mut planes = box_planes(&f, [0.0; 3], [2.0; 3]);
        planes.insert(0, plane(&f, [1.0, 1.0, 1.0], 9.0)); // clear of the box
        planes.push(planes[2]); // a repeat
        planes.push(plane(&f, [1.0, 1.0, 0.0], 4.0)); // touches an edge
        let c = Cell::from_planes(&planes).unwrap();
        assert_eq!(
            (c.planes.len(), c.faces.len(), c.verts.len()),
            (6, 6, 8),
            "{name}"
        );
        let features: Vec<u32> = c.faces.iter().map(|f| f.origin.feature).collect();
        assert_eq!(features, [1, 2, 3, 4, 5, 6], "{name}");
    }
}

#[test]
fn from_planes_of_nothing_is_none() {
    for (name, f) in frames() {
        let mut empty = box_planes(&f, [0.0; 3], [2.0; 3]);
        empty.push(plane(&f, [1.0, 1.0, 1.0], -0.5));
        assert_eq!(Cell::from_planes(&empty), None, "{name}: empty");
        let thin = box_planes(&f, [0.0; 3], [2.0, 2.0, MIN_FEATURE - 4.0 * RES]);
        assert_eq!(Cell::from_planes(&thin), None, "{name}: thin");
        let thick = box_planes(&f, [0.0; 3], [2.0, 2.0, MIN_FEATURE + 4.0 * RES]);
        assert!(
            Cell::from_planes(&thick).is_some(),
            "{name}: just thick enough"
        );
    }
    let nan = Plane {
        n: V3::X,
        d: f64::NAN,
    };
    let long = Plane {
        n: V3::X * 2.0,
        d: 1.0,
    };
    assert_eq!(Cell::from_planes(&[nan]), None);
    assert_eq!(Cell::from_planes(&[long]), None);
}

#[test]
fn an_unbounded_region_is_told_from_a_bounded_one() {
    for (name, f) in frames() {
        let planes = box_planes(&f, [0.0; 3], [2.0; 3]);
        let bounded = |planes: &[Plane]| {
            ConvexRegion {
                planes: planes.to_vec(),
            }
            .is_bounded()
        };
        assert!(bounded(&planes), "{name}");
        for skip in 0..6 {
            let mut open = planes.clone();
            open.remove(skip);
            assert!(!bounded(&open), "{name}: without plane {skip}");
        }
        assert!(!bounded(&[]), "{name}");
    }
    // Clipped to the world, the half-space below z = 0 is half of the world box.
    let half = Cell::from_planes(&[Plane { n: V3::Z, d: 0.0 }]).unwrap();
    assert_eq!(half.volume(), 4.0 * WORLD_MAX * WORLD_MAX * WORLD_MAX);
}

#[test]
fn between_two_slopes() {
    // A 4 by 3 bay under a plane that rises 1 in 2 along x, 0.3 thick measured upright.
    let ring = [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)].map(|(x, y)| V2::new(x, y));
    let world = Frame::WORLD;
    let (under, top) = (
        plane(&world, [1.0, 0.0, -2.0], -4.0),
        plane(&world, [-1.0, 0.0, 2.0], 4.6),
    );
    let c = Cell::between(&ring, &under, &top).unwrap();
    assert_volume(&one(c.clone()), 4.0 * 3.0 * 0.3, "slab");
    assert_eq!(
        c.faces.iter().map(|f| f.origin.feature).collect::<Vec<_>>(),
        [0, 1, 2, 3, 4, 5]
    );
    assert!((c.aabb().max.z - 4.3).abs() < RES && (c.aabb().min.z - 2.0).abs() < RES);
    // Two planes that cross inside the bay leave a wedge.
    let level = plane(&world, [0.0, 0.0, 1.0], 3.0);
    let c = Cell::between(&ring, &under, &level).unwrap();
    assert_volume(&one(c.clone()), 2.0 * 1.0 / 2.0 * 3.0, "wedge");
    assert_eq!(c.faces.len(), 5);
    assert_eq!(Cell::between(&ring, &top.flipped(), &under.flipped()), None);
    assert_eq!(Cell::between(&ring[..2], &under, &top), None);
}

#[test]
fn split_shares_the_cut_plane_and_inherits_the_parent_and_the_tag() {
    for (name, f) in frames() {
        let mut c = cell(&f, [0.0; 3], [4.0, 3.0, 2.0]);
        c.parent = 7;
        c.tag.index = 3;
        let p = plane(&f, [1.0, 0.0, 0.0], 1.5);
        let (Some(below), Some(above)) = c.split(&p) else {
            panic!("{name}: both sides have a part");
        };
        assert_volume(&one(below.clone()), 9.0, name);
        assert_volume(&one(above.clone()), 15.0, name);
        for (part, facing) in [(&below, p), (&above, p.flipped())] {
            assert_eq!((part.parent, part.tag.index), (7, 3), "{name}");
            let cap = part.faces.last().unwrap();
            assert_eq!(part.planes[cap.plane as usize], facing, "{name}");
            assert_eq!(cap.origin, FaceOrigin::CUT, "{name}");
        }
        // The two caps have the same corners, so nothing can show between them.
        let corners = |c: &Cell| {
            let mut v: Vec<P3i> = c.ring(c.faces.last().unwrap()).collect();
            v.sort();
            v
        };
        assert_eq!(corners(&below), corners(&above), "{name}");
        assert_tiles(&one(c), &[&one(below), &one(above)], name);
    }
}

/// Which side of a cut keeps what: planes that miss, touch a face, an edge or a vertex, and pass through them.
#[test]
fn split_through_faces_edges_and_vertices() {
    // (what, normal, offset, volume below, volume above, faces below, faces above) for the box 4 by 3 by 2.
    type Case = (&'static str, [f64; 3], f64, f64, f64, usize, usize);
    let cases: [Case; 9] = [
        ("clear, all below", [1.0, 0.0, 0.0], 9.0, 24.0, 0.0, 6, 0),
        ("clear, all above", [1.0, 0.0, 0.0], -9.0, 0.0, 24.0, 0, 6),
        ("on the far face", [1.0, 0.0, 0.0], 4.0, 24.0, 0.0, 6, 0),
        ("on the near face", [1.0, 0.0, 0.0], 0.0, 0.0, 24.0, 0, 6),
        ("touching an edge", [3.0, 4.0, 0.0], 24.0, 24.0, 0.0, 6, 0),
        ("touching a vertex", [3.0, 4.0, 6.0], 36.0, 24.0, 0.0, 6, 0),
        (
            "through two opposite edges",
            [3.0, 4.0, 0.0],
            12.0,
            12.0,
            12.0,
            5,
            5,
        ),
        (
            "through three vertices",
            [3.0, 4.0, 6.0],
            12.0,
            4.0,
            20.0,
            4,
            7,
        ),
        (
            "through one vertex and three edges",
            [3.0, 2.0, 0.0],
            12.0,
            18.0,
            6.0,
            6,
            5,
        ),
    ];
    for (name, f) in frames() {
        let c = cell(&f, [0.0; 3], [4.0, 3.0, 2.0]);
        for (what, n, d, v_below, v_above, f_below, f_above) in cases {
            let what = format!("{name}: {what}");
            let (below, above) = c.split(&plane(&f, n, d));
            for (part, v, faces) in [(&below, v_below, f_below), (&above, v_above, f_above)] {
                assert_eq!(part.is_some(), v > 0.0, "{what}");
                if let Some(part) = part {
                    assert_eq!(check::k1(part), Ok(()), "{what}");
                    assert_eq!(part.faces.len(), faces, "{what}");
                    assert_volume(&one(part.clone()), v, &what);
                }
            }
            if below.is_none() || above.is_none() {
                assert_eq!(below.or(above).unwrap(), c, "{what}: no new geometry");
            }
        }
    }
}

#[test]
fn split_within_the_tolerance_of_a_vertex_an_edge_and_a_face() {
    for (name, f) in frames() {
        let c = cell(&f, [0.0; 3], [4.0, 3.0, 2.0]);
        // One step of a vertex's own error lies between the authored distance and the measured one.
        for (n, d) in [
            ([1.0f64, 0.0, 0.0], 4.0),
            ([3.0, 4.0, 0.0], 24.0),
            ([3.0, 4.0, 6.0], 36.0),
        ] {
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            for k in [-2.0, -1.0, 0.0, 1.0, 2.0] {
                let (below, above) = c.split(&plane(&f, n, d + k * RES * l));
                assert_eq!(
                    (below.as_ref(), above),
                    (Some(&c), None),
                    "{name}: {n:?} {k}"
                );
            }
            // Clearly inside, the corner comes off, as a sliver that is flagged and returned.
            let (below, above) = c.split(&plane(&f, n, d - 5.0 * RES * l));
            let (below, above) = (below.unwrap(), above.unwrap());
            assert!(above.is_sliver() && !below.is_sliver(), "{name}: {n:?}");
            assert_eq!(check::k1(&above), Ok(()), "{name}: {n:?}");
            assert_tiles(&one(c.clone()), &[&one(below), &one(above)], name);
        }
        // Through an edge, give or take: both halves keep the edge's own vertices.
        for k in [-2.0, 0.0, 2.0] {
            let (below, above) = c.split(&plane(&f, [3.0, 4.0, 0.0], 12.0 + k * RES * 5.0));
            for part in [below.unwrap(), above.unwrap()] {
                assert!(
                    part.verts.iter().all(|v| c.verts.contains(v)),
                    "{name}: {k}"
                );
            }
        }
    }
}

#[test]
fn split_by_a_plane_that_is_none_changes_nothing() {
    let c = cell(&Frame::WORLD, [0.0; 3], [1.0; 3]);
    for n in [V3::ZERO, V3::X * 2.0, V3::new(f64::NAN, 0.0, 0.0)] {
        assert_eq!(c.split(&Plane { n, d: 0.5 }), (Some(c.clone()), None));
    }
}

/// 5.2 rule 2: a vertex made from three planes is one lattice point, in whatever order the cuts came and on whichever
/// side of them the cell lies.
#[test]
fn cells_that_meet_at_a_vertex_agree_on_it() {
    for (name, f) in frames() {
        let c = cell(&f, [0.0; 3], [4.0, 3.0, 2.0]);
        let cuts = [
            plane(&f, [1.0, 0.2, 0.1], 2.0),
            plane(&f, [-0.3, 1.0, 0.2], 1.2),
            plane(&f, [0.1, -0.2, 1.0], 1.0),
        ];
        let mut points: std::collections::BTreeSet<P3i> = Default::default();
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let mut parts = vec![c.clone()];
            for i in order {
                parts = parts
                    .iter()
                    .flat_map(|p| {
                        let (a, b) = p.split(&cuts[i]);
                        a.into_iter().chain(b)
                    })
                    .collect();
            }
            assert_eq!(parts.len(), 8, "{name}");
            for p in &parts {
                points.extend(
                    p.verts
                        .iter()
                        .filter(|v| cuts.iter().all(|q| q.distance(v.to_v3()).abs() < T_ON)),
                );
            }
        }
        assert_eq!(points.len(), 1, "{name}: the eight cells share one corner");
    }
}

#[test]
fn volumes_and_centroids_are_exact_on_the_lattice() {
    // 1/3 is no lattice length, but the volume is that of the stored cell.
    let c = cell(&Frame::WORLD, [0.0; 3], [1.0 / 3.0; 3]);
    let side = P3i::snap(V3::new(1.0 / 3.0, 0.0, 0.0)).to_v3().x;
    assert!((c.volume() - side * side * side).abs() < 1e-17);
    assert!((c.centroid() - V3::new(side, side, side) * 0.5).length() < 1e-15);
    assert_eq!(c.aabb().max, V3::new(side, side, side));
    // The far corner of the world loses nothing.
    let m = WORLD_MAX;
    let far = cell(&Frame::WORLD, [m - 2.0; 3], [m - 1.0; 3]);
    assert_eq!(far.volume(), 1.0);
    assert_eq!(far.centroid(), V3::new(m - 1.5, m - 1.5, m - 1.5));
}

#[test]
fn a_cell_is_a_sliver_below_the_smallest_feature() {
    let f = Frame::WORLD;
    let c = cell(&f, [0.0; 3], [4.0, 3.0, 2.0]);
    for (k, sliver) in [
        (1000.0, true),
        (1023.0, true),
        (1024.0, false),
        (1100.0, false),
    ] {
        let part = c.split(&plane(&f, [1.0, 0.0, 0.0], k * RES)).0.unwrap();
        assert_eq!(part.width(), k * RES);
        assert_eq!(part.is_sliver(), sliver, "{k}");
        assert_eq!(check::k5(&[part]).is_err(), sliver, "{k}");
    }
}

#[test]
fn k1_refuses_what_is_no_polytope() {
    let good = cell(&Frame::WORLD, [0.0; 3], [4.0, 3.0, 2.0]);
    assert_eq!(check::k1(&good), Ok(()));
    let broken = |what: &str, change: fn(&mut Cell)| {
        let mut c = good.clone();
        change(&mut c);
        let found = check::k1(&c).expect_err(what);
        assert_eq!(found.invariant, check::Invariant::K1, "{what}");
    };
    broken("a missing face", |c| {
        c.faces.pop();
    });
    broken("a face inside out", |c| c.faces[0].ring.reverse());
    broken("every face inside out", |c| {
        c.faces.iter_mut().for_each(|f| f.ring.reverse())
    });
    broken("a crossed ring", |c| c.faces[0].ring.swap(0, 1));
    broken("a vertex that is not there", |c| c.faces[0].ring[0] = 99);
    broken("a plane that is not there", |c| c.faces[0].plane = 99);
    broken("two faces on one plane", |c| c.faces[0].plane = 1);
    broken("a plane without a face", |c| {
        c.planes.push(Plane { n: V3::Z, d: 9.0 })
    });
    broken("a vertex off its plane", |c| c.verts[0].0[2] -= 20);
    broken("a dented vertex", |c| c.verts[0].0[0] += 20);
    broken("an unused vertex", |c| c.verts.push(P3i([0, 0, 0])));
    broken("a normal that is not a unit", |c| {
        c.planes[0].n = c.planes[0].n * 1.1
    });
    broken("no faces", |c| c.faces.clear());
}

/// The corners of a cell that lie on a plane.
fn on(c: &Cell, p: &Plane) -> BTreeSet<P3i> {
    let near = |v: &&P3i| p.distance(v.to_v3()).abs() <= T_ON;
    c.verts.iter().filter(near).copied().collect()
}

/// 5.2 rule 2 where a plane meets an edge at a small angle: "every cell that makes a vertex from the same three planes gets
/// the same lattice point, in whatever order its operations ran". Two cells under one fall, on either side of a joint,
/// each cut in every order of its last three planes.
#[test]
fn a_low_slope_meets_an_edge_in_one_point_whatever_the_order() {
    for (name, f) in frames() {
        for degrees in [0.05, 0.3, 1.0, 3.0, 30.0] {
            let slope = f64::to_radians(degrees).tan();
            // The fall runs along the joint and meets the level top halfway.
            let fall = plane(&f, [0.1 * slope, slope, 1.0], 1.0 + 0.47 * slope);
            let joint = plane(&f, [1.0, 0.0, 0.0], 1.0);
            let mut seen: Vec<BTreeSet<P3i>> = Vec::new();
            for (lo, hi) in [(0.0, 1.0), (1.0, 2.0)] {
                let mut planes = box_planes(&f, [lo, 0.0, 0.0], [hi, 1.0, 1.0]);
                planes.push(fall);
                for _ in 0..planes.len() {
                    planes.rotate_left(1);
                    let forth = Cell::from_planes(&planes).unwrap();
                    let back: Vec<Plane> = planes.iter().rev().copied().collect();
                    let back = Cell::from_planes(&back).unwrap();
                    seen.extend([on(&forth, &joint), on(&back, &joint)]);
                }
            }
            assert_eq!(seen[0].len(), 5, "{name}, {degrees} degrees");
            assert!(
                seen.iter().all(|s| *s == seen[0]),
                "{name}, {degrees} degrees: {seen:?}"
            );
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 400, failure_persistence: None, ..ProptestConfig::default() })]

    /// The same for a box with cuts at any angle, down to a thousandth of a radian from its sides, in any order. Cuts that
    /// pass within a few tolerances of a corner are left out: there a corner may be adopted by one plane or the other.
    #[test]
    fn from_planes_does_not_depend_on_the_order(
        cuts in proptest::collection::vec(
            (0..3usize, any::<bool>(), [-1.0..1.0f64, -1.0..1.0, -1.0..1.0], -3.0..0.5f64, 0.1..0.9f64),
            1..5,
        ),
        swaps in proptest::collection::vec(any::<prop::sample::Index>(), 12),
        at in 0..5usize,
    ) {
        let f = frames()[at].1;
        let mut planes = box_planes(&f, [0.0; 3], [2.0, 1.5, 1.0]);
        for (axis, flip, off, tilt, d) in cuts {
            let k = 10f64.powf(tilt);
            let mut n = off.map(|o| o * k);
            n[axis] += if flip { -1.0 } else { 1.0 };
            // Through a point well inside.
            let p = [2.0 * d, 1.5 * (1.0 - d), 0.3 + 0.5 * d];
            planes.push(plane(&f, n, n[0] * p[0] + n[1] * p[1] + n[2] * p[2]));
        }
        let mut other = planes.clone();
        for (i, s) in swaps.iter().enumerate().take(planes.len()) {
            other.swap(i, s.index(planes.len()));
        }
        let (Some(a), Some(b)) = (Cell::from_planes(&planes), Cell::from_planes(&other)) else {
            return Ok(());
        };
        let set = |c: &Cell| c.verts.iter().copied().collect::<BTreeSet<_>>();
        let touches = planes.iter().any(|p| {
            let near = |v: &&P3i| p.distance(v.to_v3()).abs() <= 4.0 * T_ON;
            let (n, m) = (a.verts.iter().filter(near).count(), on(&a, p).len());
            n != m || !(m == 0 || m >= 3)
        });
        let corners = a.verts.iter().any(|v| {
            planes.iter().filter(|p| p.distance(v.to_v3()).abs() <= 4.0 * T_ON).count() != 3
        });
        prop_assume!(!touches && !corners);
        prop_assert_eq!(set(&a), set(&b));
    }
}
