//! Work package: Verification. The bound of every void by its role (12.3 G5, "every void is bounded by what it is for").
//!
//! The region a claim states is the evaluator's word. The bound is built here from other rows of the bundle, as a short
//! list of convex sets, and every removed cell must lie in one of them. A bound that rests on a stair's zones is as good
//! as the zones, which L1 validates; a bound on the profile of a hosted void is as good as the profile, which H1 does.

use std::collections::BTreeMap;

use orbit_base::bundle::*;
use orbit_base::ids::InstId;
use orbit_base::num::{P3i, Plane, TOL, T_IN, V2, V3};

use crate::cells::{check_cell, Cell3};
use crate::clip::{area, around, ring_is_convex, Convex};
use crate::hull::hull_planes;
use crate::index::Index;
use crate::planes::facing_up;

/// Why an obligation is not proven.
#[derive(Clone, Debug, PartialEq)]
pub enum Fail {
    Refuted(String),
    Undecided(String),
}

/// The side margin of a stair, 60 mm (7.1).
pub const SIDE_MARGIN: f64 = 0.060;

/// The height of a room over a seated floor with no level above it, 2.7 m (4.5 rule 6).
const DEFAULT_STOREY: f64 = 2.7;

type Region = Vec<Plane>;
type Range = (f64, f64);

fn no(why: impl Into<String>) -> Fail {
    Fail::Refuted(why.into())
}

/// The vertical prism over a convex plan polygon.
fn prism(plan: &Convex) -> Region {
    plan.sides()
        .map(|s| Plane {
            n: s.n.with_z(0.0),
            d: s.d,
        })
        .collect()
}

/// A stated plan polygon, which must be convex; either winding.
fn plan_polygon(ring: &[V2], what: &str) -> Result<Convex, Fail> {
    let mut ring = ring.to_vec();
    if area(&ring) < 0.0 {
        ring.reverse();
    }
    let hull = Convex::hull(ring.iter().copied());
    if hull.is_flat() || !ring_is_convex(&ring, T_IN) {
        return Err(no(format!("{what} is not a convex polygon")));
    }
    Ok(hull)
}

/// The convex sets a claim's removed cells must lie in, or None for a role that H1 bounds.
pub fn bound(ix: &Index, claim: &ClaimRow) -> Result<Option<Vec<Region>>, Fail> {
    let (claimant, target) = (claim.claimant, claim.target);
    let regions = match claim.role {
        VoidRole::Opening | VoidRole::Niche | VoidRole::Bay => {
            return if claim.face.is_some() {
                Ok(None)
            } else {
                Err(no("malformed claim: a hosted void names no host face"))
            };
        }
        VoidRole::Well => {
            if ix.class(claimant) != "stair" || ix.class(target) != "floor" {
                return Err(no("malformed claim: a well is a stair's, in a floor"));
            }
            well(ix, claimant, target)?
        }
        VoidRole::Passage | VoidRole::Pocket | VoidRole::CutBy | VoidRole::Seat => {
            if claim.role == VoidRole::Seat && ix.class(target) != "site" {
                return Err(no("malformed claim: only a site block is a seat"));
            }
            passage(ix, claim)?
        }
        VoidRole::Headspace => {
            if ix.class(claimant) != "floor" || ix.class(target) != "site" {
                return Err(no(
                    "malformed claim: a headspace is a floor's, in a site block",
                ));
            }
            headspace(ix, claimant)
        }
        VoidRole::Support => support(ix, claimant)?,
        VoidRole::Room => room(ix, claimant, target)?,
        VoidRole::Yield => yielded(ix, claimant, target)?,
        VoidRole::Fuse => {
            let one_body = ix.bundle.bodies.iter().any(|b| {
                let has = |i: InstId| {
                    b.members
                        .iter()
                        .any(|m| ix.is_within(*m, i) || ix.is_within(i, *m))
                };
                has(claimant) && has(target)
            });
            if !one_body {
                return Err(no("malformed claim: the two are not members of one body"));
            }
            shells(ix, claimant, 0.0)
        }
    };
    if regions.is_empty() {
        return Err(no("nothing in the bundle bounds this void"));
    }
    Ok(Some(regions))
}

/// Each shell cell of the block, grown by `clear` on every side.
fn shells(ix: &Index, inst: InstId, clear: f64) -> Vec<Region> {
    ix.shell_of(inst)
        .iter()
        .map(|(_, row, _)| grown(&row.planes, clear))
        .collect()
}

fn grown(planes: &[Plane], clear: f64) -> Region {
    planes
        .iter()
        .map(|p| Plane {
            n: p.n,
            d: p.d + clear,
        })
        .collect()
}

/// The claimant's own shape grown by the relation's `clear`: one shell cell, or for a kind made of thin members one run.
fn passage(ix: &Index, claim: &ClaimRow) -> Result<Vec<Region>, Fail> {
    let kind = match claim.role {
        VoidRole::CutBy => RelationKind::CutBy,
        VoidRole::Pocket => RelationKind::Bears,
        VoidRole::Seat => RelationKind::Seated,
        _ => RelationKind::Through,
    };
    let (a, b) = (claim.claimant, claim.target);
    let clear = ix
        .bundle
        .relations
        .iter()
        .filter(|r| r.kind == kind)
        .filter(|r| (r.subject, r.object) == (a, b) || (r.subject, r.object) == (b, a))
        .fold(0.0, |m: f64, r| m.max(r.clear));
    // The kinds flagged `gross` are those of these two classes (2.3); the bundle has no column for the flag.
    if !matches!(ix.class(a), "glazing" | "railing") {
        return Ok(shells(ix, a, clear));
    }
    let mut runs: BTreeMap<u16, Vec<P3i>> = BTreeMap::new();
    for (_, row, _) in ix.shell_of(a) {
        runs.entry(row.part).or_default().extend(&row.verts);
    }
    runs.iter()
        .map(|(part, points)| {
            let hull = hull_planes(points)
                .ok_or_else(|| no(format!("run {part} of the claimant has no volume")))?;
            Ok(grown(&hull, clear))
        })
        .collect()
}

/// Over one shell cell of the floor: from its top to the next level line above, or 2.7 m.
///
/// The level the floor itself is on is not "above" it, even when the floor is dropped below that level's line: the
/// levels among the floor's own storeys are left out.
fn headspace(ix: &Index, floor: InstId) -> Vec<Region> {
    let own = ix.inst(floor).map_or(&[][..], |r| &r.storeys);
    let mut out = Vec::new();
    for (_, _, cell) in ix.shell_of(floor) {
        let top = cell.pts.iter().fold(f64::NEG_INFINITY, |m, p| m.max(p.z));
        let next = ix
            .bundle
            .lines
            .iter()
            .filter(|l| &*l.what == "level" && l.z > top + TOL && !own.contains(&l.owner))
            .fold(f64::INFINITY, |m, l| m.min(l.z));
        let next = if next.is_finite() {
            next
        } else {
            top + DEFAULT_STOREY
        };
        let mut region = prism(&Convex::hull(cell.pts.iter().map(|p| p.xy())));
        region.push(Plane { n: V3::Z, d: next });
        region.push(Plane { n: -V3::Z, d: -top });
        out.push(region);
    }
    out
}

/// The profile of the guest's hosted void, carried on through whatever stands under the host.
fn support(ix: &Index, guest: InstId) -> Result<Vec<Region>, Fail> {
    let mut out = Vec::new();
    for c in ix.bundle.claims.iter().filter(|c| c.claimant == guest) {
        let Some(face) = &c.face else { continue };
        for piece in &c.region {
            let profile: Region = piece
                .iter()
                .filter(|p| p.n.dot(face.frame.z).abs() <= 1.0e-6)
                .copied()
                .collect();
            if profile.len() >= 3 {
                out.push(profile);
            }
        }
    }
    if out.is_empty() {
        return Err(no("malformed claim: the claimant is not a hosted guest"));
    }
    Ok(out)
}

fn roof_rows<'a>(ix: &Index<'a>, member: InstId) -> Vec<&'a RoofRow> {
    ix.bundle
        .roofs
        .iter()
        .filter(|r| r.members.contains(&member))
        .collect()
}

/// A dormer's attic in its host: over the attic polygon, below the dormer's undersides.
fn room(ix: &Index, dormer: InstId, host: InstId) -> Result<Vec<Region>, Fail> {
    if roof_rows(ix, host).is_empty() {
        return Err(no(
            "malformed claim: a room is a dormer's, in its host roof",
        ));
    }
    let mut out = Vec::new();
    for row in roof_rows(ix, dormer) {
        let Some(attic) = &row.attic else { continue };
        let mut region = prism(&plan_polygon(attic, "the attic polygon")?);
        let under: Vec<Plane> = row
            .edges
            .iter()
            .filter_map(|e| facing_up(&e.planes?.0))
            .collect();
        if under.is_empty() {
            return Err(no("the dormer's roof row states no underside"));
        }
        region.extend(under);
        out.push(region);
    }
    if out.is_empty() {
        return Err(no(
            "malformed claim: the claimant's roof row has no attic polygon",
        ));
    }
    Ok(out)
}

/// What a host roof takes back from a dormer: over one piece of one member's extended footprint, below that member's top.
fn yielded(ix: &Index, roof: InstId, target: InstId) -> Result<Vec<Region>, Fail> {
    let of_dormer = ix
        .bundle
        .roofs
        .iter()
        .filter(|r| r.attic.is_some())
        .flat_map(|r| &r.members)
        .any(|m| ix.is_within(target, *m));
    let rows = roof_rows(ix, roof);
    if rows.is_empty() || !of_dormer {
        return Err(no("malformed claim: only a roof's dormer yields to it"));
    }
    let mut out = Vec::new();
    for row in rows {
        for (m, pieces) in row.extended.iter().enumerate() {
            let tops: Vec<Plane> = row
                .edges
                .iter()
                .filter(|e| e.member as usize == m)
                .filter_map(|e| facing_up(&e.planes?.1))
                .collect();
            if tops.is_empty() {
                continue;
            }
            for piece in pieces {
                let mut region = prism(&plan_polygon(piece, "a piece of the extended footprint")?);
                region.extend(&tops);
                out.push(region);
            }
        }
    }
    Ok(out)
}

/// The plan points of the part of a cell between two heights.
fn plan_between(row: &CellRow, cell: &Cell3, z0: f64, z1: f64) -> Vec<V2> {
    let mut out: Vec<V2> = cell
        .pts
        .iter()
        .filter(|p| p.z >= z0 && p.z <= z1)
        .map(|p| p.xy())
        .collect();
    for (a, b) in row.faces.iter().flat_map(|(_, ring)| around(ring)) {
        if let (Some(p), Some(q)) = (cell.pts.get(usize::from(a)), cell.pts.get(usize::from(b))) {
            for z in [z0, z1] {
                if (p.z < z && q.z > z) || (p.z > z && q.z < z) {
                    out.push((*p + (*q - *p) * ((z - p.z) / (q.z - p.z))).xy());
                }
            }
        }
    }
    out
}

fn range(values: impl Iterator<Item = f64>) -> Range {
    values.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
        (lo.min(v), hi.max(v))
    })
}

/// The slab-shaped region `s0 <= dir·p <= s1`, `t0 <= left·p <= t1`.
fn oblong(dir: V2, (s0, s1): Range, (t0, t1): Range) -> Region {
    let left = dir.perp();
    [(dir, s1), (-dir, -s0), (left, t1), (-left, -t0)]
        .iter()
        .map(|(n, d)| Plane {
            n: n.with_z(0.0),
            d: *d,
        })
        .collect()
}

/// A stair's well in one floor (7.5): each zone where it reaches the slab's height range, widened by the side margin and,
/// for a flight, carried on to its arrival edge; and the strip between two flights that run side by side.
fn well(ix: &Index, stair: InstId, floor: InstId) -> Result<Vec<Region>, Fail> {
    let Some(row) = ix.bundle.stairs.iter().find(|s| s.stair == stair) else {
        return Err(no("malformed claim: the stair has no row"));
    };
    if let Some((centre, radius, _)) = row.axis {
        return spiral_well(ix, stair, centre, radius);
    }
    let slab = ix.shell_of(floor);
    let (z0, z1) = range(slab.iter().flat_map(|(_, _, c)| c.pts.iter().map(|p| p.z)));
    let Some(first) = row.flights.first() else {
        return Err(no("the stair's row has no flights"));
    };
    let mut out = Vec::new();
    // Per flight zone: its direction, its extent across, and where it is within the slab.
    let mut lanes: Vec<(V2, Range, Option<Range>)> = Vec::new();
    for zone in ix.bundle.clearances.iter().filter(|c| c.owner == stair) {
        let flight = match zone.kind {
            ClearanceKind::Headroom { flight } => row.flights.get(flight as usize),
            ClearanceKind::Landing | ClearanceKind::Approach { .. } => None,
            ClearanceKind::Swing { .. } | ClearanceKind::Declared => continue,
        };
        let dir = flight.unwrap_or(first).dir;
        let across = |points: &[V2]| {
            let (a, b) = range(points.iter().map(|p| dir.perp().dot(*p)));
            (a - SIDE_MARGIN, b + SIDE_MARGIN)
        };
        for cell in &zone.cells {
            check_cell(cell, false).map_err(|why| {
                Fail::Undecided(format!(
                    "the stair's zone `{}` is not a cell: {why}",
                    zone.name
                ))
            })?;
            let geo = Cell3::of(cell);
            let whole: Vec<V2> = geo.pts.iter().map(|p| p.xy()).collect();
            let (low, high) = range(geo.pts.iter().map(|p| p.z));
            // At exactly `TOL` no plane separates the two with the margin of 12.2, so there the well is owed already.
            let reaches = high.min(z1) - low.max(z0) >= TOL;
            let part = plan_between(cell, &geo, z0, z1);
            let mut along = None;
            if reaches && !part.is_empty() {
                let (mut s0, mut s1) = range(part.iter().map(|p| dir.dot(*p)));
                match (flight, zone.kind) {
                    (Some(f), _) => s1 = s1.max(dir.dot(f.arrival.0)).max(dir.dot(f.arrival.1)),
                    (None, ClearanceKind::Landing) => {
                        s0 -= SIDE_MARGIN;
                        s1 += SIDE_MARGIN;
                    }
                    _ => {}
                }
                out.push(oblong(dir, (s0, s1), across(&part)));
                along = Some((s0, s1));
            }
            if flight.is_some() {
                lanes.push((dir, across(&whole), along));
            }
        }
    }
    for (i, (dir, (a0, a1), along)) in lanes.iter().enumerate() {
        for (other, (b0, b1), back) in lanes.iter().skip(i + 1) {
            if dir.dot(*other) > -1.0 + 1.0e-9 {
                continue;
            }
            // The other lane, measured along this one: both axes are reversed.
            let (b0, b1) = (-b1, -b0);
            let gap = (a1.min(b1), a0.max(b0));
            let (s0, s1) = range(
                along
                    .iter()
                    .flat_map(|(a, b)| [*a, *b])
                    .chain(back.iter().flat_map(|(a, b)| [-*a, -*b])),
            );
            if gap.1 > gap.0 && s1 > s0 {
                out.push(oblong(*dir, (s0, s1), gap));
            }
        }
    }
    Ok(out)
}

/// The regular polygon circumscribed about the circle of the stair's radius plus the side margin, with the facets of its
/// treads: their angle and their position are read off a tread's outer edge.
fn spiral_well(ix: &Index, stair: InstId, centre: V2, radius: f64) -> Result<Vec<Region>, Fail> {
    let undecided =
        || Fail::Undecided("no tread of the spiral shows the facets of its well".into());
    let cells = ix.cells_of(stair);
    let tread = cells
        .iter()
        .find(|(_, row, _)| &*row.role == "tread")
        .ok_or_else(undecided)?;
    let arms: Vec<V2> = tread.2.pts.iter().map(|p| p.xy() - centre).collect();
    let far = arms.iter().fold(0.0, |m: f64, v| m.max(v.length()));
    let outer: Vec<V2> = arms
        .iter()
        .filter(|v| v.length() > far - 0.005)
        .filter_map(|v| v.normalized())
        .collect();
    let (mut start, mut end) = (
        *outer.first().ok_or_else(undecided)?,
        *outer.first().ok_or_else(undecided)?,
    );
    for v in outer {
        if v.cross(start) > 0.0 {
            start = v;
        }
        if end.cross(v) > 0.0 {
            end = v;
        }
    }
    let (cos, sin) = (start.dot(end), start.cross(end));
    if sin < 1.0e-3 {
        return Err(undecided());
    }
    let turn = |v: V2| V2::new(v.x * cos - v.y * sin, v.x * sin + v.y * cos);
    let mut normal = (start + end).normalized().ok_or_else(undecided)?;
    let first = normal;
    let mut region = Region::new();
    // A facet is at most 15 degrees (7.8), so a full turn takes at least 24; a facet too fine to matter ends the search.
    for _ in 0..360 {
        region.push(Plane {
            n: normal.with_z(0.0),
            d: normal.dot(centre) + radius + SIDE_MARGIN,
        });
        normal = turn(normal).normalized().ok_or_else(undecided)?;
        if region.len() >= 12 && (normal - first).length() < 1.0e-3 {
            return Ok(vec![region]);
        }
    }
    Err(undecided())
}
