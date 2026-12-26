//! Work package: Floors, plan, solids, site. What a floor or a roof does to a block below it that has an automatic top, or
//! that is taller than there is room for (4.5): the pure half of the vertical rule, for one block on one plan outline.

use crate::ids::InstId;
use crate::kernel::{settle, Cell, ConvexRegion, PathError, Settled, Solid};
use crate::kinds::plan::clip;
use crate::kinds::{Claim, VoidRole};
use crate::num::{Plane, MIN_FEATURE, TOL, V2, V3};
use crate::value::Path2;

/// A plane whose normal rises no more than this is upright.
const UPRIGHT: f64 = 1.0e-9;

/// A floor or a roof over a block. Regions may lie over one another; what is under the cover is under any of them.
#[derive(Clone, Debug, PartialEq)]
pub struct Cover {
    pub inst: InstId,
    /// what `BlockKind::cover` gives: upright sides, closed at the underside, no floor
    pub under: Vec<ConvexRegion>,
    /// over the same plan, everything up to its top surface
    pub upto: Vec<ConvexRegion>,
}

/// The heights of a surface over a plan.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heights {
    pub low: f64,
    pub high: f64,
    /// whether the surface lies over the whole plan
    pub whole: bool,
}

/// What a block with a given top does about a cover (4.5 rule 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Meets {
    /// it lies beside the cover, ends below it, or stands on it
    Clear,
    /// it ends in the cover: it is trimmed to the underside
    Stops,
    /// it ends above the cover's top surface: the cover loses its passage
    Passes,
}

fn is_side(p: &Plane) -> bool {
    p.n.z.abs() <= UPRIGHT
}

/// The upright shaft of a region.
fn sides(region: &ConvexRegion) -> ConvexRegion {
    ConvexRegion {
        planes: region
            .planes
            .iter()
            .filter(|p| is_side(p))
            .copied()
            .collect(),
    }
}

/// The height of a plane that is not upright, at a plan point.
fn height(p: &Plane, at: V2) -> f64 {
    (p.d - p.n.x * at.x - p.n.y * at.y) / p.n.z
}

/// The plan of an upright cell.
fn plan_of(cell: &Cell) -> Vec<V2> {
    let bottom = cell.sides().find(|(_, p)| p.n.z < -0.5);
    bottom
        .map(|(f, _)| cell.ring(f).map(|v| v.to_v3().xy()).collect())
        .unwrap_or_default()
}

/// The narrowest a plan polygon is along the normal of one of its sides.
fn width(ring: &[V2]) -> f64 {
    let sides = ring.iter().zip(ring.iter().cycle().skip(1));
    let across = sides.filter_map(|(a, b)| {
        let n = (*b - *a).normalized()?.perp();
        let off = ring.iter().map(|p| n.dot(*p - *a));
        let (lo, hi) = off.fold((0.0f64, 0.0f64), |(lo, hi), o| (lo.min(o), hi.max(o)));
        Some(hi - lo)
    });
    across.fold(f64::INFINITY, f64::min)
}

/// A plan polygon in the parts where one of some heights is the least (`sign` 1) or the greatest (-1), each with it.
/// Heights are affine, so on a part that one is the least and the greatest at corners.
fn parts_by(planes: &[Plane], sign: f64, plan: &[V2]) -> Vec<(Vec<V2>, Plane)> {
    let of = |(i, p): (usize, &Plane)| {
        let others = planes.iter().enumerate().filter(|(j, _)| *j != i);
        let part = others.fold(plan.to_vec(), |part, (_, o)| {
            clip(&part, |q| sign * (height(o, q) - height(p, q)))
        });
        (part.len() > 2).then_some((part, *p))
    };
    planes.iter().enumerate().filter_map(of).collect()
}

/// The heights over a plan of the surface that some regions make together: at each point the highest of those that lie
/// there, each of which is as high as the lowest of its own planes.
fn heights(regions: &[ConvexRegion], plan: &Path2) -> Result<Option<Heights>, PathError> {
    let footprint = Solid::prism(plan, 0.0, 1.0)?;
    // The plan in convex pieces, each with the regions over it.
    let mut pieces: Vec<(Vec<V2>, Vec<usize>)> = footprint
        .cells
        .iter()
        .map(|c| (plan_of(c), Vec::new()))
        .collect();
    let wide = |ring: &[V2]| ring.len() > 2 && width(ring) >= MIN_FEATURE;
    for (i, r) in regions.iter().enumerate() {
        let walls: Vec<&Plane> = r.planes.iter().filter(|p| is_side(p)).collect();
        let mut next = Vec::with_capacity(pieces.len() + 1);
        for (piece, over) in pieces {
            let mut left = piece.clone();
            let mut beside: Vec<Vec<V2>> = Vec::new();
            for w in &walls {
                let within = |q: V2| w.d - w.n.xy().dot(q);
                beside.push(clip(&left, |q| -within(q)));
                left = clip(&left, within);
            }
            if !wide(&left) {
                next.push((piece, over));
                continue;
            }
            let beside = beside.into_iter().filter(|b| wide(b));
            next.extend(beside.map(|b| (b, over.clone())));
            let mut over = over;
            over.push(i);
            next.push((left, over));
        }
        pieces = next;
    }

    let mut found: Option<(f64, f64)> = None;
    let mut whole = true;
    for (piece, over) in pieces {
        if over.is_empty() {
            whole = whole && !wide(&piece);
            continue;
        }
        // Where one plane of each region is its lowest, the surface is the highest of those.
        let mut parts: Vec<(Vec<V2>, Vec<Plane>)> = vec![(piece, Vec::new())];
        for r in over.iter().filter_map(|i| regions.get(*i)) {
            let lids: Vec<Plane> = r
                .planes
                .iter()
                .filter(|p| p.n.z > UPRIGHT)
                .copied()
                .collect();
            let cut = |(part, lowest): (Vec<V2>, Vec<Plane>)| {
                let own = parts_by(&lids, 1.0, &part).into_iter();
                own.map(move |(q, lid)| {
                    let mut lowest = lowest.clone();
                    lowest.push(lid);
                    (q, lowest)
                })
                .collect::<Vec<_>>()
            };
            parts = parts.into_iter().flat_map(cut).collect();
        }
        for (part, lowest) in parts {
            for (top, lid) in parts_by(&lowest, -1.0, &part) {
                for z in top.iter().map(|q| height(&lid, *q)) {
                    found = Some(found.map_or((z, z), |(lo, hi)| (lo.min(z), hi.max(z))));
                }
            }
        }
    }
    Ok(found.map(|(low, high)| Heights { low, high, whole }))
}

impl Cover {
    /// The cover that upright-sided cells give: the slab of a floor, the tiles of a roof.
    pub fn of_cells(inst: InstId, cells: &[Cell]) -> Cover {
        let mut out = Cover {
            inst,
            under: Vec::new(),
            upto: Vec::new(),
        };
        for c in cells {
            let shaft = sides(&c.into());
            let closed = |lids: Vec<Plane>| ConvexRegion {
                planes: shaft.planes.iter().copied().chain(lids).collect(),
            };
            let facing = |up: f64| c.planes.iter().filter(move |p| p.n.z * up > UPRIGHT);
            // A cell with several undersides is above all of them, so what is below any is under it.
            let below = facing(-1.0).map(|p| closed(vec![p.flipped()]));
            out.under.extend(below);
            out.upto.push(closed(facing(1.0).copied().collect()));
        }
        out
    }

    /// The underside over a plan outline; None where the cover does not lie over it.
    pub fn underside(&self, plan: &Path2) -> Result<Option<Heights>, PathError> {
        heights(&self.under, plan)
    }

    /// The top surface over a plan outline.
    pub fn surface(&self, plan: &Path2) -> Result<Option<Heights>, PathError> {
        heights(&self.upto, plan)
    }

    /// Rule 3 of 4.5, for a block from `base` to `top` that this cover did not give its top.
    pub fn meets(&self, plan: &Path2, base: f64, top: f64) -> Result<Meets, PathError> {
        let (Some(under), Some(over)) = (self.underside(plan)?, self.surface(plan)?) else {
            return Ok(Meets::Clear);
        };
        Ok(if top <= under.low + TOL || base >= over.high - TOL {
            Meets::Clear
        } else if top > over.high + TOL {
            Meets::Passes
        } else {
            Meets::Stops
        })
    }

    /// The claim of a block that passes: its own cells, one region each, those that are at the height of the cover.
    pub fn passage(&self, plan: &Path2, cells: &[Cell]) -> Result<Claim, PathError> {
        let low = self.underside(plan)?.map_or(f64::NEG_INFINITY, |h| h.low);
        let high = self.surface(plan)?.map_or(f64::INFINITY, |h| h.high);
        let there = cells.iter().filter(|c| {
            let (z0, z1) = c.extent(V3::Z);
            z1 > low + TOL && z0 < high - TOL
        });
        Ok(Claim {
            target: self.inst,
            region: there.map(ConvexRegion::from).collect(),
            role: VoidRole::Passage,
            face: None,
        })
    }
}

/// An automatic top (4.5 rule 2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Top {
    pub z: f64,
    /// the cover that gave it (`N-AUTO-UNDER`); None: nothing lies over the block, and it has the nominal height
    pub under: Option<InstId>,
}

/// The top of a block that does not enclose (rule 2 of 4.5): the highest point of the underside of the lowest cover that
/// lies over the whole of it, or `nominal` above its base. Covers that stand on the block are not to be given.
pub fn automatic_top(
    plan: &Path2,
    base: f64,
    covers: &[Cover],
    nominal: f64,
) -> Result<Top, PathError> {
    let mut found: Option<Top> = None;
    for c in covers {
        let Some(h) = c.underside(plan)? else {
            continue;
        };
        if h.whole && h.low >= base + MIN_FEATURE && found.is_none_or(|f| h.high < f.z) {
            found = Some(Top {
                z: h.high,
                under: Some(c.inst),
            });
        }
    }
    Ok(found.unwrap_or(Top {
        z: base + nominal,
        under: None,
    }))
}

/// `Shell = (Tall ∩ ⋃ Cover) ∪ (Envelope \ prism(plan(⋃ Cover)))` (4.5).
fn trimmed(tall: &Solid, envelope: Solid, cover: &Cover) -> Solid {
    let mut above = tall.clone();
    let mut out = Solid::default();
    for r in &cover.under {
        out.cells.extend(above.clip(r).cells);
        above = above.subtract_region(r).0;
    }
    let mut beside = envelope;
    for r in &cover.under {
        beside = beside.subtract_region(&sides(r)).0;
    }
    out.cells.extend(beside.cells);
    out
}

/// A `Trim` block under its covers: `built(z)` is the block from its base up to an elevation. Under `rises` it goes up to
/// the underside, whatever `top` says (its automatic top, or a declared `under`); it is cut off under each of `trims`. The
/// cells come back with the sliver rule applied and as shell cells: each its own parent, numbered from 0.
pub fn capped<E: From<PathError>>(
    built: impl Fn(f64) -> Result<Vec<Cell>, E>,
    plan: &Path2,
    top: f64,
    rises: Option<&Cover>,
    trims: &[&Cover],
) -> Result<Settled, E> {
    let build = |z: f64| -> Result<Solid, E> {
        let mut cells = built(z)?;
        for c in &mut cells {
            // Slivers join what they were cut from, whichever cover did it.
            c.parent = 0;
        }
        Ok(Solid { cells })
    };
    let mut solid = build(top)?;
    if let Some(c) = rises {
        let high = c.underside(plan)?.map_or(top, |h| h.high);
        let tall = if high > top {
            build(high)?
        } else {
            solid.clone()
        };
        solid = trimmed(&tall, solid, c);
    }
    for c in trims {
        solid = trimmed(&solid, solid.clone(), c);
    }
    let mut settled = settle(solid.cells);
    for (c, i) in settled.cells.iter_mut().zip(0u32..) {
        c.tag.index = i;
        c.parent = i;
    }
    Ok(settled)
}
