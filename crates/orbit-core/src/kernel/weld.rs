//! Work package: foundation. Implements welding, step 1 of 5.4, within the budget of 5.2: vertices that cells reached
//! through different planes, a lattice step or two apart, become one.

use std::collections::BTreeMap;

use crate::kernel::tol::{RES, T_ON};
use crate::num::P3i;

/// `T_ON` in lattice steps: the Chebyshev distance within which two vertices are the same.
const REACH: i64 = (T_ON / RES) as i64;

/// Points after welding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Welded {
    /// the representatives, in lexicographic order
    pub verts: Vec<P3i>,
    /// for each point given, the index of its representative
    pub of: Vec<u32>,
}

/// The root of `i` in a forest of parents.
pub(crate) fn find(parent: &mut [usize], mut i: usize) -> usize {
    while let Some(&p) = parent.get(i) {
        if p == i {
            break;
        }
        let up = parent.get(p).copied().unwrap_or(p);
        if let Some(slot) = parent.get_mut(i) {
            *slot = up;
        }
        i = up;
    }
    i
}

/// Joins the trees of `i` and `j`; the smaller root stays the root.
pub(crate) fn join(parent: &mut [usize], i: usize, j: usize) {
    let (i, j) = (find(parent, i), find(parent, j));
    if let Some(slot) = parent.get_mut(i.max(j)) {
        *slot = i.min(j);
    }
}

/// "Vertices within `T_ON` of one another (found with a spatial hash) are replaced by one representative, the
/// lexicographically smallest lattice point of the cluster." Section 5.4 step 1. The result does not depend on the order of
/// the points.
///
/// A cluster wider than `2·T_ON` in some coordinate is `E-INTERNAL` in the spec. But cuts 4 to 6 lattice steps apart do
/// make one, a chain of vertices each the same as the next. It is divided: its smallest point stands for all within
/// `2·T_ON` of it, the smallest left over for those near that, and so on. No vertex then moves further than the budget of
/// 5.2 allows, and the skin does not need vertices that are close together to be one.
pub fn weld(points: &[P3i]) -> Welded {
    let mut distinct = points.to_vec();
    distinct.sort_unstable();
    distinct.dedup();

    // Two points within reach are in the same bucket or in neighbouring ones.
    let bucket = |p: &P3i| p.0.map(|c| c.div_euclid(REACH));
    let mut hash: BTreeMap<[i64; 3], Vec<usize>> = BTreeMap::new();
    for (i, p) in distinct.iter().enumerate() {
        hash.entry(bucket(p)).or_default().push(i);
    }
    let mut parent: Vec<usize> = (0..distinct.len()).collect();
    for (i, p) in distinct.iter().enumerate() {
        let [x, y, z] = bucket(p);
        for (dx, dy) in (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| (dx, dy))) {
            for (_, near) in hash.range([x + dx, y + dy, z - 1]..=[x + dx, y + dy, z + 1]) {
                for &j in near.iter().filter(|j| **j > i) {
                    if distinct
                        .get(j)
                        .is_some_and(|q| p.chebyshev(*q) <= REACH.unsigned_abs())
                    {
                        join(&mut parent, i, j);
                    }
                }
            }
        }
    }

    // The points of each cluster in order, and the clusters in the order of their first points.
    let mut clusters: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..distinct.len() {
        clusters.entry(find(&mut parent, i)).or_default().push(i);
    }
    // For each point, the one that stands for it.
    let mut stands: Vec<usize> = (0..distinct.len()).collect();
    for mut left in clusters.into_values() {
        while let Some(&first) = left.first() {
            let Some(&f) = distinct.get(first) else { break };
            left.retain(|&i| {
                let near = distinct
                    .get(i)
                    .is_some_and(|p| p.chebyshev(f) <= 2 * REACH.unsigned_abs());
                if let Some(slot) = stands.get_mut(i).filter(|_| near) {
                    *slot = first;
                }
                !near
            });
        }
    }
    // The first of a cluster comes before the rest, so its number is known when theirs is asked for.
    let mut verts: Vec<P3i> = Vec::new();
    let mut number: Vec<u32> = Vec::with_capacity(distinct.len());
    for (i, (p, &first)) in distinct.iter().zip(&stands).enumerate() {
        if first == i {
            number.push(verts.len() as u32);
            verts.push(*p);
        } else {
            number.push(number.get(first).copied().unwrap_or(0));
        }
    }
    let of = points
        .iter()
        .map(|p| {
            distinct
                .binary_search(p)
                .ok()
                .and_then(|i| number.get(i).copied())
                .unwrap_or(0)
        })
        .collect();
    Welded { verts, of }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn at(p: [i64; 3]) -> P3i {
        P3i(p)
    }

    #[test]
    fn points_within_t_on_become_the_smallest_of_them() {
        assert_eq!(REACH, 3);
        let far = at([9, 0, 0]);
        let points = [
            at([3, 3, -3]),
            far,
            at([0, 0, 0]),
            at([0, 0, 0]),
            at([1, -2, 5]),
        ];
        let w = weld(&points);
        // The third coordinate of the last point is 5 from the origin and 8 from the first point.
        assert_eq!(w.verts, vec![at([0, 0, 0]), at([1, -2, 5]), far]);
        assert_eq!(w.of, vec![0, 2, 0, 0, 1]);
        assert_eq!(weld(&[]).verts, vec![]);
    }

    #[test]
    fn a_step_of_four_is_not_welded_on_any_axis() {
        for axis in 0..3 {
            for (step, one) in [(3, true), (4, false), (-3, true), (-4, false)] {
                let mut q = [100, -100, 7];
                q[axis] += step;
                let w = weld(&[at([100, -100, 7]), at(q)]);
                assert_eq!(w.verts.len() == 1, one, "{axis} {step}");
            }
        }
    }

    #[test]
    fn a_cluster_wider_than_six_steps_is_divided() {
        let row = |n: i64| (0..n).map(|i| at([5, 3 * i, 0])).collect::<Vec<_>>();
        assert_eq!(weld(&row(3)).verts, vec![at([5, 0, 0])]);
        let long = weld(&row(7));
        assert_eq!(
            long.verts,
            vec![at([5, 0, 0]), at([5, 9, 0]), at([5, 18, 0])]
        );
        assert_eq!(long.of, vec![0, 0, 0, 1, 1, 1, 2]);
    }

    proptest! {
        /// Whatever the order of the points, each goes to the same representative, which is one of them, not after it in
        /// order and no further than the budget allows.
        #[test]
        fn welding_is_a_function_of_the_set(
            mut points in proptest::collection::vec([-20..20i64, -20..20i64, -4..4i64], 0..24),
            turn in 0..24usize,
        ) {
            let given: Vec<P3i> = points.iter().map(|p| P3i(*p)).collect();
            let by = turn.min(points.len());
            points.rotate_left(by);
            points.reverse();
            let shuffled: Vec<P3i> = points.iter().map(|p| P3i(*p)).collect();
            let (a, b) = (weld(&given), weld(&shuffled));
            prop_assert_eq!(&a.verts, &b.verts);
            for (p, i) in given.iter().zip(&a.of) {
                let r = a.verts[*i as usize];
                prop_assert!(p.chebyshev(r) <= 6 && r <= *p && given.contains(&r));
                let k = shuffled.iter().position(|q| q == p).unwrap();
                prop_assert_eq!(b.of[k], *i);
            }
        }
    }
}
