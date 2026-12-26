//! Work package: Stair. Implements the headroom zones of a stair and the wells derived from them (7.5).

use crate::kinds::{Catalog, ClearanceKind};
use crate::num::{from_lattice, to_lattice, Rect2, TOL, T_IN, V2};

use super::flight::{strip, StairLayout};
use super::plan::outline;
use super::solve::{Flight, Incline, Shape, Solution, SIDE_MARGIN};

/// Adds what this file defines to the catalogue (15.2). Nothing yet.
pub fn register(cat: &mut Catalog) {}

/// A plan rectangle of the own frame between two parallel planes, the upper one `height` above the lower.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prism {
    pub rect: Rect2,
    // the lower plane: `line` along `dir` from `from`, and level across it
    pub from: V2,
    pub dir: V2,
    pub line: Incline,
    pub height: f64,
}

impl Prism {
    /// The elevation of the lower plane.
    pub fn floor(&self, p: V2) -> f64 {
        self.line.at((p - self.from).dot(self.dir))
    }

    fn level(rect: Rect2, z: f64, height: f64) -> Prism {
        Prism {
            rect,
            from: V2::ZERO,
            dir: V2::new(0.0, 1.0),
            line: Incline::level(z),
            height,
        }
    }
}

/// One clearance of the stair: a zone that must be empty.
#[derive(Clone, Debug, PartialEq)]
pub struct Zone {
    pub kind: ClearanceKind,
    /// One, or the pieces of a landing's zone. They abut and do not overlap.
    pub cells: Vec<Prism>,
}

/// The zones in walking order: the bottom approach, each flight with the landing between them, the top approach. Each
/// shares an end edge with the next, `clear_width` wide.
pub(super) fn zones(s: &Solution, headroom: f64) -> Option<Vec<Zone>> {
    let c = s.width / 2.0 - SIDE_MARGIN;
    let clear = (-c, c);
    let (first, last) = (s.flights.first()?, s.flights.last()?);
    let one = |kind, cell| Zone {
        kind,
        cells: vec![cell],
    };
    let approach = |f: &Flight, span, z, top| {
        one(
            ClearanceKind::Approach { top },
            Prism::level(strip(f, span, clear), z, headroom),
        )
    };
    let mut out = vec![approach(
        first,
        (-s.nosing - s.approach, -s.nosing),
        s.elevation(0)?,
        false,
    )];
    for (i, f) in (0u32..).zip(&s.flights) {
        if i > 0 {
            let z = s.elevation(f.first)?;
            out.push(Zone {
                kind: ClearanceKind::Landing,
                cells: landing_cells(s, first, f, c)
                    .into_iter()
                    .map(|r| Prism::level(r, z, headroom))
                    .collect(),
            });
        }
        out.push(one(
            ClearanceKind::Headroom { flight: i },
            Prism {
                rect: strip(f, (-s.nosing, f.run), clear),
                from: f.origin,
                dir: f.dir,
                line: s.pitch(f)?,
                height: headroom,
            },
        ));
    }
    let top = (last.run, last.run + s.approach);
    out.push(approach(last, top, s.elevation(s.risers)?, true));
    Some(out)
}

/// The landing less the side margin along every edge that a guard or a railing stands on (7.7), and less the strip where
/// flight 2's first tread overhangs it. It reaches the landing's edges only where the flights meet them, over the clear
/// width.
fn landing_cells(s: &Solution, one: &Flight, two: &Flight, c: f64) -> Vec<Rect2> {
    let m = SIDE_MARGIN;
    let turn = s.turn.sign();
    // Across flight 1, toward the turn; along it from its arrival edge.
    let cell = |along: (f64, f64), across: (f64, f64)| {
        let s = (one.run + along.0, one.run + along.1);
        strip(one, s, (across.0 * turn, across.1 * turn))
    };
    let far = s.width - m;
    match s.shape {
        Shape::Straight => Vec::new(),
        Shape::L => vec![
            cell((0.0, far), (-c, c)),
            cell((m, far), (c, s.width / 2.0 - s.nosing)),
        ],
        Shape::U => vec![
            cell((0.0, m), (-c, c)),
            cell((m, far), (-c, s.width + s.gap + c)),
            strip(two, (-m, -s.nosing), (-c, c)),
        ],
    }
}

/// A floor, as far as a stair needs it: the elevations of its two faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slab {
    pub top: f64,
    pub underside: f64,
}

/// What the stair takes out of one floor (7.5), in the own frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Well {
    pub slab: Slab,
    /// One rectangle for each zone that enters the slab, and on a U the strip between the flights. They abut and do not
    /// overlap; each is to be cut through the whole slab.
    pub parts: Vec<Rect2>,
    /// their outline, counter-clockwise
    pub outline: Vec<V2>,
    /// whether the stair arrives on this floor, so that its arrival edge is an edge of the well
    pub arrives: bool,
}

impl StairLayout {
    /// The well of the stair in a floor: None when the floor's top is not above the foot and at or below the arrival
    /// level. A floor is chosen by elevation alone, and one that the stair does not pass under in plan loses nothing.
    ///
    /// Each zone takes the overall width, from where it first enters the slab's height range to the arrival edge of its
    /// flight. A flight that goes on above an intermediate floor so takes its whole upper part, structure included.
    pub fn well(&self, slab: &Slab) -> Option<Well> {
        let s = &self.solution;
        let (base, arrival) = (self.base(), self.arrival_level());
        if slab.top <= base + TOL || slab.top > arrival + TOL || slab.underside >= slab.top {
            return None;
        }
        let half = s.width / 2.0;
        let across = (-half, half);
        // What is less than `TOL` deep in the slab does not collide with it (12), and takes nothing from it. Measured on
        // the lattice, where the cells of both are, so that the bound of the well in the proof (12.3 G5) begins at the
        // same step.
        let on = |z: f64| from_lattice(to_lattice(z));
        let (top, underside) = (on(slab.top), on(slab.underside));
        let meets = |low: f64, high: f64| on(high).min(top) - on(low).max(underside) >= TOL;
        let enters = |z: f64| meets(z, z + self.headroom);

        let mut parts = Vec::new();
        let first = self.flights.first()?;
        if enters(base) {
            let span = (-s.nosing - s.approach, -s.nosing);
            parts.push(strip(&first.flight, span, across));
        }
        let approach = parts.first().copied();
        let landing = self.landing.as_ref().filter(|l| enters(l.top));
        let mut lanes = Vec::new();
        for (i, f) in self.flights.iter().enumerate() {
            let run = f.flight.run;
            let mut start = f
                .pitch
                .reaches(slab.underside - self.headroom)
                .max(-s.nosing);
            if !meets(f.pitch.at(-s.nosing), f.pitch.at(run) + self.headroom) {
                continue;
            }
            if i > 0 && landing.is_some() {
                // The first nosing is over the landing, which is cut already.
                start = start.max(0.0);
            }
            let rect = strip(&f.flight, (start, run), across);
            parts.push(rect);
            lanes.push(rect);
        }
        parts.extend(landing.map(|l| l.rect));
        if let (Shape::U, [a, b]) = (s.shape, lanes.as_slice()) {
            // The two run along own y, so the strip is what is between them, as far as they are side by side; the bottom
            // approach is in the lane of flight 1.
            let a = approach.map_or(*a, |p| p.union(a));
            let between = Rect2 {
                min: V2::new(a.max.x.min(b.max.x), a.min.y.max(b.min.y)),
                max: V2::new(a.min.x.max(b.min.x), first.flight.run),
            };
            if between.size().x > T_IN && between.size().y > T_IN {
                parts.push(between);
            }
        }
        (!parts.is_empty()).then(|| Well {
            slab: *slab,
            outline: outline(&parts),
            parts,
            arrives: (slab.top - arrival).abs() <= TOL,
        })
    }
}
