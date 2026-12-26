//! Work package: Verification. Implements the roof rows and the evidence for F1 to F3 (6.10, 12.3).
//!
//! A row is per assembly, and so is a dormer's roof. Its `members`, `footprints` and `extended` run side by side, one entry
//! for each *part* of the layout: a roof over an L has two parts, and is then named twice. The first entry is of the main
//! roof, which the obligations are filed under.

use std::collections::BTreeSet;

use orbit_base::bundle::{
    CellAddr, Certificate, Counterexample, EdgeKind, Evidence, FaceAddr, RoofEdgeRow, RoofRow,
    Surface,
};

use crate::ids::InstId;
use crate::kinds::roof::assembly::tiles;
use crate::kinds::roof::part::Slope;
use crate::kinds::{RoofEdge, RoofLayout};
use crate::num::{Plane, A_MIN, TOL};
use crate::prove::cells::{addressed, place, Cells};
use crate::prove::contacts::Table;

/// The row of a layout whose cells are in the body with this index. `bears` tells of a block that stands under an edge
/// whether it carries the roof: a wall or a glazing run does, and a mass that only encloses owes no bearing (6.10).
pub fn row(
    layout: &RoofLayout,
    body: u32,
    enclosed: bool,
    bears: impl Fn(InstId) -> bool,
) -> RoofRow {
    let mut edges = Vec::new();
    for (k, part) in layout.parts.iter().enumerate() {
        let slopes = part.surfaces().slopes;
        for (i, e) in part.edges.iter().enumerate() {
            let own = |(_, _, m): &(f64, f64, InstId)| e.kind != EdgeKind::Abut && bears(*m);
            let (over, abuts) = e.over.iter().copied().partition(own);
            edges.push(RoofEdgeRow {
                member: place(k),
                kind: e.kind,
                a: e.a,
                b: e.b,
                plate: e.plate,
                planes: planes(&slopes, i, e),
                over,
                abuts,
            });
        }
    }
    RoofRow {
        body,
        members: layout.parts.iter().map(|p| p.roof).collect(),
        enclosed,
        footprints: layout.parts.iter().map(|p| p.footprint.clone()).collect(),
        extended: layout.parts.iter().map(tiles).collect(),
        attic: layout.attic.clone(),
        edges,
    }
}

/// The underside and the top that rise from an edge's line, the lower pitch of two. Several edges on one line share one
/// slope, which names the longest of them only.
fn planes(slopes: &[Slope], index: usize, e: &RoofEdge) -> Option<(Plane, Plane)> {
    if !e.bears_plane() {
        return None;
    }
    let inward = (e.b - e.a).perp();
    let lower = || slopes.iter().filter(|s| !s.upper);
    let on = |s: &&Slope| {
        let level = [e.a, e.b].map(|q| (s.under(q) - e.plate).abs() <= TOL);
        level == [true; 2] && s.pitch == e.pitch && s.gradient().dot(inward) > 0.0
    };
    let own = lower().find(|s| s.edge == Some(index));
    let s = own.or_else(|| lower().find(on))?;
    Some((s.under_plane(), s.top_plane()))
}

/// F1: the upward faces of the roof as it was before anything was cut from it. What they leave open the checker finds.
pub fn cover(cells: &Cells, r: &RoofRow) -> Evidence {
    let shell = cells.model.bodies.get(r.body as usize);
    let shell = shell.map_or(&[][..], |b| &b.shell);
    let ours = |inst: InstId| {
        let line = cells.lineage(inst);
        line.iter().any(|i| r.members.contains(i))
    };
    let mut out = Vec::new();
    for (at, cell) in addressed(shell, |k| CellAddr::Shell(r.body, k)) {
        if !ours(cell.tag.inst) {
            continue;
        }
        for (k, f) in (0u16..).zip(&cell.faces) {
            let plane = cell.planes.get(usize::from(f.plane));
            if plane.is_some_and(|p| p.n.z > 1.0e-6) {
                let ring = cell.ring(f).collect();
                out.push((Surface::Face(FaceAddr(at, k)), vec![ring]));
            }
        }
    }
    if out.is_empty() {
        return Evidence::Nothing;
    }
    Evidence::Certificates(vec![Certificate::Cover(out)])
}

/// F2: the contacts of what closes the rakes and what the abutments end against. That nothing is open between them, and
/// that there are no cliffs, the checker measures.
pub fn closed(cells: &Cells, table: &Table, r: &RoofRow) -> Evidence {
    let closing = (r.edges.iter())
        .filter(|e| matches!(e.kind, EdgeKind::Gable | EdgeKind::High | EdgeKind::Abut));
    let members: BTreeSet<InstId> = closing
        .flat_map(|e| e.over.iter().chain(&e.abuts))
        .map(|(_, _, m)| *m)
        .collect();
    let rows: BTreeSet<u32> = (members.iter())
        .flat_map(|m| table.with_body(cells, *m, r.body))
        .collect();
    if rows.is_empty() {
        return Evidence::Certificates(vec![Certificate::Data]);
    }
    Evidence::Certificates(vec![Certificate::Contact(rows.into_iter().collect())])
}

/// F3: every contact between a member beneath and the roof's body.
pub fn borne(cells: &Cells, table: &Table, r: &RoofRow, under: InstId) -> Evidence {
    let rows = table.with_body(cells, under, r.body);
    if rows.is_empty() {
        return Evidence::Counterexample(Counterexample::Value {
            measured: 0.0,
            limit: A_MIN,
        });
    }
    Evidence::Certificates(vec![Certificate::Contact(rows)])
}
