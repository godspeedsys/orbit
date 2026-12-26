//! Work package: Drawings. Author dimensions (13.7): `dimension from A to B` and `dimension through [a, b, c]`. "A dimension
//! stores anchor references; its value is recomputed, never typed."
//!
//! The engine resolves the anchors (`DrawDim`); this finds the feature of the final cells that each end stands on, which the
//! checker finds again (13.10), and measures between those. What the spec leaves open:
//!
//! - `aligned` is square to the first end that is an edge or a face, and else along the way from the first end to the last;
//!   on a plan, which is level, as far as that is level.
//! - `offset` counts from the end that is farthest out on the side of the line, so the line is clear of all of them.
//! - The ends of a `through` are taken in their order along the axis. Its overall is one tier beyond the chain.
//! - A plan with an extent of its own has the dimensions of its level that end inside it.

use std::collections::BTreeSet;

use orbit_base::bundle::{CellAddr, FaceAddr};
use orbit_base::draw::{Drawing, Feature, Prim2};
use orbit_base::units::{LengthFormat, UnitPolicy};

use crate::draw::dims::{close, printed, Segment, TIER_MM};
use crate::draw::source::{DimEnd, DimOn, DimSide, DrawDim, DrawModel, EndForm};
use crate::draw::view::{View, ViewDef, ViewKind};
use crate::ids::InstId;
use crate::kernel::poly::pairs;
use crate::num::{Plane, MIN_FEATURE, T_IN, V2, V3};

/// How far a direction may be off another: a component of unit vectors.
const SQUARE: f64 = 1.0e-6;

/// Where a dimension ends in the model.
#[derive(Clone, Debug)]
pub(crate) struct Stop {
    pub at: V3,
    pub feature: Feature,
    /// the instance of the cell it ends on
    pub on: Option<InstId>,
}

/// A dimension that a view shows: its stops in order along its axis, two of them at least.
#[derive(Clone, Debug)]
pub(crate) struct Run {
    pub inst: InstId,
    pub axis: V3,
    pub stops: Vec<Stop>,
    offset_mm: f64,
    side: DimSide,
}

/// The author's dimensions of a view, and those it should show and cannot: their ends are at one place along the axis, or
/// the axis runs into the view.
pub(crate) fn runs(model: &DrawModel, def: &ViewDef, view: &View) -> (Vec<Run>, Vec<InstId>) {
    let (mut out, mut undrawn) = (Vec::new(), Vec::new());
    for d in &model.dims {
        let is_here = match (d.on, &def.kind) {
            (DimOn::View(v), _) => v == def.inst,
            (DimOn::Level(l), ViewKind::Plan { level, .. }) => l == *level,
            _ => false,
        };
        if !is_here || model.is_hidden(d.inst) {
            continue;
        }
        let is_in = |e: &DimEnd| view.extent.holds(view.project(e.at));
        let is_in = d.ends.iter().all(is_in);
        if !is_in && def.extent.is_some() && matches!(d.on, DimOn::Level(_)) {
            continue;
        }
        match run(model, view, d).filter(|_| is_in) {
            Some(r) => out.push(r),
            None => undrawn.push(d.inst),
        }
    }
    (out, undrawn)
}

fn run(model: &DrawModel, view: &View, d: &DrawDim) -> Option<Run> {
    let mut axis = axis_of(view, d)?;
    let (first, last) = (d.ends.first()?, d.ends.last()?);
    if (last.at - first.at).dot(axis) < 0.0 {
        axis = -axis;
    }
    let mut stops: Vec<Stop> = d.ends.iter().map(|e| stop(model, view, e, axis)).collect();
    stops.sort_by(|a, b| a.at.dot(axis).total_cmp(&b.at.dot(axis)));
    stops.dedup_by(|b, a| (b.at - a.at).dot(axis) < MIN_FEATURE / 2.0);
    let is_finite = stops.iter().all(|s| s.at.dot(s.at).is_finite());
    (stops.len() > 1 && is_finite && d.offset_mm.is_finite()).then_some(Run {
        inst: d.inst,
        axis: axis + V3::ZERO,
        stops,
        offset_mm: d.offset_mm,
        side: d.side,
    })
}

/// The unit direction a dimension measures in. None when it has none, or none that lies in the view.
fn axis_of(view: &View, d: &DrawDim) -> Option<V3> {
    let toward = view.projection.x.cross(view.projection.y);
    let (first, last) = (d.ends.first()?, d.ends.last()?);
    let square = d.ends.iter().find_map(|e| match e.form {
        EndForm::Point => None,
        EndForm::Face(n) => Some(n),
        EndForm::Edge(along) => {
            let u = along.normalized()?;
            let to = if e == first { last } else { first };
            let across = (to.at - e.at) - u * (to.at - e.at).dot(u);
            Some(if across.length() > MIN_FEATURE {
                across
            } else {
                toward.cross(u)
            })
        }
    });
    let axis = match (d.axis, square) {
        (Some(u), _) | (None, Some(u)) => u.normalized()?,
        (None, None) => {
            let way = last.at - first.at;
            let way = match view.projection.cut {
                Some(p) if p.n == V3::Z => way - toward * way.dot(toward),
                _ => way,
            };
            way.normalized()?
        }
    };
    (axis.dot(toward).abs() <= SQUARE).then_some(axis)
}

/// "An anchor maps to a cell feature when a vertex or face lies within `T_IN` of it, and to `Nominal` otherwise" (13.10): a
/// face square to the axis first, because a length between faces carries no snap; a vertex; and, for an anchor that is an
/// edge or a face, whose middle may be in a doorway, a face of its owner in the same plane.
fn stop(model: &DrawModel, view: &View, end: &DimEnd, axis: V3) -> Stop {
    if let Some(feature) = &end.datum {
        return Stop {
            at: end.at,
            feature: feature.clone(),
            on: None,
        };
    }
    let mut face: Option<(f64, Stop)> = None;
    let mut vertex: Option<(f64, Stop)> = None;
    for (b, body) in model.bodies.iter().enumerate() {
        for (i, c) in body.cells.iter().enumerate() {
            if !view.shown.contains(&c.tag.inst) {
                continue;
            }
            let addr = CellAddr::Body(b as u32, i as u32);
            let on = Some(c.tag.inst);
            let is_own = || {
                end.form != EndForm::Point
                    && model.lineage(c.tag.inst).any(|(id, _)| id == end.owner)
            };
            for (k, (f, plane)) in c.sides().enumerate() {
                let is_square = plane.n.cross(axis).length() <= SQUARE;
                if !is_square || plane.distance(end.at).abs() > T_IN {
                    continue;
                }
                let ring: Vec<V3> = c.ring(f).map(|v| v.to_v3()).collect();
                let away = beyond(&ring, plane, end.at);
                if (away == 0.0 || is_own()) && face.as_ref().is_none_or(|(a, _)| away < *a) {
                    let at = end.at + axis * ((plane.d - plane.n.dot(end.at)) / plane.n.dot(axis));
                    let feature = Feature::Face(FaceAddr(addr, k as u16));
                    face = Some((away, Stop { at, feature, on }));
                }
            }
            for (k, v) in c.verts.iter().enumerate() {
                let away = (v.to_v3() - end.at).length();
                if away <= T_IN && vertex.as_ref().is_none_or(|(a, _)| away < *a) {
                    let feature = Feature::Vertex(addr, k as u16);
                    let at = v.to_v3();
                    vertex = Some((away, Stop { at, feature, on }));
                }
            }
        }
    }
    match (face, vertex) {
        (Some((_, s)), None) => s,
        (Some((away, s)), Some(_)) if away == 0.0 => s,
        (_, Some((_, s))) => s,
        (None, None) => Stop {
            at: end.at,
            feature: Feature::Nominal(end.at, end.owner),
            on: None,
        },
    }
}

/// How far a point in the plane of a convex ring is outside it; zero up to `T_IN`.
fn beyond(ring: &[V3], plane: &Plane, p: V3) -> f64 {
    let sides = pairs(ring).filter_map(|(a, b)| {
        let out = (b - a).normalized()?.cross(plane.n);
        Some(out.dot(p - a))
    });
    let most = sides.fold(0.0, f64::max);
    if most <= T_IN {
        0.0
    } else {
        most
    }
}

/// The runs as dimensions, to go after the primitives of a drawing.
pub(crate) fn draw(
    model: &DrawModel,
    view: &View,
    drawing: &Drawing,
    runs: &[Run],
    units: &UnitPolicy,
) -> Vec<Prim2> {
    let formats: Vec<LengthFormat> = [Some(units.primary), units.secondary]
        .into_iter()
        .flatten()
        .collect();
    let used = drawing.prims.iter().filter_map(|p| match p {
        Prim2::Dim { chain, .. } => chain.map(|c| c.0 + 1),
        _ => None,
    });
    let mut chain = used.max().unwrap_or(0);
    let mut out: Vec<Prim2> = Vec::new();
    for r in runs {
        let (Some(first), Some(last)) = (r.stops.first(), r.stops.last()) else {
            continue;
        };
        let p = &view.projection;
        // Positive to the left of the way from the first end to the last.
        let left = V2::new(r.axis.dot(p.x), r.axis.dot(p.y)).perp();
        let sign = match r.side {
            DimSide::Left => 1.0,
            DimSide::Right => -1.0,
        };
        let out_at = |s: &Stop| sign * left.dot(view.project(s.at));
        let edge = r.stops.iter().map(out_at).fold(f64::NEG_INFINITY, f64::max);
        let dim = |a: &Stop, b: &Stop, tier: f64, quanta: &[i64], chain| Prim2::Dim {
            a: view.project(a.at),
            b: view.project(b.at),
            ends: (a.feature.clone(), b.feature.clone()),
            axis: r.axis,
            line: sign * ((edge - out_at(a)) * 1000.0 * view.scale + r.offset_mm + tier),
            values: quanta
                .iter()
                .zip(&formats)
                .map(|(n, by)| printed(*n, by))
                .collect(),
            chain,
            src: r.inst,
        };
        let length = (last.at - first.at).dot(r.axis);
        let totals: Vec<i64> = formats.iter().map(|by| by.quanta(length)).collect();
        let is_chain = r.stops.len() > 2;
        let overall = (drawing.prims.len() + out.len()) as u32;
        let tier = if is_chain { TIER_MM } else { 0.0 };
        out.push(dim(first, last, tier, &totals, None));
        if !is_chain {
            continue;
        }
        let steps: Vec<(&Stop, &Stop)> = r.stops.iter().zip(r.stops.iter().skip(1)).collect();
        let segments: Vec<Segment> = steps
            .iter()
            .map(|(a, b)| Segment {
                metres: (b.at - a.at).dot(r.axis),
                opening: is_opening(model, r.axis, a.at, b.at),
            })
            .collect();
        let closed: Vec<Vec<i64>> = formats
            .iter()
            .zip(&totals)
            .map(|(by, total)| close(&segments, *total, by))
            .collect();
        for (i, (a, b)) in steps.into_iter().enumerate() {
            let quanta: Vec<i64> = closed.iter().filter_map(|c| c.get(i).copied()).collect();
            let place = Some((chain, i as u32, Some(overall)));
            out.push(dim(a, b, 0.0, &quanta, place));
        }
        chain += 1;
    }
    out
}

/// Whether a segment is from jamb to jamb of one opening.
fn is_opening(model: &DrawModel, axis: V3, a: V3, b: V3) -> bool {
    model.openings.iter().any(|o| {
        let along = o.frame.x.dot(axis);
        let (s, t) = (o.frame.origin, o.frame.origin + o.frame.x * o.width);
        let (s, t) = if along > 0.0 { (s, t) } else { (t, s) };
        let is_at = |p: V3, jamb: V3| {
            let off = (p - jamb).dot(o.frame.y);
            (p - jamb).dot(axis).abs() <= 2.0 * T_IN && off >= -T_IN && off <= o.depth + T_IN
        };
        along.abs() > 1.0 - SQUARE && is_at(a, s) && is_at(b, t)
    })
}

/// The instances that some author dimension ends on. "An author dimension locates like any other and silences"
/// `W-DIM-UNLOCATED` (13.7).
pub(crate) fn ended_on(runs: &[Run]) -> BTreeSet<InstId> {
    let stops = runs.iter().flat_map(|r| &r.stops);
    stops.filter_map(|s| s.on).collect()
}
