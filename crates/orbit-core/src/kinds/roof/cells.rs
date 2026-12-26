//! Work package: Roof. The solids of the roof system, built with the kernel from finished layouts: the cells of an assembly
//! (6.5), its cover and the capping of walls with it (6.6, 4.5), the voids of skylights and of blocks that pass through
//! (6.8), and the three claims that place a dormer (6.7).
//!
//! Everything here is a pure function of a [`RoofLayout`], or of its parts. The kinds hand the results to the engine: the
//! cells as an envelope, the regions as claims. How the formulas of 6.5 become cuts is told at the top of `assembly.rs`.
//!
//! - **Slivers.** A roof is one construction, so while it is built all its cells are pieces of one shell cell and the
//!   sliver rule may join them across tiles and parts. What comes out is the shell: each cell is then its own parent.
//! - **Bounded regions.** `TopVol`, `Under` and the cover have no floor. A claim's region must be bounded (5.1), so the
//!   functions that make claims ask what they are for and put a floor [`CLEAR`] below it.

use std::sync::Arc;

use super::assembly::{bounds, meet, tiles, top_region, trimmed_under, under_region};
use super::columns::{columns, Column};
use super::part::{RoofError, Slope, Surfaces};
use super::plan2::{covered, intersect};
use super::skylight::{plane_of, FaceRect};
use crate::diag::codes;
use crate::ids::InstId;
use crate::kernel::cell::ConvexRegion;
use crate::kernel::{check, settle, skin, Cell, CellTag, FaceOrigin, PathError, Settled, Solid};
use crate::kinds::{RoofFace, RoofLayout, RoofPart};
use crate::num::{Aabb, Frame, P3i, Plane, Rect2, MIN_FEATURE, T_VTX, V2, V3, WORLD_MAX};
use crate::value::Path2;

/// How far an auxiliary face is put beyond everything the roof reaches, so that no cut comes near it.
const CLEAR: f64 = 1.0;

/// The role of a roof's cells in their tags.
pub const SHELL: &str = "shell";

/// What a face of a roof cell is, as its `FaceOrigin::feature`. Faces between two cells have one too, and cancel.
pub mod feature {
    /// the top surface
    pub const TOP: u32 = 0;
    /// the underside
    pub const UNDER: u32 = 1;
    /// upright: the plumb cut at an eave or a rake, or the end against a taller wall
    pub const SIDE: u32 = 2;
}

// ---- One part ----

/// One tile of a part's extended footprint, with what is asked of it again and again.
struct Tile {
    around: Rect2,
    plan: Vec<V2>,
    top: ConvexRegion,
    under: ConvexRegion,
}

fn tiles_of(part: &RoofPart) -> Vec<Tile> {
    tiles(part)
        .into_iter()
        .map(|plan| Tile {
            around: bounds(&plan),
            top: slopes_first(top_region(part, &plan)),
            under: slopes_first(under_region(part, &plan)),
            plan,
        })
        .collect()
}

/// The planes of a region with the slopes before the sides. Peeling then cuts a cell along the roof's own planes first, and
/// upright only what is left, so fewer upright faces end up inside the shell.
fn slopes_first(r: ConvexRegion) -> ConvexRegion {
    let (mut planes, upright): (Vec<Plane>, Vec<Plane>) =
        r.planes.into_iter().partition(|p| is_slope(&p));
    planes.extend(upright);
    ConvexRegion { planes }
}

fn is_slope(p: &&Plane) -> bool {
    p.n.z != 0.0
}

// ---- The assembly ----

/// The cell of one column: between its two planes. The auxiliary floor and ceiling are cut away again, so they need only
/// be beyond the roof, and never outside the world. An error when the roof itself is.
fn cell_of(c: &Column, roof: InstId) -> Result<Option<Cell>, RoofError> {
    let level = |z: fn(&Slope, V2) -> f64, of: Slope| c.plan.iter().map(move |q| z(&of, *q));
    let low = level(Slope::under, c.under).fold(f64::INFINITY, f64::min);
    let high = level(Slope::top, c.top).fold(f64::NEG_INFINITY, f64::max);
    if low < -WORLD_MAX || high > WORLD_MAX {
        return Err(outside());
    }
    let sides = vec![FaceOrigin::feature(feature::SIDE); c.plan.len()];
    let ends = [
        ((low - CLEAR).max(-WORLD_MAX), FaceOrigin::CUT),
        ((high + CLEAR).min(WORLD_MAX), FaceOrigin::CUT),
    ];
    let Some(mut whole) =
        Cell::prism_in(&Frame::WORLD, &c.plan, &sides, ends).map_err(|_| outside())?
    else {
        return Ok(None);
    };
    // The corners are within `T_ON` of the common planes.
    for (own, common) in whole.planes.iter_mut().zip(&c.sides) {
        *own = *common;
    }
    whole.tag = CellTag {
        inst: roof,
        part: 0,
        role: Arc::from(SHELL),
        index: 0,
    };
    let planes = [
        Some(c.top.top_plane()),
        Some(c.under.under_plane().flipped()),
        c.cut,
    ];
    Ok(planes
        .iter()
        .flatten()
        .try_fold(whole, |rest, p| rest.split(p).0))
}

/// A roof that reaches beyond `WORLD_MAX` (5.5 K5).
pub(super) fn outside() -> RoofError {
    RoofError::new(codes::E_PATH, "the roof leaves the world")
}

/// What an earlier member of the assembly has of a cell: the shell belongs to the first member whose top is above it
/// (`\ ⋃ over j<k of Body_j` of 6.5). Where that would leave a piece too thin to keep, the cell stays whole and with the
/// member whose top it has: whose a sliver is matters to nobody.
fn shared_out(cell: Cell, before: &[(InstId, &Column)], out: &mut Vec<Cell>) {
    let mut left = vec![cell];
    for (roof, region) in before {
        let mut next = Vec::new();
        for c in left {
            let (kept, taken) = Solid {
                cells: vec![c.clone()],
            }
            .subtract_region(&beneath(region));
            if taken.cells.is_empty() || kept.cells.iter().chain(&taken.cells).any(Cell::is_sliver)
            {
                next.push(c);
                continue;
            }
            next.extend(kept.cells);
            for mut t in taken.cells {
                t.tag.inst = *roof;
                out.push(t);
            }
        }
        left = next;
    }
    out.extend(left);
}

/// The cells of an assembly as one body (6.5): over every plan point `[U, Tt]`, one cell for each column of the plan
/// ([`columns`]), so no cell is cut by two planes that are nearly one. Each cell is tagged with the roof it belongs to,
/// and `index` counts through the cells of that roof.
///
/// The members of an assembly are never united or subtracted afterwards: the engine puts the cells of [`member`] of each
/// in one body as they are.
///
/// An error when the roof leaves the world. No layout that `assemble` returns does.
pub fn assembly_cells(parts: &[RoofPart]) -> Result<Settled, RoofError> {
    let roof_of = |k: usize| parts.get(k).map_or(InstId(0), |p| p.roof);
    // What lies below the top of each part by itself, for the assemblies of several members.
    let several = parts
        .iter()
        .any(|p| Some(p.roof) != parts.first().map(|p| p.roof));
    let alone: Vec<Vec<Column>> = parts
        .iter()
        .filter(|_| several)
        .map(|p| columns(std::slice::from_ref(p)))
        .collect();
    // Narrow columns join the one they were given to before anything else is near them, or the sliver rule might find
    // them another neighbour, a millimetre higher or lower. What it cannot join there it may still elsewhere.
    let mut grouped: Vec<(usize, Column, Vec<Cell>)> = Vec::new();
    for c in columns(parts) {
        let Some(cell) = cell_of(&c, roof_of(c.part))? else {
            continue;
        };
        match grouped.iter_mut().find(|g| g.0 == c.home) {
            Some((_, first, with)) => {
                first.plan.extend(&c.plan);
                with.push(cell);
            }
            None => grouped.push((c.home, c, vec![cell])),
        }
    }
    let mut cells = Vec::new();
    for (_, c, with) in grouped {
        let roof = roof_of(c.part);
        let around = c.around();
        let before: Vec<(InstId, &Column)> = alone
            .iter()
            .enumerate()
            .take(c.part)
            .map(|(j, theirs)| (roof_of(j), theirs))
            .filter(|(r, _)| *r != roof)
            .flat_map(|(r, theirs)| theirs.iter().map(move |t| (r, t)))
            .filter(|(_, t)| meet(&t.around(), &around))
            .collect();
        let joined = settle(with);
        for cell in joined.cells.into_iter().chain(joined.dropped) {
            shared_out(cell, &before, &mut cells);
        }
    }
    let mut out = settle(cells);
    out.cells = fitting(out.cells);
    let mut count: Vec<(InstId, u32)> = Vec::new();
    for (parent, c) in out.cells.iter_mut().enumerate() {
        c.parent = parent as u32;
        name_faces(c);
        match count.iter_mut().find(|(roof, _)| *roof == c.tag.inst) {
            Some((_, n)) => {
                *n += 1;
                c.tag.index = *n;
            }
            None => {
                count.push((c.tag.inst, 0));
                c.tag.index = 0;
            }
        }
    }
    Ok(out)
}

/// How far a vertex may be moved to where another is. It was within `T_ON` of its planes, and K1 lets it be `T_VTX` off.
const NEAR: f64 = T_VTX / 2.0;

/// The cells, or if their skin would not fit their faces (K4) the same with vertices that are all but one point on one
/// point, where that puts it right. Neither is better at large: a cell may need the short side that this takes from it.
fn fitting(cells: Vec<Cell>) -> Vec<Cell> {
    let unfit = |all: &[Cell]| match skin(all) {
        Ok(s) => check::k4(all, &s).is_err() || all.iter().any(|c| check::k1(c).is_err()),
        Err(_) => true,
    };
    let points: Vec<V3> = cells
        .iter()
        .flat_map(|c| c.verts.iter().map(|v| v.to_v3()))
        .collect();
    let close = points.iter().enumerate().any(|(i, p)| {
        let mut later = points.iter().skip(i + 1);
        later.any(|q| p != q && (*q - *p).length() <= NEAR)
    });
    if !close || !unfit(&cells) {
        return cells;
    }
    let mut other = cells.clone();
    gathered(&mut other);
    if unfit(&other) {
        cells
    } else {
        other
    }
}

/// Puts vertices that are all but one point on one point. Where the lines of two walls out of line by micrometres cross a
/// third, the cells on its two sides would each have an upright edge, and between those a strip of face without a width.
fn gathered(cells: &mut [Cell]) {
    let mut points: Vec<P3i> = Vec::new();
    for c in cells {
        for own in &mut c.verts {
            let near = |p: &&P3i| (p.to_v3() - own.to_v3()).length() <= NEAR;
            match points.iter().find(near) {
                Some(p) => *own = *p,
                None => points.push(*own),
            }
        }
        without_doubles(c);
    }
}

/// Makes vertices of a cell that are one point one vertex. A face that has no area any more goes, and its plane with it.
fn without_doubles(c: &mut Cell) {
    let first = |i: u16| -> u16 {
        let own = c.verts.get(usize::from(i));
        let at = c.verts.iter().position(|v| Some(v) == own);
        at.map_or(i, |k| k as u16)
    };
    let renamed: Vec<u16> = (0..c.verts.len()).map(|i| first(i as u16)).collect();
    if renamed
        .iter()
        .enumerate()
        .all(|(i, k)| i == usize::from(*k))
    {
        return;
    }
    for f in &mut c.faces {
        for i in &mut f.ring {
            *i = renamed.get(usize::from(*i)).copied().unwrap_or(*i);
        }
        f.ring.dedup();
        if f.ring.len() > 1 && f.ring.first() == f.ring.last() {
            f.ring.pop();
        }
    }
    c.faces.retain(|f| f.ring.len() >= 3);
    let planes = std::mem::take(&mut c.planes);
    for f in &mut c.faces {
        if let Some(p) = planes.get(usize::from(f.plane)) {
            f.plane = c.planes.len() as u16;
            c.planes.push(*p);
        }
    }
    let verts = std::mem::take(&mut c.verts);
    let mut kept: Vec<u16> = Vec::new();
    for i in c.faces.iter_mut().flat_map(|f| &mut f.ring) {
        let at = kept.iter().position(|k| k == i).unwrap_or(kept.len());
        if at == kept.len() {
            kept.push(*i);
        }
        *i = at as u16;
    }
    c.verts = kept
        .iter()
        .filter_map(|i| verts.get(usize::from(*i)).copied())
        .collect();
}

/// Everything below the top of a column. Its sides come first, so that what is left beside it keeps its height.
fn beneath(c: &Column) -> ConvexRegion {
    ConvexRegion {
        planes: c.sides.iter().copied().chain([c.top.top_plane()]).collect(),
    }
}

/// Every face of a roof cell is on a plane of the top or the underside, or upright.
fn name_faces(c: &mut Cell) {
    for f in &mut c.faces {
        let up = c.planes.get(usize::from(f.plane)).map_or(0.0, |p| p.n.z);
        f.origin = FaceOrigin::feature(if up > 0.0 {
            feature::TOP
        } else if up < 0.0 {
            feature::UNDER
        } else {
            feature::SIDE
        });
    }
}

/// The cells of one member roof among those of its assembly: the member's envelope.
pub fn member(assembly: &[Cell], roof: InstId) -> Vec<Cell> {
    assembly
        .iter()
        .filter(|c| c.tag.inst == roof)
        .cloned()
        .collect()
}

// ---- The cover (6.6) ----

/// `Cover`: everything up to the underside, as convex regions that may overlap and have no floor.
pub fn cover(parts: &[RoofPart]) -> Vec<ConvexRegion> {
    parts
        .iter()
        .flat_map(|p| tiles_of(p).into_iter().map(|t| t.under))
        .collect()
}

/// The lowest and the highest elevation of the underside `U` over a convex plan polygon, and whether all of it is under
/// the roof.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Soffit {
    pub low: f64,
    pub high: f64,
    pub whole: bool,
}

/// What a block over the convex plan polygon `plan` finds above it (the `Soffit` query of 3.2, for a roof). None where
/// there is no roof.
pub fn soffit(parts: &[RoofPart], plan: &[V2]) -> Option<Soffit> {
    let surfaces: Vec<Surfaces> = parts.iter().map(RoofPart::surfaces).collect();
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    // `U` is affine on each trimmed region, so its extremes are at their corners.
    for trim in trimmed_under(parts) {
        let Some(slope) = surfaces
            .get(trim.part)
            .and_then(|s| s.slopes.get(trim.slope))
        else {
            continue;
        };
        for z in trim
            .plan
            .iter()
            .flat_map(|piece| intersect(piece, plan))
            .map(|q| slope.under(q))
        {
            (low, high) = (low.min(z), high.max(z));
        }
    }
    let roof: Vec<Vec<V2>> = parts.iter().flat_map(tiles).collect();
    (low <= high).then(|| Soffit {
        low,
        high,
        whole: covered(plan, &roof),
    })
}

/// A block capped by a cover.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Capped {
    /// the cells, with what the sliver rule dropped of them
    pub shell: Settled,
    /// The volume that kept the block's own top because it lies outside the cover in plan: `W-CAP-PARTIAL` when there is
    /// some of it and of the rest.
    pub beyond: f64,
}

/// The formula of 4.5 and 6.6: `(Tall ∩ Cover) ∪ (Envelope \ prism(plan(Cover)))`. `tall` is the block built to above
/// the highest point of the underside over it, `envelope` the block with its own nominal top. The union over the regions
/// of the cover is made disjoint by peeling. Every plane of a region has to be upright or face up, as those of anything
/// that reaches down without end do; its plan is then what the upright ones bound.
///
/// The cells keep the parents and the tags they come with. Those of `tall` and of `envelope` that are one cell of the
/// block have to have one parent, for the sliver rule to join them.
pub fn cap(tall: &Solid, envelope: &Solid, cover: &[ConvexRegion]) -> Capped {
    let mut above = tall.clone();
    let mut beyond = envelope.clone();
    let mut cells = Vec::new();
    for r in cover {
        let (kept, under) = above.subtract_region(r);
        above = kept;
        cells.extend(under.cells);
        let sides = ConvexRegion {
            planes: r.planes.iter().filter(|p| !is_slope(p)).copied().collect(),
        };
        beyond = beyond.subtract_region(&sides).0;
    }
    let volume = beyond.volume();
    cells.extend(beyond.cells);
    Capped {
        shell: settle(cells),
        beyond: volume,
    }
}

/// Caps the upright prism over `plan`, from `base` to its nominal `top`, with the cover of a roof. For a wall that is the
/// plan of one segment; under one part of the roof it becomes one convex cell, whatever number of planes pass over it.
pub fn cap_prism(
    plan: &Path2,
    base: f64,
    top: f64,
    parts: &[RoofPart],
) -> Result<Capped, PathError> {
    let envelope = Solid::prism(plan, base, top)?;
    // No underside over the block is higher than the highest point of the roof's own planes there.
    let around = Rect2::from_points(plan.pts.iter().copied());
    let near = |t: &Tile| meet(&t.around, &around);
    let mut highest = f64::NEG_INFINITY;
    let mut cover = Vec::new();
    for p in parts {
        let surfaces = p.surfaces();
        for t in tiles_of(p).into_iter().filter(near) {
            for (i, r) in surfaces.under_regions(&t.plan) {
                let z = |q: &V2| surfaces.slopes.get(i).map_or(highest, |s| s.under(*q));
                highest = r.iter().map(z).fold(highest, f64::max);
            }
            cover.push(t.under);
        }
    }
    let tall = if highest > base + MIN_FEATURE {
        Solid::prism(plan, base, (highest + CLEAR).min(WORLD_MAX))?
    } else {
        Solid::default()
    };
    Ok(finely(
        cap(&tall, &envelope, &cover),
        &tall,
        &envelope,
        parts,
        &around,
    ))
}

/// Caps a block with the roof made of these parts, as [`cap`] does with a cover. `tall` and `envelope` are as there.
pub fn cap_under(tall: &Solid, envelope: &Solid, parts: &[RoofPart]) -> Capped {
    let boxes = envelope.cells.iter().map(Cell::aabb);
    let around = Rect2::from_points(boxes.flat_map(|b| [b.min.xy(), b.max.xy()]));
    finely(
        cap(tall, envelope, &cover(parts)),
        tall,
        envelope,
        parts,
        &around,
    )
}

/// A capping that left nothing out, as it is. Where two parts of the roof have nearly one underside over the block, which
/// walls out of line are enough for, the second takes a wedge off the block thinner than the kernel keeps, and there
/// would be a gap below the roof. Then the block is cut by the columns of the plan, each with one underside.
fn finely(
    first: Capped,
    tall: &Solid,
    envelope: &Solid,
    parts: &[RoofPart],
    around: &Rect2,
) -> Capped {
    if first.shell.dropped.is_empty() {
        return first;
    }
    let below = |c: &Column| ConvexRegion {
        planes: [c.under.under_plane()]
            .into_iter()
            .chain(c.cut)
            .chain(c.sides.iter().copied())
            .collect(),
    };
    let near = columns(parts)
        .into_iter()
        .filter(|c| meet(&c.around(), around));
    let regions: Vec<ConvexRegion> = near.map(|c| below(&c)).collect();
    let second = cap(tall, envelope, &regions);
    if second.shell.dropped_volume() < first.shell.dropped_volume() {
        second
    } else {
        first
    }
}

// ---- Voids (6.8) ----

/// The void of a skylight: its rectangle on the top surface, extruded along the plane's normal through the thickness `T`
/// and no further. Six planes. Where it may lie is [`super::skylight::place_skylight`]'s to say. None when the face is not
/// one of the layout.
pub fn skylight_void(
    layout: &RoofLayout,
    face: &RoofFace,
    rect: &FaceRect,
) -> Option<ConvexRegion> {
    let (_, slope) = plane_of(layout, face)?;
    let (u, v) = (face.frame.x, face.frame.y);
    let at = |du: f64, dv: f64| face.frame.point(V3::new(rect.u + du, rect.v + dv, 0.0));
    let (low, high) = (at(0.0, 0.0), at(rect.width, rect.height));
    Some(ConvexRegion {
        planes: vec![
            Plane::through(low, -u),
            Plane::through(high, u),
            Plane::through(low, -v),
            Plane::through(high, v),
            slope.under_plane().flipped(),
            slope.top_plane(),
        ],
    })
}

/// The passage of a block that goes through the roof (4.5): its shell, cell by cell, each grown by `clear` on every side,
/// so the void is bounded to the block's own extent. Cells that do not come near `reach`, the box of the roof, are left
/// out.
pub fn passage(block: &[Cell], clear: f64, reach: &Aabb) -> Vec<ConvexRegion> {
    block
        .iter()
        .filter(|c| c.aabb().grown(clear).overlaps(reach))
        .map(|c| ConvexRegion {
            planes: c
                .planes
                .iter()
                .map(|p| Plane {
                    n: p.n,
                    d: p.d + clear,
                })
                .collect(),
        })
        .collect()
}

// ---- Dormers (6.7) ----

/// The `Room` claim of a dormer on its host: over the attic polygon, everything up to the dormer's underside, with a floor
/// below the host's underside there. None when the layout is not a dormer's, or the polygon is not over the host.
pub fn attic_room(dormer: &RoofLayout, host: &[RoofPart]) -> Option<ConvexRegion> {
    let (attic, part) = dormer.attic.as_deref().zip(dormer.parts.first())?;
    let floor = soffit(host, attic)?.low - CLEAR;
    Some(floored(under_region(part, attic), floor))
}

/// The `Yield` claims of a host on what stands on it, the roof of a dormer and each of its walls: the host's own `TopVol`
/// over the target's plan extent, with a floor below the target. `target` is the box of its cells.
pub fn host_yield(host: &[RoofPart], target: &Aabb) -> Vec<ConvexRegion> {
    let around = Rect2::from_points([target.min.xy(), target.max.xy()]);
    host.iter()
        .flat_map(tiles_of)
        .filter(|t| meet(&t.around, &around))
        .map(|t| floored(t.top, target.min.z - CLEAR))
        .collect()
}

fn floored(mut r: ConvexRegion, z: f64) -> ConvexRegion {
    r.planes.push(Plane { n: -V3::Z, d: -z });
    r
}

/// What claims leave of cells, and what they take: each region in order, clipped by those before it (4.5). The sliver rule
/// is still to be applied, once, when nothing more is cut from the body.
pub fn yielded(cells: &[Cell], claims: &[ConvexRegion]) -> (Solid, Solid) {
    let mut kept = Solid {
        cells: cells.to_vec(),
    };
    let mut removed = Solid::default();
    for r in claims {
        let (left, taken) = kept.subtract_region(r);
        kept = left;
        removed.cells.extend(taken.cells);
    }
    (kept, removed)
}
