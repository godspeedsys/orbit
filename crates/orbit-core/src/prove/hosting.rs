//! Work package: Verification. Implements the row of a host face and the evidence for H1 in the three host forms (12.3).
//!
//! | Form | Host face | What the cover shows |
//! |---|---|---|
//! | `Slab` | a wall or floor face | on the face, and for a through void on the back, the faces of the cells the claim removed (clause 2), and the built skin in the ring of the class's margins (clause 3) |
//! | `Sloped` | a roof plane | the same, with a ring of at least 100 mm |
//! | `Framed` | a glazing run | the faces of the mullions and the rail that look into the void (clause 3) |
//!
//! Every piece of a cover is a true statement by itself: a convex part of the surface it names. When the pieces leave
//! something open, the evidence is the point in the middle of it, or the member that is missing or in the way. The checker
//! decides from the cells in either case.

use orbit_base::bundle::{
    CellAddr, Certificate, Counterexample, Evidence, FaceAddr, FaceRow, HostForm, Surface, VoidRole,
};
use orbit_base::class::class_table;

use crate::eval::{Anchor, ClaimInfo};
use crate::ids::InstId;
use crate::kernel::poly::{clip_ring, pairs, ring_area, ring_perimeter};
use crate::kernel::{Body, Cell, ConvexRegion};
use crate::kinds::{RoofFace, RoofPart};
use crate::num::{P3i, Plane, TOL, T_IN, V3};
use crate::prove::cells::{addressed, place, Cells};

/// The host required round a void in a slope (6.8).
const SLOPE_RING: f64 = 0.100;

/// How much of the rail over a framed void the checker looks for.
const RAIL_STRIP: f64 = 0.010;

/// Two directions closer than this are one.
const SAME: f64 = 1.0e-6;

// ---- The row ----

/// The row of the face an anchor is, for `ProofFacts.faces`.
pub fn face_row(anchor: &Anchor) -> FaceRow {
    FaceRow {
        owner: anchor.owner,
        name: anchor.name.clone(),
        frame: anchor.frame,
        length: anchor.extent.x,
        host: anchor.host.clone(),
    }
}

/// The host form of one plane of a roof: "the underside lags by `T·s`" up the slope (6.8).
pub fn sloped(part: &RoofPart, face: &RoofFace) -> HostForm {
    let up = face.plane.n;
    let pitch = up.xy().length() / up.z;
    HostForm::Sloped {
        thickness: part.thickness,
        lean: part.thickness * pitch,
    }
}

// ---- The evidence ----

type Ring = Vec<V3>;
type Pieces = Vec<(Surface, Vec<Vec<P3i>>)>;

/// The parts of a convex polygon outside a convex region, as disjoint convex pieces.
fn outside(ring: &[V3], region: &[Plane]) -> Vec<Ring> {
    let mut out = Vec::new();
    let mut rest = ring.to_vec();
    for p in region {
        out.push(clip_ring(&rest, |q| -p.distance(q)));
        rest = clip_ring(&rest, |q| p.distance(q));
    }
    out.retain(|r| r.len() >= 3);
    out
}

/// The part of a polygon inside a region.
fn inside(ring: &[V3], region: &[Plane]) -> Ring {
    let clip = |ring: Ring, p: &Plane| clip_ring(&ring, |q| p.distance(q));
    region.iter().fold(ring.to_vec(), clip)
}

/// The upright region over a polygon that looks along `n`.
fn over(ring: &[V3], n: V3) -> Vec<Plane> {
    pairs(ring)
        .filter_map(|(a, b)| Some(Plane::through(a, (b - a).cross(n).normalized()?)))
        .collect()
}

/// Whether a polygon is more than the rounding of what made it: on average wider than `2 T_IN`. Where a margin is zero the
/// ring round a void is cut out between a plane and that same plane, and what is left is a line or a single point several
/// times over. The mean width of those is nothing, whichever way their edges point, and what passes keeps three corners
/// apart on the lattice.
fn is_piece(ring: &[V3], n: V3) -> bool {
    2.0 * ring_area(ring, n) > 2.0 * T_IN * ring_perimeter(ring)
}

fn snapped(ring: &[V3]) -> Vec<P3i> {
    let mut out: Vec<P3i> = ring.iter().map(|p| P3i::snap(*p)).collect();
    out.dedup();
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}

fn middle(ring: &[V3]) -> V3 {
    let sum = ring.iter().fold(V3::ZERO, |s, p| s + *p);
    sum / ring.len().max(1) as f64
}

/// The largest of the pieces that others leave open.
fn left_open(wanted: Vec<Ring>, by: &[Ring], n: V3) -> Option<V3> {
    let mut open = wanted;
    for cover in by {
        let region = over(cover, n);
        open = open.iter().flat_map(|r| outside(r, &region)).collect();
    }
    open.retain(|r| is_piece(r, n));
    let widest = open
        .iter()
        .max_by(|a, b| ring_area(a, n).total_cmp(&ring_area(b, n)))?;
    Some(middle(widest))
}

struct Void<'a> {
    cells: &'a Cells<'a>,
    claim: &'a ClaimInfo,
    /// position in the bundle
    index: u32,
    face: &'a FaceRow,
    /// the bodies the host is in
    bodies: Vec<u32>,
}

/// H1 for one claim with a face row. Several claims of one guest on one host are filed together, and their evidence is
/// joined by the caller.
pub fn hosted(cells: &Cells, index: u32, claim: &ClaimInfo, face: &FaceRow) -> Evidence {
    let void = Void {
        cells,
        claim,
        index,
        face,
        bodies: cells.bodies_of(claim.claim.target),
    };
    let shown = match &face.host {
        HostForm::None => Err(Counterexample::Missing(vec![face.owner])),
        HostForm::Slab { thickness } => void.in_slab(*thickness, 0.0),
        HostForm::Sloped { thickness, .. } => void.in_slab(*thickness, SLOPE_RING),
        HostForm::Framed { mullion, .. } => void.in_frame(*mullion),
    };
    match shown {
        Ok(cover) => Evidence::Certificates(vec![Certificate::Cover(cover)]),
        Err(found) => Evidence::Counterexample(found),
    }
}

impl<'a> Void<'a> {
    fn regions(&self) -> impl Iterator<Item = &'a ConvexRegion> {
        self.claim.claim.region.iter()
    }

    /// The planes of a region that run into the host, each moved out by the margin its side needs.
    fn sides(&self, region: &ConvexRegion, margins: [f64; 4]) -> Vec<Plane> {
        let f = &self.face.frame;
        let [left, right, bottom, top] = margins;
        let upright = region.planes.iter().filter(|p| p.n.dot(f.z).abs() <= SAME);
        upright
            .map(|p| {
                let (x, y) = (p.n.dot(f.x), p.n.dot(f.y));
                let by = match (x.abs() >= y.abs(), x < 0.0, y < 0.0) {
                    (true, true, _) => left,
                    (true, false, _) => right,
                    (false, _, true) => bottom,
                    (false, _, false) => top,
                };
                Plane {
                    n: p.n,
                    d: p.d + by,
                }
            })
            .collect()
    }

    /// The faces of cells that lie on a plane and look the way it does.
    fn faces_on<'c>(
        plane: Plane,
        cells: impl Iterator<Item = (CellAddr, &'c Cell)> + 'c,
    ) -> impl Iterator<Item = (Surface, Ring)> + 'c {
        cells.flat_map(move |(at, cell)| {
            cell.faces.iter().enumerate().filter_map(move |(k, f)| {
                let n = cell.planes.get(usize::from(f.plane))?.n;
                let ring: Ring = cell.ring(f).map(|p| p.to_v3()).collect();
                let on = |p: &V3| plane.distance(*p).abs() < TOL;
                let ours = (n - plane.n).length() <= SAME && ring.iter().all(on);
                let k = u16::try_from(k).ok()?;
                ours.then_some((Surface::Face(FaceAddr(at, k)), ring))
            })
        })
    }

    fn removed(&self) -> impl Iterator<Item = (CellAddr, &'a Cell)> {
        let index = self.index;
        addressed(&self.claim.removed, move |k| CellAddr::Removed(index, k))
    }

    fn shell(&self) -> impl Iterator<Item = (CellAddr, &'a Cell)> + '_ {
        let bodies: &'a [Body] = &self.cells.model.bodies;
        self.bodies.iter().copied().flat_map(move |i| {
            let own: &'a [Cell] = bodies.get(i as usize).map_or(&[], |b| &b.shell);
            addressed(own, move |k| CellAddr::Shell(i, k))
        })
    }

    fn host(&self) -> impl Iterator<Item = (CellAddr, &'a Cell)> + '_ {
        let bodies: &'a [Body] = &self.cells.model.bodies;
        self.bodies.iter().copied().flat_map(move |i| {
            let own: &'a [Cell] = bodies.get(i as usize).map_or(&[], |b| &b.cells);
            addressed(own, move |k| CellAddr::Body(i, k))
        })
    }

    /// Whether some points may reach into one of some regions: they are not all beyond one plane of it. It keeps a void in a
    /// long wall from being measured against every other void there.
    fn may_reach(regions: &[Vec<Plane>], points: impl Iterator<Item = V3> + Clone) -> bool {
        let beyond = |p: &Plane| points.clone().all(|q| p.distance(q) > TOL);
        regions.iter().any(|r| !r.iter().any(beyond))
    }

    /// The built skin of the host on a plane, as far as it may reach into the regions.
    fn skin_on(&self, plane: Plane, regions: &[Vec<Plane>]) -> Vec<(Surface, Ring)> {
        let mut out = Vec::new();
        for i in &self.bodies {
            let Some(body) = self.cells.model.bodies.get(*i as usize) else {
                continue;
            };
            for (k, piece) in body.skin.pieces.iter().enumerate() {
                if (piece.normal - plane.n).length() > SAME {
                    continue;
                }
                let corner = |v: &u32| body.skin.verts.get(*v as usize).map(|p| p.to_v3());
                let ring = piece.ring.iter().filter_map(corner);
                if ring.clone().all(|p| plane.distance(p).abs() < TOL)
                    && Self::may_reach(regions, ring.clone())
                {
                    out.push((Surface::Skin(*i, place(k)), ring.collect()));
                }
            }
        }
        out
    }

    /// The first cell of the host that still reaches into the void.
    fn standing(&self) -> Option<InstId> {
        let near = |r: &ConvexRegion, c: &Cell| {
            let deep = |p: &Plane| {
                let mut depths = c.verts.iter().map(|v| p.distance(v.to_v3()));
                depths.any(|d| d < -2.0 * TOL)
            };
            r.planes.iter().all(deep)
        };
        let left = |r: &ConvexRegion, c: &Cell| {
            let drawn = r.planes.iter().map(|p| Plane {
                n: p.n,
                d: p.d - 2.0 * TOL,
            });
            let all: Vec<Plane> = drawn.chain(c.planes.iter().copied()).collect();
            Cell::from_planes(&all).is_some()
        };
        self.host()
            .find(|(_, c)| self.regions().any(|r| near(r, c) && left(r, c)))
            .map(|(_, c)| c.tag.inst)
    }

    /// The slab form and the sloped form: the hole is whole and is this claim's, and built skin surrounds it.
    fn in_slab(&self, thickness: f64, least: f64) -> Result<Pieces, Counterexample> {
        let f = &self.face.frame;
        let class = self.cells.class(self.claim.claimant);
        let spec = class.and_then(|c| class_table().into_iter().find(|s| s.name == *c));
        let margins = spec.map_or([0.0; 4], |s| s.margins.map(|m| m.metres()));
        let margins = margins.map(|m| m.max(least));

        let front = Plane::through(f.origin, f.z);
        let mut planes = vec![front];
        if self.claim.claim.role != VoidRole::Niche {
            planes.push(Plane::through(f.origin - f.z * thickness, -f.z));
        }
        let mut out: Pieces = Vec::new();
        let around: Vec<Vec<Plane>> = self.regions().map(|r| self.sides(r, margins)).collect();
        for plane in planes {
            let gone: Vec<(Surface, Ring)> = Self::faces_on(plane, self.removed()).collect();
            let skin = self.skin_on(plane, &around);
            let shell: Vec<Ring> = Self::faces_on(plane, self.shell()).map(|s| s.1).collect();
            let rings = |list: &[(Surface, Ring)]| -> Vec<Ring> {
                list.iter().map(|(_, r)| r.clone()).collect()
            };
            // Clause 2: wherever the host had material, this claim took it.
            for r in self.regions() {
                let sides = self.sides(r, [0.0; 4]);
                let wanted: Vec<Ring> = shell.iter().map(|s| inside(s, &sides)).collect();
                if let Some(at) = left_open(wanted, &rings(&gone), plane.n) {
                    return Err(Counterexample::Point(at));
                }
            }
            for (surface, ring) in gone {
                if is_piece(&ring, plane.n) {
                    out.push((surface, vec![snapped(&ring)]));
                }
            }
            // Clause 3: the ring round the void is built host.
            for grown in &around {
                let without = |ring: &[V3]| -> Vec<Ring> {
                    let mut left = vec![inside(ring, grown)];
                    for hole in self.regions() {
                        let hole = self.sides(hole, [0.0; 4]);
                        left = left.iter().flat_map(|p| outside(p, &hole)).collect();
                    }
                    left
                };
                for (surface, ring) in &skin {
                    let mut pieces = without(ring);
                    pieces.retain(|p| is_piece(p, plane.n));
                    if !pieces.is_empty() {
                        let pieces = pieces.iter().map(|p| snapped(p)).collect();
                        out.push((*surface, pieces));
                    }
                }
                let whole = self.outline(grown, plane);
                // A door that goes on through what its host stands on is owed no host below the foot of the host.
                let foot = self.foot(&shell);
                let whole = foot.map_or(whole.clone(), |p| inside(&whole, &[p]));
                if let Some(at) = left_open(without(&whole), &rings(&skin), plane.n) {
                    return Err(Counterexample::Point(at));
                }
            }
        }
        if let Some(inst) = self.standing() {
            return Err(Counterexample::Missing(vec![inst]));
        }
        Ok(out)
    }

    /// The polygon that upright planes cut out of a plane parallel to the face.
    fn outline(&self, sides: &[Plane], plane: Plane) -> Ring {
        let f = &self.face.frame;
        let far = 4.0 * crate::num::WORLD_MAX;
        let at = f.origin - plane.n * plane.distance(f.origin);
        let (x, y) = (f.x * far, f.y * far);
        let mut ring = vec![at - x - y, at + x - y, at + x + y, at - x + y];
        if f.x.cross(f.y).dot(plane.n) < 0.0 {
            ring.reverse();
        }
        inside(&ring, sides)
    }

    /// The plane under the lowest point of the host on the face, when the guest goes on below it by a claim of its own.
    fn foot(&self, shell: &[Ring]) -> Option<Plane> {
        let claims = &self.cells.model.claims;
        claims
            .iter()
            .find(|c| c.claimant == self.claim.claimant && c.claim.role == VoidRole::Support)?;
        let up = self.face.frame.y;
        let low = shell.iter().flatten().map(|p| up.dot(*p));
        let low = low.fold(f64::INFINITY, f64::min);
        low.is_finite().then_some(Plane { n: -up, d: -low })
    }

    /// The framed form: the members that stand round the emptied bay, by the faces they turn to it.
    fn in_frame(&self, mullion: f64) -> Result<Pieces, Counterexample> {
        let f = &self.face.frame;
        let target = self.claim.claim.target;
        if let Some(inst) = self.standing() {
            return Err(Counterexample::Missing(vec![inst]));
        }
        let mut out: Pieces = Vec::new();
        for r in self.regions() {
            for side in r.planes.iter().filter(|p| p.n.dot(f.z).abs() <= SAME) {
                let role = if side.n.dot(f.x).abs() >= 1.0 - SAME {
                    "mullion"
                } else if side.n.dot(f.y) >= 1.0 - SAME {
                    "rail"
                } else {
                    // The guest's own sill.
                    continue;
                };
                // Everything in the bounding plane of the void, over the void and through its depth.
                let around: Vec<Plane> = r.planes.iter().filter(|p| *p != side).copied().collect();
                let near = |c: &Cell| {
                    let reach = if role == "rail" { RAIL_STRIP } else { mullion };
                    let high = c.verts.iter().map(|v| side.distance(v.to_v3()));
                    high.fold(f64::NEG_INFINITY, f64::max) >= reach - TOL
                };
                let own = (self.host()).filter(|(_, c)| &*c.tag.role == role && near(c));
                let mut any = false;
                for (surface, ring) in Self::faces_on(side.flipped(), own) {
                    let piece = inside(&ring, &around);
                    if is_piece(&piece, -side.n) {
                        any = true;
                        out.push((surface, vec![snapped(&piece)]));
                    }
                }
                if !any {
                    return Err(Counterexample::Missing(vec![target]));
                }
            }
        }
        Ok(out)
    }
}
