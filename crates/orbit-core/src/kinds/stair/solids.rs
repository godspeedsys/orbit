//! Work package: Stair. Implements the structure of a stair as solids (7.4, 7.7): treads or steps, riser boards, stringers,
//! hanger rods, the landing and its posts.
//!
//! A pure function of a layout, the place of the stair and the floors it crosses. Every part is a convex cell or a few,
//! built in the world from one plan or one section, so parts that touch share a plane. No two parts share volume.

use crate::diag::{codes, Diag, Severity};
use crate::ids::{InstId, MaterialId};
use crate::kernel::{CellTag, PathError, Solid};
use crate::kinds::{Envelope, Part};
use crate::num::{Frame, Rect2, MIN_FEATURE, TOL, V2, V3};
use crate::value::Path2;

use super::flight::{between, strip, StairLayout, Support, STRINGER_WIDTH};
use super::plan::{comes_within, common_area, corners, to_world, Span};
use super::rail::{Standing, CLEARANCE, GUARD_BACK, GUARD_WIDTH};
use super::solve::{diag, Flight, Incline, Shape};
use super::zones::{Slab, Well};

/// How far a stringer's top edge is above the pitch plane, and how deep it is, both measured vertically (7.7).
pub const STRINGER_RISE: f64 = 0.050;
pub const STRINGER_DEPTH: f64 = 0.300;
/// The least length of the level cut that a stringer stands on. The depth above gives more under every legal riser; the
/// stringer of a steeper stair is as much deeper as this takes, or it would touch its floor at a point.
const STRINGER_FOOT: f64 = 0.040;
/// The side of a hanger rod, of a baluster and of a bracket: the smallest section there is (12.5).
pub const ROD: f64 = 0.012;
/// The side of the posts under the landing of a solid stair. The spec gives none.
pub const LANDING_POST: f64 = 0.100;

/// How far from a well's edge a post keeps, so that the guard of the well has its place (7.7): 50 mm back, 40 mm wide.
const GUARD_ROOM: f64 = GUARD_BACK + GUARD_WIDTH + 0.010;

/// Where a stair is built and as what.
#[derive(Clone, Copy)]
pub struct Place<'a> {
    /// the stair's own frame in the world ([`StairLayout::frame`])
    pub frame: &'a Frame,
    /// the block the cells belong to: the stair, or one of its rails
    pub inst: InstId,
    /// the material of a cell role
    pub material: &'a dyn Fn(&str) -> MaterialId,
}

/// The material a role has when nothing says otherwise (8.1): its name in the library.
pub fn default_material(role: &str, support: Support) -> &'static str {
    match role {
        "tread" | "landing" if support == Support::Solid => "concrete",
        "tread" | "landing" | "riser" | "stringer" => "timber",
        _ => "steel",
    }
}

/// A floor that the stair passes or arrives on, with its well there. With no well it is whatever `hang_from` names, as
/// far as rods are concerned: they end at its underside.
#[derive(Clone, Debug, PartialEq)]
pub struct Crossing {
    pub slab: Slab,
    pub well: Option<Well>,
}

/// What other stairs have round a stair, as those of one shaft do. All of it is in this stair's own frame
/// ([`Standing::into_world`], [`Standing::into_own`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct Others<'a> {
    /// the wells they have in the floors, the one this stair starts from included ([`Well::openings`])
    pub openings: &'a [Standing],
    /// where they stand and what they keep clear ([`StairLayout::standing`])
    pub standing: &'a [Standing],
}

/// One hanger rod.
#[derive(Clone, Debug, PartialEq)]
pub struct Rod {
    /// of the tread or the landing it carries: the walking surface
    pub index: u32,
    /// the flight it belongs to, from 0; None at a landing
    pub flight: Option<u32>,
    /// the middle of it along the flight; 0 at a landing
    pub s: f64,
    /// across the flight: to the right when positive
    pub w: Span,
    /// in the own frame
    pub plan: Rect2,
    pub z: Span,
}

/// Gathers cells into the parts of an envelope, one for each role and piece, and remembers the first that failed.
pub(super) struct Builder<'a> {
    place: Place<'a>,
    parts: Vec<Part>,
    failed: Option<PathError>,
}

impl<'a> Builder<'a> {
    pub fn new(place: &Place<'a>) -> Builder<'a> {
        Builder {
            place: *place,
            parts: Vec::new(),
            failed: None,
        }
    }

    fn add(&mut self, tag: (&str, u16, u32), solid: Result<Solid, PathError>) {
        let (role, piece, index) = tag;
        let solid = match solid {
            Ok(s) => s,
            Err(e) => {
                self.failed.get_or_insert(e);
                return;
            }
        };
        let tag = CellTag {
            inst: self.place.inst,
            part: piece,
            role: role.into(),
            index,
        };
        let at = self
            .parts
            .iter()
            .position(|p| &*p.role == role && p.piece == piece);
        if at.is_none() {
            self.parts.push(Part {
                solid: Solid::default(),
                material: (self.place.material)(role),
                role: tag.role.clone(),
                piece,
            });
        }
        let at = at.unwrap_or(self.parts.len().saturating_sub(1));
        for c in solid.cells {
            if let Some(part) = self.parts.get_mut(at) {
                part.solid.cells.push(c.stamped(&tag, 0));
            }
        }
    }

    /// Something upright over a plan polygon of the own frame.
    pub fn upright(&mut self, tag: (&str, u16, u32), plan: &[V2], z: Span) {
        let frame = level_frame(self.place.frame);
        self.add(tag, Solid::prism_in(&frame, &closed(plan), z.0, z.1, None));
    }

    /// Something with one section over its whole width: `section` is in the vertical plane of the flight, `s` and the
    /// elevation, and `w` the two distances to the right of the flight's centre line.
    pub fn across(&mut self, tag: (&str, u16, u32), f: &Flight, section: &[V2], w: Span) {
        let frame = section_frame(self.place.frame, f);
        let section = closed(section);
        self.add(tag, Solid::prism_in(&frame, &section, w.0, w.1, None));
    }

    /// The envelope, in which every cell is a shell cell of its own: its `parent` is its place among all of them.
    pub fn finish(mut self) -> Result<Envelope, Diag> {
        let cells = self.parts.iter_mut().flat_map(|p| &mut p.solid.cells);
        for (i, c) in (0u32..).zip(cells) {
            c.parent = i;
        }
        match self.failed {
            None => Ok(Envelope { parts: self.parts }),
            Some(e) => {
                let code = match e {
                    PathError::OutOfWorld { .. } => codes::E_RANGE,
                    _ => codes::E_INTERNAL,
                };
                let message = format!("the stair cannot be built: {e}");
                Err(diag(code, Severity::Error, message))
            }
        }
    }
}

fn closed(pts: &[V2]) -> Path2 {
    Path2 {
        pts: pts.to_vec(),
        closed: true,
        ..Path2::default()
    }
}

/// The own frame with absolute elevations as its z.
fn level_frame(own: &Frame) -> Frame {
    Frame {
        origin: own.origin.xy().with_z(0.0),
        ..*own
    }
}

/// The vertical plane of a flight: x along the travel, y up, and z to the right in the own frame.
fn section_frame(own: &Frame, f: &Flight) -> Frame {
    Frame {
        origin: to_world(own, f.origin).with_z(0.0),
        x: own.vector(f.dir.with_z(0.0)),
        y: V3::Z,
        z: own.vector((-f.dir.perp()).with_z(0.0)),
    }
}

/// The `part` of the cells of a flight; 0 is of none (7.7).
pub(super) fn piece(flight: u32) -> u16 {
    u16::try_from(flight).map_or(u16::MAX, |f| f.saturating_add(1))
}

/// The two sides of a flight as spans across it, from `from` to `to` inward of its side: the left one first.
pub(super) fn margins(width: f64, from: f64, to: f64) -> [Span; 2] {
    let half = width / 2.0;
    [(from - half, to - half), (half - to, half - from)]
}

impl Crossing {
    /// The top of the rod that stands over `plan` from `z` up, or None when nothing here holds one.
    ///
    /// Outside the well it is the underside of the slab. In the well it is the floor's top, provided a side of the rod
    /// lies in a side of the well. `Some(None)` is a rod that passes through the opening, or beside this floor's height.
    fn holds(&self, plan: &Rect2, z: f64) -> Option<Option<f64>> {
        if self.slab.top - z < ROD {
            return Some(None);
        }
        let parts = self.well.as_ref().map_or(&[][..], |w| &w.parts);
        let within = |r: &Rect2| parts.iter().map(|p| common_area(p, r)).sum::<f64>();
        // Half of what a contact may be off by, along one side of the rod.
        let crumb = ROD * TOL / 2.0;
        let size = plan.size();
        let inside = within(plan);
        if inside <= crumb {
            let under = self.slab.underside;
            return (under - z >= ROD).then_some(Some(under));
        }
        if inside < size.x * size.y - crumb {
            return None;
        }
        let beside = [
            V2::new(size.x, 0.0),
            V2::new(-size.x, 0.0),
            V2::new(0.0, size.y),
            V2::new(0.0, -size.y),
        ];
        let held = beside.into_iter().any(|by| {
            let next = Rect2 {
                min: plan.min + by,
                max: plan.max + by,
            };
            within(&next) <= crumb
        });
        Some(held.then_some(self.slab.top))
    }
}

impl StairLayout {
    /// The floors among these that the stair crosses, each with its well, lowest first (7.5).
    pub fn crossings(&self, slabs: &[Slab]) -> Vec<Crossing> {
        let (low, high) = (self.base() + TOL, self.arrival_level() + TOL);
        let mut out: Vec<Crossing> = slabs
            .iter()
            .filter(|s| s.top > low && s.top <= high && s.underside < s.top)
            .map(|s| Crossing {
                slab: *s,
                well: self.well(s),
            })
            .collect();
        out.sort_by(|a, b| a.slab.top.total_cmp(&b.slab.top));
        out
    }

    /// The stair's own cells (7.7): roles `tread`, `riser`, `stringer`, `rod`, `landing` and `post`, each tagged with its
    /// flight as `part` and with its walking surface as `index` (a stringer: 0 on the left and 1 on the right).
    ///
    /// Rods end where `above` says. They and a solid stair's landing posts are the only parts that depend on it.
    ///
    /// This is a stair on its own. One that shares a shaft with others is built by [`StairLayout::structure_among`].
    pub fn structure(&self, place: &Place, above: &[Crossing]) -> Result<Envelope, Diag> {
        self.structure_among(place, above, &Others::default())
    }

    /// The same beside other stairs. The posts under a solid landing are what depends on them: see
    /// [`StairLayout::landing_posts`].
    pub fn structure_among(
        &self,
        place: &Place,
        above: &[Crossing],
        others: &Others,
    ) -> Result<Envelope, Diag> {
        let mut b = Builder::new(place);
        let reach = self.support.tread_reach(self.solution.width);
        let across = (-reach, reach);
        for (i, f) in (0u32..).zip(&self.flights) {
            let part = piece(i);
            for t in &f.treads {
                b.across(("tread", part, t.index), &f.flight, &t.section, across);
            }
            for r in &f.risers {
                if let Some(board) = &r.board {
                    let z = [Incline::level(r.low); 2];
                    let section = between(board.s, z, &Incline::level(board.top));
                    b.across(("riser", part, r.index), &f.flight, &section, across);
                }
            }
            if self.support == Support::Stringers {
                let sides = margins(self.solution.width, 0.0, STRINGER_WIDTH);
                for (side, w) in (0u32..).zip(sides) {
                    for section in self.stringer(i, &f.pitch, f.flight.run) {
                        b.across(("stringer", part, side), &f.flight, &section, w);
                    }
                }
            }
        }
        if let Some(l) = &self.landing {
            b.upright(
                ("landing", 0, l.surface),
                &corners(&l.rect),
                (l.underside, l.top),
            );
            for (i, (plan, foot)) in (0u32..).zip(self.landing_posts(above, others)) {
                b.upright(("post", 0, i), &corners(&plan), (foot, l.underside));
            }
        }
        for r in self.rods(above) {
            let part = r.flight.map_or(0, piece);
            b.upright(("rod", part, r.index), &corners(&r.plan), r.z);
        }
        b.finish()
    }

    /// The sections of a stringer. It is plumb at the first nosing and at the arrival edge. The first flight's is cut
    /// level at the ground. That of a flight from a landing stands on the landing and goes on down beside its edge, where
    /// it touches it too: two sections.
    fn stringer(&self, flight: u32, pitch: &Incline, run: f64) -> Vec<Vec<V2>> {
        let s = &self.solution;
        let drop = (STRINGER_DEPTH - STRINGER_RISE).max(s.riser + pitch.slope * STRINGER_FOOT);
        let (bottom, top) = (pitch.raised(-drop), pitch.raised(STRINGER_RISE));
        let ground = Incline::level(self.base());
        if flight == 0 {
            return vec![between((-s.nosing, run), [ground, bottom], &top)];
        }
        let mut out = vec![between((0.0, run), [ground, bottom], &top)];
        if let Some(l) = self.landing.as_ref().filter(|_| s.nosing >= MIN_FEATURE) {
            let on = [Incline::level(l.top), bottom];
            out.push(between((-s.nosing, 0.0), on, &top));
        }
        out
    }

    /// The posts of a solid stair's landing and the elevation each stands on: in the corners, or as far in from one as the
    /// guard of a well below needs. None where the landing is on the ground itself.
    ///
    /// Where there is nothing to stand on, a corner has no post. So it is in a shaft: the floor is open under the landing
    /// and the space below belongs to the next stair down. Fewer than four mean that the landing hangs, wholly or in part,
    /// between its two flights, into which it runs on, as a concrete stair in a shaft does.
    pub fn landing_posts(&self, floors: &[Crossing], others: &Others) -> Vec<(Rect2, f64)> {
        let Some(l) = self
            .landing
            .as_ref()
            .filter(|_| self.support == Support::Solid)
        else {
            return Vec::new();
        };
        // A quarter of the narrowest landing at most, so that the four stand apart.
        let side = LANDING_POST.min(self.solution.width / 4.0);
        let r = &l.rect;
        let size = r.size();
        let mut out = Vec::new();
        for (right, back) in [(false, false), (true, false), (true, true), (false, true)] {
            let at = |end: bool, low: f64, whole: f64, by: f64| {
                if end {
                    low + whole - side - by
                } else {
                    low + by
                }
            };
            let tries = [
                (0.0, 0.0),
                (GUARD_ROOM, 0.0),
                (0.0, GUARD_ROOM),
                (GUARD_ROOM, GUARD_ROOM),
            ];
            let found = tries.into_iter().find_map(|(dx, dy)| {
                let min = V2::new(
                    at(right, r.min.x, size.x, dx),
                    at(back, r.min.y, size.y, dy),
                );
                let plan = Rect2 {
                    min,
                    max: min + V2::new(side, side),
                };
                let foot = self.stands_on(&plan, l.underside, floors)?;
                // Not in the opening of another stair, in the place of its guard, or in what it keeps clear.
                let open = others.openings.iter().any(|o| {
                    (o.high - foot).abs() <= TOL && comes_within(&plan, &o.plan, GUARD_ROOM)
                });
                let taken = others.standing.iter().any(|o| {
                    o.low < l.underside - TOL
                        && o.high > foot + TOL
                        && comes_within(&plan, &o.plan, CLEARANCE)
                });
                (!open && !taken).then_some((plan, foot))
            });
            out.extend(found.filter(|(_, foot)| l.underside - foot >= MIN_FEATURE));
        }
        out
    }

    /// The elevation of what is under a post that reaches up to `z`: the highest floor there that is not open, or the
    /// surface the stair starts from. None where it would stand in the edge of a well, or in the way of its guard.
    fn stands_on(&self, plan: &Rect2, z: f64, floors: &[Crossing]) -> Option<f64> {
        let size = plan.size();
        let mut below: Vec<&Crossing> = floors
            .iter()
            .filter(|c| c.slab.top <= z + TOL && c.slab.top > self.base())
            .collect();
        below.sort_by(|a, b| b.slab.top.total_cmp(&a.slab.top));
        for c in below {
            let parts = c.well.as_ref().map_or(&[][..], |w| &w.parts);
            let room = V2::new(GUARD_ROOM, GUARD_ROOM);
            let beside = parts.iter().any(|p| {
                let kept = Rect2 {
                    min: p.min - room,
                    max: p.max + room,
                };
                common_area(&kept, plan) > size.x * TOL
            });
            if !beside {
                return Some(c.slab.top);
            }
            let open: f64 = parts.iter().map(|p| common_area(p, plan)).sum();
            if open < size.x * size.y - size.x * TOL {
                return None;
            }
        }
        Some(self.base())
    }

    /// The hanger rods of a hung stair (7.7): one at each end of each tread and one at each corner of the landing, 12 mm
    /// square, with the outer face in the stair's side plane. A tread's stands clear of the nosing of the tread above it.
    ///
    /// Each ends at the first of `above` that holds it: at the underside of a slab, or beside a well at the floor's top,
    /// in contact with the slab's edge. One that has only an opening beside it, as between the flights of a U, would hang
    /// from nothing and is left out; with no floor at all they all run up to the arrival level, and the proof says what
    /// is missing.
    pub fn rods(&self, above: &[Crossing]) -> Vec<Rod> {
        let mut out = Vec::new();
        if self.support != Support::Hung {
            return out;
        }
        let mut above: Vec<&Crossing> = above.iter().collect();
        above.sort_by(|a, b| a.slab.top.total_cmp(&b.slab.top));
        let top_of = |plan: &Rect2, z: f64| -> Option<f64> {
            if above.is_empty() {
                return Some(self.arrival_level()).filter(|t| t - z >= ROD);
            }
            for c in &above {
                if let Some(top) = c.holds(plan, z)? {
                    return Some(top);
                }
            }
            None
        };
        let s = &self.solution;
        let sides = margins(s.width, 0.0, ROD);
        for (i, f) in (0u32..).zip(&self.flights) {
            let last = f.treads.last().map(|t| t.index);
            for t in &f.treads {
                let over = if Some(t.index) == last { 0.0 } else { s.nosing };
                let (lo, hi) = (t.s.0 + s.nosing + ROD / 2.0, t.s.1 - over - ROD / 2.0);
                if lo > hi {
                    continue;
                }
                for w in sides {
                    // In the middle, or where the edge of a well runs through the middle, at one end.
                    let found = [(lo + hi) / 2.0, lo, hi].into_iter().find_map(|at| {
                        let plan = strip(&f.flight, (at - ROD / 2.0, at + ROD / 2.0), w);
                        Some((at, plan, top_of(&plan, t.top)?))
                    });
                    out.extend(found.map(|(at, plan, top)| Rod {
                        index: t.index,
                        flight: Some(i),
                        s: at,
                        w,
                        plan,
                        z: (t.top, top),
                    }));
                }
            }
        }
        if let Some(l) = &self.landing {
            for plan in self.landing_corners(&l.rect) {
                out.extend(top_of(&plan, l.top).map(|top| Rod {
                    index: l.surface,
                    flight: None,
                    s: 0.0,
                    w: (0.0, 0.0),
                    plan,
                    z: (l.top, top),
                }));
            }
        }
        out
    }

    /// The feet of the rods of a landing: in its corners, and short of the nosing of flight 2, which overhangs it.
    fn landing_corners(&self, rect: &Rect2) -> Vec<Rect2> {
        let s = &self.solution;
        let (Some(one), Some(two)) = (self.flights.first(), self.flights.last()) else {
            return Vec::new();
        };
        let (one, two) = (&one.flight, &two.flight);
        // From the edge of the landing that flight 2 leaves, and from that of flight 1.
        let leave = (-s.nosing - ROD, -s.nosing);
        let arrive = (one.run, one.run + ROD);
        let far = (one.run + s.width - ROD, one.run + s.width);
        let turn = s.turn.sign();
        let outer = |w: Span| (w.0 * turn, w.1 * turn);
        let half = s.width / 2.0;
        let away = outer((-half, ROD - half));
        let mut out = vec![strip(one, arrive, away), strip(one, far, away)];
        match s.shape {
            Shape::Straight => return Vec::new(),
            Shape::L => {
                out.push(strip(two, leave, away));
                // In the inner corner a nosing deeper than the side margin less a rod leaves no room beside the zone.
                if s.nosing + ROD <= super::solve::SIDE_MARGIN {
                    out.push(strip(two, leave, outer((half - ROD, half))));
                }
            }
            Shape::U => {
                out.push(strip(two, (-s.width, ROD - s.width), away));
                out.push(strip(two, leave, away));
            }
        }
        out.retain(|r| common_area(r, rect) > 0.0);
        out
    }
}
