//! Work package: Verification. Implements the complete pair set of C1 by sort and sweep (12.4).
//!
//! The boxes are integer boxes of the lattice vertices, so the sweep is exact: every pair it leaves out is separated by
//! an axis plane by more than `2 * TOL`.

/// `TOL` in lattice steps: how far each box is grown (12.4).
const GROWN: i64 = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Box3 {
    pub lo: [i64; 3],
    pub hi: [i64; 3],
}

impl Box3 {
    /// The largest gap between the two boxes along an axis, in lattice steps: positive when an axis plane separates them,
    /// zero when they touch, negative when they overlap.
    pub fn gap(&self, o: &Box3) -> i64 {
        let along = |a_lo: i64, a_hi: i64, b_lo: i64, b_hi: i64| {
            b_lo.saturating_sub(a_hi).max(a_lo.saturating_sub(b_hi))
        };
        let ([ax, ay, az], [ux, uy, uz]) = (self.lo, self.hi);
        let ([bx, by, bz], [vx, vy, vz]) = (o.lo, o.hi);
        along(ax, ux, bx, vx)
            .max(along(ay, uy, by, vy))
            .max(along(az, uz, bz, vz))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pair {
    /// indices into the swept list, the smaller first
    pub a: usize,
    pub b: usize,
    /// The boxes themselves are apart: the axis plane between them is a separation the sweep has established, and no
    /// certificate is needed. Pairs with a gap inside the growth are listed all the same, so that a certificate the bundle
    /// states for one is checked.
    pub axis: bool,
}

/// Every pair of boxes that overlap once each is grown by `TOL`, in index order.
pub fn pairs(boxes: &[Box3]) -> Vec<Pair> {
    let mut order: Vec<(usize, &Box3)> = boxes.iter().enumerate().collect();
    order.sort_by_key(|(i, b)| (b.lo, *i));
    let mut open: Vec<(usize, &Box3)> = Vec::new();
    let mut out = Vec::new();
    for (i, b) in order {
        let [x, _, _] = b.lo;
        open.retain(|(_, o)| {
            let [end, _, _] = o.hi;
            x.saturating_sub(end) <= 2 * GROWN
        });
        for (j, o) in &open {
            let gap = b.gap(o);
            if gap <= 2 * GROWN {
                out.push(Pair {
                    a: i.min(*j),
                    b: i.max(*j),
                    axis: gap > 0,
                });
            }
        }
        open.push((i, b));
    }
    out.sort_unstable();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_base::num::{RES, TOL};
    use proptest::prelude::*;

    fn bx(lo: [i64; 3], hi: [i64; 3]) -> Box3 {
        Box3 { lo, hi }
    }

    #[test]
    fn the_growth_is_tol() {
        assert_eq!(GROWN as f64 * RES, TOL);
    }

    #[test]
    fn apart_near_touching_and_overlapping() {
        let a = bx([0, 0, 0], [1000, 1000, 1000]);
        let at = |x: i64| pairs(&[a, bx([x, 0, 0], [x + 1000, 1000, 1000])]);
        assert_eq!(at(1000 + 129), []);
        assert_eq!(
            at(1000 + 128),
            [Pair {
                a: 0,
                b: 1,
                axis: true
            }]
        );
        assert_eq!(
            at(1001),
            [Pair {
                a: 0,
                b: 1,
                axis: true
            }]
        );
        assert_eq!(
            at(1000),
            [Pair {
                a: 0,
                b: 1,
                axis: false
            }]
        );
        assert_eq!(
            at(999),
            [Pair {
                a: 0,
                b: 1,
                axis: false
            }]
        );
        // Overlap in x and y, apart in z.
        assert_eq!(pairs(&[a, bx([0, 0, 5000], [1000, 1000, 6000])]), []);
    }

    proptest! {
        #[test]
        fn the_sweep_finds_what_the_double_loop_finds(
            raw in prop::collection::vec(((-900i64..900, -900i64..900, -900i64..900), (1i64..700, 1i64..700, 1i64..700)), 0..40),
        ) {
            let boxes: Vec<Box3> = raw
                .iter()
                .map(|((x, y, z), (a, b, c))| bx([*x, *y, *z], [x + a, y + b, z + c]))
                .collect();
            let mut slow = Vec::new();
            for (i, a) in boxes.iter().enumerate() {
                for (j, b) in boxes.iter().enumerate().skip(i + 1) {
                    let meets = (0..3).all(|k| a.lo[k] - 64 <= b.hi[k] + 64 && b.lo[k] - 64 <= a.hi[k] + 64);
                    let touches = (0..3).all(|k| a.lo[k] <= b.hi[k] && b.lo[k] <= a.hi[k]);
                    if meets {
                        slow.push(Pair { a: i, b: j, axis: !touches });
                    }
                }
            }
            prop_assert_eq!(pairs(&boxes), slow);
        }
    }
}
