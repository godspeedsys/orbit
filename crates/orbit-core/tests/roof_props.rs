//! The property tests of 6.11 case 15, and the piece rule on random rectilinear outlines.

#[path = "roof_util.rs"]
mod roof_util;
use roof_util::*;

use proptest::prelude::*;
use proptest::sample::Index;

use orbit_core::diag::codes;
use orbit_core::kinds::roof::part::steepness;
use orbit_core::kinds::roof::pieces::MAX_REFLEX;
use orbit_core::kinds::roof::shapes::{OutlineEdge, RoofShape};
use orbit_core::V2;

/// A convex outline: points on an ellipse at angles at least 10 degrees apart, turned and moved.
fn convex() -> impl Strategy<Value = Vec<V2>> {
    (
        prop::collection::vec(10.0f64..100.0, 3..9),
        (4.0f64..15.0, 4.0f64..15.0),
        0.0f64..360.0,
        (-500.0f64..500.0, -500.0f64..500.0),
    )
        .prop_map(|(gaps, (rx, ry), turn, (x, y))| {
            let whole: f64 = gaps.iter().sum();
            let (sin, cos) = turn.to_radians().sin_cos();
            let mut angle = 0.0;
            gaps.iter()
                .map(|g| {
                    angle += g / whole * std::f64::consts::TAU;
                    let (px, py) = (rx * angle.cos(), ry * angle.sin());
                    v(x + px * cos - py * sin, y + px * sin + py * cos)
                })
                .collect()
        })
}

fn per_edge() -> impl Strategy<Value = Vec<(f64, f64, f64)>> {
    let overhang = prop_oneof![1 => Just(0.0), 4 => 0.05f64..1.2];
    prop::collection::vec((0.1f64..2.5, 2.0f64..5.0, overhang), 9)
}

fn dressed(poly: &[V2], edges: &[(f64, f64, f64)]) -> Vec<OutlineEdge> {
    poly.iter()
        .zip(edges)
        .map(|(p, (pitch, plate, overhang))| {
            let mut e = OutlineEdge::new(None, *p, *plate);
            e.set.pitch = Some(*pitch);
            e.set.overhang = Some(*overhang);
            e
        })
        .collect()
}

/// Whether a point is in the extended footprint of a convex outline, from the words of 6.1: in the footprint, in front of
/// an edge and within its overhang, or between the normals of a corner and within both. `slack` moves every bound.
fn in_extended(poly: &[V2], overhangs: &[f64], q: V2, slack: f64) -> bool {
    let n = poly.len();
    let edge = |i: usize| {
        let (a, b) = (poly[i % n], poly[(i + 1) % n]);
        let d = (b - a) / (b - a).length();
        // out from the edge; along it past each end; its overhang
        let (out, over) = (-d.cross(q - a), overhangs[i % n]);
        (out, d.dot(q - a), d.dot(b - q), over)
    };
    let inside = (0..n).all(|i| edge(i).0 <= slack);
    let strip = (0..n).any(|i| {
        let (out, from, to, over) = edge(i);
        over > 0.0 && out >= -slack && out <= over + slack && from >= -slack && to >= -slack
    });
    let corner = (0..n).any(|i| {
        let ((oa, _, past, a), (ob, before, _, b)) = (edge(i), edge(i + 1));
        past <= slack
            && before <= slack
            && oa <= a + slack
            && ob <= b + slack
            && (a > 0.0 || b > 0.0)
    });
    inside || strip || corner
}

/// `u` and `t` from the formulas of 6.1.
fn envelope(poly: &[V2], edges: &[(f64, f64, f64)], q: V2, thickness: f64) -> (f64, f64) {
    pairs(poly)
        .zip(edges)
        .fold((f64::INFINITY, f64::INFINITY), |z, ((a, b), (s, p, _))| {
            let d = (*b - *a).cross(q - *a) / (*b - *a).length();
            let u = p + s * d;
            (z.0.min(u), z.1.min(u + thickness * (1.0 + s * s).sqrt()))
        })
}

/// The number of right turns.
fn reflex(poly: &[V2]) -> usize {
    let n = poly.len();
    (0..n)
        .filter(|i| {
            let (a, b, c) = (poly[*i], poly[(i + 1) % n], poly[(i + 2) % n]);
            (b - a).cross(c - b) < 0.0
        })
        .count()
}

/// A simple polygon through the points, by turning round the stretch between two crossing edges until none cross.
fn untangled(mut p: Vec<V2>) -> Option<Vec<V2>> {
    let n = p.len();
    for _ in 0..2000 {
        let crossing = (0..n)
            .flat_map(|i| (i + 2..n).map(move |j| (i, j)))
            .find(|(i, j)| {
                let (a, b, c, d) = (p[*i], p[i + 1], p[*j], p[(j + 1) % n]);
                (j + 1) % n != *i
                    && ((b - a).cross(c - a) > 0.0) != ((b - a).cross(d - a) > 0.0)
                    && ((d - c).cross(a - c) > 0.0) != ((d - c).cross(b - c) > 0.0)
            });
        match crossing {
            Some((i, j)) => p[i + 1..=j].reverse(),
            None => {
                if area(&p) < 0.0 {
                    p.reverse();
                }
                return Some(p);
            }
        }
    }
    None
}

/// A rectilinear outline with at most eight inside corners: up to five columns side by side, each reaching from its own
/// bottom to its own top. Neighbours of one height leave a vertex in the middle of a straight side.
fn columns() -> impl Strategy<Value = Vec<V2>> {
    prop::collection::vec((1u8..4, 0u8..4, 5u8..9), 2..6).prop_map(|cols| {
        let (mut below, mut above, mut x) = (Vec::new(), Vec::new(), 0.0);
        for (width, lo, hi) in cols {
            let next = x + width as f64;
            for (chain, y) in [(&mut below, lo as f64), (&mut above, hi as f64)] {
                if chain.last() != Some(&v(x, y)) {
                    chain.push(v(x, y));
                }
                chain.push(v(next, y));
            }
            x = next;
        }
        below.extend(above.into_iter().rev());
        below
    })
}

/// Simple outlines of two sorts: random points untangled, and stars, which have many reflex vertices.
fn simple() -> impl Strategy<Value = Vec<V2>> {
    let tangle = prop::collection::vec((0.0f64..20.0, 0.0f64..20.0), 4..15)
        .prop_filter_map("still crossing", |p| {
            untangled(p.iter().map(|p| v(p.0, p.1)).collect())
        });
    let star = prop::collection::vec((3.0f64..20.0, 0.1f64..0.9), 6..19).prop_map(|p| {
        let n = p.len() as f64;
        p.iter()
            .enumerate()
            .map(|(i, (r, jitter))| {
                let (sin, cos) = ((i as f64 + jitter) / n * std::f64::consts::TAU).sin_cos();
                v(r * cos, r * sin)
            })
            .collect()
    });
    prop_oneof![tangle, star]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn roof_6_11_case_15_surfaces_of_random_convex_parts(poly in convex(), edges in per_edge(), thickness in 0.05f64..0.5) {
        let mut s = spec(RoofShape::Hip, 0.5);
        s.thickness = thickness;
        let p = part(&dressed(&poly, &edges), &s);
        prop_assert!(same_polygon(&p.footprint, &poly, 0.0));
        let surfaces = p.surfaces();
        let overhangs: Vec<f64> = edges.iter().map(|e| e.2).collect();
        for q in samples(&poly, 1.5, 24) {
            let (u, t) = envelope(&poly, &edges, q, thickness);
            prop_assert!((surfaces.under(q) - u).abs() < 1e-8);
            prop_assert!((surfaces.top(q) - t).abs() < 1e-8);
            if in_extended(&poly, &overhangs, q, -1e-4) {
                prop_assert!(p.covers(q), "{q:?} is not covered");
            }
            if !in_extended(&poly, &overhangs, q, 1e-4) {
                prop_assert!(!p.covers(q), "{q:?} is covered");
            }
        }
        // The regions of the planes divide every piece of the extended footprint.
        for piece in extended(&p) {
            for regions in [surfaces.under_regions(&piece), surfaces.top_regions(&piece)] {
                let sum: f64 = regions.iter().map(|(_, r)| area(r)).sum();
                prop_assert!((sum - area(&piece)).abs() < 1e-7 * (1.0 + area(&piece)));
            }
        }
    }

    #[test]
    fn roof_6_11_case_15_volume_of_random_hips_of_one_pitch(
        poly in convex(),
        edges in per_edge(),
        pitch in 0.1f64..2.5,
        same in prop::option::of(0.05f64..1.0),
    ) {
        let edges: Vec<_> = edges.iter().map(|e| (pitch, e.1, same.unwrap_or(e.2))).collect();
        let p = part(&dressed(&poly, &edges), &spec(RoofShape::Hip, 0.5));
        let plan: f64 = extended(&p).iter().map(|r| area(r)).sum();
        let want = plan * 0.25 * steepness(pitch);
        prop_assert!((volume(&p) - want).abs() < 1e-6 * want, "{} against {want}", volume(&p));
        // With one overhang the plan is the outline moved out by it: A + o·L + o²·Σ tan(θ/2) over the turns θ.
        if let Some(o) = same {
            let n = poly.len();
            let tan: f64 = (0..n)
                .map(|i| {
                    let (d, e) = (poly[(i + 1) % n] - poly[i], poly[(i + 2) % n] - poly[(i + 1) % n]);
                    (d.cross(e).atan2(d.dot(e)) / 2.0).tan()
                })
                .sum();
            let moved = area(&poly) + o * perimeter(&poly) + o * o * tan;
            prop_assert!((plan - moved).abs() < 1e-6 * moved, "{plan} against {moved}");
        }
    }

    #[test]
    fn roof_6_11_case_15_pieces_cover_random_simple_outlines(
        poly in simple(),
        weights in prop::collection::vec((any::<Index>(), any::<Index>()), 8),
    ) {
        let o: Vec<OutlineEdge> = poly.iter().map(|p| OutlineEdge::new(None, *p, 3.0)).collect();
        let pieces = match build(&o, &spec(RoofShape::Hip, 0.5)) {
            Ok(p) => p,
            Err(e) if e.code == codes::E_ROOF_COMPLEX => {
                prop_assert!(reflex(&poly) > MAX_REFLEX, "{e}");
                return Ok(());
            }
            Err(e) => {
                // Random points may lie on top of each other.
                prop_assert_eq!(e.code, codes::E_PATH);
                return Err(TestCaseError::reject("not an outline"));
            }
        };
        prop_assert!(reflex(&poly) <= MAX_REFLEX);
        let footprints: Vec<Vec<V2>> = pieces.iter().map(|p| p.part.footprint.clone()).collect();
        // Every sample point of the outline lies in a piece, and nothing outside it does. The vertices' neighbourhoods
        // are sampled too, where a rule about reflex vertices would fail.
        let mut sample = samples(&poly, 0.2, 40);
        for q in &poly {
            for k in 0..16 {
                let (sin, cos) = (k as f64 / 16.0 * std::f64::consts::TAU + 0.1).sin_cos();
                sample.push(*q + v(cos, sin) * 0.01);
            }
        }
        for (a, b) in &weights {
            sample.push((*a.get(&poly) + *b.get(&poly)) * 0.5);
        }
        for q in sample.into_iter().filter(|q| to_boundary(&poly, *q) > 1e-4) {
            let covered = footprints.iter().any(|f| in_polygon(f, q) || to_boundary(f, q) < 1e-6);
            prop_assert_eq!(covered, in_polygon(&poly, q), "{:?}", q);
        }
        for (i, f) in footprints.iter().enumerate() {
            prop_assert_eq!(reflex(f), 0, "a piece is not convex");
            for (j, g) in footprints.iter().enumerate() {
                let within = f.iter().all(|q| in_polygon(g, *q) || to_boundary(g, *q) < 1e-9);
                prop_assert!(i == j || !within, "a piece lies in another");
            }
        }
        // Every side bears its plane, and the outline's own edges are the eaves.
        let eaves: f64 = pieces
            .iter()
            .flat_map(|p| &p.part.edges)
            .map(|e| {
                assert!(e.bears_plane());
                (e.b - e.a).length()
            })
            .sum();
        prop_assert!(eaves >= perimeter(&poly) - 1e-6);
    }

    #[test]
    fn roof_6_3_pieces_of_random_rectilinear_outlines(poly in columns()) {
        let o: Vec<OutlineEdge> = poly.iter().map(|p| OutlineEdge::new(None, *p, 3.0)).collect();
        pieces_are_the_maximal_rectangles("columns", &o);
        let all = parts(&o, &spec(RoofShape::Hip, 0.5));
        for q in samples(&poly, 0.0, 30).into_iter().filter(|q| in_polygon(&poly, *q)) {
            prop_assert!((under(&all, q.x, q.y) - 3.0 - 0.5 * max_norm(&poly, q)).abs() < 1e-9);
        }
    }
}
