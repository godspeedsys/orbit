//! Work package: foundation. The voids of the blocks that are `in` a face (4.4): a hole through a slab, whole bays of a
//! glazing run, and the cut in what stands under the host.

use crate::diag::codes;
use crate::eval::place::{HostForm, Placement};
use crate::eval::run::Run;
use crate::eval::{Eval, Query};
use crate::ids::InstId;
use crate::kernel::{ConvexRegion, Region2};
use crate::kinds::defined::DefinedVoid;
use crate::kinds::{Claim, PlanMember, VoidRole};
use crate::num::{from_lattice, Frame, Plane, A_MIN, TOL, T_ON, V2, V3};
use crate::value::{Path2, Value};

/// The planes that stand on the sides of a convex polygon, whichever way it is drawn. `place` takes a point or, with `false`,
/// a direction of its plane to the world.
fn sides(ring: &[V2], place: &dyn Fn(V2, bool) -> V3) -> Vec<Plane> {
    let pairs = || ring.iter().copied().zip(ring.iter().copied().cycle().skip(1));
    let doubled: f64 = pairs().map(|(a, b)| a.cross(b)).sum();
    let out = |a: V2, b: V2| (b - a).normalized().map(|d| if doubled < 0.0 { d.perp() } else { -d.perp() });
    pairs().filter_map(|(a, b)| Some(Plane::through(place(a, true), place(out(a, b)?, false)))).collect()
}

/// What a guest takes up in its own frame: x along the face, y into the host, z up the face.
struct Guest {
    frame: Frame,
    x: (f64, f64),
    height: f64,
}

impl Guest {
    fn plane(&self, at: V3, out: V3) -> Plane {
        Plane::through(self.frame.point(at), self.frame.vector(out))
    }

    fn block(&self, x: (f64, f64), depth: f64) -> ConvexRegion {
        ConvexRegion {
            planes: vec![
                self.plane(V3::X * x.0, -V3::X),
                self.plane(V3::X * x.1, V3::X),
                self.plane(V3::ZERO, -V3::Y),
                self.plane(V3::Y * depth, V3::Y),
                self.plane(V3::ZERO, -V3::Z),
                self.plane(V3::Z * self.height, V3::Z),
            ],
        }
    }
}

impl Run<'_> {
    /// The claims of a block that is `in` a face; none for one that is not.
    pub fn hosted_claims(&self, inst: InstId) -> Eval<Vec<Claim>> {
        let placed = self.placed(inst)?;
        let Placement::Hosted { face, .. } = &placed.how else { return Ok(Vec::new()) };
        let anchor = self.anchor(face.owner, &face.name)?;
        let (w, middle) = self.guest(inst)?;
        let guest = Guest {
            frame: placed.frame,
            x: (middle - w / 2.0, middle + w / 2.0),
            // Up a slope it is longer than it rises.
            height: self.own_height(inst)?,
        };
        // What a definition says of its hole.
        let mut depth_of = None;
        let mut written = None;
        if let Some(kind) = self.defined_kind(inst)? {
            match kind.void(&mut crate::eval::Cx::new(self, inst))? {
                DefinedVoid::Standard => {}
                DefinedVoid::None => return Ok(Vec::new()),
                DefinedVoid::Profile { path, depth } => (written, depth_of) = (Some(path), depth),
            }
        }
        let on_host = |region: Vec<ConvexRegion>, role| Claim {
            target: face.owner,
            region,
            role,
            face: Some(face.name.clone()),
        };
        let (first, x, depth) = match &anchor.host {
            // Bounded by exactly six planes: the profile's four, pushed along the plane's normal, and the plane's own top and
            // underside (6.8): the box of a slab host, leaning. Every cell of the roof's assembly loses it, for near a valley those
            // under one plane may belong to another member.
            HostForm::Slab { thickness } | HostForm::Sloped { thickness, .. } if written.is_some() || depth_of.is_some() => {
                let depth = depth_of.map_or(*thickness, |d| d.min(*thickness));
                let role = if depth < *thickness - TOL { VoidRole::Niche } else { VoidRole::Opening };
                let region = match &written {
                    Some(p) => self.profiled(&guest, p, depth)?,
                    None => vec![guest.block(guest.x, depth)],
                };
                (on_host(region, role), None, depth)
            }
            HostForm::Slab { thickness } | HostForm::Sloped { thickness, .. } => match self.param_if(inst, "profile")? {
                Some(Value::Path(p)) => (on_host(self.profiled(&guest, &p, *thickness)?, VoidRole::Opening), None, *thickness),
                _ => (on_host(vec![guest.block(guest.x, *thickness)], VoidRole::Opening), Some(guest.x), *thickness),
            },
            HostForm::Framed { bays, depth, mullion } => {
                let x = self.bays(inst, &guest, &anchor.frame, bays, *mullion)?;
                (on_host(vec![guest.block(x, *depth)], VoidRole::Bay), Some(x), *depth)
            }
            HostForm::None => {
                let message = format!("nothing can be put in `{}.{}`", self.path_of(face.owner), face.name);
                return Err(self.field_diag(inst, "in", codes::E_RELATION, message));
            }
        };
        let mut all = vec![first];
        // A roof has nothing under it that a skylight could reach down to.
        if let Some(x) = x.filter(|_| !matches!(anchor.host, HostForm::Sloped { .. })) {
            all.extend(self.support_cuts(inst, face.owner, &guest, x, depth)?);
        }
        Ok(all)
    }

    /// "The opening profile extruded through the host and no further."
    fn profiled(&self, guest: &Guest, profile: &Path2, depth: f64) -> Eval<Vec<ConvexRegion>> {
        let region = Region2::from_path(profile).map_err(|e| self.fail(codes::E_PATH, e.to_string()))?;
        let up = |p: V2, point: bool| {
            let v = V3::new(p.x, 0.0, p.y);
            if point { guest.frame.point(v) } else { guest.frame.vector(v) }
        };
        let through = |ring: &Vec<[i64; 2]>| {
            let ring: Vec<V2> = ring.iter().map(|p| V2::new(from_lattice(p[0]), from_lattice(p[1]))).collect();
            let mut planes = sides(&ring, &up);
            planes.push(guest.plane(V3::ZERO, -V3::Y));
            planes.push(guest.plane(V3::Y * depth, V3::Y));
            ConvexRegion { planes }
        };
        Ok(region.pieces.iter().map(through).collect())
    }

    /// "A guest replaces whole bays … Its void runs between the facing faces of the two bounding mullions": from the last
    /// mullion that is wholly to its left to the first that is wholly to its right, in the guest's frame.
    fn bays(&self, inst: InstId, guest: &Guest, face: &Frame, lines: &[f64], mullion: f64) -> Eval<(f64, f64)> {
        // Along the face, and which way the guest's x runs on it.
        let on_face = |x: f64| face.local_point(guest.frame.point(V3::X * x)).x;
        let zero = on_face(0.0);
        let way = if on_face(1.0) > zero { 1.0 } else { -1.0 };
        let ends = [on_face(guest.x.0), on_face(guest.x.1)];
        let (low, high) = (ends[0].min(ends[1]), ends[0].max(ends[1]));
        let half = mullion / 2.0;
        let left = lines.iter().rev().find(|l| *l + half <= low + TOL);
        let right = lines.iter().find(|l| *l - half >= high - TOL);
        let (Some(left), Some(right)) = (left, right) else {
            let message = "this does not fit between two mullions of its host";
            return Err(self.field_diag(inst, "at", codes::E_RANGE, message.into()));
        };
        let ends = [(left + half - zero) * way, (right - half - zero) * way];
        Ok((ends[0].min(ends[1]), ends[0].max(ends[1])))
    }

    /// "A guest that reaches below its host … also claims its void in each wall-like block of the support chain below, through
    /// that block's thickness … bounded by the guest's jamb planes and the support's own faces."
    fn support_cuts(&self, inst: InstId, host: InstId, guest: &Guest, x: (f64, f64), depth: f64) -> Eval<Vec<Claim>> {
        let foot = self.base(inst)?;
        let mut found = Vec::new();
        let corners = [(x.0, 0.0), (x.1, 0.0), (x.1, depth), (x.0, depth)];
        let pts = corners.map(|(x, y)| guest.frame.point(V3::new(x, y, 0.0)).xy()).to_vec();
        let mut at = host;
        let mut seen = std::collections::BTreeSet::from([host]);
        while foot < self.base(at)? - T_ON {
            let above = self.base(at)?;
            let Some(below) = self.support(at)?.filter(|b| seen.insert(*b)) else { break };
            let member = self.get::<Option<std::sync::Arc<PlanMember>>>(Query::Member(below))?;
            let Some(member) = &*member else { break };
            // The host stands on the part of it that is under the hole; a wing round the corner is not.
            let hole = Region2::from_path(&Path2 { pts: pts.clone(), closed: true, ..Path2::default() })
                .map_err(|e| self.internal(e.to_string()))?;
            let mut region = Vec::new();
            for s in &member.segs {
                let path = Path2 { pts: s.strip.clone(), closed: true, ..Path2::default() };
                let Ok(strip) = Region2::from_path(&path) else { continue };
                if strip.intersect(&hole).area() <= A_MIN {
                    continue;
                }
                let flat = |p: V2, _: bool| p.with_z(0.0);
                for piece in &strip.pieces {
                    let ring: Vec<V2> =
                        piece.iter().map(|p| V2::new(from_lattice(p[0]), from_lattice(p[1]))).collect();
                    let mut planes = sides(&ring, &flat);
                    planes.push(guest.plane(V3::X * x.0, -V3::X));
                    planes.push(guest.plane(V3::X * x.1, V3::X));
                    planes.push(Plane { n: -V3::Z, d: -foot });
                    planes.push(Plane { n: V3::Z, d: above });
                    region.push(ConvexRegion { planes });
                }
            }
            if !region.is_empty() {
                found.push(Claim { target: below, region, role: VoidRole::Support, face: None });
            }
            at = below;
        }
        Ok(found)
    }
}
