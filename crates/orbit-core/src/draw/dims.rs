//! Work package: Drawings. Implements dimensions: chains, rounding, closing and the coverage pass (13.7).
//!
//! `chains` makes the automatic dimensions of a plan. It works in the plan's own two axes, along and square to its longest
//! wall, on three things:
//!
//! - the **members** at the height of the cut: walls, glazing runs and obstacles, as they were before openings were cut
//!   from them (`Body::shell`), each as convex pieces;
//! - **bands**: along an axis, the lines through the plan that meet the same edges, with the stretches of solid on them. The
//!   outline that a side of the building shows, and which walls a chain would cross, are both read off the bands;
//! - the **final cells**, where the end of a dimension is found again: the face plane it ends on (`Feature::Face`), else a
//!   vertex, else nothing (`Feature::Nominal`). A length is measured between those, as the checker does (13.10).
//!
//! What the spec leaves open:
//!
//! - The parent of a chain member is its place in `Drawing::prims`.
//! - A run of the openings tier over a face without openings would repeat the dimension outside it, and is left out like a
//!   tier that would.
//! - A chain through the building has no overall drawn beside it. It closes to its own length, rounded once.
//! - A wall end that is free is dimensioned like a face: a stub is located along its length as well.
//! - A chain through the building keeps clear of doors and windows where it can, and one that meets nothing but
//!   free-standing structure is tied to the corners of the building.

use std::collections::{BTreeMap, BTreeSet};

use orbit_base::bundle::{CellAddr, FaceAddr};
use orbit_base::draw::{DimValue, Drawing, Feature, Prim2};
use orbit_base::units::{LengthFormat, UnitPolicy, UnitSystem};

use crate::draw::author;
use crate::draw::plan::points;
use crate::draw::source::{DrawModel, DrawOpening};
use crate::draw::svg::{text_width_mm, TEXT_MM};
use crate::draw::view::{Measure, View, ViewDef, ViewKind};
use crate::ids::InstId;
use crate::kernel::poly::pairs;
use crate::kernel::{Cell, Solid};
use crate::num::{from_lattice, Plane, MIN_FEATURE, TOL, T_IN, T_ON, V2, V3};

/// From the outermost building geometry on a side to the first dimension line, on paper (13.7).
pub const FIRST_TIER_MM: f64 = 12.0;
/// Between two tiers, on paper (13.7).
pub const TIER_MM: f64 = 8.0;
/// "To at most eight chains per axis" (13.7).
const CHAINS_MAX: usize = 8;
/// How far a direction may be off an axis: `V2` components of unit normals.
const SQUARE: f64 = 1.0e-6;
/// The turn between two facets up to which they are one curved face: 30 degrees.
const FACET_TURN: f64 = std::f64::consts::FRAC_PI_6;

// ---- Rounding ----

/// One dimension of a run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub metres: f64,
    /// from jamb to jamb of one opening
    pub opening: bool,
}

/// "Chains close, top down, and equal lengths print equal": the segments in whole quanta, summing to `total`. Each is
/// rounded on its own; if the sum misses by k, k segments are moved one quantum back, "chosen by how far their own rounding
/// went in the offending direction, wall segments before openings (an opening is moved only when no wall segment
/// qualifies) and the later segment first on a tie". Section 13.7.
pub fn close(run: &[Segment], total: i64, by: &LengthFormat) -> Vec<i64> {
    // Two lengths this close went equally far: position moves each by a step or two of the lattice.
    let tie = 2.0 * T_ON;
    let mut quanta: Vec<i64> = run.iter().map(|s| by.quanta(s.metres)).collect();
    let miss = quanta.iter().sum::<i64>() - total;
    let step = miss.signum();
    let went: Vec<f64> = run
        .iter()
        .zip(&quanta)
        .map(|(s, n)| (*n as f64 * by.quantum() - s.metres) * step as f64)
        .collect();
    let mut moved = vec![false; run.len()];
    for _ in 0..miss.unsigned_abs() {
        if moved.iter().all(|m| *m) {
            // Only a total that is not the length of the run gets here.
            moved.iter_mut().for_each(|m| *m = false);
        }
        let farthest = |of: &dyn Fn(&Segment, f64) -> bool| {
            let free = || {
                let all = run.iter().zip(&went).zip(&moved).enumerate();
                all.filter(|(_, ((s, w), m))| !**m && of(s, **w))
                    .map(|(i, ((_, w), _))| (i, *w))
            };
            let most = free().map(|(_, w)| w).fold(f64::NEG_INFINITY, f64::max);
            free().filter(|(_, w)| *w >= most - tie).last()
        };
        let found = farthest(&|s, w| !s.opening && w > tie)
            .or_else(|| farthest(&|s, w| s.opening && w > tie))
            .or_else(|| farthest(&|s, _| !s.opening))
            .or_else(|| farthest(&|_, _| true));
        let Some((i, _)) = found else { break };
        if let (Some(n), Some(m)) = (quanta.get_mut(i), moved.get_mut(i)) {
            *n -= step;
            *m = true;
        }
    }
    quanta
}

/// A whole number of quanta as it is printed.
pub(crate) fn printed(quanta: i64, by: &LengthFormat) -> DimValue {
    DimValue {
        system: by.system,
        quantum: by.quantum(),
        quanta,
        text: by.print_quanta(quanta),
    }
}

// ---- The plan in its own axes ----

/// A point in the plan's axes. Everything here is said of one axis, 0 or 1, and `1 - axis` is the other.
type Q = [f64; 2];

#[derive(Clone, Copy, Debug, PartialEq)]
enum What {
    /// a wall or a glazing run
    Wall,
    Obstacle,
    /// The floor of a level without walls: its edges are what the sides show, and all else stands on it.
    Slab,
}

#[derive(Clone, Debug)]
struct Piece {
    member: InstId,
    what: What,
    /// convex
    ring: Vec<Q>,
}

/// A vertical face of a final cell.
#[derive(Clone, Debug)]
struct Side {
    addr: FaceAddr,
    member: InstId,
    n: Q,
    d: f64,
    lo: Q,
    hi: Q,
    crosses: bool,
}

#[derive(Clone, Debug)]
struct Vertex {
    of: (CellAddr, u16),
    member: InstId,
    at: Q,
}

/// A door, a window or an opening of the storey, along one of the axes.
#[derive(Clone, Debug)]
struct Gap {
    inst: InstId,
    host: InstId,
    axis: usize,
    jambs: [f64; 2],
    /// of the faces of its host, across the axis
    faces: [f64; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Role {
    Wall,
    Obstacle,
    Floor,
    Other,
}

struct Plan {
    axes: [V2; 2],
    /// the height of the cut
    z: f64,
    pieces: Vec<Piece>,
    sides: Vec<Side>,
    verts: Vec<Vertex>,
    gaps: Vec<Gap>,
}

/// Where a dimension ends.
#[derive(Clone, Debug)]
struct Stop {
    at: Q,
    feature: Feature,
    /// the openings this is a jamb of
    jambs: Vec<InstId>,
}

/// One end of a stretch of solid.
#[derive(Clone, Copy, Debug)]
struct End {
    at: f64,
    /// Whether the edge is square to the line.
    square: bool,
    /// How `at` changes from line to line.
    slope: f64,
    /// Whether it is open beyond.
    open: bool,
    /// the face it is on, in `Bands::faces`, when it is square and open
    face: Option<usize>,
}

#[derive(Clone, Copy, Debug)]
struct Span {
    member: InstId,
    what: What,
    /// Which stretch of its member this is, in `Bands::legs`: the lines before it that met the same two edges are on it too.
    leg: usize,
    ends: [End; 2],
}

/// The lines along an axis from one coordinate across it to another.
#[derive(Clone, Debug)]
struct Band {
    from: f64,
    to: f64,
    /// one for each member it crosses, in order along the line
    spans: Vec<Span>,
}

/// A face square to the axis, whatever walls it is made of.
#[derive(Clone, Copy, Debug)]
struct Face {
    end: usize,
    at: f64,
    from: f64,
    to: f64,
    located: bool,
}

struct Bands {
    axis: usize,
    bands: Vec<Band>,
    faces: Vec<Face>,
    /// the faces of each stretch of a member
    legs: Vec<BTreeSet<usize>>,
}

/// A piece of what a side of the building shows.
#[derive(Clone, Debug)]
struct Front {
    from: f64,
    to: f64,
    /// at `from` and at `to`
    depth: [f64; 2],
    square: bool,
    slope: f64,
    members: BTreeSet<InstId>,
}

/// What a cell is part of, as far as dimensions care: the outermost wall or glazing run, else the outermost block when it is
/// an object, so the box that a window's frame is made of is no obstacle.
fn member_of(model: &DrawModel, inst: InstId) -> (InstId, Role) {
    let mut out = (inst, Role::Other);
    if model.is_site(inst) {
        return out;
    }
    for (id, about) in model.lineage(inst) {
        out = match (&*about.class, out.1) {
            ("wall" | "glazing", _) => (id, Role::Wall),
            (_, Role::Wall) => out,
            ("object", _) => (id, Role::Obstacle),
            ("floor", _) => (id, Role::Floor),
            ("door" | "window" | "skylight" | "opening" | "stair" | "railing" | "roof", _)
            | ("fixture" | "divider", _) => (id, Role::Other),
            _ => out,
        };
    }
    out
}

/// The openings a plan shows: those of its storey (4.1).
fn openings<'a>(
    model: &'a DrawModel,
    def: &'a ViewDef,
    level: InstId,
) -> impl Iterator<Item = &'a DrawOpening> {
    model.openings.iter().filter(move |o| {
        let about = model.insts.get(&o.inst);
        about.is_some_and(|i| i.storeys.contains(&level))
            && !model.is_hidden(o.inst)
            && model.selects(&def.show, o.inst)
    })
}

pub(crate) fn hull(mut pts: Vec<Q>) -> Vec<Q> {
    pts.sort_by(|p, q| p[0].total_cmp(&q[0]).then(p[1].total_cmp(&q[1])));
    let half = |pts: &mut dyn Iterator<Item = &Q>| {
        let mut out: Vec<Q> = Vec::new();
        for p in pts {
            while let [.., a, b] = out.as_slice() {
                let turn = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
                if turn > 0.0 {
                    break;
                }
                out.pop();
            }
            out.push(*p);
        }
        out.pop();
        out
    };
    let mut ring = half(&mut pts.iter());
    ring.extend(half(&mut pts.iter().rev()));
    ring
}

fn is_square(a: Q, b: Q) -> bool {
    (a[0] - b[0]).abs() <= T_IN || (a[1] - b[1]).abs() <= T_IN
}

/// The two axes of a plan: x along its longest wall, or the axis square to that which is nearer to the sheet's x.
fn axes(model: &DrawModel, view: &View) -> [V2; 2] {
    // The planes of the walls, with how far each reaches along itself.
    let mut found: Vec<(InstId, Plane, f64, f64)> = Vec::new();
    let mut other: Vec<(InstId, Plane, f64, f64)> = Vec::new();
    for c in model.bodies.iter().flat_map(|b| &b.shell) {
        if !view.shown.contains(&c.tag.inst) {
            continue;
        }
        let (member, role) = member_of(model, c.tag.inst);
        let list = match role {
            Role::Wall => &mut found,
            Role::Floor | Role::Obstacle => &mut other,
            Role::Other => continue,
        };
        for (f, plane) in c.sides().filter(|(_, p)| p.n.z.abs() <= SQUARE) {
            let along = plane.n.xy().perp();
            let ring = c.ring(f).map(|v| along.dot(v.to_v3().xy()));
            let (lo, hi) = ring.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| {
                (lo.min(t), hi.max(t))
            });
            let same = list.iter_mut().find(|(m, p, _, _)| {
                *m == member && (p.n - plane.n).length() <= SQUARE && (p.d - plane.d).abs() <= T_IN
            });
            match same {
                Some((_, _, from, to)) => (*from, *to) = (from.min(lo), to.max(hi)),
                None => list.push((member, *plane, lo, hi)),
            }
        }
    }
    let list = if found.is_empty() { other } else { found };
    let mut best: Option<(InstId, f64, V2)> = None;
    for (member, plane, lo, hi) in list {
        let is_longer = best.is_none_or(|(m, l, _)| {
            hi - lo > l + TOL || ((hi - lo - l).abs() <= TOL && member < m)
        });
        if is_longer {
            best = Some((member, hi - lo, plane.n.xy()));
        }
    }
    let n = best.map_or(V2::new(0.0, 1.0), |(_, _, n)| n);
    let quarters = [n, n.perp(), -n, -n.perp()];
    // At 45 degrees noise must not choose.
    let nearest = |d: &V2| d.x > 0.0 && d.y > -d.x * (1.0 - SQUARE) && d.y <= d.x * (1.0 + SQUARE);
    let x = quarters
        .into_iter()
        .find(nearest)
        .unwrap_or(V2::new(1.0, 0.0));
    let x = x + V2::ZERO;
    [x, x.perp() + V2::ZERO]
}

impl Plan {
    fn new(model: &DrawModel, def: &ViewDef, view: &View, level: InstId, axes: [V2; 2]) -> Plan {
        let z = view.projection.cut.map_or(0.0, |p| p.d);
        let floor = model.levels.iter().find(|l| l.inst == level);
        let floor = floor.map_or(z, |l| l.elev);
        let mut plan = Plan {
            axes,
            z,
            pieces: Vec::new(),
            sides: Vec::new(),
            verts: Vec::new(),
            gaps: Vec::new(),
        };
        let seen = |c: &Cell| view.shown.contains(&c.tag.inst);
        let mut cells: BTreeMap<InstId, (Role, Vec<&Cell>)> = BTreeMap::new();
        for body in model.bodies {
            let gross = if body.shell.is_empty() {
                &body.cells
            } else {
                &body.shell
            };
            for c in gross.iter().filter(|c| seen(c)) {
                let (member, role) = member_of(model, c.tag.inst);
                if role != Role::Other {
                    let of = cells.entry(member).or_insert((role, Vec::new()));
                    of.1.push(c);
                }
            }
        }
        let is_here = |i: &InstId| {
            let about = model.insts.get(i);
            about.is_some_and(|a| a.storeys.contains(&level))
        };
        let mut floors = Vec::new();
        for (member, (role, cells)) in &cells {
            let reach = cells.iter().map(|c| c.extent(V3::Z));
            let (low, high) = reach.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (a, b)| {
                (lo.min(a), hi.max(b))
            });
            let crosses = |c: &Cell| {
                let (lo, hi) = c.extent(V3::Z);
                hi > z + T_ON && lo <= z + T_ON
            };
            let is_cut = cells.iter().any(|c| crosses(c));
            let at = match role {
                Role::Wall if is_cut => z,
                // A low wall is seen on the plan, and one that is over the cut is not.
                Role::Wall if high <= z && high > floor + MIN_FEATURE && is_here(member) => {
                    (low.max(floor) + high) / 2.0
                }
                // "That pass through the band from 100 mm to 1 m above the floor" (4.7).
                Role::Obstacle if low < floor + 1.0 && high > floor + 0.1 => {
                    if is_cut {
                        z
                    } else {
                        (low.max(floor + 0.1) + high.min(floor + 1.0)) / 2.0
                    }
                }
                Role::Floor if is_here(member) => (low + high) / 2.0,
                _ => continue,
            };
            let mut rings: Vec<(&Cell, Vec<Q>)> = Vec::new();
            for c in cells {
                let of = Solid {
                    cells: vec![(*c).clone()],
                };
                for piece in of.section(&Plane { n: V3::Z, d: at }).pieces {
                    let point =
                        |p: &[i64; 2]| plan.local(V2::new(from_lattice(p[0]), from_lattice(p[1])));
                    rings.push((c, piece.iter().map(point).collect()));
                }
            }
            let class = |c: &Cell| model.insts.get(&c.tag.inst).map(|i| i.class.clone());
            let is_run = |c: &Cell| class(c).is_some_and(|c| &*c == "glazing");
            let mut runs: BTreeMap<(InstId, u16), Vec<Q>> = BTreeMap::new();
            let mut out = Vec::new();
            let all: Vec<Q> = rings.iter().flat_map(|(_, r)| r.clone()).collect();
            for (c, ring) in rings {
                // A run of mullions and panes is one bar: its cells carry the run as their part (2.3).
                if is_run(c) {
                    let run = runs.entry((c.tag.inst, c.tag.part)).or_default();
                    run.extend(ring);
                } else {
                    out.push(ring);
                }
            }
            out.extend(runs.into_values().map(hull));
            if *role == Role::Obstacle {
                let round = hull(all);
                if !pairs(&round).all(|(a, b)| is_square(a, b)) {
                    // A round or a turned one is located by how far it reaches.
                    let (lo, hi) = extent(&round);
                    out = vec![vec![lo, [hi[0], lo[1]], hi, [lo[0], hi[1]]]];
                }
            }
            let list = if *role == Role::Floor {
                &mut floors
            } else {
                &mut plan.pieces
            };
            list.extend(out.into_iter().filter(|r| r.len() > 2).map(|ring| Piece {
                member: *member,
                what: match role {
                    Role::Wall => What::Wall,
                    Role::Obstacle => What::Obstacle,
                    _ => What::Slab,
                },
                ring,
            }));
        }
        // "Where the level has no enclosing member on that side, the edges of its floor slabs and the faces of
        // free-standing structure."
        if !plan.pieces.iter().any(|p| p.what == What::Wall) {
            plan.pieces.extend(floors);
        }
        let members: BTreeSet<InstId> = plan.pieces.iter().map(|p| p.member).collect();
        for (b, body) in model.bodies.iter().enumerate() {
            for (i, c) in body.cells.iter().enumerate().filter(|(_, c)| seen(c)) {
                let (member, _) = member_of(model, c.tag.inst);
                if members.contains(&member) {
                    plan.take(CellAddr::Body(b as u32, i as u32), c, member);
                }
            }
        }
        for o in openings(model, def, level) {
            plan.gaps.extend(plan.gap(model, o));
        }
        plan
    }

    fn local(&self, p: V2) -> Q {
        self.axes.map(|a| a.dot(p))
    }

    fn world(&self, q: Q) -> V2 {
        let [x, y] = self.axes;
        x * q[0] + y * q[1]
    }

    /// The faces and corners of a final cell.
    fn take(&mut self, addr: CellAddr, c: &Cell, member: InstId) {
        let (low, high) = c.extent(V3::Z);
        let crosses = high > self.z + T_ON && low <= self.z + T_ON;
        for (i, (f, plane)) in c.sides().enumerate() {
            if plane.n.z.abs() > SQUARE {
                continue;
            }
            let ring: Vec<Q> = c.ring(f).map(|v| self.local(v.to_v3().xy())).collect();
            let (lo, hi) = extent(&ring);
            self.sides.push(Side {
                addr: FaceAddr(addr, i as u16),
                member,
                n: self.local(plane.n.xy()),
                d: plane.d,
                lo,
                hi,
                crosses,
            });
        }
        let verts = c.verts.iter().enumerate();
        self.verts.extend(verts.map(|(i, v)| Vertex {
            of: (addr, i as u16),
            member,
            at: self.axes.map(|a| a.dot(v.to_v3().xy())),
        }));
    }

    /// An opening, when it is along an axis.
    fn gap(&self, model: &DrawModel, o: &DrawOpening) -> Option<Gap> {
        let (at, x, y) = (
            self.local(o.frame.origin.xy()),
            self.local(o.frame.x.xy()),
            self.local(o.frame.y.xy()),
        );
        let axis = (0..2).find(|a| x[1 - a].abs() <= SQUARE)?;
        let sorted = |a: f64, b: f64| [a.min(b), a.max(b)];
        Some(Gap {
            inst: o.inst,
            host: member_of(model, o.host).0,
            axis,
            jambs: sorted(at[axis], at[axis] + x[axis] * o.width),
            faces: sorted(at[1 - axis], at[1 - axis] + y[1 - axis] * o.depth),
        })
    }

    /// The feature a dimension along an axis ends on at a place: a face square to the axis that stands there, else a vertex,
    /// and of a named member else the nearest of its faces and vertices in line with the place.
    fn stop(&self, axis: usize, at: Q, member: Option<InstId>) -> Stop {
        let other = 1 - axis;
        let near = |t: f64| if t <= T_IN { 0.0 } else { t };
        let is_of = |m: InstId| member.is_none_or(|of| of == m);
        let mut face: Option<(f64, bool, Q, &Side)> = None;
        for s in &self.sides {
            if !is_of(s.member) || s.n[other].abs() > SQUARE {
                continue;
            }
            let across = at[other].clamp(s.lo[other], s.hi[other]);
            let along = (s.d - s.n[other] * across) / s.n[axis];
            let away = near((across - at[other]).abs());
            if (along - at[axis]).abs() > T_IN {
                continue;
            }
            // One that the plan cuts before one that is over or under it.
            let better = |(a, crosses, _, _): &(f64, bool, Q, &Side)| {
                away < *a || (away == *a && s.crosses && !crosses)
            };
            if face.as_ref().is_none_or(better) {
                let mut place = at;
                (place[axis], place[other]) = (along, across);
                face = Some((away, s.crosses, place, s));
            }
        }
        let mut vertex: Option<(f64, &Vertex)> = None;
        for v in self.verts.iter().filter(|v| is_of(v.member)) {
            let away = near((v.at[other] - at[other]).abs());
            let is_in_line = (v.at[axis] - at[axis]).abs() <= T_IN;
            if is_in_line && vertex.as_ref().is_none_or(|(a, _)| away < *a) {
                vertex = Some((away, v));
            }
        }
        let reach = if member.is_some() { f64::INFINITY } else { 0.0 };
        let face = face.filter(|(away, ..)| *away <= reach);
        let vertex = vertex.filter(|(away, _)| *away <= reach);
        let (at, feature) = match (face, vertex) {
            (Some((a, _, at, s)), v) if v.is_none_or(|(b, _)| a <= b) => {
                (at, Feature::Face(s.addr))
            }
            (_, Some((_, v))) => (v.at, Feature::Vertex(v.of.0, v.of.1)),
            _ => {
                let owner = member.unwrap_or_default();
                let point = self.world(at).with_z(self.z);
                (at, Feature::Nominal(point, owner))
            }
        };
        Stop {
            at,
            feature,
            jambs: Vec::new(),
        }
    }

    /// The jambs of an opening, or its centre, at one of the faces of its host.
    fn gap_stops(&self, g: &Gap, face: f64, measure: Measure) -> Vec<Stop> {
        let [lo, hi] = g.jambs.map(|jamb| {
            let mut at = [face; 2];
            at[g.axis] = jamb;
            self.stop(g.axis, at, Some(g.host))
        });
        match measure {
            Measure::Edges => [lo, hi]
                .map(|s| Stop {
                    jambs: vec![g.inst],
                    ..s
                })
                .into(),
            Measure::Centres => vec![Stop {
                at: [0, 1].map(|a| (at(&lo.at, a) + at(&hi.at, a)) / 2.0),
                feature: Feature::Mid(Box::new(lo.feature), Box::new(hi.feature)),
                jambs: Vec::new(),
            }],
        }
    }

    fn bands(&self, axis: usize, of: impl Fn(&Piece) -> bool) -> Bands {
        let other = 1 - axis;
        let pieces: Vec<&Piece> = self.pieces.iter().filter(|p| of(p)).collect();
        let mut cuts: Vec<f64> = pieces
            .iter()
            .flat_map(|p| p.ring.iter().map(|q| q[other]))
            .collect();
        let gaps = self.gaps.iter().filter(|g| g.axis == other);
        cuts.extend(gaps.flat_map(|g| g.jambs));
        cuts.sort_by(f64::total_cmp);
        let mut out = Bands {
            axis,
            bands: Vec::new(),
            faces: Vec::new(),
            legs: Vec::new(),
        };
        for (from, to) in cuts.iter().zip(cuts.iter().skip(1)) {
            if to - from <= TOL {
                continue;
            }
            let middle = (from + to) / 2.0;
            let spans = pieces.iter().filter_map(|p| {
                let ends = crossing(&p.ring, axis, middle)?;
                Some(Span {
                    member: p.member,
                    what: p.what,
                    leg: 0,
                    ends,
                })
            });
            let mut band = Band {
                from: *from,
                to: *to,
                spans: joined(spans.collect()),
            };
            out.place(&mut band);
            out.bands.push(band);
        }
        out
    }

    /// What the building shows to one side: along `axis`, seen from the low or the high end of the other one.
    fn front(&self, axis: usize, end: usize) -> Vec<Front> {
        // "The faces of free-standing structure" as well, where nothing encloses the level.
        let has_walls = self.pieces.iter().any(|p| p.what == What::Wall);
        let across = self.bands(1 - axis, |p| !has_walls || p.what == What::Wall);
        let mut out: Vec<Front> = Vec::new();
        for band in &across.bands {
            let seen = band.spans.iter().map(|s| s.ends[end]);
            let nearest = |a: &End, b: &End| match end {
                0 => a.at.total_cmp(&b.at),
                _ => b.at.total_cmp(&a.at),
            };
            let Some(first) = seen.min_by(nearest) else {
                continue;
            };
            let half = first.slope * (band.to - band.from) / 2.0;
            let is_there = |s: &&Span| (s.ends[end].at - first.at).abs() <= T_IN;
            let front = Front {
                from: band.from,
                to: band.to,
                depth: [first.at - half, first.at + half],
                square: first.square,
                slope: first.slope,
                members: band
                    .spans
                    .iter()
                    .filter(is_there)
                    .map(|s| s.member)
                    .collect(),
            };
            let goes_on = |last: &Front| {
                let turn = libm::atan(front.slope) - libm::atan(last.slope);
                front.from - last.to <= TOL
                    && last.square == front.square
                    && (last.depth[1] - front.depth[0]).abs() <= TOL
                    && turn.abs() <= FACET_TURN
            };
            match out.last_mut() {
                Some(last) if goes_on(last) => {
                    last.to = front.to;
                    last.depth[1] = front.depth[1];
                    last.slope = front.slope;
                    last.members.extend(front.members);
                }
                _ => out.push(front),
            }
        }
        out
    }
}

fn at(q: &Q, axis: usize) -> f64 {
    q[axis]
}

fn extent(pts: &[Q]) -> (Q, Q) {
    let start = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    pts.iter().fold(start, |(lo, hi), p| {
        (
            [lo[0].min(p[0]), lo[1].min(p[1])],
            [hi[0].max(p[0]), hi[1].max(p[1])],
        )
    })
}

/// Where a line along an axis runs through a convex polygon.
fn crossing(ring: &[Q], axis: usize, across: f64) -> Option<[End; 2]> {
    let other = 1 - axis;
    let mut ends: Vec<End> = Vec::new();
    for (p, q) in pairs(ring) {
        if (p[other] < across) == (q[other] < across) {
            continue;
        }
        let slope = (q[axis] - p[axis]) / (q[other] - p[other]);
        let square = (q[axis] - p[axis]).abs() <= T_IN;
        ends.push(End {
            at: p[axis] + slope * (across - p[other]),
            square,
            slope: if square { 0.0 } else { slope },
            open: false,
            face: None,
        });
    }
    let lo = ends.iter().min_by(|a, b| a.at.total_cmp(&b.at))?;
    let hi = ends.iter().max_by(|a, b| a.at.total_cmp(&b.at))?;
    Some([*lo, *hi])
}

/// The stretches on a line, those of one member that touch made one, and each end marked that nothing else covers.
fn joined(mut spans: Vec<Span>) -> Vec<Span> {
    let order = |a: &Span, b: &Span| {
        let [p, q] = [a, b].map(|s| s.ends.map(|e| e.at));
        p[0].total_cmp(&q[0])
            .then(p[1].total_cmp(&q[1]))
            .then(a.member.cmp(&b.member))
    };
    spans.sort_by(order);
    let mut out: Vec<Span> = Vec::new();
    for s in spans {
        let last = out.iter_mut().rev().find(|o| o.member == s.member);
        match last {
            Some(o) if s.ends[0].at <= o.ends[1].at + TOL => {
                if s.ends[1].at > o.ends[1].at {
                    o.ends[1] = s.ends[1];
                }
            }
            _ => out.push(s),
        }
    }
    let covers = |i: usize, own: What, x: f64| {
        let mut others = out.iter().enumerate().filter(|(j, _)| *j != i);
        others.any(|(_, s)| {
            let is_beside = (s.what == What::Slab) == (own == What::Slab);
            is_beside && s.ends[0].at <= x && s.ends[1].at >= x
        })
    };
    let open: Vec<[bool; 2]> = out
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let [lo, hi] = s.ends.map(|e| e.at);
            // Just beyond the end, by more than a joint is wide.
            [
                !covers(i, s.what, lo - 2.0 * TOL),
                !covers(i, s.what, hi + 2.0 * TOL),
            ]
        })
        .collect();
    for (s, open) in out.iter_mut().zip(open) {
        for (e, open) in s.ends.iter_mut().zip(open) {
            e.open = open;
        }
    }
    out
}

impl Bands {
    /// Finds the face of each end of a band, going on from the bands before it.
    fn place(&mut self, band: &mut Band) {
        let before = self.bands.last().filter(|b| band.from - b.to <= TOL);
        for span in &mut band.spans {
            let goes_on = |s: &&Span| {
                let mut ends = s.ends.iter().zip(&span.ends);
                s.member == span.member && ends.all(|(a, b)| (a.at - b.at).abs() <= T_IN)
            };
            let last = before.and_then(|b| b.spans.iter().find(goes_on));
            span.leg = last.map_or(self.legs.len(), |s| s.leg);
            if last.is_none() {
                self.legs.push(BTreeSet::new());
            }
        }
        for span in &mut band.spans {
            for (i, end) in span.ends.iter_mut().enumerate() {
                if !(end.square && end.open) {
                    continue;
                }
                let goes_on = |f: &Face| {
                    f.end == i && (f.at - end.at).abs() <= T_IN && band.from <= f.to + TOL
                };
                end.face = self.faces.iter().position(goes_on);
                match end.face.and_then(|f| self.faces.get_mut(f)) {
                    Some(f) => f.to = f.to.max(band.to),
                    None => {
                        end.face = Some(self.faces.len());
                        self.faces.push(Face {
                            end: i,
                            at: end.at,
                            from: band.from,
                            to: band.to,
                            located: false,
                        });
                    }
                }
                if let Some(leg) = self.legs.get_mut(span.leg) {
                    leg.extend(end.face);
                }
            }
        }
    }

    /// Notes that a dimension along the axis ends here. It locates the face it ends on, and every face that goes on from that
    /// in one line, as that of a wall does that ends where another turns.
    fn locate(&mut self, stop: &Stop) {
        let (along, across) = (stop.at[self.axis], stop.at[1 - self.axis]);
        let (mut from, mut to) = (across, across);
        loop {
            let mut found = false;
            for f in self.faces.iter_mut().filter(|f| !f.located) {
                let touches = f.from <= to + TOL && f.to >= from - TOL;
                if touches && (f.at - along).abs() <= 2.0 * T_IN {
                    (f.located, found) = (true, true);
                    (from, to) = (from.min(f.from), to.max(f.to));
                }
            }
            if !found {
                return;
            }
        }
    }

    /// Whether a member still has to be located where a line crosses it: it has a face to be located by, and no dimension
    /// ends on one.
    fn is_missing(&self, s: &Span) -> bool {
        let faces = || self.legs.get(s.leg).into_iter().flatten();
        let is_located = |f: &usize| self.faces.get(*f).is_some_and(|f| f.located);
        faces().next().is_some() && !faces().any(is_located)
    }
}

// ---- Chains ----

/// The automatic dimensions of a plan.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dims {
    /// `Prim2::Dim` only. They go after the primitives of the drawing they were made for: a chain names its parent by its
    /// place there.
    pub prims: Vec<Prim2>,
    /// The walls, obstacles and openings no dimension locates (`W-DIM-UNLOCATED`), by their ids.
    pub unlocated: Vec<InstId>,
}

/// A dimension that others close to: its place in the drawing, and its quanta in each unit system.
type Parent = (u32, Vec<i64>);

struct Pen<'a> {
    view: &'a View,
    src: InstId,
    formats: Vec<LengthFormat>,
    /// the primitives of the drawing before the dimensions
    before: usize,
    chains: u32,
    prims: Vec<Prim2>,
    texts: Vec<Text>,
}

/// Where the number of a dimension is drawn along its axis, and half its width, in the model.
#[derive(Clone, Copy, Debug)]
struct Text {
    axis: usize,
    middle: f64,
    half: f64,
}

/// A chain through the building before it has its place: the lines it may be on, and its stops, each with the member it is
/// on or, for a corner of the building, none.
struct Planned {
    axis: usize,
    from: f64,
    to: f64,
    stops: Vec<(Stop, Option<InstId>)>,
}

impl Pen<'_> {
    /// Draws a run of dimensions along an axis, each from one stop to the next, with the dimension line at `line` across
    /// it. Without a parent a run is one dimension or closes to its own length.
    fn run(
        &mut self,
        plan: &Plan,
        axis: usize,
        stops: &[Stop],
        line: f64,
        parent: Option<&Parent>,
        chain: Option<(u32, u32)>,
    ) -> Vec<Parent> {
        let steps: Vec<(&Stop, &Stop)> = stops.iter().zip(stops.iter().skip(1)).collect();
        let run: Vec<Segment> = steps
            .iter()
            .map(|(a, b)| Segment {
                metres: b.at[axis] - a.at[axis],
                opening: a.jambs.iter().any(|j| b.jambs.contains(j)),
            })
            .collect();
        let length: f64 = run.iter().map(|s| s.metres).sum();
        let closed: Vec<Vec<i64>> = self
            .formats
            .iter()
            .enumerate()
            .map(|(i, by)| {
                let given = parent.and_then(|(_, quanta)| quanta.get(i).copied());
                close(&run, given.unwrap_or_else(|| by.quanta(length)), by)
            })
            .collect();
        let mut out = Vec::new();
        for (i, (a, b)) in steps.into_iter().enumerate() {
            let quanta: Vec<i64> = closed.iter().filter_map(|c| c.get(i).copied()).collect();
            let place = |s: &Stop| self.view.project(plan.world(s.at).with_z(plan.z));
            // Positive to the left of the way from a to b: the left of x is y, and of y it is -x.
            let left = if axis == 0 { 1.0 } else { -1.0 };
            let away = (line - a.at[1 - axis]) * left * 1000.0 * self.view.scale;
            let [x, y] = plan.axes;
            let index = (self.before + self.prims.len()) as u32;
            let values: Vec<DimValue> = quanta
                .iter()
                .zip(&self.formats)
                .map(|(n, by)| printed(*n, by))
                .collect();
            let width: f64 = values.iter().map(|v| text_width_mm(&v.text, TEXT_MM)).sum();
            self.texts.push(Text {
                axis,
                middle: (a.at[axis] + b.at[axis]) / 2.0,
                half: self.paper(width / 2.0 + 1.0),
            });
            self.prims.push(Prim2::Dim {
                a: place(a),
                b: place(b),
                ends: (a.feature.clone(), b.feature.clone()),
                axis: if axis == 0 { x } else { y }.with_z(0.0),
                line: away,
                values,
                chain: chain.map(|(id, first)| (id, first + i as u32, parent.map(|p| p.0))),
                src: self.src,
            });
            out.push((index, quanta));
        }
        out
    }

    fn chain(&mut self) -> u32 {
        self.chains += 1;
        self.chains - 1
    }

    /// The model length of a length on paper.
    fn paper(&self, mm: f64) -> f64 {
        mm / 1000.0 / self.view.scale
    }
}

/// What a module dimensions openings to: "the default is edges when the document's module is metric, centres when imperial".
pub fn measure(model: &DrawModel, def: &ViewDef) -> Measure {
    def.measure.unwrap_or(match model.document.module {
        UnitSystem::Metric => Measure::Edges,
        UnitSystem::Imperial => Measure::Centres,
    })
}

/// How far the building and its symbols reach on a plan, along each axis: what the first tier keeps clear of.
fn reach(model: &DrawModel, view: &View, drawn: &Drawing, plan: &Plan) -> (Q, Q) {
    let mut pts: Vec<Q> = Vec::new();
    for c in model.bodies.iter().flat_map(|b| &b.cells) {
        let is_building = view.shown.contains(&c.tag.inst) && !model.is_site(c.tag.inst);
        let is_drawn = view.above.is_none_or(|z| c.extent(V3::Z).0 < z);
        if is_building && is_drawn {
            pts.extend(c.verts.iter().map(|v| plan.local(v.to_v3().xy())));
        }
    }
    let symbols: BTreeSet<InstId> = drawn.symbols.iter().map(|(i, _, _)| *i).collect();
    for p in &drawn.prims {
        let src = match p {
            Prim2::Line { src, .. } | Prim2::Polyline { src, .. } | Prim2::Arc { src, .. } => src,
            _ => continue,
        };
        if symbols.contains(src) {
            pts.extend(points(p).into_iter().map(|p| plan.local(p)));
        }
    }
    extent(&pts)
}

/// The automatic chains of a plan (13.7): the exterior tiers of its four sides, chains through the building and along its
/// walls until everything is located, and what is left. Nothing for any other view, or for a plan with `dims: none`.
///
/// `drawn` is the view as `view::draw` made it, to which the dimensions are to be added.
pub fn chains(
    model: &DrawModel,
    def: &ViewDef,
    view: &View,
    drawn: &Drawing,
    units: &UnitPolicy,
) -> Dims {
    let ViewKind::Plan { level, .. } = def.kind else {
        return Dims::default();
    };
    if !def.dims {
        return Dims::default();
    }
    let plan = Plan::new(model, def, view, level, axes(model, view));
    let mut pen = Pen {
        view,
        src: def.inst,
        formats: std::iter::once(units.primary)
            .chain(units.secondary)
            .collect(),
        before: drawn.prims.len(),
        chains: 0,
        prims: Vec::new(),
        texts: Vec::new(),
    };
    let measure = measure(model, def);
    let mut covers = [0, 1].map(|axis| plan.bands(axis, |_| true));
    let mut found: BTreeSet<InstId> = BTreeSet::new();
    let (own, _) = author::runs(model, def, view);
    locate_by(&own, &plan, &mut covers, &mut found);
    let (lo, hi) = reach(model, view, drawn, &plan);

    let mut corners: [Vec<Stop>; 2] = [Vec::new(), Vec::new()];
    // South, east, north and west, when the plan's x is the sheet's.
    for (axis, end) in [(0, 0), (1, 1), (0, 1), (1, 0)] {
        let edge = if end == 0 { lo } else { hi }[1 - axis];
        let stops = exterior(&plan, &mut pen, axis, end, edge, measure, &mut found);
        for s in &stops {
            covers[axis].locate(s);
        }
        if corners[axis].is_empty() {
            corners[axis] = stops
                .first()
                .into_iter()
                .chain(stops.last())
                .cloned()
                .collect();
        }
    }
    let mut planned: Vec<Planned> = Vec::new();
    for (cover, corners) in covers.iter_mut().zip(&corners) {
        planned.extend(through(&plan, cover, corners));
    }
    pen.texts.clear();

    // Along the walls whose openings are still to be located: "each interior wall or glazing run with openings", and any
    // other that no side shows.
    for o in openings(model, def, level) {
        if found.contains(&o.inst) {
            continue;
        }
        match plan.gaps.iter().find(|g| g.inst == o.inst) {
            Some(g) => {
                for s in along_wall(&plan, &mut pen, g, measure, &mut found) {
                    covers[g.axis].locate(&s);
                }
            }
            None => {
                // A wall that is oblique to the plan is dimensioned along itself.
                let Some(x) = o.frame.x.xy().normalized() else {
                    continue;
                };
                let x = if x.x < -SQUARE || (x.x <= SQUARE && x.y < 0.0) {
                    -x
                } else {
                    x
                };
                let own = Plan::new(model, def, view, level, [x, x.perp()]);
                if let Some(g) = own.gaps.iter().find(|g| g.inst == o.inst) {
                    let before = pen.texts.len();
                    along_wall(&own, &mut pen, g, measure, &mut found);
                    pen.texts.truncate(before);
                }
            }
        }
    }

    settle(&plan, &mut pen, &planned);

    let ended = author::ended_on(&own).into_iter();
    let ended: BTreeSet<InstId> = ended.map(|i| member_of(model, i).0).collect();
    let mut unlocated: BTreeSet<InstId> = openings(model, def, level)
        .map(|o| o.inst)
        .filter(|i| !found.contains(i))
        .collect();
    for cover in &covers {
        for s in cover.bands.iter().flat_map(|b| &b.spans) {
            // Oblique where it is open, and with no face across the axis to locate it by.
            let is_oblique =
                s.ends.iter().any(|e| e.open) && s.ends.iter().all(|e| e.face.is_none());
            if cover.is_missing(s) || (is_oblique && !ended.contains(&s.member)) {
                unlocated.insert(s.member);
            }
        }
    }
    let mut dims = Dims {
        prims: pen.prims,
        unlocated: unlocated.into_iter().collect(),
    };
    if def.extent.is_some() {
        crop(model, def, view, level, &mut dims, drawn.prims.len());
    }
    dims
}

/// "An author dimension locates like any other" (13.7): the faces it ends on, and an opening when it ends on a jamb or on the
/// centre.
fn locate_by(
    own: &[author::Run],
    plan: &Plan,
    covers: &mut [Bands; 2],
    found: &mut BTreeSet<InstId>,
) {
    for r in own {
        let along = plan.local(r.axis.xy());
        for (axis, cover) in covers.iter_mut().enumerate() {
            if along[axis].abs() < 1.0 - SQUARE {
                continue;
            }
            for s in &r.stops {
                let at = plan.local(s.at.xy());
                cover.locate(&Stop {
                    at,
                    feature: s.feature.clone(),
                    jambs: Vec::new(),
                });
                for g in plan.gaps.iter().filter(|g| g.axis == axis) {
                    let [lo, hi] = g.jambs;
                    let is_at = [lo, (lo + hi) / 2.0, hi]
                        .iter()
                        .any(|x| (x - at[axis]).abs() <= 2.0 * T_IN);
                    let other = at[1 - axis];
                    if is_at && g.faces[0] - T_IN <= other && other <= g.faces[1] + T_IN {
                        found.insert(g.inst);
                    }
                }
            }
        }
    }
}

/// Of a plan with an extent of its own, only the runs that are whole within it are kept: part of a run would not sum to
/// anything. What is outside is not missed, and an opening inside is when the run that located it is gone.
fn crop(
    model: &DrawModel,
    def: &ViewDef,
    view: &View,
    level: InstId,
    dims: &mut Dims,
    before: usize,
) {
    let run = |i: usize, p: &Prim2| match p {
        Prim2::Dim {
            chain: Some((id, _, parent)),
            ..
        } => (1, *id, *parent),
        _ => (0, i as u32, None),
    };
    let mut cut = BTreeSet::new();
    for (i, p) in dims.prims.iter().enumerate() {
        if !points(p).iter().all(|q| view.extent.holds(*q)) {
            cut.insert(run(i, p));
        }
    }
    let kept: Vec<bool> = dims
        .prims
        .iter()
        .enumerate()
        .map(|(i, p)| !cut.contains(&run(i, p)))
        .collect();
    let place = |old: u32| {
        let i = (old as usize).checked_sub(before)?;
        let is_kept = kept.get(i).copied().unwrap_or(false);
        let earlier = kept.iter().take(i).filter(|k| **k).count();
        is_kept.then_some((before + earlier) as u32)
    };
    let prims = std::mem::take(&mut dims.prims);
    for (mut p, _) in prims.into_iter().zip(&kept).filter(|(_, k)| **k) {
        if let Prim2::Dim {
            chain: Some((_, _, parent)),
            ..
        } = &mut p
        {
            *parent = parent.and_then(place);
        }
        dims.prims.push(p);
    }

    let ends: Vec<(V2, V2)> = dims
        .prims
        .iter()
        .flat_map(|p| match p {
            Prim2::Dim { a, b, axis, .. } => vec![(*a, axis.xy()), (*b, axis.xy())],
            _ => Vec::new(),
        })
        .collect();
    let on = |o: &DrawOpening, t: f64| view.project(o.frame.origin + o.frame.x * (o.width * t));
    let mut left: BTreeSet<InstId> = dims.unlocated.iter().copied().collect();
    for o in openings(model, def, level) {
        let along = o.frame.x.xy();
        let is_there = |t: f64| {
            let p = on(o, t);
            let mut near = ends
                .iter()
                .filter(|(e, _)| (*e - p).length() <= o.depth + T_IN);
            near.any(|(e, u)| {
                u.dot(along).abs() > 1.0 - SQUARE && (*e - p).dot(along).abs() <= 2.0 * T_IN
            })
        };
        if !view.extent.holds(on(o, 0.5)) {
            left.remove(&o.inst);
        } else if ![0.0, 0.5, 1.0].into_iter().any(is_there) {
            left.insert(o.inst);
        }
    }
    left.retain(|i| {
        let is_opening = model.openings.iter().any(|o| o.inst == *i);
        let cells = model.bodies.iter().flat_map(|b| &b.shell);
        let mut own = cells.filter(|c| member_of(model, c.tag.inst).0 == *i);
        is_opening
            || own.any(|c| {
                let at = c.verts.iter().map(|v| view.project(v.to_v3()));
                at.into_iter().any(|p| view.extent.holds(p))
            })
    });
    dims.unlocated = left.into_iter().collect();
}

/// "Three tiers, outward: openings, faces with corners and jogs, overall", on one side: along `axis`, at the low or the high
/// end of the other one. Returns the stops of its faces.
fn exterior(
    plan: &Plan,
    pen: &mut Pen,
    axis: usize,
    end: usize,
    edge: f64,
    measure: Measure,
    found: &mut BTreeSet<InstId>,
) -> Vec<Stop> {
    let front = plan.front(axis, end);
    let out = if end == 0 { -1.0 } else { 1.0 };
    let mut corners: Vec<Q> = Vec::new();
    for f in &front {
        for (along, depth) in [(f.from, f.depth[0]), (f.to, f.depth[1])] {
            match corners.last_mut() {
                // Of two faces that meet in a jog, the corner of the one in front.
                Some(last) if along - last[0] < MIN_FEATURE / 2.0 => {
                    last[1] = if (depth - last[1]) * out > 0.0 {
                        depth
                    } else {
                        last[1]
                    };
                }
                _ => corners.push([along, depth]),
            }
        }
    }
    let faces: Vec<Stop> = corners
        .iter()
        .map(|[along, depth]| {
            let mut at = [*depth; 2];
            at[axis] = *along;
            plan.stop(axis, at, None)
        })
        .collect();
    let (Some(first), Some(last)) = (faces.first(), faces.last()) else {
        return faces;
    };

    // The openings of the side, by the run of the faces tier they are in.
    let mut runs: Vec<Vec<Stop>> = vec![Vec::new(); faces.len()];
    for g in plan.gaps.iter().filter(|g| g.axis == axis) {
        let shown = front.iter().find(|f| {
            f.square
                && f.members.contains(&g.host)
                && f.depth[0] >= g.faces[0] - TOL
                && f.depth[0] <= g.faces[1] + TOL
                && g.jambs[0] >= f.from - TOL
                && g.jambs[1] <= f.to + TOL
        });
        let Some(shown) = shown else { continue };
        let run = faces.iter().rposition(|s| s.at[axis] <= g.jambs[0] + TOL);
        if let Some(run) = run.and_then(|i| runs.get_mut(i)) {
            run.extend(plan.gap_stops(g, shown.depth[0], measure));
            found.insert(g.inst);
        }
    }
    let has_openings = runs.iter().any(|r| !r.is_empty());
    let has_faces = faces.len() > 2;
    let mut line = pen.paper(FIRST_TIER_MM);
    let mut place = |is_drawn: bool| {
        let at = edge + out * line;
        if is_drawn {
            line += pen.paper(TIER_MM);
        }
        at
    };
    let (openings_at, faces_at, overall_at) = (place(has_openings), place(has_faces), place(true));
    let ends = [first.clone(), last.clone()];
    let overall = pen.run(plan, axis, &ends, overall_at, None, None);
    let Some(overall) = overall.first() else {
        return faces;
    };
    let mut parents = vec![overall.clone()];
    if has_faces {
        let id = pen.chain();
        parents = pen.run(plan, axis, &faces, faces_at, Some(overall), Some((id, 0)));
    }
    if has_openings {
        let id = pen.chain();
        let mut position = 0;
        let spans = faces.iter().zip(faces.iter().skip(1));
        for (((a, b), run), parent) in spans.zip(runs).zip(&parents) {
            if run.is_empty() {
                continue;
            }
            let mut stops = vec![a.clone()];
            stops.extend(run);
            stops.push(b.clone());
            let stops = sorted(stops, axis);
            let made = pen.run(
                plan,
                axis,
                &stops,
                openings_at,
                Some(parent),
                Some((id, position)),
            );
            position += made.len() as u32;
        }
    }
    faces
}

/// Stops in order along an axis, and one for those at one place.
fn sorted(mut stops: Vec<Stop>, axis: usize) -> Vec<Stop> {
    stops.sort_by(|a, b| a.at[axis].total_cmp(&b.at[axis]));
    let mut out: Vec<Stop> = Vec::new();
    for s in stops {
        match out.last_mut() {
            Some(last) if s.at[axis] - last.at[axis] < MIN_FEATURE / 2.0 => {
                last.jambs.extend(s.jambs);
            }
            _ => out.push(s),
        }
    }
    out
}

/// A member that a line crosses, and the faces it enters and leaves it by.
type Crossed = (InstId, [Option<usize>; 2]);

/// "Across the building": chains along an axis until no line meets a member that is not located on it, "to at most eight
/// chains per axis".
fn through(plan: &Plan, cover: &mut Bands, corners: &[Stop]) -> Vec<Planned> {
    let axis = cover.axis;
    let mut out = Vec::new();
    // Whether the line runs through a door or a window and not through the wall.
    let is_gap = |s: &Span, across: f64| {
        plan.gaps.iter().any(|g| {
            g.axis != axis
                && g.host == s.member
                && g.jambs[0] < across
                && across < g.jambs[1]
                && g.faces[0] < s.ends[1].at
                && s.ends[0].at < g.faces[1]
        })
    };
    for _ in 0..CHAINS_MAX {
        // Each group of lines that cross the same faces of the same members, and how many of those are still to be located.
        let groups = |gaps_too: bool| {
            let mut out: Vec<(Vec<Crossed>, usize, f64, f64)> = Vec::new();
            for band in &cover.bands {
                let middle = (band.from + band.to) / 2.0;
                let crossed = band.spans.iter().filter(|s| gaps_too || !is_gap(s, middle));
                let crossed: Vec<&Span> = crossed.collect();
                let missing = crossed.iter().filter(|s| cover.is_missing(s)).count();
                let what: Vec<_> = crossed
                    .iter()
                    .map(|s| (s.member, s.ends.map(|e| e.face)))
                    .collect();
                match out.last_mut() {
                    Some((last, _, _, to)) if *last == what && band.from - *to <= TOL => {
                        *to = band.to;
                    }
                    _ => out.push((what, missing, band.from, band.to)),
                }
            }
            let most = out.iter().map(|g| g.1).max().filter(|n| *n > 0)?;
            let mut best: Option<(f64, f64)> = None;
            for (_, _, from, to) in out.iter().filter(|g| g.1 == most) {
                if best.is_none_or(|(f, t)| to - from > t - f + TOL) {
                    best = Some((*from, *to));
                }
            }
            best
        };
        let Some((from, to)) = groups(false).or_else(|| groups(true)) else {
            return out;
        };
        let across = (from + to) / 2.0;
        let is_on = |b: &&Band| b.from - TOL <= across && across <= b.to + TOL;
        let Some(band) = cover.bands.iter().find(is_on) else {
            return out;
        };

        // What is solid without a break, of however many members.
        let mut blocks: Vec<Vec<&Span>> = Vec::new();
        let mut reached = f64::NEG_INFINITY;
        for s in band.spans.iter().filter(|s| s.what != What::Slab) {
            match blocks.last_mut() {
                Some(last) if s.ends[0].at <= reached + TOL => last.push(s),
                _ => blocks.push(vec![s]),
            }
            reached = reached.max(s.ends[1].at);
        }
        let is_wall = |b: &Vec<&Span>| b.iter().any(|s| s.what == What::Wall);
        // The first and the last block enclose the building, unless they are free-standing.
        let inner = |i: usize, e: usize| {
            let is_outside = match e {
                0 => i == 0,
                _ => i + 1 == blocks.len(),
            };
            !is_outside || !blocks.get(i).is_some_and(is_wall)
        };
        let mut stops: Vec<(Stop, Option<InstId>)> = Vec::new();
        let mut add = |s: &Span, e: usize| {
            let end = s.ends[e];
            if end.face.is_some() {
                let mut at = [across; 2];
                at[axis] = end.at;
                let of = Some(s.member);
                stops.push((plan.stop(axis, at, of), of));
            }
        };
        for (i, block) in blocks.iter().enumerate() {
            for s in block {
                let is_in = [0, 1].map(|e| inner(i, e) && s.ends[e].face.is_some());
                let is_short = cover.is_missing(s) && !is_in.contains(&true);
                for e in [0, 1] {
                    // "From inside face to inside face of the exterior members", unless that would leave one out.
                    if is_in[e] || is_short {
                        add(s, e);
                    }
                }
            }
        }
        let is_tied = blocks.iter().any(is_wall);
        if !is_tied || stops.len() < 2 {
            stops.extend(corners.iter().map(|c| (c.clone(), None)));
        }
        let before = cover.faces.iter().filter(|f| f.located).count();
        for (s, _) in &stops {
            cover.locate(s);
        }
        out.push(Planned {
            axis,
            from,
            to,
            stops,
        });
        if cover.faces.iter().filter(|f| f.located).count() == before {
            // The ends were not found where the members say: the rest is reported.
            break;
        }
    }
    out
}

/// Draws the chains through the building: "at the midpoint of the widest" interval, or as near to it as the line does not
/// run through the number of a chain that crosses it. In a square room both numbers would stand where the lines cross.
fn settle(plan: &Plan, pen: &mut Pen, planned: &[Planned]) {
    let draw = |pen: &mut Pen, p: &Planned, across: f64| {
        let stops = p.stops.iter().map(|(stop, member)| match member {
            Some(m) => {
                let mut at = [across; 2];
                at[p.axis] = stop.at[p.axis];
                plan.stop(p.axis, at, Some(*m))
            }
            None => stop.clone(),
        });
        let stops = sorted(stops.collect(), p.axis);
        let id = pen.chain();
        pen.run(plan, p.axis, &stops, across, None, Some((id, 0)));
    };
    let middle = |p: &Planned| (p.from + p.to) / 2.0;
    // The numbers do not move with their line, so one pass finds them all.
    let (prims, chains) = (pen.prims.len(), pen.chains);
    for p in planned {
        draw(pen, p, middle(p));
    }
    pen.prims.truncate(prims);
    pen.chains = chains;
    let texts = std::mem::take(&mut pen.texts);
    let step = pen.paper(1.0);
    for p in planned {
        let is_free = |across: f64| {
            let mut crossing = texts.iter().filter(|t| t.axis != p.axis);
            crossing.all(|t| (across - t.middle).abs() >= t.half)
        };
        // Clear of the ends of the walls by some millimetres on paper.
        let width = p.to - p.from;
        let reach = (width / 2.0 - pen.paper(3.0)).max(width / 4.0);
        let away = (0..200).map(|i| f64::from(i) * step);
        let place = away
            .take_while(|d| *d <= reach)
            .flat_map(|d| [middle(p) + d, middle(p) - d])
            .find(|across| is_free(*across));
        draw(pen, p, place.unwrap_or_else(|| middle(p)));
    }
}

/// "Each interior wall or glazing run with openings gets one chain along it, from its end faces through the jambs or centres
/// of its openings, on the side with more room." Returns the two ends.
fn along_wall(
    plan: &Plan,
    pen: &mut Pen,
    g: &Gap,
    measure: Measure,
    found: &mut BTreeSet<InstId>,
) -> Vec<Stop> {
    let (axis, other) = (g.axis, 1 - g.axis);
    let line = |bands: Bands, across: f64| {
        let on = |b: &Band| b.from <= across && across <= b.to;
        bands.bands.into_iter().find(on)
    };
    let middle = |r: [f64; 2]| (r[0] + r[1]) / 2.0;
    let (depth, along) = (middle(g.faces), middle(g.jambs));
    let holds = |s: &&Span, x: f64| s.ends[0].at <= x + TOL && x <= s.ends[1].at + TOL;
    let wall = line(plan.bands(axis, |_| true), depth);
    let wall = wall.as_ref().and_then(|b| {
        let own = |s: &&Span| s.member == g.host && holds(s, along);
        b.spans.iter().find(own)
    });
    let Some(wall) = wall else { return Vec::new() };

    let across = line(plan.bands(other, |_| true), along);
    let mut room = [f64::INFINITY; 2];
    for s in across.iter().flat_map(|b| &b.spans) {
        if s.ends[1].at <= g.faces[0] + TOL {
            room[0] = room[0].min(g.faces[0] - s.ends[1].at);
        } else if s.ends[0].at >= g.faces[1] - TOL {
            room[1] = room[1].min(s.ends[0].at - g.faces[1]);
        }
    }
    let side = usize::from(room[1] > room[0] + TOL);
    let out = if side == 0 { -1.0 } else { 1.0 };
    let face = g.faces[side];
    let away = pen.paper(TIER_MM).min(room[side] / 2.0);

    let ends = wall.ends.map(|e| {
        let mut at = [face; 2];
        at[axis] = e.at;
        plan.stop(axis, at, Some(g.host))
    });
    let mut stops: Vec<Stop> = ends.to_vec();
    for o in &plan.gaps {
        let is_beside = o.axis == axis
            && o.host == g.host
            && o.faces[0] < depth
            && depth < o.faces[1]
            && holds(&wall, middle(o.jambs))
            && !found.contains(&o.inst);
        if is_beside {
            stops.extend(plan.gap_stops(o, face, measure));
            found.insert(o.inst);
        }
    }
    let id = pen.chain();
    let stops = sorted(stops, axis);
    pen.run(plan, axis, &stops, face + out * away, None, Some((id, 0)));
    ends.to_vec()
}
