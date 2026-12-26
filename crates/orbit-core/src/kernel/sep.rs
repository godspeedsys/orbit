//! Work package: foundation. Implements `Separation` (5.1) and the narrow phase of 12.4 behind `separate` (5.3).

use serde::{Deserialize, Serialize};

use crate::kernel::poly::pairs;
use crate::kernel::tol::{FP_BOUND, PARALLEL, RES, TOL, T_SEP};
use crate::kernel::Cell;
use crate::num::{Plane, V3};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Separation {
    Apart(Plane),
    Overlap { centre: V3, radius: f64 },
    Undecided,
}

/// The narrow phase: "a separating plane, a witness ball, or undecided". Sections 5.3 and 12.4.
///
/// `Apart(p)`: `a` lies below `p` and `b` above it, with an apparent overlap of at most `TOL` between them. `Overlap`: a
/// ball of radius `T_SEP / 2` or more inside every plane of both. Both hold with `FP_BOUND` to spare.
pub fn separate(a: &Cell, b: &Cell) -> Separation {
    if a.verts.is_empty() || b.verts.is_empty() {
        return Separation::Undecided;
    }
    // The planes the cells already have certify every contact between flat faces.
    let own = a
        .planes
        .iter()
        .map(|p| p.n)
        .chain(b.planes.iter().map(|p| -p.n));
    let mut best = Best::default();
    own.for_each(|n| best.try_axis(a, b, n));
    if let Some(p) = best.plane() {
        return Separation::Apart(p);
    }
    let (ea, eb) = (edge_directions(a), edge_directions(b));
    for u in &ea {
        for v in &eb {
            if let Some(n) = u
                .cross(*v)
                .normalized()
                .filter(|_| u.cross(*v).length() > PARALLEL)
            {
                best.try_axis(a, b, n);
                best.try_axis(a, b, -n);
            }
        }
    }
    if let Some(p) = best.plane() {
        return Separation::Apart(p);
    }

    let planes: Vec<Plane> = a.planes.iter().chain(&b.planes).copied().collect();
    let (ba, bb) = (a.aabb(), b.aabb());
    let start = V3::new(
        ba.min.x.max(bb.min.x) + ba.max.x.min(bb.max.x),
        ba.min.y.max(bb.min.y) + ba.max.y.min(bb.max.y),
        ba.min.z.max(bb.min.z) + ba.max.z.min(bb.max.z),
    ) / 2.0;
    let (centre, radius) = largest_ball(&planes, start);
    // `largest_ball` keeps `FP_BOUND` clear of the planes that touch the ball, which is just what the checker asks (12.2).
    // The rounding of its own sums must not decide, so the ball stated is a little smaller, and its radius a little more
    // than the least.
    let radius = radius - FP_BOUND;
    if radius - FP_BOUND >= T_SEP / 2.0 {
        Separation::Overlap { centre, radius }
    } else {
        Separation::Undecided
    }
}

/// The axis of greatest separation so far: its direction from `a` to `b`, the far end of `a` and the near end of `b`.
struct Best {
    n: V3,
    a_max: f64,
    b_min: f64,
}

impl Default for Best {
    fn default() -> Best {
        Best {
            n: V3::Z,
            a_max: f64::INFINITY,
            b_min: f64::NEG_INFINITY,
        }
    }
}

impl Best {
    fn try_axis(&mut self, a: &Cell, b: &Cell, n: V3) {
        let (a_max, b_min) = (a.extent(n).1, b.extent(n).0);
        if a_max - b_min < self.a_max - self.b_min {
            *self = Best { n, a_max, b_min };
        }
    }

    /// The certificate, when the overlap along the axis is at most `TOL`: the plane midway between the two.
    fn plane(&self) -> Option<Plane> {
        (self.a_max - self.b_min <= TOL - FP_BOUND).then(|| Plane {
            n: self.n,
            d: (self.a_max + self.b_min) / 2.0,
        })
    }
}

/// The directions of a cell's edges, one for each set of parallel ones. Two edges count as parallel when the lattice
/// cannot tell their directions apart.
fn edge_directions(c: &Cell) -> Vec<V3> {
    let mut out: Vec<V3> = Vec::new();
    for f in &c.faces {
        let ring: Vec<V3> = c.ring(f).map(|v| v.to_v3()).collect();
        for (p, q) in pairs(&ring) {
            let along = q - p;
            let Some(d) = along.normalized() else {
                continue;
            };
            let blur = RES / along.length();
            if out.iter().all(|o| o.cross(d).length() > blur) {
                out.push(d);
            }
        }
    }
    out
}

/// The centre and the radius of the largest ball inside all the half-spaces: the linear programme "greatest `r` with
/// `n·x + r <= d` for every plane", solved by walking from `start` along the edges of its feasible set, always upward and
/// always to the first plane in the way. The answer is feasible wherever the walk stops; the radius is measured at the
/// end, less `FP_BOUND`, and is negative when the half-spaces share no point.
pub(crate) fn largest_ball(planes: &[Plane], start: V3) -> (V3, f64) {
    let slack = |x: V3| {
        planes
            .iter()
            .map(|p| -p.distance(x))
            .fold(f64::INFINITY, f64::min)
    };
    let mut x = start;
    let mut r = slack(x);
    let mut active: Vec<usize> = Vec::new();
    // Far more steps than any pair of cells takes; a cycle among tied planes ends here with a ball that is still valid.
    for _ in 0..8 * planes.len() + 64 {
        let rows: Vec<[f64; 4]> = active
            .iter()
            .filter_map(|i| planes.get(*i))
            .map(|p| [p.n.x, p.n.y, p.n.z, 1.0])
            .collect();
        let up = climb(&rows);
        let along = |p: &Plane| p.n.dot(V3::new(up[0], up[1], up[2])) + up[3];
        if up[3] <= 1.0e-12 {
            // No way up while all the active planes hold: let go of one that pulls downward, the smallest index first.
            let weights = weights(&rows);
            let worst = active
                .iter()
                .zip(&weights)
                .filter(|(_, w)| **w < -1.0e-12)
                .map(|(i, _)| *i)
                .min();
            match worst {
                Some(i) => active.retain(|j| *j != i),
                None => break,
            }
            continue;
        }
        let hit = planes
            .iter()
            .enumerate()
            .filter(|(i, p)| !active.contains(i) && along(p) > 1.0e-12)
            .map(|(i, p)| (((-p.distance(x) - r) / along(p)).max(0.0), i))
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let Some((t, i)) = hit else { break };
        x += V3::new(up[0], up[1], up[2]) * t;
        r += up[3] * t;
        active.push(i);
    }
    (x, slack(x) - FP_BOUND)
}

fn dot4(a: &[f64; 4], b: &[f64; 4]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn less(a: [f64; 4], k: f64, b: &[f64; 4]) -> [f64; 4] {
    let [a0, a1, a2, a3] = a;
    let [b0, b1, b2, b3] = *b;
    [a0 - k * b0, a1 - k * b1, a2 - k * b2, a3 - k * b3]
}

/// The direction in which `r` grows fastest while the rows stay tight: `(0, 0, 0, 1)` less its part along the rows.
fn climb(rows: &[[f64; 4]]) -> [f64; 4] {
    let mut basis: Vec<[f64; 4]> = Vec::with_capacity(rows.len());
    for row in rows {
        // Twice is enough to keep the basis orthogonal.
        let v = basis
            .iter()
            .chain(&basis)
            .fold(*row, |v, q| less(v, dot4(&v, q), q));
        let l = dot4(&v, &v).sqrt();
        if l > PARALLEL {
            basis.push(v.map(|c| c / l));
        }
    }
    basis
        .iter()
        .chain(&basis)
        .fold([0.0, 0.0, 0.0, 1.0], |v, q| less(v, dot4(&v, q), q))
}

/// The weights with which the rows add up to `(0, 0, 0, 1)`, in the least-squares sense: the normal equations, one for
/// each row (at most four).
fn weights(rows: &[[f64; 4]]) -> Vec<f64> {
    let n = rows.len();
    // Gaussian elimination on the augmented Gram matrix, with the pivot on the diagonal: it is positive definite,
    // because every row was added along a direction the others left free.
    let mut m: Vec<Vec<f64>> = rows
        .iter()
        .map(|a| {
            let [.., last] = *a;
            rows.iter().map(|b| dot4(a, b)).chain([last]).collect()
        })
        .collect();
    for k in 0..n {
        let Some(pivot) = m.get(k).cloned() else {
            continue;
        };
        let p = pivot.get(k).copied().unwrap_or(1.0);
        for (i, row) in m.iter_mut().enumerate() {
            let f = row.get(k).copied().unwrap_or(0.0) / p;
            if i != k && f.is_finite() {
                for (c, q) in row.iter_mut().zip(&pivot) {
                    *c -= f * q;
                }
            }
        }
    }
    m.iter()
        .enumerate()
        .map(|(k, row)| {
            let (p, v) = (row.get(k).copied(), row.last().copied());
            p.zip(v).map_or(0.0, |(p, v)| v / p)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn plane(n: [f64; 3], d: f64) -> Plane {
        let n = V3::new(n[0], n[1], n[2]).normalized().unwrap();
        Plane { n, d }
    }

    fn cube(half: f64) -> Vec<Plane> {
        [V3::X, V3::Y, V3::Z]
            .into_iter()
            .flat_map(|n| [Plane { n, d: half }, Plane { n: -n, d: half }])
            .collect()
    }

    /// The largest ball by trying every four planes that could touch it: slow, and independent of the walk.
    fn by_trial(planes: &[Plane]) -> f64 {
        let k = planes.len();
        let mut best = f64::NEG_INFINITY;
        for a in 0..k {
            for b in a + 1..k {
                for c in b + 1..k {
                    for d in c + 1..k {
                        let of = [a, b, c, d].map(|i| planes[i]);
                        // n·x + r = d for each: subtract the first, solve for x with r as a parameter.
                        let m = [1, 2, 3].map(|i: usize| of[i].n - of[0].n);
                        let det = m[0].cross(m[1]).dot(m[2]);
                        if det.abs() < 1e-9 {
                            continue;
                        }
                        let e = [1, 2, 3].map(|i: usize| of[i].d - of[0].d);
                        let x = (m[1].cross(m[2]) * e[0]
                            + m[2].cross(m[0]) * e[1]
                            + m[0].cross(m[1]) * e[2])
                            / det;
                        let r = -of[0].distance(x);
                        if planes.iter().all(|p| p.distance(x) + r <= 1e-7) {
                            best = best.max(r);
                        }
                    }
                }
            }
        }
        best
    }

    #[test]
    fn the_ball_in_a_cube_is_found_from_anywhere() {
        for start in [
            V3::ZERO,
            V3::new(0.9, -0.3, 0.2),
            V3::new(50.0, 7.0, -900.0),
        ] {
            let (x, r) = largest_ball(&cube(1.0), start);
            assert!((r - 1.0).abs() < 1e-8, "from {start:?}: {r}");
            assert!(x.length() < 1e-8);
        }
    }

    #[test]
    fn half_spaces_without_a_common_point_have_a_negative_ball() {
        let mut planes = cube(1.0);
        planes.push(plane([1.0, 0.0, 0.0], -2.0));
        // x >= -1 and x <= -2: half a metre short on each side.
        let (_, r) = largest_ball(&planes, V3::ZERO);
        assert!((r + 0.5).abs() < 1e-8, "{r}");
    }

    #[test]
    fn repeated_and_tied_planes_do_not_hold_the_walk_up() {
        let mut planes = cube(1.0);
        planes.extend(cube(1.0));
        planes.extend(cube(1.0));
        for s in [-1.0, 1.0] {
            for t in [-1.0, 1.0] {
                planes.push(plane([s, t, 0.0], 1.0));
                planes.push(plane([s, 0.0, t], 1.0));
            }
        }
        let (_, r) = largest_ball(&planes, V3::new(0.5, 0.5, 0.5));
        assert!((r - 1.0).abs() < 1e-8, "{r}");
    }

    proptest! {
        #[test]
        fn the_walk_finds_the_ball_that_trial_finds(
            cuts in proptest::collection::vec(([-1.0..1.0f64, -1.0..1.0, -1.0..1.0], -0.5..1.0f64), 0..6),
            start in [-2.0..2.0f64, -2.0..2.0, -2.0..2.0],
        ) {
            let mut planes = cube(1.0);
            for (n, d) in cuts {
                prop_assume!(V3::new(n[0], n[1], n[2]).length() > 0.1);
                planes.push(plane(n, d));
            }
            let (x, r) = largest_ball(&planes, V3::new(start[0], start[1], start[2]));
            prop_assert!(planes.iter().all(|p| p.distance(x) + r <= 0.0));
            let known = by_trial(&planes);
            // A trial needs four independent planes; the ball between two parallel ones alone may slide.
            if known.is_finite() {
                prop_assert!((r - known).abs() < 1e-6, "{} for {}", r, known);
            }
        }
    }
}
