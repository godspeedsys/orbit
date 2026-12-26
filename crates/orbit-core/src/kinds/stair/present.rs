//! Work package: Stair. What a stair says about itself for the model and the proof: its clearance zones as cells (7.5),
//! the void of each well, and its row in the proof bundle (12.1).

use crate::diag::Diag;
use crate::kernel::ConvexRegion;
use crate::kinds::{Clearance, ClearanceKind, StairRow};
use crate::num::{Frame, Plane, V2, V3};
use orbit_base::bundle::FlightRow;

use super::flight::StairLayout;
use super::plan::{corners, polygon_to_world, to_world};
use super::solids::{Builder, Place};
use super::zones::{Prism, Well};
use crate::ids::{InstId, Sym};

impl StairLayout {
    /// The zones that must be clear, as cells in the world, in walking order: `foot`, `headroom_1`, `landing`,
    /// `headroom_2`, `arrival`. Each is as high as the profile's headroom, over the clear width.
    pub fn clearances(&self, place: &Place) -> Result<Vec<Clearance>, Diag> {
        let mut out = Vec::new();
        for zone in &self.zones {
            let name: Sym = match zone.kind {
                ClearanceKind::Headroom { flight } => format!("headroom_{}", flight + 1).into(),
                ClearanceKind::Landing => "landing".into(),
                ClearanceKind::Approach { top: true } => "arrival".into(),
                _ => "foot".into(),
            };
            let mut b = Builder::new(place);
            for (i, prism) in (0u32..).zip(&zone.cells) {
                let (section, flight, w) = section(prism);
                b.across((&name, 0, i), &flight, &section, w);
            }
            let cells = b.finish()?.parts.into_iter();
            out.push(Clearance {
                name,
                kind: zone.kind,
                cells: cells.flat_map(|p| p.solid.cells).collect(),
                required: self.headroom,
            });
        }
        Ok(out)
    }

    /// The stair's row in the proof bundle: which cells are which flight's treads, what each flight starts from and
    /// arrives on, and the rail children, `rail_left` and `rail_right`, that serve it. A landing is named by its walking
    /// surface, which its cell has as `index`.
    pub fn stair_row(&self, frame: &Frame, stair: InstId, rails: &[InstId]) -> StairRow {
        let half = self.solution.width / 2.0;
        let landing = self.landing.as_ref().map(|l| l.surface);
        let last = self.flights.len().saturating_sub(1);
        StairRow {
            stair,
            flights: self
                .flights
                .iter()
                .enumerate()
                .map(|(i, f)| {
                    let edge = |w: f64| to_world(frame, f.flight.at(f.flight.run, w));
                    FlightRow {
                        dir: frame.vector(f.flight.dir.with_z(0.0)).xy(),
                        treads: f.flight.treads(),
                        from: landing.filter(|_| i > 0),
                        to: landing.filter(|_| i < last),
                        arrival: (edge(-half), edge(half)),
                        rails: rails.to_vec(),
                    }
                })
                .collect(),
            axis: None,
        }
    }
}

/// A zone in the vertical plane of its direction: its section, the line it is measured from as a flight, and its width.
fn section(p: &Prism) -> (Vec<V2>, super::solve::Flight, (f64, f64)) {
    let right = -p.dir.perp();
    let (mut s, mut w) = (
        (f64::INFINITY, f64::NEG_INFINITY),
        (f64::INFINITY, f64::NEG_INFINITY),
    );
    for c in corners(&p.rect) {
        let (u, v) = ((c - p.from).dot(p.dir), (c - p.from).dot(right));
        s = (s.0.min(u), s.1.max(u));
        w = (w.0.min(v), w.1.max(v));
    }
    let top = p.line.raised(p.height);
    let line = super::solve::Flight {
        first: 0,
        risers: 0,
        origin: p.from,
        dir: p.dir,
        run: 0.0,
    };
    (super::flight::between(s, [p.line; 2], &top), line, w)
}

impl Well {
    /// What the stair takes out of the floor, in the world: a convex prism for each part of the well, through the slab and
    /// no further. They abut and do not overlap. The region of the `Well` claim.
    pub fn region(&self, frame: &Frame) -> Vec<ConvexRegion> {
        let level = |z: f64, n: V3| Plane::through(V3::Z * z, n);
        self.parts
            .iter()
            .map(|r| {
                let ring = polygon_to_world(frame, &corners(r));
                let sides = ring.iter().zip(ring.iter().cycle().skip(1));
                let sides = sides.filter_map(|(a, b)| {
                    let out = -(*b - *a).normalized()?.perp();
                    Some(Plane::through(a.with_z(0.0), out.with_z(0.0)))
                });
                let ends = [
                    level(self.slab.underside, -V3::Z),
                    level(self.slab.top, V3::Z),
                ];
                ConvexRegion {
                    planes: sides.chain(ends).collect(),
                }
            })
            .collect()
    }
}
