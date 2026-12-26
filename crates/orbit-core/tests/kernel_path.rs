//! Section 5.3, `Path2::normalise`, and the decomposition of a plan region into convex pieces behind `Solid::prism` and
//! `Region2::from_path`.

mod kernel_util;

use kernel_util::*;
use orbit_core::kernel::tol::{MIN_FEATURE, RES, T_ON};
use orbit_core::kernel::{check, PathError, Region2, Solid};
use orbit_core::num::V2;
use orbit_core::value::Path2;
use proptest::prelude::*;

fn pts(p: &Path2) -> Vec<(f64, f64)> {
    p.pts.iter().map(|v| (v.x, v.y)).collect()
}

fn labels(p: &Path2) -> Vec<&str> {
    p.labels
        .iter()
        .map(|l| l.as_deref().unwrap_or("-"))
        .collect()
}

fn labelled(at: &[(f64, f64)], names: &[&str]) -> Path2 {
    Path2 {
        labels: names
            .iter()
            .map(|n| (*n != "-").then(|| (*n).into()))
            .collect(),
        ..path(at)
    }
}

const SQUARE: [(f64, f64); 4] = [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)];

#[test]
fn normalise_leaves_a_normal_path_alone() {
    let mut p = labelled(&SQUARE, &["south", "east", "north", "west"]);
    p.fixed = vec![true, false, false, true];
    p.holes = vec![path(&[(1.0, 1.0), (1.0, 2.0), (2.0, 2.0)]).pts];
    assert_eq!(p.normalise(), Ok(p.clone()));
    let open = Path2 {
        closed: false,
        holes: vec![],
        ..p
    };
    assert_eq!(open.normalise(), Ok(open.clone()));
}

#[test]
fn normalise_removes_repeated_points() {
    let near = T_ON / 2.0;
    let p = labelled(
        &[
            (0.0, 0.0),
            (4.0, 0.0),
            (4.0, near),
            (4.0, 3.0),
            (0.0, 3.0),
            (0.0, near),
        ],
        &["a", "gone", "b", "c", "d", "gone too"],
    );
    let n = p.normalise().unwrap();
    assert_eq!(pts(&n), SQUARE);
    // The edge between two repeats vanishes with its label; the one that leaves the pair keeps its own.
    assert_eq!(labels(&n), ["a", "b", "c", "d"]);
}

#[test]
fn normalise_merges_collinear_edges_of_one_label_only() {
    let at = [(0.0, 0.0), (1.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)];
    for (names, left) in [
        (["-", "-", "-", "-", "-"], vec!["-", "-", "-", "-"]),
        (["s", "s", "-", "-", "-"], vec!["s", "-", "-", "-"]),
        (["s", "t", "-", "-", "-"], vec!["s", "t", "-", "-", "-"]),
        (["s", "-", "-", "-", "-"], vec!["s", "-", "-", "-", "-"]),
    ] {
        let n = labelled(&at, &names).normalise().unwrap();
        assert_eq!(labels(&n), left);
    }
    // On an open path the ends stay, and a bend stays.
    let open = |at: &[(f64, f64)]| {
        Path2 {
            closed: false,
            ..path(at)
        }
        .normalise()
        .unwrap()
        .pts
        .len()
    };
    assert_eq!(open(&[(0.0, 0.0), (1.0, 0.0), (2.0, 0.0), (3.0, 0.0)]), 2);
    assert_eq!(open(&[(0.0, 0.0), (1.0, 5.0 * T_ON), (2.0, 0.0)]), 3);
}

#[test]
fn normalise_winds_the_contour_left_and_the_holes_right() {
    let mut p = labelled(
        &[(0.0, 0.0), (0.0, 3.0), (4.0, 3.0), (4.0, 0.0)],
        &["west", "north", "east", "south"],
    );
    p.fixed = vec![true, false, false, false];
    p.holes = vec![path(&[(1.0, 1.0), (2.0, 1.0), (2.0, 2.0)]).pts];
    let n = p.normalise().unwrap();
    assert_eq!(pts(&n), SQUARE);
    assert_eq!(
        labels(&n),
        ["south", "east", "north", "west"],
        "each edge keeps its name"
    );
    assert_eq!(n.fixed, [true, false, false, false]);
    assert_eq!(n.holes[0], path(&[(1.0, 1.0), (2.0, 2.0), (2.0, 1.0)]).pts);
    assert_eq!(n.normalise(), Ok(n.clone()));
    // An open path has a direction of travel, which is the author's.
    let open = Path2 {
        closed: false,
        holes: vec![],
        ..p
    };
    assert_eq!(pts(&open.normalise().unwrap()), pts(&open));
}

#[test]
fn normalise_names_the_offending_vertex() {
    use PathError::*;
    let hole = |h: &[(f64, f64)]| Path2 {
        holes: vec![path(h).pts],
        ..path(&SQUARE)
    };
    let open = |at: &[(f64, f64)]| Path2 {
        closed: false,
        ..path(at)
    };
    let small = MIN_FEATURE / 2.0;
    let cases: Vec<(&str, Path2, PathError)> = vec![
        (
            "a bow tie",
            path(&[(0.0, 0.0), (2.0, 2.0), (2.0, 0.0), (0.0, 2.0)]),
            SelfIntersection {
                hole: None,
                vertex: 2,
            },
        ),
        (
            "a corner on a side",
            path(&[(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (2.0, 0.0), (0.0, 3.0)]),
            SelfIntersection {
                hole: None,
                vertex: 2,
            },
        ),
        (
            "a spike",
            path(&[(0.0, 0.0), (4.0, 0.0), (2.0, 0.0), (2.0, 3.0)]),
            SelfIntersection {
                hole: None,
                vertex: 1,
            },
        ),
        (
            "an open path across itself",
            open(&[(0.0, 0.0), (4.0, 0.0), (4.0, 2.0), (2.0, 2.0), (2.0, -1.0)]),
            SelfIntersection {
                hole: None,
                vertex: 3,
            },
        ),
        (
            "a short edge",
            path(&[(0.0, 0.0), (4.0, 0.0), (4.0, small), (0.0, 3.0)]),
            ShortEdge {
                hole: None,
                vertex: 1,
            },
        ),
        (
            "a short last edge",
            path(&[(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, small)]),
            ShortEdge {
                hole: None,
                vertex: 3,
            },
        ),
        (
            "a hole outside",
            hole(&[(5.0, 1.0), (6.0, 1.0), (6.0, 2.0)]),
            HoleOutside { hole: 0, vertex: 0 },
        ),
        (
            "a hole half outside",
            hole(&[(3.0, 1.0), (3.0, 2.0), (6.0, 2.0)]),
            HoleOutside { hole: 0, vertex: 1 },
        ),
        (
            "a hole on the side",
            hole(&[(1.0, 0.0), (1.0, 1.0), (2.0, 1.0)]),
            HoleOutside { hole: 0, vertex: 0 },
        ),
        (
            "a hole round it all",
            hole(&[(-1.0, -1.0), (-1.0, 9.0), (9.0, 9.0), (9.0, -1.0)]),
            HoleOutside { hole: 0, vertex: 0 },
        ),
        ("nothing", path(&[]), Vanished),
        ("a line", path(&[(0.0, 0.0), (4.0, 0.0)]), Vanished),
        (
            "a flat triangle",
            path(&[(0.0, 0.0), (2.0, 0.0), (4.0, 0.0)]),
            Vanished,
        ),
        ("a point", open(&[(1.0, 1.0), (1.0, 1.0)]), Vanished),
        (
            "not a number",
            path(&[(0.0, 0.0), (f64::NAN, 0.0), (1.0, 1.0)]),
            OutOfWorld {
                hole: None,
                vertex: 1,
            },
        ),
        (
            "beyond the world",
            path(&[(0.0, 0.0), (1.0, 0.0), (1.0, 1e300)]),
            OutOfWorld {
                hole: None,
                vertex: 2,
            },
        ),
    ];
    for (what, p, expected) in cases {
        assert_eq!(p.normalise(), Err(expected), "{what}");
    }
    // Two holes: the second lies in the first, holds it, crosses it.
    for second in [
        [(1.4, 1.4), (1.4, 1.6), (1.6, 1.6), (1.6, 1.4)],
        [(0.5, 0.5), (0.5, 2.5), (2.5, 2.5), (2.5, 0.5)],
        [(1.5, 1.5), (1.5, 2.5), (2.5, 2.5), (2.5, 1.5)],
    ] {
        let mut p = hole(&[(1.0, 1.0), (1.0, 2.0), (2.0, 2.0), (2.0, 1.0)]);
        p.holes.push(path(&second).pts);
        assert!(
            matches!(p.normalise(), Err(HoleOutside { hole: 1, .. })),
            "{second:?}"
        );
    }
}

/// "With the offending vertex": an error in a hole names the hole, and the vertex is one of that hole's.
#[test]
fn normalise_names_the_hole_of_an_offending_vertex() {
    use PathError::*;
    let small = MIN_FEATURE / 2.0;
    let good = [(0.5, 0.5), (0.5, 1.0), (1.0, 1.0), (1.0, 0.5)];
    let cases: Vec<(&str, Vec<(f64, f64)>, PathError, &str)> = vec![
        (
            "a short edge",
            vec![(2.0, 1.0), (2.0, 2.0), (3.0, 2.0), (3.0 + small, 2.0 - small / 2.0), (3.0, 1.0)],
            ShortEdge { hole: Some(1), vertex: 2 },
            "the edge of hole 1 that starts at vertex 2 is shorter than the smallest feature a solid may have",
        ),
        (
            "a bow tie",
            vec![(2.0, 1.0), (3.0, 2.0), (3.0, 1.0), (2.0, 2.0)],
            SelfIntersection { hole: Some(1), vertex: 2 },
            "hole 1 crosses itself at vertex 2",
        ),
        (
            "not a number",
            vec![(2.0, 1.0), (2.0, 2.0), (3.0, f64::NAN)],
            OutOfWorld { hole: Some(1), vertex: 2 },
            "vertex 2 of hole 1 lies outside the world",
        ),
    ];
    for (what, second, expected, text) in cases {
        let p = Path2 {
            holes: vec![path(&good).pts, path(&second).pts],
            ..path(&SQUARE)
        };
        let e = p.normalise().unwrap_err();
        assert_eq!(e, expected, "{what}");
        assert_eq!(e.to_string(), text, "{what}");
    }
    let e = SelfIntersection {
        hole: None,
        vertex: 3,
    };
    assert_eq!(e.to_string(), "the path crosses itself at vertex 3");
}

/// The distance of a point from the edges of a path.
fn off_path(p: V2, q: &Path2) -> f64 {
    let n = q.pts.len();
    (0..if q.closed { n } else { n - 1 })
        .map(|i| {
            let (a, b) = (q.pts[i], q.pts[(i + 1) % n]);
            let along = b - a;
            let t = ((p - a).dot(along) / along.dot(along)).clamp(0.0, 1.0);
            (p - a - along * t).length()
        })
        .fold(f64::MAX, f64::min)
}

/// Every point of a gentle curve lies on the line between its neighbours to within `T_ON`, and the curve is no line: what
/// comes back passes within `T_ON` of every point given.
#[test]
fn normalise_keeps_a_finely_sampled_curve() {
    for (radius, step) in [
        (0.5, 0.0015),
        (10.0, 0.001),
        (100.0, 0.002),
        (100.0, 0.005),
        (1000.0, 0.001),
        (1000.0, 0.02),
    ] {
        let mut at = vec![(-0.25, 0.0), (0.25, 0.0)];
        let n = (0.5 / step) as i32;
        at.extend((0..=n).map(|i| {
            let x = 0.25 - step * f64::from(i);
            (x, 1.0 + (radius * radius - x * x as f64).sqrt() - radius)
        }));
        let given = path(&at);
        let q = given.normalise().unwrap();
        let worst = given
            .pts
            .iter()
            .map(|p| off_path(*p, &q))
            .fold(0.0, f64::max);
        assert!(
            worst <= T_ON,
            "radius {radius}, step {step}: {} RES",
            worst / RES
        );
        // The fewest facets that stay so close to the arc have a sagitta of 2 T_ON; there are not many more than that.
        let facet = (8.0 * radius * 2.0 * T_ON).sqrt().max(step);
        let most = 3.0 * 0.5 / facet + 6.0;
        assert!(
            (q.pts.len() as f64) < most,
            "{} points, at most {most}",
            q.pts.len()
        );
        // A path that has been normalised is normal, whatever pass it went through: features are numbered by its edges.
        assert_eq!(q.normalise(), Ok(q.clone()));
    }
}

/// A run of points on an oblique line, off it by a lattice step or so, is one edge, unless a label parts it.
#[test]
fn normalise_makes_one_edge_of_a_run_of_points() {
    let along = |i: i32| {
        let s = f64::from(i) * 0.05;
        let off = [0.4, -0.7, 0.2, -0.1][i as usize % 4] * RES;
        (s * 0.8 - off * 0.6, s * 0.6 + off * 0.8)
    };
    let mut at: Vec<(f64, f64)> = (0..=100).map(along).collect();
    at.push((-3.0, 4.0));
    assert_eq!(path(&at).normalise().unwrap().pts.len(), 3);
    // Whichever point comes first, also one from the middle of the run.
    for by in [1, 50, 99, 100, 101] {
        let mut turned = at.clone();
        turned.rotate_left(by);
        let q = path(&turned).normalise().unwrap();
        assert_eq!(q.pts.len(), 3, "from point {by}");
    }
    let mut names = vec!["low"; 40];
    names.extend(vec!["high"; 60]);
    names.extend(["-", "-"]);
    let q = labelled(&at, &names).normalise().unwrap();
    assert_eq!(labels(&q), ["low", "high", "-", "-"]);
    assert_eq!(pts(&q)[1], at[40]);
}

#[test]
fn from_path_covers_the_region_with_convex_pieces() {
    let mut p = path(&SQUARE);
    p.holes = vec![path(&[(1.0, 1.0), (1.0, 2.0), (2.0, 2.0), (2.0, 1.0)]).pts];
    let r = Region2::from_path(&p).unwrap();
    assert_eq!(r.area(), 11.0);
    assert_eq!(Region2::from_path(&path(&SQUARE)).unwrap().pieces.len(), 1);
    assert_eq!(
        Region2::from_path(&Path2 { closed: false, ..p }),
        Err(PathError::Open)
    );
    assert_eq!(Region2::default().area(), 0.0);
}

/// A simple polygon round the origin, turned and moved, with a hole that is a smaller copy of it or none.
fn round_the_origin() -> impl Strategy<Value = (Path2, f64)> {
    let spokes = proptest::collection::vec((0.5..5.0f64, 0.3..1.0f64), 3..24);
    let hole = prop_oneof![Just(0.0), 0.1..0.9f64];
    (spokes, hole, -3.0..3.0f64, -40.0..40.0f64).prop_map(|(spokes, hole, turn, off)| {
        let whole: f64 = spokes.iter().map(|s| s.1).sum();
        let mut angle = turn;
        let ring: Vec<V2> = spokes
            .iter()
            .map(|(r, step)| {
                angle += step / whole * std::f64::consts::TAU;
                V2::new(angle.cos(), angle.sin()) * *r
            })
            .collect();
        let twice: f64 = (0..ring.len())
            .map(|i| ring[i].cross(ring[(i + 1) % ring.len()]))
            .sum();
        let centre = V2::new(off, 1.3 * off);
        let copy = |k: f64| {
            ring.iter()
                .map(move |p| centre + *p * k)
                .collect::<Vec<_>>()
        };
        let p = Path2 {
            pts: copy(1.0),
            closed: true,
            holes: if hole > 0.0 {
                vec![copy(hole).into_iter().rev().collect()]
            } else {
                vec![]
            },
            ..Path2::default()
        };
        (p, twice.abs() / 2.0 * (1.0 - hole * hole))
    })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 400, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn a_region_is_tiled_by_its_pieces((p, area) in round_the_origin()) {
        // A gap of more than half a turn leaves the origin outside; the outline may then touch the hole.
        let s = match Solid::prism(&p, 0.0, 1.0) {
            Ok(s) => s,
            Err(PathError::HoleOutside { .. } | PathError::ShortEdge { .. } | PathError::SelfIntersection { .. }) => return Ok(()),
            Err(e) => return Err(TestCaseError::fail(format!("{e}"))),
        };
        for c in &s.cells {
            prop_assert_eq!(check::k1(c), Ok(()));
        }
        prop_assert_eq!(check::k2(&s.cells), Ok(()));
        let edge: f64 = s.cells.iter().map(|c| c.surface_area()).sum();
        prop_assert!((s.volume() - area).abs() <= edge * RES, "{} for {}", s.volume(), area);
        let corners = p.pts.len() + p.holes.iter().map(Vec::len).sum::<usize>();
        prop_assert!(s.cells.len() <= corners, "{} pieces of {} corners", s.cells.len(), corners);
        prop_assert!((Region2::from_path(&p).unwrap().area() - s.volume()).abs() <= edge * RES);
    }
}

/// A closed path sampled finely along gentle arcs and straight lines between a few corners.
fn sampled() -> impl Strategy<Value = Path2> {
    let side = (1usize..60, prop_oneof![Just(0.0), -6.0..-2.0f64]);
    let corners = proptest::collection::vec((0.4..1.0f64, side), 3..7);
    (corners, 1.0..6.0f64, 0.0..6.0f64).prop_map(|(corners, size, turn)| {
        let n = corners.len();
        let corner = |i: usize| {
            let a = turn + std::f64::consts::TAU * (i % n) as f64 / n as f64;
            V2::new(a.cos(), a.sin()) * (size * corners[i % n].0)
        };
        let mut pts = Vec::new();
        for (i, (_, (count, bulge))) in corners.iter().enumerate() {
            let (a, b) = (corner(i), corner(i + 1));
            // Nearly a parabola, up to 10 mm deep over the whole side.
            let depth = if *bulge == 0.0 {
                0.0
            } else {
                10f64.powf(*bulge)
            };
            let out = (b - a).normalized().map_or(V2::ZERO, |u| u.perp() * -depth);
            pts.extend((0..*count).map(|k| {
                let t = k as f64 / *count as f64;
                a + (b - a) * t + out * (4.0 * t * (1.0 - t))
            }));
        }
        Path2 {
            pts,
            closed: true,
            ..Path2::default()
        }
    })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, failure_persistence: None, ..ProptestConfig::default() })]

    /// Normalising moves the outline by no more than `T_ON` at any point given, whichever comes first, and a path that has
    /// been normalised is left alone.
    #[test]
    fn normalise_stays_within_t_on_of_every_point(p in sampled(), by in any::<prop::sample::Index>()) {
        let mut turned = p.clone();
        turned.pts.rotate_left(by.index(p.pts.len()));
        for p in [p, turned] {
            let q = p.normalise().unwrap();
            for v in &p.pts {
                let off = off_path(*v, &q);
                prop_assert!(off <= T_ON, "{} RES", off / RES);
            }
            prop_assert_eq!(q.normalise(), Ok(q));
        }
    }
}
