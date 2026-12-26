//! Work package: foundation. Implements `Contact` (5.1) and `contact` (5.3).

use serde::{Deserialize, Serialize};

use crate::kernel::poly::{clip_ring, ring_area, ring_width};
use crate::kernel::tol::{CONTACT_LEAN, CONTACT_SKEW, FP_BOUND, RES, TOL, T_IN};
use crate::kernel::{Cell, CellFace};
use crate::num::{P3i, Plane, V3};

/// `plane` is the face plane of the first cell, its normal pointing into the second; `ring` runs counter-clockwise about
/// that normal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Contact {
    pub plane: Plane,
    pub ring: Vec<P3i>,
    pub area: f64,
}

/// "The polygon two cells share on a common plane, with its area." Section 5.3. Its vertices are within `TOL` of a face
/// plane of each cell and inside both face rings (5.2). Cells that meet along a strip no wider than `T_IN`, an edge or a
/// point share no polygon.
pub fn contact(a: &Cell, b: &Cell) -> Option<Contact> {
    if !a.aabb().grown(TOL).overlaps(&b.aabb()) {
        return None;
    }
    let mut best: Option<Contact> = None;
    for (fa, pa) in a.sides() {
        for (fb, pb) in b.sides() {
            let skew = pa.n.cross(pb.n).length();
            if pa.n.dot(pb.n) >= 0.0 || skew > CONTACT_LEAN {
                continue;
            }
            let found = shared(a, (fa, pa), b, (fb, pb), skew > CONTACT_SKEW);
            if found.as_ref().map_or(0.0, |c| c.area) > best.as_ref().map_or(0.0, |c| c.area) {
                best = found;
            }
        }
    }
    best
}

/// The part of face `fa` that lies on face `fb`; when it must be `whole`, only if that is all they have in common.
fn shared(
    a: &Cell,
    (fa, pa): (&CellFace, &Plane),
    b: &Cell,
    (fb, pb): (&CellFace, &Plane),
    whole: bool,
) -> Option<Contact> {
    // The lattice moves a vertex by less than one step more.
    let gap = TOL - RES - FP_BOUND;
    // Inside `fb` is inside the other planes of its cell. They are the primary data, and unlike the edges of the ring
    // they have a direction however short the edge is. The point is first moved onto the plane of `fb`.
    let within_fb = |mut ring: Vec<V3>| {
        for (_, side) in b.sides().filter(|(f, _)| f.plane != fb.plane) {
            ring = clip_ring(&ring, |p| side.distance(p - pb.n * pb.distance(p)));
        }
        ring
    };
    let ring: Vec<V3> = a.ring(fa).map(|v| v.to_v3()).collect();
    if whole {
        let far = |p: &V3| pb.distance(*p).abs() > TOL - FP_BOUND;
        if within_fb(ring.clone()).iter().any(far) {
            return None;
        }
    }
    let ring = clip_ring(&ring, |p| pb.distance(p) - gap);
    let ring = within_fb(clip_ring(&ring, |p| -pb.distance(p) - gap));
    if ring.len() < 3 || ring_width(&ring, pa.n) <= T_IN {
        return None;
    }
    let mut snapped: Vec<P3i> = ring.into_iter().map(P3i::snap).collect();
    snapped.dedup();
    if snapped.first() == snapped.last() {
        snapped.pop();
    }
    let area = ring_area(&snapped.iter().map(|v| v.to_v3()).collect::<Vec<_>>(), pa.n);
    (snapped.len() >= 3 && area > 0.0).then_some(Contact {
        plane: *pa,
        ring: snapped,
        area,
    })
}
