//! Work package: Stair. Implements `stair_rail` and the guards of a stair (7.7): where each railing runs in plan and how
//! high it is. Posts, balusters and brackets are placed along these runs when the solids are built.
//!
//! The runs are in the stair's own frame. They depend on the walls and on other stairs, so they are not part of the
//! stair's layout: the rail children compute them from it (3.2).

use crate::diag::{codes, Diag, Severity};
use crate::kinds::{Catalog, PlanMember};
use crate::num::{Frame, TOL, V2};
use crate::units::{UnitPolicy, UnitSystem};

use super::flight::{strip, StairLayout, Support};
use super::plan::{
    alongside, corners, covered, guard_paths, less, polygon_to_own, polygon_to_world, within_reach,
    GuardedEdge, Span,
};
use super::solve::{diag, Flight, Profile, Words};
use super::zones::Well;

/// Adds what this file defines to the catalogue (15.2). Nothing yet.
pub fn register(cat: &mut Catalog) {}

/// A wall this close to a side or an edge takes the place of its railing (7.7).
pub const WALL_REACH: f64 = 0.100;
/// The share of a flight that a wall must run beside for `mount: auto` to use it.
pub const WALL_SHARE: f64 = 0.80;
/// How far the near face of a well guard stands back from the well's edge.
pub const GUARD_BACK: f64 = 0.050;
/// The width of the top rail of a flight railing or a landing guard, and of its posts.
pub const RAIL_WIDTH: f64 = 0.030;
/// The width and depth of a handrail on a wall.
pub const HANDRAIL: f64 = 0.040;
/// The width of a well guard: that of the posts of a `railing` (8.2).
pub const GUARD_WIDTH: f64 = 0.040;
/// The least structure assumed under a tread when a guard keeps clear of a flight: the depth of a stringer.
const STRUCTURE: f64 = 0.300;
/// What a guard keeps clear of a stair, beyond its own width.
pub(super) const CLEARANCE: f64 = 0.005;

/// A side of a flight, seen going up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RailSide {
    Left,
    Right,
}

impl RailSide {
    pub const BOTH: [RailSide; 2] = [RailSide::Left, RailSide::Right];

    fn sign(self) -> f64 {
        match self {
            RailSide::Left => -1.0,
            RailSide::Right => 1.0,
        }
    }
}

/// `mount:` of a `stair_rail`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mount {
    Auto,
    Posts,
    Wall,
    None,
}

/// `railing:` of a stair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Railing {
    Auto,
    Both,
    Left,
    Right,
    None,
}

impl Railing {
    /// The `mount` that the stair passes to the rail on a side.
    pub fn mount(self, side: RailSide) -> Mount {
        match (self, side) {
            (Railing::Auto, _) => Mount::Auto,
            (Railing::Both, _)
            | (Railing::Left, RailSide::Left)
            | (Railing::Right, RailSide::Right) => Mount::Posts,
            _ => Mount::None,
        }
    }
}

/// The heights of the tops of the rails.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heights {
    /// above the pitch plane
    pub rail: f64,
    /// of a landing guard or a well guard, above what it stands on
    pub guard: f64,
}

impl Heights {
    /// `rail: { height: }` sets both. By default a flight's rail is at 900 mm (36 in), and a guard at the larger of 1.0 m
    /// (36 in) and the profile's minimum.
    pub fn new(stated: Option<f64>, profile: &Profile, module: UnitSystem) -> Heights {
        let (rail, guard) = match module {
            UnitSystem::Metric => (0.9, 1.0),
            UnitSystem::Imperial => (0.9144, 0.9144),
        };
        Heights {
            rail: stated.unwrap_or(rail),
            guard: stated.unwrap_or(profile.guard_min.max(guard)),
        }
    }
}

/// Something that stands beside the stair or on the floor above: a piece of a wall, a tread of another stair with the
/// space over it. Convex in plan.
#[derive(Clone, Debug, PartialEq)]
pub struct Standing {
    pub plan: Vec<V2>,
    pub low: f64,
    pub high: f64,
}

impl Standing {
    /// The nominal pieces of a wall-like block, in the world. A member does not say where an automatic top ends: that
    /// is `resolved`, the top by 4.5 of the segment with an index, or of the block's mass. The usual wall has one, and
    /// ends under the floor above it.
    pub fn of_member(
        member: &PlanMember,
        resolved: impl Fn(Option<usize>) -> f64,
    ) -> Vec<Standing> {
        let piece = |plan: &Vec<V2>, stated: Option<f64>, seg| Standing {
            plan: plan.clone(),
            low: member.base,
            high: stated.or(member.top).unwrap_or_else(|| resolved(seg)),
        };
        let segs = member.segs.iter().enumerate();
        let segs = segs.map(|(i, s)| piece(&s.strip, s.top, Some(i)));
        segs.chain(member.mass.iter().map(|m| piece(m, None, None)))
            .collect()
    }

    /// From the world to a stair's own frame.
    pub fn into_own(self, frame: &Frame) -> Standing {
        Standing {
            plan: polygon_to_own(frame, &self.plan),
            ..self
        }
    }

    /// From a stair's own frame to the world.
    pub fn into_world(self, frame: &Frame) -> Standing {
        Standing {
            plan: polygon_to_world(frame, &self.plan),
            ..self
        }
    }
}

/// What carries a rail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Carrier {
    Posts,
    /// a bracket from each hanger rod
    Rods,
    /// brackets to the wall beside it
    Wall,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RailPlace {
    /// along a flight, by its number from 0
    Flight(u32),
    Landing,
    Well,
}

/// A corner or an end of a rail's centre line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RailPoint {
    pub at: V2,
    /// what its height is measured from: the pitch line, the landing or the floor
    pub base: f64,
    /// the top of the rail
    pub top: f64,
}

/// One rail.
#[derive(Clone, Debug, PartialEq)]
pub struct RailRun {
    pub place: RailPlace,
    pub carrier: Carrier,
    /// across the path, half on each side
    pub width: f64,
    pub path: Vec<RailPoint>,
    /// the path returns to its first point
    pub closed: bool,
}

/// Why a well guard leaves out a part of the well's edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OmitReason {
    /// the stair arrives there
    Arrival,
    /// a wall stands there
    Wall,
    /// a flight, a landing or an approach is there
    Stair,
    /// what the others leave is too short to hold a post
    Short,
}

/// A part of a well's edge without a guard, in the own frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Omission {
    pub a: V2,
    pub b: V2,
    pub why: OmitReason,
}

impl Omission {
    /// `N-GUARD-OMIT`. The caller adds the subject and the location.
    pub fn note(&self, units: &UnitPolicy) -> Diag {
        let why = match self.why {
            OmitReason::Arrival => "the stair arrives there",
            OmitReason::Wall => "a wall stands there",
            OmitReason::Stair => "a stair passes there",
            OmitReason::Short => "what is left there is too short for a post",
        };
        let length = (self.b - self.a).length();
        diag(
            codes::N_GUARD_OMIT,
            Severity::Note,
            format!(
                "no guard along {} of the edge of the well: {why}",
                Words::new(units).m(length)
            ),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct WellGuard {
    pub runs: Vec<RailRun>,
    pub omitted: Vec<Omission>,
}

impl Well {
    /// The opening as something that takes up the floor, for the posts of another stair ([`super::solids::Others`]). In
    /// the own frame of the stair whose well it is.
    pub fn openings(&self) -> Vec<Standing> {
        let part = |p| Standing {
            plan: corners(p).to_vec(),
            low: self.slab.underside,
            high: self.slab.top,
        };
        self.parts.iter().map(part).collect()
    }
}

impl StairLayout {
    /// The runs of the child `rail_left` or `rail_right`, in walking order: a rail along that side of each flight, and at
    /// a landing a guard along the free edges on that side. The outer edges of a landing are on the side away from the
    /// turn; the stretch between the flights of a U is on the side of it.
    pub fn stair_rail(
        &self,
        side: RailSide,
        mount: Mount,
        heights: &Heights,
        walls: &[Standing],
    ) -> Vec<RailRun> {
        let mut out = Vec::new();
        if mount == Mount::None {
            return out;
        }
        for (i, _) in (0u32..).zip(&self.flights) {
            if i > 0 {
                out.extend(self.landing_guard(side, heights, walls));
            }
            out.extend(self.flight_rail(i, side, mount, heights, walls));
        }
        out
    }

    fn flight_rail(
        &self,
        index: u32,
        side: RailSide,
        mount: Mount,
        heights: &Heights,
        walls: &[Standing],
    ) -> Option<RailRun> {
        let f = self.flights.get(index as usize)?;
        let (flight, half) = (&f.flight, self.solution.width / 2.0);
        let top = f.pitch.raised(heights.rail);
        let on_wall = match mount {
            Mount::Wall => true,
            Mount::Auto => {
                let edge = flight.at(0.0, side.sign() * half);
                let low = top.raised(-HANDRAIL);
                // Only where the wall is there at the rail's height: a bracket has to reach it.
                let beside = walls.iter().filter_map(|w| {
                    let (lo, hi) = alongside(edge, flight.dir, &w.plan, WALL_REACH + TOL)?;
                    let lo = lo.max(low.reaches(w.low - TOL));
                    let hi = hi.min(top.reaches(w.high + TOL));
                    (lo < hi).then_some((lo, hi))
                });
                let beside: Vec<Span> = beside.collect();
                covered((0.0, flight.run), &beside) >= WALL_SHARE * flight.run - TOL
            }
            _ => false,
        };
        let (carrier, width, inward) = if on_wall {
            // The rods of a hung stair stand in the outer 12 mm of the margin, so its handrail keeps 4 mm from them.
            let inward = match self.support {
                Support::Hung => 0.016,
                _ => 0.010,
            };
            (Carrier::Wall, HANDRAIL, inward + HANDRAIL / 2.0)
        } else {
            let carrier = match self.support {
                Support::Hung => Carrier::Rods,
                _ => Carrier::Posts,
            };
            (carrier, RAIL_WIDTH, self.rail_inward())
        };
        let point = |s: f64| RailPoint {
            at: flight.at(s, side.sign() * (half - inward)),
            base: f.pitch.at(s),
            top: top.at(s),
        };
        Some(RailRun {
            place: RailPlace::Flight(index),
            carrier,
            width,
            path: vec![point(-self.solution.nosing), point(flight.run)],
            closed: false,
        })
    }

    /// From the stair's side to the centre line of a railing (the table of 7.7).
    fn rail_inward(&self) -> f64 {
        match self.support {
            Support::Stringers => 0.020,
            Support::Solid => 0.030,
            Support::Hung => 0.035,
        }
    }

    fn landing_guard(&self, side: RailSide, heights: &Heights, walls: &[Standing]) -> Vec<RailRun> {
        let Some(l) = &self.landing else {
            return Vec::new();
        };
        let turn = self.solution.turn.sign();
        let between: Vec<V2>;
        // Walking along the outer edges the landing is on the side of the turn, and across the gap it is on the other.
        let (edges, inside) = if side.sign() == turn {
            // The stretch between the flights has its guard however short it is (7.7). It starts behind the end of
            // flight 1's rail, so there is always the length of a post to carry it.
            let back = self.rail_inward() + RAIL_WIDTH / 2.0;
            between = l
                .between
                .iter()
                .filter_map(|(a, b)| Some([*a - (*b - *a).normalized()? * back, *b]))
                .flatten()
                .collect();
            (&between, turn)
        } else {
            (&l.outer, -turn)
        };
        let high = l.top + heights.guard;
        // The guard stands on the landing, so a wall that is too low to take its place is not in its way.
        let tall = |w: &Standing| w.low <= l.top + TOL && w.high >= high - TOL;
        let edges: Vec<GuardedEdge> = edges
            .iter()
            .zip(edges.iter().skip(1))
            .filter_map(|(a, b)| {
                let dir = (*b - *a).normalized()?;
                Some(GuardedEdge {
                    a: *a,
                    b: *b,
                    to: dir.perp() * inside,
                    off: self.rail_inward(),
                    cuts: near(*a, dir, walls, tall),
                })
            })
            .collect();
        let (paths, _) = guard_paths(&edges, false, RAIL_WIDTH);
        runs(paths, RailPlace::Landing, RAIL_WIDTH, l.top, high)
    }

    /// The `well_guard` of a well (7.7), on the floor the well is in. `walls` and `others`, the parts of other stairs
    /// (see [`StairLayout::standing`]), are in this stair's own frame.
    ///
    /// The guard stands on the floor beside the well, where a wall may stand too: no part of it is built within
    /// `WALL_REACH` of one that rises above the floor, however low. Whether that wall is high enough to guard the edge is
    /// for `floor.guard` to judge (7.2).
    pub fn well_guard(
        &self,
        well: &Well,
        heights: &Heights,
        walls: &[Standing],
        others: &[Standing],
    ) -> WellGuard {
        let floor = well.slab.top;
        let high = floor + heights.guard;
        let usual = GUARD_BACK + GUARD_WIDTH / 2.0;
        let arrival = self.solution.arrival().filter(|_| well.arrives);
        let at_guard = |o: &Standing| o.low < high - TOL && o.high > floor + TOL;
        // On the floor it arrives on, all of this stair but the top approach is in its well. Where it goes on above an
        // intermediate floor, its own upper parts are in the way of a guard as another stair's are.
        let mut stairs = if well.arrives {
            Vec::new()
        } else {
            self.standing()
        };
        stairs.extend_from_slice(others);
        stairs.retain(at_guard);

        let mut edges = Vec::new();
        let mut why: Vec<(usize, Span, OmitReason)> = Vec::new();
        for (a, b) in well.outline.iter().zip(well.outline.iter().cycle().skip(1)) {
            let Some(dir) = (*b - *a).normalized() else {
                continue;
            };
            // The well is on the left, and the guard stands on the right.
            let to = -dir.perp();
            let i = edges.len();
            let length = (*b - *a).length();
            let mut off = usual;
            let mut cuts = Vec::new();
            let mut cut = |span: Span, reason| {
                cuts.push(span);
                why.push((i, span, reason));
            };
            if let Some((p, q)) = arrival {
                let on = |p: V2| (p - *a).cross(dir).abs() <= TOL;
                if on(p) && on(q) {
                    let (u, v) = ((p - *a).dot(dir), (q - *a).dot(dir));
                    let (lo, hi) = (u.min(v), u.max(v));
                    // Where the arrival edge ends at a corner, so does the guard of the next edge.
                    cut(
                        (
                            if lo <= TOL { lo - usual } else { lo },
                            if hi >= length - TOL { hi + usual } else { hi },
                        ),
                        OmitReason::Arrival,
                    );
                } else {
                    off = usual.min(self.beside_approach(*a, dir, length));
                }
            }
            for span in near(*a, dir, walls, at_guard) {
                cut(span, OmitReason::Wall);
            }
            let reach = GUARD_WIDTH / 2.0 + CLEARANCE;
            for o in &stairs {
                if let Some(span) = within_reach(*a + to * off, dir, &o.plan, reach) {
                    cut(span, OmitReason::Stair);
                }
            }
            edges.push(GuardedEdge {
                a: *a,
                b: *b,
                to,
                off,
                cuts,
            });
        }
        let (paths, built) = guard_paths(&edges, true, GUARD_WIDTH);
        WellGuard {
            runs: runs(paths, RailPlace::Well, GUARD_WIDTH, floor, high),
            omitted: omissions(&edges, &built, &why),
        }
    }

    /// How far from an edge of the well, on the floor it arrives on, the centre line of a guard may stand and leave this
    /// stair's own top approach clear. On a U whose flights are close together the approach is right beside the opening
    /// of flight 1. That is where people step off, so the guard stands closer to the edge there and is not left out. The
    /// side margin always has room for it.
    fn beside_approach(&self, a: V2, dir: V2, length: f64) -> f64 {
        let Some(last) = self.flights.last().map(|f| &f.flight) else {
            return f64::INFINITY;
        };
        let c = self.clear_half();
        let rect = strip(last, (last.run, last.run + self.solution.approach), (-c, c));
        let (mut along, mut away) = ((f64::INFINITY, f64::NEG_INFINITY), f64::INFINITY);
        for p in corners(&rect) {
            let u = (p - a).dot(dir);
            along = (along.0.min(u), along.1.max(u));
            away = away.min(-(p - a).dot(dir.perp()));
        }
        let guard = GUARD_WIDTH / 2.0 + CLEARANCE;
        if away < 0.0 || along.1 < -guard || along.0 > length + guard {
            return f64::INFINITY;
        }
        away - guard
    }

    /// Where this stair stands, for the guard of another one's well: each tread and the landing over the overall width,
    /// from the structure under it to the headroom above it, and the approaches over the clear width. In its own frame.
    pub fn standing(&self) -> Vec<Standing> {
        let s = &self.solution;
        let half = s.width / 2.0;
        let mut out = Vec::new();
        for f in &self.flights {
            for t in &f.treads {
                let rect = strip(&f.flight, t.s, (-half, half));
                // A solid step goes down to its soffit, which is deeper.
                let depths = t.section.iter().map(|p| p.y);
                out.push(Standing {
                    plan: corners(&rect).to_vec(),
                    low: depths.fold(t.top - STRUCTURE, f64::min),
                    high: t.top + self.headroom,
                });
            }
        }
        out.extend(self.landing.iter().map(|l| Standing {
            plan: corners(&l.rect).to_vec(),
            low: l.underside,
            high: l.top + self.headroom,
        }));
        let c = self.clear_half();
        let approach = |f: &Flight, span, z: f64| Standing {
            plan: corners(&strip(f, span, (-c, c))).to_vec(),
            low: z,
            high: z + self.headroom,
        };
        if let (Some(a), Some(b)) = (self.flights.first(), self.flights.last()) {
            let foot = (-s.nosing - s.approach, -s.nosing);
            let top = (b.flight.run, b.flight.run + s.approach);
            out.push(approach(&a.flight, foot, self.base()));
            out.push(approach(&b.flight, top, self.arrival_level()));
        }
        out
    }
}

/// The spans of a line in plan, from `a` along `dir`, that are within `WALL_REACH` of a wall that counts.
fn near(a: V2, dir: V2, walls: &[Standing], counts: impl Fn(&Standing) -> bool) -> Vec<Span> {
    walls
        .iter()
        .filter(|w| counts(w))
        .filter_map(|w| within_reach(a, dir, &w.plan, WALL_REACH + TOL))
        .collect()
}

fn runs(
    paths: Vec<(Vec<V2>, bool)>,
    place: RailPlace,
    width: f64,
    base: f64,
    top: f64,
) -> Vec<RailRun> {
    let run = |(path, closed): (Vec<V2>, bool)| RailRun {
        place,
        carrier: Carrier::Posts,
        width,
        path: path
            .into_iter()
            .map(|at| RailPoint { at, base, top })
            .collect(),
        closed,
    };
    paths.into_iter().map(run).collect()
}

/// The parts of the edges that have no guard, in the order of the outline, each with its reason. Where two reasons hold,
/// the one that `OmitReason` lists first counts; where none does, and on a part too small to have one, it is `Short`.
fn omissions(
    edges: &[GuardedEdge],
    built: &[(usize, Span)],
    why: &[(usize, Span, OmitReason)],
) -> Vec<Omission> {
    let mut out = Vec::new();
    for (i, e) in edges.iter().enumerate() {
        let built: Vec<Span> = built.iter().filter(|b| b.0 == i).map(|b| b.1).collect();
        let mut open = less((0.0, e.length()), &built);
        let mut parts: Vec<(Span, OmitReason)> = Vec::new();
        for reason in [OmitReason::Arrival, OmitReason::Wall, OmitReason::Stair] {
            let mine = why.iter().filter(|w| w.0 == i && w.2 == reason);
            let mine: Vec<Span> = mine.map(|w| w.1).collect();
            let rest: Vec<Span> = open.iter().flat_map(|o| less(*o, &mine)).collect();
            let taken = open.iter().flat_map(|o| less(*o, &rest));
            parts.extend(taken.map(|p| (p, reason)));
            open = rest;
        }
        parts.extend(open.into_iter().map(|p| (p, OmitReason::Short)));
        parts.retain(|(p, _)| p.1 - p.0 > TOL);
        parts.sort_by(|a, b| a.0 .0.total_cmp(&b.0 .0));
        let mut joined: Vec<(Span, OmitReason)> = Vec::new();
        for ((lo, hi), why) in parts {
            let why = if hi - lo < GUARD_WIDTH {
                OmitReason::Short
            } else {
                why
            };
            match joined.last_mut() {
                Some((last, same)) if *same == why && lo - last.1 <= TOL => last.1 = hi,
                _ => joined.push(((lo, hi), why)),
            }
        }
        out.extend(joined.into_iter().map(|((lo, hi), why)| Omission {
            a: e.a + e.dir() * lo,
            b: e.a + e.dir() * hi,
            why,
        }));
    }
    out
}
