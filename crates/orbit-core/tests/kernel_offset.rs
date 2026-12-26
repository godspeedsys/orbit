//! Section 5.3, `Path2::offset`: "the path moved `d` to its left with mitred corners", and the errors of 5.3 when nothing
//! simple is left.

mod kernel_util;

use kernel_util::*;
use orbit_core::kernel::tol::{MIN_FEATURE, T_ON, WORLD_MAX};
use orbit_core::kernel::{PathError, Region2};
use orbit_core::num::V2;
use orbit_core::value::Path2;
use proptest::prelude::*;

const SQUARE: [(f64, f64); 4] = [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)];

#[track_caller]
fn assert_points(got: &[V2], expected: &[(f64, f64)], what: &str) {
    assert_eq!(got.len(), expected.len(), "{what}: {got:?}");
    for (p, (x, y)) in got.iter().zip(expected) {
        let off = (*p - V2::new(*x, *y)).length();
        assert!(off < 1e-9, "{what}: {got:?} and not {expected:?}");
    }
}

fn open(pts: &[(f64, f64)]) -> Path2 {
    Path2 {
        closed: false,
        ..path(pts)
    }
}

#[test]
fn inset_and_outset_of_a_closed_path() {
    let p = path(&SQUARE);
    let inset = p.offset(0.5).unwrap();
    assert_points(
        &inset.pts,
        &[(0.5, 0.5), (3.5, 0.5), (3.5, 2.5), (0.5, 2.5)],
        "inset",
    );
    let outset = p.offset(-0.5).unwrap();
    assert_points(
        &outset.pts,
        &[(-0.5, -0.5), (4.5, -0.5), (4.5, 3.5), (-0.5, 3.5)],
        "outset",
    );
    assert!(inset.closed && outset.closed);
    assert_points(&p.offset(0.0).unwrap().pts, &SQUARE, "by nothing");
}

#[test]
fn a_closed_path_drawn_clockwise_is_inset_just_the_same() {
    let mut back = SQUARE.to_vec();
    back.reverse();
    let area = |p: &Path2| Region2::from_path(p).unwrap().area();
    assert!((area(&path(&back).offset(0.5).unwrap()) - 6.0).abs() < 1e-4);
    assert!((area(&path(&back).offset(-0.5).unwrap()) - 20.0).abs() < 1e-4);
}

#[test]
fn an_open_path_moves_to_the_left_of_travel_and_its_ends_stay_square() {
    // East, then north: left is north, then west.
    let p = open(&[(0.0, 0.0), (4.0, 0.0), (4.0, 3.0)]);
    assert_points(
        &p.offset(0.2).unwrap().pts,
        &[(0.0, 0.2), (3.8, 0.2), (3.8, 3.0)],
        "left",
    );
    assert_points(
        &p.offset(-0.2).unwrap().pts,
        &[(0.0, -0.2), (4.2, -0.2), (4.2, 3.0)],
        "right",
    );
}

/// What the justification of a wall comes to (4.4): its two face lines are two offsets of one path, `thickness` apart
/// whichever of them, or neither, is the path itself.
#[test]
fn the_faces_of_a_wall_are_two_offsets_of_its_path() {
    let p = open(&[(0.0, 0.0), (4.0, 0.0), (6.0, 2.0), (6.0, 5.0)]);
    let t = 0.2;
    for (justify, left, right) in [
        ("outside", t, 0.0),
        ("center", t / 2.0, -t / 2.0),
        ("inside", 0.0, -t),
    ] {
        let (l, r) = (p.offset(left).unwrap(), p.offset(right).unwrap());
        for (i, (a, b)) in l.pts.windows(2).zip(r.pts.windows(2)).enumerate() {
            let along = (b[1] - b[0]).normalized().unwrap();
            for v in a {
                let gap = along.cross(*v - b[0]);
                assert!((gap - t).abs() < 1e-9, "{justify}: edge {i} is {gap} wide");
            }
        }
    }
}

#[test]
fn a_mitre_lies_on_both_moved_edges() {
    // Turns of 45, 90, 120 and 150 degrees, to both sides.
    for degrees in [45.0f64, 90.0, 120.0, 150.0, -45.0, -90.0, -120.0, -150.0] {
        let a = degrees.to_radians();
        let turn = V2::new(4.0 + 9.0 * a.cos(), 9.0 * a.sin());
        let p = open(&[(-5.0, 0.0), (4.0, 0.0), (turn.x, turn.y)]);
        let q = p.offset(0.3).unwrap();
        let corner = q.pts[1];
        assert!((corner.y - 0.3).abs() < 1e-9, "{degrees}: {corner:?}");
        let along = V2::new(a.cos(), a.sin());
        let off = along.cross(corner - V2::new(4.0, 0.0));
        assert!((off - 0.3).abs() < 1e-9, "{degrees}: {corner:?}");
        // As far from the corner as the mitre is long.
        let long = 0.3 / (a / 2.0).cos();
        assert!(
            ((corner - V2::new(4.0, 0.0)).length() - long).abs() < 1e-9,
            "{degrees}"
        );
    }
}

#[test]
fn labels_flags_and_holes_come_along() {
    let mut p = path(&SQUARE);
    p.labels = ["south", "east", "north", "west"]
        .map(|l| Some(l.into()))
        .to_vec();
    p.fixed = vec![true, false, false, true];
    p.holes = vec![path(&[(1.0, 1.0), (1.0, 2.0), (2.0, 2.0), (2.0, 1.0)]).pts];
    let q = p.offset(0.25).unwrap();
    assert_eq!(q.labels, p.labels);
    assert_eq!(q.fixed, p.fixed);
    // The region is on a hole's left too: inset, the hole grows.
    assert_points(
        &q.holes[0],
        &[(0.75, 0.75), (0.75, 2.25), (2.25, 2.25), (2.25, 0.75)],
        "hole",
    );
    let area = Region2::from_path(&q).unwrap().area();
    assert!((area - (3.5 * 2.5 - 2.25)).abs() < 1e-4, "{area}");
}

#[test]
fn a_labelled_point_on_a_straight_side_moves_square_to_it() {
    let mut p = path(&[(0.0, 0.0), (2.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)]);
    p.labels = ["a", "b", "c", "d", "e"].map(|l| Some(l.into())).to_vec();
    let q = p.offset(0.5).unwrap();
    assert_points(
        &q.pts,
        &[(0.5, 0.5), (2.0, 0.5), (3.5, 0.5), (3.5, 2.5), (0.5, 2.5)],
        "inset",
    );
}

#[test]
fn an_offset_that_leaves_nothing_simple_is_refused() {
    let square = path(&SQUARE);
    let triangle = path(&[(0.0, 0.0), (3.0, 0.0), (0.0, 4.0)]);
    // Two rooms joined by a passage 1 m wide.
    let dumbbell = path(&[
        (0.0, 0.0),
        (4.0, 0.0),
        (4.0, 1.5),
        (6.0, 1.5),
        (6.0, 0.0),
        (10.0, 0.0),
        (10.0, 4.0),
        (6.0, 4.0),
        (6.0, 2.5),
        (4.0, 2.5),
        (4.0, 4.0),
        (0.0, 4.0),
    ]);
    let hole = Path2 {
        holes: vec![path(&[(0.5, 0.5), (0.5, 2.5), (3.5, 2.5), (3.5, 0.5)]).pts],
        ..path(&SQUARE)
    };
    // An edge 0.2 m long between two that turn the same way.
    let nib = open(&[(0.0, 0.0), (4.0, 0.0), (4.0, 0.2), (0.0, 0.2)]);
    let cases: Vec<(&str, &Path2, f64, fn(&PathError) -> bool)> = vec![
        ("to a line", &square, 1.5, |e| *e == PathError::Vanished),
        ("past one middle", &square, 1.75, |e| {
            *e == PathError::Vanished
        }),
        ("past both middles", &square, 5.0, |e| {
            *e == PathError::Vanished
        }),
        ("a triangle past its incircle", &triangle, 1.1, |e| {
            *e == PathError::Vanished
        }),
        ("a passage that closes", &dumbbell, 0.6, |e| {
            matches!(e, PathError::SelfIntersection { .. })
        }),
        ("a hole that meets the contour", &hole, 0.3, |e| {
            matches!(e, PathError::HoleOutside { hole: 0, .. })
        }),
        ("an edge that turns round", &nib, 0.15, |e| {
            matches!(
                e,
                PathError::SelfIntersection {
                    hole: None,
                    vertex: 1
                }
            )
        }),
        (
            "a side left too short",
            &triangle,
            1.0 - MIN_FEATURE / 9.0,
            |e| matches!(e, PathError::ShortEdge { .. }),
        ),
    ];
    for (what, p, d, is_right) in cases {
        match p.offset(d) {
            Err(e) => assert!(is_right(&e), "{what}: {e:?}"),
            Ok(q) => panic!("{what}: {:?}", q.pts),
        }
    }
    // Just before each of these there is a path.
    assert!(square.offset(1.45).is_ok());
    assert!(triangle.offset(0.9).is_ok());
    assert!(dumbbell.offset(0.45).is_ok());
    assert!(hole.offset(0.2).is_ok());
    assert!(nib.offset(0.05).is_ok());
}

#[test]
fn an_offset_of_what_is_no_path_or_leaves_the_world_is_refused() {
    let bow = path(&[(0.0, 0.0), (2.0, 2.0), (2.0, 0.0), (0.0, 2.0)]);
    assert!(matches!(
        bow.offset(0.1),
        Err(PathError::SelfIntersection { .. })
    ));
    assert_eq!(Path2::default().offset(0.1), Err(PathError::Vanished));
    let edge = WORLD_MAX - 1.0;
    let far = open(&[(0.0, edge), (4.0, edge)]);
    assert_eq!(
        far.offset(2.0),
        Err(PathError::OutOfWorld {
            hole: None,
            vertex: 0
        })
    );
    // In a hole the error names it.
    let mut holed = path(&[(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)]);
    holed.holes = vec![
        path(&[(0.5, 0.5), (0.5, 1.0), (1.0, 1.0), (1.0, 0.5)]).pts,
        path(&[
            (1.5, 0.5),
            (1.5, 2.6),
            (1.7, 2.6),
            (1.7, 2.0),
            (3.5, 2.0),
            (3.5, 0.5),
        ])
        .pts,
    ];
    // An outset closes the narrow arm of the second hole from both sides, and its short end turns round.
    assert_eq!(
        holed.offset(-0.15),
        Err(PathError::SelfIntersection {
            hole: Some(1),
            vertex: 1
        })
    );
    assert!(matches!(
        far.offset(f64::NAN),
        Err(PathError::OutOfWorld { .. })
    ));
    assert!(matches!(
        far.offset(f64::INFINITY),
        Err(PathError::OutOfWorld { .. })
    ));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, failure_persistence: None, ..ProptestConfig::default() })]

    /// For a convex path the inset's area is the area less the perimeter times `d`, plus the corners' share: Steiner's
    /// formula with mitres in place of arcs. And outset undoes inset.
    #[test]
    fn a_convex_path_is_inset_by_steiners_formula(n in 3usize..9, r in 2.0..20.0f64, turn in 0.0..6.0f64, d in 0.01..0.5f64) {
        let at = |i: usize| {
            let a = turn + std::f64::consts::TAU * (i as f64 + 0.3 * ((i * 7 % 5) as f64 / 5.0)) / n as f64;
            (r * a.cos(), r * a.sin())
        };
        let p = path(&(0..n).map(at).collect::<Vec<_>>());
        let inset = p.offset(d).unwrap();
        prop_assert_eq!(inset.pts.len(), n);
        let shoelace = |v: &[V2]| (0..v.len()).map(|i| v[i].cross(v[(i + 1) % v.len()])).sum::<f64>() / 2.0;
        let sides: Vec<V2> = (0..n).map(|i| p.pts[(i + 1) % n] - p.pts[i]).collect();
        let around: f64 = sides.iter().map(|s| s.length()).sum();
        let corners: f64 = (0..n)
            .map(|i| {
                let (u, v) = (sides[i], sides[(i + 1) % n]);
                (u.cross(v).atan2(u.dot(v)) / 2.0).tan()
            })
            .sum();
        let expected = shoelace(&p.pts) - around * d + corners * d * d;
        prop_assert!((shoelace(&inset.pts) - expected).abs() < 1e-8);
        let back = inset.offset(-d).unwrap();
        for (a, b) in back.pts.iter().zip(&p.pts) {
            prop_assert!((*a - *b).length() < T_ON);
        }
    }
}
