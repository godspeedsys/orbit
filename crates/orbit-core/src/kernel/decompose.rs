//! Work package: foundation. The convex pieces of a plan region with holes: "ear clipping, then merging" (5.3). The
//! orientation tests are exact, because the vertices are lattice points (5.2 rule 5). Pieces use the vertices of the path
//! and no others, so two of them that meet share a whole edge.

use std::collections::{BTreeMap, BTreeSet};

use crate::kernel::check;
use crate::kernel::path::{numbered, snap2};
use crate::kernel::poly::pairs;
use crate::kernel::tol::{RING_MAX, T_ON, WORLD_MAX};
use crate::kernel::PathError;
use crate::num::{V2, V3};
use crate::value::Path2;

type P2i = [i64; 2];

/// Twice the signed area of a triangle: positive when it runs counter-clockwise.
pub(crate) fn orient([ax, ay]: P2i, [bx, by]: P2i, [cx, cy]: P2i) -> i128 {
    let d = |p: i64, q: i64| i128::from(p) - i128::from(q);
    d(bx, ax) * d(cy, ay) - d(by, ay) * d(cx, ax)
}

/// Whether a plan point is finite and in the world.
pub(crate) fn in_plan(p: V2) -> bool {
    p.x.abs() <= WORLD_MAX && p.y.abs() <= WORLD_MAX
}

/// Whether two closed segments share a point.
pub(crate) fn segments_meet(a: P2i, b: P2i, c: P2i, d: P2i) -> bool {
    let (ca, cb) = (orient(c, d, a).signum(), orient(c, d, b).signum());
    let (ac, ad) = (orient(a, b, c).signum(), orient(a, b, d).signum());
    ca != cb && ac != ad && (ca * cb <= 0 && ac * ad <= 0)
        || ac == 0 && within(c, a, b)
        || ad == 0 && within(d, a, b)
        || ca == 0 && within(a, c, d)
        || cb == 0 && within(b, c, d)
}

/// Whether a point known to be on the line of a segment is on the segment.
fn within([px, py]: P2i, [ax, ay]: P2i, [bx, by]: P2i) -> bool {
    (ax.min(bx)..=ax.max(bx)).contains(&px) && (ay.min(by)..=ay.max(by)).contains(&py)
}

/// Whether a point is inside a ring, by the parity of the edges to its right; a point on the ring may go either way.
pub(crate) fn inside(p: P2i, ring: &[P2i]) -> bool {
    let [_, y] = p;
    pairs(ring)
        .filter(|&(a, b)| {
            let ([_, ay], [_, by]) = (a, b);
            (ay > y) != (by > y) && (orient(a, b, p) > 0) == (by > ay)
        })
        .count()
        % 2
        == 1
}

/// The convex pieces of a path's region.
pub(crate) struct Pieces {
    /// the contour's points, then each hole's
    pub pts: Vec<V2>,
    /// each piece counter-clockwise, as indices into `pts`
    pub rings: Vec<Vec<usize>>,
    /// the edges of the path, by the indices of their two ends, with their number: the contour's first
    pub edges: BTreeMap<(usize, usize), u32>,
}

/// Decomposes the region of a closed path that has been normalised (contour counter-clockwise, holes clockwise).
pub(crate) fn decompose(path: &Path2) -> Result<Pieces, PathError> {
    if !path.closed {
        return Err(PathError::Open);
    }
    let mut pts: Vec<V2> = path.pts.clone();
    let contour: Vec<usize> = (0..pts.len()).collect();
    let mut holes: Vec<Vec<usize>> = Vec::new();
    for h in &path.holes {
        let from = pts.len();
        pts.extend(h);
        holes.push((from..pts.len()).collect());
    }
    let edges: BTreeMap<(usize, usize), u32> = std::iter::once(&contour)
        .chain(&holes)
        .flat_map(|r| pairs(r))
        .zip(0u32..)
        .collect();
    let work = Work {
        at: pts.iter().map(|p| snap2(*p)).collect(),
        pts,
        edges,
        convex: stands_on_its_edges,
    };
    let rings = if holes.is_empty() && work.is_convex(&contour) {
        vec![contour]
    } else {
        let ring = work.bridge(contour, holes)?;
        let mut triangles = work.ears(ring).map_err(|e| match e {
            PathError::SelfIntersection { vertex, .. } => numbered(path, vertex, |hole, vertex| {
                PathError::SelfIntersection { hole, vertex }
            }),
            e => e,
        })?;
        work.improve(&mut triangles);
        work.merge(triangles)
    };
    Ok(Pieces {
        rings: rings.into_iter().flat_map(halved).collect(),
        pts: work.pts,
        edges: work.edges,
    })
}

/// A convex ring as pieces of at most `RING_MAX` vertices.
fn halved(ring: Vec<usize>) -> Vec<Vec<usize>> {
    if ring.len() <= RING_MAX {
        return vec![ring];
    }
    let mid = ring.len() / 2;
    let first: Vec<usize> = ring.iter().take(mid + 1).copied().collect();
    let second: Vec<usize> = ring.iter().skip(mid).chain(ring.first()).copied().collect();
    [first, second].into_iter().flat_map(halved).collect()
}

/// The convex pieces of a part of a face: a contour, counter-clockwise, with clockwise holes, as indices into `pts`. The
/// pieces are convex to within `T_IN`, since a ring on a skin is bent that much at the vertices its edges were split at
/// (5.4 step 4). Always gives pieces, whose edges other than those of the rings are each walked both ways. The flag is
/// false where the rings cross, as they can by a few lattice steps, and some pieces may be turned over.
pub(crate) fn face_pieces(
    pts: Vec<V2>,
    contour: Vec<usize>,
    holes: Vec<Vec<usize>>,
) -> (Vec<Vec<usize>>, bool) {
    let work = Work {
        at: pts.iter().map(|p| snap2(*p)).collect(),
        pts,
        edges: BTreeMap::new(),
        convex: bends_little,
    };
    if holes.is_empty() && work.is_convex(&contour) {
        return (vec![contour], true);
    }
    let cleanly = work
        .bridge(contour.clone(), holes.clone())
        .and_then(|ring| work.ears(ring));
    let clean = cleanly.is_ok();
    let mut triangles =
        cleanly.unwrap_or_else(|_| work.ears_anyhow(work.bridge_anyhow(contour, holes)));
    work.improve(&mut triangles);
    (work.merge(triangles), clean)
}

struct Work {
    pts: Vec<V2>,
    at: Vec<P2i>,
    edges: BTreeMap<(usize, usize), u32>,
    /// whether a ring that goes round once is convex enough to be a piece
    convex: fn(&[V2]) -> bool,
}

/// Whether every vertex of a ring lies to the left of each of its edges, to within `T_ON`. The lines are those of the
/// planes that will stand on the edges, so this is the condition a cell needs.
fn stands_on_its_edges(ring: &[V2]) -> bool {
    pairs(ring).all(|(a, b)| {
        (b - a)
            .normalized()
            .is_some_and(|u| ring.iter().all(|p| u.cross(*p - a) >= -T_ON))
    })
}

/// Whether no vertex is dented inward by more than `T_IN`: the test a skin piece is put to (K4).
fn bends_little(ring: &[V2]) -> bool {
    let ring: Vec<V3> = ring.iter().map(|p| p.with_z(0.0)).collect();
    check::is_convex_ring(&ring, V3::Z, |_| 0.0)
}

impl Work {
    fn p(&self, i: usize) -> P2i {
        self.at.get(i).copied().unwrap_or_default()
    }

    fn orient(&self, a: usize, b: usize, c: usize) -> i128 {
        orient(self.p(a), self.p(b), self.p(c))
    }

    /// Whether a ring goes round once and is convex enough.
    fn is_convex(&self, ring: &[usize]) -> bool {
        let at: Vec<V2> = ring
            .iter()
            .filter_map(|i| self.pts.get(*i).copied())
            .collect();
        let turn: f64 = pairs(&at)
            .zip(pairs(&at).cycle().skip(1))
            .map(|((a, b), (_, c))| {
                let (u, v) = (b - a, c - b);
                libm::atan2(u.cross(v), u.dot(v))
            })
            .sum();
        // One full turn is 6.28; two are 12.57.
        turn < 9.0 && ring.iter().collect::<BTreeSet<_>>().len() == ring.len() && (self.convex)(&at)
    }

    /// Joins the holes that touch the ring at a vertex to it there, where no bridge is needed.
    fn join_at_corners(&self, ring: &mut Vec<usize>, holes: &mut Vec<Vec<usize>>) {
        let mut h = 0;
        while let Some(hole) = holes.get(h) {
            let n = ring.len();
            let place = hole.iter().enumerate().find_map(|(i, v)| {
                let after = hole.get((i + 1) % hole.len())?;
                (0..n)
                    .filter(|k| ring.get(*k) == Some(v))
                    // Where the ring passes the vertex twice, the hole lies between the two edges of one of the passes.
                    .max_by_key(
                        |k| match (ring.get((k + n - 1) % n), ring.get((k + 1) % n)) {
                            (Some(a), Some(b)) => self.opens_to(*a, *v, *b, *after),
                            _ => false,
                        },
                    )
                    .map(|k| (i, k))
            });
            let Some((i, k)) = place else {
                h += 1;
                continue;
            };
            let mut hole = holes.remove(h);
            hole.rotate_left(i);
            let tail = ring.split_off(k);
            ring.extend(hole.into_iter().chain(tail));
            // The ring has new vertices, which a hole passed over before may touch.
            h = 0;
        }
    }

    /// Whether the corner of a counter-clockwise ring from `prev` over `w` to `next` has `v` between its two edges.
    fn opens_to(&self, prev: usize, w: usize, next: usize, v: usize) -> bool {
        let sides = (self.orient(prev, w, v) > 0, self.orient(w, next, v) > 0);
        if self.orient(prev, w, next) > 0 {
            sides.0 && sides.1
        } else {
            sides.0 || sides.1
        }
    }

    /// Joins the holes to the contour by the shortest free bridges, giving one ring that walks each bridge both ways.
    fn bridge(
        &self,
        mut ring: Vec<usize>,
        mut holes: Vec<Vec<usize>>,
    ) -> Result<Vec<usize>, PathError> {
        self.join_at_corners(&mut ring, &mut holes);
        while !holes.is_empty() {
            let mut options: Vec<(i128, usize, usize, usize)> = Vec::new();
            for (h, hole) in holes.iter().enumerate() {
                for (i, &v) in hole.iter().enumerate() {
                    for (k, &w) in ring.iter().enumerate() {
                        let ([vx, vy], [wx, wy]) = (self.p(v), self.p(w));
                        let (dx, dy) = (i128::from(vx - wx), i128::from(vy - wy));
                        options.push((dx * dx + dy * dy, h, i, k));
                    }
                }
            }
            options.sort_unstable();
            let free = options
                .into_iter()
                .find(|&(_, h, i, k)| self.is_free(&ring, &holes, h, i, k));
            let Some((_, h, i, k)) = free else {
                return Err(PathError::HoleOutside { hole: 0, vertex: 0 });
            };
            let mut hole = holes.remove(h);
            hole.rotate_left(i);
            hole.extend(hole.first().copied());
            let w = ring.get(k).copied();
            let tail = ring.split_off((k + 1).min(ring.len()));
            ring.extend(hole.into_iter().chain(w).chain(tail));
        }
        Ok(ring)
    }

    /// Joins each hole to the ring at the nearest vertex, whatever lies between.
    fn bridge_anyhow(&self, mut ring: Vec<usize>, mut holes: Vec<Vec<usize>>) -> Vec<usize> {
        self.join_at_corners(&mut ring, &mut holes);
        for mut hole in holes {
            let gap = |i: usize, k: usize| {
                let (v, w) = (hole.get(i).copied(), ring.get(k).copied());
                let at = |x: Option<usize>| x.and_then(|x| self.pts.get(x)).copied();
                let d = at(v).unwrap_or(V2::ZERO) - at(w).unwrap_or(V2::ZERO);
                d.dot(d)
            };
            let nearest = (0..hole.len())
                .flat_map(|i| (0..ring.len()).map(move |k| (i, k)))
                .min_by(|a, b| gap(a.0, a.1).total_cmp(&gap(b.0, b.1)));
            let Some((i, k)) = nearest else { continue };
            hole.rotate_left(i);
            hole.extend(hole.first().copied());
            let w = ring.get(k).copied();
            let tail = ring.split_off((k + 1).min(ring.len()));
            ring.extend(hole.into_iter().chain(w).chain(tail));
        }
        ring
    }

    /// Cuts a ring that has no clean ears into triangles all the same, each time at the corner whose triangle holds the
    /// other vertices least deep and turns left most.
    fn ears_anyhow(&self, mut ring: Vec<usize>) -> Vec<[usize; 3]> {
        let mut out = Vec::with_capacity(ring.len());
        while ring.len() >= 3 {
            let n = ring.len();
            let best = (0..n)
                .filter_map(|k| {
                    let v = |k: usize| ring.get(k % n).copied();
                    let t = [v(k + n - 1)?, v(k)?, v(k + 1)?];
                    Some((self.depth_of_others(&ring, &t), k, t))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let Some((_, k, t)) = best else { break };
            let [a, b, c] = t;
            if a != b && b != c && c != a {
                out.push(t);
            }
            ring.remove(k);
        }
        out
    }

    /// How bad an ear a corner is: how deep inside it the deepest other vertex is, and how far it turns right.
    fn depth_of_others(&self, ring: &[usize], &[a, b, c]: &[usize; 3]) -> f64 {
        let p = |i: usize| self.pts.get(i).copied().unwrap_or(V2::ZERO);
        let left = |u: usize, v: usize, w: usize| {
            (p(v) - p(u))
                .normalized()
                .map_or(0.0, |along| along.cross(p(w) - p(u)))
        };
        let height = left(a, b, c).min(left(b, c, a)).min(left(c, a, b));
        ring.iter()
            .filter(|v| ![a, b, c].contains(v))
            .map(|&v| left(a, b, v).min(left(b, c, v)).min(left(c, a, v)))
            .fold(0.0, f64::max)
            - height.min(0.0)
    }

    /// Whether the straight line from vertex `i` of a hole to place `k` of the ring touches nothing on its way, and
    /// arrives between the two edges of the ring at that place.
    fn is_free(&self, ring: &[usize], holes: &[Vec<usize>], h: usize, i: usize, k: usize) -> bool {
        let n = ring.len();
        let (Some(&v), Some(&w)) = (holes.get(h).and_then(|r| r.get(i)), ring.get(k)) else {
            return false;
        };
        let (Some(&prev), Some(&next)) = (ring.get((k + n - 1) % n), ring.get((k + 1) % n)) else {
            return false;
        };
        self.opens_to(prev, w, next, v)
            && std::iter::once(ring)
                .chain(holes.iter().map(Vec::as_slice))
                .flat_map(pairs)
                .all(|(a, b)| {
                    let shared = |x: usize| x == v || x == w;
                    match (shared(a), shared(b)) {
                        (false, false) => {
                            !segments_meet(self.p(v), self.p(w), self.p(a), self.p(b))
                        }
                        // An edge that starts at an end of the bridge must not run along it.
                        (true, false) => !self.lies_along(v, w, b),
                        (false, true) => !self.lies_along(v, w, a),
                        (true, true) => true,
                    }
                })
    }

    fn lies_along(&self, v: usize, w: usize, x: usize) -> bool {
        self.orient(v, w, x) == 0 && within(self.p(x), self.p(v), self.p(w))
    }

    /// Cuts the ring into triangles, one ear at a time.
    fn ears(&self, mut ring: Vec<usize>) -> Result<Vec<[usize; 3]>, PathError> {
        let mut out = Vec::with_capacity(ring.len());
        // Where the last ear was: going on from there spreads the cuts round the ring.
        let mut from = 0;
        while ring.len() > 3 {
            let n = ring.len();
            let corner = |k: usize| {
                let v = |k: usize| ring.get(k % n).copied();
                Some([v(k + n - 1)?, v(k)?, v(k + 1)?])
            };
            // Two vertices of a face, one above the other in the direction of its normal, can be one point of the plane, and
            // so the ring can run out along a line and back. No ear fits round that, so it goes first, with triangles that
            // have no area.
            let doubled = (0..n).find_map(|k| {
                let t = corner(k)?;
                let [a, b, c] = t;
                let folds = || {
                    let ([ax, ay], [bx, by], [cx, cy]) = (self.p(a), self.p(b), self.p(c));
                    let d = |p: i64, q: i64| i128::from(p) - i128::from(q);
                    d(bx, ax) * d(cx, bx) + d(by, ay) * d(cy, by) <= 0 && self.orient(a, b, c) == 0
                };
                (a != b && b != c && a != c && folds()).then_some((k, t))
            });
            let ear = doubled.or_else(|| {
                (0..n)
                    .map(|j| (from + j) % n)
                    .find_map(|k| corner(k).filter(|t| self.is_ear(&ring, t)).map(|t| (k, t)))
            });
            let Some((k, t)) = ear else {
                let vertex = ring.first().copied().unwrap_or(0);
                return Err(PathError::SelfIntersection { hole: None, vertex });
            };
            out.push(t);
            ring.remove(k);
            from = k;
        }
        match *ring.as_slice() {
            [a, b, c] if self.orient(a, b, c) > 0 => out.push([a, b, c]),
            _ => {
                return Err(PathError::SelfIntersection {
                    hole: None,
                    vertex: 0,
                })
            }
        }
        Ok(out)
    }

    /// Whether a corner can be cut off: it turns left and no other vertex is in it or on its edges.
    fn is_ear(&self, ring: &[usize], &[a, b, c]: &[usize; 3]) -> bool {
        self.orient(a, b, c) > 0
            && ring.iter().all(|&v| {
                v == a
                    || v == b
                    || v == c
                    || self.orient(a, b, v) < 0
                    || self.orient(b, c, v) < 0
                    || self.orient(c, a, v) < 0
            })
    }

    /// Swaps the diagonals of neighbouring triangles until each is the better of the two (Delaunay's rule), which keeps
    /// thin triangles only where the path itself forces them.
    fn improve(&self, triangles: &mut [[usize; 3]]) {
        for _ in 0..triangles.len() * 2 {
            let mut owner: BTreeMap<(usize, usize), (usize, usize)> = BTreeMap::new();
            for (t, &[a, b, c]) in triangles.iter().enumerate() {
                owner.extend([((a, b), (t, c)), ((b, c), (t, a)), ((c, a), (t, b))]);
            }
            let mut touched = BTreeSet::new();
            for (&(a, b), &(t, c)) in &owner {
                if a > b || self.edges.contains_key(&(a, b)) || self.edges.contains_key(&(b, a)) {
                    continue;
                }
                let Some(&(u, d)) = owner.get(&(b, a)) else {
                    continue;
                };
                if touched.contains(&t) || touched.contains(&u) || !self.in_circle(a, b, c, d) {
                    continue;
                }
                if self.orient(a, d, c) > 0 && self.orient(d, b, c) > 0 {
                    if let Some(slot) = triangles.get_mut(t) {
                        *slot = [a, d, c];
                    }
                    if let Some(slot) = triangles.get_mut(u) {
                        *slot = [d, b, c];
                    }
                    touched.extend([t, u]);
                }
            }
            if touched.is_empty() {
                return;
            }
        }
    }

    /// Whether `d` is clearly inside the circle through the counter-clockwise triangle `a b c`.
    fn in_circle(&self, a: usize, b: usize, c: usize, d: usize) -> bool {
        let p = |i: usize| self.pts.get(i).copied().unwrap_or(V2::ZERO);
        let o = p(d);
        let [a, b, c] = [a, b, c].map(|i| p(i) - o);
        let (la, lb, lc) = (a.dot(a), b.dot(b), c.dot(c));
        let det = la * b.cross(c) + lb * c.cross(a) + lc * a.cross(b);
        det > 1.0e-9 * (la + lb + lc) * (la + lb + lc)
    }

    /// Joins pieces across a diagonal wherever the result is convex, the diagonals of the thinnest triangles first.
    fn merge(&self, triangles: Vec<[usize; 3]>) -> Vec<Vec<usize>> {
        let mut rings: Vec<Option<Vec<usize>>> = Vec::with_capacity(triangles.len());
        let mut owner: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        let mut thinness: BTreeMap<(usize, usize), f64> = BTreeMap::new();
        for (t, tri) in triangles.iter().enumerate() {
            let width = self.triangle_width(tri);
            for (a, b) in pairs(tri) {
                owner.insert((a, b), t);
                let w = thinness.entry((a.min(b), a.max(b))).or_insert(width);
                *w = w.min(width);
            }
            rings.push(Some(tri.to_vec()));
        }
        let mut diagonals: Vec<((usize, usize), f64)> = thinness
            .into_iter()
            .filter(|((a, b), _)| owner.contains_key(&(*a, *b)) && owner.contains_key(&(*b, *a)))
            .collect();
        diagonals.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        for ((a, b), _) in diagonals {
            let (Some(&i), Some(&j)) = (owner.get(&(a, b)), owner.get(&(b, a))) else {
                continue;
            };
            let both = (
                rings.get(i).cloned().flatten(),
                rings.get(j).cloned().flatten(),
            );
            let (Some(mut p), Some(mut q)) = both else {
                continue;
            };
            // `p` from b round to a, then `q` from after a round to before b.
            if i == j || !turn_to(&mut p, b) || !turn_to(&mut q, a) {
                continue;
            }
            p.extend(q.iter().skip(1).take(q.len().saturating_sub(2)));
            let distinct: BTreeSet<usize> = p.iter().copied().collect();
            if distinct.len() != p.len() || !self.is_convex(&p) {
                continue;
            }
            for e in pairs(&p) {
                owner.insert(e, i);
            }
            if let Some(slot) = rings.get_mut(j) {
                *slot = None;
            }
            if let Some(slot) = rings.get_mut(i) {
                *slot = Some(p);
            }
        }
        rings.into_iter().flatten().collect()
    }

    fn triangle_width(&self, &[a, b, c]: &[usize; 3]) -> f64 {
        let p = |i: usize| self.pts.get(i).copied().unwrap_or(V2::ZERO);
        let (a, b, c) = (p(a), p(b), p(c));
        let longest = (b - a).length().max((c - b).length()).max((a - c).length());
        (b - a).cross(c - a) / longest
    }
}

/// Rotates a ring so that it starts at `v`; false when it does not hold `v`.
fn turn_to(ring: &mut [usize], v: usize) -> bool {
    match ring.iter().position(|x| *x == v) {
        Some(k) => {
            ring.rotate_left(k);
            true
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orientation_is_exact_at_the_ends_of_the_world() {
        let m = 1i64 << 33;
        assert_eq!(orient([-m, -m], [m, m], [m, m]), 0);
        assert!(orient([-m, -m], [m, m - 1], [m, m]) > 0);
        assert!(orient([-m, -m], [m, m], [m, m - 1]) < 0);
        // One step off a line 16 km long, where an f64 product has no bit left for it.
        assert_eq!(orient([-m, -m], [m, m], [0, 1]), i128::from(2 * m));
    }

    #[test]
    fn segments_that_meet() {
        let s = |a, b, c, d| {
            let all = [
                segments_meet(a, b, c, d),
                segments_meet(b, a, c, d),
                segments_meet(c, d, a, b),
                segments_meet(d, c, b, a),
            ];
            assert!(all.iter().all(|x| *x == all[0]), "the same in any order");
            all[0]
        };
        assert!(s([0, 0], [4, 4], [0, 4], [4, 0]), "crossing");
        assert!(s([0, 0], [4, 0], [2, 0], [2, 5]), "a foot on the other");
        assert!(s([0, 0], [4, 0], [4, 0], [9, 9]), "a shared end");
        assert!(s([0, 0], [4, 0], [3, 0], [9, 0]), "overlapping on one line");
        assert!(!s([0, 0], [4, 0], [5, 0], [9, 0]), "apart on one line");
        assert!(!s([0, 0], [4, 0], [0, 1], [4, 1]), "parallel");
        assert!(!s([0, 0], [4, 0], [5, -1], [5, 1]), "beyond the end");
        assert!(!s([0, 0], [4, 0], [2, 1], [2, 5]), "short of it");
    }

    #[test]
    fn points_inside_a_ring() {
        let ring = [[0, 0], [6, 0], [6, 3], [3, 3], [3, 5], [0, 5]];
        for (p, within) in [
            ([1, 1], true),
            ([5, 2], true),
            ([1, 4], true),
            ([4, 4], false),
            ([-1, 3], false),
            ([7, 3], false),
            ([2, 9], false),
        ] {
            assert_eq!(inside(p, &ring), within, "{p:?}");
        }
    }

    #[test]
    fn a_ring_too_long_for_one_cell_becomes_several() {
        for n in [3, RING_MAX, RING_MAX + 1, 5 * RING_MAX] {
            let parts = halved((0..n).collect());
            assert!(
                parts.iter().all(|p| (3..=RING_MAX).contains(&p.len())),
                "{n}"
            );
            // Each further part repeats the two ends of the chord it was cut along.
            let sum: usize = parts.iter().map(Vec::len).sum();
            assert_eq!(sum, n + 2 * (parts.len() - 1), "{n}");
        }
        assert_eq!(halved((0..RING_MAX).collect()).len(), 1);
    }

    fn at(pts: &[(f64, f64)]) -> Vec<V2> {
        pts.iter().map(|&(x, y)| V2::new(x, y)).collect()
    }

    /// The directed edges of rings, less those that are walked both ways.
    fn border(rings: &[Vec<usize>]) -> BTreeSet<(usize, usize)> {
        let all: Vec<(usize, usize)> = rings.iter().flat_map(|r| pairs(r)).collect();
        all.iter()
            .copied()
            .filter(|(a, b)| !all.contains(&(*b, *a)))
            .collect()
    }

    #[test]
    fn a_face_that_is_bent_a_little_is_one_piece() {
        let step = crate::num::RES;
        let bent = |by: f64| at(&[(0.0, 0.0), (2.0, by), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)]);
        assert_eq!(
            face_pieces(bent(20.0 * step), (0..5).collect(), vec![])
                .0
                .len(),
            1
        );
        assert_eq!(
            face_pieces(bent(200.0 * step), (0..5).collect(), vec![])
                .0
                .len(),
            2
        );
    }

    #[test]
    fn a_face_with_a_hole_keeps_its_border() {
        let pts = at(&[
            (0.0, 0.0),
            (4.0, 0.0),
            (4.0, 3.0),
            (0.0, 3.0),
            (1.0, 1.0),
            (1.0, 2.0),
            (2.0, 2.0),
            (2.0, 1.0),
        ]);
        let rings = [vec![0, 1, 2, 3], vec![4, 5, 6, 7]];
        let (pieces, clean) = face_pieces(pts, rings[0].clone(), vec![rings[1].clone()]);
        assert!(clean);
        assert_eq!(border(&pieces), border(&rings));
        assert!(pieces.len() <= 5, "{}", pieces.len());
    }

    #[test]
    fn rings_that_cross_are_still_cut_up_with_their_border_kept() {
        // A bow tie, and a hole that reaches out of its contour.
        let bow = at(&[(0.0, 0.0), (1.0, 1.0), (1.0, 0.0), (0.0, 1.0)]);
        let (pieces, clean) = face_pieces(bow, vec![0, 1, 2, 3], vec![]);
        assert!(!clean);
        assert_eq!(border(&pieces), border(&[vec![0, 1, 2, 3]]));
        let pts = at(&[
            (0.0, 0.0),
            (4.0, 0.0),
            (4.0, 3.0),
            (0.0, 3.0),
            (1.0, 1.0),
            (1.0, 5.0),
            (2.0, 5.0),
            (2.0, 1.0),
        ]);
        let rings = [vec![0, 1, 2, 3], vec![4, 5, 6, 7]];
        let (pieces, clean) = face_pieces(pts, rings[0].clone(), vec![rings[1].clone()]);
        assert!(!clean);
        assert_eq!(border(&pieces), border(&rings));
    }
}
