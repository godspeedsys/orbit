//! Work package: Roof. Implements a roof part: its planes, underside and top (6.1).
//!
//! Everything here is plan geometry and plane arithmetic. A part's planes are never stored: they follow from its edges
//! and thickness, so there is one statement of where the roof is.

use super::plan2::{clip, contains, ring_pairs, signed_area, Line};
use super::text::METRIC;
use crate::ids::InstId;
use crate::kinds::{Catalog, EdgeKind, RoofEdge, RoofPart};
use crate::num::{Frame, Plane, FP_BOUND, T_IN, T_ON, V2, V3};
use crate::units::UnitPolicy;

/// Adds what this file defines to the catalogue (15.2). A part is not a kind, so there is nothing to add.
pub fn register(cat: &mut Catalog) {}

/// Why a roof cannot be laid out. The layout turns it into a `Diag` of the roof instance.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[error("{code}: {message}")]
pub struct RoofError {
    /// one of `diag::codes`
    pub code: &'static str,
    pub message: String,
    /// the outline edges at fault, by index
    pub edges: Vec<usize>,
    /// the piece at fault, when it is not an edge
    pub piece: Vec<V2>,
    /// what would fit instead
    pub remedies: Vec<Remedy>,
    /// what the lengths in the remedies are told in
    pub units: Box<UnitPolicy>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Remedy {
    /// `shape: hip`
    Hip,
    /// this `ridge_dir`
    RidgeDir(V2),
    /// one `roof` per part, each with its own outline (6.3)
    ExplicitParts,
    /// drop `joins`: the roof stops against the host's wall (6.3)
    DropJoins,
    /// make it the main part, which the other one joins
    MainPart,
    /// make it a `dormer` (6.7)
    Dormer,
    /// raise the eaves to this elevation
    RaisePlate(f64),
    /// lower the roof or its eaves
    LowerPlate,
    LowerPitch,
}

impl RoofError {
    pub(super) fn new(code: &'static str, message: impl Into<String>) -> RoofError {
        RoofError {
            code,
            message: message.into(),
            edges: Vec::new(),
            piece: Vec::new(),
            remedies: Vec::new(),
            units: Box::new(METRIC),
        }
    }

    pub(super) fn told_in(mut self, units: &UnitPolicy) -> RoofError {
        *self.units = *units;
        self
    }

    pub(super) fn at(mut self, edges: impl IntoIterator<Item = usize>) -> RoofError {
        self.edges.extend(edges);
        self
    }

    pub(super) fn offering(mut self, remedies: impl IntoIterator<Item = Remedy>) -> RoofError {
        self.remedies.extend(remedies);
        self
    }
}

/// The factor from a thickness square to the slope to one on the vertical: √(1 + s²).
pub fn steepness(pitch: f64) -> f64 {
    (1.0 + pitch * pitch).sqrt()
}

/// One plane of a part, seen twice: as its underside and, `rise` higher, as its top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slope {
    /// the edge it rises from, as an index into `RoofPart::edges`; None for the one level plane of a flat roof
    pub edge: Option<usize>,
    /// the second pitch of a gambrel or mansard edge
    pub upper: bool,
    pub pitch: f64,
    /// the vertical thickness, `T·√(1 + s²)`
    pub rise: f64,
    /// a plan point where the underside is at `z`
    at: V2,
    /// unit, up the slope
    inward: V2,
    z: f64,
}

impl Slope {
    pub fn under(&self, q: V2) -> f64 {
        self.z + self.pitch * self.inward.dot(q - self.at)
    }

    pub fn top(&self, q: V2) -> f64 {
        self.under(q) + self.rise
    }

    /// The rise per unit of plan distance, as a plan vector up the slope.
    pub fn gradient(&self) -> V2 {
        self.inward * self.pitch
    }

    fn normal(&self) -> V3 {
        let k = steepness(self.pitch);
        (self.inward * (-self.pitch / k)).with_z(1.0 / k)
    }

    /// The plane of the underside, its normal up.
    pub fn under_plane(&self) -> Plane {
        Plane::through(self.at.with_z(self.z), self.normal())
    }

    /// The plane of the top surface, its normal up.
    pub fn top_plane(&self) -> Plane {
        Plane::through(self.at.with_z(self.z + self.rise), self.normal())
    }
}

/// The planes of a part. The underside and the top are the lowest of them at each plan point (6.1), wherever it is: over
/// a room, over a wall or out in the overhang.
#[derive(Clone, Debug, PartialEq)]
pub struct Surfaces {
    pub slopes: Vec<Slope>,
}

impl Surfaces {
    /// `u(x, y)`: the underside.
    pub fn under(&self, q: V2) -> f64 {
        lowest(self.slopes.iter().map(|s| s.under(q)))
    }

    /// `t(x, y)`: the top surface.
    pub fn top(&self, q: V2) -> f64 {
        lowest(self.slopes.iter().map(|s| s.top(q)))
    }

    /// The parts of a convex plan polygon over which each slope is the underside, by index into `slopes`.
    pub fn under_regions(&self, poly: &[V2]) -> Vec<(usize, Vec<V2>)> {
        self.regions(poly, Slope::under)
    }

    /// The parts of a convex plan polygon over which each slope is the top surface, by index into `slopes`.
    pub fn top_regions(&self, poly: &[V2]) -> Vec<(usize, Vec<V2>)> {
        self.regions(poly, Slope::top)
    }

    fn regions(&self, poly: &[V2], z: impl Fn(&Slope, V2) -> f64) -> Vec<(usize, Vec<V2>)> {
        // Of equal planes the first has the region. Equal but for rounding: two stretches of one wall line give planes that
        // differ in the last bits, and each would take the region from the other.
        let mut first: Vec<(usize, &Slope)> = Vec::new();
        for (i, s) in self.slopes.iter().enumerate() {
            let same = |o: &Slope| poly.iter().all(|q| (z(o, *q) - z(s, *q)).abs() <= FP_BOUND);
            if !first.iter().any(|(_, o)| same(o)) {
                first.push((i, s));
            }
        }
        first
            .iter()
            .map(|(i, s)| {
                let others = first.iter().filter(|(j, _)| j != i);
                let piece = others.fold(poly.to_vec(), |p, (_, o)| clip(&p, |q| z(o, q) - z(s, q)));
                (*i, piece)
            })
            .filter(|(_, piece)| !piece.is_empty())
            .collect()
    }
}

fn lowest(heights: impl Iterator<Item = f64>) -> f64 {
    heights.fold(f64::INFINITY, f64::min)
}

impl RoofEdge {
    /// Whether the roof rises from this edge's line. An `open` edge has the plane it was given (6.1), or none, which is
    /// written as a pitch of zero: no plane-bearing edge is level.
    pub fn bears_plane(&self) -> bool {
        match self.kind {
            EdgeKind::Eave => true,
            EdgeKind::Open => self.pitch > 0.0,
            EdgeKind::Gable | EdgeKind::High | EdgeKind::Abut => false,
        }
    }

    /// Whether the edge lies on the outline and the roof may run past it.
    fn overhangs(&self) -> bool {
        matches!(self.kind, EdgeKind::Eave | EdgeKind::Gable | EdgeKind::High)
    }

    /// The overhang that sizes a corner piece at an end of this edge. An `open` edge keeps the overhang of the outline
    /// edge whose line it is on, for the corner where that line reaches the outline (6.5).
    fn corner_overhang(&self) -> f64 {
        if self.kind == EdgeKind::Abut {
            0.0
        } else {
            self.overhang.max(0.0)
        }
    }
}

impl RoofPart {
    /// A part from its edges, in counter-clockwise order, each starting where the one before it ends. The footprint is
    /// convex, or any simple polygon when at most one edge line bears a plane (6.3). The run-out strips are left to the
    /// assembly, which knows the other parts (6.5).
    pub fn from_edges(roof: InstId, edges: Vec<RoofEdge>, thickness: f64) -> RoofPart {
        let (mut part, at_open) = RoofPart::with_open_corners(roof, edges, thickness);
        part.ring.extend(at_open);
        part
    }

    /// The same, with the corner pieces at the ends of `open` edges apart from the ring.
    pub(super) fn with_open_corners(
        roof: InstId,
        edges: Vec<RoofEdge>,
        thickness: f64,
    ) -> (RoofPart, Vec<Vec<V2>>) {
        let (footprint, (ring, at_open)) = {
            let stretches = stretches(&edges);
            (corners(&stretches), ring(&stretches))
        };
        let part = RoofPart {
            roof,
            footprint,
            ring,
            runout: Vec::new(),
            edges,
            thickness,
        };
        (part, at_open)
    }

    /// The planes of the part. A part without any is flat: `u = p`, `t = p + T` (6.2), with `p` the lowest plate.
    pub fn surfaces(&self) -> Surfaces {
        let mut slopes = Vec::new();
        for (i, line, e) in self.plane_lines() {
            let mut slope = |upper, pitch: f64, at| {
                slopes.push(Slope {
                    edge: Some(i),
                    upper,
                    pitch,
                    rise: self.thickness * steepness(pitch),
                    at: line.p + line.d.perp() * at,
                    inward: line.d.perp(),
                    z: e.plate + e.pitch * at,
                })
            };
            slope(false, e.pitch, 0.0);
            if let Some((pitch, takes_over)) = e.upper {
                slope(true, pitch, takes_over);
            }
        }
        if slopes.is_empty() {
            let plates = |abut| {
                lowest(
                    self.edges
                        .iter()
                        .filter(|e| abut || e.kind != EdgeKind::Abut)
                        .map(|e| e.plate),
                )
            };
            let own = plates(false);
            slopes.push(Slope {
                edge: None,
                upper: false,
                pitch: 0.0,
                rise: self.thickness,
                at: V2::ZERO,
                inward: V2::ZERO,
                z: if own.is_finite() { own } else { plates(true) },
            });
        }
        Surfaces { slopes }
    }

    /// One entry per line that bears a plane. Several edges may lie on one line (a side of a piece that is partly on the
    /// outline and partly open): they share the plane, which is taken from the longest of them.
    fn plane_lines(&self) -> Vec<(usize, Line, &RoofEdge)> {
        let mut out: Vec<(usize, Line, &RoofEdge)> = Vec::new();
        for (i, e) in self.edges.iter().enumerate() {
            let Some(line) = Line::through(e.a, e.b).filter(|_| e.bears_plane()) else {
                continue;
            };
            let twin = out.iter_mut().find(|(_, l, o)| {
                let on =
                    |l: &Line, e: &RoofEdge| l.dist(e.a).abs() <= T_ON && l.dist(e.b).abs() <= T_ON;
                l.d.dot(line.d) > 0.0
                    && (on(l, e) || on(&line, o))
                    && (o.plate, o.pitch, o.upper) == (e.plate, e.pitch, e.upper)
            });
            match twin {
                Some(t) if (t.2.b - t.2.a).length() < (e.b - e.a).length() => *t = (i, line, e),
                Some(_) => {}
                None => out.push((i, line, e)),
            }
        }
        out
    }

    /// The convex pieces of the extended footprint that lie outside the footprint: overhang and run-out strips.
    pub fn beyond(&self) -> impl Iterator<Item = &Vec<V2>> {
        self.ring.iter().chain(&self.runout)
    }

    /// Whether the plan point is in the extended footprint `F⁺`, by the tolerant test of 5.2.
    pub fn covers(&self, q: V2) -> bool {
        contains(&self.footprint, q) || self.beyond().any(|p| contains(p, q))
    }

    /// The part as it stands under `frame`, its own frame: plan positions are carried into the world, elevations are
    /// absolute already and stay. A reflection turns the winding round, so that every polygon stays counter-clockwise.
    pub fn placed(&self, frame: &Frame) -> RoofPart {
        let mirrored = frame.x.xy().cross(frame.y.xy()) < 0.0;
        let to = |q: V2| frame.point(q.with_z(0.0)).xy();
        let poly = |p: &Vec<V2>| {
            let mut out: Vec<V2> = p.iter().map(|q| to(*q)).collect();
            if mirrored {
                out.reverse();
            }
            out
        };
        let mut edges: Vec<RoofEdge> = self
            .edges
            .iter()
            .map(|e| {
                let (a, b) = (to(e.a), to(e.b));
                let mut e = e.clone();
                (e.a, e.b) = if mirrored { (b, a) } else { (a, b) };
                if mirrored {
                    let len = (b - a).length();
                    for (from, until, _) in &mut e.over {
                        (*from, *until) = (len - *until, len - *from);
                    }
                    e.over.reverse();
                }
                e
            })
            .collect();
        if mirrored {
            edges.reverse();
        }
        let mut footprint = poly(&self.footprint);
        if mirrored && !footprint.is_empty() {
            // It starts at the same corner still.
            footprint.rotate_right(1);
        }
        RoofPart {
            roof: self.roof,
            footprint,
            ring: self.ring.iter().map(poly).collect(),
            runout: self.runout.iter().map(poly).collect(),
            edges,
            thickness: self.thickness,
        }
    }
}

/// The interval the roof made of these parts occupies over a plan point: the highest underside and the highest top of the
/// parts whose extended footprint holds the point (6.5). None where there is no roof.
pub fn shell_at(parts: &[RoofPart], q: V2) -> Option<(f64, f64)> {
    parts
        .iter()
        .filter(|p| p.covers(q))
        .map(|p| {
            let s = p.surfaces();
            (s.under(q), s.top(q))
        })
        .reduce(|a, b| (a.0.max(b.0), a.1.max(b.1)))
}

/// One edge with the straight side of the part it is a stretch of.
struct Stretch<'e> {
    edge: &'e RoofEdge,
    /// which side, counted from an arbitrary one
    side: usize,
    /// the line of the longest edge on the side: the direction of a short one is less certain
    line: Line,
}

/// Divides the edges among the straight sides of the part. Consecutive edges are one side while every point between them is
/// within `T_ON` of the line from its start to its end. To compare neighbours only would not do: between two long edges at
/// a small angle there may be one so short that it is in line with either.
fn stretches(edges: &[RoofEdge]) -> Vec<Stretch<'_>> {
    let lines: Vec<Option<Line>> = edges.iter().map(|e| Line::through(e.a, e.b)).collect();
    let turn = |(l, m): (&Option<Line>, &Option<Line>)| match (l, m) {
        (Some(l), Some(m)) => l.d.dot(m.d),
        _ => 1.0,
    };
    // Begin at the sharpest corner, which is one by any measure.
    let first = ring_pairs(&lines)
        .map(turn)
        .enumerate()
        .reduce(|p, q| if q.1 < p.1 - 1e-9 { q } else { p })
        .map_or(0, |(i, _)| i + 1);
    let n = edges.len().max(1);
    let mut sides: Vec<Vec<usize>> = Vec::new();
    let at = |i: usize| edges.get(i).map(|e| (e.a, e.b)).unwrap_or_default();
    for i in (first..first + edges.len()).map(|i| i % n) {
        let goes_on = sides.last().is_some_and(|s| {
            let start = s.first().map_or(V2::ZERO, |j| at(*j).0);
            Line::through(start, at(i).1).is_some_and(|l| {
                let between = s.iter().skip(1).chain([&i]).map(|j| at(*j).0);
                let mut before = 0.0;
                between.chain([at(i).1]).all(|q| {
                    let forward = l.along(q) >= before - T_ON;
                    before = l.along(q);
                    forward && l.dist(q).abs() <= T_ON
                })
            })
        });
        match sides.last_mut().filter(|_| goes_on) {
            Some(s) => s.push(i),
            None => sides.push(vec![i]),
        }
    }
    let mut out: Vec<(usize, Stretch)> = Vec::with_capacity(edges.len());
    for (side, members) in sides.iter().enumerate() {
        let length = |i: &usize| (at(*i).1 - at(*i).0).length();
        let longest = members
            .iter()
            .copied()
            .reduce(|i, j| if length(&j) > length(&i) { j } else { i });
        let line = longest.and_then(|i| lines.get(i).copied().flatten());
        for i in members {
            if let (Some(edge), Some(line)) = (edges.get(*i), line) {
                out.push((*i, Stretch { edge, side, line }));
            }
        }
    }
    out.sort_by_key(|s| s.0);
    out.into_iter().map(|s| s.1).collect()
}

/// The footprint: the starts of the edges, less those in the middle of a straight side.
fn corners(stretches: &[Stretch]) -> Vec<V2> {
    let before = stretches
        .iter()
        .cycle()
        .skip(stretches.len().saturating_sub(1));
    stretches
        .iter()
        .zip(before)
        .filter(|(s, prev)| s.side != prev.side)
        .map(|(s, _)| s.edge.a)
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Turn {
    Left,
    Straight,
    Right,
}

fn turn(e: &Stretch, f: &Stretch) -> Turn {
    if e.side == f.side {
        Turn::Straight
    } else if e.line.d.cross(f.line.d) >= 0.0 {
        Turn::Left
    } else {
        Turn::Right
    }
}

/// The ring of 6.1: a square-ended strip on every edge that overhangs, and at every convex corner on the outline the
/// piece between two strip ends. Second, the corner pieces at an end of an `open` edge. They are there to cover the strips
/// of the part beyond that edge (6.5), and only an assembly knows how far those go.
fn ring(stretches: &[Stretch]) -> (Vec<Vec<V2>>, Vec<Vec<V2>>) {
    let (mut out, mut at_open) = (Vec::new(), Vec::new());
    let before = stretches
        .iter()
        .cycle()
        .skip(stretches.len().saturating_sub(1));
    for ((s, next), prev) in ring_pairs(stretches).zip(before) {
        if s.edge.overhangs() && s.edge.overhang > 0.0 {
            out.extend(strip(prev, s, next));
        }
        if [s, next].iter().any(|s| s.edge.kind == EdgeKind::Open) {
            at_open.extend(corner(s, next));
        } else {
            out.extend(corner(s, next));
        }
    }
    (out, at_open)
}

fn strip(prev: &Stretch, s: &Stretch, next: &Stretch) -> Option<Vec<V2>> {
    let e = s.edge;
    let out = s.line.right() * e.overhang;
    let mut poly = vec![e.a, e.a + out, e.b + out, e.b];
    // The roof stops in the plane of a face it abuts, and so does the strip beside it when the corner is not square.
    for (n, t) in [(prev, turn(prev, s)), (next, turn(s, next))] {
        if n.edge.kind == EdgeKind::Abut && t == Turn::Left {
            // Only an obtuse corner lets the strip past the face; on a square one there is nothing to cut.
            if poly.iter().any(|q| n.line.dist(*q) < -T_IN) {
                poly = clip(&poly, |q| n.line.dist(q));
            }
        }
    }
    (!poly.is_empty()).then_some(poly)
}

/// The points nearest to the corner `V`, that is between the outward normals of its two edges, within both overhangs:
/// `V`, `V + o_a·n_a`, where the offset lines meet, `V + o_b·n_b`. At an obtuse corner with very unequal overhangs the
/// offset lines meet behind the end of the deeper strip, and the piece is the triangle up to that end.
fn corner(s: &Stretch, t: &Stretch) -> Option<Vec<V2>> {
    let (e, f) = (s.edge, t.edge);
    let (oa, ob) = (e.corner_overhang(), f.corner_overhang());
    let on_outline = e.kind != EdgeKind::Open || f.kind != EdgeKind::Open;
    if !on_outline || turn(s, t) != Turn::Left || (oa <= 0.0 && ob <= 0.0) {
        return None;
    }
    let v = f.a;
    let through = |l: &Line| Line { p: v, d: l.d };
    let (la, lb) = (through(&s.line), through(&t.line));
    let (end_a, end_b) = (v + la.right() * oa, v + lb.right() * ob);
    let x = la.moved_right(oa).meet(&lb.moved_right(ob))?;
    let cos = la.d.dot(lb.d);
    let mut poly = vec![v];
    if la.d.dot(x - v) < -T_ON {
        poly.extend([v + la.right() * (ob / cos), end_b]);
    } else if lb.d.dot(x - v) > T_ON {
        poly.extend([end_a, v + lb.right() * (oa / cos)]);
    } else {
        poly.extend([end_a, x, end_b]);
    }
    // One overhang may be zero, and then two of the points are one.
    poly.dedup_by(|p, q| (*p - *q).length() <= T_ON);
    while poly.len() > 1 && poly.last().is_some_and(|q| (*q - v).length() <= T_ON) {
        poly.pop();
    }
    (poly.len() >= 3 && signed_area(&poly) > 0.0).then_some(poly)
}
