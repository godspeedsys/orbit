//! Section 5.3, the plane region: union, subtract, intersect, clip, outline, contains and components.

mod kernel_util;

use kernel_util::*;
use orbit_core::kernel::tol::{MIN_FEATURE, RES, T_IN};
use orbit_core::kernel::Region2;
use orbit_core::num::{Frame, V2};
use orbit_core::value::Path2;
use proptest::prelude::*;

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Region2 {
    region(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)])
}

fn region(pts: &[(f64, f64)]) -> Region2 {
    Region2::from_path(&path(pts)).unwrap()
}

/// An outline in plan, turned by a frame that is not on the lattice.
fn placed(f: &Frame, pts: &[(f64, f64)]) -> Vec<(f64, f64)> {
    pts.iter()
        .map(|(x, y)| f.point(V2::new(*x, *y).with_z(0.0)))
        .map(|p| (p.x, p.y))
        .collect()
}

fn turns() -> [Frame; 2] {
    let o = V2::new(3.1, -7.7).with_z(0.0);
    [Frame::WORLD, turned(o, 0.7, 0.0, 0.0)]
}

fn pieces_are_disjoint(r: &Region2, what: &str) {
    for (i, a) in r.pieces.iter().enumerate() {
        for b in r.pieces.iter().skip(i + 1) {
            let one = |p: &Vec<[i64; 2]>| Region2 {
                pieces: vec![p.clone()],
            };
            let both = one(a).intersect(&one(b)).area();
            assert!(both < 1e-4, "{what}: two pieces share {both} m²");
        }
    }
}

const ELL: [(f64, f64); 6] = [
    (0.0, 0.0),
    (6.0, 0.0),
    (6.0, 2.0),
    (2.0, 2.0),
    (2.0, 5.0),
    (0.0, 5.0),
];

#[test]
fn the_operations_on_two_squares() {
    for f in turns() {
        let square = |at: f64| {
            region(&placed(
                &f,
                &[
                    (at, at),
                    (at + 2.0, at),
                    (at + 2.0, at + 2.0),
                    (at, at + 2.0),
                ],
            ))
        };
        // Apart, touching at a corner, overlapping by a quarter, and the same.
        for (at, common) in [(3.0, 0.0), (2.0, 0.0), (1.0, 1.0), (0.0, 4.0)] {
            let (a, b) = (square(0.0), square(at));
            assert_area(&a.intersect(&b), common, "intersect");
            assert_area(&a.subtract(&b), 4.0 - common, "subtract");
            assert_area(&a.union(&b), 8.0 - common, "union");
            pieces_are_disjoint(&a.union(&b), "union");
            pieces_are_disjoint(&a.subtract(&b), "subtract");
        }
    }
}

#[test]
fn the_operations_on_nothing() {
    let (a, none) = (rect(0.0, 0.0, 2.0, 1.0), Region2::default());
    assert_area(&a.union(&none), 2.0, "union");
    assert_area(&none.union(&a), 2.0, "union");
    assert_area(&a.subtract(&none), 2.0, "subtract");
    assert!(a.intersect(&none).pieces.is_empty());
    assert!(none.subtract(&a).pieces.is_empty());
    assert!(none.outline().is_empty());
    assert!(none.components().is_empty());
    assert!(!none.contains(V2::ZERO));
    // What is no polygon is none.
    let flat = Region2 {
        pieces: vec![
            vec![[0, 0], [1 << 20, 0]],
            vec![],
            vec![[0, 0], [1 << 20, 0], [1 << 21, 0]],
        ],
    };
    assert_eq!(flat.area(), 0.0);
    assert!(flat.union(&none).pieces.len() <= 3);
    assert!(flat.subtract(&a).pieces.is_empty());
}

#[test]
fn a_strip_thinner_than_a_feature_goes_to_what_is_beside_it() {
    // The second square covers all but half a millimetre of what lies left of x = 1: with nothing beside it the strip is
    // dropped, and where the L goes on beside it, it stays.
    let gap = MIN_FEATURE / 2.0;
    let left = rect(0.0, 0.0, 1.0, 1.0).subtract(&rect(-1.0, -1.0, 1.0 - gap, 2.0));
    assert!(left.pieces.is_empty(), "{left:?}");
    let ell = region(&ELL);
    let cut = ell.subtract(&rect(-1.0, 2.0 + gap, 7.0, 6.0));
    assert_area(&cut, 12.0 + 2.0 * gap, "with the strip");
    assert_eq!(cut.pieces.iter().filter(|p| p.len() < 3).count(), 0);
}

#[test]
fn outline_does_not_show_the_pieces() {
    for f in turns() {
        let at = placed(&f, &ELL);
        let out = region(&at).outline();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].pts.len(), 6, "{:?}", out[0].pts);
        assert!(out[0].closed && out[0].holes.is_empty());
        for (x, y) in &at {
            let near = out[0]
                .pts
                .iter()
                .any(|p| (*p - V2::new(*x, *y)).length() < 4.0 * RES);
            assert!(near, "({x}, {y}) is in {:?}", out[0].pts);
        }
        // The outline is a path that gives the region again.
        assert_area(&Region2::from_path(&out[0]).unwrap(), 18.0, "again");
    }
}

#[test]
fn outline_of_a_region_with_a_hole_and_an_island_in_it() {
    for f in turns() {
        let square = |m: f64| {
            region(&placed(
                &f,
                &[(m, m), (9.0 - m, m), (9.0 - m, 9.0 - m), (m, 9.0 - m)],
            ))
        };
        let r = square(0.0).subtract(&square(2.0)).union(&square(3.0));
        let mut out = r.outline();
        out.sort_by_key(|p| p.holes.len());
        let [island, ring] = out.as_slice() else {
            panic!("{out:?}")
        };
        assert_eq!((island.pts.len(), island.holes.len()), (4, 0));
        assert_eq!((ring.pts.len(), ring.holes.len()), (4, 1));
        assert_eq!(ring.holes[0].len(), 4);
        // Contours run counter-clockwise and holes clockwise, as `normalise` leaves them.
        assert_eq!(ring.normalise().as_ref(), Ok(ring));
        assert_area(&Region2::from_path(ring).unwrap(), 81.0 - 25.0, "the ring");
    }
}

#[test]
fn parts_that_touch_at_a_corner_have_an_outline_each() {
    let r = rect(0.0, 0.0, 1.0, 1.0).union(&rect(1.0, 1.0, 2.0, 2.0));
    let out = r.outline();
    assert_eq!(out.len(), 2);
    assert!(out.iter().all(|p| p.pts.len() == 4));
    // A hole that touches the contour at a corner of its own.
    let diamond = region(&[(0.0, 2.0), (2.0, 1.0), (3.0, 2.0), (2.0, 3.0)]);
    let r = rect(0.0, 0.0, 4.0, 4.0).subtract(&diamond);
    let area: f64 = r
        .outline()
        .iter()
        .map(|p| {
            let ring = |r: &[V2]| {
                (0..r.len())
                    .map(|i| r[i].cross(r[(i + 1) % r.len()]))
                    .sum::<f64>()
                    / 2.0
            };
            ring(&p.pts) + p.holes.iter().map(|h| ring(h)).sum::<f64>()
        })
        .sum();
    assert!((area - 13.0).abs() < 1e-4, "{area}");
}

#[test]
fn contains_by_the_tolerant_test() {
    for f in turns() {
        let r = region(&placed(&f, &ELL));
        let at = |x: f64, y: f64| {
            let p = f.point(V2::new(x, y).with_z(0.0));
            V2::new(p.x, p.y)
        };
        let step = 2.0 * RES;
        let cases = [
            ("inside", 1.0, 1.0, true),
            ("inside the arm", 5.0, 1.0, true),
            ("in the notch", 3.0, 3.0, false),
            ("on a corner", 6.0, 0.0, true),
            ("on the reflex corner", 2.0, 2.0, true),
            ("on an edge", 0.0, 3.3, true),
            ("T_IN off an edge", 3.0, -(T_IN - step), true),
            ("a little more", 3.0, -(T_IN + step), false),
            ("far", 100.0, 100.0, false),
        ];
        for (what, x, y, inside) in cases {
            assert_eq!(r.contains(at(x, y)), inside, "{what}");
        }
    }
    assert!(!region(&ELL).contains(V2::new(f64::NAN, 0.0)));
}

#[test]
fn clip_keeps_the_left_of_a_line() {
    let r = region(&ELL);
    let up = r.clip(V2::new(1.0, -9.0), V2::new(1.0, 9.0));
    assert_area(&up, 5.0, "left of a line going up");
    let down = r.clip(V2::new(1.0, 9.0), V2::new(1.0, -9.0));
    assert_area(&down, 13.0, "left of a line going down");
    // Through the reflex corner at 45 degrees.
    let (a, b) = (V2::new(2.0, 2.0), V2::new(1.0, 3.0));
    assert_area(&r.clip(a, b).union(&r.clip(b, a)), 18.0, "both sides");
    assert_area(
        &r.clip(V2::new(0.0, -1.0), V2::new(1.0, -1.0)),
        18.0,
        "all of it",
    );
    assert!(r
        .clip(V2::new(1.0, -1.0), V2::new(0.0, -1.0))
        .pieces
        .is_empty());
    assert_eq!(r.clip(a, a), r, "two points that are one give no line");
}

#[test]
fn components_and_their_convexity() {
    for f in turns() {
        let shape = |pts: &[(f64, f64)]| region(&placed(&f, pts));
        let square =
            |x: f64, y: f64| shape(&[(x, y), (x + 1.0, y), (x + 1.0, y + 1.0), (x, y + 1.0)]);
        let flags = |r: &Region2| {
            let mut c: Vec<(i64, bool)> = r
                .components()
                .iter()
                .map(|(r, c)| ((r.area() * 100.0).round() as i64, *c))
                .collect();
            c.sort_unstable();
            c
        };
        assert_eq!(flags(&shape(&ELL)), [(1800, false)]);
        // Two squares side by side are one convex component in two pieces; at a corner, two.
        let mut side = square(0.0, 0.0);
        side.pieces.extend(square(1.0, 0.0).pieces);
        assert_eq!(flags(&side), [(200, true)]);
        let mut corner = square(0.0, 0.0);
        corner.pieces.extend(square(1.0, 1.0).pieces);
        assert_eq!(flags(&corner), [(100, true), (100, true)]);
        // An edge that is only partly shared connects too.
        let mut offset = square(0.0, 0.0);
        offset.pieces.extend(square(1.0, 0.5).pieces);
        assert_eq!(flags(&offset), [(200, false)]);
        let ring =
            shape(&[(0.0, 0.0), (3.0, 0.0), (3.0, 3.0), (0.0, 3.0)]).subtract(&square(1.0, 1.0));
        assert_eq!(flags(&ring), [(800, false)], "a hole is not convex");
    }
}

/// The piece rule of 6.3, built from `clip` and `components` "and nothing else".
fn pieces_of_6_3(outline: &[(f64, f64)]) -> Vec<Region2> {
    let n = outline.len();
    let p = |i: usize| V2::new(outline[i % n].0, outline[i % n].1);
    let reflex: Vec<usize> = (0..n)
        .filter(|i| (p(i + n) - p(i + n - 1)).cross(p(i + 1) - p(i + n)) < -1e-9)
        .collect();
    let mut found: Vec<Region2> = Vec::new();
    for choice in 0..3usize.pow(reflex.len() as u32) {
        let mut r = region(outline);
        for (k, i) in reflex.iter().enumerate() {
            match choice / 3usize.pow(k as u32) % 3 {
                0 => {}
                1 => r = r.clip(p(i + n - 1), p(i + n)),
                _ => r = r.clip(p(i + n), p(i + 1)),
            }
        }
        found.extend(
            r.components()
                .into_iter()
                .filter(|(_, convex)| *convex)
                .map(|(r, _)| r),
        );
    }
    // Discard a component contained in another; of two that are the same, the later.
    let within = |a: &Region2, b: &Region2| a.subtract(b).area() < 1e-4;
    (0..found.len())
        .filter(|&i| {
            (0..found.len()).all(|j| {
                i == j || !within(&found[i], &found[j]) || (within(&found[j], &found[i]) && i < j)
            })
        })
        .map(|i| found[i].clone())
        .collect()
}

#[test]
fn the_pieces_of_a_roof_are_the_largest_rectangles_of_its_outline() {
    let tee = [
        (0.0, 0.0),
        (9.0, 0.0),
        (9.0, 3.0),
        (6.0, 3.0),
        (6.0, 7.0),
        (3.0, 7.0),
        (3.0, 3.0),
        (0.0, 3.0),
    ];
    let you = [
        (0.0, 0.0),
        (9.0, 0.0),
        (9.0, 6.0),
        (7.0, 6.0),
        (7.0, 2.0),
        (2.0, 2.0),
        (2.0, 5.0),
        (0.0, 5.0),
    ];
    let pentagon = [(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (5.0, 3.0), (0.0, 6.0)];
    // Line (8,6)-(5,3) meets y = 0 at x = 2; line (5,3)-(0,6) meets x = 8 at y = 1.2.
    let cases: [(&str, &[(f64, f64)], &[f64]); 4] = [
        ("L", &ELL, &[10.0, 12.0]),
        ("T", &tee, &[21.0, 27.0]),
        ("U", &you, &[10.0, 12.0, 18.0]),
        ("the concave pentagon", &pentagon, &[18.0, 28.8]),
    ];
    for f in turns() {
        for (what, outline, areas) in &cases {
            let pieces = pieces_of_6_3(&placed(&f, outline));
            let mut got: Vec<f64> = pieces.iter().map(Region2::area).collect();
            got.sort_by(f64::total_cmp);
            assert_eq!(got.len(), areas.len(), "{what}: {got:?}");
            for (g, a) in got.iter().zip(*areas) {
                assert!((g - a).abs() < 1e-3, "{what}: {got:?} and not {areas:?}");
            }
        }
    }
}

/// A region from lattice points.
fn lattice(pieces: &[&[[i64; 2]]]) -> Region2 {
    Region2 {
        pieces: pieces.iter().map(|p| p.to_vec()).collect(),
    }
}

#[test]
fn an_edge_a_few_steps_long_does_not_say_where_the_region_ends() {
    // 4 m by 1 m, with a point 31 steps from a corner and one step inside the edge. The line from there to the corner falls
    // by one in 31: at the other end of the edge it is 129 mm below the top.
    const M: i64 = 1 << 20;
    let bar: &[[i64; 2]] = &[[0, 0], [4 * M, 0], [4 * M, M], [31, M - 1], [0, M]];
    let bar = lattice(&[bar]);
    let hole = rect(1.0, -1.0, 2.0, 2.0);
    assert_area(&bar.subtract(&hole), 3.0, "subtract");
    assert_area(&bar.intersect(&hole), 1.0, "intersect");
    assert_area(&bar.union(&hole), 6.0, "union");
    assert_area(&hole.subtract(&bar), 2.0, "from the other");
}

#[test]
fn a_film_cut_at_its_tip_is_no_turned_face() {
    // Two sides of walls in one line to within a few steps: what is left between them is a wedge 4 steps wide, and a cut
    // at 3 degrees through its tip crosses its two sides in the wrong order once the points are on the lattice.
    let strip = lattice(&[&[[1200040, 2139550], [69438, 6178600], [-233490, 6093804], [897112, 2054754]]]);
    let there = lattice(&[
        &[[1151568, 2312716], [1198897, 2143635], [1215213, 2095509], [4399521, 4621899], [4269176, 4786188]],
        &[[69438, 6178600], [-233490, 6093804], [898255, 2050669], [1198897, 2143635]],
        &[[2246321, -1925575], [2544238, -1824572], [1198897, 2143635], [898255, 2050669]],
    ]);
    // The strip is that of a wall that goes on a little further, so nothing of it is left.
    assert!(strip.subtract(&there).area() < 1e-4);
}

/// Bars from about one point, many of them in one line to within a millionth of a radian, joined and cut in turn: every
/// piece an operation returns can be taken by the next.
#[test]
fn a_chain_of_operations_on_bars_keeps_its_areas() {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut unit = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1u64 << 53) as f64
    };
    // Rounding and the sliver rule take up to a strip of the least feature along the bars.
    let room = 2.0e-2;
    for case in 0..400 {
        let base = unit() * 6.28;
        let mut all = Region2::default();
        for i in 0..3 + case % 6 {
            let turn = [base, base + (unit() - 0.5) * 2e-6, base + 1.0, unit() * 6.28][(unit() * 4.0) as usize];
            let along = V2::new(turn.cos(), turn.sin());
            let side = along.perp() * [0.05, 0.075, 0.1, 0.15][(unit() * 4.0) as usize];
            let from = V2::new(1.0, 2.0) + along * (unit() * 0.6 - 0.3);
            let to = from + along * (1.0 + 4.0 * unit());
            let ring = [from - side, to - side, to + side, from + side];
            let bar = lattice(&[&ring.map(|p| [p.x, p.y].map(orbit_core::to_lattice))]);
            let (sum, less, both) = (all.union(&bar), all.subtract(&bar), all.intersect(&bar));
            assert!((less.area() + both.area() - all.area()).abs() < room, "case {case}");
            assert!((sum.area() - less.area() - bar.area()).abs() < room, "case {case}");
            all = if i % 3 == 2 { less } else { sum };
        }
    }
}

fn polygon() -> impl Strategy<Value = Path2> {
    let spoke = (0.6..3.0f64, 0.0..0.5f64);
    (
        proptest::collection::vec(spoke, 3..9),
        -1.0..1.0f64,
        -1.0..1.0f64,
    )
        .prop_map(|(spokes, x, y)| {
            let n = spokes.len() as f64;
            let at = |(i, (r, a)): (usize, &(f64, f64))| {
                let a = std::f64::consts::TAU * (i as f64 + a) / n;
                (x + r * a.cos(), y + r * a.sin())
            };
            path(&spokes.iter().enumerate().map(at).collect::<Vec<_>>())
        })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 200, failure_persistence: None, ..ProptestConfig::default() })]

    /// The 2D form of the volume identities of section 14, and an outline that gives the same region.
    #[test]
    fn areas_add_up((p, q) in (polygon(), polygon())) {
        let (Ok(a), Ok(b)) = (Region2::from_path(&p), Region2::from_path(&q)) else {
            return Ok(());
        };
        let room = 2.0 * MIN_FEATURE * 1.0 + 1e-3;
        let (both, less, all) = (a.intersect(&b).area(), a.subtract(&b).area(), a.union(&b).area());
        prop_assert!((a.area() - both - less).abs() < room, "{} {both} {less}", a.area());
        prop_assert!((all - b.area() - less).abs() < room);
        let again: f64 = a.union(&b).outline().iter().map(|o| {
            let ring = |r: &[V2]| (0..r.len()).map(|i| r[i].cross(r[(i + 1) % r.len()])).sum::<f64>() / 2.0;
            ring(&o.pts) + o.holes.iter().map(|h| ring(h)).sum::<f64>()
        }).sum();
        prop_assert!((again - all).abs() < 1e-3, "{again} {all}");
    }

    /// The components of a region are the region.
    #[test]
    fn components_add_up((p, q) in (polygon(), polygon())) {
        let (Ok(a), Ok(b)) = (Region2::from_path(&p), Region2::from_path(&q)) else {
            return Ok(());
        };
        let r = a.subtract(&b);
        let parts = r.components();
        let sum: f64 = parts.iter().map(|(r, _)| r.area()).sum();
        prop_assert!((sum - r.area()).abs() < 1e-9);
        prop_assert_eq!(parts.iter().map(|(r, _)| r.pieces.len()).sum::<usize>(), r.pieces.len());
    }
}
