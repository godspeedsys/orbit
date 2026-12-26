//! Work package: foundation. A block and what lies over it, as a matter of solids (4.5, 6.6): the covers that it is built up
//! or down to, `Shell = (Tall ∩ Cover) ∪ (Envelope \ prism(plan(Cover)))`, and rule 3 for the covers that it crosses.

use std::collections::BTreeSet;

use crate::diag::codes;
use crate::eval::cover::{Capped, Crossed};
use crate::eval::param::metres;
use crate::eval::run::Run;
use crate::eval::{Eval, Filter, Query};
use crate::ids::{InstId, Loc, RecordId, Sym};
use crate::kernel::{Cell, ConvexRegion, Solid};
use crate::kinds::{CapMode, Covers, Envelope, Part, PlanRole};
use crate::lang::expr::checker::{diag, quoted};
use crate::num::{Plane, TOL, V3};

const UPRIGHT: f64 = 1.0e-9;
/// Less than this is no part of a block: a tenth of a cubic centimetre.
const NOTHING: f64 = 1.0e-7;

/// The upright prism round a region: its planes that stand.
pub(crate) fn prism_of(region: &ConvexRegion) -> ConvexRegion {
    ConvexRegion { planes: region.planes.iter().filter(|p| p.n.z.abs() <= UPRIGHT).copied().collect() }
}

/// What a cell takes up, and `d` more on every side.
pub(crate) fn grown_by(cell: &Cell, d: f64) -> ConvexRegion {
    ConvexRegion { planes: cell.sides().map(|(_, p)| Plane { n: p.n, d: p.d + d }).collect() }
}

fn volume(cells: &[Cell]) -> f64 {
    cells.iter().map(Cell::volume).sum()
}

/// A cell with a level top built up to `z`. One that ends otherwise has no cross-section to go on with, and stays.
fn raised(cell: &Cell, z: f64) -> Option<Cell> {
    let up: Vec<&Plane> = cell.sides().map(|(_, p)| p).filter(|p| p.n.z > UPRIGHT).collect();
    let level = up.len() == 1 && up.iter().all(|p| p.n.z >= 1.0 - UPRIGHT && p.d < z - TOL);
    // What leans is no longer its own prism farther up.
    let upright = cell.sides().all(|(_, p)| p.n.z.abs() <= UPRIGHT || p.n.z.abs() >= 1.0 - UPRIGHT);
    if !level || !upright {
        return None;
    }
    let faces = cell.sides().map(|(f, p)| {
        let p = if p.n.z > UPRIGHT { Plane { n: V3::Z, d: z } } else { *p };
        (p, f.origin.clone())
    });
    Cell::from_faces(faces).map(|c| c.stamped(&cell.tag, cell.parent))
}

/// `Tall` for one of the cells of a block: built up to `z` where no other cell of the block stands on it. Of a wall that is
/// built in bands (4.6) only the uppermost grows: where a lower one is wider, something else has cut the wall above it.
fn tall(cell: &Cell, all: &[Cell], z: f64) -> Vec<Cell> {
    let top = cell.extent(V3::Z).1;
    let run = |o: &&Cell| o.tag.inst == cell.tag.inst && o.tag.part == cell.tag.part;
    if all.iter().filter(run).any(|o| o.extent(V3::Z).1 > top + TOL) {
        return vec![cell.clone()];
    }
    let Some(whole) = raised(cell, z) else { return vec![cell.clone()] };
    let reach = whole.aabb();
    let mut free = Solid { cells: vec![whole.clone()] };
    for other in all.iter().filter(|o| *o != cell && o.extent(V3::Z).0 >= top - TOL && o.aabb().overlaps(&reach)) {
        free = free.subtract_region(&prism_of(&grown_by(other, 0.0))).0;
    }
    if free.cells.len() == 1 && free.cells.first() == Some(&whole) {
        return vec![whole];
    }
    let above = free.clip(&ConvexRegion { planes: vec![Plane { n: -V3::Z, d: -top }] });
    std::iter::once(cell.clone()).chain(above.cells).collect()
}

/// What of some cells lies under a cover, trimmed to it, and what lies beside it. A cover is all that is under any of its
/// regions: over a valley two parts of a roof lie over each other, and `Cover` is the region `z <= U` with `U` the higher
/// of the two (6.5, 6.6).
fn under(cells: Vec<Cell>, cover: &[ConvexRegion]) -> (Vec<Cell>, Vec<Cell>) {
    let mut found = Vec::new();
    let mut beside = Solid { cells };
    // Over the undersides so far, though in plan it is beneath one.
    let mut above = Solid::default();
    for region in cover {
        let (rest, more) = above.subtract_region(region);
        found.extend(more.cells);
        above = rest;
        let (rest, beneath) = beside.subtract_region(&prism_of(region));
        beside = rest;
        let (rest, more) = beneath.subtract_region(region);
        found.extend(more.cells);
        above.cells.extend(rest.cells);
    }
    (found, beside.cells)
}

/// The capping formula of 4.5 for one cell of a block: what stands under the covers and what beside them. A block that is
/// under several covers ends under each of them, the lowest at any place.
fn capped(cell: &Cell, all: &[Cell], covers: &[Vec<ConvexRegion>], z: f64) -> (Vec<Cell>, Vec<Cell>) {
    let mut beside = tall(cell, all, z);
    let grown = beside.first() != Some(cell) || beside.len() > 1;
    let mut below: Vec<Cell> = Vec::new();
    for cover in covers {
        let (more, rest) = under(beside, cover);
        beside = rest;
        let (kept, clear) = under(below, cover);
        below = kept;
        below.extend(clear);
        below.extend(more);
    }
    if grown {
        beside = Solid { cells: beside }.clip(&grown_by(cell, 0.0)).cells;
    }
    (below, beside)
}

/// How far down and up the block goes where one of its cells is: a wall is built in bands where its corners differ in
/// height, and what ends in a floor is the wall and not the band.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Span {
    foot: f64,
    pub reach: f64,
}

/// The spans of the cells of a block. `gross`: a run of thin members goes as far as any of them.
pub(crate) fn spans(cells: &[&Cell], gross: bool) -> Vec<Span> {
    let own: Vec<(f64, f64)> = cells.iter().map(|c| c.extent(V3::Z)).collect();
    let same = |a: &Cell, b: &Cell| a.tag.inst == b.tag.inst && a.tag.part == b.tag.part;
    let mut all: Vec<Span> = own.iter().map(|(foot, reach)| Span { foot: *foot, reach: *reach }).collect();
    if gross {
        for (c, s) in cells.iter().zip(&mut all) {
            for (_, (low, high)) in cells.iter().zip(&own).filter(|(o, _)| same(c, o)) {
                *s = Span { foot: s.foot.min(*low), reach: s.reach.max(*high) };
            }
        }
        return all;
    }
    // Which cells stand on which.
    let mut stands: Vec<(usize, usize)> = Vec::new();
    for (i, (a, (_, top))) in cells.iter().zip(&own).enumerate() {
        for (j, (b, (foot, _))) in cells.iter().zip(&own).enumerate() {
            let touch = i != j && (foot - top).abs() <= TOL && same(a, b);
            if touch && volume(&Solid { cells: vec![(*b).clone()] }.clip(&prism_of(&grown_by(a, 0.0))).cells) > NOTHING {
                stands.push((i, j));
            }
        }
    }
    // From the top down for what is reached, and from the bottom up for what it stands on.
    let foot_of = |i: usize| own.get(i).map_or(0.0, |z| z.0);
    stands.sort_by(|a, b| foot_of(b.1).total_cmp(&foot_of(a.1)));
    for (i, j) in &stands {
        let above = all.get(*j).map_or(f64::NEG_INFINITY, |s| s.reach);
        if let Some(s) = all.get_mut(*i) {
            s.reach = s.reach.max(above);
        }
    }
    for (i, j) in stands.iter().rev() {
        let below = all.get(*i).map_or(f64::INFINITY, |s| s.foot);
        if let Some(s) = all.get_mut(*j) {
            s.foot = s.foot.min(below);
        }
    }
    all
}

/// Whether a block ends in a cover, at one of its cells: "at or below the top surface" (rule 3).
fn stops(cell: &Cell, span: &Span, cover: &Crossed) -> bool {
    span.foot < cover.high - TOL && cell.extent(V3::Z).1 > cover.low + TOL && span.reach <= cover.top + TOL
}

/// Whether it goes through it there: it ends "above the cover's top surface".
pub(crate) fn passes(cell: &Cell, span: &Span, cover: &Crossed) -> bool {
    span.foot < cover.high - TOL && cell.extent(V3::Z).1 > cover.low + TOL && span.reach > cover.top + TOL
}

fn cells_of(parts: &[Part]) -> Vec<&Cell> {
    parts.iter().flat_map(|p| &p.solid.cells).collect()
}

/// A cover with its underside over a block and the regions beneath it.
struct Over {
    /// the block that was named, or found, of its assembly
    name: InstId,
    low: f64,
    high: f64,
    regions: Vec<ConvexRegion>,
}

impl Run<'_> {
    /// The query `Caps(inst)`: the covers that a block is cut to, each with its whole assembly: the declared ones, those whose
    /// slope its automatic top follows, and "any roof that is `on` it" (rule 4). A block that is not trimmed has its top at
    /// the underside already.
    pub fn read_caps(&self, inst: InstId) -> Eval<Vec<Vec<InstId>>> {
        if self.cap_mode(inst)? != CapMode::Trim {
            return Ok(Vec::new());
        }
        let mut named = self.blocks_in(inst, "under")?;
        if self.vertical(inst)?.1.is_none() {
            for i in 0..u32::try_from(self.parts_of(inst)?.len()).unwrap_or(u32::MAX) {
                named.extend(self.get::<Capped>(Query::TopSeg(inst, i))?.slope());
            }
        }
        named.extend(self.roofs_on(inst)?);
        let mut all: Vec<Vec<InstId>> = Vec::new();
        for c in named {
            if c != inst && !all.iter().any(|g| g.contains(&c)) {
                let mut group = self.assembly(c)?;
                // The one that was named first: messages speak of it.
                group.retain(|m| *m != c && *m != inst);
                group.insert(0, c);
                all.push(group);
            }
        }
        Ok(all)
    }

    /// The roofs that stand on an enclosing block, and the one that generated it: "the dormer's walls are … capped by the
    /// dormer's own cover" (6.7), whatever they say of the vertical rule.
    fn roofs_on(&self, inst: InstId) -> Eval<Vec<InstId>> {
        let schema = self.schema(inst)?;
        let mut found = Vec::new();
        if schema.flags.site || self.plan_role(inst)? != PlanRole::Encloses {
            return Ok(found);
        }
        if let Some(by) = self.parent_of(inst).filter(|_| self.own_record(inst).is_none()) {
            found.extend(Some(by).filter(|by| self.schema(*by).is_ok_and(|s| s.flags.covers == Covers::Children)));
        }
        if self.is_automatic(inst, "under")? {
            for r in self.instances(&Filter { class: Some("roof".into()), ..Filter::default() })? {
                // A roof that cannot say what it stands on has no underside either.
                if self.supports(r).is_ok_and(|on| on.contains(&inst)) {
                    found.push(r);
                }
            }
        }
        Ok(found)
    }

    /// The covers of a list of assemblies that lie over the block, and the names of the blocked ones.
    fn overhead_of(&self, inst: InstId, groups: &[Vec<InstId>]) -> (Vec<Over>, Vec<InstId>) {
        let (mut found, mut lost) = (Vec::new(), Vec::new());
        for group in groups {
            let Some(name) = group.first().copied() else { continue };
            let mut over = Over { name, low: f64::INFINITY, high: f64::NEG_INFINITY, regions: Vec::new() };
            let mut whole = true;
            for c in group {
                let soffit = self.get::<Option<(f64, f64)>>(Query::Soffit(*c, inst));
                match (soffit, self.get::<Vec<ConvexRegion>>(Query::Cover(*c))) {
                    (Ok(soffit), Ok(regions)) => {
                        let Some((low, high)) = *soffit else { continue };
                        (over.low, over.high) = (over.low.min(low), over.high.max(high));
                        over.regions.extend(regions.iter().cloned());
                    }
                    // "A blocked cap source leaves the block beneath it at its nominal top" (3.5): a roof without one of its
                    // parts would leave a hole in a wall.
                    _ => whole = false,
                }
            }
            if !whole {
                lost.push(name);
            } else if !over.regions.is_empty() {
                found.push(over);
            }
        }
        (found, lost)
    }

    /// The query `Shell(inst)`: "the envelope capped by the covers of what it stands under" (3.2).
    pub fn read_shell(&self, inst: InstId) -> Eval<Vec<Part>> {
        // A block that has no height has no shell, whatever else is asked of it.
        self.top(inst)?;
        let groups = self.get::<Vec<Vec<InstId>>>(Query::Caps(inst))?;
        let mut parts = self.get::<Envelope>(Query::Envelope(inst))?.parts.clone();
        let (covers, lost) = self.overhead_of(inst, &groups);
        self.tell_lost(inst, &lost)?;
        if !covers.is_empty() {
            let all: Vec<Cell> = cells_of(&parts).into_iter().cloned().collect();
            let regions: Vec<Vec<ConvexRegion>> = covers.iter().map(|c| c.regions.clone()).collect();
            let z = covers.iter().map(|c| c.high).fold(f64::NEG_INFINITY, f64::max);
            let (mut under, mut beside) = (0.0, Vec::new());
            for part in &mut parts {
                let mut cells = Vec::new();
                for cell in &part.solid.cells {
                    let (a, b) = capped(cell, &all, &regions, z);
                    under += volume(&a);
                    beside.extend(b.iter().cloned());
                    cells.extend(a.into_iter().chain(b));
                }
                part.solid.cells = cells;
            }
            if under > NOTHING && volume(&beside) > NOTHING {
                let own = beside.iter().map(|c| c.extent(V3::Z).1).fold(f64::NEG_INFINITY, f64::max);
                self.tell_partial(inst, &covers, own);
            }
        }
        let ends = match self.is_automatic(inst, "under")? {
            true => self.ends_in(inst, &parts)?,
            false => Vec::new(),
        };
        let whole = self.meets_as(inst)?;
        for (cover, regions) in &ends {
            let spans = self.spans_in(inst, whole, &cells_of(&parts))?;
            let mut spans = spans.iter();
            for part in &mut parts {
                let cut = |c: &Cell| match spans.next() {
                    Some(s) if stops(c, s, cover) => {
                        let (a, b) = capped(c, &[], std::slice::from_ref(regions), f64::NEG_INFINITY);
                        a.into_iter().chain(b).collect()
                    }
                    _ => vec![c.clone()],
                };
                part.solid.cells = part.solid.cells.iter().flat_map(cut).collect();
            }
        }
        if covers.is_empty() && ends.is_empty() {
            return Ok(parts);
        }
        for (c, n) in parts.iter_mut().flat_map(|p| &mut p.solid.cells).zip(0..) {
            c.parent = n;
        }
        parts.retain(|p| !p.solid.cells.is_empty());
        if parts.is_empty() {
            let message = "nothing of this is left under what it is declared `under`: it starts above it";
            return Err(self.field_diag(inst, "under", codes::E_RANGE, message.into()));
        }
        Ok(parts)
    }

    /// `N-DEGRADED` for the covers that a block should be cut to, unless its automatic top has said so of them.
    fn tell_lost(&self, inst: InstId, lost: &[InstId]) -> Eval<()> {
        let mut told: Vec<InstId> = Vec::new();
        if self.vertical(inst)?.1.is_none() {
            for i in 0..u32::try_from(self.parts_of(inst)?.len()).unwrap_or(u32::MAX) {
                told.extend(&self.get::<Capped>(Query::TopSeg(inst, i))?.lost);
            }
        }
        let names: Vec<Sym> = lost.iter().filter(|c| !told.contains(c)).map(|c| self.path_of(*c).into()).collect();
        if !names.is_empty() {
            let (are, them) = if names.len() == 1 { ("is", "it") } else { ("are", "them") };
            let mut d = diag(codes::N_DEGRADED, format!("{} {are} blocked, so this is not cut to {them}", quoted(&names)));
            let declared = !self.blocks_in(inst, "under")?.is_empty();
            let field = declared.then(|| "under".into());
            d.at = Some(Loc { record: self.record_of(inst).unwrap_or(RecordId::NIL), field, tokens: None });
            self.emit(d);
        }
        Ok(())
    }

    /// "Capped under the slab and keeps its own height beyond; `W-CAP-PARTIAL` reports it" (4.5).
    fn tell_partial(&self, inst: InstId, covers: &[Over], own: f64) {
        let differs = |c: &&Over| (c.low - own).abs() > TOL || (c.high - own).abs() > TOL;
        let each: Vec<String> =
            covers.iter().filter(differs).map(|c| format!("{} under `{}`", ends(c.low, c.high), self.path_of(c.name))).collect();
        if !each.is_empty() {
            let message = format!("this runs out from under its cover: it ends {}, and at {} beyond", each.join(", "), metres(own));
            self.fail(codes::W_CAP_PARTIAL, message);
        }
    }

    /// "At or below the top surface: the block stops under the cover, trimmed to its underside (`N-AUTO-UNDER`)" (rule 3): the
    /// covers for which that is so of a part of the block, and the regions under them.
    fn ends_in(&self, inst: InstId, parts: &[Part]) -> Eval<Vec<(Crossed, Vec<ConvexRegion>)>> {
        let mut found = Vec::new();
        let mut done: BTreeSet<InstId> = BTreeSet::new();
        for c in self.stopping(inst, parts)? {
            if done.contains(&c.cover) {
                continue;
            }
            let group = self.assembly(c.cover)?;
            done.extend(&group);
            let mut regions = Vec::new();
            for m in group.iter().filter(|m| **m != inst) {
                if let Ok(under) = self.get::<Vec<ConvexRegion>>(Query::Cover(*m)) {
                    regions.extend(under.iter().cloned());
                }
            }
            if !regions.is_empty() {
                found.push((c, regions));
            }
        }
        if !found.is_empty() {
            let each: Vec<String> =
                found.iter().map(|(c, _)| format!("`{}` {}", self.path_of(c.cover), ends(c.low, c.high))).collect();
            let mut d = diag(codes::N_AUTO_UNDER, format!("this stops under {}", each.join(", ")));
            // Said once, of the instance of a definition whose blocks these are.
            let whole = self.meets_as(inst)?;
            let field = self.schema(whole)?.auto_top;
            d.at = Some(Loc { record: self.record_of(whole).unwrap_or(RecordId::NIL), field, tokens: None });
            d.subject = Some(whole);
            self.emit(d);
        }
        Ok(found)
    }

    /// The spans of the cells of a block. What stands in a definition that has a top goes as far as that does.
    pub(crate) fn spans_in(&self, inst: InstId, whole: InstId, cells: &[&Cell]) -> Eval<Vec<Span>> {
        if whole == inst {
            return Ok(spans(cells, self.schema(inst)?.flags.gross));
        }
        let span = Span { foot: self.base(whole)?, reach: self.top(whole)? };
        Ok(vec![span; cells.len()])
    }

    /// The covers that a block ends in with one of its cells.
    pub(crate) fn stopping(&self, inst: InstId, parts: &[Part]) -> Eval<Vec<Crossed>> {
        let whole = self.meets_as(inst)?;
        let all = self.get::<Vec<Crossed>>(Query::Crossed(whole))?;
        let cells = cells_of(parts);
        let spans = self.spans_in(inst, whole, &cells)?;
        let ends = |c: &&Crossed| cells.iter().zip(&spans).any(|(cell, s)| stops(cell, s, c));
        Ok(all.iter().filter(ends).cloned().collect())
    }
}

/// Where something ends that ends level, or between two elevations.
fn ends(low: f64, high: f64) -> String {
    if high - low <= TOL {
        format!("at {}", metres(low))
    } else {
        format!("between {} and {}", metres(low), metres(high))
    }
}
