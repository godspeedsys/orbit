//! Section 5.3, the operations on solids: `prism`, `from_shape`, `clip`, `subtract_region`, `subtract`, `union`,
//! `intersect`, `section` and the measures, against closed forms, in every frame of `kernel_util`.

mod kernel_util;

use std::collections::BTreeSet;
use std::sync::Arc;

use kernel_util::*;
use orbit_core::kernel::tol::{MIN_FEATURE, RES, SHAPE_DEPTH, T_IN, T_ON, WORLD_MAX};
use orbit_core::kernel::{check, Cell, ConvexRegion, PathError, ShapeError, Solid};
use orbit_core::num::{Frame, Plane, V2, V3};
use orbit_core::value::{Path2, ShapeExpr};

fn region(f: &Frame, lo: [f64; 3], hi: [f64; 3]) -> ConvexRegion {
    ConvexRegion::from(&cell(f, lo, hi))
}

fn ell() -> Path2 {
    // 6 by 5 with a 3 by 2 notch: 24 square metres.
    path(&[
        (0.0, 0.0),
        (6.0, 0.0),
        (6.0, 3.0),
        (3.0, 3.0),
        (3.0, 5.0),
        (0.0, 5.0),
    ])
}

/// A plan path carried by a frame that stands upright, so that `Solid::prism` can be tested turned in plan.
fn in_plan(f: &Frame, p: &Path2) -> Path2 {
    let to = |q: &V2| f.point(q.with_z(0.0)).xy();
    Path2 {
        pts: p.pts.iter().map(to).collect(),
        holes: p.holes.iter().map(|h| h.iter().map(to).collect()).collect(),
        ..p.clone()
    }
}

#[test]
fn prism_of_convex_and_other_outlines() {
    let star: Vec<(f64, f64)> = (0..10)
        .map(|i| {
            let (r, a) = (
                if i % 2 == 0 { 3.0 } else { 1.2 },
                i as f64 * std::f64::consts::PI / 5.0,
            );
            (r * a.cos(), r * a.sin())
        })
        .collect();
    let star_area = 10.0 * 0.5 * 3.0 * 1.2 * (std::f64::consts::PI / 5.0).sin();
    let mut ring = path(&[(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)]);
    ring.holes = vec![
        path(&[(1.0, 1.0), (1.0, 3.0), (3.0, 3.0), (3.0, 1.0)]).pts,
        path(&[(5.0, 2.0), (5.5, 4.0), (6.5, 2.5)]).pts,
    ];
    let hole = 0.5 * (0.5f64 * 0.5 - 1.5 * 2.0).abs();
    // (what, path, area, most cells)
    let cases = [
        (
            "triangle",
            path(&[(0.0, 0.0), (4.0, 0.0), (0.0, 3.0)]),
            6.0,
            1,
        ),
        (
            "rectangle",
            path(&[(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)]),
            12.0,
            1,
        ),
        (
            "clockwise",
            path(&[(0.0, 0.0), (0.0, 3.0), (4.0, 3.0), (4.0, 0.0)]),
            12.0,
            1,
        ),
        ("ell", ell(), 24.0, 2),
        ("star", path(&star), star_area, 6),
        ("two holes", ring, 48.0 - 4.0 - hole, 9),
    ];
    for (name, f) in frames().into_iter().take(3) {
        for (what, p, area, most) in &cases {
            let what = format!("{name}: {what}");
            let s = Solid::prism(&in_plan(&f, p), 0.3, 3.0).unwrap();
            assert_sound(&s, &what);
            assert_volume(&s, area * 2.7, &what);
            assert!(s.cells.len() <= *most, "{what}: {} cells", s.cells.len());
            assert_eq!(check::k5(&s.cells), Ok(()), "{what}");
        }
    }
}

#[test]
fn prism_numbers_its_faces_by_the_edges_of_the_path() {
    let s = Solid::prism(&ell(), 0.0, 2.0).unwrap();
    let mut seen: Vec<u32> = s
        .cells
        .iter()
        .flat_map(|c| &c.faces)
        .map(|f| f.origin.feature)
        .filter(|f| *f != u32::MAX)
        .collect();
    seen.sort();
    // Six sides once each; the bottom (6) and the top (7) once for each of the two pieces; the cut between them none.
    assert_eq!(seen, [0, 1, 2, 3, 4, 5, 6, 6, 7, 7]);
    let south = &s
        .cells
        .iter()
        .flat_map(|c| c.sides())
        .find(|(f, _)| f.origin.feature == 0);
    assert_eq!(south.unwrap().1.n, -V3::Y);
}

#[test]
fn prism_pieces_share_their_corners() {
    let f = turned(V3::new(0.1, 0.2, 0.0), 30f64.to_radians(), 0.0, 0.0);
    let p = in_plan(&f, &ell());
    let s = Solid::prism(&p, 0.0, 2.0).unwrap();
    let corners: BTreeSet<_> = s
        .cells
        .iter()
        .flat_map(|c| c.verts.iter().copied())
        .collect();
    assert_eq!(corners.len(), 12);
}

/// A bend of 3 mm in a long wall must not leave a cell 3 mm wide: the pieces go across the wall, not along it.
#[test]
fn prism_does_not_make_thin_pieces_of_a_slight_bend() {
    for bend in [-0.003, 0.0, 0.003] {
        let p = path(&[
            (0.0, 0.0),
            (5.0, bend),
            (10.0, 0.0),
            (10.0, 0.3),
            (5.0, 0.3 + bend),
            (0.0, 0.3),
        ]);
        let s = Solid::prism(&p, 0.0, 2.7).unwrap();
        assert_volume(&s, 10.0 * 0.3 * 2.7, "bent wall");
        for c in &s.cells {
            assert!(c.width() > 0.25, "bend {bend}: a cell {} m wide", c.width());
        }
    }
}

/// 5.2: a labelled point in the middle of a straight side stays, at any angle, and the cell on it is sound. The corner is
/// 100 mm from the end of a 10 m wall, which is where the literal edge-line test would fail (see `check::k1`).
#[test]
fn prism_keeps_a_labelled_point_on_a_straight_side() {
    let mut literal = 0.0f64;
    for degrees in [0.0f64, 30.0, 45.0, 57.3, 71.0] {
        let f = turned(V3::new(0.1, 0.2, 0.0), degrees.to_radians(), 0.0, 0.0);
        let mut p = path(&[(0.0, 0.0), (9.9, 0.0), (10.0, 0.0), (10.0, 0.3), (0.0, 0.3)]);
        p.labels = vec![Some("run".into()), Some("end".into()), None, None, None];
        let s = Solid::prism(&in_plan(&f, &p), 0.0, 2.7).unwrap();
        assert_sound(&s, "labelled");
        assert_volume(&s, 10.0 * 0.3 * 2.7, "labelled");
        assert_eq!(s.cells.len(), 1);
        assert_eq!(s.cells[0].faces.len(), 7, "both edges keep a face");
        for (face, p) in s.cells[0].sides() {
            let ring: Vec<V3> = s.cells[0].ring(face).map(|v| v.to_v3()).collect();
            for (i, a) in ring.iter().enumerate() {
                let out = (ring[(i + 1) % ring.len()] - *a).cross(p.n);
                let out = out / out.length();
                literal = ring
                    .iter()
                    .map(|v| out.dot(*v - *a))
                    .fold(literal, f64::max);
            }
        }
    }
    // The literal reading of 5.2, "true after moving each edge line outward by T_IN" (32 RES), refuses this sound cell.
    assert!(literal > T_IN, "{} RES", literal / RES);
}

#[test]
fn prism_refuses_what_has_no_region() {
    let square = path(&[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]);
    let open = Path2 {
        closed: false,
        ..square.clone()
    };
    assert_eq!(Solid::prism(&open, 0.0, 1.0), Err(PathError::Open));
    for (z0, z1) in [
        (0.0, 0.0),
        (1.0, 0.0),
        (0.0, 0.5 * MIN_FEATURE),
        (0.0, f64::NAN),
    ] {
        assert_eq!(Solid::prism(&square, z0, z1), Err(PathError::Thin));
    }
    let bow = path(&[(0.0, 0.0), (1.0, 1.0), (1.0, 0.0), (0.0, 1.0)]);
    assert!(matches!(
        Solid::prism(&bow, 0.0, 1.0),
        Err(PathError::SelfIntersection { .. })
    ));
    let far = path(&[(0.0, 0.0), (9000.0, 0.0), (0.0, 1.0)]);
    assert_eq!(
        Solid::prism(&far, 0.0, 1.0),
        Err(PathError::OutOfWorld {
            hole: None,
            vertex: 1
        })
    );
    assert!(matches!(
        Solid::prism(&square, 0.0, 9000.0),
        Err(PathError::OutOfWorld { .. })
    ));
    assert_eq!(Solid::prism(&path(&[]), 0.0, 1.0), Err(PathError::Vanished));
}

/// The vertex in the error is one of the path, also where the region was divided before the prism left the world.
#[test]
fn prism_out_of_the_world_names_the_vertex_of_the_path() {
    let mut p = path(&[(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)]);
    p.holes = vec![
        path(&[(1.0, 1.0), (1.0, 2.0), (2.0, 2.0), (2.0, 1.0)]).pts,
        path(&[(3.0, 3.0), (3.0, 4.0), (5.0, 5.0), (4.0, 3.0)]).pts,
    ];
    let place = |hole: Option<usize>, vertex: usize| match hole {
        None => p.pts[vertex],
        Some(h) => p.holes[h][vertex],
    };
    for beyond in [0.5, 1.5, 5.5] {
        // The frame's x axis leaves the world `beyond` metres from the origin.
        let f = Frame {
            origin: V3::new(WORLD_MAX - beyond, 0.0, 0.0),
            ..Frame::WORLD
        };
        match Solid::prism_in(&f, &p, 0.0, 1.0, None) {
            Err(PathError::OutOfWorld { hole, vertex }) => {
                assert!(
                    place(hole, vertex).x > beyond,
                    "{beyond}: {hole:?} {vertex}"
                );
            }
            other => panic!("{beyond}: {other:?}"),
        }
    }
}

/// The axes of a frame are of unit length and square to one another by contract, but its fields are public.
#[test]
fn a_frame_that_is_not_orthonormal_is_refused() {
    let unit = boxed(1.0, 1.0, 1.0);
    let square = path(&[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]);
    let w = Frame::WORLD;
    let bad = [
        (
            "skewed",
            Frame {
                y: V3::new(0.5, 1.0, 0.0),
                ..w
            },
        ),
        (
            "skewed but of unit axes",
            Frame {
                y: V3::new(0.6, 0.8, 0.0),
                ..w
            },
        ),
        (
            "scaled",
            Frame {
                x: V3::X * 2.0,
                y: V3::Y * 2.0,
                z: V3::Z * 2.0,
                ..w
            },
        ),
        (
            "scaled one way",
            Frame {
                z: V3::Z * 1.001,
                ..w
            },
        ),
        ("flat", Frame { y: V3::X, ..w }),
        ("nothing", Frame { z: V3::ZERO, ..w }),
        (
            "not a number",
            Frame {
                x: V3::new(f64::NAN, 0.0, 0.0),
                ..w
            },
        ),
        (
            "a little off",
            Frame {
                x: V3::new(1.0, 1.0e-8, 0.0),
                ..w
            },
        ),
    ];
    for (what, f) in bad {
        assert_eq!(
            Solid::from_shape(&unit, &f),
            Err(ShapeError::Frame),
            "{what}"
        );
        let placed = ShapeExpr::Placed(f, unit.clone());
        for (_, g) in frames() {
            assert_eq!(
                Solid::from_shape(&placed, &g),
                Err(ShapeError::Frame),
                "{what}, placed"
            );
        }
        let prism = Solid::prism_in(&f, &square, 0.0, 1.0, None);
        assert_eq!(prism, Err(PathError::Frame), "{what}, a prism");
    }
    // Frames composed a thousand times over are still orthonormal, and so is a reflection.
    for (name, f) in frames() {
        let step = turned(V3::new(0.001, 0.0, 0.0), 0.1, 0.2, 0.3);
        let far = (0..1000).fold(f, |g, _| g.compose(&step));
        assert!(Solid::from_shape(&unit, &far).is_ok(), "{name}");
    }
}

/// A `cut` that cannot be obeyed is an error, and not left out.
#[test]
fn a_cut_by_no_plane_is_refused() {
    let unit = boxed(1.0, 1.0, 1.0);
    let cut = |n: V3, d: f64| ShapeExpr::Cut(unit.clone(), Plane { n, d });
    for (what, shape) in [
        ("a normal of length 2", cut(V3::Z * 2.0, 1.0)),
        ("a normal of length 0", cut(V3::ZERO, 1.0)),
        (
            "a normal that is no number",
            cut(V3::new(0.0, f64::NAN, 1.0), 0.5),
        ),
        ("a place that is no number", cut(V3::Z, f64::NAN)),
        ("a plane infinitely far off", cut(V3::Z, f64::INFINITY)),
    ] {
        assert_eq!(
            Solid::from_shape(&shape, &Frame::WORLD),
            Err(ShapeError::Plane),
            "{what}"
        );
    }
    for (name, f) in frames() {
        let half = Solid::from_shape(&cut(V3::Z, 0.5), &f).unwrap();
        assert_volume(&half, 0.5, name);
    }
}

/// The evaluation recurses, and gives an error before it runs out of stack: a test's thread has 2 MB, and this is a debug
/// build.
#[test]
fn a_shape_nested_too_deep_is_refused() {
    let small = boxed(0.01, 0.01, 0.01);
    let nested = |depth: u32| {
        (1..depth).fold(boxed(1.0, 1.0, 1.0), |of, i| {
            Arc::new(match i % 4 {
                0 => ShapeExpr::Placed(Frame::WORLD, of),
                1 => ShapeExpr::Diff(of, small.clone()),
                2 => ShapeExpr::Union(vec![of, small.clone()]),
                _ => ShapeExpr::Cut(of, Plane { n: V3::Z, d: 2.0 }),
            })
        })
    };
    let s = Solid::from_shape(&nested(SHAPE_DEPTH), &Frame::WORLD).unwrap();
    assert_volume(&s, 1.0, "as deep as may be");
    for depth in [SHAPE_DEPTH + 1, 5000] {
        let shape = nested(depth);
        assert_eq!(
            Solid::from_shape(&shape, &Frame::WORLD),
            Err(ShapeError::TooDeep),
            "{depth}"
        );
    }
}

#[test]
fn from_shape_builds_every_constructor() {
    let cyl = |r: f64, h: f64, facets: u32| Arc::new(ShapeExpr::Cylinder { r, h, facets });
    let polygon =
        |r: f64, n: u32| 0.5 * n as f64 * r * r * (std::f64::consts::TAU / n as f64).sin();
    let prism = |h: f64| {
        Arc::new(ShapeExpr::Prism {
            path: Arc::new(ell()),
            h,
        })
    };
    let diff = |a, b| Arc::new(ShapeExpr::Diff(a, b));
    let cut = |a, n: V3, d| Arc::new(ShapeExpr::Cut(a, Plane { n, d }));
    let slope = V3::new(0.6, 0.0, 0.8);
    let cases: Vec<(&str, Arc<ShapeExpr>, f64)> = vec![
        ("box", boxed(4.0, 3.0, 2.0), 24.0),
        ("cylinder", cyl(1.5, 2.0, 16), polygon(1.5, 16) * 2.0),
        ("many facets", cyl(1.5, 2.0, 600), polygon(1.5, 600) * 2.0),
        ("prism", prism(0.5), 12.0),
        ("placed", at(1.0, 2.0, 3.0, boxed(1.0, 2.0, 3.0)), 6.0),
        // A box round a box: the frame of 9.4's example.
        (
            "frame",
            diff(
                boxed(1.2, 0.1, 1.5),
                at(0.1, 0.0, 0.1, boxed(1.0, 0.1, 1.3)),
            ),
            (1.2 * 1.5 - 1.3) * 0.1,
        ),
        (
            "tube",
            diff(cyl(1.0, 2.0, 12), cyl(0.5, 2.0, 12)),
            (polygon(1.0, 12) - polygon(0.5, 12)) * 2.0,
        ),
        (
            "union",
            Arc::new(ShapeExpr::Union(vec![
                boxed(2.0, 2.0, 2.0),
                at(1.0, 1.0, 1.0, boxed(2.0, 2.0, 2.0)),
                at(2.0, 0.0, 0.0, boxed(1.0, 1.0, 1.0)),
            ])),
            8.0 + 8.0 - 1.0 + 1.0,
        ),
        (
            "intersection",
            Arc::new(ShapeExpr::Inter(vec![
                boxed(2.0, 2.0, 2.0),
                at(0.5, 1.0, 1.0, boxed(1.0, 2.0, 2.0)),
            ])),
            1.0,
        ),
        // 0.6 x + 0.8 z <= 0.8 leaves a wedge of the unit box: x < (0.8 - 0.8 z) / 0.6, cut off at 1 where z < 0.25.
        (
            "cut",
            cut(boxed(1.0, 1.0, 1.0), slope, 0.8),
            0.25 + 0.75 * 0.5,
        ),
    ];
    for (name, f) in frames() {
        for (what, shape, volume) in &cases {
            let what = format!("{name}: {what}");
            let s = Solid::from_shape(shape, &f).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_sound(&s, &what);
            assert_volume(&s, *volume, &what);
        }
    }
}

#[test]
fn from_shape_marks_round_faces_as_one_smooth_group_each() {
    let tube = ShapeExpr::Diff(
        Arc::new(ShapeExpr::Cylinder {
            r: 1.0,
            h: 1.0,
            facets: 8,
        }),
        Arc::new(ShapeExpr::Cylinder {
            r: 0.5,
            h: 1.0,
            facets: 8,
        }),
    );
    let s = Solid::from_shape(&tube, &Frame::WORLD).unwrap();
    // The planes that carry a face of each group: eight at each apothem. A piece's face may run on along its plane past
    // the facet, where it lies against another piece.
    let mut found: [BTreeSet<[i64; 2]>; 2] = Default::default();
    for (f, p) in s.cells.iter().flat_map(|c| c.sides()) {
        match f.origin.smooth {
            Some(g) => {
                let apothem = (std::f64::consts::PI / 8.0).cos() * [1.0, 0.5][usize::from(g)];
                assert!(
                    p.n.z == 0.0 && (p.d.abs() - apothem).abs() < 1e-12,
                    "group {g}: {p:?}"
                );
                let out = p.n * p.d.signum();
                found[usize::from(g)].insert([out.x, out.y].map(|c| (c * 1e6).round() as i64));
            }
            None => assert!(p.n.z.abs() == 1.0, "only the flat ends are not smooth"),
        }
    }
    assert_eq!(found.map(|f| f.len()), [8, 8]);
}

#[test]
fn from_shape_refuses_thin_and_empty_shapes() {
    let world = Frame::WORLD;
    let of = |s: &ShapeExpr| Solid::from_shape(s, &world);
    let thin = 0.9 * MIN_FEATURE;
    for size in [
        (thin, 1.0, 1.0),
        (1.0, 0.0, 1.0),
        (1.0, 1.0, -1.0),
        (f64::NAN, 1.0, 1.0),
    ] {
        let size = V3::new(size.0, size.1, size.2);
        assert_eq!(of(&ShapeExpr::Box { size }), Err(ShapeError::Thin));
    }
    for (r, h, facets) in [
        (1.0, thin, 16),
        (0.0, 1.0, 16),
        (1.0, 1.0, 2),
        (1.0, 1.0, 0),
        (1.0, 1.0, u32::MAX),
    ] {
        assert_eq!(
            of(&ShapeExpr::Cylinder { r, h, facets }),
            Err(ShapeError::Thin)
        );
    }
    let open = Arc::new(Path2 {
        closed: false,
        ..ell()
    });
    assert_eq!(
        of(&ShapeExpr::Prism { path: open, h: 1.0 }),
        Err(ShapeError::Path(PathError::Open))
    );
    assert_eq!(
        of(&ShapeExpr::Prism {
            path: Arc::new(ell()),
            h: thin
        }),
        Err(ShapeError::Thin)
    );
    assert_eq!(of(&ShapeExpr::Union(vec![])), Err(ShapeError::Empty));
    let apart = vec![
        boxed(1.0, 1.0, 1.0),
        at(1.0, 0.0, 0.0, boxed(1.0, 1.0, 1.0)),
    ];
    assert_eq!(of(&ShapeExpr::Inter(apart)), Err(ShapeError::Empty));
    let gone = ShapeExpr::Diff(boxed(1.0, 1.0, 1.0), boxed(1.0, 1.0, 1.0));
    assert_eq!(of(&gone), Err(ShapeError::Empty));
}

#[test]
fn clip_keeps_the_inside_of_a_region() {
    for (name, f) in frames() {
        let s = block(&f, [0.0; 3], [4.0, 3.0, 2.0]);
        let inside = s.clip(&region(&f, [1.0, -1.0, 0.5], [3.0, 9.0, 9.0]));
        assert_sound(&inside, name);
        assert_volume(&inside, 2.0 * 3.0 * 1.5, name);
        // An unbounded region: all that lies below a slope.
        let cover = ConvexRegion {
            planes: vec![plane(&f, [1.0, 0.0, 2.0], 4.0)],
        };
        assert_volume(&s.clip(&cover), 4.0 * 3.0 * 2.0 / 2.0, name);
        assert!(
            s.clip(&region(&f, [4.0, 0.0, 0.0], [5.0, 3.0, 2.0]))
                .cells
                .is_empty(),
            "{name}"
        );
        assert_eq!(s.clip(&ConvexRegion::default()), s, "{name}");
    }
}

#[test]
fn subtract_region_peels() {
    for (name, f) in frames() {
        let wall = block(&f, [0.0; 3], [6.0, 0.3, 2.7]);
        // (what, region, removed volume, pieces kept)
        let cases = [
            (
                "a window",
                [2.0, -0.1, 0.9],
                [3.2, 0.4, 2.1],
                1.2 * 0.3 * 1.2,
                4,
            ),
            (
                "a door",
                [2.0, -0.1, -0.1],
                [3.0, 0.4, 2.1],
                1.0 * 0.3 * 2.1,
                3,
            ),
            (
                "a niche",
                [2.0, -0.1, 0.9],
                [3.0, 0.1, 1.9],
                1.0 * 0.1 * 1.0,
                5,
            ),
            (
                "a recess flush with both faces",
                [2.0, 0.0, 0.9],
                [3.0, 0.3, 1.9],
                0.3,
                4,
            ),
            ("the end", [5.0, -1.0, -1.0], [7.0, 1.0, 4.0], 0.3 * 2.7, 1),
            (
                "all of it",
                [-1.0, -1.0, -1.0],
                [7.0, 1.0, 4.0],
                6.0 * 0.3 * 2.7,
                0,
            ),
            (
                "a block against it",
                [2.0, 0.3, 0.0],
                [3.0, 1.0, 1.0],
                0.0,
                1,
            ),
            (
                "a block clear of it",
                [2.0, 1.0, 0.0],
                [3.0, 2.0, 1.0],
                0.0,
                1,
            ),
        ];
        for (what, lo, hi, gone, pieces) in cases {
            let what = format!("{name}: {what}");
            let (kept, removed) = wall.subtract_region(&region(&f, lo, hi));
            assert_tiles(&wall, &[&kept, &removed], &what);
            assert_volume(&removed, gone, &what);
            assert_volume(&kept, 6.0 * 0.3 * 2.7 - gone, &what);
            assert_eq!(kept.cells.len(), pieces, "{what}");
            if gone == 0.0 {
                assert_eq!(kept, wall, "{what}: untouched");
            }
        }
    }
}

#[test]
fn a_hole_through_a_shell_keeps_its_parents() {
    let f = Frame::WORLD;
    let mut shell = block(&f, [0.0; 3], [2.0, 0.3, 2.7]);
    shell
        .cells
        .extend(block(&f, [2.0, 0.0, 0.0], [5.0, 0.3, 2.7]).cells);
    for (i, c) in shell.cells.iter_mut().enumerate() {
        c.parent = i as u32;
    }
    let (kept, removed) = shell.subtract_region(&region(&f, [1.5, -1.0, 1.0], [2.5, 1.0, 2.0]));
    let mut children = kept.cells.clone();
    children.extend(removed.cells.clone());
    assert_eq!(check::k6(&shell.cells, &children), Ok(()));
    // Lose one, count one twice, or give one to the wrong parent: each is found.
    assert!(check::k6(&shell.cells, &children[1..]).is_err());
    let mut twice = children.clone();
    twice.push(children[0].clone());
    assert!(check::k6(&shell.cells, &twice).is_err());
    let mut wrong = children.clone();
    wrong[0].parent = 1 - wrong[0].parent;
    assert!(check::k6(&shell.cells, &wrong).is_err());
    wrong[0].parent = 9;
    assert!(check::k6(&shell.cells, &wrong).is_err());
}

#[test]
fn subtract_and_intersect_of_solids_of_several_cells() {
    for (name, f) in frames() {
        // A slab with a well in it, and a tee standing across the well's edge.
        let slab = block(&f, [0.0; 3], [6.0, 5.0, 0.3])
            .subtract(&block(&f, [2.0, 1.0, -1.0], [4.0, 3.0, 1.0]))
            .0;
        assert_volume(&slab, (30.0 - 4.0) * 0.3, name);
        let tee = Solid::union(
            &block(&f, [1.0, 1.5, -1.0], [3.0, 2.0, 1.0]),
            &block(&f, [1.0, 1.0, -1.0], [1.5, 4.0, 1.0]),
        );
        assert_volume(&tee, (1.0 + 1.5 - 0.25) * 2.0, name);
        let (kept, removed) = slab.subtract(&tee);
        assert_tiles(&slab, &[&kept, &removed], name);
        // Of the tee's plan the part with x in 2..3 is over the well.
        assert_volume(&removed, (2.25 - 0.5) * 0.3, name);
        let both = Solid::intersect(&slab, &tee);
        assert_sound(&both, name);
        assert_volume(&both, removed.volume(), name);
        assert_volume(&Solid::intersect(&tee, &slab), removed.volume(), name);
        assert!(Solid::intersect(&kept, &tee).cells.is_empty(), "{name}");
        assert_eq!(kept.subtract(&tee).0, kept, "{name}: again changes nothing");
    }
}

#[test]
fn union_counts_what_both_hold_once() {
    for (name, f) in frames() {
        let a = block(&f, [0.0; 3], [2.0; 3]);
        for (what, lo, hi, volume) in [
            ("overlapping", [1.0, 1.0, 1.0], [3.0, 3.0, 3.0], 15.0),
            ("inside", [0.5, 0.5, 0.5], [1.0, 1.0, 1.0], 8.0),
            ("around", [-1.0, -1.0, -1.0], [3.0, 3.0, 3.0], 64.0),
            ("beside", [2.0, 0.0, 0.0], [3.0, 2.0, 2.0], 12.0),
            ("apart", [5.0, 0.0, 0.0], [6.0, 1.0, 1.0], 9.0),
            ("the same", [0.0, 0.0, 0.0], [2.0, 2.0, 2.0], 8.0),
        ] {
            let what = format!("{name}: {what}");
            let b = block(&f, lo, hi);
            for u in [Solid::union(&a, &b), Solid::union(&b, &a)] {
                assert_sound(&u, &what);
                assert_volume(&u, volume, &what);
            }
        }
        assert_eq!(Solid::union(&a, &Solid::default()), a);
        assert_eq!(Solid::union(&Solid::default(), &a), a);
    }
}

#[test]
fn section_is_half_open() {
    for (name, f) in frames() {
        // A floor from -0.3 to 0 and a wall on it, 4 by 0.3 in plan.
        let mut s = block(&f, [0.0, 0.0, -0.3], [6.0, 5.0, 0.0]);
        s.cells
            .extend(block(&f, [1.0, 1.0, 0.0], [5.0, 1.3, 2.7]).cells);
        let level = |z: f64| plane(&f, [0.0, 0.0, 1.0], z);
        for (what, z, area) in [
            ("through the floor", -0.1, 30.0),
            ("on the floor's top: what stands on it, once", 0.0, 1.2),
            ("a step below the top", -T_ON / 2.0, 1.2),
            ("through the wall", 1.0, 1.2),
            ("on the wall's top", 2.7, 0.0),
            ("on the floor's underside", -0.3, 30.0),
            ("above", 9.0, 0.0),
            ("below", -9.0, 0.0),
        ] {
            assert_area(&s.section(&level(z)), area, &format!("{name}: {what}"));
        }
        // Upright, sloping, and seen from the other side.
        assert_area(
            &s.section(&plane(&f, [1.0, 0.0, 0.0], 2.0)),
            5.0 * 0.3 + 0.3 * 2.7,
            name,
        );
        assert_area(
            &s.section(&plane(&f, [-1.0, 0.0, 0.0], -2.0)),
            5.0 * 0.3 + 0.3 * 2.7,
            name,
        );
        // 3 in 4 across the wall alone: the 0.3 m thickness becomes 0.3 / 0.8 m long.
        let wall = block(&f, [1.0, 1.0, 0.0], [5.0, 1.3, 2.7]);
        assert_area(
            &wall.section(&plane(&f, [0.0, -0.6, 0.8], 0.3)),
            4.0 * 0.3 / 0.8,
            name,
        );
        assert!(s
            .section(&Plane {
                n: V3::ZERO,
                d: 0.0
            })
            .pieces
            .is_empty());
    }
}

#[test]
fn section_reads_in_the_frame_of_the_plane() {
    let s = block(&Frame::WORLD, [1.0, 2.0, 3.0], [2.0, 4.0, 6.0]);
    let bounds = |p: &Plane| {
        let r = s.section(p);
        assert_eq!(r.pieces.len(), 1);
        let of = |k: usize| r.pieces[0].iter().map(move |v| v[k] as f64 * RES);
        let (lo, hi) = (
            |k| of(k).fold(f64::MAX, f64::min),
            |k| of(k).fold(f64::MIN, f64::max),
        );
        [lo(0), hi(0), lo(1), hi(1)]
    };
    // Looking down: x east, y north. Looking up: x east, y south. A south face: x east, y up.
    assert_eq!(bounds(&Plane { n: V3::Z, d: 4.0 }), [1.0, 2.0, 2.0, 4.0]);
    assert_eq!(
        bounds(&Plane { n: -V3::Z, d: -4.0 }),
        [1.0, 2.0, -4.0, -2.0]
    );
    assert_eq!(bounds(&Plane { n: -V3::Y, d: -3.0 }), [1.0, 2.0, 3.0, 6.0]);
}

#[test]
fn measures_of_a_solid() {
    for (name, f) in frames() {
        let mut s = block(&f, [0.0; 3], [2.0, 1.0, 1.0]);
        s.cells
            .extend(block(&f, [2.0, 0.0, 0.0], [3.0, 1.0, 3.0]).cells);
        assert_volume(&s, 5.0, name);
        let centre = f.point(V3::new(
            (2.0 * 1.0 + 3.0 * 2.5) / 5.0,
            0.5,
            (2.0 * 0.5 + 3.0 * 1.5) / 5.0,
        ));
        assert!((s.centroid() - centre).length() < 2.0 * RES, "{name}");
        let b = s.aabb();
        assert!(s
            .cells
            .iter()
            .all(|c: &Cell| b.grown(RES).overlaps(&c.aabb())));
    }
    let none = Solid::default();
    assert_eq!((none.volume(), none.centroid()), (0.0, V3::ZERO));
    assert!(none.aabb().is_empty());
}

/// Section 14, determinism: the same input gives the same cells, to the last bit, and so does a repeated operation.
#[test]
fn every_operation_is_a_function_of_its_input() {
    let f = &frames()[3].1;
    let build = || {
        let a = block(f, [0.0; 3], [4.0, 3.0, 2.0]);
        let b = Solid::from_shape(
            &at(
                1.0,
                1.0,
                -1.0,
                Arc::new(ShapeExpr::Cylinder {
                    r: 0.8,
                    h: 4.0,
                    facets: 12,
                }),
            ),
            f,
        )
        .unwrap();
        let (kept, removed) = a.subtract(&b);
        (Solid::union(&kept, &b), Solid::intersect(&a, &b), removed)
    };
    assert_eq!(build(), build());
}

/// Two walls of a mitred corner, each cut by the same plane from its own side: they share the mitre's four corners.
#[test]
fn a_mitre_leaves_no_gap() {
    for (name, f) in frames() {
        let mitre = plane(&f, [1.0, -1.0, 0.0], 0.0);
        let along_x = block(&f, [-4.0, 0.0, 0.0], [0.3, 0.3, 2.7]);
        let along_y = block(&f, [0.0, -4.0, 0.0], [0.3, 0.3, 2.7]);
        let a = along_x.clip(&ConvexRegion {
            planes: vec![mitre],
        });
        let b = along_y.clip(&ConvexRegion {
            planes: vec![mitre.flipped()],
        });
        // Both walls reach the outer corner, and the cut halves the square they share.
        assert_volume(&a, (4.0 * 0.3 + 0.045) * 2.7, name);
        assert_volume(&b, (4.0 * 0.3 + 0.045) * 2.7, name);
        let both = Solid {
            cells: vec![a.cells[0].clone(), b.cells[0].clone()],
        };
        assert_sound(&both, name);
        let on = |s: &Solid| -> BTreeSet<_> {
            let near = |v: &&orbit_core::num::P3i| mitre.distance(v.to_v3()).abs() <= T_ON;
            s.cells[0].verts.iter().filter(near).copied().collect()
        };
        assert_eq!((on(&a), on(&a).len()), (on(&b), 4), "{name}");
    }
}
