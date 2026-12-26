//! Work package: Roof. Where an opening may lie in a roof plane (6.8): the rule for a skylight, as plane geometry on the
//! trimmed surfaces, and the size of a face for positioning (6.9).

use super::assembly::{border, Border};
use super::dormer::trimmed_plane;
use super::layout::wall_line;
use super::part::{RoofError, Slope};
use super::plan2::{
    contains, covered, covered_outside, inside, ranges_inside, ring_pairs, subtract, union, Line,
};
use super::profile::Face;
use super::text::{say, say_to, METRIC};
use crate::diag::codes;
use crate::kinds::{Catalog, RoofFace, RoofLayout, RoofPart};
use crate::num::{T_IN, V2};
use crate::units::UnitPolicy;

/// Adds what this file defines to the catalogue (15.2). A skylight is a kind of another package; this is the rule its
/// placement has to pass.
pub fn register(cat: &mut Catalog) {}

/// How far inside the trimmed plane a skylight has to lie, on the top surface and on the underside (6.8).
pub const MARGIN: f64 = 0.1;

/// A rectangle in the frame of a roof face: `u` along the eave, `v` up the slope on the top surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceRect {
    pub u: f64,
    pub v: f64,
    /// along the eave
    pub width: f64,
    /// up the slope
    pub height: f64,
}

/// What else is in the roof, as convex plan polygons, and what the message is told in when a skylight comes too near to it.
#[derive(Clone, Debug, PartialEq)]
pub struct InTheWay {
    /// gone from the top surface: the plan of dormers and of other voids there
    pub top: Vec<Vec<V2>>,
    /// gone from the underside: other voids there, and the heads of the walls under it
    pub under: Vec<Vec<V2>>,
    /// the document's, for messages
    pub units: UnitPolicy,
}

impl Default for InTheWay {
    /// Nothing, in metres.
    fn default() -> InTheWay {
        InTheWay {
            top: Vec::new(),
            under: Vec::new(),
            units: METRIC,
        }
    }
}

/// The extent of a face for positioning: the length of the wall line under it, and the length of the slope from the wall
/// line to the upper boundary of the plane at the middle of that. A `v` in percent is of the second (6.8).
pub fn face_extent(layout: &RoofLayout, face: &RoofFace) -> Option<V2> {
    let (part, plane) = plane_of(layout, face)?;
    let along = Line {
        p: face.frame.origin.xy(),
        d: face.frame.x.xy(),
    };
    let walls = match face.edge {
        Some(e) => wall_line(&layout.parts, part.edges.get(e as usize)?),
        // A flat roof: as far as it goes along the first edge.
        None => part.edges.iter().collect(),
    };
    let length = walls.iter().map(|e| along.along(e.b)).fold(0.0, f64::max);
    let up = Line {
        p: along.p + along.d * (length / 2.0),
        d: along.d.perp(),
    };
    let region = trimmed_plane(&layout.parts, &plane, Face::Top);
    // The middle may run along the joint between two pieces of the region.
    let reach = union(
        region
            .iter()
            .flat_map(|p| {
                let mut on = ranges_inside(p, &up, T_IN);
                on.extend(ranges_inside(p, &up, -T_IN));
                on
            })
            .collect(),
    )
    .iter()
    .find(|r| r.1 > T_IN)?
    .1;
    Some(V2::new(length, reach / face.plane.n.z))
}

/// Checks the place of a skylight (6.8): the rectangle on the top surface, and its projection along the plane's normal on
/// the underside, `T·s` further up the slope, each at least [`MARGIN`] inside the roof plane as trimmed by the assembly and
/// by what is in the way. `E-SKYLIGHT-OFF-FACE` names what is nearest and by how much it is too near.
pub fn place_skylight(
    layout: &RoofLayout,
    face: &RoofFace,
    rect: &FaceRect,
    way: &InTheWay,
) -> Result<(), RoofError> {
    let Some((part, plane)) = plane_of(layout, face) else {
        return Err(RoofError::new(codes::E_INTERNAL, "a face of another roof"));
    };
    let numbers = [rect.u, rect.v, rect.width, rect.height];
    if !(numbers.iter().all(|x| x.is_finite()) && rect.width > 0.0 && rect.height > 0.0) {
        return Err(RoofError::new(
            codes::E_RANGE,
            "a skylight has a width along the eave and a height up the slope, both above zero",
        ));
    }
    let lag = part.thickness * plane.pitch;
    let checks = [
        (Face::Top, &way.top, 0.0, "on the top surface"),
        (Face::Under, &way.under, lag, "on the underside"),
    ];
    for (side, gone, shift, where_) in checks {
        let region = trimmed_plane(&layout.parts, &plane, side);
        let region = gone.iter().fold(region, |left, g| subtract(left, g));
        // In plan the slope is shorter by the cosine of its angle, on both surfaces alike.
        let frame = Slant {
            origin: face.frame.origin.xy(),
            along: face.frame.x.xy(),
            cos: face.plane.n.z,
        };
        let moved = FaceRect {
            v: rect.v + shift,
            ..*rect
        };
        let grown = frame.plan(&moved, MARGIN);
        if covered(&grown, &region) {
            continue;
        }
        let (short, at, out) = frame.nearest(&moved, &region);
        let what = match at {
            Some(q) if gone.iter().any(|g| inside(g, q + out * (4.0 * T_IN))) => Border::Taken,
            Some(q) => border(&layout.parts, side, &plane, q, out),
            None => Border::Edge,
        };
        let within = gone
            .iter()
            .find(|g| grown.iter().all(|q| contains(g, *q)))
            .map_or("not on the roof plane it is placed in", |_| {
                "where a wall, a dormer or another opening is"
            });
        let mut e = RoofError::new(
            codes::E_SKYLIGHT_OFF_FACE,
            if short.is_finite() {
                format!(
                    "the skylight is {} too near to {what} {where_}; it has to lie {} inside the roof plane there",
                    say(short, &way.units),
                    say_to(MARGIN, 1, &way.units)
                )
            } else {
                format!("the skylight is {within} {where_}")
            },
        );
        e.piece = grown;
        return Err(e);
    }
    Ok(())
}

pub(super) fn plane_of<'a>(
    layout: &'a RoofLayout,
    face: &RoofFace,
) -> Option<(&'a RoofPart, Slope)> {
    let part = layout.parts.get(face.part as usize)?;
    let slope = part
        .surfaces()
        .slopes
        .into_iter()
        .find(|s| s.top_plane() == face.plane)?;
    Some((part, slope))
}

/// The coordinates of a face, over the plan.
struct Slant {
    origin: V2,
    along: V2,
    cos: f64,
}

impl Slant {
    fn plan(&self, r: &FaceRect, grown: f64) -> Vec<V2> {
        let at = |u: f64, v: f64| self.origin + self.along * u + self.along.perp() * (v * self.cos);
        let (u0, u1) = (r.u - grown, r.u + r.width + grown);
        let (v0, v1) = (r.v - grown, r.v + r.height + grown);
        vec![at(u0, v0), at(u1, v0), at(u1, v1), at(u0, v1)]
    }

    /// The border of the region that comes nearest to a rectangle: by how much it is nearer than [`MARGIN`], measured in
    /// the plane along the sides of the rectangle; the point; and the direction out of the region there. A border that cuts
    /// the rectangle counts by how far it cuts in.
    fn nearest(&self, r: &FaceRect, region: &[Vec<V2>]) -> (f64, Option<V2>, V2) {
        let mut best = (f64::NEG_INFINITY, None, V2::ZERO);
        for poly in region {
            for (a, b) in ring_pairs(poly) {
                let Some(line) = Line::through(*a, *b) else {
                    continue;
                };
                for (from, to, shared) in covered_outside(*a, *b, region) {
                    if shared {
                        continue;
                    }
                    let (s, q) = self.gap(r, line.p + line.d * from, line.p + line.d * to);
                    if MARGIN - s > best.0 + T_IN {
                        best = (MARGIN - s, Some(q), line.right());
                    }
                }
            }
        }
        // Nothing near: the rectangle lies wholly beside the region.
        if best.0 <= 0.0 {
            best.0 = f64::INFINITY;
        }
        best
    }

    /// The least signed distance of a segment from the rectangle, in the maximum norm of the face, and where. It is the
    /// greatest of four affine functions along the segment, so its minimum is at an end or where two of them cross.
    fn gap(&self, r: &FaceRect, a: V2, b: V2) -> (f64, V2) {
        let sides = |q: V2| {
            let (u, v) = (
                self.along.dot(q - self.origin),
                self.along.cross(q - self.origin) / self.cos,
            );
            [r.u - u, u - r.u - r.width, r.v - v, v - r.v - r.height]
        };
        let (fa, fb) = (sides(a), sides(b));
        let mut at = vec![0.0, 1.0];
        for (i, (p0, p1)) in fa.iter().zip(&fb).enumerate() {
            for (q0, q1) in fa.iter().zip(&fb).skip(i + 1) {
                let (d0, d1) = (p0 - q0, p1 - q1);
                if (d0 > 0.0) != (d1 > 0.0) {
                    at.push(d0 / (d0 - d1));
                }
            }
        }
        at.into_iter()
            .map(|t| {
                let q = a + (b - a) * t;
                (sides(q).into_iter().fold(f64::NEG_INFINITY, f64::max), q)
            })
            .fold((f64::INFINITY, a), |m, x| if x.0 < m.0 { x } else { m })
    }
}
