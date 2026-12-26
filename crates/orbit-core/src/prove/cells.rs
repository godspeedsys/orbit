//! Work package: Verification. The cells of a model by the address the bundle gives them (12.1), and whose they are.

use std::collections::{BTreeMap, BTreeSet};

use orbit_base::bundle::CellAddr;

use crate::eval::{ClaimInfo, Model};
use crate::ids::{InstId, Sym};
use crate::kernel::Cell;
use crate::kinds::Clearance;

/// A position in the bundle. A model has far fewer than 2^32 of anything.
pub(crate) fn place(i: usize) -> u32 {
    u32::try_from(i).unwrap_or(u32::MAX)
}

/// The cells with their places as addresses.
pub(crate) fn addressed<'a>(
    cells: &'a [Cell],
    address: impl Fn(u32) -> CellAddr + 'a,
) -> impl Iterator<Item = (CellAddr, &'a Cell)> + 'a {
    cells
        .iter()
        .enumerate()
        .map(move |(k, c)| (address(place(k)), c))
}

pub struct Cells<'a> {
    pub model: &'a Model,
    /// the clearance zones of every presentation, in the order of the bundle's `clearances`, with their owners
    pub zones: Vec<(InstId, &'a Clearance)>,
    /// per instance: the final cells tagged with it or with a descendant
    finals: BTreeMap<InstId, BTreeSet<CellAddr>>,
    /// per instance: the bodies with shell or final cells of it or of a descendant
    homes: BTreeMap<InstId, BTreeSet<u32>>,
}

impl<'a> Cells<'a> {
    pub fn new(model: &'a Model) -> Cells<'a> {
        let zones = model
            .presentations
            .iter()
            .flat_map(|(owner, p)| p.clearances.iter().map(|c| (*owner, c)))
            .collect();
        let mut cells = Cells {
            model,
            zones,
            finals: BTreeMap::new(),
            homes: BTreeMap::new(),
        };
        for (i, body) in model.bodies.iter().enumerate() {
            let i = place(i);
            let mut own: BTreeMap<InstId, Vec<CellAddr>> = BTreeMap::new();
            for c in &body.shell {
                own.entry(c.tag.inst).or_default();
            }
            for (at, c) in addressed(&body.cells, |k| CellAddr::Body(i, k)) {
                own.entry(c.tag.inst).or_default().push(at);
            }
            for (tag, list) in own {
                for id in cells.lineage(tag) {
                    cells.homes.entry(id).or_default().insert(i);
                    if !list.is_empty() {
                        cells.finals.entry(id).or_default().extend(&list);
                    }
                }
            }
        }
        cells
    }

    pub fn get(&self, at: CellAddr) -> Option<&'a Cell> {
        let body = |i: u32| self.model.bodies.get(i as usize);
        match at {
            CellAddr::Body(i, k) => body(i)?.cells.get(k as usize),
            CellAddr::Shell(i, k) => body(i)?.shell.get(k as usize),
            CellAddr::Dropped(i, k) => body(i)?.dropped.get(k as usize),
            CellAddr::Removed(i, k) => {
                let claim = self.model.claims.get(i as usize)?;
                claim.removed.get(k as usize)
            }
            CellAddr::Zone(i, k) => self.zones.get(i as usize)?.1.cells.get(k as usize),
        }
    }

    /// An instance and its ancestors, nearest first. It ends even where the parents go in a ring.
    pub fn lineage(&self, inst: InstId) -> Vec<InstId> {
        let mut out = Vec::new();
        let mut at = Some(inst);
        while let Some(i) = at.filter(|i| !out.contains(i)) {
            out.push(i);
            at = self.model.insts.get(&i).and_then(|r| r.parent);
        }
        out
    }

    /// "The cells of an instance are the cells tagged with it or with any descendant" (12.1): its final ones.
    pub fn of(&self, inst: InstId) -> &BTreeSet<CellAddr> {
        static NONE: BTreeSet<CellAddr> = BTreeSet::new();
        self.finals.get(&inst).unwrap_or(&NONE)
    }

    /// Whether the instance has final cells, its own or a descendant's.
    pub fn has(&self, inst: InstId) -> bool {
        self.finals.contains_key(&inst)
    }

    /// The bodies with shell or final cells of the instance or of a descendant.
    pub fn bodies_of(&self, inst: InstId) -> Vec<u32> {
        self.homes
            .get(&inst)
            .into_iter()
            .flatten()
            .copied()
            .collect()
    }

    /// The body a removed cell was cut from: the one of the target's bodies whose shell cell at `parent` has its tag. The
    /// model does not say, and the checker finds it the same way; when several fit, neither can tell.
    pub fn source(&self, claim: &ClaimInfo, removed: &Cell) -> Option<u32> {
        let mut found = self.bodies_of(claim.claim.target).into_iter().filter(|i| {
            self.get(CellAddr::Shell(*i, removed.parent))
                .is_some_and(|s| s.tag == removed.tag)
        });
        match (found.next(), found.next()) {
            (Some(i), None) => Some(i),
            _ => None,
        }
    }

    pub fn class(&self, inst: InstId) -> Option<&'a Sym> {
        self.model.insts.get(&inst).map(|i| &i.class)
    }

    /// Whether the instance states the fact with that value. `tag` may be stated several times (12.1).
    pub fn has_fact(&self, inst: InstId, fact: &str, value: &str) -> bool {
        self.stated(inst, fact).any(|v| &**v == value)
    }

    /// Every value the instance states for a fact.
    pub fn stated<'s>(&self, inst: InstId, fact: &'s str) -> impl Iterator<Item = &'a Sym> + 's
    where
        'a: 's,
    {
        let info = self.model.insts.get(&inst);
        info.into_iter()
            .flat_map(|i| &i.facts.facts)
            .filter(move |(k, _)| &**k == fact)
            .map(|(_, v)| v)
    }
}
