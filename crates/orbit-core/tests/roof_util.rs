//! What the roof tests share: outlines, oracles written without the code under test, and measures of a part.
#![allow(dead_code)]

use std::sync::Arc;

use orbit_core::kinds::roof::part::{shell_at, RoofError};
use orbit_core::kinds::roof::pieces::{roof_parts, Piece};
use orbit_core::kinds::roof::shapes::{OutlineEdge, Pitch, RoofShape, RoofSpec};
use orbit_core::kinds::{EdgeKind, RoofEdge, RoofPart};
use orbit_core::{InstId, V2};

pub fn v(x: f64, y: f64) -> V2 {
    V2::new(x, y)
}

#[track_caller]
pub fn close(got: f64, want: f64) {
    within(got, want, 1e-9);
}

#[track_caller]
pub fn within(got: f64, want: f64, tol: f64) {
    assert!((got - want).abs() <= tol, "got {got}, want {want}");
}

/// An unlabelled outline with one plate.
pub fn outline(points: &[(f64, f64)], plate: f64) -> Vec<OutlineEdge> {
    points
        .iter()
        .map(|p| OutlineEdge::new(None, v(p.0, p.1), plate))
        .collect()
}

pub fn labelled(points: &[(f64, f64)], labels: &[&str], plate: f64) -> Vec<OutlineEdge> {
    assert_eq!(points.len(), labels.len());
    let mut out = outline(points, plate);
    for (e, l) in out.iter_mut().zip(labels) {
        e.label = Some(Arc::from(*l));
    }
    out
}

/// `rect(w, d)`: its edges are south, east, north, west.
pub fn rect(w: f64, d: f64, plate: f64) -> Vec<OutlineEdge> {
    labelled(
        &[(0.0, 0.0), (w, 0.0), (w, d), (0.0, d)],
        &["south", "east", "north", "west"],
        plate,
    )
}

/// The outline of cases 6 and 7.
pub const L: [(f64, f64); 6] = [
    (0.0, 0.0),
    (12.0, 0.0),
    (12.0, 5.0),
    (4.0, 5.0),
    (4.0, 10.0),
    (0.0, 10.0),
];
/// The outline of case 17.
pub const PENTAGON: [(f64, f64); 5] = [(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (5.0, 3.0), (0.0, 6.0)];

/// The rectilinear outlines section 6.3 says the piece rule was checked on.
pub fn rectilinear() -> Vec<(&'static str, Vec<(f64, f64)>)> {
    let o = |p: &[(i32, i32)]| p.iter().map(|(x, y)| (*x as f64, *y as f64)).collect();
    vec![
        ("L", L.to_vec()),
        (
            "T",
            o(&[
                (4, 0),
                (8, 0),
                (8, 5),
                (12, 5),
                (12, 9),
                (0, 9),
                (0, 5),
                (4, 5),
            ]),
        ),
        (
            "U",
            o(&[
                (0, 0),
                (14, 0),
                (14, 9),
                (10, 9),
                (10, 5),
                (3, 5),
                (3, 8),
                (0, 8),
            ]),
        ),
        (
            "Z",
            o(&[
                (0, 0),
                (8, 0),
                (8, 4),
                (13, 4),
                (13, 9),
                (5, 9),
                (5, 4),
                (0, 4),
            ]),
        ),
        (
            "H",
            o(&[
                (0, 0),
                (4, 0),
                (4, 4),
                (9, 4),
                (9, 0),
                (12, 0),
                (12, 11),
                (9, 11),
                (9, 7),
                (4, 7),
                (4, 11),
                (0, 11),
            ]),
        ),
        (
            "plus",
            o(&[
                (4, 0),
                (8, 0),
                (8, 4),
                (12, 4),
                (12, 7),
                (8, 7),
                (8, 11),
                (4, 11),
                (4, 7),
                (0, 7),
                (0, 4),
                (4, 4),
            ]),
        ),
        (
            "notched",
            o(&[
                (0, 0),
                (12, 0),
                (12, 8),
                (7, 8),
                (7, 6),
                (5, 6),
                (5, 8),
                (0, 8),
            ]),
        ),
        (
            "stepped",
            o(&[
                (0, 0),
                (12, 0),
                (12, 3),
                (9, 3),
                (9, 5),
                (6, 5),
                (6, 7),
                (3, 7),
                (3, 9),
                (0, 9),
            ]),
        ),
    ]
}

pub fn spec(shape: RoofShape, pitch: f64) -> RoofSpec {
    RoofSpec {
        pitch: Some(Pitch::Slope(pitch)),
        ..RoofSpec::new(shape)
    }
}

pub fn build(outline: &[OutlineEdge], spec: &RoofSpec) -> Result<Vec<Piece>, RoofError> {
    roof_parts(InstId(7), outline, spec)
}

/// The parts of a roof that is expected to be one.
#[track_caller]
pub fn parts(outline: &[OutlineEdge], spec: &RoofSpec) -> Vec<RoofPart> {
    match build(outline, spec) {
        Ok(p) => p.into_iter().map(|p| p.part).collect(),
        Err(e) => panic!("{e}"),
    }
}

/// The only part of a roof that is expected to have one.
#[track_caller]
pub fn part(outline: &[OutlineEdge], spec: &RoofSpec) -> RoofPart {
    let mut all = parts(outline, spec);
    assert_eq!(all.len(), 1);
    all.remove(0)
}

#[track_caller]
pub fn under(parts: &[RoofPart], x: f64, y: f64) -> f64 {
    shell_at(parts, v(x, y))
        .expect("the point is under the roof")
        .0
}

#[track_caller]
pub fn top(parts: &[RoofPart], x: f64, y: f64) -> f64 {
    shell_at(parts, v(x, y))
        .expect("the point is under the roof")
        .1
}

pub fn pairs<T>(items: &[T]) -> impl Iterator<Item = (&T, &T)> {
    items.iter().zip(items.iter().cycle().skip(1))
}

pub fn area(poly: &[V2]) -> f64 {
    pairs(poly).map(|(a, b)| a.x * b.y - a.y * b.x).sum::<f64>() / 2.0
}

pub fn perimeter(poly: &[V2]) -> f64 {
    pairs(poly).map(|(a, b)| (*b - *a).length()).sum()
}

/// The integral over a convex polygon of a function that is affine on it.
pub fn integral(poly: &[V2], f: impl Fn(V2) -> f64) -> f64 {
    (1..poly.len() - 1)
        .map(|i| {
            let t = [poly[0], poly[i], poly[i + 1]];
            area(&t) * (f(t[0]) + f(t[1]) + f(t[2])) / 3.0
        })
        .sum()
}

/// The convex pieces of the extended footprint of a part with a convex footprint. They do not overlap.
pub fn extended(p: &RoofPart) -> Vec<Vec<V2>> {
    std::iter::once(&p.footprint)
        .chain(p.beyond())
        .cloned()
        .collect()
}

/// The volume between the top and the underside, by exact integration over the regions of their planes.
pub fn volume(p: &RoofPart) -> f64 {
    let s = p.surfaces();
    extended(p)
        .iter()
        .map(|poly| {
            let top: f64 = s
                .top_regions(poly)
                .iter()
                .map(|(i, r)| integral(r, |q| s.slopes[*i].top(q)))
                .sum();
            let under: f64 = s
                .under_regions(poly)
                .iter()
                .map(|(i, r)| integral(r, |q| s.slopes[*i].under(q)))
                .sum();
            top - under
        })
        .sum()
}

pub fn to_segment(q: V2, a: V2, b: V2) -> f64 {
    let ab = b - a;
    let t = ((q - a).dot(ab) / ab.dot(ab)).clamp(0.0, 1.0);
    (q - (a + ab * t)).length()
}

/// Inside a simple polygon by its winding number.
pub fn in_polygon(poly: &[V2], q: V2) -> bool {
    let turn: f64 = pairs(poly)
        .map(|(a, b)| {
            let (p, r) = (*a - q, *b - q);
            p.cross(r).atan2(p.dot(r))
        })
        .sum();
    turn.abs() > std::f64::consts::PI
}

pub fn to_boundary(poly: &[V2], q: V2) -> f64 {
    pairs(poly)
        .map(|(a, b)| to_segment(q, *a, *b))
        .fold(f64::INFINITY, f64::min)
}

pub fn points(outline: &[OutlineEdge]) -> Vec<V2> {
    outline.iter().map(|e| e.at).collect()
}

/// Points spread evenly over the bounding box of an outline grown by `beyond`, off every round coordinate.
pub fn samples(poly: &[V2], beyond: f64, n: usize) -> Vec<V2> {
    let r = orbit_core::Rect2::from_points(poly.iter().copied());
    let (lo, size) = (
        r.min - v(beyond, beyond),
        r.size() + v(beyond, beyond) * 2.0,
    );
    let at = |i: usize| (i as f64 + 0.4871) / n as f64;
    (0..n * n)
        .map(|k| lo + v(size.x * at(k % n), size.y * at(k / n)))
        .collect()
}

/// Whether two polygons have the same corners, wherever each starts.
pub fn same_polygon(a: &[V2], b: &[V2], tol: f64) -> bool {
    a.len() == b.len()
        && (0..b.len()).any(|k| {
            a.iter()
                .zip(b.iter().cycle().skip(k))
                .all(|(p, q)| (*p - *q).length() <= tol)
        })
}

#[track_caller]
pub fn has_polygon(all: &[Vec<V2>], want: &[(f64, f64)]) {
    let want: Vec<V2> = want.iter().map(|p| v(p.0, p.1)).collect();
    assert!(
        all.iter().any(|p| same_polygon(p, &want, 1e-9)),
        "no {want:?} in {all:?}"
    );
}

/// The edges of one kind as (label, start, end).
pub fn edges_of(p: &RoofPart, kind: EdgeKind) -> Vec<(String, V2, V2)> {
    p.edges
        .iter()
        .filter(|e| e.kind == kind)
        .map(|e| (e.label.as_deref().unwrap_or("").to_string(), e.a, e.b))
        .collect()
}

#[track_caller]
pub fn edge<'a>(p: &'a RoofPart, label: &str) -> &'a RoofEdge {
    p.edges
        .iter()
        .find(|e| e.label.as_deref() == Some(label))
        .expect("an edge of that label")
}

/// Neither surface of the roof has a vertical step anywhere inside the outline: over 1 mm no height changes by more than
/// the steepest plane allows.
#[track_caller]
pub fn no_step(parts: &[RoofPart], outline: &[V2], steepest: f64) {
    let step = 0.001;
    for q in samples(outline, 0.0, 60) {
        for d in [v(step, 0.0), v(0.0, step)] {
            if in_polygon(outline, q)
                && in_polygon(outline, q + d)
                && to_boundary(outline, q) > 2.0 * step
            {
                let (a, b) = (shell_at(parts, q).unwrap(), shell_at(parts, q + d).unwrap());
                let most = steepest * step + 1e-9;
                assert!(
                    (a.0 - b.0).abs() <= most && (a.1 - b.1).abs() <= most,
                    "a step at {q:?}"
                );
            }
        }
    }
}

/// Every rectangle inside a rectilinear outline that lies in no larger one, by trying them all on the grid of the
/// outline's coordinates.
pub fn maximal_rectangles(poly: &[V2]) -> Vec<[f64; 4]> {
    let axis = |f: fn(&V2) -> f64| {
        let mut c: Vec<f64> = poly.iter().map(f).collect();
        c.sort_by(f64::total_cmp);
        c.dedup();
        c
    };
    let (xs, ys) = (axis(|p| p.x), axis(|p| p.y));
    let full = |x0: usize, x1: usize, y0: usize, y1: usize| {
        (x0..x1).all(|i| {
            (y0..y1).all(|j| {
                in_polygon(
                    poly,
                    v((xs[i] + xs[i + 1]) / 2.0, (ys[j] + ys[j + 1]) / 2.0),
                )
            })
        })
    };
    let mut all = Vec::new();
    for x0 in 0..xs.len() {
        for x1 in x0 + 1..xs.len() {
            for y0 in 0..ys.len() {
                for y1 in y0 + 1..ys.len() {
                    if full(x0, x1, y0, y1) {
                        all.push([xs[x0], ys[y0], xs[x1], ys[y1]]);
                    }
                }
            }
        }
    }
    let within =
        |a: &[f64; 4], b: &[f64; 4]| a[0] >= b[0] && a[1] >= b[1] && a[2] <= b[2] && a[3] <= b[3];
    all.iter()
        .filter(|a| !all.iter().any(|b| b != *a && within(a, b)))
        .copied()
        .collect()
}

/// The greatest distance from a point inside to the outline, measured in the maximum norm.
pub fn max_norm(poly: &[V2], q: V2) -> f64 {
    pairs(poly)
        .map(|(a, b)| {
            let gap = |q: f64, a: f64, b: f64| (a.min(b) - q).max(q - a.max(b)).max(0.0);
            gap(q.x, a.x, b.x).max(gap(q.y, a.y, b.y))
        })
        .fold(f64::INFINITY, f64::min)
}

#[track_caller]
pub fn pieces_are_the_maximal_rectangles(name: &str, outline: &[OutlineEdge]) {
    let poly = points(outline);
    let want = maximal_rectangles(&poly);
    let got: Vec<Vec<V2>> = parts(outline, &spec(RoofShape::Hip, 0.75))
        .into_iter()
        .map(|p| p.footprint)
        .collect();
    assert_eq!(got.len(), want.len(), "{name}: {got:?} against {want:?}");
    for [x0, y0, x1, y1] in want {
        has_polygon(&got, &[(x0, y0), (x1, y0), (x1, y1), (x0, y1)]);
    }
}

#[test]
fn the_oracles_measure_what_they_say() {
    let sq = [v(0.0, 0.0), v(2.0, 0.0), v(2.0, 2.0), v(0.0, 2.0)];
    assert_eq!((area(&sq), perimeter(&sq)), (4.0, 8.0));
    close(integral(&sq, |q| q.x), 4.0);
    assert!(in_polygon(&sq, v(1.0, 1.0)) && !in_polygon(&sq, v(3.0, 1.0)));
    assert_eq!(to_boundary(&sq, v(0.5, 1.0)), 0.5);
    assert!(same_polygon(&sq, &[sq[2], sq[3], sq[0], sq[1]], 0.0));
    assert!(!same_polygon(&sq, &[sq[3], sq[2], sq[1], sq[0]], 0.0));
    let l: Vec<V2> = L.iter().map(|p| v(p.0, p.1)).collect();
    assert!(in_polygon(&l, v(1.0, 9.0)) && !in_polygon(&l, v(5.0, 9.0)));
}
