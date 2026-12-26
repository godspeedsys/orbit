//! Work package: Verification. Implements the stair rows, the clearance zones and the attested rule facts of a stair, from
//! its layout (7.5, 7.9, 12.1), and the lines for the guards its wells go without (12.2).
//!
//! The layout is in the stair's own frame with absolute elevations; the rows are in the world. A stair kind returns these
//! in its `Presentation`, and `rows` puts them in the bundle.

use orbit_base::bundle::{AttestRow, FlightRow, NarrowRow, StairRow};
use orbit_base::rules::{rule_registry, Cmp};
use orbit_base::units::message_millimetres;

use crate::ids::{InstId, Sym};
use crate::kernel::Cell;
use crate::kinds::stair::flight::StairLayout;
use crate::kinds::stair::plan::{corners, polygon_to_world, to_world};
use crate::kinds::stair::rail::{OmitReason, WellGuard};
use crate::kinds::stair::zones::Prism;
use crate::kinds::{Clearance, ClearanceKind, RuleFact};
use crate::num::{Frame, Plane, TOL, V2, V3};
use crate::prove::cells::Cells;

/// The layout statement of a stair (12.1): which treads make which flight, and where each flight ends. `rails` gives the
/// railing children that serve a flight, by its number from 0. A landing goes by the number of its walking surface, which
/// is the `index` its cells are tagged with.
pub fn row(
    stair: InstId,
    layout: &StairLayout,
    frame: &Frame,
    rails: impl Fn(u32) -> Vec<InstId>,
) -> StairRow {
    let landing = layout.landing.as_ref().map(|l| l.surface);
    let half = layout.solution.width / 2.0;
    let last = layout.flights.len().saturating_sub(1);
    let flights = (0u32..)
        .zip(&layout.flights)
        .map(|(i, f)| {
            let f = &f.flight;
            let edge = |w: f64| to_world(frame, f.at(f.run, w));
            FlightRow {
                dir: heading(frame, f.dir),
                treads: f.treads(),
                from: landing.filter(|_| i > 0),
                to: landing.filter(|_| (i as usize) < last),
                arrival: (edge(-half), edge(half)),
                rails: rails(i),
            }
        })
        .collect();
    StairRow {
        stair,
        flights,
        axis: None,
    }
}

/// A plan direction of the own frame, in the world.
fn heading(frame: &Frame, dir: V2) -> V2 {
    let d = frame.vector(dir.with_z(0.0)).xy();
    d.normalized().unwrap_or(d)
}

/// The zones a stair keeps clear (7.5), in walking order: `foot`, a `headroom` for each flight with the `landing` between
/// them, `arrival`. None when a zone has no cell, which a stair that was solved does not have.
pub fn clearances(layout: &StairLayout, frame: &Frame) -> Option<Vec<Clearance>> {
    let several = layout.flights.len() > 1;
    let name = |kind: &ClearanceKind| -> Sym {
        match kind {
            ClearanceKind::Approach { top: false } => "foot".into(),
            ClearanceKind::Approach { top: true } => "arrival".into(),
            ClearanceKind::Headroom { flight } if several => {
                format!("headroom_{}", flight + 1).into()
            }
            ClearanceKind::Headroom { .. } => "headroom".into(),
            _ => "landing".into(),
        }
    };
    let zones = layout.zones.iter();
    zones
        .map(|z| {
            let cells: Option<Vec<Cell>> = z.cells.iter().map(|p| prism(p, frame)).collect();
            Some(Clearance {
                name: name(&z.kind),
                kind: z.kind,
                cells: cells.filter(|c| !c.is_empty())?,
                required: layout.headroom,
            })
        })
        .collect()
}

fn prism(p: &Prism, frame: &Frame) -> Option<Cell> {
    let ring = polygon_to_world(frame, &corners(&p.rect));
    let dir = heading(frame, p.dir);
    let up = V3::new(-p.line.slope * dir.x, -p.line.slope * dir.y, 1.0).normalized()?;
    let from = to_world(frame, p.from);
    let floor = Plane::through(from.with_z(p.line.z), -up);
    let ceiling = Plane::through(from.with_z(p.line.z + p.height), up);
    Cell::between(&ring, &floor, &ceiling)
}

/// The facts of a stair that the checker can only compare (7.2): the widest gap in it. `infill` is the widest clear gap of
/// its railings, where they have any. The other rules of a stair it measures itself.
pub fn facts(layout: &StairLayout, infill: Option<f64>) -> Vec<RuleFact> {
    let gap = layout.riser_gap().unwrap_or(0.0);
    vec![RuleFact {
        rule: "stair.gap.max".into(),
        measured: Some(gap.max(infill.unwrap_or(0.0))),
    }]
}

/// The attested rows of every presentation: for each fact with a number whose rule is of the block's profile and is not
/// measured by the checker, the number against the limit, with `TOL` in the design's favour. A fact without a number says
/// that the checker measures it.
pub fn attested(cells: &Cells) -> Vec<AttestRow> {
    let registry = rule_registry();
    let mut out = Vec::new();
    for (subject, shown) in &cells.model.presentations {
        let Some(info) = cells.model.insts.get(subject) else {
            continue;
        };
        for fact in &shown.rules {
            let Some(measured) = fact.measured else {
                continue;
            };
            let rule = registry.iter().find(|r| {
                r.id == fact.rule && r.profile == info.facts.rules && r.class == info.class
            });
            let Some(rule) = rule.filter(|r| !r.checked) else {
                continue;
            };
            let limit = rule.limit.metres();
            let (holds, word) = match rule.cmp {
                Cmp::AtMost => (measured <= limit + TOL, "at most"),
                Cmp::AtLeast => (measured >= limit - TOL, "at least"),
            };
            let (is, wanted) = (message_millimetres(measured), message_millimetres(limit));
            out.push(AttestRow {
                rule: fact.rule.clone(),
                subject: *subject,
                measured: Some(measured),
                holds,
                message: format!("{is}, {word} {wanted} is required"),
            });
        }
    }
    out
}

/// The stair rows of the model, and after them those of the presentations of stairs that have none.
pub fn rows(cells: &Cells) -> Vec<StairRow> {
    let mut out = cells.model.stairs.clone();
    for shown in cells.model.presentations.values() {
        if let Some(row) = &shown.stair {
            if !out.iter().any(|r| r.stair == row.stair) {
                out.push(row.clone());
            }
        }
    }
    out
}

/// The parts of a well's edge that go without a guard, for `ProofFacts.narrowed`: one line for each, as the stair and the
/// floor the well is in.
pub fn omissions(stair: InstId, floor: InstId, guard: &WellGuard) -> Vec<NarrowRow> {
    let line = |why: OmitReason| {
        let why = match why {
            OmitReason::Arrival => "arrival",
            OmitReason::Wall => "wall",
            OmitReason::Stair => "stair",
            OmitReason::Short => "too short",
        };
        NarrowRow {
            what: format!("guard omitted: {why}").into(),
            subject: stair,
            object: Some(floor),
            volume: 0.0,
            reported: true,
        }
    };
    guard.omitted.iter().map(|o| line(o.why)).collect()
}
