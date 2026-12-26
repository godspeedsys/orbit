//! Work package: foundation. Which blocks belong together and which may cut which, as far as parameters, footprints and
//! elevations say (3.2, 4.5): `BodyOf`, the roof assembly, and `Targets`, "deliberately a superset".

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::eval::cover::meet;
use crate::eval::run::Run;
use crate::eval::{Eval, Filter, Query};
use crate::ids::{InstId, MaterialId};
use crate::kinds::VoidRole;
use crate::num::{A_MIN, MIN_FEATURE};
use crate::value::Value;

/// What the blocks of a document declare about each other, in document order.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub(crate) struct Bonds {
    /// the blocks that declare something or are named; the others are none of the readers' business, so that a new block
    /// does not make every body look for its members again
    pub order: Vec<InstId>,
    /// `fuse`: the block that says so, and the one it names
    pub fuse: Vec<(InstId, InstId)>,
    /// `joins`: a roof, and the roof it joins
    pub joins: Vec<(InstId, InstId)>,
    /// `cut_by`: the block that is cut, and the one that cuts it
    pub cut_by: Vec<(InstId, InstId)>,
    /// "Blocks of one instance that share a material form one body" (9.4): the first of them, and each of the others
    pub kin: Vec<(InstId, InstId)>,
}

/// Everything that a chain of pairs leads to, the block itself among it.
fn closure(from: InstId, pairs: &[&(InstId, InstId)]) -> BTreeSet<InstId> {
    let mut beside: BTreeMap<InstId, Vec<InstId>> = BTreeMap::new();
    for (a, b) in pairs {
        beside.entry(*a).or_default().push(*b);
        beside.entry(*b).or_default().push(*a);
    }
    let mut found = BTreeSet::new();
    let mut open = vec![from];
    while let Some(i) = open.pop() {
        if found.insert(i) {
            open.extend(beside.get(&i).into_iter().flatten());
        }
    }
    found
}

impl Bonds {
    fn sorted(&self, found: &BTreeSet<InstId>, me: InstId) -> Vec<InstId> {
        let all: Vec<InstId> = self.order.iter().filter(|i| found.contains(i)).copied().collect();
        if all.is_empty() { vec![me] } else { all }
    }

    fn body(&self, me: InstId) -> Vec<InstId> {
        let pairs: Vec<_> = self.fuse.iter().chain(&self.joins).chain(&self.kin).collect();
        self.sorted(&closure(me, &pairs), me)
    }

    fn assembly(&self, me: InstId) -> Vec<InstId> {
        self.sorted(&closure(me, &self.joins.iter().collect::<Vec<_>>()), me)
    }

    /// The members of its fuse group that come after it.
    fn later(&self, me: InstId) -> Vec<InstId> {
        let group = self.sorted(&closure(me, &self.fuse.iter().collect::<Vec<_>>()), me);
        group.into_iter().skip_while(|i| *i != me).skip(1).collect()
    }
}

impl Run<'_> {
    /// The blocks that a parameter names.
    pub fn blocks_in(&self, inst: InstId, name: &str) -> Eval<Vec<InstId>> {
        fn all(v: &Value, out: &mut Vec<InstId>) {
            match v {
                Value::Block(b) => out.push(*b),
                Value::Anchor(a) => out.push(a.owner),
                Value::List(v) => v.iter().for_each(|v| all(v, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        if let Some(v) = self.param_if(inst, name)? {
            all(&v, &mut out);
        }
        Ok(out)
    }

    /// The query `Bonds`. A mistake in what one block says of others is that block's own.
    pub fn read_bonds(&self) -> Eval<Bonds> {
        let mut order = self.instances(&Filter { flag: Some("physical".into()), ..Filter::default() })?;
        let mut all = Bonds::default();
        // What stands for a block that is made of others: those.
        let parts = |i: InstId| self.quiet(|| self.leaves(i)).unwrap_or_default();
        // The first block of each material in each instance of a definition, the outermost that it is in.
        let mut first: BTreeMap<(InstId, BTreeSet<MaterialId>), InstId> = BTreeMap::new();
        for i in &order {
            let named = |key: &str| -> Vec<InstId> {
                let found = self.quiet(|| self.blocks_in(*i, key)).unwrap_or_default();
                found.into_iter().filter(|b| b != i).collect()
            };
            all.joins.extend(named("joins").into_iter().map(|b| (*i, b)));
            let (fuse, cut_by) = (named("fuse"), named("cut_by"));
            if !fuse.is_empty() || !cut_by.is_empty() {
                for part in parts(*i) {
                    all.fuse.extend(fuse.iter().flat_map(|b| parts(*b)).filter(|b| *b != part).map(|b| (part, b)));
                    all.cut_by.extend(cut_by.iter().map(|by| (part, *by)));
                }
            }
            let around = self.quiet(|| self.defined_around(*i)).unwrap_or_default();
            let (Some(whole), false) = (around.first(), matches!(self.is_composed(*i), Ok(true) | Err(_))) else { continue };
            // A block that cannot say what it is made of is blocked, and is a body by itself.
            let Some(made) = self.quiet(|| self.made_of(*i)) else { continue };
            match first.get(&(*whole, made.clone())) {
                Some(f) => all.kin.push((*f, *i)),
                None => {
                    first.insert((*whole, made), *i);
                }
            }
        }
        let pairs = all.fuse.iter().chain(&all.joins).chain(&all.cut_by).chain(&all.kin);
        let named: BTreeSet<InstId> = pairs.flat_map(|(a, b)| [*a, *b]).collect();
        order.retain(|i| named.contains(i));
        all.order = order;
        Ok(all)
    }

    /// The query `BodyOf(inst)`: itself, its fuse group, its roof assembly, or its defined instance and material.
    pub fn read_body_of(&self, inst: InstId) -> Eval<Vec<InstId>> {
        Ok(self.get::<Bonds>(Query::Bonds)?.body(inst))
    }

    /// The members of a roof's assembly: "the closure of `joins`".
    pub fn assembly(&self, roof: InstId) -> Eval<Vec<InstId>> {
        if !self.has_param(roof, "joins")? {
            return Ok(vec![roof]);
        }
        Ok(self.get::<Bonds>(Query::Bonds)?.assembly(roof))
    }

    /// Whether two blocks overlap in plan. A block that is blocked overlaps nothing: it has no solid to cut.
    pub fn overlap(&self, a: InstId, b: InstId) -> bool {
        // Most blocks of a document are nowhere near each other, and that is told from their bounds.
        if !matches!((self.plan_bounds(a), self.plan_bounds(b)), (Ok(a), Ok(b)) if meet(&a, &b)) {
            return false;
        }
        match (self.footprint(a), self.footprint(b)) {
            (Ok(a), Ok(b)) => a.intersect(&b).area() > A_MIN,
            _ => false,
        }
    }

    /// A block and the instances of definitions round it: what they declare of themselves holds for each of their blocks.
    pub fn speaks_for(&self, inst: InstId) -> Eval<Vec<InstId>> {
        let mut all = vec![inst];
        all.extend(self.defined_around(inst)?.into_iter().rev());
        Ok(all)
    }

    /// The blocks that this one is declared to cut, and as what: each once, whichever of the two says so. A group, or an
    /// instance of a definition, stands for the blocks in it.
    pub fn declared_cuts(&self, inst: InstId) -> Eval<Vec<(InstId, VoidRole)>> {
        let bonds = self.get::<Bonds>(Query::Bonds)?;
        let mut found = Vec::new();
        for by in self.speaks_for(inst)? {
            for b in self.blocks_in(by, "through")? {
                found.extend(self.leaves(b)?.into_iter().map(|i| (i, VoidRole::Passage)));
            }
            // What it is made of does not cut the rest of it.
            if by != inst {
                found.retain(|(i, _)| !self.is_inside(*i, by));
            }
        }
        let cuts = |by: InstId| by == inst || self.is_inside(inst, by);
        found.extend(bonds.cut_by.iter().filter(|(_, by)| cuts(*by)).map(|(cut, _)| (*cut, VoidRole::CutBy)));
        found.extend(bonds.later(inst).into_iter().map(|b| (b, VoidRole::Fuse)));
        let mut seen = BTreeSet::from([inst]);
        found.retain(|(i, _)| seen.insert(*i));
        Ok(found)
    }

    /// The blocks that this one may cut: the declared ones first. `Claims` then says where it really does.
    pub fn standard_targets(&self, inst: InstId) -> Eval<Vec<InstId>> {
        // One that is made of others cuts nothing itself but its hole: its blocks do.
        let composed = self.is_composed(inst)?;
        let mut found: Vec<InstId> = Vec::new();
        if !composed {
            found.extend(self.declared_cuts(inst)?.into_iter().map(|(b, _)| b));
        }
        // The host, and what stands under it: "a guest that reaches below its host … also claims its void in each wall-like
        // block of the support chain below" (4.4).
        if let Some(face) = self.face_named(inst, "in")? {
            let mut at = Some(face.owner);
            let mut under = BTreeSet::new();
            while let Some(host) = at.filter(|h| under.insert(*h)) {
                found.push(host);
                at = self.support(host)?;
            }
        }
        if composed {
            return Ok(found);
        }
        // What a definition does with its top it does with its blocks.
        let whole = self.meets_as(inst)?;
        let schema = self.schema(whole)?;
        let through = self.is_automatic(inst, "through")?;
        // "Only a kind with an automatic top takes part" (4.5 rule 1), whether this one states it or not.
        if schema.auto_top.is_some() && !schema.flags.site && through {
            for other in self.instances(&Filter { flag: Some("covers".into()), ..Filter::default() })? {
                if other == inst || found.contains(&other) {
                    continue;
                }
                // "Whose footprint its own overlaps below that top." The elevations are the cheaper question, and a floor
                // that ends below the block is not in its way either.
                let (Ok(base), Ok((foot, _)), Ok(top)) = (self.base(other), self.vertical(whole), self.top(whole)) else { continue };
                let beneath = matches!(self.level_band(other), Ok(Some((_, z))) if z <= foot + MIN_FEATURE);
                if base < top && !beneath && self.overlap(inst, other) {
                    found.push(other);
                }
            }
        }
        if through {
            found.extend(self.borne_by(inst)?);
        }
        found.extend(self.seats(inst)?.iter().map(|s| s.site));
        let mut seen = BTreeSet::from([inst]);
        found.retain(|i| seen.insert(*i));
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closures_follow_every_pair_both_ways() {
        let i = InstId;
        let b = Bonds {
            order: [4, 1, 2, 3, 5, 6, 8, 9].map(i).to_vec(),
            fuse: vec![(i(1), i(2)), (i(3), i(2))],
            joins: vec![(i(5), i(6))],
            cut_by: vec![],
            kin: vec![(i(8), i(9))],
        };
        assert_eq!(b.body(i(1)), [1, 2, 3].map(i));
        assert_eq!(b.body(i(3)), [1, 2, 3].map(i));
        assert_eq!(b.body(i(4)), [i(4)]);
        assert_eq!(b.body(i(6)), [5, 6].map(i));
        assert_eq!(b.assembly(i(1)), [i(1)], "a fused block is of no assembly");
        assert_eq!(b.later(i(1)), [2, 3].map(i));
        assert_eq!(b.later(i(3)), []);
        assert_eq!(b.body(i(9)), [8, 9].map(i), "one definition and material");
        assert_eq!(b.later(i(8)), [], "blocks of one definition do not cut each other");
        assert_eq!(b.body(i(7)), [i(7)], "one that is not physical");
    }

    /// "A block named in another's `cut_by` names that block"; `through` names what it says; of a fused group the earlier
    /// claims on the later.
    #[test]
    fn declared_targets() {
        let cat = crate::kinds::Catalog::builtin(1);
        let text = "box a { size: (1m, 1m, 1m) }\nbox b { size: (1m, 1m, 1m) }\n\
                    box c { size: (1m, 1m, 1m), through: a }\nbox d { size: (1m, 1m, 1m), cut_by: b }\n\
                    box e { size: (1m, 1m, 1m), fuse: a }\nbox f { size: (1m, 1m, 1m) }\n";
        let doc = crate::lang::bare_with("t.oil", text, &cat).doc;
        let limits = crate::eval::Limits::default();
        let run = Run::new(&doc, &cat, &limits, Default::default(), Default::default());
        let all = run.get::<Vec<InstId>>(Query::Find(crate::eval::query::Sought {
            kind: None,
            class: None,
            flag: Some("physical".into()),
        }));
        let all = all.unwrap();
        let named = |i: &InstId| run.spell(&run.path_of(*i));
        let of = |q: fn(InstId) -> Query, name: &str| -> Vec<String> {
            let i = *all.iter().find(|i| named(i) == name).unwrap();
            run.get::<Vec<InstId>>(q(i)).unwrap().iter().map(named).collect()
        };
        for (who, targets, body) in [
            ("a", vec!["e"], vec!["a", "e"]),
            ("b", vec!["d"], vec!["b"]),
            ("c", vec!["a"], vec!["c"]),
            ("d", vec![], vec!["d"]),
            ("e", vec![], vec!["a", "e"]),
            ("f", vec![], vec!["f"]),
        ] {
            assert_eq!(of(Query::Targets, who), targets, "{who}");
            assert_eq!(of(Query::BodyOf, who), body, "{who}");
        }
    }
}
