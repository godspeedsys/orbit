//! Work package: Roof. Implements the piece rule for non-convex outlines (6.3), and with it the way from an outline and a
//! shape to the parts of a roof.
//!
//! The rule is decided without measuring anything twice. The lines of the outline's edges cut the plan into convex
//! cells, and each cell knows on which side of every line it lies. Clipping to the inner side of a line, finding the
//! connected components, testing one for convexity and testing one for lying in another are then operations on sets of
//! cells, with no tolerance in them.
//!
//! The cells themselves are found with exact integer arithmetic ([`Lines`]). With rounding, or with a tolerance, two
//! neighbouring cells can disagree about a third line that passes close to the corner they share, and then the cells no
//! longer fit together: a wall a tenth of a millimetre out of line is enough. The only tolerance is the one of 6.3, that
//! edges within `T_ON` of one line are on it.

use std::collections::{BTreeMap, BTreeSet};

use super::part::{Remedy, RoofError};
use super::plan2::{ring_pairs, segments_touch, signed_area, Line};
use super::shapes::{
    auto_pitch, default_overhang, default_ridge_dir, edge_name, gable_kind, low_edge, no_eave,
    one_plane_kinds, plain_pitch, resolve_upper, OutlineEdge, Pitch, RoofShape, RoofSpec,
};
use super::text::{say_to, spot};
use crate::diag::codes;
use crate::ids::InstId;
use crate::kinds::{Catalog, EdgeKind, RoofEdge, RoofPart};
use crate::num::{Rect2, FP_BOUND, MIN_FEATURE, T_IN, T_ON, V2, WORLD_MAX};
use crate::units::UnitSystem;

/// Adds what this file defines to the catalogue (15.2). A piece is not a kind, so there is nothing to add.
pub fn register(cat: &mut Catalog) {}

/// More reflex vertices than this ask for explicit parts (6.3).
pub const MAX_REFLEX: usize = 8;

/// One part of a roof over an outline, in the roof's own frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub part: RoofPart,
    pub role: PieceRole,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PieceRole {
    /// complete as it is: the only part, or one of the overlapping pieces of a hip
    Whole,
    /// the main part of a gable or gambrel with wings
    Main,
    /// a wing that joins the main part. It stops at the main part's eave edge and is still to be extended (6.4) along its
    /// ridge, in the unit direction `into`. Its edge there is `open` and bears no plane.
    Wing { into: V2 },
}

/// The parts of the roof of one shape over one outline (6.2, 6.3). The outline is a normalised closed path (5.3) in the
/// roof's own frame: simple and counter-clockwise. The main part, where there is one, comes first; the order of the
/// others follows the outline's edges. Pieces are computed where the outline is given, so a house in a rotated group
/// decomposes as it does unrotated: `RoofPart::placed` carries the result into the world.
pub fn roof_parts(
    roof: InstId,
    outline: &[OutlineEdge],
    spec: &RoofSpec,
) -> Result<Vec<Piece>, RoofError> {
    check_outline(outline)?;
    check_spec(outline, spec)?;
    if spec.shape.is_one_plane() {
        return one_plane(roof, outline, spec);
    }
    let mut plan = Plan::new(roof, outline, spec, plain_pitch(spec)?);
    let reflex = plan.reflex_vertices();
    if reflex.len() > MAX_REFLEX {
        return Err(RoofError::new(
            codes::E_ROOF_COMPLEX,
            format!(
                "the outline has {} inside corners, and a roof is divided into parts by itself up to {MAX_REFLEX}",
                reflex.len()
            ),
        )
        .offering([Remedy::ExplicitParts]));
    }
    if !spec.shape.has_ridge_dir() {
        plan.lines_agree(|_| EdgeKind::Eave)?;
        let raw = plan.pieces(&reflex)?;
        plan.upper = resolve_upper(spec, plan.shortest_half_span(&raw))?;
        return raw
            .iter()
            .map(|r| plan.piece(r, |_| EdgeKind::Eave, PieceRole::Whole, None))
            .collect();
    }
    if reflex.is_empty() {
        let raw = plan.whole();
        let ridge = match plan.stated_ridge()? {
            Some(d) => d,
            None => default_ridge_dir(
                &raw.iter()
                    .map(|s| (plan.along(s).d, s.length()))
                    .collect::<Vec<_>>(),
            ),
        };
        plan.lines_agree(|d| gable_kind(d, ridge))?;
        plan.upper = resolve_upper(spec, plan.extent(&raw, ridge.perp()) / 2.0)?;
        let whole = plan.piece(
            &raw,
            |s| gable_kind(plan.along(s).d, ridge),
            PieceRole::Whole,
            Some(ridge),
        )?;
        return Ok(vec![whole]);
    }
    let raw = plan.pieces(&reflex)?;
    plan.gable_with_wings(raw)
}

// ---- What is refused before anything is computed ----

fn check_outline(outline: &[OutlineEdge]) -> Result<(), RoofError> {
    let refuse = |why: String, at: Vec<usize>| Err(RoofError::new(codes::E_PATH, why).at(at));
    if outline.len() < 3 {
        return refuse("a roof outline has at least three edges".into(), Vec::new());
    }
    let sides: Vec<(V2, V2)> = ring_pairs(outline).map(|(e, f)| (e.at, f.at)).collect();
    for (i, (a, b)) in sides.iter().enumerate() {
        // Written so that a NaN is refused.
        if !(a.x.abs() <= WORLD_MAX && a.y.abs() <= WORLD_MAX) {
            return refuse(
                format!(
                    "the outline leaves the world at the start of {}",
                    edge_name(outline, i)
                ),
                vec![i],
            );
        }
        if (*b - *a).length() < MIN_FEATURE {
            return refuse(
                format!(
                    "edge {} is shorter than a solid can show",
                    edge_name(outline, i)
                ),
                vec![i],
            );
        }
    }
    for (i, s) in sides.iter().enumerate() {
        for (j, t) in sides.iter().enumerate().skip(i + 1) {
            // Neighbours share a vertex; they may not fold back on each other.
            let shared = if j == i + 1 {
                Some((s.0, s.1, t.1))
            } else if i == 0 && j + 1 == sides.len() {
                Some((t.0, t.1, s.1))
            } else {
                None
            };
            let crossed = match shared {
                Some((a, v, b)) => {
                    let (p, q) = (v - a, b - v);
                    p.dot(q) < 0.0 && p.cross(q).abs() <= T_ON * p.length().max(q.length())
                }
                None => segments_touch(*s, *t),
            };
            if crossed {
                return refuse(
                    format!(
                        "the outline crosses or touches itself at {} and {}",
                        edge_name(outline, i),
                        edge_name(outline, j)
                    ),
                    vec![i, j],
                );
            }
        }
    }
    let points: Vec<V2> = outline.iter().map(|e| e.at).collect();
    if signed_area(&points) <= 0.0 {
        return refuse("the outline runs clockwise".into(), Vec::new());
    }
    Ok(())
}

fn check_spec(outline: &[OutlineEdge], spec: &RoofSpec) -> Result<(), RoofError> {
    let refuse = |what: String, at: Vec<usize>| Err(RoofError::new(codes::E_RANGE, what).at(at));
    if !(spec.thickness.is_finite() && spec.thickness >= MIN_FEATURE) {
        return refuse(
            format!(
                "`thickness` is {}, thinner than a solid can be",
                say_to(spec.thickness, 4, &spec.units)
            ),
            Vec::new(),
        );
    }
    let overhang_ok = |o: f64| o == 0.0 || (o.is_finite() && o >= MIN_FEATURE);
    for o in [Some(spec.standard_overhang), spec.overhang]
        .into_iter()
        .flatten()
    {
        if !overhang_ok(o) {
            return refuse(
                format!(
                    "`overhang` is {}; it is zero or at least 1 mm",
                    say_to(o, 4, &spec.units)
                ),
                Vec::new(),
            );
        }
    }
    for (i, e) in outline.iter().enumerate() {
        let name = edge_name(outline, i);
        if let Some(o) = e.set.overhang.filter(|o| !overhang_ok(*o)) {
            return refuse(
                format!(
                    "the overhang of {name} is {}; it is zero or at least 1 mm",
                    say_to(o, 4, &spec.units)
                ),
                vec![i],
            );
        }
        let stops = matches!(e.set.kind, Some(EdgeKind::Abut | EdgeKind::Open));
        if stops && e.set.overhang.is_some_and(|o| o > 0.0) {
            return refuse(
                format!("{name} is where the roof meets another member, so it has no overhang"),
                vec![i],
            );
        }
        if !e.plate().is_finite() {
            return refuse(format!("the plate of {name} is not an elevation"), vec![i]);
        }
    }
    Ok(())
}

fn check_pitch(pitch: f64, of: &str, at: Option<usize>) -> Result<f64, RoofError> {
    if pitch.is_finite() && pitch > 0.0 {
        Ok(pitch)
    } else {
        Err(RoofError::new(
            codes::E_RANGE,
            format!(
                "the pitch of {of} is {pitch:.4}; an eave rises, and a level roof is `shape: flat`"
            ),
        )
        .at(at))
    }
}

// ---- One plane or none ----

fn one_plane(
    roof: InstId,
    outline: &[OutlineEdge],
    spec: &RoofSpec,
) -> Result<Vec<Piece>, RoofError> {
    let shed = spec.shape == RoofShape::Shed;
    let low = low_edge(outline, spec.low.as_ref().filter(|_| shed))?;
    let kinds = one_plane_kinds(outline, spec.shape, low);
    let pitch = match spec.pitch {
        _ if !shed => 0.0,
        Some(Pitch::Auto) => auto_pitch(outline, &kinds, low)?,
        _ => plain_pitch(spec)?,
    };
    let mut edges = Vec::with_capacity(outline.len());
    for (i, ((e, next), role)) in ring_pairs(outline).zip(kinds).enumerate() {
        let kind = e.set.kind.unwrap_or(role);
        let is_low = shed && i == low;
        if kind == EdgeKind::Eave && !is_low {
            return Err(RoofError::new(
                codes::E_RANGE,
                format!(
                    "a {} roof has no second plane for {} to be the eave of; use `shape: gable` or `hip`",
                    spec.shape.name(),
                    edge_name(outline, i)
                ),
            )
            .at([i]));
        }
        if is_low && kind != EdgeKind::Eave {
            return Err(no_eave(None).at([i]));
        }
        let pitch = if is_low {
            check_pitch(
                e.set.pitch.unwrap_or(pitch),
                &edge_name(outline, i),
                Some(i),
            )?
        } else {
            0.0
        };
        edges.push(RoofEdge {
            kind,
            label: e.label.clone(),
            a: e.at,
            b: next.at,
            plate: e.plate(),
            pitch,
            upper: None,
            overhang: overhang(spec, e, kind, pitch),
            over: Vec::new(),
        });
    }
    Ok(vec![Piece {
        part: RoofPart::from_edges(roof, edges, spec.thickness),
        role: PieceRole::Whole,
    }])
}

fn overhang(spec: &RoofSpec, e: &OutlineEdge, kind: EdgeKind, pitch: f64) -> f64 {
    match kind {
        EdgeKind::Abut | EdgeKind::Open => 0.0,
        EdgeKind::Eave | EdgeKind::Gable | EdgeKind::High => e
            .set
            .overhang
            .or(spec.overhang)
            .unwrap_or_else(|| default_overhang(spec.standard_overhang, pitch)),
    }
}

// ---- Several planes ----

/// One side of a piece: from `a` to `b` with the piece to its left, on line `line` of the plan. `forward` says whether it
/// runs the way that line does.
#[derive(Clone, Copy, Debug)]
struct Side {
    line: usize,
    forward: bool,
    a: V2,
    b: V2,
}

impl Side {
    fn length(&self) -> f64 {
        (self.b - self.a).length()
    }
}

struct Plan<'a> {
    roof: InstId,
    outline: &'a [OutlineEdge],
    spec: &'a RoofSpec,
    pitch: f64,
    upper: Option<(f64, f64)>,
    /// the outline's edges as (start, end)
    sides: Vec<(V2, V2)>,
    /// the lines the edges lie on, each once: edges within `T_ON` of one line share it
    lines: Vec<Line>,
    /// the same lines for the questions that need an exact answer
    exact: Lines,
    /// per edge: its line, and whether it runs the way the line does
    on: Vec<(usize, bool)>,
}

impl<'a> Plan<'a> {
    fn new(roof: InstId, outline: &'a [OutlineEdge], spec: &'a RoofSpec, pitch: f64) -> Plan<'a> {
        let sides: Vec<(V2, V2)> = ring_pairs(outline).map(|(e, f)| (e.at, f.at)).collect();
        // The longest edge of a line gives it, since the direction of a short one is less certain.
        let mut order: Vec<(usize, V2, V2)> = sides
            .iter()
            .enumerate()
            .map(|(i, s)| (i, s.0, s.1))
            .collect();
        order.sort_by(|p, q| {
            let len = |s: &(usize, V2, V2)| (s.2 - s.1).length();
            len(q).total_cmp(&len(p)).then(p.0.cmp(&q.0))
        });
        let mut lines: Vec<Line> = Vec::new();
        let mut on: Vec<usize> = vec![0; sides.len()];
        // per line: the edge that gives it
        let mut given_by: Vec<usize> = Vec::new();
        for (i, a, b) in order {
            let known = lines
                .iter()
                .position(|l| l.dist(a).abs() <= T_ON && l.dist(b).abs() <= T_ON);
            if let Some(slot) = on.get_mut(i) {
                *slot = known.unwrap_or(lines.len());
            }
            if let Some(l) = Line::through(a, b).filter(|_| known.is_none()) {
                lines.push(l);
                given_by.push(i);
            }
        }
        // Being within `T_ON` of one line does not carry over from edge to edge. Where two neighbours are nearly in line
        // but have two lines, and one of these is a third edge's, they cross far from the corner between them. That edge
        // gets its own line, and the corner is where it was drawn.
        while let Some(i) = astray(&sides, &lines, &on) {
            let Some((a, b)) = sides.get(i).copied() else {
                break;
            };
            let known = lines.iter().position(|l| is_on(l, a, b));
            if let Some(slot) = on.get_mut(i) {
                *slot = known.unwrap_or(lines.len());
            }
            if let Some(l) = Line::through(a, b).filter(|_| known.is_none()) {
                lines.push(l);
                given_by.push(i);
            }
        }
        let ends: Vec<(V2, V2)> = given_by
            .iter()
            .filter_map(|i| sides.get(*i).copied())
            .collect();
        let on = on
            .iter()
            .zip(&sides)
            .map(|(line, (a, b))| {
                let forward = lines.get(*line).is_some_and(|l| l.d.dot(*b - *a) > 0.0);
                (*line, forward)
            })
            .collect();
        Plan {
            roof,
            outline,
            spec,
            pitch,
            upper: None,
            sides,
            lines,
            exact: Lines::new(&ends),
            on,
        }
    }

    /// The line of a side, running the way the side does.
    fn along(&self, s: &Side) -> Line {
        match self.lines.get(s.line) {
            Some(l) if s.forward => *l,
            Some(l) => l.reversed(),
            // Every side is made from a line of the plan.
            None => Line {
                p: s.a,
                d: V2::ZERO,
            },
        }
    }

    /// Where the outline turns right: the two edges that meet there, as (line, direction).
    fn reflex_vertices(&self) -> Vec<[(usize, bool); 2]> {
        let turn = |e: &(usize, bool), f: &(usize, bool)| {
            let turn = self.exact.turn(e.0, f.0);
            if e.1 == f.1 {
                turn
            } else {
                -turn
            }
        };
        ring_pairs(&self.on)
            .filter(|(e, f)| turn(e, f) < 0)
            .map(|(e, f)| [*e, *f])
            .collect()
    }

    /// The stated ridge direction as a unit vector.
    fn stated_ridge(&self) -> Result<Option<V2>, RoofError> {
        match self.spec.ridge_dir {
            None => Ok(None),
            Some(d) => match d.normalized() {
                Some(d) => Ok(Some(d)),
                None => Err(RoofError::new(
                    codes::E_RANGE,
                    "`ridge_dir` is not a direction in plan",
                )),
            },
        }
    }

    // ---- Edges on one line ----

    fn resolved(&self, i: usize, role: EdgeKind) -> Option<(EdgeKind, f64, f64)> {
        let e = self.outline.get(i)?;
        let kind = e.set.kind.unwrap_or(role);
        Some((kind, e.set.pitch.unwrap_or(self.pitch), e.plate()))
    }

    /// Two edges on one line that face one way make one side of a piece, which has one plane (6.3).
    fn agree(&self, i: usize, j: usize, role: EdgeKind) -> Result<(), RoofError> {
        let (i, j) = (i.min(j), i.max(j));
        let (Some(a), Some(b)) = (self.resolved(i, role), self.resolved(j, role)) else {
            return Ok(());
        };
        let bears = a.0 == EdgeKind::Eave;
        let what = if a.0 != b.0 {
            format!("kinds {} and {}", kind_name(a.0), kind_name(b.0))
        } else if bears && (a.1 - b.1).abs() > FP_BOUND {
            format!("pitches {:.4} and {:.4}", a.1, b.1)
        } else if bears && (a.2 - b.2).abs() > T_ON {
            format!(
                "plates {} and {}",
                say_to(a.2, 4, &self.spec.units),
                say_to(b.2, 4, &self.spec.units)
            )
        } else {
            return Ok(());
        };
        Err(RoofError::new(
            codes::E_ROOF_EDGE_CONFLICT,
            format!(
                "{} and {} lie on one line, so one roof plane rises from both, but they have {what}",
                edge_name(self.outline, i),
                edge_name(self.outline, j)
            ),
        )
        .at([i, j])
        .offering([Remedy::ExplicitParts]))
    }

    /// Checks every pair of edges on one line, given what an edge of that direction is by the shape.
    fn lines_agree(&self, role: impl Fn(V2) -> EdgeKind) -> Result<(), RoofError> {
        let mut first: BTreeMap<(usize, bool), usize> = BTreeMap::new();
        for (i, (on, (a, b))) in self.on.iter().zip(&self.sides).enumerate() {
            let leader = *first.entry(*on).or_insert(i);
            let d = self
                .lines
                .get(on.0)
                .map_or(*b - *a, |l| if on.1 { l.d } else { -l.d });
            self.agree(leader, i, role(d))?;
        }
        Ok(())
    }

    // ---- From a side to its edges ----

    /// The edges of one side: the stretches that lie on the outline, and between them `open` ones that keep the plane of
    /// the line they are on.
    ///
    /// An outline edge on the side's line is on the side. So is one on another line for as far as it runs along the side
    /// within `T_IN` and has the same plane: at a bend of a few micrometres two edges have two lines but are one wall, and
    /// next to such a bend a third edge may be within `T_ON` of either.
    fn side_edges(&self, side: &Side, role: EdgeKind) -> Result<Vec<RoofEdge>, RoofError> {
        let line = self.along(side);
        let (start, end) = (line.along(side.a), line.along(side.b));
        let shows = |a: f64, b: f64| b.min(end) - a.max(start) > T_IN;
        let mut same: Vec<(f64, f64, usize)> = self
            .on
            .iter()
            .zip(&self.sides)
            .enumerate()
            .filter(|(_, (on, _))| **on == (side.line, side.forward))
            .map(|(i, (_, (a, b)))| (line.along(*a), line.along(*b), i))
            .collect();
        let in_order =
            |p: &(f64, f64, usize), q: &(f64, f64, usize)| p.0.total_cmp(&q.0).then(p.2.cmp(&q.2));
        same.sort_by(in_order);
        let mut on_side: Vec<(f64, f64, usize)> = same
            .iter()
            .copied()
            .filter(|(a, b, _)| shows(*a, *b))
            .collect();
        let leader = on_side.first().or(same.first()).map(|e| e.2);
        for (_, _, i) in &on_side {
            self.agree(leader.unwrap_or(*i), *i, role)?;
        }
        for (i, (on, (a, b))) in self.on.iter().zip(&self.sides).enumerate() {
            let along = line.shared(*a, *b).filter(|(a, b)| shows(*a, *b));
            let Some((from, to)) = along.filter(|_| *on != (side.line, side.forward)) else {
                continue;
            };
            match self.agree(leader.unwrap_or(i), i, role) {
                Ok(()) => on_side.push((from, to, i)),
                // The pieces of a hip have a plane for either edge. A rectangle has one for the whole wall.
                Err(e) if self.spec.shape.has_ridge_dir() && line.runs_along(*a, *b) => {
                    return Err(e)
                }
                Err(_) => {}
            }
        }
        on_side.sort_by(in_order);
        let point = |t: f64, own: Option<V2>| {
            if t <= start + T_IN {
                side.a
            } else if t >= end - T_IN {
                side.b
            } else {
                own.filter(|q| line.dist(*q).abs() <= T_ON && (line.along(*q) - t).abs() <= T_ON)
                    .unwrap_or(line.p + line.d * t)
            }
        };
        let mut out = Vec::new();
        let mut at = start;
        let mut from = side.a;
        for (a, b, i) in &on_side {
            // Two edges may both run along the side beside the bend between them.
            if b.min(end) - at <= T_IN {
                continue;
            }
            let own = self.sides.get(*i);
            if a - at > T_IN {
                let to = point(*a, own.map(|s| s.0));
                out.extend(self.edge(self.nearest(&same, at, *a), leader, role, from, to, true)?);
                from = to;
            }
            let to = point(*b, own.map(|s| s.1));
            out.extend(self.edge(Some(*i), leader, role, from, to, false)?);
            from = to;
            at = *b;
        }
        if end - at > T_IN {
            out.extend(self.edge(
                self.nearest(&same, at, end),
                leader,
                role,
                from,
                side.b,
                true,
            )?);
        }
        Ok(out)
    }

    /// The edge of the line nearest to the stretch from `a` to `b`.
    fn nearest(&self, same: &[(f64, f64, usize)], a: f64, b: f64) -> Option<usize> {
        let gap = |e: &(f64, f64, usize)| (e.0 - b).max(a - e.1);
        same.iter()
            .min_by(|p, q| gap(p).total_cmp(&gap(q)).then(p.2.cmp(&q.2)))
            .map(|e| e.2)
    }

    /// The stretch from `a` to `b` of outline edge `i`, or an `open` stretch on its line. The plane is the leader's, so
    /// that every stretch of a side has exactly the same one.
    fn edge(
        &self,
        i: Option<usize>,
        leader: Option<usize>,
        role: EdgeKind,
        a: V2,
        b: V2,
        open: bool,
    ) -> Result<Option<RoofEdge>, RoofError> {
        let (Some(i), Some(leader)) = (i, leader) else {
            return Ok(None);
        };
        let (Some(e), Some((kind, ..)), Some((_, pitch, plate))) = (
            self.outline.get(i),
            self.resolved(i, role),
            self.resolved(leader, role),
        ) else {
            return Ok(None);
        };
        let eave = kind == EdgeKind::Eave;
        let pitch = if eave {
            check_pitch(pitch, &edge_name(self.outline, leader), Some(leader))?
        } else {
            0.0
        };
        if let Some((upper, _)) = self.upper.filter(|(upper, _)| eave && *upper >= pitch) {
            return Err(RoofError::new(
                codes::E_RANGE,
                format!(
                    "`upper_pitch` is {upper:.4}, and {} rises at {pitch:.4}; the upper pitch is the lower of the two",
                    edge_name(self.outline, leader)
                ),
            )
            .at([leader]));
        }
        Ok(Some(RoofEdge {
            kind: if open { EdgeKind::Open } else { kind },
            label: e.label.clone(),
            a,
            b,
            plate: if eave { plate } else { e.plate() },
            pitch,
            upper: self.upper.filter(|_| eave),
            overhang: overhang(self.spec, e, kind, pitch),
            over: Vec::new(),
        }))
    }

    fn piece(
        &self,
        raw: &[Side],
        role_of: impl Fn(&Side) -> EdgeKind,
        role: PieceRole,
        ridge: Option<V2>,
    ) -> Result<Piece, RoofError> {
        let mut edges = Vec::new();
        for s in raw {
            edges.extend(self.side_edges(s, role_of(s))?);
        }
        self.finish(edges, role, ridge)
    }

    fn finish(
        &self,
        edges: Vec<RoofEdge>,
        role: PieceRole,
        ridge: Option<V2>,
    ) -> Result<Piece, RoofError> {
        if !edges.iter().any(RoofEdge::bears_plane) {
            return Err(no_eave(ridge));
        }
        Ok(Piece {
            part: RoofPart::from_edges(self.roof, edges, self.spec.thickness),
            role,
        })
    }

    // ---- Measures of a piece ----

    fn extent(&self, raw: &[Side], dir: V2) -> f64 {
        let at = |f: fn(f64, f64) -> f64, k: f64| raw.iter().map(|s| s.a.dot(dir)).fold(k, f);
        at(f64::max, f64::NEG_INFINITY) - at(f64::min, f64::INFINITY)
    }

    /// The shortest half-span of the pieces, so that each has the break of a mansard. Two walls that are a little out of
    /// line have a piece between them as narrow as that: one whose half-span is less than the roof is thick shows no roof
    /// of its own, and does not decide where the others break.
    fn shortest_half_span(&self, raw: &[Vec<Side>]) -> f64 {
        let all: Vec<f64> = raw.iter().map(|r| self.inradius(r)).collect();
        let widest = all.iter().copied().fold(0.0, f64::max);
        all.into_iter()
            .filter(|h| *h >= self.spec.thickness)
            .fold(widest, f64::min)
    }

    /// The greatest distance a point of a convex piece can keep from all its sides: the half-span where every side is an
    /// eave. The circle touches three sides, so it is found among the triples.
    fn inradius(&self, raw: &[Side]) -> f64 {
        let lines: Vec<Line> = raw.iter().map(|s| self.along(s)).collect();
        let mut best = 0.0f64;
        for (i, a) in lines.iter().enumerate() {
            for (j, b) in lines.iter().enumerate().skip(i + 1) {
                for c in lines.iter().skip(j + 1) {
                    let Some((q, r)) = equidistant(a, b, c) else {
                        continue;
                    };
                    if r > best && lines.iter().all(|l| l.dist(q) >= r - FP_BOUND) {
                        best = r;
                    }
                }
            }
        }
        best
    }

    // ---- The pieces of an outline ----

    /// The sides of a convex outline: runs of edges on one line.
    fn whole(&self) -> Vec<Side> {
        let mut out: Vec<Side> = Vec::new();
        for ((line, forward), (a, b)) in self.on.iter().zip(&self.sides) {
            match out.last_mut() {
                Some(s) if (s.line, s.forward) == (*line, *forward) => s.b = *b,
                _ => out.push(Side {
                    line: *line,
                    forward: *forward,
                    a: *a,
                    b: *b,
                }),
            }
        }
        // The path may start in the middle of a side.
        if out.len() > 1 {
            if let (Some(first), Some(last)) = (out.first().copied(), out.last_mut()) {
                if (first.line, first.forward) == (last.line, last.forward) {
                    last.b = first.b;
                    out.remove(0);
                }
            }
        }
        out
    }

    /// "For every way of choosing, at each reflex vertex of the outline, one of the two edge lines that meet there, or
    /// neither, clip the outline to the inner side of the chosen lines. Keep each connected component that is convex.
    /// Discard a component contained in another."
    fn pieces(&self, reflex: &[[(usize, bool); 2]]) -> Result<Vec<Vec<Side>>, RoofError> {
        if reflex.is_empty() {
            return Ok(vec![self.whole()]);
        }
        let cells = self.cells();
        // Vertex by vertex, over components: a convex one is final, because what a later choice leaves of it is
        // contained in it. Choices that lead to the same component are followed once.
        let mut convex: BTreeMap<Set, Vec<(usize, bool)>> = BTreeMap::new();
        let mut pending: BTreeSet<Set> = BTreeSet::new();
        for c in cells.components(&cells.inside) {
            cells.sort_out(c, &mut convex, &mut pending);
        }
        for vertex in reflex {
            for c in std::mem::take(&mut pending) {
                for (line, inner) in vertex {
                    for part in cells.components(&cells.clip(&c, *line, *inner)) {
                        cells.sort_out(part, &mut convex, &mut pending);
                    }
                }
                pending.insert(c);
            }
        }
        let largest: Vec<(&Set, &Vec<(usize, bool)>)> = convex
            .iter()
            .filter(|(c, _)| !convex.keys().any(|o| o != *c && c.within(o)))
            .collect();
        let covered = largest.iter().fold(Set::default(), |all, (c, _)| all.or(c));
        let mut out: Vec<(Vec<usize>, Vec<Side>)> = Vec::new();
        let mut complete = cells.inside.within(&covered);
        for (_, bounds) in largest {
            match self.polygon(bounds) {
                Some(sides) => out.push((self.key(&sides), sides)),
                None => complete = false,
            }
        }
        if !complete {
            return Err(RoofError::new(
                codes::E_ROOF_COMPLEX,
                "the outline has edges too nearly in line for it to be divided into parts by itself",
            )
            .offering([Remedy::ExplicitParts]));
        }
        out.sort_by(|p, q| p.0.cmp(&q.0));
        Ok(self.distinct(out.into_iter().map(|p| p.1).collect()))
    }

    fn cells(&self) -> Cells {
        let mut path = self.on.clone();
        path.dedup();
        if path.len() > 1 && path.first() == path.last() {
            path.pop();
        }
        Cells::of(&self.exact, &path)
    }

    /// The lowest outline edge on each side's line, sorted. It names a piece without a coordinate, so the order of the
    /// pieces does not depend on how the outline is turned.
    fn key(&self, sides: &[Side]) -> Vec<usize> {
        let mut key: Vec<usize> = sides
            .iter()
            .filter_map(|s| self.on.iter().position(|o| *o == (s.line, s.forward)))
            .collect();
        key.sort_unstable();
        key
    }

    /// The convex polygon to the left of all the given lines, each of which bounds it.
    fn polygon(&self, bounds: &[(usize, bool)]) -> Option<Vec<Side>> {
        let mut around: Vec<(f64, usize, bool, Line)> = Vec::new();
        for (line, forward) in bounds {
            let l = self.lines.get(*line)?;
            let l = if *forward { *l } else { l.reversed() };
            around.push((libm::atan2(l.d.y, l.d.x), *line, *forward, l));
        }
        around.sort_by(|p, q| p.0.total_cmp(&q.0));
        let mut corners = self.corners(&around)?;
        // The lines were chosen on the grid, and the corners are computed off it. Where two lines cross at a small angle
        // that is not the same place, and may be on the other side of a third. The side between then runs backwards: it
        // is beyond the corner of its neighbours, and bounds nothing.
        while let Some(i) = (0..around.len()).find(|i| {
            let n = around.len();
            let ends = corners.get((i + n - 1) % n).zip(corners.get(*i));
            around
                .get(*i)
                .zip(ends)
                .is_some_and(|(s, (a, b))| s.3.d.dot(*b - *a) <= 0.0)
        }) {
            around.remove(i);
            if around.len() < 3 {
                return None;
            }
            corners = self.corners(&around)?;
        }
        // corners[i] ends side i and starts side i + 1.
        let starts = corners.iter().cycle().skip(corners.len().saturating_sub(1));
        let sides: Vec<Side> = around
            .iter()
            .zip(starts)
            .zip(&corners)
            .map(|((s, a), b)| Side {
                line: s.1,
                forward: s.2,
                a: *a,
                b: *b,
            })
            .collect();
        let points: Vec<V2> = sides.iter().map(|s| s.a).collect();
        (sides.len() >= 3 && signed_area(&points) > 0.0).then_some(sides)
    }

    /// Where each line of a cycle meets the next.
    fn corners(&self, around: &[(f64, usize, bool, Line)]) -> Option<Vec<V2>> {
        ring_pairs(around)
            .map(|(p, q)| Some(self.own_vertex(p.3.meet(&q.3)?)))
            .collect()
    }

    /// The outline's own vertex, where the computed point is one up to rounding.
    fn own_vertex(&self, q: V2) -> V2 {
        self.sides
            .iter()
            .map(|s| s.0)
            .find(|v| (*v - q).length() <= FP_BOUND)
            .unwrap_or(q)
    }

    // ---- Gable and gambrel over a non-convex outline ----

    fn gable_with_wings(&mut self, raw: Vec<Vec<Side>>) -> Result<Vec<Piece>, RoofError> {
        let raw = raw.as_slice();
        for p in raw {
            if !self.is_rectangle(p) {
                return Err(self.too_complex(
                    "is not a rectangle",
                    p,
                    [Remedy::Hip, Remedy::ExplicitParts],
                ));
            }
        }
        let Some(main) = self.main_of(raw) else {
            return Err(no_eave(None));
        };
        let sides: Vec<(V2, f64)> = main.iter().map(|s| (self.along(s).d, s.length())).collect();
        let ridge = match self.stated_ridge()? {
            Some(d) => d,
            None => default_ridge_dir(&sides),
        };
        let Some(start) = sides
            .iter()
            .position(|(d, _)| gable_kind(*d, ridge) == EdgeKind::Eave)
        else {
            return Err(no_eave(Some(ridge)));
        };
        let wings = match self.wings(main, start, raw) {
            Ok(wings) => wings,
            Err((why, piece)) => {
                // The other way round, when that is a roof.
                let turned = (start + 1) % 2;
                let turn = sides
                    .get(turned)
                    .filter(|_| self.wings(main, turned, raw).is_ok())
                    .map(|(d, _)| Remedy::RidgeDir(*d));
                let remedies = [Some(Remedy::Hip), turn, Some(Remedy::ExplicitParts)];
                return Err(self.too_complex(why, piece, remedies.into_iter().flatten()));
            }
        };
        // Sides `start` and `start + 2` are the eaves of the main part, a rectangle.
        let eave_dir = sides.get(start).map_or(ridge, |s| s.0);
        self.upper = resolve_upper(self.spec, self.extent(main, eave_dir.perp()) / 2.0)?;
        let mut out = vec![self.piece(
            main,
            |s| gable_kind(self.along(s).d, eave_dir),
            PieceRole::Main,
            Some(eave_dir),
        )?];
        for w in &wings {
            out.push(self.wing(w)?);
        }
        Ok(out)
    }

    /// The pieces without those that are but a strip no wider than [`NO_REMAINDER`], or lie in a larger one but for such a
    /// strip. The outline edges of such a piece run along the sides of the others, and are their edges
    /// ([`Plan::side_edges`]).
    fn distinct(&self, raw: Vec<Vec<Side>>) -> Vec<Vec<Side>> {
        let area = |p: &[Side]| signed_area(&p.iter().map(|s| s.a).collect::<Vec<_>>());
        let within = |p: &[Side], q: &[Side]| {
            q.iter()
                .map(|s| self.along(s))
                .all(|l| p.iter().all(|s| l.dist(s.a) >= -NO_REMAINDER))
        };
        let wide = |p: &Vec<Side>| {
            p.iter()
                .map(|s| self.along(s))
                .all(|l| p.iter().any(|s| l.dist(s.a) > NO_REMAINDER))
        };
        let mut largest: Vec<(usize, Vec<Side>)> =
            raw.into_iter().filter(wide).enumerate().collect();
        largest.sort_by(|p, q| area(&q.1).total_cmp(&area(&p.1)));
        let mut out: Vec<(usize, Vec<Side>)> = Vec::new();
        for (i, p) in largest {
            if !out.iter().any(|(_, q)| within(&p, q)) {
                out.push((i, p));
            }
        }
        out.sort_by_key(|p| p.0);
        out.into_iter().map(|p| p.1).collect()
    }

    fn is_rectangle(&self, p: &[Side]) -> bool {
        p.len() == 4
            && ring_pairs(p).all(|(s, t)| {
                let cos = self.along(s).d.dot(self.along(t).d).abs();
                cos * s.length().max(t.length()) <= T_IN
            })
    }

    /// The rectangle with the largest span, its shorter side; ties by area, then by position: lower y, then lower x, of the
    /// low corner and, when they share that, of the centre. Of two about one centre it is the one that runs with x. So the
    /// choice depends on the plan alone, not on where its outline starts.
    fn main_of<'r>(&self, raw: &'r [Vec<Side>]) -> Option<&'r Vec<Side>> {
        let measure = |p: &[Side]| {
            let mut lengths = p.iter().map(Side::length);
            let (a, b) = (lengths.next().unwrap_or(0.0), lengths.next().unwrap_or(0.0));
            let at = Rect2::from_points(p.iter().map(|s| s.a));
            let centre = (at.min + at.max) * 0.5;
            let long = p
                .iter()
                .reduce(|s, t| if t.length() > s.length() + T_IN { t } else { s });
            // Larger is better, each with what counts as equal.
            [
                (a.min(b), T_IN),
                (a * b, T_IN * (a + b)),
                (-at.min.y, T_IN),
                (-at.min.x, T_IN),
                (-centre.y, T_IN),
                (-centre.x, T_IN),
                (long.map_or(0.0, |s| self.along(s).d.x.abs()), 1e-9),
            ]
        };
        let mut best: Option<&Vec<Side>> = None;
        for p in raw {
            let better = best.is_none_or(|o| {
                measure(p)
                    .iter()
                    .zip(measure(o))
                    .find(|((m, tie), (n, _))| (m - n).abs() > *tie)
                    .is_some_and(|((m, _), (n, _))| *m > n)
            });
            if better {
                best = Some(p);
            }
        }
        best
    }

    /// Every rectangle but the main one, less the main one, as a wing on one of its eave sides; or why one is not, and
    /// which. The eave sides are `main[start]` and the one opposite.
    fn wings<'r>(
        &self,
        main: &'r [Side],
        start: usize,
        raw: &'r [Vec<Side>],
    ) -> Result<Vec<Wing>, (&'static str, &'r [Side])> {
        let mut out: Vec<Wing> = Vec::new();
        let around = |p: &[Side], i: usize| p.iter().cycle().nth(i).copied();
        let (Some(eave), Some(opposite)) = (around(main, start), around(main, start + 2)) else {
            return Err(("has no sides", main));
        };
        // The main part is 0 to `length` along the ridge and 0 to `span` across it.
        let axis = self.along(&eave);
        let (from, length) = (axis.along(eave.a), eave.length());
        let span = axis.dist(opposite.a);
        for p in raw.iter().filter(|p| !std::ptr::eq(p.as_slice(), main)) {
            let along = |s: &Side| self.along(s).d.dot(axis.d);
            // The side that runs with the ridge; the rectangle is counter-clockwise, so it is the lowest across it.
            let Some(first) = (0..4).find(|i| {
                around(p, *i).is_some_and(|s| {
                    along(&s) > 0.0 && self.along(&s).d.cross(axis.d).abs() * s.length() <= T_IN
                })
            }) else {
                return Err(("is not square to the main part", p));
            };
            let (Some(low), Some(east), Some(high), Some(west)) = (
                around(p, first),
                around(p, first + 1),
                around(p, first + 2),
                around(p, first + 3),
            ) else {
                return Err(("has no sides", p));
            };
            let (u0, u1) = (axis.along(low.a) - from, axis.along(low.b) - from);
            let (v0, v1) = (axis.dist(low.a), axis.dist(high.a));
            let (below, above) = (v0 < -T_IN, v1 > span + T_IN);
            if u0 < -T_IN || u1 > length + T_IN {
                return Err(if below || above {
                    ("reaches past the end of the main part's eave", p)
                } else {
                    ("hangs off a gable end of the main part", p)
                });
            }
            let wing = match (below, above) {
                (true, true) => return Err(("leaves the main part on both sides", p)),
                (false, false) => continue,
                (true, false) if v1 >= -T_IN => Wing {
                    outer: low,
                    after: east,
                    host: eave,
                    before: west,
                    range: (u0, u1),
                },
                (false, true) if v0 <= span + T_IN => Wing {
                    outer: high,
                    after: west,
                    host: opposite,
                    before: east,
                    range: (u0, u1),
                },
                _ => return Err(("does not meet the main part", p)),
            };
            let overlaps = |o: &Wing| {
                o.host.line == wing.host.line
                    && o.range.0.max(wing.range.0) < o.range.1.min(wing.range.1) - T_IN
            };
            if out.iter().any(overlaps) {
                return Err(("shares its place on the main part with another wing", p));
            }
            out.push(wing);
        }
        Ok(out)
    }

    /// A wing as a gable part, its ridge square to the main part's eave.
    fn wing(&self, w: &Wing) -> Result<Piece, RoofError> {
        let eave = self.along(&w.host);
        let foot = |s: &Side| self.along(s).meet(&eave).map(|q| self.own_vertex(q));
        let (Some(p), Some(q)) = (foot(&w.after), foot(&w.before)) else {
            return Err(self.too_complex("does not meet the main part", &[w.outer], [Remedy::Hip]));
        };
        let mut edges = self.side_edges(&w.outer, EdgeKind::Gable)?;
        edges.extend(self.side_edges(&Side { b: p, ..w.after }, EdgeKind::Eave)?);
        let host = self
            .on
            .iter()
            .position(|o| *o == (w.host.line, w.host.forward));
        edges.push(RoofEdge {
            kind: EdgeKind::Open,
            label: None,
            a: p,
            b: q,
            plate: host
                .and_then(|i| self.outline.get(i))
                .map_or(0.0, OutlineEdge::plate),
            pitch: 0.0,
            upper: None,
            overhang: 0.0,
            over: Vec::new(),
        });
        edges.extend(self.side_edges(&Side { a: q, ..w.before }, EdgeKind::Eave)?);
        let into = -self.along(&w.host).right();
        self.finish(edges, PieceRole::Wing { into }, Some(into))
    }

    fn too_complex(
        &self,
        why: &str,
        piece: &[Side],
        remedies: impl IntoIterator<Item = Remedy>,
    ) -> RoofError {
        let points: Vec<V2> = piece.iter().map(|s| s.a).collect();
        let units = &self.spec.units;
        let at: Vec<String> = points.iter().map(|p| spot(*p, units)).collect();
        // Feet and inches carry their marks; bare numbers need the unit once.
        let unit = match units.primary.system {
            UnitSystem::Metric => " m",
            UnitSystem::Imperial => "",
        };
        let mut e = RoofError::new(
            codes::E_ROOF_GABLE_COMPLEX,
            format!(
                "a {} roof is a main rectangle with wings on its eaves, and the piece {}{unit} {why}",
                self.spec.shape.name(),
                at.join(" ")
            ),
        )
        .offering(remedies);
        e.piece = points;
        e
    }
}

/// Whether both ends of an edge are on a line but for rounding.
fn is_on(line: &Line, a: V2, b: V2) -> bool {
    line.dist(a).abs().max(line.dist(b).abs()) <= 16.0 * FP_BOUND
}

/// An edge whose line, that of a third one, crosses a neighbour's line elsewhere than at the corner the two share.
fn astray(sides: &[(V2, V2)], lines: &[Line], on: &[usize]) -> Option<usize> {
    let line = |i: usize| lines.get(*on.get(i)?);
    let own = |i: usize| match (line(i), sides.get(i)) {
        (Some(l), Some((a, b))) => is_on(l, *a, *b),
        _ => true,
    };
    let n = sides.len();
    (0..n).find_map(|i| {
        let j = (i + 1) % n;
        if on.get(i) == on.get(j) || (own(i) && own(j)) {
            return None;
        }
        let corner = sides.get(j)?.0;
        let meets = line(i)?.meet(line(j)?);
        let there = meets.is_some_and(|q| (q - corner).length() <= T_IN);
        (!there).then_some(if own(i) { j } else { i })
    })
}

/// The width of a strip that is no piece and no remainder: `T_IN`, less what an edge may lie off the line it is counted to,
/// at either end. So an edge of what is dropped is within `T_IN` of the side that takes its place.
const NO_REMAINDER: f64 = T_IN - 2.0 * T_ON;

/// A rectangle that sticks out over an eave side of the main part. `outer`, `after` and `before` are its own sides,
/// counter-clockwise from the one that faces away; `host` is the main part's; `range` is its place along that.
struct Wing {
    outer: Side,
    after: Side,
    host: Side,
    before: Side,
    range: (f64, f64),
}

fn kind_name(kind: EdgeKind) -> &'static str {
    match kind {
        EdgeKind::Eave => "eave",
        EdgeKind::Gable => "gable",
        EdgeKind::High => "high",
        EdgeKind::Abut => "abut",
        EdgeKind::Open => "open",
    }
}

/// The point at one distance from three lines, and that distance, to the left of all of them when positive.
fn equidistant(a: &Line, b: &Line, c: &Line) -> Option<(V2, f64)> {
    // n·q − r = n·p for each line, with n its left normal. Subtracting the first leaves two equations in q.
    let row = |l: &Line| (l.d.perp(), l.d.perp().dot(l.p - a.p));
    let ((na, _), (nb, kb), (nc, kc)) = (row(a), row(b), row(c));
    let (m, n) = (nb - na, nc - na);
    let det = m.cross(n);
    if det.abs() < 1e-12 {
        return None;
    }
    let q = V2::new(kb * n.y - kc * m.y, m.x * kc - n.x * kb) / det;
    Some((a.p + q, na.dot(q)))
}

// ---- Cells ----

/// A set of cells, or of the lines a cell is to the left of.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Set(Vec<u64>);

impl Set {
    fn new(size: usize) -> Set {
        Set(vec![0; size.div_ceil(64)])
    }

    fn has(&self, i: usize) -> bool {
        self.0.get(i / 64).is_some_and(|w| w >> (i % 64) & 1 == 1)
    }

    fn flip(&mut self, i: usize) {
        if let Some(w) = self.0.get_mut(i / 64) {
            *w ^= 1 << (i % 64);
        }
    }

    fn insert(&mut self, i: usize) {
        if !self.has(i) {
            self.flip(i);
        }
    }

    fn or(&self, o: &Set) -> Set {
        let (long, short) = if self.0.len() >= o.0.len() {
            (self, o)
        } else {
            (o, self)
        };
        let rest = short.0.iter().chain(std::iter::repeat(&0));
        Set(long.0.iter().zip(rest).map(|(a, b)| a | b).collect())
    }

    fn within(&self, o: &Set) -> bool {
        let rest = o.0.iter().chain(std::iter::repeat(&0));
        self.0.iter().zip(rest).all(|(a, b)| a & !b == 0)
    }

    fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.0.len() * 64).filter(|i| self.has(*i))
    }
}

/// The lines of a plan in integers, and after them the four sides of a box around it. The coordinates are those of the
/// plan on a grid of 2^30 to 2^31 steps across the box, 15 nm for a house. On these every question below is answered exactly
/// (5.2 rule 5), so the answers never contradict each other.
struct Lines {
    /// `a·x + b·y + c`, positive to the left
    all: Vec<[i128; 3]>,
    /// how many are the plan's own
    own: usize,
}

impl Lines {
    /// `ends` are two points of each line, in its direction.
    fn new(ends: &[(V2, V2)]) -> Lines {
        let r = Rect2::from_points(ends.iter().flat_map(|e| [e.0, e.1]));
        let (lo, hi) = (r.min - V2::new(1.0, 1.0), r.max + V2::new(1.0, 1.0));
        let middle = (lo + hi) * 0.5;
        let half = (hi.x - middle.x).max(hi.y - middle.y);
        // With coordinates up to 2^30 + 1, `a` and `b` stay below 2^32, `c` below 2^62 and a determinant below 2^127. The
        // step is a power of two, so points of the lattice (2.1) are points of the grid up to a kilometre and more.
        let most = (1u64 << 30) as f64;
        let mut step = 1.0 / most;
        while half > step * most && half.is_finite() {
            step *= 2.0;
        }
        let on_grid = |q: V2| {
            let at = |x: f64, m: f64| ((x / step).round() - (m / step).round()) as i128;
            (at(q.x, middle.x), at(q.y, middle.y))
        };
        let corners = [lo, V2::new(hi.x, lo.y), hi, V2::new(lo.x, hi.y)];
        let all = ends
            .iter()
            .copied()
            .chain(ring_pairs(&corners).map(|(p, q)| (*p, *q)))
            .map(|(p, q)| {
                let ((px, py), (qx, qy)) = (on_grid(p), on_grid(q));
                let (dx, dy) = (qx - px, qy - py);
                [-dy, dx, dy * px - dx * py]
            })
            .collect();
        Lines {
            all,
            own: ends.len(),
        }
    }

    fn get(&self, i: usize) -> [i128; 3] {
        self.all.get(i).copied().unwrap_or_default()
    }

    /// Which way line `j` turns from line `i`: 1 to the left, -1 to the right, 0 when they are parallel.
    fn turn(&self, i: usize, j: usize) -> i128 {
        let ([a, b, _], [c, d, _]) = (self.get(i), self.get(j));
        (a * d - b * c).signum()
    }

    /// On which side of line `k` lines `i` and `j` cross: 1 to its left, -1 to its right, 0 on it.
    fn side(&self, i: usize, j: usize, k: usize) -> i128 {
        let ([a, b, c], [d, e, f], [g, h, l]) = (self.get(i), self.get(j), self.get(k));
        let w = a * e - b * d;
        let at = (b * f - c * e) * g + (c * d - a * f) * h + w * l;
        at.signum() * w.signum()
    }

    /// Whether line `i` crosses line `j` further along `j` (1), at the same point (0) or less far (-1) than line `k`.
    fn order(&self, j: usize, i: usize, k: usize) -> i128 {
        self.side(i, j, k) * self.turn(k, j)
    }

    /// The parts of a convex polygon to the left and to the right of a line that is not one of its sides. A polygon is the
    /// lines of its sides, counter-clockwise; a corner is where two that follow each other cross.
    fn split(&self, poly: &[usize], by: usize) -> (Option<Vec<usize>>, Option<Vec<usize>>) {
        let ends: Vec<i128> = ring_pairs(poly)
            .map(|(i, j)| self.side(*i, *j, by))
            .collect();
        let starts = ends.iter().cycle().skip(ends.len().saturating_sub(1));
        let part = |sign: i128| -> Option<Vec<usize>> {
            if !ends.contains(&sign) {
                return None;
            }
            if !ends.contains(&-sign) {
                return Some(poly.to_vec());
            }
            let mut out = Vec::with_capacity(poly.len() + 1);
            for ((line, end), start) in poly.iter().zip(&ends).zip(starts.clone()) {
                if *start == sign || *end == sign {
                    out.push(*line);
                }
                // Where the border leaves this side of the line it goes on along the line.
                if *start == sign && *end != sign {
                    out.push(by);
                }
            }
            Some(out)
        };
        (part(1), part(-1))
    }
}

struct Cell {
    /// the lines it lies to the left of
    left: Set,
    /// for each line that bounds it, the cell across that edge
    across: Vec<(usize, Option<usize>)>,
}

/// The cells into which the lines of an outline cut the plan, those outside the outline included.
struct Cells {
    cells: Vec<Cell>,
    inside: Set,
}

impl Cells {
    /// The cells of these lines, and which of them lie inside a closed path along `sides`: each a line and whether the path
    /// runs its way.
    fn of(lines: &Lines, sides: &[(usize, bool)]) -> Cells {
        let n = lines.own;
        let mut cut: Vec<(Vec<usize>, Set)> = vec![((n..n + 4).collect(), Set::new(n))];
        for i in 0..n {
            let mut next = Vec::with_capacity(cut.len() * 2);
            for (poly, sides) in cut {
                let (left, right) = lines.split(&poly, i);
                if let Some(poly) = left {
                    let mut sides = sides.clone();
                    sides.insert(i);
                    next.push((poly, sides));
                }
                if let Some(poly) = right {
                    next.push((poly, sides));
                }
            }
            cut = next;
        }
        // In an arrangement of lines two cells share an edge exactly when one line separates them.
        let by_side: BTreeMap<&Set, usize> =
            cut.iter().enumerate().map(|(i, (_, s))| (s, i)).collect();
        let cells: Vec<Cell> = cut
            .iter()
            .map(|(poly, left)| Cell {
                left: left.clone(),
                across: poly
                    .iter()
                    .map(|line| {
                        let mut other = left.clone();
                        other.flip(*line);
                        let across = by_side.get(&other).copied();
                        (*line, across.filter(|_| *line < n))
                    })
                    .collect(),
            })
            .collect();
        // From the border of the box inwards: every stretch of the path that is crossed changes inside for outside.
        let mut seen = Set::new(cells.len());
        let mut inside = Set::new(cells.len());
        let mut open: Vec<usize> = Vec::new();
        for (i, (poly, _)) in cut.iter().enumerate() {
            if poly.iter().any(|l| *l >= n) {
                seen.insert(i);
                open.push(i);
            }
        }
        while let Some(i) = open.pop() {
            let (Some((poly, _)), Some(cell)) = (cut.get(i), cells.get(i)) else {
                continue;
            };
            let before = poly.iter().cycle().skip(poly.len().saturating_sub(1));
            let after = poly.iter().cycle().skip(1);
            for (((line, other), before), after) in cell.across.iter().zip(before).zip(after) {
                let Some(j) = other.filter(|j| !seen.has(*j)) else {
                    continue;
                };
                seen.insert(j);
                let crossed = on_path(lines, sides, *line, *before, *after);
                if inside.has(i) != crossed {
                    inside.insert(j);
                }
                open.push(j);
            }
        }
        Cells { cells, inside }
    }

    /// The cells of a set on one side of a line.
    fn clip(&self, set: &Set, line: usize, left: bool) -> Set {
        let mut out = Set::new(self.cells.len());
        for i in set.iter() {
            if self.cells.get(i).is_some_and(|c| c.left.has(line) == left) {
                out.insert(i);
            }
        }
        out
    }

    /// The connected components of a set of cells: connected through edges, not through corners.
    fn components(&self, set: &Set) -> Vec<Set> {
        let mut seen = Set::new(self.cells.len());
        let mut out = Vec::new();
        for start in set.iter() {
            if seen.has(start) {
                continue;
            }
            let mut found = Set::new(self.cells.len());
            let mut open = vec![start];
            seen.insert(start);
            while let Some(i) = open.pop() {
                found.insert(i);
                for j in self
                    .cells
                    .get(i)
                    .iter()
                    .flat_map(|c| &c.across)
                    .filter_map(|a| a.1)
                {
                    if set.has(j) && !seen.has(j) {
                        seen.insert(j);
                        open.push(j);
                    }
                }
            }
            out.push(found);
        }
        out
    }

    /// The lines that bound a connected set, each with the side the set is on, or None when the set is not convex: that
    /// is, when it lies on both sides of a line that bounds it.
    fn bounds(&self, set: &Set) -> Option<Vec<(usize, bool)>> {
        let mut lines = BTreeSet::new();
        for c in set.iter().filter_map(|i| self.cells.get(i)) {
            for (line, other) in &c.across {
                if !other.is_some_and(|o| set.has(o)) {
                    lines.insert((*line, c.left.has(*line)));
                }
            }
        }
        let convex = lines.iter().all(|(line, left)| {
            set.iter()
                .filter_map(|i| self.cells.get(i))
                .all(|c| c.left.has(*line) == *left)
        });
        convex.then(|| lines.into_iter().collect())
    }

    fn sort_out(
        &self,
        c: Set,
        convex: &mut BTreeMap<Set, Vec<(usize, bool)>>,
        pending: &mut BTreeSet<Set>,
    ) {
        if convex.contains_key(&c) || pending.contains(&c) {
            return;
        }
        match self.bounds(&c) {
            Some(bounds) => {
                convex.insert(c, bounds);
            }
            None => {
                pending.insert(c);
            }
        }
    }
}

/// Whether a closed path along `sides` runs along the stretch of `line` between where it crosses `from` and `to`, two
/// neighbours on it. A path that does so twice does not count as doing so.
fn on_path(lines: &Lines, sides: &[(usize, bool)], line: usize, from: usize, to: usize) -> bool {
    let before = sides.iter().cycle().skip(sides.len().saturating_sub(1));
    let after = sides.iter().cycle().skip(1);
    let times = sides
        .iter()
        .zip(before)
        .zip(after)
        .filter(|((s, _), _)| s.0 == line)
        .filter(|((_, prev), next)| {
            // Both ends of the stretch lie between the ends of the side, whichever way that runs.
            let between =
                |i: usize| lines.order(line, i, prev.0) * lines.order(line, i, next.0) <= 0;
            between(from) && between(to)
        })
        .count();
    times % 2 == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64) -> V2 {
        V2::new(x, y)
    }

    fn outline(points: &[(f64, f64)]) -> Vec<OutlineEdge> {
        points
            .iter()
            .map(|p| OutlineEdge::new(None, v(p.0, p.1), 3.0))
            .collect()
    }

    const L: [(f64, f64); 6] = [
        (0.0, 0.0),
        (12.0, 0.0),
        (12.0, 5.0),
        (4.0, 5.0),
        (4.0, 10.0),
        (0.0, 10.0),
    ];

    #[test]
    fn edges_within_t_on_of_one_line_share_it() {
        let spec = RoofSpec::new(RoofShape::Hip);
        let lines = |off: f64| {
            let o = outline(&[(0.0, 0.0), (6.0, off), (12.0, 0.0), (12.0, 5.0), (0.0, 5.0)]);
            let plan = Plan::new(InstId(1), &o, &spec, 0.75);
            (plan.lines.len(), plan.reflex_vertices().len())
        };
        assert_eq!(lines(0.0), (4, 0));
        // A bend of `off` leaves the far end of one edge twice that from the line of the other.
        assert_eq!(lines(0.45 * T_ON), (4, 0));
        assert_eq!(lines(-0.45 * T_ON), (4, 0));
        // Past the tolerance they are two lines, and a bend inward is a reflex vertex.
        assert_eq!(lines(0.55 * T_ON), (5, 1));
        assert_eq!(lines(-0.55 * T_ON), (5, 0));
    }

    #[test]
    fn the_cells_of_an_l() {
        let (o, spec) = (outline(&L), RoofSpec::new(RoofShape::Hip));
        let plan = Plan::new(InstId(1), &o, &spec, 0.75);
        let cells = plan.cells();
        // Three lines each way: 16 cells, of which three make the L.
        assert_eq!((plan.lines.len(), cells.cells.len()), (6, 16));
        assert_eq!(cells.inside.iter().count(), 3);
        assert_eq!(cells.components(&cells.inside).len(), 1);
        assert!(cells.bounds(&cells.inside).is_none());
        // Outside, the lines cut it off nowhere: one ring of cells.
        let mut outside = Set::new(16);
        (0..16)
            .filter(|i| !cells.inside.has(*i))
            .for_each(|i| outside.insert(i));
        assert_eq!(cells.components(&outside).len(), 1);
        let bounds: usize = cells
            .inside
            .iter()
            .map(|i| {
                let mut one = Set::new(16);
                one.insert(i);
                cells.bounds(&one).map_or(0, |b| b.len())
            })
            .sum();
        assert_eq!(bounds, 12);
    }

    #[test]
    fn cells_that_touch_at_a_corner_are_not_connected() {
        let (o, spec) = (outline(&L), RoofSpec::new(RoofShape::Hip));
        let plan = Plan::new(InstId(1), &o, &spec, 0.75);
        let cells = plan.cells();
        // The two arms of the L without the square they share meet only at (4,5).
        let arms = cells.inside.iter().filter(|i| {
            let mut one = Set::new(16);
            one.insert(*i);
            let sides = cells
                .bounds(&one)
                .and_then(|b| plan.polygon(&b))
                .unwrap_or_default();
            !sides.iter().any(|s| s.a == v(0.0, 0.0))
        });
        let mut both = Set::new(16);
        arms.for_each(|i| both.insert(i));
        assert_eq!(both.iter().count(), 2);
        assert_eq!(cells.components(&both).len(), 2);
    }

    /// Lines through these pairs of points; the box round them is lines `n` to `n + 3`.
    fn lines(ends: &[((f64, f64), (f64, f64))]) -> Lines {
        let ends: Vec<(V2, V2)> = ends
            .iter()
            .map(|(p, q)| (v(p.0, p.1), v(q.0, q.1)))
            .collect();
        Lines::new(&ends)
    }

    #[test]
    fn lines_know_how_they_cross() {
        let l = lines(&[
            ((0.0, 0.0), (8.0, 0.0)),
            ((2.0, -1.0), (2.0, 5.0)),
            ((6.0, 5.0), (6.0, -1.0)),
            ((0.0, 1.0), (8.0, 1.0)),
        ]);
        assert_eq!((l.turn(0, 1), l.turn(0, 2), l.turn(0, 3)), (1, -1, 0));
        // Where 0 and 1 cross, (2, 0): right of 3, right of 2 (which runs down at x = 6), and on 1 itself.
        assert_eq!((l.side(0, 1, 3), l.side(0, 1, 2)), (-1, -1));
        assert_eq!((l.side(1, 0, 3), l.side(0, 1, 1)), (-1, 0));
        // Along 0 line 2 comes after line 1; along 2, which runs down, line 0 comes after line 3.
        assert_eq!((l.order(0, 2, 1), l.order(0, 1, 2)), (1, -1));
        assert_eq!((l.order(2, 0, 3), l.order(2, 3, 0)), (1, -1));
        assert_eq!(l.order(0, 1, 1), 0);
    }

    #[test]
    fn a_line_through_a_corner_adds_none() {
        // The square with 0 to 3 round it, cut by its diagonal and by a line past one corner.
        let square = [
            ((0.0, 0.0), (2.0, 0.0)),
            ((2.0, 0.0), (2.0, 2.0)),
            ((2.0, 2.0), (0.0, 2.0)),
            ((0.0, 2.0), (0.0, 0.0)),
        ];
        let cut_by = |p, q| {
            let mut ends = square.to_vec();
            ends.push((p, q));
            lines(&ends).split(&[0, 1, 2, 3], 4)
        };
        let (left, right) = cut_by((0.0, 0.0), (2.0, 2.0));
        assert_eq!((left, right), (Some(vec![2, 3, 4]), Some(vec![0, 1, 4])));
        let (left, right) = cut_by((0.0, 1.0), (1.0, 1.0));
        assert_eq!(
            (left, right),
            (Some(vec![1, 2, 3, 4]), Some(vec![0, 1, 4, 3]))
        );
        // A line that only touches the corner leaves the square whole.
        assert_eq!(
            cut_by((-1.0, 1.0), (1.0, -1.0)),
            (Some(vec![0, 1, 2, 3]), None)
        );
        assert_eq!(
            cut_by((1.0, -1.0), (-1.0, 1.0)),
            (None, Some(vec![0, 1, 2, 3]))
        );
        // 100 nm past it, it cuts off a corner of that size.
        let (left, right) = cut_by((-1.0, 1.0 + 1e-7), (1.0, -1.0 + 1e-7));
        assert_eq!(
            (left.map(|l| l.len()), right.map(|r| r.len())),
            (Some(5), Some(3))
        );
    }

    /// Lines that nearly meet in one point, or nearly coincide, cut the plan into cells that fit together all the same:
    /// across every side of a cell there is another, whose side it is too.
    #[test]
    fn cells_fit_together_whatever_the_lines() {
        for off in [3e-8, 1e-6, 1e-4, 0.5] {
            let l = lines(&[
                ((0.0, 0.0), (9.0, 0.0)),
                ((0.0, off), (9.0, -off)),
                ((3.0, -1.0), (3.0 + off, 5.0)),
                ((3.0, 5.0), (3.0, 0.0)),
                ((0.0, -3.0), (6.0, 3.0 + off)),
                ((6.0, -3.0), (0.0, 3.0)),
            ]);
            let c = Cells::of(&l, &[]);
            assert_eq!(c.inside.iter().count(), 0);
            for (i, cell) in c.cells.iter().enumerate() {
                for (line, other) in cell.across.iter().filter(|a| a.0 < l.own) {
                    let other = other.and_then(|j| c.cells.get(j)).expect("a cell across");
                    assert!(other.across.contains(&(*line, Some(i))), "offset {off}");
                }
            }
        }
    }

    #[test]
    fn a_wall_a_little_out_of_line_makes_no_gap() {
        // Two arms whose ends are `off` out of line, and a middle corner that all but lies on a third line.
        for off in [1e-7, 1e-6, 4.6e-6, 1e-5, 1e-4, 1e-3] {
            let o = outline(&[
                (0.0, 0.0),
                (2.0, 0.0),
                (2.0, 3.0),
                (3.0, 3.0),
                (3.0, 0.0),
                (8.0, off),
                (8.0, 7.0),
                (3.0 - 30.0 * off, 7.0),
                (3.0, 6.0),
                (2.0, 6.0),
                (0.0, 6.0 + 2.0 * off),
            ]);
            let spec = RoofSpec::new(RoofShape::Hip);
            let plan = Plan::new(InstId(1), &o, &spec, 0.75);
            let pieces = plan.pieces(&plan.reflex_vertices()).unwrap();
            // The point beside the slanted wall is in one of them.
            let q = v(3.0 - 10.0 * off, 6.9);
            assert!(pieces
                .iter()
                .any(|p| p.iter().all(|s| plan.along(s).dist(q) >= 0.0)));
        }
    }

    #[test]
    fn the_half_span_of_a_piece_is_its_inradius() {
        let spec = RoofSpec::new(RoofShape::Mansard);
        for (points, want) in [
            (vec![(0.0, 0.0), (12.0, 0.0), (12.0, 8.0), (0.0, 8.0)], 4.0),
            (vec![(0.0, 0.0), (3.0, 0.0), (0.0, 4.0)], 1.0),
            (vec![(0.0, 0.0), (8.0, 0.0), (8.0, 8.0), (0.0, 8.0)], 4.0),
        ] {
            let o = outline(&points);
            let plan = Plan::new(InstId(1), &o, &spec, 3.0);
            assert!((plan.inradius(&plan.whole()) - want).abs() < 1e-12);
        }
    }

    #[test]
    fn sets_compare_whatever_their_length() {
        let mut a = Set::new(3);
        a.insert(1);
        let mut b = Set::new(130);
        b.insert(1);
        b.insert(129);
        assert!(a.within(&b) && !b.within(&a));
        assert!(b.within(&a.or(&b)) && Set::default().within(&a));
        assert_eq!(b.iter().collect::<Vec<_>>(), [1, 129]);
    }
}
