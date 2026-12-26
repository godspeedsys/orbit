//! Work package: Stair. The plan geometry the stair layout needs and the kernel does not give it in closed form:
//! distances along a line to a convex polygon, and the runs of a guard along some edges.
//!
//! Polygons are in the stair's own frame and counter-clockwise unless a function says otherwise.

use crate::kernel::Region2;
use crate::num::{to_lattice, Frame, Rect2, T_IN, V2};

/// A range along a line, low end first.
pub type Span = (f64, f64);

// ---- Between the own frame and the world ----

/// A plan point of the own frame, in the world. Stairs stand plumb, so the plan does not depend on the elevation.
pub fn to_world(frame: &Frame, p: V2) -> V2 {
    frame.point(p.with_z(0.0)).xy()
}

/// A plan point of the world, in the own frame.
pub fn to_own(frame: &Frame, p: V2) -> V2 {
    frame.local_point(p.with_z(frame.origin.z)).xy()
}

/// A counter-clockwise polygon of the own frame, in the world and counter-clockwise there too, mirrored or not.
pub fn polygon_to_world(frame: &Frame, polygon: &[V2]) -> Vec<V2> {
    turned(frame, polygon.iter().map(|p| to_world(frame, *p)).collect())
}

/// The inverse of [`polygon_to_world`].
pub fn polygon_to_own(frame: &Frame, polygon: &[V2]) -> Vec<V2> {
    turned(frame, polygon.iter().map(|p| to_own(frame, *p)).collect())
}

fn turned(frame: &Frame, mut polygon: Vec<V2>) -> Vec<V2> {
    if frame.is_reflection() {
        polygon.reverse();
    }
    polygon
}

/// The corners of a rectangle, from the low one.
pub fn corners(r: &Rect2) -> [V2; 4] {
    [
        r.min,
        V2::new(r.max.x, r.min.y),
        r.max,
        V2::new(r.min.x, r.max.y),
    ]
}

/// The area that two rectangles share.
pub fn common_area(a: &Rect2, b: &Rect2) -> f64 {
    let x = a.max.x.min(b.max.x) - a.min.x.max(b.min.x);
    let y = a.max.y.min(b.max.y) - a.min.y.max(b.min.y);
    x.max(0.0) * y.max(0.0)
}

/// The signed area: positive for a counter-clockwise polygon.
pub fn area(polygon: &[V2]) -> f64 {
    let next = polygon.iter().cycle().skip(1);
    polygon
        .iter()
        .zip(next)
        .map(|(a, b)| a.cross(*b))
        .sum::<f64>()
        / 2.0
}

// ---- The outline of a union of rectangles ----

/// The rectangle as a region of the kernel, on the lattice. It is not read as a path, which may not be thinner than the
/// smallest feature: the slot between the flights of a U may be.
pub(super) fn region(r: &Rect2) -> Region2 {
    let ring = corners(r).map(|p| [to_lattice(p.x), to_lattice(p.y)]);
    let [[x0, y0], _, [x1, y1], _] = ring;
    Region2 {
        pieces: if x0 < x1 && y0 < y1 {
            vec![ring.to_vec()]
        } else {
            Vec::new()
        },
    }
}

/// The outline of rectangles that together make one piece without holes, which is what the parts of a stair and of its
/// wells do. Coordinates that differ by less than `T_IN` are one line, and the corners are where those lines are, not at
/// the lattice points the kernel reckons with. Of several loops the largest is returned, from its first corner by x, y.
pub fn outline(rects: &[Rect2]) -> Vec<V2> {
    let xs = lines(rects.iter().flat_map(|r| [r.min.x, r.max.x]).collect());
    let ys = lines(rects.iter().flat_map(|r| [r.min.y, r.max.y]).collect());
    let on_line = |p: V2| V2::new(nearest(&xs, p.x), nearest(&ys, p.y));
    let whole = rects.iter().fold(Region2::default(), |all, r| {
        all.union(&region(&Rect2 {
            min: on_line(r.min),
            max: on_line(r.max),
        }))
    });
    let mut best = Vec::new();
    for path in whole.outline() {
        let ring: Vec<V2> = path.pts.into_iter().map(on_line).collect();
        if area(&ring) > area(&best) {
            best = ring;
        }
    }
    let order = |a: &V2, b: &V2| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y));
    let first = best.iter().enumerate().min_by(|a, b| order(a.1, b.1));
    let first = first.map_or(0, |(i, _)| i);
    best.rotate_left(first);
    best
}

fn nearest(lines: &[f64], x: f64) -> f64 {
    let off = |l: &f64| (l - x).abs();
    let near = lines.iter().min_by(|a, b| off(a).total_cmp(&off(b)));
    near.copied().unwrap_or(x)
}

fn lines(mut c: Vec<f64>) -> Vec<f64> {
    c.sort_by(f64::total_cmp);
    c.dedup_by(|b, a| *b - *a < T_IN);
    c
}

// ---- Along a line ----

/// The part of the line `a + dir·u` within `reach` of a convex polygon, given in either sense. The points that near a
/// convex set are a convex set, so it is one span.
pub fn within_reach(a: V2, dir: V2, polygon: &[V2], reach: f64) -> Option<Span> {
    let mut found: Option<Span> = None;
    let mut add = |s: Option<Span>| {
        if let Some((lo, hi)) = s {
            found = Some(found.map_or((lo, hi), |(l, h)| (l.min(lo), h.max(hi))));
        }
    };
    let sides = || polygon.iter().zip(polygon.iter().cycle().skip(1));
    let sense = if area(polygon) < 0.0 { -1.0 } else { 1.0 };
    // Inside the polygon.
    if polygon.len() > 2 {
        let halves = sides().map(|(p, q)| {
            let e = *q - *p;
            (sense * e.cross(a - *p), sense * e.cross(dir))
        });
        add(where_positive(halves));
    }
    for (p, q) in sides() {
        // Beside a side of it.
        if let Some(e) = (*q - *p).normalized() {
            let (along, away) = ((a - *p).dot(e), (a - *p).cross(e));
            let (d_along, d_away) = (dir.dot(e), dir.cross(e));
            add(where_positive([
                (along, d_along),
                ((*q - *p).length() - along, -d_along),
                (reach + away, d_away),
                (reach - away, -d_away),
            ]));
        }
        // Round a corner.
        let mid = (*p - a).dot(dir);
        let off = (*p - a).cross(dir);
        let half = reach * reach - off * off;
        if half >= 0.0 {
            add(Some((mid - half.sqrt(), mid + half.sqrt())));
        }
    }
    found
}

/// The part of the line `a + dir·u` beside a convex polygon, given in either sense: where some point of the polygon is
/// within `reach` of the line, measured square to it. It ends level with the polygon, not `reach` beyond it.
pub fn alongside(a: V2, dir: V2, polygon: &[V2], reach: f64) -> Option<Span> {
    // The part of the polygon within `reach` of the line is convex, and its ends are on the polygon's sides.
    let ends = polygon
        .iter()
        .zip(polygon.iter().cycle().skip(1))
        .filter_map(|(p, q)| {
            let (off, turn) = ((*p - a).cross(dir), (*q - *p).cross(dir));
            let rows = [
                (0.0, 1.0),
                (1.0, -1.0),
                (reach + off, turn),
                (reach - off, -turn),
            ];
            let (t0, t1) = where_positive(rows)?;
            let along = |t: f64| (*p + (*q - *p) * t - a).dot(dir);
            Some((along(t0).min(along(t1)), along(t0).max(along(t1))))
        });
    ends.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
}

/// Whether some point of a rectangle is within `reach` of a convex polygon, given in either sense.
pub fn comes_within(r: &Rect2, polygon: &[V2], reach: f64) -> bool {
    let c = corners(r);
    // Their nearest points are on the sides of the rectangle, or the polygon is inside it.
    let mut sides = c.iter().zip(c.iter().cycle().skip(1));
    let inside = polygon
        .first()
        .is_some_and(|p| (r.min.x..=r.max.x).contains(&p.x) && (r.min.y..=r.max.y).contains(&p.y));
    inside
        || sides.any(|(a, b)| {
            let Some(dir) = (*b - *a).normalized() else {
                return false;
            };
            within_reach(*a, dir, polygon, reach)
                .is_some_and(|(lo, hi)| lo <= (*b - *a).length() && hi >= 0.0)
        })
}

/// Where every `c + k·u` is at least 0.
fn where_positive(rows: impl IntoIterator<Item = (f64, f64)>) -> Option<Span> {
    let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
    for (c, k) in rows {
        if k.abs() < 1e-12 {
            if c < 0.0 {
                return None;
            }
        } else if k > 0.0 {
            lo = lo.max(-c / k);
        } else {
            hi = hi.min(-c / k);
        }
    }
    (lo <= hi && lo.is_finite() && hi.is_finite()).then_some((lo, hi))
}

/// What the cuts leave of a span, in order.
pub fn less(span: Span, cuts: &[Span]) -> Vec<Span> {
    let mut cuts = cuts.to_vec();
    cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut at, end) = span;
    let mut out = Vec::new();
    for (lo, hi) in cuts {
        if lo > at {
            out.push((at, lo.min(end)));
        }
        at = at.max(hi);
        if at >= end {
            return out;
        }
    }
    if at < end {
        out.push((at, end));
    }
    out
}

/// How much of a span the cuts cover.
pub fn covered(span: Span, cuts: &[Span]) -> f64 {
    let left: f64 = less(span, cuts).iter().map(|(a, b)| b - a).sum();
    (span.1 - span.0) - left
}

// ---- Guards ----

/// The centre line of a guard, and whether it closes on itself.
pub type GuardPath = (Vec<V2>, bool);

/// One edge that a guard follows, and what keeps the guard off parts of it.
#[derive(Clone, Debug, PartialEq)]
pub struct GuardedEdge {
    pub a: V2,
    pub b: V2,
    /// the unit normal toward the side the guard stands on
    pub to: V2,
    /// how far from the edge its centre line is
    pub off: f64,
    /// the spans of the edge, measured from `a`, where no guard stands
    pub cuts: Vec<Span>,
}

impl GuardedEdge {
    pub fn length(&self) -> f64 {
        (self.b - self.a).length()
    }

    pub fn dir(&self) -> V2 {
        (self.b - self.a).normalized().unwrap_or(V2::ZERO)
    }
}

/// The paths of a guard `width` wide along a chain of edges that meet at right angles, less the cuts. Two pieces that reach a corner meet there; one that reaches it alone stops level with the end
/// of its edge. A piece shorter than the guard is wide that no corner joins to others is left out: it could not hold a
/// post. Returns the paths, and the spans of each edge, by its index, that have a guard.
pub fn guard_paths(
    edges: &[GuardedEdge],
    closed: bool,
    width: f64,
) -> (Vec<GuardPath>, Vec<(usize, Span)>) {
    let n = edges.len();
    // How far the line of each edge runs past the edge's ends to meet the next one's.
    let next = |i: usize| match (i + 1 < n, closed) {
        (true, _) => Some(i + 1),
        (false, true) => Some(0),
        (false, false) => None,
    };
    let past_end = |i: usize| {
        let (e, f) = (edges.get(i)?, edges.get(next(i)?)?);
        Some(f.off * f.to.dot(e.dir()))
    };
    let past_start = |i: usize| {
        let before = if i > 0 { i - 1 } else { n.checked_sub(1)? };
        next(before).filter(|j| *j == i)?;
        let (e, f) = (edges.get(i)?, edges.get(before)?);
        Some(-f.off * f.to.dot(e.dir()))
    };
    let ends: Vec<(Option<f64>, Option<f64>, f64)> = (0..n)
        .map(|i| {
            let length = edges.get(i).map_or(0.0, GuardedEdge::length);
            (past_start(i), past_end(i), length)
        })
        .collect();

    // One piece of an edge's line, and whether it reaches each corner.
    #[derive(Clone, Copy)]
    struct Piece {
        edge: usize,
        span: Span,
        meets: (bool, bool),
    }
    let mut pieces: Vec<Piece> = Vec::new();
    for (i, (e, (before, after, length))) in edges.iter().zip(&ends).enumerate() {
        let full = (-before.unwrap_or(0.0), length + after.unwrap_or(0.0));
        for span in less(full, &e.cuts) {
            let meets = (
                before.is_some() && span.0 == full.0,
                after.is_some() && span.1 == full.1,
            );
            pieces.push(Piece {
                edge: i,
                span,
                meets,
            });
        }
    }
    loop {
        // Two pieces that turn inside a corner and do not meet must not cross either: the earlier one stops at the side
        // of the later.
        let starts: Vec<(usize, f64, bool)> = pieces
            .iter()
            .map(|p| (p.edge, p.span.0, p.meets.0))
            .collect();
        for p in &mut pieces {
            let (Some(j), Some((_, Some(after), length))) = (next(p.edge), ends.get(p.edge)) else {
                continue;
            };
            let side = length + after - width / 2.0;
            let corner = ends.get(j).and_then(|e| e.0).map_or(0.0, |before| -before);
            let taken = starts.iter().any(|(edge, from, meets)| {
                *edge == j && *from < corner + width / 2.0 && !(*meets && p.meets.1)
            });
            if *after < 0.0 && taken && p.span.1 > side {
                p.span.1 = side;
                p.meets.1 = false;
            }
        }
        // A corner joins two pieces only when both reach it.
        let reached: Vec<(usize, bool, bool)> = pieces
            .iter()
            .map(|p| (p.edge, p.meets.0, p.meets.1))
            .collect();
        for p in &mut pieces {
            let Some(e) = edges.get(p.edge) else { continue };
            let length = e.length();
            // Where the lines would have met before the edge ends, the piece goes on to that end or to the next cut.
            let after_it = e.cuts.iter().map(|c| c.0).filter(|c| *c >= p.span.1);
            let before_it = e.cuts.iter().map(|c| c.1).filter(|c| *c <= p.span.0);
            let follows = |a: usize, b: usize| next(a) == Some(b);
            if p.meets.0 && !reached.iter().any(|r| r.2 && follows(r.0, p.edge)) {
                p.meets.0 = false;
                p.span.0 = before_it.fold(0.0, f64::max);
            }
            if p.meets.1 && !reached.iter().any(|r| r.1 && follows(p.edge, r.0)) {
                p.meets.1 = false;
                p.span.1 = after_it.fold(length, f64::min);
            }
        }
        let kept = pieces.len();
        pieces.retain(|p| p.span.1 - p.span.0 >= width || p.meets == (true, true));
        if pieces.len() == kept {
            break;
        }
    }
    // A corner where two pieces meet is guarded whichever side of the edge's end they meet on.
    let built = pieces.iter().map(|p| {
        let length = edges.get(p.edge).map_or(0.0, GuardedEdge::length);
        let lo = if p.meets.0 { 0.0 } else { p.span.0 };
        let hi = if p.meets.1 { length } else { p.span.1 };
        (p.edge, (lo, hi))
    });
    let built = built.collect();

    // Strung together, from the piece that has nothing before it.
    let first = pieces.iter().position(|p| !p.meets.0);
    let whole = first.is_none() && !pieces.is_empty();
    pieces.rotate_left(first.unwrap_or(0));
    let mut paths: Vec<GuardPath> = Vec::new();
    for p in &pieces {
        let Some(e) = edges.get(p.edge) else { continue };
        let at = |u: f64| e.a + e.dir() * u + e.to * e.off;
        match paths.last_mut() {
            Some((path, _)) if p.meets.0 => path.push(at(p.span.1)),
            _ => paths.push((vec![at(p.span.0), at(p.span.1)], whole)),
        }
    }
    if whole {
        for (path, _) in &mut paths {
            // The last corner is the first one again.
            path.pop();
        }
    }
    (paths, built)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Rect2 {
        Rect2 {
            min: V2::new(x0, y0),
            max: V2::new(x1, y1),
        }
    }

    fn pts(p: &[(f64, f64)]) -> Vec<V2> {
        p.iter().map(|(x, y)| V2::new(*x, *y)).collect()
    }

    /// Equal but for the last bits.
    #[track_caller]
    fn same(got: &[V2], want: &[(f64, f64)]) {
        let want = pts(want);
        assert_eq!(got.len(), want.len(), "{got:?}");
        for (p, q) in got.iter().zip(&want) {
            assert!((*p - *q).length() < 1e-12, "{got:?} is not {want:?}");
        }
    }

    /// The edges of a counter-clockwise polygon, guarded from outside.
    fn ring(polygon: &[V2], cuts: &[(usize, Span)]) -> Vec<GuardedEdge> {
        let next = polygon.iter().cycle().skip(1);
        polygon
            .iter()
            .zip(next)
            .enumerate()
            .map(|(i, (a, b))| GuardedEdge {
                a: *a,
                b: *b,
                to: -(*b - *a).normalized().unwrap().perp(),
                off: 0.1,
                cuts: cuts.iter().filter(|c| c.0 == i).map(|c| c.1).collect(),
            })
            .collect()
    }

    #[test]
    fn the_outline_of_rectangles() {
        assert_eq!(outline(&[]), []);
        assert_eq!(
            outline(&[rect(0.0, 0.0, 2.0, 1.0)]),
            pts(&[(0.0, 0.0), (2.0, 0.0), (2.0, 1.0), (0.0, 1.0)])
        );
        // Abutting and overlapping rectangles leave no line between them.
        let row = [
            rect(0.0, 0.0, 1.0, 1.0),
            rect(1.0 + 1e-9, 0.0, 2.0, 1.0),
            rect(1.5, 0.0, 3.0, 1.0),
        ];
        assert_eq!(
            outline(&row),
            pts(&[(0.0, 0.0), (3.0, 0.0), (3.0, 1.0), (0.0, 1.0)])
        );
        // An L, and a U open at the bottom.
        let l = [rect(0.0, 0.0, 1.0, 3.0), rect(1.0, 2.0, 4.0, 3.0)];
        assert_eq!(
            outline(&l),
            pts(&[
                (0.0, 0.0),
                (1.0, 0.0),
                (1.0, 2.0),
                (4.0, 2.0),
                (4.0, 3.0),
                (0.0, 3.0)
            ])
        );
        let u = [
            rect(0.0, 0.0, 1.0, 3.0),
            rect(0.0, 3.0, 2.1, 4.0),
            rect(1.1, 1.0, 2.1, 3.0),
        ];
        let o = outline(&u);
        assert_eq!(o.len(), 8);
        assert!((area(&o) - (3.0 + 2.1 + 2.0)).abs() < 1e-12);
        // A slot of half a millimetre joins the two sides of it as any other rectangle does.
        let slot = [
            rect(0.0, 0.0, 1.0, 2.0),
            rect(1.0, 0.0, 1.0005, 1.0),
            rect(1.0005, 0.0, 2.0, 3.0),
        ];
        assert_eq!(
            outline(&slot),
            pts(&[
                (0.0, 0.0),
                (2.0, 0.0),
                (2.0, 3.0),
                (1.0005, 3.0),
                (1.0005, 1.0),
                (1.0, 1.0),
                (1.0, 2.0),
                (0.0, 2.0)
            ])
        );
        // Two pieces that touch at a corner are two loops, and the larger is returned.
        let touching = [rect(0.0, 0.0, 1.0, 1.0), rect(1.0, 1.0, 3.0, 2.0)];
        assert_eq!(outline(&touching), corners(&touching[1]));
    }

    #[test]
    fn the_reach_of_a_polygon_along_a_line() {
        let wall = corners(&rect(1.0, 0.0, 3.0, 0.2));
        let along =
            |y: f64, reach: f64| within_reach(V2::new(0.0, y), V2::new(1.0, 0.0), &wall, reach);
        // Through it, beside it, at the corner radius, and out of reach.
        for (y, reach, lo, hi) in [
            (0.1, 0.0, 1.0, 3.0),
            (0.1, 0.5, 0.5, 3.5),
            (-0.1, 0.1, 1.0, 3.0),
            (-0.3, 0.5, 0.6, 3.4),
        ] {
            let (a, b) = along(y, reach).unwrap();
            assert!((a - lo).abs() < 1e-12 && (b - hi).abs() < 1e-12);
        }
        assert_eq!(along(-0.3, 0.2), None);
        // The sense of the polygon does not matter, and neither does a line that crosses it.
        let mut other = wall.to_vec();
        other.reverse();
        let up = |p: &[V2]| within_reach(V2::new(2.0, -1.0), V2::new(0.0, 1.0), p, 0.1);
        assert_eq!(up(&wall), up(&other));
        let (a, b) = up(&wall).unwrap();
        assert!((a - 0.9).abs() < 1e-12 && (b - 1.3).abs() < 1e-12);
    }

    #[test]
    fn a_rectangle_near_a_polygon() {
        let r = rect(0.0, 0.0, 1.0, 1.0);
        // Beside it, off a corner at 0.3 by 0.4, inside it, round it, and turned about.
        for (polygon, off) in [
            (corners(&rect(1.2, -5.0, 2.0, 5.0)), 0.2),
            (corners(&rect(1.3, 1.4, 2.0, 2.0)), 0.5),
            (corners(&rect(0.4, 0.4, 0.6, 0.6)), 0.0),
            (corners(&rect(-1.0, -1.0, 3.0, 3.0)), 0.0),
        ] {
            let mut back = polygon.to_vec();
            back.reverse();
            for p in [polygon.to_vec(), back] {
                assert!(comes_within(&r, &p, off + 1e-9), "{p:?}");
                assert!(off == 0.0 || !comes_within(&r, &p, off - 1e-9), "{p:?}");
            }
        }
    }

    #[test]
    fn spans_are_cut() {
        assert_eq!(less((0.0, 4.0), &[]), [(0.0, 4.0)]);
        assert_eq!(
            less((0.0, 4.0), &[(3.0, 9.0), (1.0, 2.0), (1.5, 2.5)]),
            [(0.0, 1.0), (2.5, 3.0)]
        );
        assert_eq!(less((0.0, 4.0), &[(-1.0, 5.0)]), []);
        assert_eq!(less((0.0, 4.0), &[(5.0, 6.0), (-3.0, -1.0)]), [(0.0, 4.0)]);
        assert_eq!(covered((0.0, 4.0), &[(1.0, 2.0), (1.5, 3.0)]), 2.0);
    }

    #[test]
    fn a_guard_meets_itself_at_corners() {
        let square = pts(&[(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0)]);
        let (paths, built) = guard_paths(&ring(&square, &[]), true, 0.04);
        assert_eq!(built, [0, 1, 2, 3].map(|i| (i, (0.0, 2.0))));
        assert_eq!(paths.len(), 1);
        assert!(paths[0].1);
        same(
            &paths[0].0,
            &[(-0.1, -0.1), (2.1, -0.1), (2.1, 2.1), (-0.1, 2.1)],
        );
        // Without its last edge it stops level with the ends of that edge.
        let open = ring(&square, &[(3, (-1.0, 3.0))]);
        let (paths, _) = guard_paths(&open, true, 0.04);
        assert_eq!((paths.len(), paths[0].1), (1, false));
        same(
            &paths[0].0,
            &[(0.0, -0.1), (2.1, -0.1), (2.1, 2.1), (0.0, 2.1)],
        );
        // Without the end of an edge, its neighbour stops at the corner too, and the pieces are two paths.
        let gap = ring(&square, &[(3, (-1.0, 3.0)), (1, (1.5, 3.0))]);
        let (paths, _) = guard_paths(&gap, true, 0.04);
        assert_eq!(paths.len(), 2);
        same(&paths[0].0, &[(0.0, -0.1), (2.1, -0.1), (2.1, 1.5)]);
        same(&paths[1].0, &[(2.0, 2.1), (0.0, 2.1)]);
    }

    #[test]
    fn a_guard_may_stand_nearer_to_one_edge() {
        let square = pts(&[(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0)]);
        let mut edges = ring(&square, &[]);
        edges[1].off = 0.03;
        let (paths, built) = guard_paths(&edges, true, 0.04);
        assert_eq!(built, [0, 1, 2, 3].map(|i| (i, (0.0, 2.0))));
        same(
            &paths[0].0,
            &[(-0.1, -0.1), (2.03, -0.1), (2.03, 2.1), (-0.1, 2.1)],
        );
    }

    #[test]
    fn what_is_alongside_is_measured_square_to_the_line() {
        let wall = corners(&rect(1.0, 0.0, 3.0, 0.2));
        let along =
            |y: f64, reach: f64| alongside(V2::new(0.0, y), V2::new(1.0, 0.0), &wall, reach);
        // Through it, touching it, beside it at any distance in reach: always as long as the wall and no longer.
        for (y, reach) in [
            (0.1, 0.0),
            (0.0, 0.1),
            (-0.05, 0.1),
            (-0.1, 0.1),
            (0.25, 0.1),
        ] {
            let (a, b) = along(y, reach).unwrap();
            assert!((a - 1.0).abs() < 1e-12 && (b - 3.0).abs() < 1e-12, "{y}");
        }
        assert_eq!(along(-0.11, 0.1), None);
        // The sense of the polygon and of the line do not matter.
        let mut other = wall.to_vec();
        other.reverse();
        let back = alongside(V2::new(4.0, -0.05), V2::new(-1.0, 0.0), &other, 0.1).unwrap();
        assert!((back.0 - 1.0).abs() < 1e-12 && (back.1 - 3.0).abs() < 1e-12);
        // Of a wall that runs away at an angle, only the part within reach: 100 mm along for 100 mm across.
        let slant = pts(&[(1.0, 0.0), (2.0, 1.0), (1.0, 2.0)]);
        let (a, b) = alongside(V2::ZERO, V2::new(1.0, 0.0), &slant, 0.1).unwrap();
        assert!((a - 1.0).abs() < 1e-12 && (b - 1.1).abs() < 1e-12);
    }

    #[test]
    fn a_guard_turns_inside_a_corner() {
        // The floor is inside the angle at (1, 2): the two lines cross before either edge ends.
        let l = outline(&[rect(0.0, 0.0, 1.0, 3.0), rect(1.0, 2.0, 4.0, 3.0)]);
        let all_but = |keep: &[usize], extra: &[(usize, Span)]| {
            let mut cuts: Vec<(usize, Span)> = (0..6)
                .filter(|i| !keep.contains(i))
                .map(|i| (i, (-9.0, 9.0)))
                .collect();
            cuts.extend(extra);
            guard_paths(&ring(&l, &cuts), true, 0.04)
        };
        let (paths, _) = all_but(&[1, 2], &[]);
        assert_eq!(paths.len(), 1);
        same(&paths[0].0, &[(1.1, 0.0), (1.1, 1.9), (4.0, 1.9)]);
        // Alone, it goes on to the end of its edge. A stub that is left beside it is dropped.
        let (paths, built) = all_but(&[1, 2], &[(2, (0.12, 9.0))]);
        assert_eq!(paths.len(), 1);
        same(&paths[0].0, &[(1.1, 0.0), (1.1, 2.0)]);
        assert_eq!(built, [(1, (0.0, 2.0))]);
    }

    #[test]
    fn a_guard_that_just_misses_an_inside_corner_does_not_cross_itself() {
        // Inside a room: up its left side, stopped 5 mm short of the corner's line, and along the top.
        let edge = |a: (f64, f64), b: (f64, f64), to: (f64, f64), cuts: &[Span]| GuardedEdge {
            a: V2::new(a.0, a.1),
            b: V2::new(b.0, b.1),
            to: V2::new(to.0, to.1),
            off: 0.020,
            cuts: cuts.to_vec(),
        };
        let chain = [
            edge((0.0, 0.0), (0.0, 2.0), (1.0, 0.0), &[(1.975, 9.0)]),
            edge((0.0, 2.0), (3.0, 2.0), (0.0, -1.0), &[]),
        ];
        let (paths, built) = guard_paths(&chain, false, 0.030);
        assert_eq!(paths.len(), 2);
        // The first stops at the side of the second, which goes on to the wall.
        same(&paths[0].0, &[(0.02, 0.0), (0.02, 1.965)]);
        same(&paths[1].0, &[(0.0, 1.98), (3.0, 1.98)]);
        assert_eq!(built.len(), 2);
    }

    #[test]
    fn a_mirrored_frame_keeps_polygons_counter_clockwise() {
        use crate::num::V3;
        let frame = Frame {
            origin: V3::new(5.0, 1.0, 2.0),
            x: V3::new(-1.0, 0.0, 0.0),
            ..Frame::WORLD
        };
        let own = corners(&rect(0.0, 0.0, 2.0, 1.0));
        let world = polygon_to_world(&frame, &own);
        assert_eq!(area(&world), 2.0);
        assert_eq!(world[3], V2::new(5.0, 1.0));
        assert_eq!(polygon_to_own(&frame, &world), own);
    }
}
