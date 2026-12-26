//! Work package: Verification. Implements the stair measurements and the floor finder (12.3).
//!
//! Everything is read from the cells the stair row names: the heights of the walking surfaces from the top faces, the
//! nosing lines from their edges, and the two floors from the built skin of other blocks.

use libm::{atan2, sin};
use orbit_base::bundle::*;
use orbit_base::ids::InstId;
use orbit_base::num::{TOL, T_IN, V2, V3};
use orbit_base::rules::Measure;

use crate::bounds::{Fail, SIDE_MARGIN};
use crate::cells::{faces, mm, Cell3};
use crate::clip::{extent, Convex};
use crate::index::Index;
use crate::planes::height_at;

/// How far before the first nosing line, and beyond the arrival edge, a floor is looked for (12.3).
const PROBE: f64 = 0.100;

/// The walk line of a spiral runs 12 in from the narrow edge (7.2).
const WALK: f64 = 0.3048;

/// An up-facing face of a rail no longer than this along the travel is the cut of an end, and no part of its top.
const END: f64 = 0.100;

/// The deepest nosing a stair may have (errata, 7.4).
const DEEPEST_NOSING: f64 = 0.050;

type Cells<'a> = Vec<(CellAddr, &'a CellRow, &'a Cell3)>;

fn no(why: String) -> Fail {
    Fail::Refuted(why)
}

/// A number the registry limits, and what it is the measure of.
pub struct Measured {
    pub value: f64,
    pub what: String,
}

/// One tread, landing or platform: its height and its cells.
#[derive(Clone)]
pub struct Step<'a> {
    pub index: u32,
    pub z: f64,
    pub cells: Cells<'a>,
}

impl Step<'_> {
    /// The corners of its top faces.
    fn tops(&self) -> Vec<V3> {
        self.cells
            .iter()
            .flat_map(|(_, row, cell)| faces(row, cell))
            .filter(|(p, _)| p.n.z > 1.0e-6)
            .flat_map(|(_, corners)| corners)
            .collect()
    }

    pub fn plans(&self) -> Vec<Convex> {
        self.cells
            .iter()
            .map(|(_, _, cell)| crate::cells::plan(cell))
            .collect()
    }
}

/// The height of the top faces of some cells, "which must be horizontal and agree within `TOL`".
fn level_top(name: &str, cells: &Cells) -> Result<f64, Fail> {
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for (plane, corners) in cells.iter().flat_map(|(_, row, cell)| faces(row, cell)) {
        if plane.n.z > 1.0e-6 {
            for p in corners {
                low = low.min(p.z);
                high = high.max(p.z);
            }
        }
    }
    if low > high {
        return Err(no(format!("{name} has no top face")));
    }
    if high - low > TOL {
        return Err(no(format!(
            "the top of {name} is not level: it varies by {}",
            mm(high - low)
        )));
    }
    Ok(high)
}

/// One flight, with what its measurements start from.
pub struct Flight<'a> {
    pub row: &'a FlightRow,
    pub index: usize,
    pub steps: Vec<Step<'a>>,
    /// position of each tread's nosing line along `dir`
    pub noses: Vec<f64>,
    /// position of the arrival edge along `dir`
    pub arrival: f64,
    /// the extent across `dir` (along `dir.perp()`) of its `tread` and `stringer` cells
    pub across: (f64, f64),
    /// the heights of the surface it starts from and of the one it arrives on
    pub from: Result<f64, Fail>,
    pub to: Result<f64, Fail>,
    /// the height of the lower face of its headroom zone, the pitch plane of 7.4, at the arrival edge
    zone_end: Option<f64>,
}

impl Flight<'_> {
    pub fn left(&self) -> V2 {
        self.row.dir.perp()
    }

    pub fn point(&self, along: f64, across: f64) -> V2 {
        self.row.dir * along + self.left() * across
    }

    /// The heights of its walking surfaces in order, the two ends included.
    fn surfaces(&self) -> Result<Vec<f64>, Fail> {
        let mut out = vec![self.from.clone()?];
        out.extend(self.steps.iter().map(|s| s.z));
        out.push(self.to.clone()?);
        Ok(out)
    }

    /// The height of the pitch plane, through the first and the last nosing line, at a position along `dir`.
    ///
    /// A flight of one tread has one nosing line, and nothing in its cells need show how deep the nosing is, so its slope
    /// is that of its headroom zone. The zone is the stair's own word: it must rise as 7.4 says for some nosing a stair
    /// may have. The plane goes one riser up over the going, which is the way to the arrival edge less the nosing.
    pub fn pitch(&self, s: f64) -> Result<f64, Fail> {
        let missing = || no(format!("flight {} has no treads", self.index + 1));
        let (t0, z0) = (
            *self.noses.first().ok_or_else(missing)?,
            self.steps.first().ok_or_else(missing)?.z,
        );
        let (t1, z1) = if self.steps.len() > 1 {
            (
                *self.noses.last().ok_or_else(missing)?,
                self.steps.last().ok_or_else(missing)?.z,
            )
        } else {
            let to = self.to.clone()?;
            let end = self
                .zone_end
                .ok_or_else(|| no(format!("flight {} has no headroom zone", self.index + 1)))?;
            let way = self.arrival - t0;
            let least = way - DEEPEST_NOSING;
            let past = if least > T_IN {
                (to - z0) * DEEPEST_NOSING / least
            } else {
                f64::INFINITY
            };
            if !(end >= to - TOL && end <= to + past + TOL) {
                return Err(no(format!(
                    "the headroom zone of flight {} does not rise by its riser over its going",
                    self.index + 1
                )));
            }
            (self.arrival, end)
        };
        Ok(z0 + (z1 - z0) / (t1 - t0) * (s - t0))
    }
}

pub struct Stair<'a> {
    pub inst: InstId,
    pub row: &'a StairRow,
    pub flights: Vec<Flight<'a>>,
    /// by the index of their cells
    pub landings: Vec<Step<'a>>,
    /// a spiral's top step
    pub platform: Option<Step<'a>>,
    cells: Cells<'a>,
}

/// The upward skin over a plan point that a stair may start from or arrive at: pieces of other blocks' cells, with their
/// heights there, in no particular order.
pub fn floors(ix: &Index, stair: InstId, at: V2) -> Vec<f64> {
    let mut out = Vec::new();
    for (body, geometry) in ix.bundle.bodies.iter().zip(&ix.bodies) {
        let boxes = geometry.cells.iter().map(|c| c.bounds);
        let near = |lo: i64, hi: i64, v: f64| {
            orbit_base::num::from_lattice(lo) - T_IN <= v
                && v <= orbit_base::num::from_lattice(hi) + T_IN
        };
        if !boxes.into_iter().any(|b| {
            let ([x0, y0, _], [x1, y1, _]) = (b.lo, b.hi);
            near(x0, x1, at.x) && near(y0, y1, at.y)
        }) {
            continue;
        }
        for piece in body.skin.iter().filter(|s| s.normal.z > 1.0e-6) {
            let of_stair = body
                .cells
                .get(piece.source.0 as usize)
                .is_some_and(|c| ix.is_within(c.inst, stair));
            if of_stair {
                continue;
            }
            let corners: Vec<V3> = piece
                .ring
                .iter()
                .filter_map(|i| body.skin_verts.get(*i as usize))
                .map(|v| v.to_v3())
                .collect();
            let Some(first) = corners.first() else {
                continue;
            };
            if Convex::hull(corners.iter().map(|p| p.xy())).contains(at, T_IN) {
                let plane = orbit_base::num::Plane::through(*first, piece.normal);
                out.extend(height_at(&plane, at));
            }
        }
    }
    out
}

fn highest(heights: Vec<f64>, at_most: f64) -> Option<f64> {
    heights
        .into_iter()
        .filter(|z| *z <= at_most)
        .max_by(f64::total_cmp)
}

fn lowest(heights: Vec<f64>, at_least: f64) -> Option<f64> {
    heights
        .into_iter()
        .filter(|z| *z >= at_least)
        .min_by(f64::total_cmp)
}

fn tagged<'a>(cells: &Cells<'a>, role: &str, index: u32) -> Cells<'a> {
    cells
        .iter()
        .filter(|(_, row, _)| &*row.role == role && row.index == index)
        .copied()
        .collect()
}

fn step<'a>(cells: &Cells<'a>, role: &str, index: u32) -> Result<Step<'a>, Fail> {
    let cells = tagged(cells, role, index);
    let name = format!("{role} {index}");
    if cells.is_empty() {
        return Err(no(format!("the stair has no cell tagged {name}")));
    }
    Ok(Step {
        index,
        z: level_top(&name, &cells)?,
        cells,
    })
}

impl<'a> Stair<'a> {
    pub fn read(ix: &'a Index<'a>, inst: InstId) -> Result<Stair<'a>, Fail> {
        let mut rows = ix.bundle.stairs.iter().filter(|s| s.stair == inst);
        let (Some(row), None) = (rows.next(), rows.next()) else {
            return Err(no(format!("{} has not one stair row", ix.name(inst))));
        };
        if row.flights.is_empty() {
            return Err(no("the stair's row has no flights".into()));
        }
        let cells = ix.cells_of(inst);
        let mut stair = Stair {
            inst,
            row,
            flights: Vec::new(),
            landings: Vec::new(),
            platform: None,
            cells,
        };
        let mut named: Vec<u32> = stair
            .cells
            .iter()
            .filter(|(_, r, _)| &*r.role == "landing")
            .map(|(_, r, _)| r.index)
            .collect();
        named.sort_unstable();
        named.dedup();
        for index in named {
            stair.landings.push(step(&stair.cells, "landing", index)?);
        }
        if row.axis.is_some() {
            let index = stair.cells.iter().find(|(_, r, _)| &*r.role == "platform");
            if let Some(index) = index.map(|(_, r, _)| r.index) {
                stair.platform = Some(step(&stair.cells, "platform", index)?);
            }
        }
        // A tread no flight names would be measured by nothing.
        let named = |i: u32| {
            row.flights.iter().any(|f| {
                let (first, count) = f.treads;
                i >= first && i - first < count
            })
        };
        if let Some((_, r, _)) = stair
            .cells
            .iter()
            .find(|(_, r, _)| &*r.role == "tread" && !named(r.index))
        {
            return Err(no(format!(
                "tread {} belongs to no flight of the stair's row",
                r.index
            )));
        }
        for index in 0..row.flights.len() {
            let flight = stair.flight(ix, index)?;
            stair.flights.push(flight);
        }
        Ok(stair)
    }

    pub fn is_spiral(&self) -> bool {
        self.row.axis.is_some()
    }

    pub fn landing(&self, index: u32) -> Result<&Step<'a>, Fail> {
        self.landings
            .iter()
            .find(|l| l.index == index)
            .ok_or_else(|| no(format!("the stair has no landing {index}")))
    }

    fn flight(&self, ix: &Index, index: usize) -> Result<Flight<'a>, Fail> {
        let name = format!("flight {}", index + 1);
        let Some(row) = self.row.flights.get(index) else {
            return Err(no(format!("there is no {name}")));
        };
        let (first, count) = row.treads;
        if count == 0 {
            return Err(no(format!("{name} has no treads")));
        }
        if count as usize > self.cells.len() {
            return Err(no(format!(
                "{name} claims {count} treads, more than the stair has cells"
            )));
        }
        let mut steps = Vec::new();
        for i in 0..count {
            let i = first
                .checked_add(i)
                .ok_or_else(|| no(format!("{name} has no such treads")))?;
            steps.push(step(&self.cells, "tread", i)?);
        }
        let dir = row.dir;
        let left = dir.perp();
        let noses: Vec<f64> = steps
            .iter()
            .map(|s| extent(dir, &s.tops().iter().map(|p| p.xy()).collect::<Vec<_>>()).0)
            .collect();
        let (a, b) = row.arrival;
        let arrival = 0.5 * (dir.dot(a) + dir.dot(b));
        let part = index as u32 + 1;
        let wide: Vec<V2> = self
            .cells
            .iter()
            .filter(|(_, r, _)| match &*r.role {
                "tread" => r.index >= first && r.index - first < count,
                "stringer" => u32::from(r.part) == part,
                _ => false,
            })
            .flat_map(|(_, _, c)| c.pts.iter().map(|p| p.xy()))
            .collect();
        let across = extent(left, &wide);
        let (Some(low), Some(high), Some(nose)) = (steps.first(), steps.last(), noses.first())
        else {
            return Err(no(format!("{name} has no treads")));
        };
        let (foot, head) = if self.is_spiral() {
            self.spiral_probes(low, high)?
        } else {
            // The edge is the row's word: it must at least lie square across the flight, over its treads.
            let across_edge = extent(left, &[a, b]);
            let centre = 0.5 * (across_edge.0 + across_edge.1);
            if (dir.dot(a) - dir.dot(b)).abs() > TOL || !(across.0 < centre && centre < across.1) {
                return Err(no(format!(
                    "the arrival edge of {name} does not lie across its treads"
                )));
            }
            let at = |s: f64| dir * s + left * centre;
            (at(nose - PROBE), at(arrival + PROBE))
        };
        let from = match row.from {
            Some(k) => Ok(self.landing(k)?.z),
            None => highest(floors(ix, self.inst, foot), low.z).ok_or_else(|| {
                no(format!(
                    "{name} starts from nothing: no floor at or below tread {} at ({:.3}, {:.3})",
                    low.index, foot.x, foot.y
                ))
            }),
        };
        let to = match row.to {
            Some(k) => Ok(self.landing(k)?.z),
            None => lowest(floors(ix, self.inst, head), high.z - TOL).ok_or_else(|| {
                no(format!(
                    "{name} arrives at nothing: no floor at or above tread {} at ({:.3}, {:.3})",
                    high.index, head.x, head.y
                ))
            }),
        };
        let zone_end = ix
            .bundle
            .clearances
            .iter()
            .filter(|c| c.owner == self.inst)
            .find(|c| matches!(c.kind, ClearanceKind::Headroom { flight } if flight as usize == index))
            .and_then(|c| c.cells.first())
            .and_then(|c| c.planes.iter().find(|p| p.n.z < -1.0e-6))
            .and_then(|p| height_at(p, dir * arrival + left * (0.5 * (across.0 + across.1))));
        Ok(Flight {
            row,
            index,
            steps,
            noses,
            arrival,
            across,
            from,
            to,
            zone_end,
        })
    }

    /// The angle a spiral's step covers about the axis, from its nosing line on, and the radii of its top face.
    fn sector(&self, s: &Step) -> Result<Sector, Fail> {
        let Some((centre, _, turn)) = self.row.axis else {
            return Err(no("the stair is no spiral".into()));
        };
        let arms: Vec<V2> = s.tops().iter().map(|p| p.xy() - centre).collect();
        let far = arms.iter().fold(0.0, |m: f64, v| m.max(v.length()));
        // The middle of the step is inside its sector, which is less than half a turn, so angles from it do not wrap.
        let middle = arms.iter().fold(V2::ZERO, |m, v| m + *v);
        let turn = f64::from(turn);
        let angle = |v: V2| turn * atan2(middle.cross(v), middle.dot(v));
        let ends = arms
            .iter()
            .filter(|v| v.length() > 0.5 * far)
            .map(|v| angle(*v))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), t| {
                (a.min(t), b.max(t))
            });
        let near = arms.iter().fold(f64::INFINITY, |m, v| m.min(v.length()));
        if !(ends.1 > ends.0) || middle.length() <= T_IN {
            return Err(no(format!("tread {} is no sector", s.index)));
        }
        Ok(Sector {
            start: turned(middle, turn * ends.0),
            sweep: ends.1 - ends.0,
            near,
            far,
        })
    }

    /// Where a spiral's two floors are looked for: 100 mm before the first nosing line, in the middle of the clear width,
    /// and 100 mm beyond the outer edge of the platform (or of the last tread), through its middle.
    fn spiral_probes(&self, first: &Step, last: &Step) -> Result<(V2, V2), Fail> {
        let Some((centre, _, turn)) = self.row.axis else {
            return Err(no("the stair is no spiral".into()));
        };
        let s = self.sector(first)?;
        let mid = 0.5 * (s.near + s.far);
        let foot = centre + s.start * mid - s.start.perp() * (f64::from(turn) * PROBE);
        let e = self.sector(self.platform.as_ref().unwrap_or(last))?;
        let out = turned(e.start, f64::from(turn) * 0.5 * e.sweep);
        Ok((foot, centre + out * (e.far + PROBE)))
    }

    /// The angle a spiral turns between the nosing lines of two consecutive steps.
    fn between(&self, a: &Step, b: &Step) -> Result<f64, Fail> {
        let turn = self.row.axis.map_or(1.0, |(_, _, t)| f64::from(t));
        let (p, q) = (self.sector(a)?.start, self.sector(b)?.start);
        let t = turn * atan2(p.cross(q), p.dot(q));
        Ok(if t < 0.0 {
            t + std::f64::consts::TAU
        } else {
            t
        })
    }

    /// Every number of one measure, over the flights of the stair.
    pub fn measure(&self, ix: &Index, measure: Measure) -> Result<Vec<Measured>, Fail> {
        let mut out = Vec::new();
        let mut push = |value: f64, what: String| out.push(Measured { value, what });
        match measure {
            Measure::RiserMax | Measure::RiserMin | Measure::RiserSpread => {
                let mut risers = Vec::new();
                let mut n = 0usize;
                for f in &self.flights {
                    let mut surfaces = f.surfaces()?;
                    if let Some(p) = &self.platform {
                        // The platform is the top step; the floor beyond it must be level with it.
                        let beyond = surfaces.pop().unwrap_or(p.z);
                        if (beyond - p.z).abs() > TOL {
                            return Err(no(format!(
                                "the platform is {} off the floor it arrives at",
                                mm((beyond - p.z).abs())
                            )));
                        }
                        surfaces.push(p.z);
                    }
                    for (a, b) in surfaces.iter().zip(surfaces.iter().skip(1)) {
                        n += 1;
                        risers.push((b - a, n));
                    }
                }
                if measure == Measure::RiserSpread {
                    let least = risers.iter().min_by(|a, b| a.0.total_cmp(&b.0));
                    let most = risers.iter().max_by(|a, b| a.0.total_cmp(&b.0));
                    if let (Some((a, i)), Some((b, j))) = (least, most) {
                        push(b - a, format!("between riser {j} and riser {i}"));
                    }
                } else {
                    for (r, n) in risers {
                        push(r, format!("riser {n}"));
                    }
                }
            }
            Measure::GoingMin => {
                for f in &self.flights {
                    let ends = f.noses.iter().skip(1).copied().chain([f.arrival]);
                    for ((a, b), s) in f.noses.iter().zip(ends).zip(&f.steps) {
                        push(b - a, format!("tread {}", s.index));
                    }
                }
            }
            Measure::WalkGoingMin => {
                for f in &self.flights {
                    let next = f.steps.iter().skip(1).chain(self.platform.as_ref());
                    for (a, b) in f.steps.iter().zip(next) {
                        let turn = self.between(a, b)?;
                        let r = self.sector(a)?.near + WALK;
                        let q = a.cells.len() as f64;
                        push(
                            2.0 * q * r * sin(turn / (2.0 * q)),
                            format!("tread {} at the walk line", a.index),
                        );
                    }
                }
            }
            Measure::StairWidth => {
                for f in &self.flights {
                    if self.is_spiral() {
                        for s in &f.steps {
                            let e = self.sector(s)?;
                            push(
                                e.far - e.near - SIDE_MARGIN,
                                format!("the clear width at tread {}", s.index),
                            );
                        }
                    } else {
                        push(f.across.1 - f.across.0, format!("flight {}", f.index + 1));
                    }
                }
            }
            Measure::FlightRise => {
                for f in &self.flights {
                    let (from, to) = (f.from.clone()?, f.to.clone()?);
                    push(to - from, format!("flight {}", f.index + 1));
                }
            }
            Measure::LandingDepth => {
                for f in &self.flights {
                    if let Some(k) = f.row.to {
                        let l = self.landing(k)?;
                        let points: Vec<V2> = l
                            .cells
                            .iter()
                            .flat_map(|(_, _, c)| c.pts.iter().map(|p| p.xy()))
                            .collect();
                        let (a, b) = extent(f.row.dir, &points);
                        push(b - a, format!("landing {k}"));
                    }
                }
            }
            Measure::HandrailHeight => {
                for f in &self.flights {
                    for (_, row, cell) in self.rails(ix, f) {
                        let height = |p: &V3| -> Result<f64, Fail> {
                            Ok(p.z
                                - if self.is_spiral() {
                                    self.helix(f, p.xy())?
                                } else {
                                    f.pitch(f.row.dir.dot(p.xy()))?
                                })
                        };
                        let what = format!(
                            "{} {} {} over flight {}",
                            ix.name(row.inst),
                            row.role,
                            row.index,
                            f.index + 1
                        );
                        let along = match self.row.axis {
                            Some((centre, _, _)) => {
                                let arm = crate::cells::plan(cell).middle() - centre;
                                arm.normalized().unwrap_or(f.row.dir).perp()
                            }
                            None => f.row.dir,
                        };
                        let (top, rest) = rail_faces(row, cell, along);
                        let mut least = f64::INFINITY;
                        for p in &top {
                            let h = height(p)?;
                            least = least.min(h);
                            push(h, what.clone());
                        }
                        // An end may fall away from the top; nothing may rise from it unmeasured.
                        for p in &rest {
                            let h = height(p)?;
                            if h > least + TOL {
                                push(h, what.clone());
                            }
                        }
                    }
                }
            }
            Measure::GuardHeight => {
                for (_, row, cell) in self.guards(ix) {
                    let plan = crate::cells::plan(cell);
                    let top = crate::cells::heights(row, plan.middle()).1;
                    let what = format!("{} {} {}", ix.name(row.inst), row.role, row.index);
                    let mut under = floors(ix, self.inst, plan.middle());
                    // A guard on a landing stands on the stair itself, which the finder leaves out.
                    for l in &self.landings {
                        if l.plans().iter().any(|p| p.contains(plan.middle(), T_IN)) {
                            under.push(l.z);
                        }
                    }
                    let floor = highest(under, top)
                        .ok_or_else(|| no(format!("there is no floor under {what}")))?;
                    push(top - floor, what);
                }
            }
            Measure::Gap | Measure::FloorGuard | Measure::DoorClear => {
                return Err(Fail::Undecided(format!(
                    "{measure:?} is not measured on a stair"
                )));
            }
        }
        Ok(out)
    }

    /// The plan a spiral's approach zone must cover (7.8): the clear width by `depth`, or by the clear width when that is
    /// more (7.5). At the foot it lies behind the first nosing line, against the heading of travel; at the arrival beyond
    /// the outer edge of the platform, along the radius through its middle.
    pub fn spiral_approach(&self, top: bool, depth: f64) -> Result<Convex, Fail> {
        let empty = || no("the stair's row has no flights".into());
        let Some((centre, _, turn)) = self.row.axis else {
            return Err(no("the stair is no spiral".into()));
        };
        let turn = f64::from(turn);
        let first = self.flights.first().and_then(|f| f.steps.first());
        let s = self.sector(first.ok_or_else(empty)?)?;
        let (near, far) = (s.near, s.far - SIDE_MARGIN);
        let clear = far - near;
        if !(clear > 0.0) {
            return Err(no("the spiral has no clear width".into()));
        }
        let depth = depth.max(clear);
        let (origin, out, across, half) = if top {
            let last = self.flights.last().and_then(|f| f.steps.last());
            let e = self.sector(match &self.platform {
                Some(p) => p,
                None => last.ok_or_else(empty)?,
            })?;
            let out = turned(e.start, turn * 0.5 * e.sweep);
            (centre + out * e.far, out, out.perp(), 0.5 * clear)
        } else {
            let middle = centre + s.start * (0.5 * (near + far));
            (middle, s.start.perp() * -turn, s.start, 0.5 * clear)
        };
        Ok(Convex::hull([
            origin - across * half,
            origin + across * half,
            origin + out * depth - across * half,
            origin + out * depth + across * half,
        ]))
    }

    /// The line through the nosings of a spiral, at the angle of a plan point: the point's own turn is found from the
    /// tread it stands over.
    fn helix(&self, f: &Flight, at: V2) -> Result<f64, Fail> {
        let Some((centre, _, turn)) = self.row.axis else {
            return Err(no("the stair is no spiral".into()));
        };
        let turn = f64::from(turn);
        let arm = at - centre;
        let next = f.steps.iter().skip(1).chain(self.platform.as_ref());
        let mut best: Option<(f64, f64)> = None;
        for (a, b) in f.steps.iter().zip(next) {
            let (start, step) = (self.sector(a)?.start, self.between(a, b)?);
            // How far past the nosing line the point is, between minus and plus half a turn.
            let past = turn * atan2(start.cross(arm), start.dot(arm));
            let off = (past - 0.5 * step).abs();
            if best.is_none_or(|(o, _)| off < o) {
                best = Some((off, a.z + (b.z - a.z) * (past / step)));
            }
        }
        best.map(|(_, z)| z)
            .ok_or_else(|| no("the spiral has no two steps".into()))
    }

    /// The `rail` cells of a flight's railings: those of the instances its row lists that carry its part.
    pub fn rails(&self, ix: &Index, f: &Flight) -> Cells<'a> {
        let of = |inst: InstId| f.row.rails.iter().any(|r| ix.is_within(inst, *r));
        self.cells
            .iter()
            .filter(|(_, r, _)| {
                &*r.role == "rail" && usize::from(r.part) == f.index + 1 && of(r.inst)
            })
            .copied()
            .collect()
    }

    /// The other `rail` cells: of the well guard, and of the guards on landings, whose part is no flight.
    fn guards(&self, ix: &Index) -> Cells<'a> {
        let flights: Vec<CellAddr> = self
            .flights
            .iter()
            .flat_map(|f| self.rails(ix, f))
            .map(|(a, _, _)| a)
            .collect();
        self.cells
            .iter()
            .filter(|(a, r, _)| &*r.role == "rail" && !flights.contains(a))
            .copied()
            .collect()
    }
}

/// The corners of the top face of a rail that runs `along`, and those of its other up-facing faces.
///
/// The top face runs the length of the rail, in one plane or, on a bent rail, in several. The cut of an end that points
/// partly up (square to the rail, or level) is short, and the chamfer along an edge leans across the rail where the top
/// does not: the lower corners of both are under the top, not on it.
fn rail_faces(row: &CellRow, cell: &Cell3, along: V2) -> (Vec<V3>, Vec<V3>) {
    let up: Vec<(f64, f64, Vec<V3>)> = faces(row, cell)
        .filter(|(p, _)| p.n.z > 1.0e-6)
        .map(|(p, corners)| {
            let plan: Vec<V2> = corners.iter().map(|c| c.xy()).collect();
            let (a, b) = extent(along, &plan);
            (b - a, along.perp().dot(p.n.xy()).abs(), corners)
        })
        .collect();
    let longest = up.iter().fold(0.0, |m: f64, f| m.max(f.0));
    let runs = |f: &(f64, f64, Vec<V3>)| f.0 > END || f.0 >= longest - TOL;
    let level = up
        .iter()
        .filter(|f| runs(f))
        .fold(f64::INFINITY, |m, f| m.min(f.1));
    let (mut top, mut rest) = (Vec::new(), Vec::new());
    for f in up {
        let list = if runs(&f) && f.1 <= level + 0.2 {
            &mut top
        } else {
            &mut rest
        };
        list.extend(f.2);
    }
    (top, rest)
}

struct Sector {
    /// unit direction of the nosing line
    start: V2,
    sweep: f64,
    near: f64,
    far: f64,
}

fn turned(v: V2, angle: f64) -> V2 {
    let (s, c) = (libm::sin(angle), libm::cos(angle));
    let u = v.normalized().unwrap_or(v);
    V2::new(u.x * c - u.y * s, u.x * s + u.y * c)
}
