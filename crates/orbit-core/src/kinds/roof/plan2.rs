//! Work package: Roof. The plane geometry the roof system computes with before any cell exists: lines, half-plane
//! clipping and point tests on small polygons in `f64` (6.1 to 6.3).
//!
//! The kernel's regions (`kernel::Region2`) cannot stand in for these. They live on the lattice, so every operation moves
//! the corners by up to half a micrometre, and the line through two moved corners is turned by that over its length. The
//! planes of a roof are made from such lines, and cells of two parts only count as lying in one plane when their normals
//! agree to 1e-9. The kernel is used where it gives the corners back as they were: [`convex_pieces`]. Its ring functions
//! (`kernel::poly`) are those of faces in space; the few lines here that look like them are for plan points, and
//! [`ring_pairs`] is for edges with everything that hangs on them too. Ranges along a line have no counterpart there.

use crate::kernel::decompose::decompose;
use crate::num::{FP_BOUND, T_IN, T_ON, V2};
use crate::value::Path2;

/// A directed line in plan. Its left is the positive side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Line {
    pub p: V2,
    /// unit
    pub d: V2,
}

impl Line {
    pub fn through(a: V2, b: V2) -> Option<Line> {
        (b - a).normalized().map(|d| Line { p: a, d })
    }

    /// The signed distance of `q`, positive to the left.
    pub fn dist(&self, q: V2) -> f64 {
        self.d.cross(q - self.p)
    }

    /// How far along the line `q` lies.
    pub fn along(&self, q: V2) -> f64 {
        self.d.dot(q - self.p)
    }

    pub fn reversed(&self) -> Line {
        Line {
            p: self.p,
            d: -self.d,
        }
    }

    /// The unit normal to the right: the outside of a counter-clockwise outline.
    pub fn right(&self) -> V2 {
        -self.d.perp()
    }

    /// The line moved `by` to its right.
    pub fn moved_right(&self, by: f64) -> Line {
        Line {
            p: self.p + self.right() * by,
            d: self.d,
        }
    }

    /// Whether a segment lies within `T_IN` of the line and runs its way.
    pub fn runs_along(&self, a: V2, b: V2) -> bool {
        self.dist(a).abs() <= T_IN && self.dist(b).abs() <= T_IN && self.d.dot(b - a) > 0.0
    }

    /// Where a segment that runs the way the line does lies within `T_IN` of it: the whole of it, or the stretch beside
    /// the crossing when the two are at a small angle.
    pub fn shared(&self, a: V2, b: V2) -> Option<Range> {
        let (da, db) = (self.dist(a), self.dist(b));
        let (sa, sb) = (self.along(a), self.along(b));
        let (mut from, mut to) = (0.0f64, 1.0f64);
        // T_IN − d >= 0 and T_IN + d >= 0, each affine along the segment.
        for (fa, fb) in [(T_IN - da, T_IN - db), (T_IN + da, T_IN + db)] {
            match (fa >= 0.0, fb >= 0.0) {
                (true, true) => {}
                (true, false) => to = to.min(fa / (fa - fb)),
                (false, true) => from = from.max(fa / (fa - fb)),
                (false, false) => return None,
            }
        }
        (sb > sa && to > from).then(|| (sa + (sb - sa) * from, sa + (sb - sa) * to))
    }

    /// Where two lines cross; None when they are parallel.
    pub fn meet(&self, o: &Line) -> Option<V2> {
        let k = self.d.cross(o.d);
        if k.abs() < 1e-12 {
            return None;
        }
        Some(self.p + self.d * ((o.p - self.p).cross(o.d) / k))
    }
}

/// The items of a closed sequence with the one that follows each.
pub(super) fn ring_pairs<T>(items: &[T]) -> impl Iterator<Item = (&T, &T)> {
    items.iter().zip(items.iter().cycle().skip(1))
}

/// Positive for a counter-clockwise polygon. Measured from the first vertex, so the position in the world costs nothing.
pub(super) fn signed_area(poly: &[V2]) -> f64 {
    let Some(&o) = poly.first() else { return 0.0 };
    ring_pairs(poly)
        .map(|(a, b)| (*a - o).cross(*b - o))
        .sum::<f64>()
        / 2.0
}

/// The part of a convex polygon where `f`, an affine function, is not negative. Empty when nothing with an area is left.
pub(super) fn clip(poly: &[V2], f: impl Fn(V2) -> f64) -> Vec<V2> {
    let mut out = Vec::with_capacity(poly.len() + 1);
    for (a, b) in ring_pairs(poly) {
        let (fa, fb) = (f(*a), f(*b));
        if fa >= 0.0 {
            out.push(*a);
        }
        if (fa > 0.0 && fb < 0.0) || (fa < 0.0 && fb > 0.0) {
            out.push(*a + (*b - *a) * (fa / (fa - fb)));
        }
    }
    if out.len() < 3 || signed_area(&out) <= 0.0 {
        out.clear();
    }
    out
}

pub(super) fn distance_to_segment(q: V2, a: V2, b: V2) -> f64 {
    let ab = b - a;
    let l2 = ab.dot(ab);
    let t = if l2 > 0.0 {
        ((q - a).dot(ab) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (q - (a + ab * t)).length()
}

/// Whether `q` is in a simple polygon or within `T_IN` of its boundary (5.2).
pub(super) fn contains(poly: &[V2], q: V2) -> bool {
    if ring_pairs(poly).any(|(a, b)| distance_to_segment(q, *a, *b) <= T_IN) {
        return true;
    }
    inside(poly, q)
}

/// The even-odd test, without a tolerance: for points known to be off the boundary.
pub(super) fn inside(poly: &[V2], q: V2) -> bool {
    let mut odd = false;
    for (a, b) in ring_pairs(poly) {
        if (a.y > q.y) != (b.y > q.y) && q.x < a.x + (b.x - a.x) * ((q.y - a.y) / (b.y - a.y)) {
            odd = !odd;
        }
    }
    odd
}

/// Whether two closed segments come within `T_ON` of each other.
///
/// An end within `T_ON` of the other segment's line is on neither side of it: two walls on one line are not said to cross
/// because of how their ends were rounded. Where such an end is on the other segment itself, its distance tells.
pub(super) fn segments_touch(a: (V2, V2), b: (V2, V2)) -> bool {
    let straddles = |p: (V2, V2), q: (V2, V2)| {
        Line::through(p.0, p.1).is_some_and(|l| {
            let (c, d) = (l.dist(q.0), l.dist(q.1));
            c.min(d) < -T_ON && c.max(d) > T_ON
        })
    };
    (straddles(a, b) && straddles(b, a))
        || distance_to_segment(a.0, b.0, b.1) <= T_ON
        || distance_to_segment(a.1, b.0, b.1) <= T_ON
        || distance_to_segment(b.0, a.0, a.1) <= T_ON
        || distance_to_segment(b.1, a.0, a.1) <= T_ON
}

// ---- Sets of convex polygons ----

pub(super) fn perimeter(poly: &[V2]) -> f64 {
    ring_pairs(poly).map(|(a, b)| (*b - *a).length()).sum()
}

/// Whether a polygon is wide enough to be more than the rounding of the lines that made it.
fn has_width(poly: &[V2]) -> bool {
    poly.len() >= 3 && signed_area(poly) > FP_BOUND * perimeter(poly)
}

/// Whether a polygon is wider than `T_IN` or so. What is not is a residue, by the measure of 5.2 for what may stay
/// uncovered.
pub(super) fn is_piece(poly: &[V2]) -> bool {
    signed_area(poly) > perimeter(poly) * T_IN
}

/// The common part of two convex polygons; empty when it has no width.
pub(super) fn intersect(a: &[V2], b: &[V2]) -> Vec<V2> {
    let mut out = sides(b).fold(a.to_vec(), |p, l| clip(&p, |q| l.dist(q)));
    if !has_width(&out) {
        out.clear();
    }
    out
}

/// One side of a convex region: an affine function that is not negative inside.
pub(super) type HalfPlane<'a> = Box<dyn Fn(V2) -> f64 + 'a>;

/// The lines of a polygon's sides. Two corners may be one point but for rounding, and the line through such a pair may run
/// anywhere: it is no side.
pub(super) fn sides(poly: &[V2]) -> impl Iterator<Item = Line> + '_ {
    sides_between(poly).map(|(_, _, l)| l)
}

/// [`sides`], each with its ends.
pub(super) fn sides_between(poly: &[V2]) -> impl Iterator<Item = (V2, V2, Line)> + '_ {
    ring_pairs(poly)
        .filter(|(p, q)| (**q - **p).length() > FP_BOUND)
        .filter_map(|(p, q)| Some((*p, *q, Line::through(*p, *q)?)))
}

/// The sides of a convex polygon.
pub(super) fn half_planes<'a>(poly: &'a [V2]) -> impl Iterator<Item = HalfPlane<'a>> + 'a {
    sides(poly).map(|l| Box::new(move |q| l.dist(q)) as HalfPlane)
}

/// What a convex hole leaves of convex pieces, as convex pieces: each is peeled by the hole's sides in order, as cells
/// are (5.3). A piece the hole does not reach stays whole.
pub(super) fn subtract(pieces: Vec<Vec<V2>>, hole: &[V2]) -> Vec<Vec<V2>> {
    let sides: Vec<HalfPlane> = half_planes(hole).collect();
    peel(pieces, hole, &sides)
}

/// [`subtract`] for a hole that was itself cut out by `sides`. They are taken as they were given: where two of them cross
/// on a third the hole has a side no longer than rounding, and the line through its ends may run anywhere.
pub(super) fn peel(pieces: Vec<Vec<V2>>, hole: &[V2], sides: &[HalfPlane]) -> Vec<Vec<V2>> {
    // Those that bound the hole; one that passes it by would only cut the pieces smaller.
    let sides: Vec<&HalfPlane> = sides
        .iter()
        .filter(|f| hole.iter().any(|q| f(*q) <= FP_BOUND))
        .collect();
    if hole.is_empty() || sides.is_empty() {
        return pieces;
    }
    let mut out = Vec::with_capacity(pieces.len());
    for piece in pieces {
        let common = sides.iter().fold(piece.clone(), |p, f| clip(&p, f));
        if !has_width(&common) {
            out.push(piece);
            continue;
        }
        let mut rest = piece;
        for f in &sides {
            let off = clip(&rest, |q| -f(q));
            if has_width(&off) {
                out.push(off);
            }
            rest = clip(&rest, f);
        }
    }
    out
}

/// What is left of a convex polygon outside a set of convex polygons.
pub(super) fn uncovered(poly: &[V2], by: &[Vec<V2>]) -> Vec<Vec<V2>> {
    by.iter()
        .fold(vec![poly.to_vec()], |left, p| subtract(left, p))
}

/// Whether convex polygons cover another: no piece of what they leave is wider than `T_IN` or so. Stricter than the rule
/// of 5.2, which allows the whole perimeter times `T_IN` in one place: for a skylight that is a corner 15 mm outside.
pub(super) fn covered(poly: &[V2], by: &[Vec<V2>]) -> bool {
    !uncovered(poly, by).iter().any(|p| is_piece(p))
}

/// Joins convex polygons that share a whole side where the result is convex, until none do.
pub(super) fn merged(mut pieces: Vec<Vec<V2>>) -> Vec<Vec<V2>> {
    let mut i = 0;
    while i < pieces.len() {
        let joined = (i + 1..pieces.len()).find_map(|j| {
            let (a, b) = (pieces.get(i)?, pieces.get(j)?);
            join(a, b).map(|p| (j, p))
        });
        match joined {
            Some((j, p)) => {
                pieces.remove(j);
                if let Some(slot) = pieces.get_mut(i) {
                    *slot = p;
                }
                // The larger piece may now fit one that was passed over, before it or after it.
                i = 0;
            }
            None => i += 1,
        }
    }
    pieces
}

/// Whether a polygon turns left at every vertex and goes round once. The second half matters: one that comes back along
/// its own side turns left everywhere too.
fn is_convex(poly: &[V2]) -> bool {
    let mut turned = 0.0;
    for ((a, b), c) in ring_pairs(poly).zip(poly.iter().cycle().skip(2)) {
        let (d, e) = (*b - *a, *c - *b);
        if d.cross(e) < 0.0 {
            return false;
        }
        turned += libm::atan2(d.cross(e).abs(), d.dot(e));
    }
    // Once round is 6.28, twice 12.57, and rounding turns nothing by 3.
    turned < 9.0
}

fn join(a: &[V2], b: &[V2]) -> Option<Vec<V2>> {
    let near = |p: V2, q: V2| (p - q).length() <= FP_BOUND;
    let (n, m) = (a.len(), b.len());
    let side = |p: &[V2], i: usize| Some((*p.get(i % p.len())?, *p.get((i + 1) % p.len())?));
    for i in 0..n {
        let (p, q) = side(a, i)?;
        // Two corners may be one point but for rounding. The side between them is no side to share.
        if near(p, q) {
            continue;
        }
        for j in 0..m {
            let (r, s) = side(b, j)?;
            if !(near(p, s) && near(q, r)) {
                continue;
            }
            // Round `a` from q back to p, then round `b` from the vertex after p to the one before q.
            let mut out: Vec<V2> = a.iter().cycle().skip(i + 1).take(n).copied().collect();
            out.extend(b.iter().cycle().skip(j + 2).take(m - 2));
            out = without_straight(out);
            return (is_convex(&out) && out.len() >= 3).then_some(out);
        }
    }
    None
}

/// The polygon without the vertices that lie on the straight line between their neighbours. They go one at a time: of two
/// that are nearly one point, each is in line with the other, and one of them has to stay.
pub(super) fn without_straight(mut poly: Vec<V2>) -> Vec<V2> {
    let mut i = 0;
    while i < poly.len() && poly.len() > 3 {
        let n = poly.len();
        let at = |i: usize| poly.get(i % n).copied().unwrap_or_default();
        let (a, v, b) = (at(i + n - 1), at(i), at(i + 1));
        let in_line = (v - a).length() <= FP_BOUND
            || Line::through(a, b)
                .is_some_and(|l| l.dist(v).abs() <= FP_BOUND && (v - a).dot(b - v) >= 0.0);
        if in_line {
            poly.remove(i);
        } else {
            i += 1;
        }
    }
    poly
}

/// A simple counter-clockwise polygon as disjoint convex pieces, by the kernel's decomposition. That one asks its questions
/// of the lattice points next to the corners, and the pieces it gives have the corners as they are here.
pub(super) fn convex_pieces(poly: &[V2]) -> Vec<Vec<V2>> {
    let ring = without_straight(poly.to_vec());
    if is_convex(&ring) {
        return vec![ring];
    }
    let n = ring.len();
    let path = Path2 {
        pts: ring,
        closed: true,
        fixed: vec![false; n],
        labels: vec![None; n],
        holes: Vec::new(),
        ends: [None, None],
    };
    // Only a polygon that crosses itself has no pieces, and no outline with one is accepted.
    let Ok(found) = decompose(&path) else {
        return Vec::new();
    };
    let at = |i: &usize| found.pts.get(*i).copied();
    let pieces = found
        .rings
        .iter()
        .map(|r| r.iter().filter_map(at).collect());
    pieces.filter(|p: &Vec<V2>| has_width(p)).collect()
}

// ---- Ranges along a line ----

/// A range of distances along a line.
pub(super) type Range = (f64, f64);

/// Where a simple polygon lies along the line, just to its left when `left` is positive and just to its right when it is
/// negative. A vertex no further than `|left|` from the line counts as on it.
///
/// The line moved by `left` only decides which sides of the polygon are crossed. Where they are crossed is asked of the
/// line itself: the moved one meets a side that runs at a small angle `α` to it `left / α` away from there, 90 mm for a
/// wall that bends by a millimetre in 6 m. A side that ends on the line, or a hair before it, is met at its end.
pub(super) fn ranges_inside(poly: &[V2], line: &Line, left: f64) -> Vec<Range> {
    // (on the moved line, on the line itself)
    let mut at: Vec<Range> = Vec::new();
    for (a, b) in ring_pairs(poly) {
        let (da, db) = (line.dist(*a), line.dist(*b));
        if (da > left) == (db > left) {
            continue;
        }
        let (sa, sb) = (line.along(*a), line.along(*b));
        let on = |d: f64| sa + (sb - sa) * ((d - da) / (db - da)).clamp(0.0, 1.0);
        at.push((on(left), on(0.0)));
    }
    // The moved line goes in and out by turns, so its order is the one that pairs the ends.
    at.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.total_cmp(&q.1)));
    at.chunks_exact(2)
        .filter_map(|p| match p {
            [a, b] => (b.1 > a.1).then_some((a.1, b.1)),
            _ => None,
        })
        .collect()
}

/// The union of ranges, in order. Ranges less than `T_IN` apart are one.
pub(super) fn union(mut ranges: Vec<Range>) -> Vec<Range> {
    ranges.sort_by(|p, q| p.0.total_cmp(&q.0));
    let mut out: Vec<Range> = Vec::new();
    for r in ranges {
        match out.last_mut() {
            Some(last) if r.0 <= last.1 + T_IN => last.1 = last.1.max(r.1),
            _ => out.push(r),
        }
    }
    out
}

/// Splits a range by a union of ranges: its parts in order, each with whether it is in the union. A part no longer than
/// `T_IN` goes with its neighbour.
pub(super) fn split_range(whole: Range, by: &[Range]) -> Vec<(f64, f64, bool)> {
    let mut out: Vec<(f64, f64, bool)> = Vec::new();
    let mut push = |a: f64, b: f64, within: bool| match out.last_mut() {
        Some(last) if last.2 == within || b - a <= T_IN => last.1 = b,
        Some(last) if last.1 - last.0 <= T_IN => *last = (last.0, b, within),
        _ => out.push((a, b, within)),
    };
    let mut at = whole.0;
    for (a, b) in by {
        let (a, b) = (a.max(whole.0), b.min(whole.1));
        if b <= a {
            continue;
        }
        if a > at {
            push(at, a, false);
        }
        push(a, b, true);
        at = b;
    }
    if whole.1 > at {
        push(at, whole.1, false);
    }
    out
}

/// The parts of the directed segment `a` to `b` whose right side lies in one of the polygons, and the rest: distances
/// from `a`, each with whether it is covered.
pub(super) fn covered_outside<'a>(
    a: V2,
    b: V2,
    by: impl IntoIterator<Item = &'a Vec<V2>>,
) -> Vec<(f64, f64, bool)> {
    let Some(line) = Line::through(a, b) else {
        return Vec::new();
    };
    let ranges = by
        .into_iter()
        .flat_map(|p| ranges_inside(p, &line, -T_IN))
        .collect();
    split_range((0.0, (b - a).length()), &union(ranges))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64) -> V2 {
        V2::new(x, y)
    }

    #[test]
    fn a_line_is_positive_to_its_left() {
        let l = Line::through(v(1.0, 1.0), v(5.0, 1.0)).unwrap();
        assert_eq!(l.dist(v(3.0, 3.0)), 2.0);
        assert_eq!(l.along(v(3.0, 3.0)), 2.0);
        assert_eq!(l.reversed().dist(v(3.0, 3.0)), -2.0);
        assert_eq!(l.right(), v(0.0, -1.0));
        assert_eq!(l.moved_right(0.5).dist(v(0.0, 1.0)), 0.5);
        assert!(Line::through(v(1.0, 1.0), v(1.0, 1.0)).is_none());
    }

    #[test]
    fn lines_meet_unless_parallel() {
        let a = Line::through(v(0.0, 0.0), v(4.0, 0.0)).unwrap();
        let b = Line::through(v(3.0, -1.0), v(3.0, 5.0)).unwrap();
        assert_eq!(a.meet(&b), Some(v(3.0, 0.0)));
        assert_eq!(a.meet(&a.moved_right(1.0)), None);
    }

    #[test]
    fn clipping_keeps_the_positive_side() {
        let sq = [v(0.0, 0.0), v(2.0, 0.0), v(2.0, 2.0), v(0.0, 2.0)];
        assert_eq!(signed_area(&sq), 4.0);
        assert_eq!(signed_area(&clip(&sq, |q| q.x - 0.5)), 3.0);
        assert_eq!(clip(&sq, |q| q.x).len(), 4);
        assert!(clip(&sq, |q| q.x - 2.0).is_empty());
        assert!(clip(&sq, |q| q.x - 3.0).is_empty());
        assert_eq!(signed_area(&[]), 0.0);
    }

    #[test]
    fn a_point_on_the_boundary_is_contained() {
        let l = [
            v(0.0, 0.0),
            v(4.0, 0.0),
            v(4.0, 1.0),
            v(1.0, 1.0),
            v(1.0, 3.0),
            v(0.0, 3.0),
        ];
        assert!(contains(&l, v(0.5, 2.0)));
        assert!(contains(&l, v(1.0, 2.0)) && contains(&l, v(1.0 + T_ON, 2.0)));
        assert!(!contains(&l, v(1.001, 2.0)));
        assert!(!contains(&l, v(2.0, 2.0)) && !contains(&l, v(-0.1, 1.0)));
    }

    #[test]
    fn segments_touch_when_they_cross_or_meet() {
        let a = (v(0.0, 0.0), v(4.0, 0.0));
        assert!(segments_touch(a, (v(1.0, -1.0), v(1.0, 1.0))));
        assert!(segments_touch(a, (v(1.0, 0.0), v(1.0, 1.0))));
        assert!(!segments_touch(a, (v(1.0, 0.1), v(1.0, 1.0))));
        assert!(!segments_touch(a, (v(5.0, 0.0), v(6.0, 0.0))));
    }

    #[test]
    fn segments_on_one_oblique_line_touch_only_where_they_do() {
        // Two walls along (−3, 4), 3 m apart, corners in whole decimetres: the four cross products are ±1e-15.
        let (e2, e6) = ((v(4.0, 8.0), v(8.0, 11.0)), (v(1.6, 6.2), v(-2.4, 3.2)));
        assert!(!segments_touch(e2, e6) && !segments_touch(e6, e2));
        // Along every whole-number direction, scaled by a decimal: apart, end to end, one over the other.
        for (c, s) in [
            (4.0, 3.0),
            (3.0, 4.0),
            (12.0, 5.0),
            (1.0, 1.0),
            (24.0, 7.0),
            (-15.0, 8.0),
        ] {
            for unit in [0.1, 0.3048, 0.7, 1.1] {
                let at = |t: f64| v(t * c * unit + 0.3, t * s * unit - 0.7);
                let one = (at(0.0), at(1.0));
                assert!(!segments_touch(one, (at(1.5), at(3.0))));
                assert!(!segments_touch(one, (at(3.0), at(1.5))));
                assert!(segments_touch(one, (at(1.0), at(3.0))));
                assert!(segments_touch(one, (at(3.0), at(0.5))));
                assert!(segments_touch((at(-1.0), at(2.0)), one));
            }
        }
    }

    fn total(p: &[Vec<V2>]) -> f64 {
        p.iter().map(|p| signed_area(p)).sum()
    }

    fn sq(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<V2> {
        vec![v(x0, y0), v(x1, y0), v(x1, y1), v(x0, y1)]
    }

    #[test]
    fn subtracting_a_hole_leaves_the_rest() {
        let a = sq(0.0, 0.0, 4.0, 4.0);
        assert_eq!(total(&[intersect(&a, &sq(3.0, 3.0, 9.0, 9.0))]), 1.0);
        assert!(intersect(&a, &sq(4.0, 0.0, 5.0, 1.0)).is_empty());
        let ring = subtract(vec![a.clone()], &sq(1.0, 1.0, 2.0, 3.0));
        assert_eq!((ring.len(), total(&ring)), (4, 14.0));
        // A hole that only touches cuts nothing.
        assert_eq!(
            subtract(vec![a.clone()], &sq(4.0, 0.0, 5.0, 4.0)),
            vec![a.clone()]
        );
        assert!(subtract(vec![a.clone()], &sq(-1.0, -1.0, 5.0, 5.0)).is_empty());
        assert!(covered(
            &a,
            &[sq(0.0, 0.0, 2.0, 4.0), sq(2.0, 0.0, 4.0, 4.0)]
        ));
        assert!(!covered(
            &a,
            &[sq(0.0, 0.0, 2.0, 4.0), sq(2.01, 0.0, 4.0, 4.0)]
        ));
    }

    #[test]
    fn a_corner_that_sticks_out_is_not_covered() {
        // The square with its corner cut off 5 mm from the vertex: 1.25e-5 m², less than its perimeter times T_IN.
        let square = sq(0.0, 0.0, 1.0, 1.0);
        let cut = |by: f64| {
            vec![vec![
                v(0.0, 0.0),
                v(1.0, 0.0),
                v(1.0, 1.0 - by),
                v(1.0 - by, 1.0),
                v(0.0, 1.0),
            ]]
        };
        assert!(0.005 * 0.005 / 2.0 < perimeter(&square) * T_IN);
        assert!(!covered(&square, &cut(0.005)));
        // Rounding is allowed, along a whole side as well.
        assert!(covered(&square, &cut(T_IN)));
        assert!(covered(&square, &[sq(0.0, 0.0, 1.0, 1.0 - T_IN)]));
        assert!(!covered(&square, &[sq(0.0, 0.0, 1.0, 0.999)]));
    }

    #[test]
    fn pieces_that_make_a_convex_one_are_merged() {
        let halves = vec![sq(0.0, 0.0, 2.0, 4.0), sq(2.0, 0.0, 4.0, 4.0)];
        assert_eq!(merged(halves).len(), 1);
        // Sides of unequal length are not shared whole.
        assert_eq!(
            merged(vec![sq(0.0, 0.0, 2.0, 4.0), sq(2.0, 0.0, 4.0, 3.0)]).len(),
            2
        );
        // Two triangles whose union has an inside corner.
        let dart = vec![
            vec![v(0.0, 0.0), v(4.0, 0.0), v(1.0, 1.0)],
            vec![v(0.0, 0.0), v(1.0, 1.0), v(0.0, 4.0)],
        ];
        assert_eq!(merged(dart).len(), 2);
    }

    #[test]
    fn polygons_that_meet_at_a_doubled_corner_are_not_joined_there() {
        // Both have the corner (0, 0) twice, a rounding error apart, and nothing else in common.
        let a = vec![v(0.0, 0.0), v(0.0, 1e-15), v(-1.0, 1.0), v(-2.0, 0.0)];
        let b = vec![v(0.0, 1e-15), v(0.0, 0.0), v(2.0, -1.0), v(2.0, 1.0)];
        assert_eq!(join(&a, &b), None);
        // Beside a side they do share, the double corner does no harm.
        let c = vec![v(0.0, 1e-15), v(0.0, 0.0), v(1.0, -2.0), v(2.0, -1.0)];
        let whole = join(&b, &c).unwrap();
        assert!(is_convex(&whole));
        assert!((signed_area(&whole) - signed_area(&b) - signed_area(&c)).abs() < 1e-9);
    }

    #[test]
    fn a_polygon_that_goes_round_twice_is_not_convex() {
        assert!(is_convex(&sq(0.0, 0.0, 2.0, 2.0)));
        assert!(!is_convex(&sq(0.0, 0.0, 2.0, 2.0).repeat(2)));
        // Along its own side and back again: left turns, or none, at every vertex.
        let spur = [
            v(0.0, 0.0),
            v(1.0, -1.0),
            v(2.0, 0.0),
            v(0.0, 0.0),
            v(2.0, 0.0),
            v(1.0, 1.0),
        ];
        assert!(!is_convex(&spur));
    }

    #[test]
    fn a_corner_that_is_there_twice_stays_once() {
        let twice = vec![
            v(0.0, 0.0),
            v(4.0, 0.0),
            v(4.0, 1e-13),
            v(4.0, 4.0),
            v(2.0, 4.0),
            v(0.0, 4.0),
        ];
        let once = without_straight(twice);
        assert_eq!(once.len(), 4);
        assert!((signed_area(&once) - 16.0).abs() < 1e-9);
    }

    #[test]
    fn a_simple_polygon_falls_into_convex_pieces() {
        let l = [
            v(0.0, 0.0),
            v(4.0, 0.0),
            v(4.0, 1.0),
            v(1.0, 1.0),
            v(1.0, 3.0),
            v(0.0, 3.0),
        ];
        let p = convex_pieces(&l);
        assert!((total(&p) - 6.0).abs() < 1e-12);
        assert_eq!(p.len(), 2);
        assert_eq!(
            convex_pieces(&sq(0.0, 0.0, 1.0, 1.0)),
            vec![sq(0.0, 0.0, 1.0, 1.0)]
        );
        let u = [
            v(0.0, 0.0),
            v(9.0, 0.0),
            v(9.0, 5.0),
            v(6.0, 5.0),
            v(6.0, 2.0),
            v(3.0, 2.0),
            v(3.0, 5.0),
            v(0.0, 5.0),
        ];
        assert!((total(&convex_pieces(&u)) - 36.0).abs() < 1e-12);
    }

    #[test]
    fn a_moved_line_tells_the_sides_of_a_boundary_apart() {
        let a = sq(0.0, 0.0, 4.0, 2.0);
        let south = Line::through(v(-1.0, 0.0), v(9.0, 0.0)).unwrap();
        assert_eq!(ranges_inside(&a, &south, T_IN), vec![(1.0, 5.0)]);
        assert!(ranges_inside(&a, &south, -T_IN).is_empty());
        // The ends are the line's own, not those of the moved one.
        let tri = [v(0.0, 0.0), v(4.0, 0.0), v(2.0, 2.0)];
        let r = ranges_inside(&tri, &south, T_IN);
        assert!(r.len() == 1 && (r[0].0 - 1.0).abs() < 1e-12 && (r[0].1 - 5.0).abs() < 1e-12);
    }

    #[test]
    fn a_range_is_split_by_others() {
        let by = union(vec![(5.0, 6.0), (1.0, 2.0), (2.0, 3.0)]);
        assert_eq!(by, vec![(1.0, 3.0), (5.0, 6.0)]);
        assert_eq!(
            split_range((0.0, 5.5), &by),
            vec![
                (0.0, 1.0, false),
                (1.0, 3.0, true),
                (3.0, 5.0, false),
                (5.0, 5.5, true)
            ]
        );
        // What is no longer than the tolerance goes with its neighbour.
        assert_eq!(
            split_range((0.0, 3.0 + T_IN / 2.0), &by),
            vec![(0.0, 1.0, false), (1.0, 3.0 + T_IN / 2.0, true)]
        );
        assert_eq!(
            split_range((1.0 - T_IN / 2.0, 2.0), &by),
            vec![(1.0 - T_IN / 2.0, 2.0, true)]
        );
        assert_eq!(
            covered_outside(v(4.0, 2.0), v(0.0, 2.0), &[sq(1.0, 1.0, 2.0, 5.0)]),
            vec![(0.0, 2.0, false), (2.0, 3.0, true), (3.0, 4.0, false)]
        );
    }

    #[test]
    fn a_shallow_side_ends_where_it_crosses_the_line_not_the_moved_one() {
        // A wall that bends by 1 mm at x = 6. The line of its second half meets the polygon at the bend, and moved by T_IN
        // it does so 183 mm away from there.
        let house = [
            v(0.0, 0.0),
            v(6.0, 0.001),
            v(12.0, 0.0),
            v(12.0, 5.0),
            v(0.0, 5.0),
        ];
        let line = Line::through(house[1], house[2]).unwrap();
        for left in [-T_IN, T_IN] {
            for (a, b) in ranges_inside(&house, &line, left) {
                let ends = [line.along(v(0.0, 0.002)), 0.0, line.along(house[2])];
                for t in [a, b] {
                    assert!(ends.iter().any(|e| (e - t).abs() < 1e-9), "{left}: {t}");
                }
            }
        }
        assert_eq!(ranges_inside(&house, &line, T_IN).len(), 1);
    }

    #[test]
    fn a_segment_shares_the_stretch_near_the_line() {
        let l = Line::through(v(0.0, 0.0), v(10.0, 0.0)).unwrap();
        let is = |got: Option<Range>, (a, b): Range| {
            let (p, q) = got.unwrap();
            assert!((p - a).abs() < 1e-9 && (q - b).abs() < 1e-9, "{p} {q}");
        };
        is(l.shared(v(2.0, 0.0), v(5.0, T_IN / 2.0)), (2.0, 5.0));
        // Out of the band half way, on either side, and through it.
        is(l.shared(v(0.0, 0.0), v(4.0, 2.0 * T_IN)), (0.0, 2.0));
        is(l.shared(v(0.0, -2.0 * T_IN), v(4.0, 0.0)), (2.0, 4.0));
        is(
            l.shared(v(0.0, -2.0 * T_IN), v(4.0, 2.0 * T_IN)),
            (1.0, 3.0),
        );
        // Beside it, and the other way.
        assert_eq!(l.shared(v(0.0, 1.0), v(4.0, 1.0)), None);
        assert_eq!(l.shared(v(0.0, 1.0), v(4.0, 2.0 * T_IN)), None);
        assert_eq!(l.shared(v(5.0, 0.0), v(2.0, 0.0)), None);
        assert!(l.runs_along(v(2.0, 0.0), v(5.0, T_IN / 2.0)));
        assert!(!l.runs_along(v(5.0, 0.0), v(2.0, 0.0)));
        assert!(!l.runs_along(v(0.0, 0.0), v(4.0, 2.0 * T_IN)));
    }

    #[test]
    fn what_is_as_wide_as_rounding_is_no_piece() {
        assert!(is_piece(&sq(0.0, 0.0, 5.0, 3.0 * T_IN)));
        assert!(!is_piece(&sq(0.0, 0.0, 5.0, T_IN)));
        assert!(!is_piece(&[]));
    }

    #[test]
    fn a_hole_is_peeled_by_the_sides_it_was_cut_by() {
        // The square cut by two lines that cross on its right side: a third side 1e-15 long there, pointing anywhere.
        let a = sq(0.0, 0.0, 4.0, 4.0);
        let up = |q: V2| 0.1 * (4.0 - q.x) + (q.y - 0.7);
        let down = |q: V2| 0.3 * (q.x - 4.0) + (q.y - 0.7);
        let sides: Vec<HalfPlane> = half_planes(&a)
            .chain([Box::new(up) as HalfPlane, Box::new(down)])
            .collect();
        let hole = sides.iter().fold(a.clone(), |h, f| clip(&h, f));
        let left = peel(vec![a.clone()], &hole, &sides);
        assert!((total(&left) + signed_area(&hole) - 16.0).abs() < 1e-12);
        for q in [v(0.5, 0.1), v(3.0, 0.2), v(3.9, 0.6)] {
            assert_eq!(left.iter().filter(|p| inside(p, q)).count(), 1);
        }
        for q in [v(0.5, 3.0), v(3.9, 0.8)] {
            assert_eq!(left.iter().filter(|p| inside(p, q)).count(), 0);
        }
        // One that is not a side of the hole cuts nothing.
        let small = sq(1.0, 1.0, 2.0, 2.0);
        let far: Vec<HalfPlane> = half_planes(&small)
            .chain([Box::new(|q: V2| q.x + 9.0) as HalfPlane])
            .collect();
        assert_eq!(
            peel(vec![a.clone()], &small, &far),
            subtract(vec![a.clone()], &small)
        );
    }
}
