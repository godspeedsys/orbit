//! Work package: Stair. Implements the geometry of a flight (7.4) and the typed layout of a stair (2.7): what the kind's
//! `layout` returns, and its other methods and its rails read.
//!
//! A layout is in the stair's own frame, with absolute elevations: it is known before the stair has a place (3.2), and
//! pinning needs its run. What depends on other blocks is computed from it on demand: the wells from the floors
//! ([`StairLayout::well`]), the railings from the walls beside it (`rail.rs`).

use crate::diag::{codes, Diag, Severity};
use crate::eval::{Anchor, HostForm};
use crate::ids::{InstId, Sym};
use crate::kinds::{AnchorClass, Catalog};
use crate::num::{Frame, Rect2, MIN_FEATURE, T_IN, V2, V3};

use super::plan::{corners, outline, to_world};
use super::solve::{diag, Flight, Incline, Pin, Profile, Shape, Solution, Words, SIDE_MARGIN};
use super::zones::{zones, Zone};

/// Adds what this file defines to the catalogue (15.2). Nothing yet.
pub fn register(cat: &mut Catalog) {}

/// A stringer's width, at the outside of the side margin; the treads end at it (7.7).
pub const STRINGER_WIDTH: f64 = 0.040;
/// The thickness of a riser board (7.4).
pub const RISER_BOARD: f64 = 0.020;
/// The waist of a solid stair, measured square to its soffit (7.7).
pub const WAIST: f64 = 0.150;

/// `support:` (7.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    Stringers,
    Solid,
    Hung,
}

impl Support {
    pub const ALL: [Support; 3] = [Support::Stringers, Support::Solid, Support::Hung];

    /// How far a tread reaches from the centre line of its flight. It ends at the stringers; under a hanger rod or on its
    /// own waist it is as wide as the stair.
    pub(super) fn tread_reach(self, width: f64) -> f64 {
        match self {
            Support::Stringers => width / 2.0 - STRINGER_WIDTH,
            Support::Solid | Support::Hung => width / 2.0,
        }
    }
}

/// What the stair is made of, as far as its layout depends on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Form {
    pub support: Support,
    /// `riser_style: open`. A solid stair has no riser boards either way.
    pub open_risers: bool,
    /// None: automatic (7.4)
    pub tread_thickness: Option<f64>,
}

/// One tread, or one step of a solid stair.
#[derive(Clone, Debug, PartialEq)]
pub struct Tread {
    /// the walking surface it is: `tread[index]`
    pub index: u32,
    /// along the flight, nosing first
    pub s: (f64, f64),
    /// in plan, between the stringers when there are any
    pub rect: Rect2,
    /// the elevation of the walking surface
    pub top: f64,
    /// Its outline in the vertical plane of the flight, counter-clockwise: x is `s` and y the elevation. It is convex and
    /// does not reach below the elevation the stair starts from.
    pub section: Vec<V2>,
}

/// One riser: the step from walking surface `index − 1` up to `index`.
#[derive(Clone, Debug, PartialEq)]
pub struct Riser {
    pub index: u32,
    /// where its face is along the flight
    pub s: f64,
    // the two walking surfaces
    pub low: f64,
    pub high: f64,
    /// None on an open riser, on a solid stair, and on the last riser of a flight, which is the edge arrived at
    pub board: Option<Board>,
}

/// A riser board: it stands on `Riser::low` and stops under the tread above.
#[derive(Clone, Debug, PartialEq)]
pub struct Board {
    pub s: (f64, f64),
    pub rect: Rect2,
    pub top: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FlightLayout {
    pub flight: Flight,
    /// `z_p(s)`: the one line that the geometry, the headroom, the wells and the railings are measured from
    pub pitch: Incline,
    /// the underside of a solid flight
    pub soffit: Option<Incline>,
    /// the overall width, from the first nosing to the arrival edge
    pub rect: Rect2,
    pub treads: Vec<Tread>,
    pub risers: Vec<Riser>,
}

/// The landing of an L or a U.
#[derive(Clone, Debug, PartialEq)]
pub struct LandingLayout {
    /// its walking surface: the risers of flight 1
    pub surface: u32,
    pub rect: Rect2,
    pub top: f64,
    pub underside: f64,
    /// The free edges on the side away from the turn, as one path from the end of flight 1 to the start of flight 2. It
    /// stops at the first nosing of flight 2, which overhangs the landing.
    pub outer: Vec<V2>,
    /// On a U with a gap: the stretch of the near edge between the two flights.
    pub between: Option<(V2, V2)>,
}

/// The typed layout of a stair.
#[derive(Clone, Debug, PartialEq)]
pub struct StairLayout {
    pub solution: Solution,
    pub support: Support,
    pub open_risers: bool,
    /// as resolved; a solid stair has steps and not treads, and ignores it
    pub tread_thickness: f64,
    pub flights: Vec<FlightLayout>,
    pub landing: Option<LandingLayout>,
    /// what must be clear, in walking order (7.5)
    pub zones: Vec<Zone>,
    /// the height of the zones
    pub headroom: f64,
    /// The plan outline: flights and landing, over the overall width, the first nosing included. Counter-clockwise.
    pub outline: Vec<V2>,
    /// The walking line in plan, from the first riser to the arrival edge along the middle of the flights.
    pub walk: Vec<V2>,
}

/// Lays out a solved stair (7.4 to 7.6). The profile is the one it was solved under.
pub fn layout(solution: &Solution, form: &Form, profile: &Profile) -> Result<StairLayout, Diag> {
    let s = solution;
    let refuse = |name: &str, why: String| {
        let message = format!("`{name}` {why}");
        Err(diag(codes::E_RANGE, Severity::Error, message))
    };
    let solid = form.support == Support::Solid;
    if solid && s.nosing > 0.0 {
        return refuse(
            "nosing",
            "must be 0 on a stair with `support: solid`".into(),
        );
    }
    let thickness = match form.tread_thickness {
        // A tread thicker than the riser would run into the one below it.
        Some(t) if !solid && !(t >= MIN_FEATURE && t <= s.riser + T_IN) => {
            let most = Words::new(&s.units).mm(s.riser);
            return refuse(
                "tread_thickness",
                format!("must be more than 1 mm and at most the riser, {most}"),
            );
        }
        Some(t) => t,
        None => profile
            .auto_tread_thickness(s.riser, form.open_risers)
            .min(s.riser),
    };
    let broken = || {
        let message = "the solved stair has a flight without elevations".into();
        diag(codes::E_RANGE, Severity::Error, message)
    };
    let made: Option<Vec<FlightLayout>> = s
        .flights
        .iter()
        .map(|f| lay_flight(s, f, form, thickness))
        .collect();
    let flights = made.ok_or_else(broken)?;
    let landing = match s.landing {
        Some(_) => Some(lay_landing(s, &flights, form, thickness).ok_or_else(broken)?),
        None => None,
    };
    let rects: Vec<Rect2> = flights
        .iter()
        .map(|f| f.rect)
        .chain(landing.iter().map(|l| l.rect))
        .collect();
    let zones = zones(s, profile.headroom).ok_or_else(broken)?;
    Ok(StairLayout {
        solution: s.clone(),
        support: form.support,
        open_risers: form.open_risers,
        tread_thickness: thickness,
        walk: walking_line(s),
        outline: outline(&rects),
        flights,
        landing,
        zones,
        headroom: profile.headroom,
    })
}

/// The plan rectangle between two distances along a flight and two to the right of its centre line.
pub(super) fn strip(f: &Flight, s: (f64, f64), w: (f64, f64)) -> Rect2 {
    Rect2::from_points([f.at(s.0, w.0), f.at(s.1, w.1)])
}

fn lay_flight(s: &Solution, flight: &Flight, form: &Form, thickness: f64) -> Option<FlightLayout> {
    let pitch = s.pitch(flight)?;
    let ground = s.elevation(0)?;
    let solid = form.support == Support::Solid;
    let soffit = solid.then(|| {
        // Through the internal corners of the steps, one riser and the nosing below the pitch line, then the waist.
        let corners = pitch.raised(-s.riser - pitch.slope * s.nosing);
        corners.raised(-WAIST * (1.0 + pitch.slope * pitch.slope).sqrt())
    });
    let half = s.width / 2.0;
    let reach = form.support.tread_reach(s.width);
    let across = (-reach, reach);
    // The board stands behind the nosing line, so a tread without a nosing has it under its own front edge.
    let front = s.nosing.min(RISER_BOARD);

    let (mut treads, mut risers) = (Vec::new(), Vec::new());
    for k in 0..flight.risers {
        let index = flight.first + k + 1;
        let face = f64::from(k) * s.going;
        let (low, high) = (s.elevation(index - 1)?, s.elevation(index)?);
        let arrives = k + 1 == flight.risers;
        let board = (!arrives && !solid && !form.open_risers)
            .then(|| Board {
                s: (face - front, face - front + RISER_BOARD),
                rect: strip(flight, (face - front, face - front + RISER_BOARD), across),
                top: high - thickness,
            })
            .filter(|b| b.top - low >= MIN_FEATURE);
        risers.push(Riser {
            index,
            s: face,
            low,
            high,
            board,
        });
        if arrives {
            break;
        }
        let span = (face - s.nosing, face + s.going);
        let section = match soffit {
            Some(soffit) => between(
                span,
                [Incline::level(ground), soffit],
                &Incline::level(high),
            ),
            None => {
                let bottom = (high - thickness).max(ground);
                corners(&Rect2 {
                    min: V2::new(span.0, bottom),
                    max: V2::new(span.1, high),
                })
                .to_vec()
            }
        };
        treads.push(Tread {
            index,
            s: span,
            rect: strip(flight, span, across),
            top: high,
            section,
        });
    }
    Some(FlightLayout {
        flight: *flight,
        pitch,
        soffit,
        rect: strip(flight, (-s.nosing, flight.run), (-half, half)),
        treads,
        risers,
    })
}

/// The convex section over a span between the higher of two lines and a third, counter-clockwise from its near lower
/// corner: a step of a solid stair, down to its soffit and nowhere below the ground, or a stringer.
///
/// No edge is shorter than `MIN_FEATURE`, so where the lines cross that near an end of the span there is no corner. At
/// the near end the section loses a thin wedge. At the far end it keeps to the line it has followed until then: a step
/// that stands on the ground stands on it with the whole of its underside.
pub(super) fn between(span: Span, low: [Incline; 2], top: &Incline) -> Vec<V2> {
    let [a, b] = low;
    let under = |s: f64| V2::new(s, a.at(s).max(b.at(s)));
    let mut section = vec![under(span.0)];
    let mut end = under(span.1);
    if a.slope != b.slope {
        let meet = (b.z - a.z) / (a.slope - b.slope);
        if meet > span.1 - MIN_FEATURE {
            let flatter = if a.slope < b.slope { a } else { b };
            end.y = flatter.at(span.1);
        } else if meet > span.0 + MIN_FEATURE {
            section.push(under(meet));
        }
    }
    section.extend([
        end,
        V2::new(span.1, top.at(span.1)),
        V2::new(span.0, top.at(span.0)),
    ]);
    section
}

type Span = (f64, f64);

fn lay_landing(
    s: &Solution,
    flights: &[FlightLayout],
    form: &Form,
    thickness: f64,
) -> Option<LandingLayout> {
    let l = s.landing?;
    let (first, second) = (flights.first()?, flights.last()?);
    let top = s.elevation(l.surface)?;
    // Its edge is the last riser of flight 1, as the edge of the upper floor is that of flight 2. A closed riser is as
    // deep as it is high; an open one has the opening that is under every tread; a solid flight runs on into the
    // landing along its soffit.
    let underside = match first.soffit {
        Some(soffit) => soffit.at(first.flight.run),
        None if form.open_risers => top - thickness,
        None => top - thickness.max(s.riser),
    };
    let ground = s.elevation(0)?;
    // A landing that is almost on the ground stands on it: no post is that short.
    let underside = if underside - ground < MIN_FEATURE {
        ground
    } else {
        underside
    };
    let half = s.width / 2.0;
    let away = -s.turn.sign() * half;
    let (one, two) = (&first.flight, &second.flight);
    // The corners of the side away from the turn, in walking order.
    let outer = match s.shape {
        Shape::Straight => return None,
        Shape::L => vec![
            one.at(one.run, away),
            one.at(one.run + s.width, away),
            two.at(-s.nosing, away),
        ],
        Shape::U => vec![
            one.at(one.run, away),
            one.at(one.run + s.width, away),
            two.at(-s.width, away),
            two.at(-s.nosing, away),
        ],
    };
    let between =
        (s.shape == Shape::U && s.gap > 0.0).then(|| (one.at(one.run, -away), two.at(0.0, -away)));
    Some(LandingLayout {
        surface: l.surface,
        rect: l.rect,
        top,
        underside,
        outer,
        between,
    })
}

/// Along the centre lines of the flights, across a landing at the middle of its depth.
fn walking_line(s: &Solution) -> Vec<V2> {
    let mut walk = Vec::new();
    let half = s.width / 2.0;
    for f in &s.flights {
        if f.first > 0 && s.shape == Shape::U {
            walk.push(f.at(-half, 0.0));
        }
        // On an L the middle of the landing is on both centre lines, and flight 1 has already gone there.
        walk.push(f.at(0.0, 0.0));
        walk.push(f.at(f.run, 0.0));
        if f.first == 0 && s.shape != Shape::Straight {
            walk.push(f.at(f.run + half, 0.0));
        }
    }
    walk
}

impl StairLayout {
    /// The elevation the stair starts from: the z of its own frame's origin.
    pub fn base(&self) -> f64 {
        self.solution.elevation(0).unwrap_or(0.0)
    }

    /// The elevation it arrives at.
    pub fn arrival_level(&self) -> f64 {
        let s = &self.solution;
        s.elevation(s.risers).unwrap_or(0.0)
    }

    /// The bounding rectangle of the outline in the own frame: the kind's `plan_extent`.
    pub fn plan_extent(&self) -> Rect2 {
        Rect2::from_points(self.outline.iter().copied())
    }

    /// The own frame in the frame that `at` and `facing`, a unit vector, are given in (7.6, "Pinning").
    pub fn frame(&self, pin: Pin, at: V2, facing: V2) -> Frame {
        Frame {
            origin: self
                .solution
                .origin_for(pin, at, facing)
                .with_z(self.base()),
            x: (-facing.perp()).with_z(0.0),
            y: facing.with_z(0.0),
            z: V3::Z,
        }
    }

    /// The largest clear opening under a tread of an open-riser stair, which `stair.gap.max` limits (7.2). None when the
    /// stair has none.
    pub fn riser_gap(&self) -> Option<f64> {
        (self.open_risers && self.support != Support::Solid)
            .then_some(self.solution.riser - self.tread_thickness)
    }

    /// The names of the anchors of 7.9.
    pub fn anchor_names(&self) -> Vec<Sym> {
        let mut names: Vec<Sym> = vec!["foot".into(), "arrival".into()];
        names.extend(self.landing.iter().map(|_| Sym::from("landing")));
        let treads = self.flights.iter().flat_map(|f| &f.treads);
        names.extend(treads.map(|t| Sym::from(format!("tread[{}]", t.index))));
        names
    }

    /// An anchor of 7.9 in the world, for the stair `owner` with this own frame. The frames are right-handed whether or
    /// not the stair is mirrored (4.2). The foot has the stair's axes: x to the right of the way up and y along it. A
    /// face has them too, from its near left corner. The arrival edge looks back down the stair, x left to right.
    pub fn anchor(&self, name: &str, frame: &Frame, owner: InstId) -> Option<Anchor> {
        let first = &self.flights.first()?.flight;
        let last = &self.flights.last()?.flight;
        let heading = |f: &Flight| frame.vector(f.dir.with_z(0.0));
        let right_of = |d: V3| d.cross(V3::Z);
        let make = |class, origin: V2, z: f64, axes: (V3, V3, V3), extent| Anchor {
            name: name.into(),
            class,
            owner,
            frame: Frame {
                origin: origin.with_z(z),
                x: axes.0,
                y: axes.1,
                z: axes.2,
            },
            extent,
            host: HostForm::None,
        };
        let face = |f: &Flight, rect: &Rect2, z| {
            let y = heading(f);
            let x = right_of(y);
            let (px, py) = (x.xy(), y.xy());
            let mut low = V2::new(f64::INFINITY, f64::INFINITY);
            let mut high = V2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
            for c in corners(rect) {
                let p = to_world(frame, c);
                let (u, v) = (p.dot(px), p.dot(py));
                low = V2::new(low.x.min(u), low.y.min(v));
                high = V2::new(high.x.max(u), high.y.max(v));
            }
            let origin = px * low.x + py * low.y;
            make(AnchorClass::Face, origin, z, (x, y, V3::Z), high - low)
        };
        match name {
            "foot" => {
                let y = heading(first);
                let at = to_world(frame, first.origin);
                let axes = (right_of(y), y, V3::Z);
                Some(make(AnchorClass::Point, at, self.base(), axes, V2::ZERO))
            }
            "arrival" => {
                let y = heading(last);
                let x = right_of(y);
                let middle = to_world(frame, last.at(last.run, 0.0));
                let width = self.solution.width;
                Some(make(
                    AnchorClass::Edge,
                    middle - x.xy() * (width / 2.0),
                    self.arrival_level(),
                    (x, V3::Z, -y),
                    V2::new(width, 0.0),
                ))
            }
            "landing" => {
                let l = self.landing.as_ref()?;
                Some(face(first, &l.rect, l.top))
            }
            _ => {
                let index: u32 = name
                    .strip_prefix("tread[")?
                    .strip_suffix(']')?
                    .parse()
                    .ok()?;
                self.flights.iter().find_map(|f| {
                    let t = f.treads.iter().find(|t| t.index == index)?;
                    Some(face(&f.flight, &t.rect, t.top))
                })
            }
        }
    }

    /// Half the clear width: how far the headroom zones reach from a flight's centre line.
    pub(super) fn clear_half(&self) -> f64 {
        self.solution.width / 2.0 - SIDE_MARGIN
    }
}
