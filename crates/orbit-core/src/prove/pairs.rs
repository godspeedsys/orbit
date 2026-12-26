//! Work package: Verification. Implements the broad phase: candidate cell pairs from an R-tree (12.4).
//!
//! The checker finds the pairs again with a sweep of its own, so a pair missed here is an obligation without evidence and
//! never a collision that goes unseen.

use std::collections::BTreeMap;

use orbit_base::bundle::CellAddr;
use rstar::{RTree, RTreeObject, AABB};

use crate::num::{Aabb, TOL, V3};
use crate::prove::cells::{addressed, place, Cells};

struct Entry {
    index: usize,
    bounds: Aabb,
}

fn envelope(b: &Aabb) -> AABB<[f64; 3]> {
    let at = |v: V3| [v.x, v.y, v.z];
    AABB::from_corners(at(b.min), at(b.max))
}

impl RTreeObject for Entry {
    type Envelope = AABB<[f64; 3]>;

    fn envelope(&self) -> Self::Envelope {
        envelope(&self.bounds)
    }
}

/// Every pair of boxes that share a point once each is grown by `TOL`, as pairs of indices, the smaller first, in index
/// order. The corners are lattice points, so the sums are exact and the checker's integer sweep lists the same pairs.
pub fn meeting(boxes: &[Aabb]) -> Vec<(usize, usize)> {
    let entries = boxes
        .iter()
        .enumerate()
        .filter(|(_, b)| !b.is_empty())
        .map(|(index, b)| Entry { index, bounds: *b })
        .collect();
    let tree = RTree::bulk_load(entries);
    let mut out = Vec::new();
    for a in &tree {
        let near = envelope(&a.bounds.grown(2.0 * TOL));
        out.extend(
            tree.locate_in_envelope_intersecting(&near)
                .filter(|b| a.index < b.index)
                .map(|b| (a.index, b.index)),
        );
    }
    out.sort_unstable();
    out
}

pub type Pair = (CellAddr, CellAddr);

/// The pairs of cells whose boxes meet, by the obligation that owes them a separation.
#[derive(Debug, Default, PartialEq)]
pub struct Meetings {
    /// by body: pairs of its final cells (G2)
    pub within: BTreeMap<u32, Vec<Pair>>,
    /// by pair of bodies, the lower first (C1)
    pub between: BTreeMap<(u32, u32), Vec<Pair>>,
    /// by clearance row: a solid cell and a cell of the zone (L1)
    pub zones: BTreeMap<u32, Vec<Pair>>,
}

impl Meetings {
    pub fn of(cells: &Cells) -> Meetings {
        let (mut at, mut boxes) = (Vec::new(), Vec::new());
        for (i, body) in cells.model.bodies.iter().enumerate() {
            let i = place(i);
            for (address, c) in addressed(&body.cells, |k| CellAddr::Body(i, k)) {
                at.push(address);
                boxes.push(c.aabb());
            }
        }
        for (i, (_, zone)) in cells.zones.iter().enumerate() {
            let i = place(i);
            for (address, c) in addressed(&zone.cells, |k| CellAddr::Zone(i, k)) {
                at.push(address);
                boxes.push(c.aabb());
            }
        }
        let mut out = Meetings::default();
        for (a, b) in meeting(&boxes) {
            let (Some(a), Some(b)) = (at.get(a), at.get(b)) else {
                continue;
            };
            // Zones are listed after every solid cell, so the first of a pair is solid unless both are zones, and zones
            // may overlap.
            let list = match (*a, *b) {
                (CellAddr::Body(i, _), CellAddr::Body(j, _)) if i == j => {
                    out.within.entry(i).or_default()
                }
                (CellAddr::Body(i, _), CellAddr::Body(j, _)) => {
                    out.between.entry((i, j)).or_default()
                }
                (CellAddr::Body(..), CellAddr::Zone(i, _)) => out.zones.entry(i).or_default(),
                _ => continue,
            };
            list.push((*a, *b));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::num::{P3i, RES};
    use proptest::prelude::*;

    fn steps(lo: [i64; 3], hi: [i64; 3]) -> Aabb {
        Aabb::from_points([P3i(lo).to_v3(), P3i(hi).to_v3()])
    }

    #[test]
    fn boxes_meet_up_to_twice_tol_apart() {
        assert_eq!(TOL, 64.0 * RES);
        // Far from the origin, where a sum that rounded would show.
        let far = 8_000 << 20;
        let a = steps([far, 0, 0], [far + 1000, 1000, 1000]);
        for (gap, meets) in [(-500, true), (0, true), (128, true), (129, false)] {
            let from = far + 1000 + gap;
            let b = steps([from, 0, 0], [from + 1000, 1000, 1000]);
            let found = meeting(&[a, b]);
            assert_eq!(!found.is_empty(), meets, "{gap} steps");
        }
    }

    #[test]
    fn a_box_of_nothing_meets_nothing() {
        let a = steps([0; 3], [1000; 3]);
        assert_eq!(meeting(&[Aabb::EMPTY, a, Aabb::EMPTY, a]), [(1, 3)]);
        assert_eq!(meeting(&[]), []);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]
        #[test]
        fn the_tree_finds_what_the_double_loop_finds(
            raw in prop::collection::vec((prop::array::uniform3(-900i64..900), prop::array::uniform3(0i64..700)), 0..60),
        ) {
            let corners: Vec<([i64; 3], [i64; 3])> = raw
                .iter()
                .map(|(lo, size)| (*lo, [0, 1, 2].map(|k| lo[k] + size[k])))
                .collect();
            let boxes: Vec<Aabb> = corners.iter().map(|(lo, hi)| steps(*lo, *hi)).collect();
            let mut slow = Vec::new();
            for (i, (alo, ahi)) in corners.iter().enumerate() {
                for (j, (blo, bhi)) in corners.iter().enumerate().skip(i + 1) {
                    if (0..3).all(|k| alo[k] - bhi[k] <= 128 && blo[k] - ahi[k] <= 128) {
                        slow.push((i, j));
                    }
                }
            }
            prop_assert_eq!(meeting(&boxes), slow);
        }
    }
}
