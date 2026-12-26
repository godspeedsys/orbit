//! Work package: Verification. Implements the evidence for G5: the tiling of each shell cell, and the rows of the voids
//! (12.3).
//!
//! The volumes, and that every child lies in its parent, the checker computes from the cells. Two things it needs shown:
//! a plane between each two children of one shell cell that are not both final cells, for which G2 has one, and, for
//! every void, the rows its bound is built from. The bound is never stated; it depends on these:
//!
//! | Role | What the checker builds the bound from |
//! |---|---|
//! | `Opening`, `Niche`, `Bay` | the face row and the region (H1) |
//! | `Well` | the stair's row, its clearances and its treads |
//! | `Passage` | the claimant's shell cells (by `part` for glazing and railing) and `clear` of the `Through` relation |
//! | `CutBy`, `Pocket`, `Seat` | the same, with `clear` of the `CutBy`, `Bears` or `Seated` relation |
//! | `Headspace` | the floor's shell cells and storeys, and the lines named "level" |
//! | `Support` | the face row and the region of the claimant's hosted claim |
//! | `Room` | the dormer's roof row: its attic polygon and undersides |
//! | `Yield` | the host's roof row: extended footprints and tops |
//! | `Fuse` | the claimant's shell cells |

use std::collections::BTreeMap;

use orbit_base::bundle::{CellAddr, ClaimRow, Evidence};

use crate::eval::ClaimInfo;
use crate::num::Aabb;
use crate::prove::cells::{addressed, place, Cells};
use crate::prove::narrow::apart;
use crate::prove::pairs::{meeting, Pair};
use crate::prove::rows::{child, unit, Tables};

/// The row of a claim. A face that the claim names and the evaluator does not describe is left out, and the checker
/// refuses the void for it.
pub fn claim(cells: &Cells, tables: &Tables, c: &ClaimInfo) -> ClaimRow {
    let of_target = |name: &crate::ids::Sym| (c.claim.target, name.clone());
    let faces = &cells.model.proof.faces;
    ClaimRow {
        claimant: c.claimant,
        target: c.claim.target,
        role: c.claim.role,
        auto: c.auto,
        face: (c.claim.face.as_ref()).and_then(|name| faces.get(&of_target(name)).cloned()),
        region: (c.claim.region.iter())
            .map(|r| r.planes.iter().map(unit).collect())
            .collect(),
        removed: (c.removed.iter())
            .map(|r| child(cells, tables, cells.source(c, r), r))
            .collect(),
    }
}

/// The dropped and the removed cells of every body, with their parents, by body.
pub struct Losses(BTreeMap<u32, Vec<(CellAddr, u32)>>);

impl Losses {
    pub fn of(cells: &Cells) -> Losses {
        let mut out: BTreeMap<u32, Vec<(CellAddr, u32)>> = BTreeMap::new();
        for (i, body) in cells.model.bodies.iter().enumerate() {
            let i = place(i);
            for (at, c) in addressed(&body.dropped, |k| CellAddr::Dropped(i, k)) {
                out.entry(i).or_default().push((at, c.parent));
            }
        }
        for (n, claim) in cells.model.claims.iter().enumerate() {
            for (at, c) in addressed(&claim.removed, |k| CellAddr::Removed(place(n), k)) {
                if let Some(i) = cells.source(claim, c) {
                    out.entry(i).or_default().push((at, c.parent));
                }
            }
        }
        Losses(out)
    }

    /// G5 for the tiling of one body: its children are apart from each other, where G2 does not say so already.
    pub fn tiling(&self, cells: &Cells, body: u32) -> Evidence {
        apart(cells, self.siblings(cells, body))
    }

    /// The pairs of children of one shell cell whose boxes meet and that are not both final.
    fn siblings(&self, cells: &Cells, body: u32) -> Vec<Pair> {
        let lost = self.0.get(&body).map_or(&[][..], Vec::as_slice);
        if lost.is_empty() {
            return Vec::new();
        }
        let finals = cells.model.bodies.get(body as usize);
        let finals = finals.map_or(&[][..], |b| b.cells.as_slice());
        let children: Vec<(CellAddr, u32)> = addressed(finals, |k| CellAddr::Body(body, k))
            .map(|(at, c)| (at, c.parent))
            .chain(lost.iter().copied())
            .collect();
        let boxes: Vec<Aabb> = (children.iter())
            .map(|(at, _)| cells.get(*at).map_or(Aabb::EMPTY, |c| c.aabb()))
            .collect();
        let pair = |(i, j)| {
            let ((a, p), (b, q)) = (children.get(i)?, children.get(j)?);
            let both_final = matches!((a, b), (CellAddr::Body(..), CellAddr::Body(..)));
            (p == q && !both_final).then_some((*a, *b))
        };
        meeting(&boxes).into_iter().filter_map(pair).collect()
    }
}
