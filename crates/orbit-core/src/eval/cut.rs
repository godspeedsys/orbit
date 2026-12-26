//! Work package: foundation. What blocks declare about each other in space (4.5): a block that is built up to the covers it
//! is `under`, and the passages of one block in another, `through`, `cut_by` and `fuse`.

use crate::eval::cap::{grown_by, passes};
use crate::eval::cover::{By, Capped, Crossed};
use crate::eval::hull::hull;
use crate::eval::model::{Relation, RelationKind};
use crate::eval::run::Run;
use crate::eval::{Eval, Query};
use crate::ids::InstId;
use crate::kernel::{Cell, ConvexRegion};
use crate::kinds::{Claim, Envelope, Part, VoidRole};

impl Run<'_> {
    /// What a block with a body owes a touch to because of this section, for the verifier: whom it names in `through`,
    /// `cut_by`, `fuse` and `under`, and the covers that it was built up to without a word. A passage that nobody declared
    /// is known from its claim.
    pub fn bound_to(&self, inst: InstId) -> Eval<Vec<Relation>> {
        let room = |of: InstId| self.clear_of(of);
        let mut found: Vec<Relation> = Vec::new();
        let mut add = |kind, object, clear, auto| {
            if object != inst && !found.iter().any(|r| r.kind == kind && r.object == object) {
                found.push(Relation { kind, subject: inst, object, clear, auto });
            }
        };
        for b in self.blocks_in(inst, "through")? {
            // A group owes a touch with each of its blocks; an instance of a definition is one thing.
            let all = if self.defined_by(b)?.is_some() { vec![b] } else { self.leaves(b)? };
            for b in all {
                add(RelationKind::Through, b, room(inst)?, false);
            }
        }
        for b in self.blocks_in(inst, "cut_by")? {
            // The room is that of the block that passes.
            add(RelationKind::CutBy, b, room(b)?, false);
        }
        for b in self.blocks_in(inst, "fuse")? {
            add(RelationKind::Fuse, b, 0.0, false);
        }
        for b in self.blocks_in(inst, "under")? {
            add(RelationKind::Under, b, 0.0, false);
        }
        if self.vertical(inst)?.1.is_none() {
            for i in 0..u32::try_from(self.parts_of(inst)?.len()).unwrap_or(u32::MAX) {
                if let By::Cover(c) = self.get::<Capped>(Query::TopSeg(inst, i))?.by {
                    add(RelationKind::Under, c, 0.0, true);
                }
            }
        }
        // What its blocks stop under, it stops under.
        if self.is_composed(inst)? {
            let top = self.top(inst)?;
            if self.is_automatic(inst, "under")? {
                for c in self.get::<Vec<Crossed>>(Query::Crossed(inst))?.iter().filter(|c| top <= c.top + crate::num::TOL) {
                    add(RelationKind::Under, c.cover, 0.0, true);
                }
            }
            return Ok(found);
        }
        // The roofs that stand on it, which it follows.
        for c in self.get::<Vec<Vec<InstId>>>(Query::Caps(inst))?.iter().filter_map(|g| g.first()) {
            if self.get::<Option<(f64, f64)>>(Query::Soffit(*c, inst)).is_ok_and(|z| z.is_some()) {
                add(RelationKind::Under, *c, 0.0, true);
            }
        }
        if self.meets_as(inst)? == inst && self.is_automatic(inst, "under")? {
            for c in self.stopping(inst, &self.get::<Envelope>(Query::Envelope(inst))?.parts)? {
                add(RelationKind::Under, c.cover, 0.0, true);
            }
        }
        Ok(found)
    }

    /// What a kind has to keep to in its claims: "a `Claim`'s regions must be bounded, and the engine rejects one that is not"
    /// (5.1), and a target that `Targets` does not name would never learn of the claim (3.2).
    pub fn admit(&self, inst: InstId, claims: &[Claim]) -> Eval<()> {
        if claims.is_empty() {
            return Ok(());
        }
        let targets = self.get::<Vec<InstId>>(Query::Targets(inst))?;
        for c in claims {
            let what = |fault: &str| format!("the hole that `{}` makes in `{}` {fault}", self.path_of(inst), self.path_of(c.target));
            if c.region.iter().any(|r| !r.is_bounded()) {
                return Err(self.internal(what("has no end")));
            }
            if !targets.contains(&c.target) {
                return Err(self.internal(what("is in a block that its kind does not name among its `targets`")));
            }
        }
        Ok(())
    }

    /// The block's own cells as others lose them: "the passage is the block's shell, cell by cell. A kind made of thin members …
    /// passes as the convex hull of each run instead", and `clear` more on every side.
    pub fn passage(&self, inst: InstId, cells: &[&Cell], clear: f64) -> Eval<Vec<ConvexRegion>> {
        if !self.schema(inst)?.flags.gross {
            return Ok(cells.iter().map(|c| grown_by(c, clear)).collect());
        }
        let mut runs: Vec<((InstId, u16), Vec<&Cell>)> = Vec::new();
        for c in cells {
            let run = (c.tag.inst, c.tag.part);
            match runs.iter_mut().find(|(r, _)| *r == run) {
                Some((_, list)) => list.push(c),
                None => runs.push((run, vec![c])),
            }
        }
        let whole = |(_, run): &(_, Vec<&Cell>)| {
            hull(run, clear).ok_or_else(|| self.internal("a run of members has no volume".into()))
        };
        runs.iter().map(whole).collect()
    }

    /// The default of `BlockKind::claims`: the void of a guest in its host; what is declared: "X loses this block's passage";
    /// `cut_by` is "the same relation declared from the other side"; and `fuse` is a claim of "the earlier block on the
    /// later"; the passages of rule 3; the pockets of a beam (rule 5); and what the site yields (rule 6).
    pub fn standard_claims(&self, inst: InstId) -> Eval<Vec<Claim>> {
        let mut all = self.hosted_claims(inst)?;
        if self.is_composed(inst)? {
            return Ok(all);
        }
        let whole = self.meets_as(inst)?;
        let declared = self.declared_cuts(inst)?;
        let through = self.is_automatic(inst, "through")?;
        let passed = match through {
            true => self.get::<Vec<Crossed>>(Query::Crossed(whole))?.to_vec(),
            false => Vec::new(),
        };
        let borne = if through { self.borne_by(inst)? } else { Vec::new() };
        let seats = self.seats(inst)?;
        if declared.is_empty() && passed.is_empty() && borne.is_empty() && seats.is_empty() {
            return Ok(all);
        }
        let clear = self.clear_of(inst)?;
        let shell = self.get::<Vec<Part>>(Query::Shell(inst))?;
        let cells: Vec<&Cell> = shell.iter().flat_map(|p| &p.solid.cells).collect();
        let claim = |target, role, region| Claim { target, region, role, face: None };
        for (target, role) in declared {
            // Two blocks that are one leave no gap between them.
            let room = if role == VoidRole::Fuse { 0.0 } else { clear };
            let region = match role {
                // What is one body with it keeps its own shape, thin members and all.
                VoidRole::Fuse => cells.iter().map(|c| grown_by(c, room)).collect(),
                _ => self.passage(inst, &cells, room)?,
            };
            all.push(claim(target, role, region));
        }
        // "Above the cover's top surface: the block passes through, and the cover loses the block's passage" (rule 3).
        if !passed.is_empty() {
            let gross = self.schema(inst)?.flags.gross;
            let spans = self.spans_in(inst, whole, &cells)?;
            for c in passed {
                let through = cells.iter().zip(&spans).filter(|(cell, s)| match gross {
                    // Of a run the whole passes, whichever of its members reach so far.
                    true => s.reach > c.top + crate::num::TOL,
                    false => passes(cell, s, &c),
                });
                let through: Vec<&Cell> = through.map(|(cell, _)| *cell).collect();
                if !through.is_empty() {
                    all.push(claim(c.cover, VoidRole::Passage, self.passage(inst, &through, clear)?));
                }
            }
        }
        for b in borne {
            all.push(claim(b, VoidRole::Pocket, self.passage(inst, &cells, 0.0)?));
        }
        all.extend(self.seat_claims(inst, &cells, &seats)?);
        Ok(all)
    }

    /// How much room a block leaves round it where it passes: what it says, or an instance of a definition that it is in.
    fn clear_of(&self, inst: InstId) -> Eval<f64> {
        for by in self.speaks_for(inst)? {
            if let Some(d) = self.length_if(by, "clear")? {
                return Ok(d.max(0.0));
            }
        }
        Ok(0.0)
    }

    /// "A beam that bears into a face of a building block (`bear` > 0) claims its own pocket in the block that owns the face …
    /// Into a site block it needs none" (rule 5): the blocks at its two ends.
    pub fn borne_by(&self, inst: InstId) -> Eval<Vec<InstId>> {
        let mut found: Vec<InstId> = Vec::new();
        if self.length_if(inst, "bear")?.is_none_or(|d| d <= 0.0) {
            return Ok(found);
        }
        let Some(path) = self.own_path(inst)? else { return Ok(found) };
        let declared = self.declared_cuts(inst)?;
        for owner in path.ends.iter().flatten().map(|a| a.owner) {
            let flags = self.schema(owner)?.flags;
            let named = declared.iter().any(|(b, _)| *b == owner) || found.contains(&owner);
            if flags.physical && !flags.site && owner != inst && !named {
                found.push(owner);
            }
        }
        Ok(found)
    }
}
