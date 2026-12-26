//! Work package: Stair. Implements the solids of the railings and guards of a stair (7.7): rails, posts, balusters, bars,
//! panels and brackets along the runs that `rail.rs` finds.
//!
//! A flight's railing is worked out in the vertical plane of the flight. Its posts and balusters stand at even distances,
//! the same number on every step, so they fall between the nosings whatever they stand on. A guard is level and follows a
//! path in plan.

use crate::diag::Diag;
use crate::kernel::Region2;
use crate::kinds::Envelope;
use crate::num::{from_lattice, Rect2, MIN_FEATURE, TOL, T_IN, V2};

use super::flight::{between, FlightLayout, StairLayout, Support, Tread};
use super::plan::{common_area, corners, region, within_reach, Span};
use super::rail::{Carrier, RailPlace, RailRun, Standing, RAIL_WIDTH, WALL_REACH};
use super::solids::{piece, Builder, Crossing, Place, Rod, ROD, STRINGER_RISE};
use super::solve::Incline;

/// The depth of a rail, measured vertically: that of a handrail on a wall (7.7). The spec gives no other.
pub const RAIL_DEPTH: f64 = 0.040;
/// The side of a baluster, and the thickness of a panel and of the bars of `infill: rails`.
pub const BALUSTER: f64 = ROD;
/// The widest clear opening between balusters (7.7).
pub const CLEAR: f64 = 0.100;
/// The furthest that posts, and the brackets of a wall rail, stand apart (7.7, 8.2).
pub const SPACING: f64 = 1.2;

/// Up to here above a floor there may be a guard round its well. No profile asks for more than 42 in (1.067 m).
const GUARD_TOP: f64 = 1.1;

/// `infill:` of a railing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Infill {
    Balusters,
    /// bars along the rail, below it
    Rails,
    Panel,
    None,
}

impl Infill {
    pub const ALL: [Infill; 4] = [
        Infill::Balusters,
        Infill::Rails,
        Infill::Panel,
        Infill::None,
    ];

    /// `infill: auto` (7.7).
    pub fn usual(support: Support) -> Infill {
        match support {
            Support::Hung => Infill::None,
            _ => Infill::Balusters,
        }
    }
}

/// A railing with solids.
#[derive(Clone, Debug, PartialEq)]
pub struct BuiltRail {
    /// Roles `rail`, `post`, `baluster`, `panel` and `bracket`. The cells of a flight have it as their `part`, and those
    /// of a guard 0, which is how the checker tells a handrail from a guard. A bar of `infill: rails` is a `baluster`:
    /// it is no handrail and must not be measured as one.
    pub envelope: Envelope,
    /// The widest clear opening between neighbouring balusters, bars and posts, for `stair.gap.max`. None without any.
    pub gap: Option<f64>,
}

/// What a railing depends on beside its stair.
#[derive(Clone, Copy, Debug)]
pub struct Beside<'a> {
    /// what the rods of a hung stair hang from
    pub above: &'a [Crossing],
    /// in the stair's own frame
    pub walls: &'a [Standing],
}

/// What a flight railing is made of, in the plane of its flight.
struct FlightRail<'a> {
    flight: &'a FlightLayout,
    part: u16,
    /// the side it is on: −1 or 1
    sign: f64,
    /// half the width of the stair
    half: f64,
    /// from the stair's side to the middle of the rail
    inward: f64,
    /// the underside of the rail
    under: Incline,
    /// along the flight, the whole of the rail
    span: Span,
}

impl FlightRail<'_> {
    /// Two distances inward from the stair's side as a span across the flight.
    fn across(&self, from: f64, to: f64) -> Span {
        let (a, b) = (self.sign * (self.half - from), self.sign * (self.half - to));
        (a.min(b), a.max(b))
    }

    /// Something `width` wide under the middle of the rail.
    fn centred(&self, width: f64) -> Span {
        self.across(self.inward - width / 2.0, self.inward + width / 2.0)
    }
}

impl StairLayout {
    /// The solids of some runs: those of a rail child ([`StairLayout::stair_rail`]) or of the guard of a well
    /// ([`StairLayout::well_guard`]). `place.frame` is the stair's own frame, and `place.inst` the child.
    pub fn railing(
        &self,
        place: &Place,
        runs: &[RailRun],
        infill: Infill,
        beside: &Beside,
    ) -> Result<BuiltRail, Diag> {
        let mut b = Builder::new(place);
        let mut gap = None;
        let mut widest = |g: f64| gap = Some(gap.map_or(g, |w: f64| w.max(g)));
        let rods = self.rods(beside.above);
        let mut count = Count::default();
        for run in runs {
            match run.place {
                RailPlace::Flight(i) => {
                    let Some(r) = self.flight_rail_of(i, run) else {
                        continue;
                    };
                    let mine: Vec<&Rod> = rods
                        .iter()
                        .filter(|rod| rod.flight == Some(i) && rod.w.0 * r.sign > 0.0)
                        .collect();
                    self.build_flight_rail(
                        &mut b,
                        &r,
                        run,
                        infill,
                        &mine,
                        beside,
                        &mut count,
                        &mut widest,
                    );
                }
                RailPlace::Landing | RailPlace::Well => {
                    build_guard(&mut b, run, infill, &mut count, &mut widest);
                }
            }
        }
        Ok(BuiltRail {
            envelope: b.finish()?,
            gap,
        })
    }

    fn flight_rail_of(&self, index: u32, run: &RailRun) -> Option<FlightRail<'_>> {
        let flight = self.flights.get(index as usize)?;
        let (a, z) = (run.path.first()?, run.path.last()?);
        let f = &flight.flight;
        let along = |p: V2| (p - f.origin).dot(f.dir);
        let w = -(a.at - f.origin).dot(f.dir.perp());
        let half = self.solution.width / 2.0;
        Some(FlightRail {
            flight,
            part: piece(index),
            sign: if w < 0.0 { -1.0 } else { 1.0 },
            half,
            inward: half - w.abs(),
            under: flight.pitch.raised(a.top - a.base - RAIL_DEPTH),
            span: (along(a.at), along(z.at)),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn build_flight_rail(
        &self,
        b: &mut Builder,
        r: &FlightRail,
        run: &RailRun,
        infill: Infill,
        rods: &[&Rod],
        beside: &Beside,
        count: &mut Count,
        widest: &mut impl FnMut(f64),
    ) {
        let f = &r.flight.flight;
        let sloped = |span: Span, low: Incline, top: Incline| between(span, [low; 2], &top);
        let top = r.under.raised(RAIL_DEPTH);
        b.across(
            ("rail", r.part, count.rail()),
            f,
            &sloped(r.span, r.under, top),
            r.centred(run.width),
        );
        if run.carrier == Carrier::Wall {
            for (plan, z) in self.wall_brackets(r, run, rods, beside) {
                b.upright(("bracket", r.part, count.bracket()), &plan, z);
            }
            return;
        }

        // From a rod to something in the railing's plane, `inward` from the side, whose middle is the line given. False
        // where the rod does not reach it.
        let bracket = |b: &mut Builder, count: &mut Count, rod: &Rod, middle: &Incline, inward| {
            let z = middle.at(rod.s);
            if z - ROD / 2.0 < rod.z.0 || z + ROD / 2.0 > rod.z.1 {
                return false;
            }
            let section = [Incline::level(z - ROD / 2.0); 2];
            let span = (rod.s - ROD / 2.0, rod.s + ROD / 2.0);
            let section = between(span, section, &Incline::level(z + ROD / 2.0));
            let tag = ("bracket", r.part, count.bracket());
            b.across(tag, f, &section, r.across(ROD, inward));
            true
        };
        // The treads whose rod carries the rail. A rod beside a well ends at the floor's top, which is below the rail over
        // the upper part of a flight, and some treads have no rod on this side: those carry the rail on a post instead.
        let mut hung: Vec<u32> = Vec::new();
        if run.carrier == Carrier::Rods {
            let middle = r.under.raised(RAIL_DEPTH / 2.0);
            for rod in rods {
                if bracket(b, count, rod, &middle, r.inward - run.width / 2.0) {
                    hung.push(rod.index);
                }
            }
        }

        // What the posts and the balusters stand on: the stringer, or the step at that place.
        let foot = |s: f64| -> Option<Incline> {
            match self.support {
                Support::Stringers => Some(r.flight.pitch.raised(STRINGER_RISE)),
                _ => {
                    let on = |t: &&Tread| s >= t.s.0 + self.solution.nosing;
                    let tread = r.flight.treads.iter().rev().find(on)?;
                    Some(Incline::level(tread.top))
                }
            }
        };
        let stations = self.stations(r.flight);
        let posts = self.posts_at(&stations, infill, r.flight, &hung);
        let mut taken: Vec<Span> = Vec::new();
        for s in &posts {
            let span = (s - RAIL_WIDTH / 2.0, s + RAIL_WIDTH / 2.0);
            let Some(low) = foot(*s).filter(|l| r.under.at(span.0) - l.at(span.0) >= MIN_FEATURE)
            else {
                continue;
            };
            let section = sloped(span, low, r.under);
            let w = r.centred(RAIL_WIDTH);
            b.across(("post", r.part, count.post()), f, &section, w);
            taken.push(span);
        }

        let thin = r.centred(BALUSTER);
        // The lowest line that is clear of everything the railing stands on.
        let floor = match self.support {
            Support::Stringers => r.flight.pitch.raised(STRINGER_RISE),
            _ => r.flight.pitch,
        };
        match infill {
            Infill::None => {}
            Infill::Balusters => {
                for s in &stations.at {
                    let span = (s - BALUSTER / 2.0, s + BALUSTER / 2.0);
                    if !clear_of(&taken, span) {
                        continue;
                    }
                    if let Some(low) = foot(*s) {
                        if r.under.at(span.0) - low.at(span.0) >= MIN_FEATURE {
                            let section = sloped(span, low, r.under);
                            b.across(("baluster", r.part, count.baluster()), f, &section, thin);
                            taken.push(span);
                        }
                    }
                }
                gaps(&mut taken).for_each(&mut *widest);
            }
            Infill::Rails | Infill::Panel => {
                // Between the posts, and on to an end of the rail where a rod carries it there.
                let treads = &r.flight.treads;
                let held = |t: Option<&Tread>| t.is_some_and(|t| hung.contains(&t.index));
                let mut ends = taken.clone();
                if held(treads.first()) {
                    ends.push((r.span.0, r.span.0));
                }
                if held(treads.last()) {
                    ends.push((r.span.1, r.span.1));
                }
                let bays = bays(&mut ends);
                let height = r.under.z - floor.z;
                if infill == Infill::Panel {
                    let low = floor.raised(CLEAR / 2.0);
                    if height - CLEAR / 2.0 >= MIN_FEATURE {
                        for bay in bays {
                            let tag = ("panel", r.part, count.panel());
                            b.across(tag, f, &sloped(bay, low, r.under), thin);
                        }
                    }
                    return;
                }
                let (n, clear) = fill(height, BALUSTER);
                for k in 0..n {
                    let up = clear + f64::from(k) * (clear + BALUSTER);
                    let low = floor.raised(up);
                    for bay in &bays {
                        let section = sloped(*bay, low, low.raised(BALUSTER));
                        b.across(("baluster", r.part, count.baluster()), f, &section, thin);
                    }
                    let middle = low.raised(BALUSTER / 2.0);
                    for rod in rods {
                        // Not through a post, which carries the bar there itself.
                        if clear_of(&taken, (rod.s - ROD / 2.0, rod.s + ROD / 2.0)) {
                            bracket(b, count, rod, &middle, r.inward - BALUSTER / 2.0);
                        }
                    }
                }
                if n > 0 {
                    widest(clear);
                }
            }
        }
    }

    /// The even places along a flight: as many on each step as leave at most `CLEAR` between balusters, and all of them
    /// on the part of the step that no nosing is over.
    fn stations(&self, f: &FlightLayout) -> Stations {
        let s = &self.solution;
        let per_step = ((s.going - TOL) / (CLEAR + BALUSTER)).ceil().max(1.0) as u32;
        let apart = s.going / f64::from(per_step);
        let steps = f.flight.risers.saturating_sub(1);
        let first = (apart - s.nosing) / 2.0;
        Stations {
            per_step,
            at: (0..steps.saturating_mul(per_step))
                .map(|k| first + f64::from(k) * apart)
                // Of a step that is hardly deeper than its nosing nothing is left to stand on.
                .filter(|_| first >= BALUSTER / 2.0)
                .collect(),
        }
    }

    /// Where the posts are: on a stringer at both ends and at most `SPACING` apart, on steps at every second nosing, and
    /// on a hung stair on each tread that is not in `hung`, those whose rod carries the rail. Bars and panels need one at
    /// their upper end too.
    fn posts_at(
        &self,
        stations: &Stations,
        infill: Infill,
        flight: &FlightLayout,
        hung: &[u32],
    ) -> Vec<f64> {
        let at = &stations.at;
        let (Some(first), Some(last)) = (at.first(), at.last()) else {
            return Vec::new();
        };
        let post = RAIL_WIDTH / 2.0;
        let mut out: Vec<f64> = if self.support == Support::Stringers {
            let bays = ((last - first - TOL) / SPACING).ceil().max(1.0) as u32;
            // At the station nearest to each even division, so that no baluster is in the way of one.
            let apart = at.get(1).map_or(1.0, |second| second - first);
            let steps = at.len().saturating_sub(1) as f64;
            let most = (SPACING / apart).floor().max(1.0);
            let bays = bays.max((steps / most).ceil() as u32).max(1);
            (0..=bays)
                .filter_map(|k| {
                    let i = (steps * f64::from(k) / f64::from(bays)).floor() as usize;
                    at.get(i).copied()
                })
                .collect()
        } else {
            let on_hung = self.support == Support::Hung;
            let firsts = at.iter().step_by(stations.per_step.max(1) as usize);
            let mut out: Vec<f64> = firsts
                .zip(&flight.treads)
                .enumerate()
                .filter(|(i, (_, t))| {
                    if on_hung {
                        !hung.contains(&t.index)
                    } else {
                        i % 2 == 0
                    }
                })
                .map(|(_, (s, _))| *s)
                .collect();
            let end = flight
                .treads
                .last()
                .is_some_and(|t| !hung.contains(&t.index));
            if end && matches!(infill, Infill::Rails | Infill::Panel) {
                out.push(*last);
            }
            out
        };
        out.dedup();
        // On a very short step a post is wider than its place: on a stringer it may stand as far out as the rail begins,
        // on a step only between the riser and the nosing above.
        let least = match self.support {
            Support::Stringers => post - self.solution.nosing,
            _ => post,
        };
        let room = at.get(1).map_or(f64::INFINITY, |second| second - first);
        out.retain(|_| *first >= least && room >= 2.0 * post);
        out
    }

    /// The brackets of a rail on a wall: each from the rail's outer face square to the flight as far as the face of the
    /// wall, at most `SPACING` apart where there is wall enough. In plan, and between two elevations.
    ///
    /// They reach only for the wall that the rail is mounted on ([`mounted_on`]). Where it is interrupted, as it is by a
    /// floor between two storeys, there is no bracket, whatever stands beyond; nor is there one through a floor, or through
    /// the place of the guard on it.
    fn wall_brackets(
        &self,
        r: &FlightRail,
        run: &RailRun,
        rods: &[&Rod],
        beside: &Beside,
    ) -> Vec<(Vec<V2>, Span)> {
        let f = &r.flight.flight;
        let face = r.half - (r.inward - run.width / 2.0);
        let out = -f.dir.perp() * r.sign;
        let middle = r.under.raised(RAIL_DEPTH / 2.0);
        let level = |s: f64| (middle.at(s) - ROD / 2.0, middle.at(s) + ROD / 2.0);
        // How far a wall is from the rail's face at a place along the flight and in a range of heights.
        let to_wall = |w: &Standing, s: f64, z: Span| -> Option<f64> {
            if w.low > z.0 + TOL || w.high < z.1 - TOL {
                return None;
            }
            let (near, _) = within_reach(f.at(s, r.sign * face), out, &w.plan, 0.0)?;
            (near >= MIN_FEATURE).then_some(near)
        };
        let from = r.span.0 + ROD;
        let to = r.span.1 - ROD;
        // Close enough together to find an end of the wall, and fine enough to keep off the rods.
        let step = 0.025;
        let tries = ((to - from) / step).floor().max(0.0) as u32;
        let places: Vec<f64> = (0..=tries)
            .map(|k| from + (to - from) * f64::from(k) / f64::from(tries.max(1)))
            .collect();
        let distances: Vec<Vec<Option<f64>>> = beside
            .walls
            .iter()
            .map(|w| places.iter().map(|s| to_wall(w, *s, level(*s))).collect())
            .collect();
        let mounted = mounted_on(&distances);
        // The nearest wall there, and whether it is one of those.
        let reach = |s: f64, z: Span| -> Option<(f64, bool)> {
            let there = beside.walls.iter().zip(&mounted);
            let there = there.filter_map(|(w, on)| Some((to_wall(w, s, z)?, *on)));
            there.min_by(|a, b| a.0.total_cmp(&b.0))
        };
        let at = |s: f64| -> Option<(Vec<V2>, Span)> {
            let z = level(s);
            let (a, b) = (s - ROD / 2.0, s + ROD / 2.0);
            if rods
                .iter()
                .any(|rod| (rod.s - s).abs() < ROD + MIN_FEATURE && rod.z.1 > z.0 && rod.z.0 < z.1)
            {
                return None;
            }
            let ((near, _), (mid, mounted), (far, _)) = (reach(a, z)?, reach(s, z)?, reach(b, z)?);
            // One flat face behind the whole bracket, and nothing of the stair before it.
            if !mounted || ((near + far) / 2.0 - mid).abs() > T_IN {
                return None;
            }
            let end = |s: f64, by: f64| f.at(s, r.sign * (face + by));
            let plan = vec![end(a, 0.0), end(b, 0.0), end(b, far), end(a, near)];
            // A floor at that height is all round the well, and on top of it, where a wall is too far off to take its
            // place, the guard.
            let beyond = mid - (r.half - face) > WALL_REACH + TOL;
            let whole = Rect2::from_points(plan.iter().copied());
            let size = whole.size();
            let in_the_way = beside.above.iter().any(|c| {
                let parts = c.well.as_ref().map_or(&[][..], |w| &w.parts);
                let open: f64 = parts.iter().map(|p| common_area(p, &whole)).sum();
                let guard = if beyond && c.well.is_some() {
                    GUARD_TOP
                } else {
                    0.0
                };
                c.slab.underside < z.1 - TOL
                    && c.slab.top + guard > z.0 + TOL
                    && open < size.x * size.y - ROD * TOL
            });
            if in_the_way {
                return None;
            }
            let outside = Rect2::from_points([f.at(a, r.sign * r.half), end(a, mid), end(b, mid)]);
            let own = self
                .flights
                .iter()
                .map(|f| f.rect)
                .chain(self.landing.iter().map(|l| l.rect));
            let crosses = own.map(|o| common_area(&o, &outside)).sum::<f64>();
            (mid <= r.half - face + TOL || crosses <= ROD * TOL).then_some((plan, z))
        };
        let found = places.iter().filter_map(|s| Some((*s, at(*s)?)));
        // The first, then always the furthest within reach of the one before, and so to the last.
        let mut kept: Vec<(f64, (Vec<V2>, Span))> = Vec::new();
        let mut rest = found.peekable();
        while let Some((s, p)) = rest.next() {
            let needed = match (kept.last(), rest.peek()) {
                (Some((last, _)), Some((next, _))) => next - last > SPACING,
                _ => true,
            };
            if needed {
                kept.push((s, p));
            }
        }
        kept.into_iter().map(|(_, p)| p).collect()
    }
}

/// Which walls a rail is mounted on, given how far each is from its face at some places along it: the nearest, with any
/// that comes within `WALL_REACH` of the same distance, as the walls of two storeys do that stand over one another. Where
/// those are beside less than half of the rail, as a short stub before a long wall, the next nearest too, and so on.
fn mounted_on(distances: &[Vec<Option<f64>>]) -> Vec<bool> {
    let places = distances.first().map_or(0, Vec::len);
    let mut near: Vec<(f64, usize)> = distances
        .iter()
        .enumerate()
        .filter_map(|(i, d)| Some((d.iter().flatten().copied().reduce(f64::min)?, i)))
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut on = vec![false; distances.len()];
    let mut held = vec![false; places];
    let mut from = f64::NEG_INFINITY;
    for (least, i) in near {
        if least > from + WALL_REACH {
            if 2 * held.iter().filter(|h| **h).count() > places {
                break;
            }
            from = least;
        }
        if let (Some(on), Some(d)) = (on.get_mut(i), distances.get(i)) {
            *on = true;
            for (h, d) in held.iter_mut().zip(d) {
                *h |= d.is_some();
            }
        }
    }
    on
}

struct Stations {
    per_step: u32,
    at: Vec<f64>,
}

/// The next index of each role.
#[derive(Default)]
struct Count {
    rail: u32,
    post: u32,
    baluster: u32,
    panel: u32,
    bracket: u32,
}

fn next(n: &mut u32) -> u32 {
    let i = *n;
    *n = n.saturating_add(1);
    i
}

impl Count {
    fn rail(&mut self) -> u32 {
        next(&mut self.rail)
    }
    fn post(&mut self) -> u32 {
        next(&mut self.post)
    }
    fn baluster(&mut self) -> u32 {
        next(&mut self.baluster)
    }
    fn panel(&mut self) -> u32 {
        next(&mut self.panel)
    }
    fn bracket(&mut self) -> u32 {
        next(&mut self.bracket)
    }
}

/// How many things `thick` divide a length so that no more than `CLEAR` is left between them, and what is left.
fn fill(length: f64, thick: f64) -> (u32, f64) {
    let n = ((length - CLEAR - TOL) / (CLEAR + thick)).ceil().max(0.0);
    let n = n.min(1.0e4);
    (n as u32, (length - n * thick) / (n + 1.0))
}

fn clear_of(taken: &[Span], span: Span) -> bool {
    taken
        .iter()
        .all(|t| span.0 >= t.1 + MIN_FEATURE || span.1 <= t.0 - MIN_FEATURE)
}

/// The spaces between things along a line.
fn bays(taken: &mut [Span]) -> Vec<Span> {
    taken.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    let mut end = f64::INFINITY;
    for (a, b) in taken.iter() {
        if a - end >= MIN_FEATURE {
            out.push((end, *a));
        }
        end = if end.is_finite() { end.max(*b) } else { *b };
    }
    out
}

fn gaps(taken: &mut [Span]) -> impl Iterator<Item = f64> {
    bays(taken).into_iter().map(|(a, b)| b - a)
}

/// One straight piece of a guard.
struct Leg {
    from: V2,
    dir: V2,
    length: f64,
    /// whether the path goes on at each end
    joined: (bool, bool),
}

impl Leg {
    fn strip(&self, u: Span, width: f64) -> Rect2 {
        let side = self.dir.perp() * (width / 2.0);
        let (a, b) = (self.from + self.dir * u.0, self.from + self.dir * u.1);
        Rect2::from_points([a - side, a + side, b - side, b + side])
    }

    /// Where a rectangle is along it, if it stands in the strip.
    fn along(&self, r: &Rect2, width: f64) -> Option<Span> {
        let whole = self.strip((-width, self.length + width), width);
        if common_area(&whole, r) <= T_IN * T_IN {
            return None;
        }
        let u = corners(r).map(|p| (p - self.from).dot(self.dir));
        Some((
            u.into_iter().fold(f64::INFINITY, f64::min),
            u.into_iter().fold(f64::NEG_INFINITY, f64::max),
        ))
    }
}

/// A level guard: a rail along the whole path, posts at its ends and corners and at most `SPACING` apart, and the infill.
fn build_guard(
    b: &mut Builder,
    run: &RailRun,
    infill: Infill,
    count: &mut Count,
    widest: &mut impl FnMut(f64),
) {
    let Some(first) = run.path.first() else {
        return;
    };
    let (base, top) = (first.base, first.top);
    let under = top - RAIL_DEPTH;
    let width = run.width;
    let n = run.path.len();
    let next = run.path.iter().cycle().skip(1);
    let legs: Vec<Leg> = run
        .path
        .iter()
        .zip(next)
        .take(if run.closed { n } else { n.saturating_sub(1) })
        .enumerate()
        .filter_map(|(i, (a, b))| {
            Some(Leg {
                from: a.at,
                dir: (b.at - a.at).normalized()?,
                length: (b.at - a.at).length(),
                joined: (run.closed || i > 0, run.closed || i + 2 < n),
            })
        })
        .collect();

    // The rail: the strips of the legs, each as far as the outside of its corners, less those before it.
    let mut whole = Region2::default();
    for leg in &legs {
        let past = |joined: bool| if joined { width / 2.0 } else { 0.0 };
        let u = (-past(leg.joined.0), leg.length + past(leg.joined.1));
        let strip = region(&leg.strip(u, width));
        for piece in strip.subtract(&whole).pieces {
            let plan: Vec<V2> = piece
                .iter()
                .map(|[x, y]| V2::new(from_lattice(*x), from_lattice(*y)))
                .collect();
            b.upright(("rail", 0, count.rail()), &plan, (under, top));
        }
        whole = whole.union(&strip);
    }
    if under - base < MIN_FEATURE {
        return;
    }

    let mut posts: Vec<Rect2> = Vec::new();
    for leg in &legs {
        let end = |joined: bool| if joined { 0.0 } else { width / 2.0 };
        let (from, to) = (end(leg.joined.0), leg.length - end(leg.joined.1));
        let room = to - from;
        let at: Vec<f64> = if room < width + BALUSTER {
            // Too short for two: at the corner it has, or in the middle.
            vec![match leg.joined {
                (true, _) => from,
                (_, true) => to,
                _ => (from + to) / 2.0,
            }]
        } else {
            let bays = ((room - TOL) / SPACING).ceil().max(1.0) as u32;
            (0..=bays)
                .map(|k| from + room * f64::from(k) / f64::from(bays))
                .collect()
        };
        for u in at {
            let post = leg.strip((u - width / 2.0, u + width / 2.0), width);
            let kept = Rect2 {
                min: post.min - V2::new(BALUSTER, BALUSTER),
                max: post.max + V2::new(BALUSTER, BALUSTER),
            };
            if posts.iter().all(|p| common_area(p, &kept) <= T_IN * T_IN) {
                b.upright(("post", 0, count.post()), &corners(&post), (base, under));
                posts.push(post);
            }
        }
    }

    for leg in &legs {
        let mut taken: Vec<Span> = posts.iter().filter_map(|p| leg.along(p, width)).collect();
        for (a, z) in bays(&mut taken) {
            match infill {
                Infill::None => {}
                Infill::Balusters => {
                    let (n, clear) = fill(z - a, BALUSTER);
                    for k in 0..n {
                        let u = a + clear + f64::from(k) * (clear + BALUSTER);
                        let plan = corners(&leg.strip((u, u + BALUSTER), BALUSTER));
                        b.upright(("baluster", 0, count.baluster()), &plan, (base, under));
                    }
                    widest(clear);
                }
                Infill::Rails => {
                    let (n, clear) = fill(under - base, BALUSTER);
                    let plan = corners(&leg.strip((a, z), BALUSTER));
                    for k in 0..n {
                        let low = base + clear + f64::from(k) * (clear + BALUSTER);
                        let tag = ("baluster", 0, count.baluster());
                        b.upright(tag, &plan, (low, low + BALUSTER));
                    }
                    if n > 0 {
                        widest(clear);
                    }
                }
                Infill::Panel => {
                    let low = base + CLEAR / 2.0;
                    if under - low >= MIN_FEATURE {
                        let plan = corners(&leg.strip((a, z), BALUSTER));
                        b.upright(("panel", 0, count.panel()), &plan, (low, under));
                    }
                }
            }
        }
    }
}
