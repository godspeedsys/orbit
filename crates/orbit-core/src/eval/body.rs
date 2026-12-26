//! Work package: foundation. From the envelope of a block to its body: the shell, the claims on it, the final cells and
//! their skin (3.2 stages 3 and 4, 4.5, 5.1).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::Serialize;

use crate::diag::codes;
use crate::eval::near::Hole;
use crate::eval::query::Sought;
use crate::eval::targets::Bonds;
use crate::eval::run::{out, Out, Run};
use crate::eval::{Cx, Eval, Query};
use crate::ids::{InstId, Loc, MaterialId, RecordId, Sym};
use crate::kernel::{settle, skin_with, Body, Cell, CellTag, ConvexRegion, Solid};
use crate::kinds::{Claim, Envelope, Part, VoidRole};
use crate::lang::expr::checker::{diag, quoted};
use crate::num::{Aabb, Plane, V3};

/// A body that loses more than 1 cm³ to slivers is refuted by G5 (12.3).
const DROPPED_MAX: f64 = 1.0e-6;

/// The final solid of a block, with what each claim took from it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Carved {
    pub parts: Arc<Vec<Part>>,
    /// in the order in which the claims were applied
    pub removed: Vec<Removed>,
}

/// What one claim took.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Removed {
    pub by: InstId,
    /// the place of the claim among those of the claimant
    pub index: u32,
    pub turn: Turn,
    pub cells: Vec<Cell>,
}

/// Takes a region out of a solid, where it reaches: of many holes in one wall each is near a few of its cells.
fn take(solid: &mut Solid, region: &ConvexRegion, reach: Option<Aabb>, taken: &mut Vec<Cell>) {
    let near = |c: &Cell| reach.is_none_or(|r| r.overlaps(&c.aabb()));
    if !solid.cells.iter().any(near) {
        return;
    }
    let mut kept = Vec::with_capacity(solid.cells.len());
    for c in std::mem::take(&mut solid.cells) {
        if !near(&c) {
            kept.push(c);
            continue;
        }
        // A cell that is only touched stays in one piece.
        let (rest, gone) = Solid { cells: vec![c] }.subtract_region(region);
        kept.extend(rest.cells);
        taken.extend(gone.cells);
    }
    solid.cells = kept;
}

/// The groups of the "order of removal" of 4.5.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub(crate) enum Turn {
    Hosted,
    Declared,
    Automatic,
}

impl Removed {
    /// Nobody declared it.
    pub fn is_auto(&self) -> bool {
        self.turn == Turn::Automatic
    }
}

/// A place in plan, within upright planes, and the undersides over it.
struct Beneath {
    sides: Vec<Plane>,
    under: Vec<Plane>,
}

impl Beneath {
    /// The place as a cell of one metre height.
    fn plate(&self) -> Option<Cell> {
        let ends = [Plane { n: -V3::Z, d: 0.0 }, Plane { n: V3::Z, d: 1.0 }];
        Cell::from_planes(&self.sides.iter().copied().chain(ends).collect::<Vec<_>>())
    }
}

/// The places of a list and one more, cut so that none lies over another.
fn add_beneath(all: Vec<Beneath>, sides: Vec<Plane>, under: Plane) -> Vec<Beneath> {
    let sides_of = |c: &Cell| c.sides().map(|(_, p)| *p).filter(|p| p.n.z.abs() < 0.5).collect::<Vec<_>>();
    let new = Beneath { sides, under: vec![under] };
    let Some(plate) = new.plate() else { return all };
    let mut left = Solid { cells: vec![plate.clone()] };
    let mut found = Vec::new();
    for old in all {
        let near = old.plate().filter(|c| c.aabb().overlaps(&plate.aabb()));
        let split = near.map(|c| Solid { cells: vec![c] }.subtract_region(&ConvexRegion { planes: new.sides.clone() }));
        let Some((clear, both)) = split.filter(|(_, both)| both.cells.iter().any(|c| !c.is_sliver())) else {
            found.push(old);
            continue;
        };
        left = left.subtract_region(&ConvexRegion { planes: old.sides.clone() }).0;
        found.extend(clear.cells.iter().map(|c| Beneath { sides: sides_of(c), under: old.under.clone() }));
        let mut under = old.under;
        under.extend(new.under.iter().copied());
        found.extend(both.cells.iter().map(|c| Beneath { sides: sides_of(c), under: under.clone() }));
    }
    let whole = left.cells.first() == Some(&plate);
    if whole {
        found.push(new);
    } else {
        found.extend(left.cells.iter().map(|c| Beneath { sides: sides_of(c), under: new.under.clone() }));
    }
    found
}

impl Run<'_> {
    /// Runs a kind's `envelope` and tags the cells with the block that built them (5.1). A kind that gives a cell an index
    /// of its own (a tread) has tagged it.
    pub fn envelope(&self, inst: InstId) -> Eval<Out> {
        let mut made = self.behaviour(inst)?.envelope(&mut Cx::new(self, inst))?;
        let mut parent = 0;
        let mut counts: BTreeMap<(u16, Sym), u32> = BTreeMap::new();
        for part in &mut made.parts {
            let index = counts.entry((part.piece, part.role.clone())).or_insert(0);
            for cell in &mut part.solid.cells {
                if cell.tag.inst == InstId(0) {
                    cell.tag = CellTag { inst, part: part.piece, role: part.role.clone(), index: *index };
                }
                cell.parent = parent;
                parent += 1;
            }
            *index += 1;
        }
        Ok(out::<Envelope>(made))
    }

    /// The region under each cell of an envelope: below each of its faces that looks down. Where two of them look down on one
    /// place, as in a slab of two layers, what is under the block is under both: a cover is the union of its regions, so the
    /// regions given here lie side by side.
    pub fn standard_cover(&self, inst: InstId) -> Eval<Vec<ConvexRegion>> {
        let gross = self.get::<Envelope>(Query::Envelope(inst))?;
        let mut all: Vec<Beneath> = Vec::new();
        for cell in gross.parts.iter().flat_map(|p| &p.solid.cells) {
            for (face, plane) in cell.sides().filter(|(_, p)| p.n.z < -1e-9) {
                let ring: Vec<_> = cell.ring(face).map(|v| v.to_v3().xy()).collect();
                let next = ring.iter().cycle().skip(1);
                let mut sides = Vec::new();
                for (a, b) in ring.iter().zip(next) {
                    // Counter-clockwise seen from below is clockwise in plan: the outside is on the left.
                    if let Some(n) = (*b - *a).perp().normalized() {
                        sides.push(Plane::through(a.with_z(0.0), n.with_z(0.0)));
                    }
                }
                all = add_beneath(all, sides, plane.flipped());
            }
        }
        let region = |b: Beneath| ConvexRegion { planes: b.under.into_iter().chain(b.sides).collect() };
        Ok(all.into_iter().map(region).collect())
    }

    /// `Targets` of every block, turned round.
    pub fn claimants(&self) -> Eval<Out> {
        let every = Sought { kind: None, class: None, flag: Some("physical".into()) };
        let mut index: BTreeMap<InstId, Vec<InstId>> = BTreeMap::new();
        for inst in self.get::<Vec<InstId>>(Query::Find(every))?.iter() {
            // A block that cannot say what it claims on claims nothing; its mistake is reported with it.
            let Ok(targets) = self.get::<Vec<InstId>>(Query::Targets(*inst)) else { continue };
            for t in targets.iter().filter(|t| *t != inst) {
                let list = index.entry(*t).or_default();
                if !list.contains(inst) {
                    list.push(*inst);
                }
            }
        }
        Ok(out(index))
    }

    /// The query `ClaimantsOf(inst)`: the blocks that may cut the body the block is of, in document order. "A claim on any
    /// member is a claim on the assembly" (6.5).
    pub fn claimants_of(&self, inst: InstId) -> Eval<Out> {
        let index = self.get::<BTreeMap<InstId, Vec<InstId>>>(Query::Claimants)?;
        let members = self.get::<Vec<InstId>>(Query::BodyOf(inst))?;
        let mut all: Vec<InstId> = Vec::new();
        // A claim on an instance of a definition is one on each of its blocks.
        let mut stands: BTreeSet<InstId> = BTreeSet::new();
        for m in members.iter() {
            stands.extend(self.speaks_for(*m)?);
        }
        for m in members.iter().chain(stands.iter().filter(|m| !members.contains(m))) {
            all.extend(index.get(m).into_iter().flatten());
        }
        if stands.len() > 1 {
            let every = Sought { kind: None, class: None, flag: Some("physical".into()) };
            let order = self.get::<Vec<InstId>>(Query::Find(every))?;
            let named: BTreeSet<InstId> = all.into_iter().collect();
            all = order.iter().filter(|i| named.contains(i)).copied().collect();
        }
        Ok(out::<Vec<InstId>>(all))
    }

    /// The place of a claim in the "order of removal" of 4.5: hosted voids, then what is declared or belongs to the kind,
    /// then what the engine adds by itself.
    fn turn(&self, by: InstId, claim: &Claim) -> Turn {
        let names = |by: &InstId| self.blocks_in(*by, "through").is_ok_and(|all| all.iter().any(|t| self.meant(*t, claim.target)));
        let named = || self.speaks_for(by).is_ok_and(|all| all.iter().any(names));
        match claim.role {
            VoidRole::Opening | VoidRole::Bay | VoidRole::Niche => Turn::Hosted,
            VoidRole::Well | VoidRole::CutBy | VoidRole::Fuse | VoidRole::Room | VoidRole::Yield => Turn::Declared,
            VoidRole::Passage if named() => Turn::Declared,
            VoidRole::Passage | VoidRole::Support | VoidRole::Pocket | VoidRole::Seat | VoidRole::Headspace => {
                Turn::Automatic
            }
        }
    }

    /// Whether a claim on a block is one on a body: on one of its members, or on what one of them is a part of.
    pub(crate) fn on_body(&self, target: InstId, members: &[InstId]) -> bool {
        members.iter().any(|m| self.meant(target, *m))
    }

    /// Whether a block that a clause names is this one, or a group that it is in.
    fn meant(&self, named: InstId, block: InstId) -> bool {
        named == block || self.is_inside(block, named)
    }

    /// The query `Solid(inst)`: the shell less every claim on the body that it is of. A blocked claimant contributes no claim;
    /// the surviving block gets the note `N-DEGRADED` (3.5).
    pub fn solid(&self, inst: InstId) -> Eval<Out> {
        let shell = self.get::<Vec<Part>>(Query::Shell(inst))?;
        let members = self.get::<Vec<InstId>>(Query::BodyOf(inst))?;
        let mut parts = (*shell).clone();
        let mut removed = Vec::new();
        // "The claims on one target are applied, and credited in the report, in a fixed order … each group in the document
        // order of the claimants" (4.5).
        let mut all: Vec<(Turn, InstId, u32, Claim)> = Vec::new();
        let mut blocked: Vec<Sym> = Vec::new();
        let claimants = self.get::<Vec<InstId>>(Query::ClaimantsOf(inst))?;
        for by in claimants.iter() {
            let Ok(claims) = self.get::<Vec<Claim>>(Query::Claims(*by)) else {
                // Said once, of the member that it cuts.
                if self.get::<Vec<InstId>>(Query::Targets(*by)).is_ok_and(|t| t.contains(&inst)) {
                    blocked.push(self.path_of(*by).into());
                }
                continue;
            };
            // What two members of one body take from each other is between those two: `fuse` removes the overlap from the later
            // block, and the earlier one keeps it.
            let within = members.contains(by);
            let mine = |c: &Claim| if within { c.target == inst } else { self.on_body(c.target, &members) };
            for (claim, i) in claims.iter().zip(0u32..).filter(|(c, _)| mine(c)) {
                all.push((self.turn(*by, claim), *by, i, claim.clone()));
            }
        }
        if !blocked.is_empty() {
            let (are, they) = if blocked.len() == 1 { ("is", "it cuts") } else { ("are", "they cut") };
            let message = format!("{} {are} blocked, so what {they} from this is missing", quoted(&blocked));
            self.fail(codes::N_DEGRADED, message);
        }
        all.sort_by_key(|(turn, ..)| *turn);
        let whole: f64 = parts.iter().map(|p| p.solid.volume()).sum();
        let mut large: Vec<String> = Vec::new();
        let mut holes: Vec<Hole> = Vec::new();
        for (turn, by, i, claim) in all {
            let mut taken = Vec::new();
            for region in &claim.region {
                let reach = Cell::from_planes(&region.planes).map(|c| c.aabb());
                let before = taken.len();
                for part in &mut parts {
                    take(&mut part.solid, region, reach, &mut taken);
                }
                // What members of one body take from each other is no hole in it.
                if taken.len() > before && !matches!(claim.role, VoidRole::Fuse | VoidRole::Yield) {
                    let order = claimants.iter().position(|c| *c == by).unwrap_or(usize::MAX);
                    holes.push(Hole { by, order, region: region.clone(), exact: claim.face.is_some() });
                }
            }
            let volume: f64 = taken.iter().map(Cell::volume).sum();
            if volume > whole / 2.0 + DROPPED_MAX {
                large.push(format!("`{}` {:.0}%", self.path_of(by), 100.0 * volume / whole));
            }
            if self.meant(claim.target, inst) || !taken.is_empty() {
                removed.push(Removed { by, index: i, turn, cells: taken });
            }
        }
        if !large.is_empty() {
            self.fail(codes::W_CUT_LARGE, format!("more than half of this is cut away: {}", large.join(", ")));
        }
        // A warning does not keep the block from having a solid.
        let _ = self.tell_near(inst, &shell, &holes);
        parts.retain(|p| !p.solid.cells.is_empty());
        Ok(out(Carved { parts: Arc::new(parts), removed }))
    }

    /// What each claim took from a body, in the order in which the claims are applied, the cells with their parents among those
    /// of the whole body.
    pub(crate) fn credited(&self, members: &[InstId]) -> Eval<Vec<Removed>> {
        let mut all: Vec<Removed> = Vec::new();
        let mut first = 0;
        for m in members {
            for r in &self.get::<Carved>(Query::Solid(*m))?.removed {
                let cells = r.cells.iter().map(|c| Cell { parent: c.parent + first, ..c.clone() });
                match all.iter_mut().find(|x| (x.by, x.index) == (r.by, r.index)) {
                    Some(x) => x.cells.extend(cells),
                    None => all.push(Removed { cells: cells.collect(), ..r.clone() }),
                }
            }
            let shell = self.get::<Vec<Part>>(Query::Shell(*m))?;
            first += shell.iter().map(|p| p.solid.cells.len() as u32).sum::<u32>();
        }
        if let [first, _, ..] = members {
            let order = self.get::<Vec<InstId>>(Query::ClaimantsOf(*first))?;
            all.sort_by_key(|r| (r.turn, order.iter().position(|i| *i == r.by), r.index));
        }
        Ok(all)
    }

    /// What a claim took of a block, and for one that is made of others of all of them.
    fn taken_of(&self, target: InstId, claim: (InstId, u32)) -> Eval<f64> {
        let mut all = 0.0;
        if self.is_composed(target)? {
            for part in self.leaves(target)? {
                // A part that has no solid lost nothing.
                let Ok(solid) = self.get::<Carved>(Query::Solid(part)) else { continue };
                let mine = solid.removed.iter().filter(|r| (r.by, r.index) == claim);
                all += mine.flat_map(|r| &r.cells).map(Cell::volume).sum::<f64>();
            }
        }
        Ok(all)
    }

    /// The notes that the vertical rule owes, and the voids that met nothing.
    fn tell_removed(&self, members: &[InstId]) -> Eval<()> {
        // What each block took of each site block: its seat, and the room over it.
        let mut seats: Vec<(InstId, InstId, f64, f64)> = Vec::new();
        for r in self.credited(members)? {
            let claims = self.get::<Vec<Claim>>(Query::Claims(r.by))?;
            let Some(claim) = claims.get(r.index as usize) else { continue };
            let volume: f64 = r.cells.iter().map(Cell::volume).sum();
            match claim.role {
                VoidRole::Passage | VoidRole::Support | VoidRole::Pocket if r.is_auto() => {
                    self.tell_passage(claim.target, r.by, volume);
                }
                VoidRole::Seat | VoidRole::Headspace => {
                    let i = seats.iter().position(|s| (s.0, s.1) == (claim.target, r.by)).unwrap_or(seats.len());
                    if i == seats.len() {
                        seats.push((claim.target, r.by, 0.0, 0.0));
                    }
                    if let Some(s) = seats.get_mut(i) {
                        *(if claim.role == VoidRole::Seat { &mut s.2 } else { &mut s.3 }) += volume;
                    }
                }
                _ if claim.face.is_some() && volume <= DROPPED_MAX && self.taken_of(claim.target, (r.by, r.index))? <= DROPPED_MAX => {
                    let host = self.path_of(claim.target);
                    let message = format!("the hole for this takes nothing from `{host}`: it lies outside it, or in another hole");
                    let mut d = diag(codes::E_RANGE, message);
                    d.subject = Some(r.by);
                    let given = self.is_given(r.by, "at")?;
                    let field = Some(if given { "at" } else { "in" }.into());
                    d.at = Some(Loc { record: self.record_of(r.by).unwrap_or(RecordId::NIL), field, tokens: None });
                    self.emit(d);
                }
                _ => {}
            }
        }
        for (site, by, seat, room) in seats {
            let name = self.path_of(by);
            let over = format!("{room:.3} m³ from it for the room over it");
            let message = match (seat > DROPPED_MAX, room > DROPPED_MAX) {
                (true, true) => format!("`{name}` is seated in this and takes {seat:.3} m³ from it, and {over}"),
                (true, false) => format!("`{name}` is seated in this and takes {seat:.3} m³ from it"),
                (false, true) => format!("`{name}` is seated on this and takes {over}"),
                (false, false) => continue,
            };
            self.note_on(site, by, codes::N_SEATED, message);
        }
        Ok(())
    }

    /// "`N-AUTO-CUT`, with the volume"; one that "removes nothing after clipping … is listed as `N-AUTO-CLEAR`" (4.5). It is said
    /// at what is cut, of the block that passes: a block may pass through several.
    fn tell_passage(&self, cut: InstId, by: InstId, volume: f64) {
        let name = self.path_of(by);
        let (code, message) = match volume > DROPPED_MAX {
            true => (codes::N_AUTO_CUT, format!("`{name}` passes through this and takes {volume:.3} m³ from it")),
            false => (codes::N_AUTO_CLEAR, format!("`{name}` passes through a hole that is there already")),
        };
        self.note_on(cut, by, code, message);
    }

    /// A note about `subject`, at another block.
    fn note_on(&self, at: InstId, subject: InstId, code: &'static str, message: String) {
        let mut d = diag(code, message);
        d.subject = Some(subject);
        d.at = Some(Loc { record: self.record_of(at).unwrap_or(RecordId::NIL), field: None, tokens: None });
        self.emit(d);
    }

    /// The query `Body(id)`: the cells of its members, settled once, and their skin.
    pub fn body(&self, id: InstId) -> Eval<Out> {
        let members = self.get::<Vec<InstId>>(Query::BodyOf(id))?;
        let mut shell: Vec<Cell> = Vec::new();
        let mut cells: Vec<Cell> = Vec::new();
        let mut materials: BTreeMap<(InstId, u16, Sym), MaterialId> = BTreeMap::new();
        for m in members.iter() {
            let first = shell.len() as u32;
            let moved = |cell: &Cell| Cell { parent: cell.parent + first, ..cell.clone() };
            let own = self.get::<Vec<Part>>(Query::Shell(*m))?;
            for part in own.iter() {
                for cell in &part.solid.cells {
                    let t = &cell.tag;
                    materials.insert((t.inst, t.part, t.role.clone()), part.material);
                }
                shell.extend(part.solid.cells.iter().map(moved));
            }
            let solid = self.get::<Carved>(Query::Solid(*m))?;
            cells.extend(solid.parts.iter().flat_map(|p| &p.solid.cells).map(moved));
        }
        // "Materials should match; a mismatch is `W-FUSE-MATERIAL`" (4.5).
        let made_of = |m: InstId| -> BTreeSet<MaterialId> {
            materials.iter().filter(|((i, ..), _)| *i == m).map(|(_, material)| *material).collect()
        };
        if members.len() > 1 {
            for (a, b) in &self.get::<Bonds>(Query::Bonds)?.fuse {
                if members.contains(a) && made_of(*a) != made_of(*b) {
                    let message = format!("this is fused with `{}`, which is of another material", self.path_of(*b));
                    let mut d = diag(codes::W_FUSE_MATERIAL, message);
                    d.subject = Some(*a);
                    d.at = Some(Loc { record: self.record_of(*a).unwrap_or(RecordId::NIL), field: Some("fuse".into()), tokens: None });
                    self.emit(d);
                }
            }
        }
        self.tell_removed(&members)?;
        let settled = settle(cells);
        let lost = settled.dropped_volume();
        if !settled.dropped.is_empty() {
            let mm3 = lost * 1.0e9;
            let message = format!("{} thin pieces were left out, {mm3:.0} mm³ in all", settled.dropped.len());
            self.fail(codes::N_SLIVER, message);
        }
        if lost > DROPPED_MAX {
            let message = format!(
                "this loses {:.1} cm³ in pieces too thin to build: move what is cut from it, or make it thicker",
                lost * 1.0e6
            );
            self.fail(codes::E_THIN, message);
        }
        let of = |c: &Cell| {
            let key = (c.tag.inst, c.tag.part, c.tag.role.clone());
            materials.get(&key).copied().unwrap_or(MaterialId(0))
        };
        let skin = skin_with(&settled.cells, of)
            .map_err(|e| self.internal(format!("the surface of this body cannot be made: {e}")))?;
        Ok(out(Body { id, members: members.to_vec(), shell, cells: settled.cells, dropped: settled.dropped, skin }))
    }

    /// The volume of a block's own cells, for tests and for messages.
    pub fn parts_solid(parts: &[Part]) -> Solid {
        Solid { cells: parts.iter().flat_map(|p| p.solid.cells.iter().cloned()).collect() }
    }
}
