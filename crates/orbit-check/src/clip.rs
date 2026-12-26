//! Work package: Verification. Implements convex clipping, area in 2D and volume in 3D (12.1).
//!
//! A ring of lattice points on an oblique plane is never exactly convex, so nothing here clips by the edges of a stored
//! ring. A polygon is first replaced by the convex hull of its points ([`Convex`]), which is exactly convex and differs
//! from a tolerantly convex ring by a strip no wider than the tolerance; whether the ring *is* tolerantly convex is
//! decided once, by [`ring_is_convex`].

use orbit_base::bundle::CellRow;
use orbit_base::num::{P3i, RES, T_ON, V2, V3};

/// A convex polygon, counter-clockwise, without repeated or collinear corners. Fewer than three corners: no area.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Convex(Vec<V2>);

/// One side of a polygon: its outward unit normal and the offset of its line.
#[derive(Clone, Copy, Debug)]
pub struct Side {
    pub n: V2,
    pub d: f64,
}

/// Consecutive pairs of a closed ring.
pub fn around<T: Copy>(ring: &[T]) -> impl Iterator<Item = (T, T)> + '_ {
    ring.iter()
        .copied()
        .zip(ring.iter().copied().cycle().skip(1))
}

fn turn(a: V2, b: V2, c: V2) -> f64 {
    (b - a).cross(c - a)
}

/// The hull of indexed points, counter-clockwise (Andrew's monotone chain).
fn hull_of(mut pts: Vec<(V2, usize)>) -> Vec<(V2, usize)> {
    pts.sort_by(|p, q| {
        (p.0.x.total_cmp(&q.0.x))
            .then(p.0.y.total_cmp(&q.0.y))
            .then(p.1.cmp(&q.1))
    });
    pts.dedup_by(|p, q| p.0 == q.0);
    if pts.len() < 3 {
        return pts;
    }
    fn half(points: impl Iterator<Item = (V2, usize)>) -> Vec<(V2, usize)> {
        let mut chain: Vec<(V2, usize)> = Vec::new();
        for p in points {
            while let [.., a, b] = chain.as_slice() {
                if turn(a.0, b.0, p.0) > 0.0 {
                    break;
                }
                chain.pop();
            }
            chain.push(p);
        }
        chain.pop();
        chain
    }
    let mut lower = half(pts.iter().copied());
    lower.extend(half(pts.iter().rev().copied()));
    lower
}

impl Convex {
    pub fn hull(points: impl IntoIterator<Item = V2>) -> Convex {
        let pts = points.into_iter().map(|p| (p, 0)).collect();
        Convex(hull_of(pts).into_iter().map(|(p, _)| p).collect())
    }

    /// The rectangle `[x0, x1] × [y0, y1]`.
    pub fn rect(x0: f64, x1: f64, y0: f64, y1: f64) -> Convex {
        Convex::hull([
            V2::new(x0, y0),
            V2::new(x1, y0),
            V2::new(x1, y1),
            V2::new(x0, y1),
        ])
    }

    pub fn corners(&self) -> &[V2] {
        &self.0
    }

    /// Whether the polygon has no interior.
    pub fn is_flat(&self) -> bool {
        self.0.len() < 3
    }

    pub fn area(&self) -> f64 {
        area(&self.0)
    }

    pub fn perimeter(&self) -> f64 {
        around(&self.0).map(|(a, b)| (b - a).length()).sum()
    }

    pub fn sides(&self) -> impl Iterator<Item = Side> + '_ {
        let sides = if self.is_flat() { 0 } else { self.0.len() };
        around(&self.0).take(sides).filter_map(|(a, b)| {
            let n = -(b - a).normalized()?.perp();
            // The larger of the two offsets, so that both ends are on or inside the line.
            Some(Side {
                n,
                d: n.dot(a).max(n.dot(b)),
            })
        })
    }

    /// The part where `n·p <= d`.
    pub fn clip(&self, n: V2, d: f64) -> Convex {
        let mut out: Vec<V2> = Vec::with_capacity(self.0.len() + 1);
        let mut push = |p: V2| {
            if out.last() != Some(&p) {
                out.push(p);
            }
        };
        for (a, b) in around(&self.0) {
            let (da, db) = (n.dot(a) - d, n.dot(b) - d);
            if da <= 0.0 {
                push(a);
            }
            if (da < 0.0 && db > 0.0) || (da > 0.0 && db < 0.0) {
                push(a + (b - a) * (da / (da - db)));
            }
        }
        while out.len() > 1 && out.first() == out.last() {
            out.pop();
        }
        if out.len() < 3 {
            out.clear();
        }
        Convex(out)
    }

    pub fn intersect(&self, o: &Convex) -> Convex {
        if o.is_flat() {
            return Convex::default();
        }
        o.sides().fold(self.clone(), |rest, s| rest.clip(s.n, s.d))
    }

    /// `self` less `o`, as disjoint convex pieces.
    pub fn minus(&self, o: &Convex) -> Vec<Convex> {
        if o.is_flat() || self.intersect(o).is_flat() {
            return vec![self.clone()];
        }
        let mut rest = self.clone();
        let mut out = Vec::new();
        for s in o.sides() {
            let outside = rest.clip(-s.n, -s.d);
            if outside.area() > 0.0 {
                out.push(outside);
            }
            rest = rest.clip(s.n, s.d);
        }
        out
    }

    /// The polygon with every side moved outward by `by(side)`; a negative distance moves it inward.
    pub fn offset(&self, by: impl Fn(&Side) -> f64) -> Convex {
        if self.is_flat() {
            return Convex::default();
        }
        let far = 4.0 * orbit_base::num::WORLD_MAX;
        self.sides()
            .fold(Convex::rect(-far, far, -far, far), |rest, s| {
                rest.clip(s.n, s.d + by(&s))
            })
    }

    /// The mean of the corners: a point inside.
    pub fn middle(&self) -> V2 {
        let sum = self.0.iter().fold(V2::ZERO, |s, p| s + *p);
        sum / (self.0.len().max(1) as f64)
    }

    /// The least and the greatest `n·p`.
    pub fn extent(&self, n: V2) -> (f64, f64) {
        extent(n, &self.0)
    }

    /// Whether `covers` leave no more of the polygon open than a strip `T_IN` wide along its perimeter (12.2).
    ///
    /// A target under `FP_BOUND` m², the crumb left where two snapped cells overlap at a corner, is too small for the
    /// margin of the comparison to mean anything, and is no surface.
    pub fn is_covered(&self, covers: &[Convex]) -> bool {
        self.is_flat()
            || self.area() <= orbit_base::num::FP_BOUND
            || crate::planes::within(
                uncovered(self, covers),
                self.perimeter() * orbit_base::num::T_IN,
            )
    }

    /// Whether the point is inside after every edge line is moved outward by `slack`.
    pub fn contains(&self, p: V2, slack: f64) -> bool {
        !self.is_flat() && self.sides().all(|s| s.n.dot(p) - s.d <= slack)
    }

    /// Whether the two are disjoint after every edge line is moved inward by `slack`: some edge direction of one of them
    /// has an overlap of at most twice that.
    pub fn apart(&self, o: &Convex, slack: f64) -> bool {
        fn split(a: &Convex, b: &Convex, slack: f64) -> bool {
            a.sides().any(|s| {
                let nearest = b.0.iter().fold(f64::INFINITY, |m, q| m.min(s.n.dot(*q)));
                s.d - nearest <= 2.0 * slack
            })
        }
        self.is_flat() || o.is_flat() || split(self, o, slack) || split(o, self, slack)
    }
}

/// The signed area of a ring: positive when it is counter-clockwise.
pub fn area(ring: &[V2]) -> f64 {
    let Some(o) = ring.first().copied() else {
        return 0.0;
    };
    around(ring).map(|(a, b)| (a - o).cross(b - o)).sum::<f64>() * 0.5
}

/// The least and the greatest `n·p` over the points; an empty interval for none.
pub fn extent(n: V2, points: &[V2]) -> (f64, f64) {
    points
        .iter()
        .map(|p| n.dot(*p))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), t| {
            (a.min(t), b.max(t))
        })
}

/// Whether ranges reach from 0 to `length` without a gap wider than `slack`; else how far they reach.
pub fn spans(length: f64, mut ranges: Vec<(f64, f64)>, slack: f64) -> Result<(), f64> {
    ranges.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut reached = 0.0f64;
    for (a, b) in ranges {
        if a > reached + slack {
            break;
        }
        reached = reached.max(b);
    }
    if reached >= length - slack {
        Ok(())
    } else {
        Err(reached)
    }
}

/// Whether a segment lies in the union of convex pieces, each grown by `slack`.
pub fn segment_inside(pieces: &[Convex], a: V2, b: V2, slack: f64) -> bool {
    let length = (b - a).length();
    let Some(u) = (b - a).normalized() else {
        return false;
    };
    let ranges = pieces.iter().filter(|p| !p.is_flat()).filter_map(|p| {
        let (mut lo, mut hi) = (0.0f64, length);
        for s in p.sides() {
            // n·(a + u t) <= d + slack
            let (rate, room) = (s.n.dot(u), s.d + slack - s.n.dot(a));
            if rate.abs() <= 1.0e-9 {
                if room < 0.0 {
                    return None;
                }
            } else if rate > 0.0 {
                hi = hi.min(room / rate);
            } else {
                lo = lo.max(room / rate);
            }
        }
        (lo < hi).then_some((lo, hi))
    });
    spans(length, ranges.collect(), slack).is_ok()
}

/// Whether the point is inside a simple ring, by the even-odd rule.
pub fn in_ring(ring: &[V2], p: V2) -> bool {
    around(ring)
        .filter(|(a, b)| {
            (a.y > p.y) != (b.y > p.y) && p.x < a.x + (b.x - a.x) * ((p.y - a.y) / (b.y - a.y))
        })
        .count()
        % 2
        == 1
}

/// A simple polygon as triangles, by cutting ears; None when it is not simple or has no area. Either winding.
pub fn triangles(ring: &[V2]) -> Option<Vec<Convex>> {
    let mut left = ring.to_vec();
    let whole = area(&left);
    if whole < 0.0 {
        left.reverse();
    }
    let mut out = Vec::new();
    while left.len() > 3 {
        let n = left.len();
        let ear = (0..n).find_map(|i| {
            let at = |k: usize| left.get((i + k) % n).copied();
            let (a, b, c) = (at(0)?, at(1)?, at(2)?);
            let t = turn(a, b, c);
            let blocks = |p: &V2| {
                *p != a
                    && *p != b
                    && *p != c
                    && turn(a, b, *p) >= 0.0
                    && turn(b, c, *p) >= 0.0
                    && turn(c, a, *p) >= 0.0
            };
            (t == 0.0 || (t > 0.0 && !left.iter().any(blocks))).then_some((i, [a, b, c]))
        });
        let (i, corners) = ear?;
        left.remove((i + 1) % n);
        out.push(Convex::hull(corners));
    }
    out.push(Convex::hull(left));
    out.retain(|t| !t.is_flat());
    // The triangles of a ring that crosses itself do not add up to it.
    let sum: f64 = out.iter().map(Convex::area).sum();
    (whole != 0.0 && (sum - whole.abs()).abs() <= 1.0e-9 * whole.abs().max(1.0)).then_some(out)
}

/// What of the target no cover reaches, in convex pieces.
pub fn leftover(target: &Convex, covers: &[Convex]) -> Vec<Convex> {
    let mut left = vec![target.clone()];
    for c in covers {
        left = left.iter().flat_map(|p| p.minus(c)).collect();
        if left.is_empty() {
            break;
        }
    }
    left
}

/// The area of the target that no cover reaches.
pub fn uncovered(target: &Convex, covers: &[Convex]) -> f64 {
    leftover(target, covers).iter().map(Convex::area).sum()
}

/// Whether a ring runs clockwise. Snapping can turn over a ring a few steps across or a few steps wide, so its area must be
/// negative by more than a strip `T_ON` wide along its perimeter.
pub fn is_reversed(ring: &[V2]) -> bool {
    let perimeter: f64 = around(ring).map(|(a, b)| (b - a).length()).sum();
    area(ring) <= -T_ON * perimeter
}

/// Whether a ring is convex and counter-clockwise by the tolerant test of 5.2.
pub fn ring_is_convex(ring: &[V2], slack: f64) -> bool {
    ring_is_convex_but(ring, slack, |_| 0.0)
}

/// Whether a ring goes round once, counter-clockwise, and no corner is further inside its convex hull than `slack`, or
/// than the larger dent `room` allows the corner at that place in the ring.
///
/// The depth of a corner is its distance from the hull's edge between the hull corners before and after it in the ring.
/// 5.2 says "after moving each edge line outward", which refuses sound faces: the lattice turns the line of a short edge,
/// and further on that line is off by many times the tolerance. A ring no wider than the tolerance is convex whatever the
/// order in which snapping left its points.
pub fn ring_is_convex_but(ring: &[V2], slack: f64, room: impl Fn(usize) -> f64) -> bool {
    if is_reversed(ring) {
        return false;
    }
    let mut hull = hull_of(
        ring.iter()
            .copied()
            .enumerate()
            .map(|(i, p)| (p, i))
            .collect(),
    );
    let shape = Convex(hull.iter().map(|(p, _)| *p).collect());
    if shape.is_flat() || 2.0 * shape.area() <= shape.perimeter() * slack {
        return true;
    }
    hull.sort_by_key(|(_, i)| *i);
    let mut spans = around(&hull);
    goes_round_once(ring, slack)
        && spans.all(|((a, i), (b, j))| {
            let between = |k: usize| match i < j {
                true => i < k && k < j,
                false => k > i || k < j,
            };
            ring.iter().enumerate().all(|(k, p)| {
                let depth = || to_segment(*p, a, b);
                !between(k) || depth() <= slack || depth() <= room(k)
            })
        })
}

/// The distance of a point from a segment.
pub fn to_segment(p: V2, a: V2, b: V2) -> f64 {
    let Some(u) = (b - a).normalized() else {
        return (p - a).length();
    };
    let along = (p - a).dot(u).clamp(0.0, (b - a).length());
    (p - (a + u * along)).length()
}

/// Whether the turns of a ring add up to one, over the corners further apart than `slack`: closer ones have no order.
fn goes_round_once(ring: &[V2], slack: f64) -> bool {
    let mut far: Vec<V2> = Vec::with_capacity(ring.len());
    for p in ring {
        if far.last().is_none_or(|q| (*p - *q).length() > slack) {
            far.push(*p);
        }
    }
    while let [first, .., last] = far.as_slice() {
        if (*last - *first).length() > slack {
            break;
        }
        far.pop();
    }
    if far.len() < 3 {
        return true;
    }
    let steps: Vec<V2> = around(&far).map(|(a, b)| b - a).collect();
    let turned: f64 = around(&steps)
        .map(|(u, v)| {
            let (ahead, left) = (u.dot(v), u.cross(v));
            let angle = libm::atan2(left, ahead);
            // Back along the way it came, in a tip narrower than the tolerance: the side it turns to says nothing.
            let tip = ahead < 0.0 && left.abs() <= slack * u.length().max(v.length());
            if tip {
                angle.abs()
            } else {
                angle
            }
        })
        .sum();
    (turned - std::f64::consts::TAU).abs() < 1.0
}

fn diff(a: P3i, b: P3i) -> [i128; 3] {
    let ([ax, ay, az], [bx, by, bz]) = (a.0, b.0);
    [
        i128::from(ax) - i128::from(bx),
        i128::from(ay) - i128::from(by),
        i128::from(az) - i128::from(bz),
    ]
}

fn cross([ax, ay, az]: [i128; 3], [bx, by, bz]: [i128; 3]) -> [i128; 3] {
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}

/// Twice the signed area vector of the triangle, in lattice units.
pub fn normal_i(a: P3i, b: P3i, c: P3i) -> [i128; 3] {
    cross(diff(b, a), diff(c, a))
}

/// Six times the signed volume of the tetrahedron, in lattice units: positive when `p` is on the side the triangle's
/// normal points to. Exact: coordinates are within 2^33, so no product exceeds 2^105.
pub fn side_i(a: P3i, b: P3i, c: P3i, p: P3i) -> i128 {
    let [nx, ny, nz] = normal_i(a, b, c);
    let [x, y, z] = diff(p, a);
    nx * x + ny * y + nz * z
}

pub fn to_v3([x, y, z]: [i128; 3]) -> V3 {
    V3::new(x as f64, y as f64, z as f64)
}

/// The corners of a face, by its index in the row; None when an index is out of range.
pub fn ring_points(row: &CellRow, ring: &[u16]) -> Option<Vec<P3i>> {
    ring.iter()
        .map(|i| row.verts.get(usize::from(*i)).copied())
        .collect()
}

/// The volume of a cell in cubic metres: the signed volume of the fans of its face rings, summed exactly on the lattice.
/// It is meaningful for a closed, consistently oriented surface, which is what G1 establishes.
pub fn volume(row: &CellRow) -> f64 {
    let Some(o) = row.verts.first().copied() else {
        return 0.0;
    };
    let mut six = 0i128;
    for (_, ring) in &row.faces {
        let pts = ring_points(row, ring).unwrap_or_default();
        if let [a, rest @ ..] = pts.as_slice() {
            for (b, c) in rest.iter().zip(rest.iter().skip(1)) {
                six -= side_i(*a, *b, *c, o);
            }
        }
    }
    six as f64 / 6.0 * RES * RES * RES
}

/// The area of a ring in space, from its exact area vector.
pub fn ring_area(pts: &[P3i]) -> f64 {
    let [a, rest @ ..] = pts else {
        return 0.0;
    };
    let mut sum = [0i128; 3];
    for (b, c) in rest.iter().zip(rest.iter().skip(1)) {
        let n = normal_i(*a, *b, *c);
        for (s, k) in sum.iter_mut().zip(n) {
            *s += k;
        }
    }
    to_v3(sum).length() * 0.5 * RES * RES
}

pub fn surface_area(row: &CellRow) -> f64 {
    row.faces
        .iter()
        .filter_map(|(_, ring)| ring_points(row, ring))
        .map(|pts| ring_area(&pts))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_base::num::T_IN;
    use proptest::prelude::*;

    fn v(x: f64, y: f64) -> V2 {
        V2::new(x, y)
    }

    #[test]
    fn hulls_areas_and_sides() {
        let sq = Convex::hull([
            v(0., 0.),
            v(2., 0.),
            v(2., 1.),
            v(0., 1.),
            v(1., 0.5),
            v(1., 0.),
        ]);
        assert_eq!(sq.corners().len(), 4);
        assert_eq!((sq.area(), sq.perimeter()), (2.0, 6.0));
        for s in sq.sides() {
            assert!((s.n.length() - 1.0).abs() < 1e-15);
            assert!(sq.corners().iter().all(|p| s.n.dot(*p) <= s.d));
        }
        assert!(Convex::hull([v(0., 0.), v(1., 1.), v(2., 2.)]).is_flat());
        assert!(Convex::hull([]).is_flat());
    }

    #[test]
    fn clipping_and_peeling() {
        let sq = Convex::rect(0., 2., 0., 2.);
        assert_eq!(sq.clip(v(1., 0.), 0.5).area(), 1.0);
        assert!(sq.clip(v(1., 0.), -1.0).is_flat());
        assert_eq!(sq.clip(v(1., 0.), 5.0), sq);
        let hole = Convex::rect(0.5, 1., 0.5, 1.);
        let rest = sq.minus(&hole);
        assert_eq!(rest.len(), 4);
        assert_eq!(rest.iter().map(Convex::area).sum::<f64>(), 3.75);
        assert_eq!(sq.minus(&Convex::rect(3., 4., 0., 1.)), vec![sq.clone()]);
        assert!(sq.minus(&Convex::rect(-1., 3., -1., 3.)).is_empty());
        assert_eq!(uncovered(&sq, &[Convex::rect(0., 1., 0., 2.)]), 2.0);
        assert_eq!(
            uncovered(
                &sq,
                &[Convex::rect(0., 1.5, 0., 2.), Convex::rect(1., 2., 0., 2.)]
            ),
            0.0
        );
    }

    #[test]
    fn the_tolerant_polygon_tests_of_5_2() {
        let sq = Convex::rect(0., 1., 0., 1.);
        assert!(sq.contains(v(1.0 + 0.9 * T_IN, 0.5), T_IN));
        assert!(!sq.contains(v(1.0 + 1.1 * T_IN, 0.5), T_IN));
        assert!(sq.apart(&Convex::rect(1. - 1.9 * T_IN, 2., 0., 1.), T_IN));
        assert!(!sq.apart(&Convex::rect(1. - 2.1 * T_IN, 2., 0., 1.), T_IN));
        assert!(sq.apart(&Convex::rect(3., 4., 0., 1.), T_IN));
        assert!(sq.apart(&Convex::default(), T_IN));
    }

    #[test]
    fn a_ring_is_convex_within_the_tolerance() {
        let square = [v(0., 0.), v(1., 0.), v(1., 1.), v(0., 1.)];
        assert!(ring_is_convex(&square, T_IN));
        let mut clockwise = square;
        clockwise.reverse();
        assert!(!ring_is_convex(&clockwise, T_IN));
        // A corner of a neighbour taken up on an edge, a little inside it, then too far inside it.
        let dent = |d: f64| [v(0., 0.), v(0.5, d), v(1., 0.), v(1., 1.), v(0., 1.)];
        assert!(ring_is_convex(&dent(0.9 * T_IN), T_IN));
        assert!(!ring_is_convex(&dent(1.1 * T_IN), T_IN));
        // A bow tie and an L.
        assert!(!ring_is_convex(
            &[v(0., 0.), v(1., 1.), v(1., 0.), v(0., 1.)],
            T_IN
        ));
        let ell = [
            v(0., 0.),
            v(2., 0.),
            v(2., 1.),
            v(1., 1.),
            v(1., 2.),
            v(0., 2.),
        ];
        assert!(!ring_is_convex(&ell, T_IN));
        // Backtracking along an edge.
        let back = [
            v(0., 0.),
            v(0.8, 0.),
            v(0.2, 0.),
            v(1., 0.),
            v(1., 1.),
            v(0., 1.),
        ];
        assert!(!ring_is_convex(&back, T_IN));
        // Winding twice round.
        let twice: Vec<V2> = square.iter().chain(&square).copied().collect();
        assert!(!ring_is_convex(&twice, T_IN));
    }

    /// What the kernel's report says of the cells it makes: each of these is sound, or is not, for both programs.
    #[test]
    fn a_ring_is_read_as_the_kernel_reads_it() {
        // 10 m by 0.3 m with a corner 100 mm from its end, a step off the straight side: the line of the short edge
        // passes 100 steps from the far end.
        let near = |off: f64| [v(0., 0.), v(9.9, 0.), v(10., -off), v(10., 0.3), v(0., 0.3)];
        assert!(ring_is_convex(&near(-RES), T_IN) && ring_is_convex(&near(RES), T_IN));
        // Two corners closer than the tolerance, in the wrong order.
        let swapped = [
            v(0., 0.),
            v(1., 0.),
            v(1., 0.5),
            v(1. + RES, 0.5 - 9. * RES),
            v(1., 1.),
            v(0., 1.),
        ];
        assert!(ring_is_convex(&swapped, T_IN));
        // A small ring turned over by the lattice, and one too large for that.
        let over = |s: f64| [v(0., 0.), v(0., s), v(s, s), v(s, 0.)];
        assert!(ring_is_convex(&over(11. * RES), T_IN));
        assert!(!ring_is_convex(&over(13. * RES), T_IN));
        assert!(!ring_is_convex(&over(100. * RES), T_IN));
        // Several corners, each near the line between its neighbours, that make a dent together.
        let e = 0.0005;
        let deep = [
            v(0., 0.),
            v(1. - e, e),
            v(1., e),
            v(1. + e, e),
            v(2., 0.),
            v(1., 5.),
        ];
        assert!(!ring_is_convex(&deep, T_IN));
        // The dent is allowed where there is room for it, and only there.
        let dent = [v(0., 0.), v(0.5, 0.01), v(1., 0.), v(1., 1.), v(0., 1.)];
        let room = |at: usize| move |k: usize| if k == at { 0.011 } else { 0.0 };
        assert!(ring_is_convex_but(&dent, T_IN, room(1)));
        assert!(!ring_is_convex_but(&dent, T_IN, room(2)));
        assert!(!ring_is_convex_but(&dent, T_IN, |_| 0.009));
    }

    #[test]
    fn offsets_and_covers() {
        let sq = Convex::rect(1., 3., 0., 2.);
        let grown = sq.offset(|s| if s.n.x > 0.5 { 1. } else { 0. });
        assert_eq!((grown.area(), grown.extent(v(1., 0.))), (6., (1., 4.)));
        assert_eq!(sq.offset(|_| -0.5).area(), 1.);
        assert!(sq.offset(|_| -1.5).is_flat() && Convex::default().offset(|_| 1.).is_flat());
        assert!(sq.is_covered(&[Convex::rect(1. + 0.9 * T_IN, 3., 0., 2.)]));
        assert!(!sq.is_covered(&[Convex::rect(1.001, 3., 0., 2.)]));
        assert_eq!(sq.middle(), v(2., 1.));
        assert!(Convex::rect(0., 3e-6, 0., 3e-6).is_covered(&[]));
        assert!(!Convex::rect(0., 1e-3, 0., 1e-3).is_covered(&[]));
    }

    #[test]
    fn ranges_and_segments() {
        assert_eq!(spans(3., vec![(1., 3.), (0., 1.)], 0.01), Ok(()));
        assert_eq!(spans(3., vec![(0., 1.), (1.1, 3.)], 0.01), Err(1.));
        assert_eq!(spans(3., vec![], 0.01), Err(0.));
        let two = [Convex::rect(0., 1., 0., 1.), Convex::rect(1., 2., 0.5, 2.)];
        assert!(segment_inside(&two, v(0., 0.6), v(2., 0.6), 1e-6));
        assert!(segment_inside(&two, v(0., 0.), v(0., 1.), 1e-6));
        assert!(!segment_inside(&two, v(0., 0.4), v(2., 0.4), 1e-6));
        assert!(!segment_inside(&two, v(0., 0.6), v(2.1, 0.6), 1e-6));
        assert!(!segment_inside(&two, v(0.5, 0.5), v(0.5, 0.5), 1e-6));
    }

    #[test]
    fn a_simple_polygon_in_triangles() {
        let ell = [
            v(0., 0.),
            v(2., 0.),
            v(2., 1.),
            v(1., 1.),
            v(1., 2.),
            v(0., 2.),
        ];
        for turned in [false, true] {
            let mut ring = ell.to_vec();
            if turned {
                ring.reverse();
            }
            let t = triangles(&ring).unwrap();
            assert_eq!(t.iter().map(Convex::area).sum::<f64>(), 3.);
            assert!(t.iter().all(|t| in_ring(&ell, t.middle())));
        }
        // The concave pentagon of 6.11 case 17, and a point on a straight side.
        let dart = [
            v(0., 0.),
            v(4., 0.),
            v(8., 0.),
            v(8., 6.),
            v(5., 3.),
            v(0., 6.),
        ];
        let t = triangles(&dart).unwrap();
        assert!((t.iter().map(Convex::area).sum::<f64>() - 36.).abs() < 1e-12);
        assert!(in_ring(&dart, v(5., 2.)) && !in_ring(&dart, v(5., 3.5)));
        let bow = [v(0., 0.), v(2., 2.), v(2., 0.), v(0., 1.)];
        assert!(triangles(&bow).is_none());
        assert!(triangles(&[v(0., 0.), v(1., 1.), v(2., 2.)]).is_none());
    }

    proptest! {
        #[test]
        fn peeling_conserves_area(
            a in prop::collection::vec((0.0..4.0f64, 0.0..4.0f64), 3..9),
            b in prop::collection::vec((0.0..4.0f64, 0.0..4.0f64), 3..9),
        ) {
            let a = Convex::hull(a.into_iter().map(|(x, y)| v(x, y)));
            let b = Convex::hull(b.into_iter().map(|(x, y)| v(x, y)));
            let rest: f64 = a.minus(&b).iter().map(Convex::area).sum();
            prop_assert!((rest + a.intersect(&b).area() - a.area()).abs() < 1e-9);
            prop_assert!((uncovered(&a, std::slice::from_ref(&b)) - rest).abs() < 1e-12);
            prop_assert!((a.intersect(&b).area() - b.intersect(&a).area()).abs() < 1e-9);
        }

        #[test]
        fn a_hull_is_a_convex_ring_and_holds_its_points(
            a in prop::collection::vec((-4.0..4.0f64, -4.0..4.0f64), 3..12),
        ) {
            let pts: Vec<V2> = a.into_iter().map(|(x, y)| v(x, y)).collect();
            let h = Convex::hull(pts.iter().copied());
            prop_assert!(h.area() >= 0.0);
            prop_assert!(ring_is_convex(h.corners(), T_IN));
            prop_assert!(pts.iter().all(|p| h.contains(*p, 1e-12)));
        }
    }
}
