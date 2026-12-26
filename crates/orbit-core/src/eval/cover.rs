//! Work package: foundation. The vertical rule of 4.5 as far as it is a matter of numbers and not of solids: which cover or
//! level a top that is `auto` follows, segment by segment, and the storey levels of 4.1.

use std::collections::BTreeSet;

use serde::Serialize;

use crate::diag::{codes, Fix};
use crate::doc::Op;
use crate::eval::param::metres;
use crate::eval::run::Run;
use crate::eval::{Blocked, Cx, Eval, Filter, Query};
use crate::expr::ExprSrc;
use crate::ids::{InstId, Loc, RecordId, Sym};
use crate::kernel::Region2;
use crate::kinds::{CapMode, Covers, PlanRole, RoofLayout};
use crate::lang::expr::checker::{diag, quoted};
use crate::num::{from_lattice, Rect2, A_MIN, MIN_FEATURE, T_IN, T_ON, TOL, V2};
use crate::value::{Path2, Value};

/// "Its base plus 2.7 m [9 ft]" (4.5 rule 2).
const HEIGHT: (f64, f64) = (2.7, 9.0 * 0.3048);

/// The top of a block, or of one segment of it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Capped {
    pub top: f64,
    /// where the underside that it follows is lowest: less than `top` under a slope
    pub low: f64,
    pub by: By,
    /// the covers and levels that could have set it and are blocked (3.5)
    pub lost: Vec<InstId>,
}

/// What a top was resolved to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(crate) enum By {
    Stated,
    Cover(InstId),
    Level(InstId),
    /// the default height
    Nothing,
}

impl Capped {
    /// The cover whose slope the body has to be cut to.
    pub fn slope(&self) -> Option<InstId> {
        match self.by {
            By::Cover(c) if self.low < self.top - TOL => Some(c),
            _ => None,
        }
    }
}

/// A part of a block that has a top of its own: a segment of a path kind, or all of another.
pub(crate) struct Stretch {
    pub label: Option<Sym>,
    /// the centre line of a segment
    pub line: Option<(V2, V2)>,
    /// from the centre line to the edge of the path
    pub off: V2,
    pub region: Region2,
    /// a per-edge override
    top: Option<f64>,
}

/// What has to be known of a cover before its shape is asked for: a cover that rests on a block does not count for it, and
/// its shape may depend on the top of that block.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Resting {
    /// all that it and the other members of its assembly stand on, "directly or through other blocks standing on it"
    on: BTreeSet<InstId>,
    /// the groups and blocks that it stands in
    within: Vec<InstId>,
    /// it covers nothing but what its own block generates
    own: bool,
    /// That floor is fitted to the members, so it cannot also set their height.
    fitted: bool,
}

/// A cover that a block may end in or pass through.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Crossed {
    pub cover: InstId,
    /// its underside over the block where it is lowest and where it is highest
    pub low: f64,
    pub high: f64,
    /// its top surface over the block, where it is highest
    pub top: f64,
}

/// The covers that count for a block and lie over it, by the bounds of both in plan.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub(crate) struct Overhead {
    /// The floors, each with an elevation that its underside is not below, from the lowest up; then the covers of which only
    /// their kind knows how high they go.
    covers: Vec<(Option<f64>, InstId)>,
    /// those of which that much cannot be said, because they are blocked
    lost: Vec<InstId>,
}

/// The parts of a line, each from and to a share of its length, that lie within `margin` of a region: in order, and those
/// that touch joined. Two pieces of a region meet along an edge, and a line on that edge is in both.
pub(crate) fn inside(region: &Region2, a: V2, b: V2, margin: f64) -> Vec<(f64, f64)> {
    let d = b - a;
    let mut parts: Vec<(f64, f64)> = Vec::new();
    for piece in &region.pieces {
        let pts: Vec<V2> = piece.iter().map(|p| V2::new(from_lattice(p[0]), from_lattice(p[1]))).collect();
        let (mut from, mut to) = (0.0f64, 1.0f64);
        for (p, q) in pts.iter().zip(pts.iter().cycle().skip(1)) {
            let Some(n) = (*q - *p).perp().normalized() else { continue };
            // How far inside this edge the line is at its start, and how that changes. A line along the rim is inside.
            let (at, by) = ((a - *p).dot(n) + margin, d.dot(n));
            if by.abs() < 1e-12 {
                if at < 0.0 {
                    to = -1.0;
                }
            } else if by > 0.0 {
                from = from.max(-at / by);
            } else {
                to = to.min(-at / by);
            }
        }
        if to > from {
            parts.push((from, to));
        }
    }
    parts.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.total_cmp(&q.1)));
    let mut joined: Vec<(f64, f64)> = Vec::new();
    for (from, to) in parts {
        match joined.last_mut() {
            Some(last) if from <= last.1 => last.1 = last.1.max(to),
            _ => joined.push((from, to)),
        }
    }
    joined
}

/// How much of a line lies in a region.
fn covered(region: &Region2, a: V2, b: V2) -> f64 {
    inside(region, a, b, T_IN).iter().map(|(from, to)| to - from).sum::<f64>() * (b - a).length()
}

/// Whether two rectangles meet, or almost.
pub(crate) fn meet(a: &Rect2, b: &Rect2) -> bool {
    a.min.x <= b.max.x + TOL && b.min.x <= a.max.x + TOL && a.min.y <= b.max.y + TOL && b.min.y <= a.max.y + TOL
}

/// A length as it is written in the source.
pub fn written(metres: f64) -> String {
    let text = format!("{metres:.6}");
    format!("{}m", text.trim_end_matches('0').trim_end_matches('.'))
}

impl Run<'_> {
    // ---- Levels (4.1) ----

    /// The storey levels with their elevations, from the lowest up.
    pub fn storey_levels(&self) -> Eval<Vec<(f64, InstId)>> {
        let (found, blocked) = self.storeys_known()?;
        blocked.first().map_or(Ok(found), |(_, b)| Err(*b))
    }

    /// The same, with the levels whose elevation cannot be told apart.
    pub fn storeys_known(&self) -> Eval<(Vec<(f64, InstId)>, Vec<(InstId, Blocked)>)> {
        let sought = Filter { kind: Some(crate::ids::KindRef::Builtin("level".into())), ..Filter::default() };
        let (mut found, mut blocked) = (Vec::new(), Vec::new());
        for l in self.instances(&sought)? {
            let elevation = || match self.param_if(l, "storey")? {
                Some(Value::Bool(false)) => Ok(None),
                _ => self.level_elev(l).map(Some),
            };
            match elevation() {
                Ok(z) => found.extend(z.map(|z| (z, l))),
                Err(b) => blocked.push((l, b)),
            }
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok((found, blocked))
    }

    /// "The next storey level above its base."
    pub fn next_storey(&self, base: f64) -> Eval<Option<(f64, InstId)>> {
        Ok(self.storey_levels()?.into_iter().find(|(z, _)| *z > base + T_ON))
    }

    /// The level that a block stands on, directly or through what it stands on.
    pub fn level_under(&self, inst: InstId) -> Eval<Option<InstId>> {
        let mut at = inst;
        for _ in 0..self.limits.chain {
            match self.param_if(at, "on")? {
                Some(Value::Block(b)) if self.is_kind(b, "level")? => return Ok(Some(b)),
                _ => match self.supports(at)?.first() {
                    Some(below) => at = *below,
                    None => return Ok(None),
                },
            }
        }
        Ok(None)
    }

    // ---- Roles ----

    /// What the block is in plan: its kind's role, or its own for a mass that says so (8.3).
    pub fn plan_role(&self, inst: InstId) -> Eval<PlanRole> {
        Ok(match self.param_if(inst, "plan")? {
            Some(Value::Word(w)) if &*w == "encloses" => PlanRole::Encloses,
            Some(Value::Word(w)) if &*w == "divider" => PlanRole::Bounds,
            _ => self.schema(inst)?.flags.plan,
        })
    }

    pub fn cap_mode(&self, inst: InstId) -> Eval<CapMode> {
        self.behaviour(inst)?.cap_mode(&mut Cx::new(self, inst))
    }

    /// Whether `automatic` leaves this half of the vertical rule on: `under`, the capping, or `through`, the passing.
    pub fn is_automatic(&self, inst: InstId, half: &str) -> Eval<bool> {
        // A block in a definition that says nothing of its own does what the instance does.
        for by in self.speaks_for(inst)? {
            if by != inst || self.is_given(inst, "automatic")? {
                if let Some(Value::Word(w)) = self.param_if(by, "automatic")? {
                    return Ok(&*w == "all" || &*w == half);
                }
            }
        }
        Ok(match self.param_if(inst, "automatic")? {
            Some(Value::Word(w)) => &*w == "all" || &*w == half,
            _ => true,
        })
    }

    // ---- Covers ----

    /// The query `Resting(cover)`.
    pub fn read_resting(&self, cover: InstId) -> Eval<Resting> {
        let schema = self.schema(cover)?;
        let mut on = BTreeSet::new();
        let mut open = self.assembly(cover)?;
        let mut seen: BTreeSet<InstId> = open.iter().copied().collect();
        while let Some(b) = open.pop() {
            for s in self.supports(b)? {
                on.insert(s);
                if seen.insert(s) {
                    open.push(s);
                }
            }
        }
        Ok(Resting {
            on,
            within: self.around(cover),
            own: schema.flags.covers == Covers::Children,
            fitted: &*schema.class == "floor" && self.param_if(cover, "outline")?.is_none(),
        })
    }

    /// The groups and blocks that a block stands in, the inmost first.
    fn around(&self, inst: InstId) -> Vec<InstId> {
        std::iter::successors(self.parent_of(inst), |i| self.parent_of(*i)).collect()
    }

    /// The query `PlanBounds(inst)`: the rectangle round a footprint, in the world.
    pub fn read_plan_bounds(&self, inst: InstId) -> Eval<Rect2> {
        Ok(bounds_of(&*self.footprint(inst)?))
    }

    pub fn plan_bounds(&self, inst: InstId) -> Eval<Rect2> {
        Ok(*self.get::<Rect2>(Query::PlanBounds(inst))?)
    }

    /// The elevations between which all of a cover lies, its underside with it. None for one of which `Vertical` does not say
    /// that: the base of a pitched roof is its plate, from which its slope goes up as far as its outline goes, and what a
    /// definition is made of may lean.
    pub fn level_band(&self, cover: InstId) -> Eval<Option<(f64, f64)>> {
        let is_slab = &*self.schema(cover)?.class == "floor" && !self.is_composed(cover)? && self.lean(cover)?.is_none();
        if !is_slab {
            return Ok(None);
        }
        let (base, top) = self.vertical(cover)?;
        Ok(top.map(|top| (base, top)))
    }

    /// The query `Overhead(inst)`: of the covers that count for a block (4.5 rule 2), those that lie over it or near it. It
    /// asks every cover of the document for little, so that a segment has to look at few.
    ///
    /// A cover that is blocked is not counted: "a blocked cap source leaves the block beneath it at its nominal top" (3.5).
    pub fn read_overhead(&self, inst: InstId) -> Eval<Overhead> {
        let enclosing = self.plan_role(inst)? == PlanRole::Encloses;
        let base = self.base(inst)?;
        let own = self.stretches(inst)?.iter().fold(Rect2::EMPTY, |r, s| r.union(&bounds_of(&s.region)));
        let around = self.around(inst);
        let mut found = Overhead::default();
        for c in self.instances(&Filter { flag: Some("covers".into()), ..Filter::default() })? {
            if c == inst {
                continue;
            }
            let Ok(rests) = self.get::<Resting>(Query::Resting(c)) else {
                // A dormer's roof is no other block's cover, whatever is wrong with it.
                if self.schema(c)?.flags.covers != Covers::Children || around.contains(&c) {
                    found.lost.push(c);
                }
                continue;
            };
            if self.is_apart(&rests, c, inst) || enclosing && rests.fitted {
                continue;
            }
            match self.plan_bounds(c) {
                Ok(r) if meet(&own, &r) => {}
                Ok(_) => continue,
                Err(_) => {
                    found.lost.push(c);
                    continue;
                }
            }
            match self.level_band(c) {
                // One that ends below the block has its underside there too.
                Ok(Some((_, top))) if top <= base + MIN_FEATURE => {}
                band => found.covers.push((band.ok().flatten().map(|b| b.0), c)),
            }
        }
        found.covers.sort_by(|(a, _), (b, _)| match (a, b) {
            (Some(a), Some(b)) => a.total_cmp(b),
            _ => a.is_none().cmp(&b.is_none()),
        });
        Ok(found)
    }

    /// Whether a cover has nothing to do with the height of a block, wherever it lies: it stands on the block, or in it, or
    /// it covers only what its own block generates.
    fn is_apart(&self, rests: &Resting, cover: InstId, inst: InstId) -> bool {
        let around = self.around(inst);
        rests.on.contains(&inst)
            || around.iter().any(|g| rests.on.contains(g))
            || rests.own && !around.contains(&cover)
            || rests.within.contains(&inst)
    }

    /// The query `Crossed(inst)`: the covers that a block may end in or pass through (4.5 rule 3), among them the floors that
    /// are fitted to it, which set no height. "Only a kind with an automatic top takes part", whether this one states it or
    /// not. A cover that the block is built up to already is not among them.
    pub fn read_crossed(&self, inst: InstId) -> Eval<Vec<Crossed>> {
        let schema = self.schema(inst)?;
        let mut found = Vec::new();
        if schema.auto_top.is_none() || schema.flags.site {
            return Ok(found);
        }
        let (base, top) = (self.base(inst)?, self.top(inst)?);
        let mut said: Vec<InstId> =
            self.blocks_in(inst, "under")?.into_iter().chain(self.declared_cuts(inst)?.into_iter().map(|c| c.0)).collect();
        said.extend(self.get::<Vec<Vec<InstId>>>(Query::Caps(inst))?.iter().flatten());
        said.extend(self.below(inst)?);
        for c in self.instances(&Filter { flag: Some("covers".into()), ..Filter::default() })? {
            // One that cannot be read crosses nothing: it has no body.
            let Ok(rests) = self.get::<Resting>(Query::Resting(c)) else { continue };
            if c == inst || said.contains(&c) || self.is_apart(&rests, c, inst) {
                continue;
            }
            // Most floors of a tower are above the block or below it.
            let clear = |(low, high): (f64, f64)| high <= base + MIN_FEATURE || low >= top - TOL;
            if matches!(self.level_band(c), Ok(Some(band)) if clear(band)) || !self.overlap(inst, c) {
                continue;
            }
            let Ok(soffit) = self.get::<Option<(f64, f64)>>(Query::Soffit(c, inst)) else { continue };
            let Some((low, high)) = *soffit else { continue };
            if high > base + MIN_FEATURE && low < top - TOL {
                if let Ok(Some(above)) = self.surface_over(c, inst) {
                    found.push(Crossed { cover: c, low, high, top: above });
                }
            }
        }
        Ok(found)
    }

    /// What a block stands on, and the rest of the assemblies of the roofs among it: none of it is over the block.
    fn below(&self, inst: InstId) -> Eval<BTreeSet<InstId>> {
        let mut found = BTreeSet::new();
        let mut open = vec![inst];
        while let Some(b) = open.pop() {
            for s in self.supports(b)? {
                for m in self.assembly(s)? {
                    if found.insert(m) {
                        open.push(m);
                    }
                }
            }
        }
        Ok(found)
    }

    /// Where the top surface of a cover is highest over a block. That of a pitched roof is in its layout.
    fn surface_over(&self, cover: InstId, inst: InstId) -> Eval<Option<f64>> {
        let top = self.vertical(cover)?.1;
        let flat = || Ok(matches!(self.param(cover, "shape")?, Some(Value::Word(w)) if &*w == "flat"));
        if &*self.schema(cover)?.class != "roof" || !self.has_param(cover, "shape")? || flat()? {
            return Ok(top);
        }
        let foot = self.footprint(inst)?;
        let layout = self.get::<RoofLayout>(Query::RoofLayout(cover))?;
        let mut best: Option<f64> = None;
        for face in &layout.faces {
            let (n, d) = (face.plane.n, face.plane.d);
            for ring in &face.plan {
                let path = Path2 { pts: ring.clone(), closed: true, ..Path2::default() };
                let Ok(plan) = Region2::from_path(&path) else { continue };
                let both = plan.intersect(&foot);
                if both.area() <= A_MIN {
                    continue;
                }
                for p in both.pieces.iter().flatten() {
                    let z = (d - n.x * from_lattice(p[0]) - n.y * from_lattice(p[1])) / n.z;
                    best = Some(best.map_or(z, |b| b.max(z)));
                }
            }
        }
        Ok(best.or(top))
    }

    /// The query `SoffitSeg(cover, inst, seg)`: `Soffit` over one segment of a path kind.
    pub fn read_soffit_seg(&self, cover: InstId, inst: InstId, seg: u32) -> Eval<Option<(f64, f64)>> {
        let all = self.stretches(inst)?;
        let Some(s) = all.get(seg as usize) else {
            return Err(self.internal(format!("`{}` has no segment {seg}", self.path_of(inst))));
        };
        self.behaviour(cover)?.soffit(&mut Cx::new(self, cover), &s.region)
    }

    /// The underside of a cover over a stretch, its lowest and its highest elevation, and whether it lies over all of it.
    fn over(&self, cover: InstId, inst: InstId, seg: u32, s: &Stretch) -> Eval<Option<(f64, f64, bool)>> {
        let query = match s.line {
            None => Query::Soffit(cover, inst),
            Some(_) => Query::SoffitSeg(cover, inst, seg),
        };
        let Some((low, high)) = *self.get::<Option<(f64, f64)>>(query)? else { return Ok(None) };
        let above = self.footprint(cover)?;
        let whole = match s.line {
            Some((a, b)) => covered(&above, a, b) >= (b - a).length() - TOL,
            None => s.region.subtract(&above).area() <= A_MIN,
        };
        Ok(Some((low, high, whole)))
    }

    // ---- The parts of a block ----

    /// The labels of the parts of a block that have a top each: its segments, or itself.
    pub fn parts_of(&self, inst: InstId) -> Eval<Vec<Option<Sym>>> {
        let member = self.get::<Option<std::sync::Arc<crate::kinds::PlanMember>>>(Query::Member(inst))?;
        let labels: Vec<Option<Sym>> = member.iter().flat_map(|m| &m.segs).map(|s| s.label.clone()).collect();
        Ok(if labels.is_empty() { vec![None] } else { labels })
    }

    pub fn stretches(&self, inst: InstId) -> Eval<Vec<Stretch>> {
        let member = self.get::<Option<std::sync::Arc<crate::kinds::PlanMember>>>(Query::Member(inst))?;
        let segs = member.iter().flat_map(|m| &m.segs);
        let mut all = Vec::new();
        for s in segs {
            let path = Path2 { pts: s.strip.clone(), closed: true, ..Path2::default() };
            let region = Region2::from_path(&path)
                .map_err(|e| self.fail(codes::E_PATH, format!("a segment of this has no plan: {e}")))?;
            let off = (s.b - s.a).normalized().unwrap_or(V2::ZERO).perp() * ((s.left - s.right) / 2.0);
            all.push(Stretch { label: s.label.clone(), line: Some((s.a + off, s.b + off)), off, region, top: s.top });
        }
        if all.is_empty() {
            let region = (*self.footprint(inst)?).clone();
            all.push(Stretch { label: None, line: None, off: V2::ZERO, region, top: None });
        }
        Ok(all)
    }

    /// The query `TopSeg(inst, segment)`: "separately for each segment of a path kind" (4.5 rule 2).
    pub fn read_top_seg(&self, inst: InstId, seg: u32) -> Eval<Capped> {
        let (base, stated) = self.vertical(inst)?;
        let all = self.stretches(inst)?;
        let Some(s) = all.get(seg as usize) else {
            return Err(self.internal(format!("`{}` has no segment {seg}", self.path_of(inst))));
        };
        match s.top.or(stated) {
            Some(top) => Ok(Capped { top, low: top, by: By::Stated, lost: Vec::new() }),
            None => self.follow(inst, base, seg, s),
        }
    }

    /// The nominal top of one segment of a path kind, by its place in the path; the top of any other block.
    pub fn top_of_seg(&self, inst: InstId, seg: u32) -> Eval<f64> {
        let member = self.get::<Option<std::sync::Arc<crate::kinds::PlanMember>>>(Query::Member(inst))?;
        if member.iter().any(|m| !m.segs.is_empty()) {
            Ok(self.get::<Capped>(Query::TopSeg(inst, seg))?.top)
        } else {
            self.top(inst)
        }
    }

    fn follow(&self, inst: InstId, base: f64, seg: u32, s: &Stretch) -> Eval<Capped> {
        let mode = self.cap_mode(inst)?;
        let schema = self.schema(inst)?;
        let edge = |(low, high): (f64, f64)| if mode == CapMode::Trim { high } else { low };
        // The lowest, and of two at one elevation the first in the order of `Overhead`, with a level after the covers.
        let mut best: Option<(f64, usize, Capped)> = None;
        let mut take = |top: f64, low: f64, by: By, place: usize| {
            if best.as_ref().is_none_or(|(z, n, _)| top.total_cmp(z).then(place.cmp(n)).is_lt()) {
                best = Some((top, place, Capped { top, low, by, lost: Vec::new() }));
            }
            best.as_ref().map_or(f64::INFINITY, |b| b.0)
        };
        let mut partial: Vec<(InstId, f64)> = Vec::new();
        let mut lost: Vec<InstId> = Vec::new();
        // A declared cover is what the author wants it built up to. One that is blocked sets no top, and neither does it keep
        // the block from having one (3.5).
        let mut declared = false;
        for (n, u) in self.blocks_in(inst, "under")?.into_iter().enumerate() {
            match self.over(u, inst, seg, s) {
                Ok(Some((low, high, _))) if edge((low, high)) > base + MIN_FEATURE => {
                    declared = true;
                    take(edge((low, high)), low, By::Cover(u), n);
                }
                Ok(_) => {}
                Err(_) => lost.push(u),
            }
        }
        if !declared && !schema.flags.site {
            let mut lowest = f64::INFINITY;
            let mut blocked = Vec::new();
            if self.plan_role(inst)? == PlanRole::Encloses {
                let (levels, unknown) = self.storeys_known()?;
                blocked.extend(unknown.iter().map(|(l, _)| *l));
                if let Some((z, l)) = levels.into_iter().find(|(z, _)| *z > base + T_ON) {
                    lowest = take(z, z, By::Level(l), usize::MAX);
                }
            }
            if self.is_automatic(inst, "under")? {
                let overhead = self.get::<Overhead>(Query::Overhead(inst))?;
                lost.extend(&overhead.lost);
                for (n, (foot, c)) in overhead.covers.iter().copied().enumerate() {
                    // From here up no floor can set the top: a tower has many, and few of them concern a block.
                    if foot.is_some_and(|foot| foot > lowest) {
                        continue;
                    }
                    match self.over(c, inst, seg, s) {
                        Ok(Some((low, high, whole))) if edge((low, high)) > base + MIN_FEATURE => {
                            if whole {
                                lowest = take(edge((low, high)), low, By::Cover(c), n);
                            } else {
                                partial.push((c, low));
                            }
                        }
                        Ok(_) => {}
                        Err(_) => lost.push(c),
                    }
                }
            }
            lost.extend(blocked);
        }
        let mut found = match best {
            Some((_, _, found)) => found,
            None => {
                let h = if self.settings()?.imperial_module { HEIGHT.1 } else { HEIGHT.0 };
                Capped { top: base + h, low: base + h, by: By::Nothing, lost: Vec::new() }
            }
        };
        let mut seen = BTreeSet::new();
        lost.retain(|i| seen.insert(*i));
        found.lost = lost;
        if mode == CapMode::Resolve {
            self.check_resolved(inst, &schema, base, (seg, s), &found, &partial)?;
        }
        Ok(found)
    }

    /// A block that is not sawn off needs a level underside over all of it.
    fn check_resolved(
        &self,
        inst: InstId,
        schema: &crate::kinds::KindSchema,
        base: f64,
        (seg, s): (u32, &Stretch),
        found: &Capped,
        partial: &[(InstId, f64)],
    ) -> Eval<()> {
        let part = s.label.as_ref().map_or_else(String::new, |l| format!(" `{l}`"));
        let state = |top: f64| self.stated_top(inst, schema.auto_top.as_deref(), top - base);
        let refuse = |code, message: String, fixes: Vec<Option<Fix>>| {
            let mut d = diag(code, message);
            d.fixes.extend(fixes.into_iter().flatten());
            Err(self.emit(d))
        };
        if let By::Cover(c) = found.by {
            // Its underside at its highest is not known here; `low` is what the block was given.
            let name = self.path_of(c);
            if let Some((low, high, _)) = self.over(c, inst, seg, s)?.filter(|(l, h, _)| h - l > TOL) {
                let message = format!(
                    "the underside of `{name}` is not level over this{part}: it runs from {} to {}, and this cannot be cut to a slope",
                    metres(low),
                    metres(high)
                );
                return refuse(codes::E_UNDER_SLOPED, message, vec![state(low)]);
            }
        }
        let lower = partial.iter().filter(|(_, z)| *z > base && *z < found.top - TOL);
        if let Some((c, z)) = lower.min_by(|a, b| a.1.total_cmp(&b.1)) {
            let message = format!(
                "`{}` lies over only a part of this{part}, at {}, below its top at {}: state the top, or split the run where the \
                 cover ends",
                self.path_of(*c),
                metres(*z),
                metres(found.top)
            );
            // "With the fixes `head:` and splitting the run."
            let split = self.split_run(inst, seg, s, &*self.footprint(*c)?)?;
            return refuse(codes::E_UNDER_PARTIAL, message, vec![state(*z), split]);
        }
        Ok(())
    }

    /// The fix that gives a block with an automatic top a height.
    pub fn stated_top(&self, inst: InstId, name: Option<&str>, height: f64) -> Option<Fix> {
        let (id, name) = (self.own_record(inst)?, name?);
        let value = written(height);
        Some(Fix {
            title: format!("state its `{name}`: {value}"),
            ops: vec![Op::SetField { id, field: name.into(), value: Some(ExprSrc(value.as_str().into())) }],
        })
    }

    /// The query `Top(inst)`: "`Vertical`'s when it is stated, otherwise the result of the `auto` rule (4.5)", the highest of
    /// its segments. What it was resolved to is reported here, once for the block.
    pub fn read_top(&self, inst: InstId) -> Eval<f64> {
        let (base, stated) = self.vertical(inst)?;
        if let Some(top) = stated {
            return Ok(top);
        }
        let labels = self.parts_of(inst)?;
        let mut all = Vec::new();
        for (i, label) in (0u32..).zip(labels) {
            let name = label.unwrap_or_else(|| format!("e{i}").into());
            all.push((name, (*self.get::<Capped>(Query::TopSeg(inst, i))?).clone()));
        }
        let top = all.iter().map(|(_, c)| c.top).fold(f64::NEG_INFINITY, f64::max);
        let differ = all.iter().any(|(_, c)| c.top < top - TOL);
        let said = |c: &Capped| match c.by {
            By::Cover(x) => format!("{}, under `{}`", metres(c.top), self.path_of(x)),
            By::Level(l) => format!("{}, at `{}`", metres(c.top), self.path_of(l)),
            By::Stated | By::Nothing => metres(c.top),
        };
        self.degraded(inst, &all);
        for (code, wanted) in [(codes::N_AUTO_UNDER, true), (codes::N_AUTO_LEVEL, false)] {
            let one = |by: By| if wanted { matches!(by, By::Cover(_)) } else { matches!(by, By::Level(_)) };
            let these: Vec<_> = all.iter().filter(|(_, c)| one(c.by)).collect();
            let Some((_, first)) = these.first() else { continue };
            let same = these.iter().all(|(_, c)| c.by == first.by && (c.top - first.top).abs() <= TOL);
            let message = if same {
                format!("the top of this is at {}", said(first))
            } else {
                let each = these.iter().map(|(n, c)| format!("`{n}` at {}", said(c)));
                format!("the tops of this are: {}", each.collect::<Vec<_>>().join("; "))
            };
            self.emit(diag(code, message));
        }
        if differ {
            let each = all.iter().map(|(n, c)| format!("`{n}` at {}", said(c))).collect::<Vec<_>>().join("; ");
            let mut d = diag(codes::W_CAP_PARTIAL, format!("the segments of this end at different heights: {each}"));
            let name = self.schema(inst)?.auto_top;
            d.fixes.extend(self.stated_top(inst, name.as_deref(), top - base));
            self.emit(d);
        }
        Ok(top)
    }

    /// "The surviving block gets the note `N-DEGRADED`" (3.5): one for the block, at the parameter that is `auto`.
    fn degraded(&self, inst: InstId, all: &[(Sym, Capped)]) {
        let mut names: Vec<Sym> = Vec::new();
        for i in all.iter().flat_map(|(_, c)| &c.lost) {
            let name = Sym::from(self.path_of(*i));
            if !names.contains(&name) {
                names.push(name);
            }
        }
        if names.is_empty() {
            return;
        }
        let (are, them) = if names.len() == 1 { ("is", "it") } else { ("are", "them") };
        let message = format!("{} {are} blocked, so the top of this is worked out without {them}", quoted(&names));
        let mut d = diag(codes::N_DEGRADED, message);
        let field = self.schema(inst).ok().and_then(|s| s.auto_top);
        d.at = Some(Loc { record: self.record_of(inst).unwrap_or(RecordId::NIL), field, tokens: None });
        self.emit(d);
    }

    /// The elevation of the top when it is level everywhere; None when it is not.
    pub fn level_top(&self, inst: InstId) -> Eval<Option<f64>> {
        let schema = self.schema(inst)?;
        if &*schema.class == "roof" && self.has_param(inst, "shape")? {
            let flat = matches!(self.param(inst, "shape")?, Some(Value::Word(w)) if &*w == "flat");
            if !flat {
                return Ok(None);
            }
        }
        if self.vertical(inst)?.1.is_some() {
            return self.top(inst).map(Some);
        }
        let top = self.top(inst)?;
        let n = u32::try_from(self.parts_of(inst)?.len()).unwrap_or(u32::MAX);
        for i in 0..n {
            if self.get::<Capped>(Query::TopSeg(inst, i))?.low < top - TOL {
                return Ok(None);
            }
        }
        Ok(Some(top))
    }
}

fn bounds_of(region: &Region2) -> Rect2 {
    let pts = region.pieces.iter().flatten().map(|p| V2::new(from_lattice(p[0]), from_lattice(p[1])));
    Rect2::from_points(pts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(rects: &[(f64, f64, f64, f64)]) -> Region2 {
        rects.iter().fold(Region2::default(), |all, (x0, y0, x1, y1)| {
            let pts = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| V2::new(*x, *y)).to_vec();
            all.union(&Region2::from_path(&Path2 { pts, closed: true, ..Path2::default() }).unwrap())
        })
    }

    #[test]
    fn how_much_of_a_line_a_region_covers() {
        let one = region(&[(0., 0., 4., 2.)]);
        let two = region(&[(0., 0., 1., 2.), (3., 0., 4., 2.)]);
        let v = |x, y| V2::new(x, y);
        let poly = |pts: &[(f64, f64)]| {
            let pts = pts.iter().map(|(x, y)| v(*x, *y)).collect();
            Region2::from_path(&Path2 { pts, closed: true, ..Path2::default() }).unwrap()
        };
        // Its stem stands on its bar: whichever way it is cut, y = 2 or both sides of the stem are seams.
        let tee = poly(&[(0., 0.), (6., 0.), (6., 2.), (4., 2.), (4., 4.), (2., 4.), (2., 2.), (0., 2.)]);
        let ell = poly(&[(0., 0.), (4., 0.), (4., 2.), (2., 2.), (2., 4.), (0., 4.)]);
        assert!(tee.pieces.len() > 1 && ell.pieces.len() > 1);
        for (r, a, b, want) in [
            (&one, v(0., 1.), v(4., 1.), 4.0),
            (&one, v(1., 1.), v(3., 1.), 2.0),
            (&one, v(-1., 1.), v(5., 1.), 4.0),
            (&one, v(0., 0.), v(4., 0.), 4.0),
            (&one, v(0., -0.1), v(4., -0.1), 0.0),
            (&one, v(5., 1.), v(9., 1.), 0.0),
            (&one, v(2., -1.), v(2., 1.), 1.0),
            (&two, v(0., 1.), v(4., 1.), 2.0),
            // Along the seam of two pieces, and out beyond the longer one: what lies in both counts once.
            (&tee, v(2., 2.), v(8., 2.), 4.0),
            (&tee, v(0., 2.), v(6., 2.), 6.0),
            (&tee, v(-3., 2.), v(3., 2.), 3.0),
            // Across the seam.
            (&tee, v(3., 0.), v(3., 6.), 4.0),
            (&ell, v(0., 0.), v(4., 4.), 8f64.sqrt()),
            (&ell, v(4., 4.), v(0., 0.), 8f64.sqrt()),
            (&ell, v(0., 0.), v(2., 2.), 8f64.sqrt()),
            // On the rim of the notch, and in the notch.
            (&ell, v(2., 0.), v(2., 4.), 4.0),
            (&ell, v(2.1, 0.), v(2.1, 4.), 2.0),
        ] {
            let got = covered(r, a, b);
            assert!((got - want).abs() < 1e-3, "{a:?} {b:?}: {got}, not {want}");
        }
    }

    #[test]
    fn lengths_as_they_are_written() {
        assert_eq!([2.7, 3.0, 0.1 + 0.2, 10.0, 0.0].map(written), ["2.7m", "3m", "0.3m", "10m", "0m"]);
    }
}
