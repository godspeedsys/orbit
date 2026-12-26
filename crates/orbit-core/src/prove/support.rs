//! Work package: Verification. Implements S1 (12.5): which bodies owe it, the connected components of their cells, and for
//! each component what it rests on.
//!
//! A component states one step, to the component it was reached from on the way up from the ground. The steps of all bodies
//! together are a forest with its roots in the ground, so a chain of a thousand blocks takes a thousand steps and not
//! half a million.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use orbit_base::bundle::{CellAddr, Certificate, CompRef, Counterexample, Evidence};

use crate::ids::{InstId, KindRef};
use crate::kernel::{contact, Body, Cell};
use crate::num::{T_VTX, V3};
use crate::prove::cells::{place, Cells};
use crate::prove::contacts::{holds, Table};
use crate::prove::pairs::Meetings;

/// Faces of one body that meet as built are parallel. Where two lean from each other a little, the kernel takes the strip
/// within `TOL` of both for a contact and the checker, which wants all they have in common, does not, so the two may see
/// different components. These are the sines between which that can be, each to the safe side: the first is a lean of
/// `TOL` in 60 m, and the second is above the 0.045 where the checker calls no faces back to back.
const PARALLEL: f64 = 1.0e-6;
const OBLIQUE: f64 = 0.06;

/// What a component is to the ones that rest on it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ground {
    Root,
    /// neither a root nor a support
    Water,
    Plain,
}

/// Whether an instance is of a site block or part of one, and then whether of water.
fn site(cells: &Cells, inst: InstId) -> Option<Ground> {
    let line = cells.lineage(inst);
    let nearest = line
        .iter()
        .find(|i| cells.class(**i).is_some_and(|c| &**c == "site"))?;
    let kind = cells.model.insts.get(nearest).map(|i| &i.kind);
    let water = matches!(kind, Some(KindRef::Builtin(name)) if &**name == "water");
    Some(if water { Ground::Water } else { Ground::Root })
}

/// Whether a body owes S1: it has a cell that is of no site block, whatever its own id is, or no cell at all.
pub fn owes(cells: &Cells, body: &Body) -> bool {
    let mut all = body.shell.iter().chain(&body.cells).peekable();
    all.peek().is_none() || all.any(|c| site(cells, c.tag.inst).is_none())
}

/// The lowest index of the set each cell is in.
struct Groups(Vec<usize>);

impl Groups {
    fn root(&self, mut i: usize) -> usize {
        while let Some(up) = self.0.get(i).copied().filter(|up| *up != i) {
            i = up;
        }
        i
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        if let Some(slot) = self.0.get_mut(a.max(b)) {
            *slot = a.min(b);
        }
    }
}

/// The components of a model's bodies, and how the ground reaches them.
pub struct Support {
    /// per body, the component of each cell
    of_cell: Vec<Vec<CompRef>>,
    ground: BTreeMap<CompRef, Ground>,
    /// per component that hangs together with the ground: what it was reached from, by which contact. None for a root
    held: BTreeMap<CompRef, Option<(CompRef, u32)>>,
    /// the bodies whose components the checker may see otherwise
    unsure: BTreeSet<u32>,
}

impl Support {
    pub fn of(cells: &Cells, meetings: &Meetings, table: &Table) -> Support {
        let bodies = &cells.model.bodies;
        let mut groups: Vec<Groups> = (bodies.iter())
            .map(|b| Groups((0..b.cells.len()).collect()))
            .collect();
        let mut unsure = BTreeSet::new();
        for (i, pairs) in &meetings.within {
            let Some(own) = groups.get_mut(*i as usize) else {
                continue;
            };
            for (a, b) in pairs {
                let (CellAddr::Body(_, j), CellAddr::Body(_, k)) = (a, b) else {
                    continue;
                };
                let (Some(p), Some(q)) = (cells.get(*a), cells.get(*b)) else {
                    continue;
                };
                if contact(p, q).is_some_and(|c| holds(&c)) {
                    own.join(*j as usize, *k as usize);
                }
                if nearly_back_to_back(p, q) {
                    unsure.insert(*i);
                }
            }
        }
        let of_cell: Vec<Vec<CompRef>> = (groups.iter().enumerate())
            .map(|(i, g)| {
                let name = |k| CompRef(place(i), place(g.root(k)));
                (0..g.0.len()).map(name).collect()
            })
            .collect();
        let mut out = Support {
            ground: standing(cells, &of_cell),
            of_cell,
            held: BTreeMap::new(),
            unsure,
        };
        out.reach(table);
        out
    }

    fn component(&self, at: CellAddr) -> Option<CompRef> {
        let CellAddr::Body(i, k) = at else {
            return None;
        };
        self.of_cell.get(i as usize)?.get(k as usize).copied()
    }

    /// Goes out from the roots by the contacts that support, nearest first. Water passes nothing on.
    fn reach(&mut self, table: &Table) {
        let mut next: BTreeMap<CompRef, Vec<(CompRef, u32)>> = BTreeMap::new();
        for (k, (row, _)) in (table.rows.iter().zip(&table.firm).enumerate()).filter(|(_, r)| *r.1)
        {
            if let (Some(a), Some(b)) = (self.component(row.a), self.component(row.b)) {
                next.entry(a).or_default().push((b, place(k)));
                next.entry(b).or_default().push((a, place(k)));
            }
        }
        let roots = self.ground.iter().filter(|(_, g)| **g == Ground::Root);
        let mut todo: VecDeque<CompRef> = roots.map(|(c, _)| *c).collect();
        self.held = todo.iter().map(|c| (*c, None)).collect();
        while let Some(from) = todo.pop_front() {
            for (to, row) in next.get(&from).into_iter().flatten() {
                let known = self.held.contains_key(to);
                if !known && self.ground.get(to) != Some(&Ground::Water) {
                    self.held.insert(*to, Some((from, *row)));
                    todo.push_back(*to);
                }
            }
        }
    }

    /// The evidence for one body: a step for each of its components that is no root, or the blocks of those that hang in
    /// the air.
    pub fn evidence(&self, cells: &Cells, body: u32) -> Evidence {
        let none = Vec::new();
        let of_cell = self.of_cell.get(body as usize).unwrap_or(&none);
        let own: BTreeSet<CompRef> = of_cell.iter().copied().collect();
        let water = |c: &CompRef| self.ground.get(c) == Some(&Ground::Water);
        let mut steps = Vec::new();
        let mut floating = BTreeSet::new();
        for c in own.iter().filter(|c| !water(c)) {
            match self.held.get(c) {
                Some(None) => {}
                Some(Some((to, row))) => steps.push((*c, *to, *row)),
                None => {
                    floating.insert(*c);
                }
            }
        }
        // A step that names a component the checker sees otherwise would spoil what it finds for itself.
        let unsure = |c: &CompRef| self.unsure.contains(&c.0);
        if own.iter().any(unsure) || steps.iter().any(|(_, to, _)| unsure(to)) {
            return Evidence::Certificates(vec![Certificate::Data]);
        }
        if floating.is_empty() {
            return Evidence::Certificates(vec![Certificate::Path(steps)]);
        }
        let own = cells.model.bodies.get(body as usize);
        let tags = own.into_iter().flat_map(|b| &b.cells).zip(of_cell);
        let adrift: BTreeSet<InstId> = tags
            .filter(|(_, c)| floating.contains(c))
            .map(|(cell, _)| cell.tag.inst)
            .collect();
        Evidence::Counterexample(Counterexample::Missing(adrift.into_iter().collect()))
    }
}

/// Whether two cells have faces that look at each other and are nearly, but not quite, parallel.
fn nearly_back_to_back(a: &Cell, b: &Cell) -> bool {
    let nearly =
        |p: V3, q: V3| p.dot(q) < 0.0 && (PARALLEL..OBLIQUE).contains(&p.cross(q).length());
    a.sides()
        .any(|(_, p)| b.sides().any(|(_, q)| nearly(p.n, q.n)))
}

/// What each component is. "Roots are the components of site blocks; in a model with none, any component with a vertex at
/// or below `document.ground`."
fn standing(cells: &Cells, of_cell: &[Vec<CompRef>]) -> BTreeMap<CompRef, Ground> {
    // Per component: whether it has a cell of the ground, whether all its cells are water, and its lowest point.
    let mut seen: BTreeMap<CompRef, (bool, bool, f64)> = BTreeMap::new();
    let mut known: BTreeMap<InstId, Option<Ground>> = BTreeMap::new();
    for (body, components) in cells.model.bodies.iter().zip(of_cell) {
        for (cell, c) in body.cells.iter().zip(components) {
            let inst = cell.tag.inst;
            let of = *known.entry(inst).or_insert_with(|| site(cells, inst));
            let s = seen.entry(*c).or_insert((false, true, f64::INFINITY));
            s.0 |= of == Some(Ground::Root);
            s.1 &= of == Some(Ground::Water);
            s.2 = s.2.min(cell.aabb().min.z);
        }
    }
    let terrain = seen.values().any(|(ground, _, _)| *ground);
    let low = cells.model.proof.ground + T_VTX;
    seen.into_iter()
        .map(|(c, (ground, water, z))| {
            let is = if ground {
                Ground::Root
            } else if water {
                Ground::Water
            } else if !terrain && z <= low {
                Ground::Root
            } else {
                Ground::Plain
            };
            (c, is)
        })
        .collect()
}
