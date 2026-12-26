//! Work package: Verification. The contact table (12.1): the polygon every two cells of different bodies share, and the
//! evidence for C2, that declared relations are real (12.3).

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

use orbit_base::bundle::{CellAddr, Certificate, ContactRow, Counterexample, Evidence};

use crate::eval::Relation;
use crate::ids::InstId;
use crate::kernel::{contact, Contact};
use crate::num::{A_MIN, TOL, T_IN};
use crate::prove::cells::{place, Cells};
use crate::prove::pairs::Meetings;
use crate::prove::rows::unit;

/// Whether a contact is a surface and not a line. Blocks that touch along an edge share a strip as wide as the tolerance,
/// which counts for nothing however long it is: the patch must be wider on average than `TOL`.
fn is_surface(c: &Contact) -> bool {
    2.0 * c.area > TOL * around(c)
}

fn around(c: &Contact) -> f64 {
    let next = c.ring.iter().cycle().skip(1);
    (c.ring.iter().zip(next))
        .map(|(p, q)| (q.to_v3() - p.to_v3()).length())
        .sum()
}

/// Whether the contact alone supports something (12.5): a surface of at least `A_MIN`, less what the snap of its corners is
/// worth, which is never more than a tenth of it. The checker makes the same allowance.
pub fn holds(c: &Contact) -> bool {
    is_surface(c) && c.area >= A_MIN - (around(c) * T_IN).min(0.1 * A_MIN)
}

/// Every contact between final cells of different bodies. Cells of one body that share a face need no row: the checker
/// finds the components of a body itself (12.5).
#[derive(Debug, Default, PartialEq)]
pub struct Table {
    pub rows: Vec<ContactRow>,
    /// per row: whether it alone supports something
    pub firm: Vec<bool>,
    /// the rows that name a cell of each instance or of a descendant, in order
    by_inst: BTreeMap<InstId, Vec<u32>>,
}

impl Table {
    pub fn of(cells: &Cells, meetings: &Meetings) -> Table {
        let mut table = Table::default();
        for &(a, b) in meetings.between.values().flatten() {
            let (Some(p), Some(q)) = (cells.get(a), cells.get(b)) else {
                continue;
            };
            // Between faces that lean a little, how far one is from the other depends on which it is measured from, by one
            // part in some thousands. The lattice makes a gap of just `TOL` a common one, and the checker may ask from
            // either side.
            let found = contact(p, q).map(|c| (a, b, c));
            let found = found.or_else(|| contact(q, p).map(|c| (b, a, c)));
            let Some((a, b, found)) = found.filter(|(_, _, c)| is_surface(c)) else {
                continue;
            };
            let row = place(table.rows.len());
            let ends = [p, q].map(|c| cells.lineage(c.tag.inst));
            let above: BTreeSet<InstId> = ends.into_iter().flatten().collect();
            for id in above {
                table.by_inst.entry(id).or_default().push(row);
            }
            table.firm.push(holds(&found));
            table.rows.push(ContactRow {
                a,
                b,
                plane: unit(&found.plane),
                polygon: found.ring,
            });
        }
        table
    }

    fn at(&self, inst: InstId) -> &[u32] {
        self.by_inst.get(&inst).map_or(&[], Vec::as_slice)
    }

    /// Those of the rows whose cells are one here and one there, in order.
    fn across(
        &self,
        rows: &[u32],
        here: impl Fn(CellAddr) -> bool,
        there: impl Fn(CellAddr) -> bool,
    ) -> Vec<u32> {
        let holds = |row: &u32| {
            let r = self.rows.get(*row as usize);
            r.is_some_and(|r| (here(r.a) && there(r.b)) || (here(r.b) && there(r.a)))
        };
        rows.iter().copied().filter(holds).collect()
    }

    /// The rows between a cell of one instance and a cell of another that is not one of the first's. Only the rows of the one
    /// with fewer are read, so that a thousand blocks on one slab do not each read the thousand rows of the slab.
    pub fn between(&self, cells: &Cells, subject: InstId, object: InstId) -> Vec<u32> {
        let (from, to) = (cells.of(subject), cells.of(object));
        let (a, b) = (self.at(subject), self.at(object));
        self.across(
            if a.len() <= b.len() { a } else { b },
            |at| from.contains(&at),
            |at| to.contains(&at) && !from.contains(&at),
        )
    }

    /// The rows between a cell of an instance and a cell of a body.
    pub fn with_body(&self, cells: &Cells, inst: InstId, body: u32) -> Vec<u32> {
        let own = cells.of(inst);
        self.across(
            self.at(inst),
            |at| own.contains(&at),
            |at| matches!(at, CellAddr::Body(i, _) if i == body),
        )
    }
}

/// C2 for the relations between one subject and one object: the contacts between their cells.
///
/// Where there are none, the checker measures what else may hold from the cells themselves: a relation with `clear` owes a
/// distance, members of one body owe a shared face, and an object that is no solid (`on ground`) has nothing to touch.
pub fn real(cells: &Cells, table: &Table, relations: &[&Relation], pair: [InstId; 2]) -> Evidence {
    let [subject, object] = pair;
    let rows = table.between(cells, subject, object);
    if !rows.is_empty() {
        return Evidence::Certificates(vec![Certificate::Contact(rows)]);
    }
    let clear = relations.iter().all(|r| r.clear > TOL);
    let (from, to) = (cells.of(subject), cells.of(object));
    // The cells of two instances are apart, or those of one are among the other's.
    if clear || to.is_subset(from) || share_a_body(from, to) {
        return Evidence::Certificates(vec![Certificate::Data]);
    }
    Evidence::Counterexample(Counterexample::Value {
        measured: 0.0,
        limit: A_MIN,
    })
}

/// Whether the object has a cell, other than the subject's own, in a body that the subject has a cell in.
fn share_a_body(from: &BTreeSet<CellAddr>, to: &BTreeSet<CellAddr>) -> bool {
    let mut next = from.first().copied();
    while let Some(CellAddr::Body(i, _)) = next {
        let mut there = to.range(CellAddr::Body(i, 0)..=CellAddr::Body(i, u32::MAX));
        if there.any(|at| !from.contains(at)) {
            return true;
        }
        let later = (
            Bound::Excluded(CellAddr::Body(i, u32::MAX)),
            Bound::Unbounded,
        );
        next = from.range(later).next().copied();
    }
    false
}
