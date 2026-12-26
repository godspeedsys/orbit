//! Section 5.3, `separate` and `contact`, and the rows of the tolerance budget of 5.2 that concern cells before welding,
//! each at its limit and on oblique inputs.

mod kernel_util;

use kernel_util::*;
use orbit_core::kernel::tol::{MIN_FEATURE, RES, TOL, T_IN, T_ON, T_SEP, WORLD_MAX};
use orbit_core::kernel::{check, contact, separate, Cell, Contact, Separation, Solid};
use orbit_core::num::{Frame, P3i, Plane, V3};

/// A certificate must hold with the numbers the cells store: that is all the checker looks at.
#[track_caller]
fn assert_holds(a: &Cell, b: &Cell, s: &Separation, what: &str) {
    match s {
        Separation::Apart(p) => {
            assert!((p.n.length() - 1.0).abs() < 1e-12, "{what}");
            let overlap = a.extent(p.n).1 - b.extent(p.n).0;
            assert!(overlap < TOL, "{what}: {} RES", overlap / RES);
            assert!(
                a.extent(p.n).1 <= p.d + TOL / 2.0 && b.extent(p.n).0 >= p.d - TOL / 2.0,
                "{what}"
            );
        }
        Separation::Overlap { centre, radius } => {
            assert!(*radius >= T_SEP / 2.0, "{what}");
            for p in a.planes.iter().chain(&b.planes) {
                assert!(
                    p.distance(*centre) + radius <= 0.0,
                    "{what}: the ball leaves a plane"
                );
            }
        }
        Separation::Undecided => {}
    }
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Apart,
    Overlap,
    Undecided,
}

#[track_caller]
fn verdict(a: &Cell, b: &Cell, what: &str) -> Verdict {
    let (ab, ba) = (separate(a, b), separate(b, a));
    assert_holds(a, b, &ab, what);
    assert_holds(b, a, &ba, what);
    let of = |s| match s {
        Separation::Apart(_) => Verdict::Apart,
        Separation::Overlap { .. } => Verdict::Overlap,
        Separation::Undecided => Verdict::Undecided,
    };
    assert_eq!(of(ab), of(ba), "{what}: the same either way round");
    of(ab)
}

#[test]
fn separate_boxes() {
    for (name, f) in frames() {
        let a = cell(&f, [0.0; 3], [2.0, 2.0, 2.0]);
        for (what, lo, hi, expected) in [
            (
                "side by side",
                [2.0, 0.0, 0.0],
                [3.0, 2.0, 2.0],
                Verdict::Apart,
            ),
            (
                "on top, turned about",
                [0.5, 0.5, 2.0],
                [1.0, 9.0, 3.0],
                Verdict::Apart,
            ),
            (
                "along an edge",
                [2.0, 2.0, 0.0],
                [3.0, 3.0, 2.0],
                Verdict::Apart,
            ),
            (
                "at a corner",
                [2.0, 2.0, 2.0],
                [3.0, 3.0, 3.0],
                Verdict::Apart,
            ),
            ("apart", [2.5, 0.0, 0.0], [3.0, 2.0, 2.0], Verdict::Apart),
            (
                "a gap of half a millimetre",
                [2.0005, 0.0, 0.0],
                [3.0, 2.0, 2.0],
                Verdict::Apart,
            ),
            (
                "an overlap of half a millimetre",
                [1.9995, 0.0, 0.0],
                [3.0, 2.0, 2.0],
                Verdict::Overlap,
            ),
            (
                "overlapping",
                [1.0, 1.0, 1.0],
                [3.0, 3.0, 3.0],
                Verdict::Overlap,
            ),
            ("inside", [0.5, 0.5, 0.5], [1.0, 1.0, 1.0], Verdict::Overlap),
            (
                "through",
                [0.5, 0.5, -5.0],
                [1.0, 1.0, 5.0],
                Verdict::Overlap,
            ),
            (
                "the same",
                [0.0, 0.0, 0.0],
                [2.0, 2.0, 2.0],
                Verdict::Overlap,
            ),
        ] {
            let what = format!("{name}: {what}");
            assert_eq!(verdict(&a, &cell(&f, lo, hi), &what), expected, "{what}");
        }
    }
}

/// Two bars crossing at a slant, whose only separating direction is the cross product of an edge of each.
#[test]
fn separate_by_an_edge_of_each() {
    for (name, f) in frames() {
        let a = cell(&f, [-3.0, -0.2, -0.2], [3.0, 0.2, 0.2]);
        // Each bar turned an eighth about its own length, so that they meet edge to edge.
        let bar = |yaw: f64, z: f64| {
            let g = turned(V3::new(0.0, 0.0, z), yaw, std::f64::consts::FRAC_PI_4, 0.0);
            cell(&f.compose(&g), [-3.0, -0.2, -0.2], [3.0, 0.2, 0.2])
        };
        let reach = 0.2 * 2f64.sqrt();
        let low = bar(0.0, 0.0);
        for (gap, expected) in [
            (0.01, Verdict::Apart),
            (0.0, Verdict::Apart),
            (-0.01, Verdict::Overlap),
        ] {
            let high = bar(1.0, 2.0 * reach + gap);
            let what = format!("{name}: gap {gap}");
            assert_eq!(verdict(&low, &high, &what), expected, "{what}");
            let faces = low.planes.iter().chain(&high.planes);
            let by_face = faces
                .map(|p| {
                    (low.extent(p.n).1 - high.extent(p.n).0)
                        .min(high.extent(p.n).1 - low.extent(p.n).0)
                })
                .fold(f64::MAX, f64::min);
            assert!(by_face > 0.05, "{what}: no face of either separates them");
        }
        assert_eq!(verdict(&a, &bar(1.0, 0.0), name), Verdict::Overlap);
    }
}

/// The ball is the largest: its radius is known for a cube, a slab and a corner tetrahedron.
#[test]
fn the_witness_ball_is_the_largest_there_is() {
    for (name, f) in frames() {
        let cases = [
            (
                cell(&f, [0.0; 3], [2.0; 3]),
                cell(&f, [1.0; 3], [5.0; 3]),
                0.5,
            ),
            (
                cell(&f, [0.0; 3], [9.0, 9.0, 1.0]),
                cell(&f, [1.0, 1.0, 0.4], [5.0, 5.0, 3.0]),
                0.3,
            ),
            (
                cell(&f, [0.0; 3], [9.0; 3]),
                Cell::from_planes(&[
                    plane(&f, [-1.0, 0.0, 0.0], 0.0),
                    plane(&f, [0.0, -1.0, 0.0], 0.0),
                    plane(&f, [0.0, 0.0, -1.0], 0.0),
                    plane(&f, [1.0, 1.0, 1.0], 3.0),
                ])
                .unwrap(),
                // x = y = z = r and (3 - 3r) / √3 = r
                3.0 / (3.0 + 3f64.sqrt()),
            ),
        ];
        for (a, b, expected) in cases {
            let Separation::Overlap { radius, .. } = separate(&a, &b) else {
                panic!("{name}: they overlap");
            };
            assert!(
                (radius - expected).abs() < 3.0 * RES,
                "{name}: {radius} for {expected}"
            );
        }
    }
}

#[test]
fn contact_of_faces() {
    for (name, f) in frames() {
        let a = cell(&f, [0.0; 3], [2.0, 2.0, 2.0]);
        for (what, lo, hi, area) in [
            ("the whole face", [2.0, 0.0, 0.0], [3.0, 2.0, 2.0], 4.0),
            ("a part of it", [2.0, 0.5, 0.5], [3.0, 1.5, 1.0], 0.5),
            ("past its edges", [2.0, 1.0, 1.0], [3.0, 9.0, 9.0], 1.0),
            ("the top", [0.5, -1.0, 2.0], [1.0, 3.0, 3.0], 1.0),
            ("an edge", [2.0, 2.0, 0.0], [3.0, 3.0, 2.0], 0.0),
            ("a corner", [2.0, 2.0, 2.0], [3.0, 3.0, 3.0], 0.0),
            ("a gap", [2.0005, 0.0, 0.0], [3.0, 2.0, 2.0], 0.0),
            ("an overlap", [1.5, 0.0, 0.0], [3.0, 2.0, 2.0], 0.0),
            ("apart", [7.0, 0.0, 0.0], [8.0, 2.0, 2.0], 0.0),
        ] {
            let what = format!("{name}: {what}");
            let b = cell(&f, lo, hi);
            for (p, q) in [(&a, &b), (&b, &a)] {
                let c = contact(p, q);
                assert_eq!(c.is_some(), area > 0.0, "{what}");
                if let Some(c) = c {
                    assert!((c.area - area).abs() < 20.0 * RES, "{what}: {} m²", c.area);
                    assert_contact(p, q, &c, &what);
                }
            }
        }
    }
}

/// 5.2: "its vertices within `TOL` of a face plane of each cell, and inside both face rings by the tolerant test".
#[track_caller]
fn assert_contact(a: &Cell, b: &Cell, c: &Contact, what: &str) {
    assert!(
        a.planes.contains(&c.plane),
        "{what}: the plane is a face of the first cell"
    );
    let n = c.plane.n;
    let far = b.extent(n).0;
    for v in &c.ring {
        let v = v.to_v3();
        assert!(c.plane.distance(v).abs() <= TOL, "{what}");
        assert!((n.dot(v) - far).abs() <= 2.0 * TOL, "{what}");
        assert!(
            a.planes
                .iter()
                .chain(&b.planes)
                .all(|p| p.distance(v) <= T_IN),
            "{what}"
        );
    }
    let o = c.ring[0].to_v3();
    let turn: f64 = c
        .ring
        .windows(2)
        .map(|w| (w[0].to_v3() - o).cross(w[1].to_v3() - o).dot(n))
        .sum();
    assert!(
        turn > 0.0,
        "{what}: counter-clockwise about the plane's normal"
    );
}

#[test]
fn contact_of_a_rafter_foot_and_of_turned_squares() {
    for (name, f) in frames() {
        // Two cells on either side of one sloping cut.
        let whole = cell(&f, [0.0; 3], [4.0, 1.0, 3.0]);
        let (low, high) = whole.split(&plane(&f, [-3.0, 0.0, 4.0], 0.0));
        let c = contact(&low.unwrap(), &high.unwrap()).unwrap();
        assert!((c.area - 5.0).abs() < 1e-4, "{name}: {}", c.area);
        // A unit cube standing on a table, turned an eighth over its corner: a quarter is on.
        let table = cell(&f, [0.0, 0.0, -1.0], [3.0, 3.0, 0.0]);
        let g = f.compose(&turned(V3::ZERO, std::f64::consts::FRAC_PI_4, 0.0, 0.0));
        let c = contact(&cell(&g, [-0.5, -0.5, 0.0], [0.5, 0.5, 1.0]), &table).unwrap();
        assert!((c.area - 0.25).abs() < 1e-4, "{name}: {}", c.area);
    }
}

// The budget of 5.2.

/// Row 1: "a vertex from its own three planes, after cuts: 2 RES", over 3,000 cuts one after another; and row 2: from any
/// plane it was taken to be on, `T_ON`.
#[test]
fn budget_vertices_stay_on_their_planes_through_3000_cuts() {
    // A small linear congruential generator: the test must not depend on a crate's choice of numbers.
    let mut state = 20_231u64;
    let mut unit = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as f64 / (1u64 << 30) as f64 - 1.0
    };
    let mut cuts = 0;
    let (mut own, mut any) = (0.0f64, 0.0f64);
    while cuts < 3000 {
        let f = turned(
            V3::new(500.0 * unit(), 500.0 * unit(), 20.0 * unit()),
            3.0 * unit(),
            unit(),
            unit(),
        );
        let mut c = cell(&f, [0.0; 3], [8.0, 7.0, 6.0]);
        // Shave a cell down by planes near its hull, so that it takes many to use it up.
        while c.volume() > 1.0 && c.faces.len() < 80 {
            let n = V3::new(unit(), unit(), unit()).normalized().unwrap();
            let (lo, hi) = c.extent(n);
            let (below, _) = c.split(&Plane {
                n,
                d: hi - 0.02 * (hi - lo) * (1.0 + unit()),
            });
            c = below.unwrap();
            cuts += 1;
            let mut off = vec![Vec::new(); c.verts.len()];
            for (face, p) in c.sides() {
                for v in &face.ring {
                    off[*v as usize].push(p.distance(c.verts[*v as usize].to_v3()).abs() / RES);
                }
            }
            for mut o in off {
                o.sort_by(f64::total_cmp);
                own = own.max(o[2]);
                any = any.max(o[o.len() - 1]);
            }
        }
        assert_eq!(check::k1(&c), Ok(()));
    }
    println!("{own} RES from three planes, {any} RES from any");
    assert!(own <= 2.0, "{own} RES from its own planes");
    assert!(any <= T_ON / RES + 1.0, "{any} RES from a plane it is on");
}

/// Row 2 at its limit: a plane 3 RES from a vertex adopts it where it is.
#[test]
fn budget_a_plane_adopts_a_vertex_at_t_on() {
    for (name, f) in frames() {
        let c = cell(&f, [0.0; 3], [4.0, 3.0, 2.0]);
        for i in 0..c.verts.len() {
            let v = c.verts[i].to_v3();
            let n = f.vector(V3::new(0.48, 0.6, 0.64));
            for (off, stays) in [
                (0.999 * T_ON, true),
                (-0.999 * T_ON, true),
                (1.001 * T_ON, false),
            ] {
                let (below, above) = c.split(&Plane {
                    n,
                    d: n.dot(v) + off,
                });
                for part in [below, above].into_iter().flatten() {
                    assert_eq!(check::k1(&part), Ok(()), "{name}");
                    let on_cut = |p: &P3i| (n.dot(p.to_v3()) - n.dot(v) - off).abs() <= T_ON;
                    if stays && part.verts.iter().filter(|p| on_cut(p)).count() >= 3 {
                        assert!(part.verts.contains(&c.verts[i]), "{name}: vertex {i}");
                    }
                }
            }
        }
    }
}

/// "Two cells of different bodies in exact contact, apparent overlap: 32 RES = TOL / 2."
#[test]
fn budget_exact_contact_shows_less_than_half_of_tol() {
    for (name, f) in frames() {
        // The common plane slopes, and each body is cut to it by operations of its own.
        for (nx, ny, nz) in [
            (0.3, 0.2, 1.0),
            (1.0, 0.5f64.sqrt(), 0.1),
            (-0.7, 1.0, 3f64.sqrt()),
        ] {
            let p = plane(&f, [nx, ny, nz], 0.4);
            let a = cell(&f, [-3.0, -2.0, -2.0], [3.0, 2.0, 2.0])
                .split(&p)
                .0
                .unwrap();
            let q = plane(&f, [1.0, -0.4, 0.2], 0.9);
            let b = cell(&f, [-1.1, -4.0, -3.0], [1.7, 5.0, 3.0]);
            let b = b.split(&q).0.unwrap().split(&p).1.unwrap();
            let shown = a.extent(p.n).1 - b.extent(p.n).0;
            assert!(shown <= TOL / 2.0, "{name}: {} RES", shown / RES);
            assert_eq!(verdict(&a, &b, name), Verdict::Apart, "{name}");
            assert!(contact(&a, &b).is_some_and(|c| c.area > 0.1), "{name}");
        }
    }
}

/// "The undecided band between contact and collision: TOL to T_SEP", at both ends.
#[test]
fn budget_the_undecided_band() {
    for (name, f) in frames() {
        let a = cell(&f, [0.0; 3], [2.0, 2.0, 2.0]);
        // Two steps of play for the vertices of the two cells.
        for (steps, expected) in [
            (-100.0, Verdict::Apart),
            (32.0, Verdict::Apart),
            (62.0, Verdict::Apart),
            (66.0, Verdict::Undecided),
            (160.0, Verdict::Undecided),
            (254.0, Verdict::Undecided),
            (258.0, Verdict::Overlap),
            (1024.0, Verdict::Overlap),
        ] {
            let b = cell(&f, [2.0 - steps * RES, 0.3, 0.3], [4.0, 1.0, 1.0]);
            let what = format!("{name}: {steps} RES");
            assert_eq!(verdict(&a, &b, &what), expected, "{what}");
        }
    }
}

/// "The thinnest cell: MIN_FEATURE = 1024 RES, four times `T_SEP`, so a collision witness ball always fits."
#[test]
fn budget_a_ball_fits_in_the_thinnest_cell() {
    for (name, f) in frames() {
        let sheet = cell(&f, [0.5, 0.5, 0.5], [1.5, 1.5, 0.5 + 1.01 * MIN_FEATURE]);
        assert!(!sheet.is_sliver(), "{name}");
        let block = cell(&f, [0.0; 3], [2.0, 2.0, 2.0]);
        assert_eq!(verdict(&sheet, &block, name), Verdict::Overlap, "{name}");
        let post = cell(
            &f,
            [1.0, 1.0, 0.0],
            [1.0 + 1.01 * MIN_FEATURE, 1.0 + 1.01 * MIN_FEATURE, 2.0],
        );
        assert_eq!(verdict(&sheet, &post, name), Verdict::Overlap, "{name}");
    }
}

#[test]
fn separate_at_the_ends_of_the_world() {
    let m = WORLD_MAX;
    let a = cell(&Frame::WORLD, [-m; 3], [-m + 1.0; 3]);
    let b = cell(&Frame::WORLD, [m - 1.0; 3], [m; 3]);
    assert_eq!(verdict(&a, &b, "corners"), Verdict::Apart);
    assert_eq!(verdict(&b, &b, "itself"), Verdict::Overlap);
    let nothing = Cell {
        verts: vec![],
        faces: vec![],
        planes: vec![],
        ..a.clone()
    };
    assert_eq!(separate(&a, &nothing), Separation::Undecided);
    assert_eq!(contact(&a, &nothing), None);
}

#[test]
fn k2_finds_the_pair_that_overlaps() {
    let f = &frames()[3].1;
    let mut cells: Vec<Cell> = Vec::new();
    for i in 0..12 {
        let x = f64::from(i);
        cells.extend(block(f, [x, 0.0, 0.0], [x + 1.0, 1.0, 1.0]).cells);
    }
    assert_eq!(check::k2(&cells), Ok(()));
    cells.extend(block(f, [6.5, 0.5, 0.5], [6.6, 3.0, 3.0]).cells);
    let found = check::k2(&cells).unwrap_err();
    assert_eq!(found.invariant, check::Invariant::K2);
    assert!(found.detail.contains("cells 6 and 12"), "{found}");
    assert_eq!(check::k2(&Solid::default().cells), Ok(()));
}

/// What lies between contact and collision by its shape and not its depth: the tip of a wedge pushed 5 mm into a block is
/// deep enough for no plane to separate them, but holds no ball of the size that proves a collision.
#[test]
fn a_shallow_tip_is_undecided_and_not_missed() {
    for (name, f) in frames() {
        let block = cell(&f, [0.0, 0.0, -1.0], [2.0, 2.0, 0.0]);
        let wedge = |slope: f64| {
            Cell::from_planes(&[
                plane(&f, [slope, 0.0, -1.0], slope + 0.005),
                plane(&f, [-slope, 0.0, -1.0], -slope + 0.005),
                plane(&f, [0.0, 0.0, 1.0], 1.0),
                plane(&f, [0.0, -1.0, 0.0], -0.5),
                plane(&f, [0.0, 1.0, 0.0], 1.5),
            ])
            .unwrap()
        };
        // Half-width at the block's face is 5 mm over the slope: 5 mm for a blunt tip, 0.1 mm for a sharp one.
        assert_eq!(
            verdict(&wedge(1.0), &block, name),
            Verdict::Overlap,
            "{name}"
        );
        assert_eq!(
            verdict(&wedge(50.0), &block, name),
            Verdict::Undecided,
            "{name}"
        );
    }
}
