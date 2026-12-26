//! Work package: Verification. A validated bundle, indexed for the checks: instances and their ancestry, cells by address,
//! and the evidence by obligation.
//!
//! **How evidence is filed.** An obligation is found by its class and its subjects, whose order does not matter:
//!
//! | Class | Subjects |
//! |---|---|
//! | G1 to G4, S1 | the body's id |
//! | G5 | the body's id (its tiling, with separations between children that are not both final cells); and, for each claim, its claimant and target (locality, bound, fill) |
//! | C1 | the ids of the two bodies |
//! | C2 | subject and object of the relation |
//! | H1 | claimant and target of the claim |
//! | L1, R1 | the instance |
//! | F1, F2 | the first member of the roof row |
//! | F3 | the member beneath and the first member of the roof row |
//!
//! S1 is owed by every body with a cell that is of no site block, whatever id its row states.
//!
//! L1 and R1 are filed once for an instance, whatever the number of its zones and rules. A cover, a contact list or a path
//! that is stated is verified and must hold; where the statement needs no search (H1, F1, F2) the checker makes it from
//! the cells whether or not a cover is stated.
//!
//! **Units the row types leave open.** The sub-ranges of a roof edge (`over`, `abuts`) are metres along the edge from `a`.
//! An angle is in radians.
//!
//! Two bodies of one definition share an id, and two claims may share a claimant and a target; their rows are then read
//! together. That is safe, because every certificate names its cells by address.

use std::collections::{BTreeMap, BTreeSet};

use orbit_base::bundle::*;
use orbit_base::class::{class_table, ClassSpec};
use orbit_base::ids::{InstId, Sym};
use orbit_base::num::{Plane, V3};

use crate::cells::Cell3;

pub struct BodyGeometry {
    pub shell: Vec<Cell3>,
    pub cells: Vec<Cell3>,
    pub dropped: Vec<Cell3>,
}

pub struct Index<'a> {
    pub bundle: &'a ProofBundle,
    pub bodies: Vec<BodyGeometry>,
    pub removed: Vec<Vec<Cell3>>,
    pub zones: Vec<Vec<Cell3>>,
    insts: BTreeMap<InstId, (usize, &'a InstRow)>,
    classes: BTreeMap<Sym, ClassSpec>,
    evidence: BTreeMap<(ObligationClass, Vec<InstId>), Vec<&'a Evidence>>,
    /// per instance: the bodies with shell or final cells of it or of a descendant
    homes: BTreeMap<InstId, BTreeSet<usize>>,
    /// the instances with final cells of their own or of a descendant
    filled: BTreeSet<InstId>,
    /// the instances that cells of any body are tagged with
    tagged: BTreeSet<InstId>,
    /// per claim and removed cell: the body it was taken from
    origins: Vec<Vec<Option<usize>>>,
    /// per body: the removed cells taken from it, with their parents
    taken: BTreeMap<usize, Vec<(CellAddr, u32)>>,
}

#[derive(Clone, Copy, Debug)]
pub struct Ball {
    pub centre: V3,
    pub radius: f64,
    pub a: CellAddr,
    pub b: CellAddr,
}

/// What the bundle offers for one obligation.
#[derive(Default)]
pub struct Pool {
    /// by the pair of cells in address order; the plane is turned to match
    pub planes: BTreeMap<(CellAddr, CellAddr), Vec<Plane>>,
    pub balls: Vec<Ball>,
}

fn geometry(rows: &[CellRow]) -> Vec<Cell3> {
    rows.iter().map(Cell3::of).collect()
}

fn key(class: ObligationClass, subjects: &[InstId]) -> (ObligationClass, Vec<InstId>) {
    let mut s = subjects.to_vec();
    s.sort_unstable();
    (class, s)
}

impl<'a> Index<'a> {
    pub fn new(bundle: &'a ProofBundle) -> Index<'a> {
        let mut evidence: BTreeMap<_, Vec<&Evidence>> = BTreeMap::new();
        for row in &bundle.evidence {
            evidence
                .entry(key(row.class, &row.subjects))
                .or_default()
                .push(&row.evidence);
        }
        let mut ix = Index {
            bundle,
            bodies: bundle
                .bodies
                .iter()
                .map(|b| BodyGeometry {
                    shell: geometry(&b.shell),
                    cells: geometry(&b.cells),
                    dropped: geometry(&b.dropped),
                })
                .collect(),
            removed: bundle.claims.iter().map(|c| geometry(&c.removed)).collect(),
            zones: bundle
                .clearances
                .iter()
                .map(|c| geometry(&c.cells))
                .collect(),
            insts: bundle
                .instances
                .iter()
                .enumerate()
                .map(|(i, r)| (r.inst, (i, r)))
                .collect(),
            classes: class_table()
                .into_iter()
                .map(|c| (c.name.clone(), c))
                .collect(),
            evidence,
            homes: BTreeMap::new(),
            filled: BTreeSet::new(),
            tagged: BTreeSet::new(),
            origins: Vec::new(),
            taken: BTreeMap::new(),
        };
        for (i, b) in bundle.bodies.iter().enumerate() {
            let own: BTreeSet<InstId> = b.cells.iter().map(|c| c.inst).collect();
            let all: BTreeSet<InstId> = b.shell.iter().map(|c| c.inst).chain(own.clone()).collect();
            for id in ix.with_ancestors(&own) {
                ix.filled.insert(id);
            }
            ix.tagged.extend(&all);
            for id in ix.with_ancestors(&all) {
                ix.homes.entry(id).or_default().insert(i);
            }
        }
        for (n, claim) in bundle.claims.iter().enumerate() {
            let from: Vec<Option<usize>> =
                claim.removed.iter().map(|c| ix.origin(claim, c)).collect();
            for (k, (c, body)) in claim.removed.iter().zip(&from).enumerate() {
                if let Some(body) = body {
                    let at = CellAddr::Removed(n as u32, k as u32);
                    ix.taken.entry(*body).or_default().push((at, c.parent));
                }
            }
            ix.origins.push(from);
        }
        ix
    }

    fn with_ancestors(&self, ids: &BTreeSet<InstId>) -> BTreeSet<InstId> {
        let mut out = BTreeSet::new();
        for id in ids {
            let mut at = Some(*id);
            while let Some(i) = at {
                if !out.insert(i) {
                    break;
                }
                at = self.inst(i).and_then(|r| r.parent);
            }
        }
        out
    }

    pub fn inst(&self, id: InstId) -> Option<&'a InstRow> {
        self.insts.get(&id).map(|(_, r)| *r)
    }

    /// The position in the instance table, which is document order.
    pub fn order(&self, id: InstId) -> usize {
        self.insts.get(&id).map_or(usize::MAX, |(i, _)| *i)
    }

    /// The block's source name, as every message gives it.
    pub fn name(&self, id: InstId) -> String {
        match self.inst(id) {
            Some(r) => format!("`{}`", r.path),
            None => format!("{id:?}"),
        }
    }

    pub fn kind(&self, id: InstId) -> Option<&'a KindRow> {
        self.bundle.kinds.get(self.inst(id)?.kind as usize)
    }

    pub fn class(&self, id: InstId) -> &'a str {
        self.kind(id).map_or("", |k| &k.class)
    }

    pub fn class_spec(&self, id: InstId) -> Option<&ClassSpec> {
        self.classes.get(self.class(id))
    }

    pub fn has_fact(&self, id: InstId, fact: &str, value: &str) -> bool {
        self.inst(id).is_some_and(|r| {
            r.facts
                .facts
                .iter()
                .any(|(k, v)| &**k == fact && &**v == value)
        })
    }

    /// Whether `inst` is `ancestor` or one of its descendants. "The cells of an instance" are those tagged so (12.1).
    pub fn is_within(&self, inst: InstId, ancestor: InstId) -> bool {
        let mut at = Some(inst);
        for _ in 0..=self.insts.len() {
            match at {
                Some(i) if i == ancestor => return true,
                Some(i) => at = self.inst(i).and_then(|r| r.parent),
                None => return false,
            }
        }
        false
    }

    /// The bodies with shell or final cells of the instance.
    pub fn bodies_of(&self, inst: InstId) -> Vec<usize> {
        self.homes
            .get(&inst)
            .into_iter()
            .flatten()
            .copied()
            .collect()
    }

    /// Whether a shell or final cell is tagged with the instance itself.
    pub fn has_own_cells(&self, inst: InstId) -> bool {
        self.tagged.contains(&inst)
    }

    /// Whether the instance has final cells.
    pub fn has_cells(&self, inst: InstId) -> bool {
        self.filled.contains(&inst)
    }

    pub fn row(&self, a: CellAddr) -> Option<&'a CellRow> {
        let b = self.bundle;
        let body = |i: u32| b.bodies.get(i as usize);
        match a {
            CellAddr::Body(i, k) => body(i)?.cells.get(k as usize),
            CellAddr::Shell(i, k) => body(i)?.shell.get(k as usize),
            CellAddr::Dropped(i, k) => body(i)?.dropped.get(k as usize),
            CellAddr::Removed(i, k) => b.claims.get(i as usize)?.removed.get(k as usize),
            CellAddr::Zone(i, k) => b.clearances.get(i as usize)?.cells.get(k as usize),
        }
    }

    pub fn cell(&self, a: CellAddr) -> Option<&Cell3> {
        let body = |i: u32| self.bodies.get(i as usize);
        match a {
            CellAddr::Body(i, k) => body(i)?.cells.get(k as usize),
            CellAddr::Shell(i, k) => body(i)?.shell.get(k as usize),
            CellAddr::Dropped(i, k) => body(i)?.dropped.get(k as usize),
            CellAddr::Removed(i, k) => self.removed.get(i as usize)?.get(k as usize),
            CellAddr::Zone(i, k) => self.zones.get(i as usize)?.get(k as usize),
        }
    }

    /// Shell cells of an instance and its descendants, with their addresses.
    pub fn shell_of(&self, inst: InstId) -> Vec<(CellAddr, &'a CellRow, &Cell3)> {
        self.select(inst, |b| &b.shell, |g| &g.shell, CellAddr::Shell)
    }

    /// Final cells of an instance and its descendants, with their addresses.
    pub fn cells_of(&self, inst: InstId) -> Vec<(CellAddr, &'a CellRow, &Cell3)> {
        self.select(inst, |b| &b.cells, |g| &g.cells, CellAddr::Body)
    }

    fn select(
        &self,
        inst: InstId,
        rows: impl Fn(&'a BodyRow) -> &'a Vec<CellRow>,
        geometry: impl Fn(&BodyGeometry) -> &Vec<Cell3>,
        address: impl Fn(u32, u32) -> CellAddr,
    ) -> Vec<(CellAddr, &'a CellRow, &Cell3)> {
        let mut out = Vec::new();
        for i in self.bodies_of(inst) {
            if let (Some(b), Some(g)) = (self.bundle.bodies.get(i), self.bodies.get(i)) {
                for (k, (row, cell)) in rows(b).iter().zip(geometry(g)).enumerate() {
                    if self.is_within(row.inst, inst) {
                        out.push((address(i as u32, k as u32), row, cell));
                    }
                }
            }
        }
        out
    }

    pub fn is_filed(&self, class: ObligationClass, subjects: &[InstId]) -> bool {
        self.evidence.contains_key(&key(class, subjects))
    }

    /// Every certificate stated for an obligation.
    pub fn certificates(
        &self,
        class: ObligationClass,
        subjects: &[InstId],
    ) -> impl Iterator<Item = &'a Certificate> + '_ {
        self.evidence
            .get(&key(class, subjects))
            .into_iter()
            .flatten()
            .filter_map(|e| match e {
                Evidence::Certificates(list) => Some(list),
                _ => None,
            })
            .flatten()
    }

    pub fn fact(&self, id: InstId, fact: &str) -> Option<&'a str> {
        let facts = &self.inst(id)?.facts.facts;
        facts.iter().find(|(k, _)| &**k == fact).map(|(_, v)| &**v)
    }

    /// The rule profile that applies to an instance; `none` for none.
    pub fn profile(&self, id: InstId) -> &'a str {
        self.inst(id).map_or("none", |r| &r.facts.rules)
    }

    pub fn pool(&self, class: ObligationClass, subjects: &[InstId]) -> Pool {
        let mut pool = Pool::default();
        for e in self
            .evidence
            .get(&key(class, subjects))
            .into_iter()
            .flatten()
        {
            match e {
                Evidence::Certificates(list) => {
                    for c in list {
                        if let Certificate::Planes(rows) = c {
                            for (a, b, p) in rows {
                                let (k, p) = if a <= b {
                                    ((*a, *b), *p)
                                } else {
                                    ((*b, *a), p.flipped())
                                };
                                pool.planes.entry(k).or_default().push(p);
                            }
                        }
                    }
                }
                Evidence::Counterexample(Counterexample::Ball {
                    centre,
                    radius,
                    a,
                    b,
                }) => pool.balls.push(Ball {
                    centre: *centre,
                    radius: *radius,
                    a: *a,
                    b: *b,
                }),
                Evidence::Counterexample(_) | Evidence::Nothing => {}
            }
        }
        pool
    }

    /// The body a removed cell was taken from, by claim and position.
    pub fn removed_from(&self, claim: usize, cell: usize) -> Option<usize> {
        self.origins.get(claim)?.get(cell).copied().flatten()
    }

    /// Every cell the claims took from a body, with its parent.
    pub fn taken_from(&self, body: usize) -> &[(CellAddr, u32)] {
        self.taken.get(&body).map_or(&[], |v| v)
    }

    /// The body a removed cell was taken from: the one of the target's bodies whose shell cell at `parent` has
    /// the cell's tag. A target has several bodies when it is a definition with several materials.
    fn origin(&self, claim: &ClaimRow, cell: &CellRow) -> Option<usize> {
        let mut found = self.bodies_of(claim.target).into_iter().filter(|i| {
            self.bundle
                .bodies
                .get(*i)
                .and_then(|b| b.shell.get(cell.parent as usize))
                .is_some_and(|s| same_tag(s, cell))
        });
        match (found.next(), found.next()) {
            (Some(i), None) => Some(i),
            _ => None,
        }
    }
}

/// Whether two cells carry one tag. Cutting a cell never changes its tag, so a child has its parent's (5.1).
pub fn same_tag(a: &CellRow, b: &CellRow) -> bool {
    a.inst == b.inst
        && a.part == b.part
        && a.role == b.role
        && a.index == b.index
        && a.material == b.material
}
