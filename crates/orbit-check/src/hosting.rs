//! Work package: Verification. Implements H1 in the slab, sloped and framed forms (12.3).
//!
//! Everything is measured in the frame of the host face: x along it, y up it, z out of it. A void is a prism square to the
//! face, so whether a convex cell reaches into it is a question about the cell's shadow on the face, and so is every cover.

use orbit_base::bundle::*;
use orbit_base::num::{Frame, TOL, T_IN, V2, V3};

use crate::bounds::Fail;
use crate::cells::{faces, mm, slice, Cell3};
use crate::clip::{extent, uncovered, Convex, Side};
use crate::contacts::covers_are_true;
use crate::index::Index;
use crate::planes::within;
use crate::tiling::profile;

/// The host required round a void in a slope, and how far the shaft is clear below it (6.8, 12.3).
const SLOPE_RING: f64 = 0.100;

/// How much of the rail over a framed void is looked for: a strip this high, directly above it.
const RAIL_STRIP: f64 = 0.010;

fn no(why: String) -> Fail {
    Fail::Refuted(why)
}

struct Host<'a> {
    ix: &'a Index<'a>,
    claim: &'a ClaimRow,
    /// position in the bundle
    index: usize,
    frame: Frame,
    bodies: Vec<usize>,
    /// the void's polygon on the face, as convex pieces
    void: Vec<Convex>,
    /// how far back the void goes: 0 is the face, and this is negative
    back: f64,
}

impl Host<'_> {
    fn local(&self, p: V3) -> V3 {
        self.frame.local_point(p)
    }

    /// The faces of some cells that lie on the plane `z = at` and look along `up` times the face's normal.
    fn faces_on<'b>(
        &self,
        cells: impl Iterator<Item = (&'b CellRow, &'b Cell3)>,
        at: f64,
        up: f64,
    ) -> Vec<Convex> {
        cells
            .flat_map(|(row, cell)| faces(row, cell).collect::<Vec<_>>())
            .filter(|(plane, _)| (plane.n - self.frame.z * up).length() <= 1.0e-6)
            .filter_map(|(_, corners)| self.shadow(&corners, at))
            .collect()
    }

    fn shadow(&self, corners: &[V3], at: f64) -> Option<Convex> {
        let pts: Vec<V3> = corners.iter().map(|p| self.local(*p)).collect();
        pts.iter()
            .all(|p| within((p.z - at).abs(), TOL))
            .then(|| Convex::hull(pts.iter().map(|p| p.xy())))
    }

    /// The host's bodies' shell cells. Neighbours fused with the host count: a hole they still fill is no hole.
    fn shell(&self) -> impl Iterator<Item = (&CellRow, &Cell3)> {
        self.bodies.iter().flat_map(|i| {
            let rows = self.ix.bundle.bodies.get(*i).map_or(&[][..], |b| &b.shell);
            let geo = self.ix.bodies.get(*i).map_or(&[][..], |b| &b.shell);
            rows.iter().zip(geo)
        })
    }

    fn cells(&self) -> impl Iterator<Item = (&CellRow, &Cell3)> {
        self.bodies.iter().flat_map(|i| {
            let rows = self.ix.bundle.bodies.get(*i).map_or(&[][..], |b| &b.cells);
            let geo = self.ix.bodies.get(*i).map_or(&[][..], |b| &b.cells);
            rows.iter().zip(geo)
        })
    }

    fn removed(&self) -> impl Iterator<Item = (&CellRow, &Cell3)> {
        let geo = self.ix.removed.get(self.index).map_or(&[][..], |v| v);
        self.claim.removed.iter().zip(geo)
    }

    /// The pieces of the host's built skin on the plane `z = at`.
    fn skin_on(&self, at: f64, up: f64) -> Vec<Convex> {
        let mut out = Vec::new();
        for b in self
            .bodies
            .iter()
            .filter_map(|i| self.ix.bundle.bodies.get(*i))
        {
            for s in &b.skin {
                if (s.normal - self.frame.z * up).length() > 1.0e-6 {
                    continue;
                }
                let corners: Vec<V3> = s
                    .ring
                    .iter()
                    .filter_map(|i| b.skin_verts.get(*i as usize))
                    .map(|v| v.to_v3())
                    .collect();
                out.extend(self.shadow(&corners, at));
            }
        }
        out
    }

    /// The first final cell of the host that reaches into the void between its two planes.
    fn standing(&self) -> Option<&CellRow> {
        self.cells()
            .find(|(row, cell)| {
                let part = slice(row, cell, |p| self.local(p), self.back + TOL, -TOL);
                self.void.iter().any(|v| !v.apart(&part, T_IN))
            })
            .map(|(row, _)| row)
    }

    /// Clause 4: every cell of the guest between two depths lies inside the void's profile.
    fn guest_inside(&self, from: f64) -> Result<usize, Fail> {
        let guest = self.ix.cells_of(self.claim.claimant);
        for (at, row, cell) in &guest {
            let part = slice(row, cell, |p| self.local(p), from + TOL, -TOL);
            let inside = |v: &Convex| part.corners().iter().all(|p| v.contains(*p, T_IN));
            if !part.is_flat() && !self.void.iter().any(inside) && !part.is_covered(&self.void) {
                return Err(no(format!(
                    "the {} of {} reaches outside its void within the depth of the host ({at:?})",
                    row.role,
                    self.ix.name(row.inst)
                )));
            }
        }
        Ok(guest.len())
    }

    /// The two depths between which a region lies: it must be a prism square to the face.
    fn depths(&self) -> Result<(f64, f64), Fail> {
        let z = self.frame.z;
        let mut out: Option<(f64, f64)> = None;
        for piece in &self.claim.region {
            let (mut low, mut high) = (f64::NEG_INFINITY, f64::INFINITY);
            for p in piece {
                let off = p.distance(self.frame.origin);
                if (p.n - z).length() <= 1.0e-6 {
                    high = high.min(-off);
                } else if (p.n + z).length() <= 1.0e-6 {
                    low = low.max(off);
                } else if p.n.dot(z).abs() > 1.0e-6 {
                    return Err(no("the void is not a prism square to the face".into()));
                }
            }
            match out {
                Some((l, h)) if (l - low).abs() > TOL || (h - high).abs() > TOL => {
                    return Err(no("the pieces of the void are not equally deep".into()));
                }
                Some(_) => {}
                None => out = Some((low, high)),
            }
        }
        match out {
            Some((l, h)) if l.is_finite() && h.is_finite() => Ok((l, h)),
            _ => Err(no("the void is not bounded in depth".into())),
        }
    }
}

/// Which of the four margins of a class a side of the void has: left, right, bottom, top (2.3).
fn margin(margins: [f64; 4], s: &Side) -> f64 {
    let [left, right, bottom, top] = margins;
    if s.n.x.abs() >= s.n.y.abs() {
        if s.n.x < 0.0 {
            left
        } else {
            right
        }
    } else if s.n.y < 0.0 {
        bottom
    } else {
        top
    }
}

/// H1 for one claim that names a face.
pub fn hosted(ix: &Index, index: usize, claim: &ClaimRow, face: &FaceRow) -> Result<String, Fail> {
    covers_are_true(ix, ObligationClass::H1, &[claim.claimant, claim.target])?;
    let bodies = ix.bodies_of(claim.target);
    if !ix.bodies_of(face.owner).iter().any(|b| bodies.contains(b)) {
        return Err(no(format!(
            "the void is cut in {} and placed in a face of {}",
            ix.name(claim.target),
            ix.name(face.owner)
        )));
    }
    let void: Vec<Convex> = profile(claim, face)?;
    if void.is_empty() || void.iter().any(Convex::is_flat) {
        return Err(no("the void has no area on the face".into()));
    }
    let mut host = Host {
        ix,
        claim,
        index,
        frame: face.frame,
        bodies,
        void,
        back: 0.0,
    };
    let (low, high) = host.depths()?;
    if high.abs() > TOL {
        return Err(no(format!(
            "the void starts {} from the face it is placed in",
            mm(high.abs())
        )));
    }
    host.back = low;
    let margins = ix
        .class_spec(claim.claimant)
        .map_or([0.0; 4], |c| c.margins.map(|m| m.metres()));
    match &face.host {
        HostForm::None => Err(no(format!(
            "{} of {} is not a face that hosts",
            face.name,
            ix.name(face.owner)
        ))),
        HostForm::Slab { thickness } => in_slab(&host, *thickness, margins),
        HostForm::Sloped { thickness, .. } => {
            let ring = margins.map(|m| m.max(SLOPE_RING));
            let ok = in_slab(&host, *thickness, ring)?;
            shaft_is_clear(&host, *thickness)?;
            Ok(ok)
        }
        HostForm::Framed {
            bays,
            depth,
            mullion,
        } => in_frame(&host, bays, *depth, *mullion),
    }
}

/// The slab form, which the sloped form shares: clauses 1 to 4.
fn in_slab(host: &Host, thickness: f64, margins: [f64; 4]) -> Result<String, Fail> {
    let ix = host.ix;
    let target = ix.name(host.claim.target);
    // Clause 1: between the face and the back of the host, or for a niche its own back.
    let through = host.claim.role != VoidRole::Niche;
    let right = if through {
        (host.back + thickness).abs() <= TOL
    } else {
        host.back < -TOL && host.back > -thickness + TOL
    };
    if !right {
        return Err(no(format!(
            "the void is {} deep in a host {} thick",
            mm(-host.back),
            mm(thickness)
        )));
    }
    let mut planes = vec![("the face", 0.0, 1.0)];
    if through {
        planes.push(("the back", host.back, -1.0));
    }
    // A guest that reaches below its host goes on through what the host stands on, as a claim of its own there. What is
    // owed of this host then ends where the host does.
    let goes_on = ix
        .bundle
        .claims
        .iter()
        .any(|c| c.claimant == host.claim.claimant && c.role == VoidRole::Support);
    for (name, at, up) in planes {
        let shell = host.faces_on(host.shell(), at, up);
        if shell.is_empty() {
            return Err(no(format!(
                "{target} has no material on the plane stated as {name} of the host"
            )));
        }
        // Clause 2: wherever the host had material, this claim took it.
        let gone = host.faces_on(host.removed(), at, up);
        for part in host
            .void
            .iter()
            .flat_map(|v| shell.iter().map(|s| v.intersect(s)))
        {
            if !part.is_covered(&gone) {
                return Err(no(format!(
                    "the hole is not whole on {name} of {target}: {:.1} cm² of the void is not removed by this claim",
                    uncovered(&part, &gone) * 1.0e4
                )));
            }
        }
        // Clause 3: the ring round the void is built host.
        let base = if goes_on {
            shell
                .iter()
                .map(|s| s.extent(V2::new(0.0, 1.0)).0)
                .fold(f64::INFINITY, f64::min)
        } else {
            f64::NEG_INFINITY
        };
        let skin = host.skin_on(at, up);
        for v in &host.void {
            let grown = v.offset(|s| margin(margins, s));
            let grown = if base.is_finite() {
                grown.clip(V2::new(0.0, -1.0), -base)
            } else {
                grown
            };
            let mut ring = vec![grown.clone()];
            for hole in &host.void {
                ring = ring.iter().flat_map(|p| p.minus(hole)).collect();
            }
            let open: f64 = ring.iter().map(|p| uncovered(p, &skin)).sum();
            if !within(open, grown.perimeter() * T_IN) {
                return Err(no(format!(
                    "{target} does not surround the void on {name}: {:.1} cm² of the margin round it is not its built surface",
                    open * 1.0e4
                )));
            }
        }
    }
    if let Some(row) = host.standing() {
        return Err(no(format!(
            "a cell of {} still stands in the void",
            ix.name(row.inst)
        )));
    }
    host.guest_inside(-thickness)?;
    Ok(format!("whole and surrounded in {target}"))
}

/// The sloped form's last clause: the shaft carried on 100 mm below the underside, 100 mm wider all round, meets nothing
/// but the guest, so that it never lands on a wall head.
fn shaft_is_clear(host: &Host, thickness: f64) -> Result<(), Fail> {
    let ix = host.ix;
    let shaft: Vec<Convex> = host.void.iter().map(|v| v.offset(|_| SLOPE_RING)).collect();
    for (body, geometry) in ix.bundle.bodies.iter().zip(&ix.bodies) {
        for (row, cell) in body.cells.iter().zip(&geometry.cells) {
            if ix.is_within(row.inst, host.claim.claimant) {
                continue;
            }
            let part = slice(
                row,
                cell,
                |p| host.local(p),
                -thickness - SLOPE_RING,
                -thickness - TOL,
            );
            if shaft.iter().any(|s| !s.apart(&part, T_IN)) {
                return Err(no(format!(
                    "the shaft, carried on 100 mm below the roof, meets {}",
                    ix.name(row.inst)
                )));
            }
        }
    }
    Ok(())
}

/// The framed form: a guest of a glazing run takes whole bays between two mullions.
fn in_frame(host: &Host, bays: &[f64], depth: f64, mullion: f64) -> Result<String, Fail> {
    let ix = host.ix;
    let target = ix.name(host.claim.target);
    if (host.back + depth).abs() > TOL {
        return Err(no(format!(
            "the void is {} deep and the members are {}",
            mm(-host.back),
            mm(depth)
        )));
    }
    let corners: Vec<V2> = host
        .void
        .iter()
        .flat_map(|v| v.corners().iter().copied())
        .collect();
    let (x0, x1) = extent(V2::new(1.0, 0.0), &corners);
    let (y0, y1) = extent(V2::new(0.0, 1.0), &corners);
    // Clause 1. A void that stopped short of a mullion would leave the end of a pane or rail standing free, so it runs
    // from face to face (4.4).
    let half = 0.5 * mullion;
    let line = |x: f64| bays.iter().copied().find(|b| (b - x).abs() <= TOL);
    let (Some(left), Some(right)) = (line(x0 - half), line(x1 + half)) else {
        return Err(no(format!(
            "the void does not run from mullion to mullion of {target}: {x0:.3} m to {x1:.3} m along the run"
        )));
    };
    let whole = Convex::rect(x0, x1, y0, y1);
    if !whole.is_covered(&host.void) {
        return Err(no("the void is not a rectangle".into()));
    }
    // Clause 2: the bay is emptied, and nothing outside it is.
    if let Some(row) = host.standing() {
        return Err(no(format!(
            "the {} of {} still stands in the bay",
            row.role,
            ix.name(row.inst)
        )));
    }
    for (row, cell) in host.removed() {
        let shadow = Convex::hull(cell.pts.iter().map(|p| host.local(*p).xy()));
        if !shadow.corners().iter().all(|p| whole.contains(*p, T_IN)) {
            return Err(no(format!(
                "the claim took a {} from outside the bay",
                row.role
            )));
        }
    }
    // Clause 3: the surround is intact. Below the foot of the run there is no mullion to ask for (a door that goes on
    // through the sill wall).
    let foot = host
        .shell()
        .flat_map(|(_, c)| &c.pts)
        .map(|p| host.local(*p).y)
        .fold(f64::INFINITY, f64::min);
    let shadows = |role: &str| -> Vec<Convex> {
        host.cells()
            .filter(|(row, _)| &*row.role == role)
            .map(|(row, cell)| slice(row, cell, |p| host.local(p), host.back + TOL, -TOL))
            .collect()
    };
    let mullions = shadows("mullion");
    for b in [left, right] {
        let post = Convex::rect(b - half, b + half, y0.max(foot), y1);
        if !post.is_covered(&mullions) {
            return Err(no(format!(
                "no mullion stands beside the void on the bay line at {b:.3} m over its whole height"
            )));
        }
    }
    if !Convex::rect(x0, x1, y1, y1 + RAIL_STRIP).is_covered(&shadows("rail")) {
        return Err(no("no rail crosses the bay above the void".into()));
    }
    // Clause 4.
    host.guest_inside(-depth)?;
    Ok(format!("framed by the mullions and a rail of {target}"))
}
