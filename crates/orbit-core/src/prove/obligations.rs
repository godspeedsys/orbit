//! Work package: Verification. Implements the list of obligations the prover owes evidence for (12.3), and files the
//! evidence under them.
//!
//! The list is worked out from the same tables the checker works it out from: the instances and their facts, the classes,
//! the relations, the claims, the clearances and the roof rows. The checker does not read this list to learn what must be
//! proved; an obligation left out of it is refused under E1.

use std::collections::{BTreeMap, BTreeSet};

use orbit_base::bundle::{
    Certificate, Evidence, Obligation, ObligationClass, ProofBundle, RoofRow,
};
use orbit_base::class::{class_table, ClassSpec, Expect};

use crate::eval::Relation;
use crate::ids::{InstId, Sym};
use crate::prove::cells::{place, Cells};
use crate::prove::contacts::{real, Table};
use crate::prove::narrow::apart;
use crate::prove::pairs::{Meetings, Pair};
use crate::prove::support::{self, Support};
use crate::prove::tiling::Losses;
use crate::prove::{hosting, roofs};

/// "The checker recomputes from the bundle" (12.1).
fn data() -> Evidence {
    Evidence::Certificates(vec![Certificate::Data])
}

#[derive(Default)]
struct Filing {
    rows: Vec<Obligation>,
    /// the names used, whatever the order of their subjects
    names: BTreeSet<(ObligationClass, Vec<InstId>)>,
}

impl Filing {
    /// Files a row. Two bodies of one definition share an id, and their rows a name.
    fn add(&mut self, class: ObligationClass, subjects: &[InstId], evidence: Evidence) {
        let mut name = subjects.to_vec();
        name.sort_unstable();
        self.names.insert((class, name));
        self.rows.push(Obligation {
            class,
            subjects: subjects.to_vec(),
            evidence,
        });
    }

    /// Files a row unless there is one of that name.
    fn owe(
        &mut self,
        class: ObligationClass,
        subjects: &[InstId],
        evidence: impl FnOnce() -> Evidence,
    ) {
        let mut name = subjects.to_vec();
        name.sort_unstable();
        if !self.names.contains(&(class, name)) {
            self.add(class, subjects, evidence());
        }
    }
}

/// Every obligation of the model with its evidence, in a fixed order: the bodies, the pairs of bodies, the claims, the
/// relations, the clearances, the roofs, and what the instances owe by their class and their kind.
pub fn evidence(
    cells: &Cells,
    meetings: &Meetings,
    table: &Table,
    bundle: &ProofBundle,
) -> Vec<Obligation> {
    use ObligationClass::*;
    let mut out = Filing::default();
    bodies(cells, meetings, table, &mut out);
    for ((i, j), pairs) in &meetings.between {
        let id = |k: &u32| cells.model.bodies.get(*k as usize).map(|b| b.id);
        if let (Some(a), Some(b)) = (id(i), id(j)) {
            out.add(C1, &[a, b], apart(cells, pairs.iter().copied()));
        }
    }
    // The voids with a face, by guest and host.
    let mut voids: BTreeMap<[InstId; 2], Vec<usize>> = BTreeMap::new();
    for (i, c) in bundle.claims.iter().enumerate() {
        if c.face.is_some() {
            voids.entry([c.claimant, c.target]).or_default().push(i);
        }
    }
    for c in &bundle.claims {
        let subjects = [c.claimant, c.target];
        out.owe(G5, &subjects, data);
        if let Some(list) = voids.get(&subjects) {
            out.owe(H1, &subjects, || hosted(cells, bundle, list));
        }
    }
    relations(cells, table, &mut out);
    let mut zones: BTreeMap<InstId, Vec<u32>> = BTreeMap::new();
    for (i, (owner, _)) in cells.zones.iter().enumerate() {
        zones.entry(*owner).or_default().push(place(i));
    }
    let free = |owner: InstId| clearance(cells, meetings, zones.get(&owner));
    for (owner, _) in &cells.zones {
        out.owe(L1, &[*owner], || free(*owner));
    }
    for r in &bundle.roofs {
        roof(cells, table, r, &mut out);
    }
    let guests: BTreeSet<InstId> = voids.keys().map(|[guest, _]| *guest).collect();
    let roofs: BTreeSet<InstId> = (bundle.roofs.iter())
        .flat_map(|r| r.members.iter().copied())
        .collect();
    let classes: BTreeMap<Sym, ClassSpec> = class_table()
        .into_iter()
        .map(|c| (c.name.clone(), c))
        .collect();
    for row in &bundle.instances {
        let kind = bundle.kinds.get(row.kind as usize);
        let class = kind.and_then(|k| classes.get(&k.class));
        let expects =
            (class.iter().flat_map(|c| &c.expects)).chain(kind.iter().flat_map(|k| &k.expects));
        let mut owed: Vec<ObligationClass> = expects
            .filter(|e| applies(cells, row.inst, e))
            .map(|e| e.class)
            .collect();
        // "Fact `motion` is not `none`" (12.3): a door that states none is taken to swing.
        let motion = cells.stated(row.inst, "motion").next();
        if kind.is_some_and(|k| &*k.class == "door") && motion.is_none_or(|m| &**m != "none") {
            owed.extend([L1, R1]);
        }
        for class in owed {
            let subjects = [row.inst];
            match class {
                L1 => out.owe(L1, &subjects, || free(row.inst)),
                R1 if &*row.facts.rules == "none" => {}
                R1 => out.owe(R1, &subjects, data),
                // Filed by claim. Without a claim that names a face there is nothing to show.
                H1 => {
                    if !guests.contains(&row.inst) {
                        out.owe(H1, &subjects, || Evidence::Nothing);
                    }
                }
                // Filed by roof row.
                F1 | F2 | F3 => {
                    if !roofs.contains(&row.inst) {
                        out.owe(class, &subjects, || Evidence::Nothing);
                    }
                }
                // Filed by body.
                S1 => {
                    if !cells.has(row.inst) && !kind.is_some_and(|k| k.may_be_empty) {
                        out.owe(S1, &subjects, || Evidence::Nothing);
                    }
                }
                other => out.owe(other, &subjects, || Evidence::Nothing),
            }
        }
    }
    if !bundle.issued.is_empty() {
        out.owe(D1, &[], data);
    }
    out.rows
}

fn applies(cells: &Cells, inst: InstId, e: &Expect) -> bool {
    e.when.iter().all(|(k, v)| cells.has_fact(inst, k, v))
}

/// H1 for every void that one guest has in one host, by their places among the claims: they are filed under one name, so
/// what they show is put together.
fn hosted(cells: &Cells, bundle: &ProofBundle, voids: &[usize]) -> Evidence {
    let mut all = Vec::new();
    for i in voids {
        let (Some(claim), Some(row)) = (cells.model.claims.get(*i), bundle.claims.get(*i)) else {
            continue;
        };
        let Some(face) = &row.face else {
            continue;
        };
        match hosting::hosted(cells, place(*i), claim, face) {
            Evidence::Certificates(list) => all.extend(list),
            open => return open,
        }
    }
    Evidence::Certificates(all)
}

fn bodies(cells: &Cells, meetings: &Meetings, table: &Table, out: &mut Filing) {
    use ObligationClass::*;
    let losses = Losses::of(cells);
    let support = Support::of(cells, meetings, table);
    let none = Vec::new();
    for (i, body) in cells.model.bodies.iter().enumerate() {
        let (i, id) = (place(i), [body.id]);
        for class in [G1, G3, G4] {
            out.add(class, &id, data());
        }
        let own: &Vec<Pair> = meetings.within.get(&i).unwrap_or(&none);
        out.add(G2, &id, apart(cells, own.iter().copied()));
        out.add(G5, &id, losses.tiling(cells, i));
        if support::owes(cells, body) {
            out.add(S1, &id, support.evidence(cells, i));
        }
    }
}

/// C2 for every pair of blocks a relation joins, when its subject has cells (an `opening` has none).
fn relations(cells: &Cells, table: &Table, out: &mut Filing) {
    let mut by_pair: BTreeMap<[InstId; 2], Vec<&Relation>> = BTreeMap::new();
    for r in &cells.model.relations {
        if cells.has(r.subject) {
            // Two blocks may each name the other; the checker reads both under one name.
            let twin = by_pair.contains_key(&[r.object, r.subject]);
            let pair = if twin {
                [r.object, r.subject]
            } else {
                [r.subject, r.object]
            };
            by_pair.entry(pair).or_default().push(r);
        }
    }
    for (pair, list) in by_pair {
        out.add(ObligationClass::C2, &pair, real(cells, table, &list, pair));
    }
}

/// L1 for one block, by the places of its zones: they are apart from every solid cell, its own included. That each zone is where its kind
/// says, the checker finds from the cells it stands on.
fn clearance(cells: &Cells, meetings: &Meetings, zones: Option<&Vec<u32>>) -> Evidence {
    let near = |i: &u32| meetings.zones.get(i);
    let pairs = zones.into_iter().flatten().filter_map(near).flatten();
    apart(cells, pairs.copied())
}

/// F1 to F3 for a roof row.
fn roof(cells: &Cells, table: &Table, r: &RoofRow, out: &mut Filing) {
    use ObligationClass::*;
    let Some(main) = r.members.first() else {
        return;
    };
    out.owe(F1, &[*main], || roofs::cover(cells, r));
    // The row's flag cannot waive what the fact of a member asks for.
    let asked = |m: &InstId| cells.has_fact(*m, "enclosed", "true");
    if r.enclosed || r.members.iter().any(asked) {
        out.owe(F2, &[*main], || roofs::closed(cells, table, r));
    }
    for (_, _, under) in r.edges.iter().flat_map(|e| &e.over) {
        out.owe(F3, &[*under, *main], || {
            roofs::borne(cells, table, r, *under)
        });
    }
}
