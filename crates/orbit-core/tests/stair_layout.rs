//! The stair layout of 7.4 to 7.7 against the geometry, zone and railing cases of 7.10, in closed form, and as
//! properties of random stairs. What a case says about a proof is tested here as the fact in plan and elevation that the
//! proof rests on; `stair_solids.rs` and `stair_proof.rs` have the solids.

use orbit_core::diag::{codes, Severity};
use orbit_core::ids::InstId;
use orbit_core::kinds::stair::flight::*;
use orbit_core::kinds::stair::plan::{area, polygon_to_own, polygon_to_world, to_world};
use orbit_core::kinds::stair::rail::*;
use orbit_core::kinds::stair::solve::*;
use orbit_core::kinds::stair::zones::*;
use orbit_core::kinds::{AnchorClass, ClearanceKind, MemberSeg, PlanMember, PlanRole};
use orbit_core::num::{Frame, Rect2, RES, TOL, V2, V3};
use orbit_core::rules::rule_registry;
use orbit_core::units::UnitSystem;
use proptest::prelude::*;

const H: f64 = 2.032;
const NU: f64 = 0.025;
const EAST: V2 = V2::new(1.0, 0.0);
const NORTH: V2 = V2::new(0.0, 1.0);

fn profile(name: &str, shape: Shape) -> Profile {
    Profile::from_rules(&rule_registry(), name, shape).unwrap()
}

fn form(support: Support, open_risers: bool) -> Form {
    Form {
        support,
        open_risers,
        tread_thickness: None,
    }
}

const USUAL: Form = Form {
    support: Support::Stringers,
    open_risers: false,
    tread_thickness: None,
};

fn build(name: &str, spec: &StairSpec, form: &Form) -> StairLayout {
    let p = profile(name, spec.shape);
    let s = solve(spec, &p).unwrap_or_else(|r| panic!("{r:?}")).solution;
    layout(&s, form, &p).unwrap_or_else(|d| panic!("{d:?}"))
}

fn shaped(shape: Shape, turn: Turn, rise: f64) -> StairSpec {
    StairSpec {
        shape,
        turn,
        ..StairSpec::new(0.0, rise)
    }
}

fn slab(top: f64, thickness: f64) -> Slab {
    Slab {
        top,
        underside: top - thickness,
    }
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Rect2 {
    Rect2::from_points([V2::new(x0, y0), V2::new(x1, y1)])
}

fn mirror(r: &Rect2) -> Rect2 {
    rect(-r.max.x, r.min.y, -r.min.x, r.max.y)
}

fn corners(r: &Rect2) -> Vec<V2> {
    orbit_core::kinds::stair::plan::corners(r).to_vec()
}

fn wall(plan: Rect2, low: f64, high: f64) -> Standing {
    Standing {
        plan: corners(&plan),
        low,
        high,
    }
}

fn metric(p: &Profile) -> Heights {
    Heights::new(None, p, UnitSystem::Metric)
}

#[track_caller]
fn near(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-5, "{got} is not {want}");
}

#[track_caller]
fn near_mm(got: f64, want: f64) {
    assert!((got - want).abs() <= 0.00051, "{got} is not {want}");
}

#[track_caller]
fn near_rect(got: &Rect2, want: &Rect2) {
    let d = (got.min - want.min)
        .length()
        .max((got.max - want.max).length());
    assert!(d < 1e-5, "{got:?} is not {want:?}");
}

/// Equal as closed polygons in the same sense, whichever corner comes first.
#[track_caller]
fn near_polygon(got: &[V2], want: &[(f64, f64)]) {
    let n = want.len();
    let fits = |k: usize| {
        (0..n).all(|i| {
            let w = want[i];
            (got[(i + k) % n] - V2::new(w.0, w.1)).length() < 1e-5
        })
    };
    assert!(
        got.len() == n && (0..n).any(fits),
        "{got:?} is not {want:?}"
    );
}

#[track_caller]
fn near_path(run: &RailRun, want: &[(f64, f64)]) {
    assert_eq!(run.path.len(), want.len(), "{run:?}");
    for (p, w) in run.path.iter().zip(want) {
        assert!(
            (p.at - V2::new(w.0, w.1)).length() < 1e-5,
            "{run:?} is not {want:?}"
        );
    }
}

/// Whether the two share more than an edge.
fn overlap(a: &Rect2, b: &Rect2) -> bool {
    let e = 1e-6;
    a.min.x < b.max.x - e && b.min.x < a.max.x - e && a.min.y < b.max.y - e && b.min.y < a.max.y - e
}

fn holds(polygon: &[V2], p: V2) -> bool {
    let mut inside = false;
    for (a, b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            inside = !inside;
        }
    }
    inside
}

/// The plan rectangles a rail covers.
fn strips(run: &RailRun) -> Vec<Rect2> {
    let half = run.width / 2.0;
    let n = run.path.len();
    let last = if run.closed { n } else { n - 1 };
    (0..last)
        .map(|i| {
            let (a, b) = (run.path[i].at, run.path[(i + 1) % n].at);
            let side = (b - a).normalized().unwrap().perp() * half;
            Rect2::from_points([a - side, a + side, b - side, b + side])
        })
        .collect()
}

/// The clear height over the plan point `p` and the elevation `z`, under the floors with their wells cut out.
fn clear_under(floors: &[(Slab, Option<Well>)], p: V2, z: f64) -> f64 {
    floors
        .iter()
        .filter(|(s, w)| s.top > z + TOL && !w.as_ref().is_some_and(|w| holds(&w.outline, p)))
        .map(|(s, _)| s.underside - z)
        .fold(f64::INFINITY, f64::min)
}

/// Checks a layout from its parts, against 7.4, 7.5 and 12.3 and not against the code that made it.
fn verify(l: &StairLayout) {
    let s = &l.solution;
    let (r, g, nu) = (s.riser, s.going, s.nosing);

    // The walking surfaces, and the treads on the pitch line.
    for f in &l.flights {
        assert_eq!(f.treads.len() + 1, f.risers.len());
        assert_eq!(f.risers.len(), f.flight.risers as usize);
        let mut last = s.elevation(f.flight.first).unwrap();
        for (k, riser) in f.risers.iter().enumerate() {
            assert!((riser.s - k as f64 * g).abs() < 1e-9);
            assert_eq!(riser.low, last);
            assert!((riser.high - riser.low - r).abs() <= 2.0 * RES);
            last = riser.high;
            if let Some(b) = &riser.board {
                let above = &f.treads[k];
                assert!(b.s.0 >= above.s.0 - 1e-12 && b.s.1 <= above.s.1 + 1e-12);
                assert!((b.top - (riser.high - l.tread_thickness)).abs() < 1e-12);
                assert!(k + 1 < f.risers.len());
            }
        }
        for (k, t) in f.treads.iter().enumerate() {
            assert_eq!(t.index, f.flight.first + 1 + k as u32);
            assert_eq!(t.top, f.risers[k].high);
            assert!((t.s.0 - (k as f64 * g - nu)).abs() < 1e-9);
            assert!((t.s.1 - (k + 1) as f64 * g).abs() < 1e-9);
            assert!(t.s.1 <= f.flight.run + 1e-9);
            assert!((f.pitch.at(t.s.0) - t.top).abs() <= 4.0 * RES);
            // Its section is convex, counter-clockwise, as wide as the tread and not below the ground.
            assert!(area(&t.section) > 0.0);
            let n = t.section.len();
            for i in 0..n {
                let (a, b, c) = (t.section[i], t.section[(i + 1) % n], t.section[(i + 2) % n]);
                assert!((b - a).cross(c - b) > -1e-12);
                assert!(a.x >= t.s.0 - 1e-12 && a.x <= t.s.1 + 1e-12);
                assert!(a.y >= l.base() - 1e-12 && a.y <= t.top + 1e-12);
            }
        }
        for (a, b) in f.treads.iter().zip(f.treads.iter().skip(1)) {
            // One riser and one going on, and clear of each other where the nosing overhangs.
            assert!((b.top - a.top - r).abs() <= 2.0 * RES);
            assert!((b.s.0 - a.s.0 - g).abs() < 1e-9);
            let under = b.section.iter().filter(|p| p.x < a.s.1 - 1e-9);
            assert!(under.map(|p| p.y).fold(f64::INFINITY, f64::min) >= a.top - 1e-6);
        }
    }

    // Every tread is inside the outline.
    assert!(area(&l.outline) > 0.0);
    for t in l.flights.iter().flat_map(|f| &f.treads) {
        // The outline takes two lines closer than half of `TOL` for one.
        let e = TOL / 2.0 + 1e-9;
        let inner = rect(
            t.rect.min.x + e,
            t.rect.min.y + e,
            t.rect.max.x - e,
            t.rect.max.y - e,
        );
        assert!(corners(&inner).iter().all(|p| holds(&l.outline, *p)));
    }

    // The zones: in walking order, each sharing an edge of the clear width with the next, and none overlapping.
    let flights = l.flights.len();
    assert_eq!(l.zones.len(), 2 + flights + (flights - 1));
    let clear = s.width - 2.0 * SIDE_MARGIN;
    let cells = |z: &Zone| z.cells.clone();
    for (a, b) in l.zones.iter().zip(l.zones.iter().skip(1)) {
        let shared = cells(a).iter().any(|p| {
            cells(b).iter().any(|q| {
                let w = p.rect.max.x.min(q.rect.max.x) - p.rect.min.x.max(q.rect.min.x);
                let h = p.rect.max.y.min(q.rect.max.y) - p.rect.min.y.max(q.rect.min.y);
                (w.abs() < 1e-9 && h >= clear - 1e-9) || (h.abs() < 1e-9 && w >= clear - 1e-9)
            })
        });
        assert!(shared, "{a:?} does not join {b:?}");
    }
    let prisms: Vec<Prism> = l.zones.iter().flat_map(cells).collect();
    for (i, a) in prisms.iter().enumerate() {
        assert_eq!(a.height, l.headroom);
        assert!(prisms[i + 1..].iter().all(|b| !overlap(&a.rect, &b.rect)));
    }

    // Nothing of the stair reaches into a zone.
    let lowest = |z: &Prism, r: &Rect2| {
        let i = rect(
            z.rect.min.x.max(r.min.x),
            z.rect.min.y.max(r.min.y),
            z.rect.max.x.min(r.max.x),
            z.rect.max.y.min(r.max.y),
        );
        corners(&i)
            .iter()
            .map(|p| z.floor(*p))
            .fold(f64::INFINITY, f64::min)
    };
    let treads = l.flights.iter().flat_map(|f| &f.treads);
    let boards = l.flights.iter().flat_map(|f| &f.risers);
    let solids: Vec<(Rect2, f64)> = treads
        .map(|t| (t.rect, t.top))
        .chain(boards.filter_map(|r| r.board.as_ref().map(|b| (b.rect, b.top))))
        .chain(l.landing.iter().map(|l| (l.rect, l.top)))
        .collect();
    for z in &prisms {
        for (r, top) in &solids {
            if overlap(&z.rect, r) {
                assert!(lowest(z, r) >= top - 4.0 * RES, "{z:?} {r:?} {top}");
            }
        }
    }

    // The walking line joins the middle of the first riser to the middle of the arrival edge, on the flights' lines.
    let (a, b) = s.arrival().unwrap();
    assert_eq!(l.walk[0], V2::ZERO);
    assert!((*l.walk.last().unwrap() - (a + b) * 0.5).length() < 1e-9);
    let length: f64 = l.walk.windows(2).map(|w| (w[1] - w[0]).length()).sum();
    let across = match s.shape {
        Shape::Straight => 0.0,
        Shape::L => s.width,
        Shape::U => s.width * 2.0 + s.gap,
    };
    assert!((length - s.run - across).abs() < 1e-9);
    assert!((l.plan_extent().size().x - s.extent().size().x).abs() < 1e-9);
}

/// A well against its zones, by sampling: the part of each zone's plan that the slab would block is open, and the part
/// where the zone passes wholly under the slab is not.
fn verify_well(l: &StairLayout, w: &Well) {
    let sum: f64 = w.parts.iter().map(|p| p.size().x * p.size().y).sum();
    assert!((area(&w.outline) - sum).abs() < 1e-3, "{w:?}");
    for (i, p) in w.parts.iter().enumerate() {
        assert!(w.parts[i + 1..].iter().all(|q| !overlap(p, q)));
    }
    for z in l.zones.iter().flat_map(|z| &z.cells) {
        for i in 0..=40 {
            for j in 0..=4 {
                let t = V2::new(
                    0.001 + 0.998 * f64::from(i) / 40.0,
                    0.001 + 0.998 * f64::from(j) / 4.0,
                );
                let t = if z.dir.x.abs() > 0.5 {
                    V2::new(t.x, t.y)
                } else {
                    V2::new(t.y, t.x)
                };
                let p = V2::new(
                    z.rect.min.x + t.x * z.rect.size().x,
                    z.rect.min.y + t.y * z.rect.size().y,
                );
                let low = z.floor(p);
                let blocked = low < w.slab.top - TOL && low + z.height > w.slab.underside + TOL;
                if blocked {
                    assert!(holds(&w.outline, p), "{p:?} is blocked: {w:?}");
                }
                // And no larger: nothing is open where the zone has yet to reach the slab.
                if low + z.height < w.slab.underside - TOL {
                    assert!(!holds(&w.outline, p), "{p:?} is not blocked: {w:?}");
                }
            }
        }
    }
}

// ---- 7.10 ----

#[test]
fn stair_7_10_case_01_model_a() {
    // 9.6: `stair up from ground to loft at (2m, 3m) facing east`, under the 250 mm `deck`.
    let l = build("irc", &StairSpec::new(0.0, 2.7), &USUAL);
    verify(&l);
    let f = &l.flights[0];
    assert_eq!(f.treads.len(), 14);
    for (i, t) in (1..).zip(&f.treads) {
        let i = f64::from(i);
        near(t.top, 0.18 * i);
        near_rect(&t.rect, &rect(-0.46, 0.27 * (i - 1.0) - NU, 0.46, 0.27 * i));
        near(t.section[0].y, (0.18 * i - 0.05).max(0.0));
    }
    // Boards 20 mm thick in front of the face line, on the tread below and under the nosing of the one above.
    for (i, r) in (1..).zip(&f.risers) {
        let face = 0.27 * f64::from(i - 1);
        near(r.s, face);
        if i == 15 {
            assert_eq!(r.board, None);
            near(r.s, 3.78);
            continue;
        }
        let b = r.board.as_ref().unwrap();
        near_rect(&b.rect, &rect(-0.46, face - 0.020, 0.46, face));
        near(b.top - r.low, 0.13);
    }
    near_polygon(
        &l.outline,
        &[(-0.5, -NU), (0.5, -NU), (0.5, 3.78), (-0.5, 3.78)],
    );
    assert_eq!(l.walk.len(), 2);

    // The zones span 880 mm. The pitch line is at z_p(s) = 0.18 + (s + 25 mm)·2/3.
    let z: Vec<&Prism> = l.zones.iter().map(|z| &z.cells[0]).collect();
    near_rect(&z[0].rect, &rect(-0.44, -1.025, 0.44, -NU));
    near_rect(&z[1].rect, &rect(-0.44, -NU, 0.44, 3.78));
    near_rect(&z[2].rect, &rect(-0.44, 3.78, 0.44, 4.78));
    near(z[1].floor(V2::new(0.3, -NU)), 0.18);
    near(z[1].floor(V2::new(0.0, 1.0)), 0.18 + 1.025 * 2.0 / 3.0);
    near(z[2].floor(V2::ZERO), 2.7);
    near_mm(z[1].floor(V2::new(0.0, 3.78)) + H, 4.749);
    assert_eq!(l.zones[0].kind, ClearanceKind::Approach { top: false });
    assert_eq!(l.zones[1].kind, ClearanceKind::Headroom { flight: 0 });
    assert_eq!(l.zones[2].kind, ClearanceKind::Approach { top: true });

    // The well, in the world: 332 mm beyond the first riser to the arrival edge.
    let deck = slab(2.7, 0.25);
    let w = l.well(&deck).unwrap();
    verify_well(&l, &w);
    assert!(w.arrives);
    let frame = l.frame(Pin::Foot, V2::new(2.0, 3.0), EAST);
    let start = -NU + (2.45 - H - 0.18) * 0.27 / 0.18;
    near_mm(start, 0.332);
    near_mm(3.78 - start, 3.448);
    near_polygon(
        &polygon_to_world(&frame, &w.outline),
        &[
            (2.0 + start, 2.5),
            (5.78, 2.5),
            (5.78, 3.5),
            (2.0 + start, 3.5),
        ],
    );
    // Tread 14 is within the slab's height range, and the well holds it: it stops at the arrival edge.
    let last = &f.treads[13];
    near(2.7 - last.top, 0.18);
    assert!(last.section[0].y < 2.7 && last.top > 2.45);
    let edge = w.outline.iter().map(|p| p.y).fold(0.0, f64::max);
    assert!(last.rect.max.y <= edge + 1e-9);

    // Both rails, 900 mm above the pitch line, and a guard round three sides of the well, 50 mm back.
    let p = profile("irc", Shape::Straight);
    let h = metric(&p);
    assert_eq!((h.rail, h.guard), (0.9, 1.0));
    for (side, x) in [(RailSide::Left, -0.48), (RailSide::Right, 0.48)] {
        let runs = l.stair_rail(side, Mount::Auto, &h, &[]);
        assert_eq!(runs.len(), 1);
        assert_eq!((runs[0].carrier, runs[0].width), (Carrier::Posts, 0.030));
        near_path(&runs[0], &[(x, -NU), (x, 3.78)]);
        near(runs[0].path[0].top, 0.18 + 0.9);
        near(runs[0].path[1].top, 2.7 + NU * 2.0 / 3.0 + 0.9);
        assert!(p.handrail.0 <= 0.9 && 0.9 <= p.handrail.1);
    }
    let g = l.well_guard(&w, &h, &[], &[]);
    assert_eq!(g.runs.len(), 1);
    let low = start - 0.07;
    near_path(
        &g.runs[0],
        &[(-0.57, 3.78), (-0.57, low), (0.57, low), (0.57, 3.78)],
    );
    assert!(g.runs[0].path.iter().all(|p| p.base == w.slab.top));
    near(g.runs[0].path[0].top, 3.7);
    assert_eq!(g.omitted.len(), 1);
    assert_eq!(g.omitted[0].why, OmitReason::Arrival);
    near((g.omitted[0].b - g.omitted[0].a).length(), 1.0);
    let note = g.omitted[0].note(&METRIC_UNITS);
    assert_eq!(
        (note.code, note.severity),
        (codes::N_GUARD_OMIT, Severity::Note)
    );
    assert!(note.message.contains("1.00 m"), "{}", note.message);
}

#[test]
fn stair_7_10_case_03_the_well_is_the_projection_of_the_headroom() {
    let l = build("irc", &StairSpec::new(0.0, 2.7), &USUAL);
    let deck = slab(2.7, 0.25);
    let w = l.well(&deck).unwrap();
    let zone = &l.zones[1].cells[0];
    let top = |s: f64| zone.floor(V2::new(0.0, s)) + H;
    let (a, b) = (w.parts[0].min.y, w.parts[0].max.y);
    // The zone enters the slab exactly at the well's low edge, and leaves it one nosing short of the arrival edge.
    near(top(a), deck.underside);
    near(l.flights[0].pitch.reaches(deck.top), b - NU);
    // 10 mm shorter, the slab is in the zone; 300 mm longer, 200 mm of the hole's height is not the zone's.
    near(top(a + 0.010) - deck.underside, 0.010 * 2.0 / 3.0);
    assert!(top(a + 0.010) > deck.underside + TOL);
    near(deck.underside - top(a - 0.300), 0.200);

    // The same for any thickness: s* = −ν + (z_u − h − R − z_from)·G / R.
    for t in [0.05, 0.2, 0.4, 0.487] {
        let w = l.well(&slab(2.7, t)).unwrap();
        near(w.parts[0].min.y, -NU + (2.7 - t - H - 0.18) * 1.5);
        assert_eq!(w.parts.len(), 1);
        verify_well(&l, &w);
    }
    // Under a slab low enough to reach the approach, the well covers that as well.
    let w = l.well(&slab(2.7, 0.7)).unwrap();
    near_polygon(
        &w.outline,
        &[(-0.5, -1.025), (0.5, -1.025), (0.5, 3.78), (-0.5, 3.78)],
    );
}

#[test]
fn a_floor_is_chosen_by_elevation() {
    let l = build("irc", &StairSpec::new(1.0, 3.7), &USUAL);
    // At the foot, above the arrival, and turned inside out.
    assert_eq!(l.well(&slab(1.0, 0.25)), None);
    assert_eq!(l.well(&slab(3.8, 0.25)), None);
    assert_eq!(l.well(&slab(3.0, -0.1)), None);
    assert!(l.well(&slab(3.7, 0.25)).unwrap().arrives);
    // An intermediate floor loses everything from where the headroom enters it to the arrival edge.
    let w = l.well(&slab(3.2, 0.2)).unwrap();
    assert!(!w.arrives);
    verify_well(&l, &w);
    near(w.parts.last().unwrap().max.y, 3.78);
    // The guard leaves out the end at the arrival edge: the upper floor is 500 mm up there.
    let h = metric(&profile("irc", Shape::Straight));
    let g = l.well_guard(&w, &h, &[], &[]);
    assert_eq!((g.runs.len(), g.omitted.len()), (1, 1));
    assert_eq!(g.omitted[0].why, OmitReason::Stair);
    // Far enough below it the whole edge is guarded.
    let l = build("irc", &StairSpec::new(1.0, 4.6), &USUAL);
    let w = l.well(&slab(3.2, 0.2)).unwrap();
    let g = l.well_guard(&w, &h, &[], &[]);
    assert_eq!((g.runs.len(), g.omitted.len()), (1, 0));
    assert!(g.runs[0].closed);
    assert_eq!(g.runs[0].path.len(), 4);
}

#[test]
fn stair_7_10_case_04_u_fitted() {
    // 9.7: within rect(7ft, 10ft, at: (14ft, 12ft)) facing north, turning left, under a 10 in floor.
    let ft = 0.3048;
    let spec = StairSpec {
        module: UnitSystem::Imperial,
        within: Some(Region {
            width: 7.0 * ft,
            depth: 10.0 * ft,
            room: false,
        }),
        ..shaped(Shape::U, Turn::Left, 9.5 * ft)
    };
    let l = build("irc", &spec, &USUAL);
    verify(&l);
    let s = &l.solution;
    let (w, g, r) = (s.width, s.going, s.riser);
    let run = 7.0 * g;
    near_mm(w, 1.017);
    near_mm(run, 1.876);
    // Flight 2 comes back in the lane on the left, 100 mm away.
    let lane = -(w + 0.1);
    let t9 = &l.flights[1].treads[0];
    assert_eq!(t9.index, 9);
    near_rect(
        &t9.rect,
        &rect(
            lane - w / 2.0 + 0.04,
            run - g,
            lane + w / 2.0 - 0.04,
            run + NU,
        ),
    );
    let landing = l.landing.as_ref().unwrap();
    near(landing.top, 9.5 * ft / 2.0);
    near_rect(&landing.rect, &rect(lane - w / 2.0, run, w / 2.0, run + w));
    near_polygon(
        &l.outline,
        &[
            (-w / 2.0, -NU),
            (w / 2.0, -NU),
            (w / 2.0, run + w),
            (lane - w / 2.0, run + w),
            (lane - w / 2.0, 0.0),
            (lane + w / 2.0, 0.0),
            (lane + w / 2.0, run),
            (-w / 2.0, run),
        ],
    );
    assert_eq!(l.walk.len(), 6);

    // No floor between the flights: the well starts under flight 1 and takes the strip and the whole of flight 2.
    let floor = slab(9.5 * ft, 10.0 * ft / 12.0);
    let well = l.well(&floor).unwrap();
    verify_well(&l, &well);
    let start = -NU + (floor.underside - H - r) * g / r;
    assert!(start > 0.0 && start < run);
    near_polygon(
        &well.outline,
        &[
            (lane - w / 2.0, 0.0),
            (lane + w / 2.0, 0.0),
            (lane + w / 2.0, start),
            (w / 2.0, start),
            (w / 2.0, run + w),
            (lane - w / 2.0, run + w),
        ],
    );
    // Fitted, it lies in the rectangle.
    let fit = s.fit.unwrap();
    let at = V2::new(14.0 * ft, 12.0 * ft) + fit.foot;
    let frame = l.frame(Pin::Foot, at, NORTH);
    let world = polygon_to_world(&frame, &l.outline);
    let b = Rect2::from_points(world);
    near(b.min.x, 14.0 * ft);
    near(b.max.x, 21.0 * ft);
    near(b.max.y, 22.0 * ft);
    near_mm(b.min.y, 12.0 * ft + 0.155 - NU);

    // The landing's three free edges carry a guard on the outer side, and the 100 mm between the flights on the inner.
    let h = Heights::new(None, &profile("irc", Shape::U), UnitSystem::Imperial);
    near(h.guard, 0.9144);
    let outer = l.stair_rail(RailSide::Right, Mount::Auto, &h, &[]);
    assert_eq!(
        outer.iter().map(|r| r.place).collect::<Vec<_>>(),
        [
            RailPlace::Flight(0),
            RailPlace::Landing,
            RailPlace::Flight(1)
        ]
    );
    let (e, o) = (w / 2.0 - 0.02, lane - w / 2.0 + 0.02);
    near_path(&outer[0], &[(e, -NU), (e, run)]);
    let far = run + w - 0.02;
    near_path(&outer[1], &[(e, run), (e, far), (o, far), (o, run + NU)]);
    near_path(&outer[2], &[(o, run + NU), (o, 0.0)]);
    near(outer[1].path[0].top, landing.top + 0.9144);
    assert_eq!(outer[1].path[0].base, landing.top);
    let inner = l.stair_rail(RailSide::Left, Mount::Auto, &h, &[]);
    assert_eq!(inner.len(), 3);
    near_path(
        &inner[1],
        &[(-w / 2.0 + 0.035, run + 0.02), (-w / 2.0 - 0.1, run + 0.02)],
    );
}

#[test]
fn stair_7_10_case_06_l() {
    let right = build("irc", &shaped(Shape::L, Turn::Right, 2.7), &USUAL);
    verify(&right);
    let near_edge = 7.0 * 0.27;
    let landing = right.landing.as_ref().unwrap();
    near_rect(&landing.rect, &rect(-0.5, near_edge, 0.5, near_edge + 1.0));
    assert_eq!(landing.between, None);
    // Riser 9 rises from the landing's right edge; its tread overhangs the landing by the nosing.
    let t = &right.flights[1].treads;
    assert_eq!((t[0].index, t.len()), (9, 6));
    near_rect(
        &t[0].rect,
        &rect(0.5 - NU, near_edge + 0.04, 0.77, near_edge + 0.96),
    );
    near_rect(
        &t[5].rect,
        &rect(1.85 - NU, near_edge + 0.04, 2.12, near_edge + 0.96),
    );
    near_polygon(
        &right.outline,
        &[
            (-0.5, -NU),
            (0.5, -NU),
            (0.5, near_edge),
            (2.12, near_edge),
            (2.12, near_edge + 1.0),
            (-0.5, near_edge + 1.0),
        ],
    );
    // The landing's zone reaches the two edges the flights meet it at, and keeps the margin from the others.
    let z = &right.zones[2];
    assert_eq!(z.kind, ClearanceKind::Landing);
    near_rect(
        &z.cells[0].rect,
        &rect(-0.44, near_edge, 0.44, near_edge + 0.94),
    );
    near_rect(
        &z.cells[1].rect,
        &rect(0.44, near_edge + 0.06, 0.5 - NU, near_edge + 0.94),
    );

    // The well is L-shaped.
    let w = right.well(&slab(2.7, 0.25)).unwrap();
    verify_well(&right, &w);
    let start = -NU + (2.45 - H - 0.18) * 1.5;
    near_polygon(
        &w.outline,
        &[
            (-0.5, start),
            (0.5, start),
            (0.5, near_edge),
            (2.12, near_edge),
            (2.12, near_edge + 1.0),
            (-0.5, near_edge + 1.0),
        ],
    );
    // Its guard: round everything but the arrival edge, inside the corner at the near edge.
    let h = metric(&profile("irc", Shape::L));
    let g = right.well_guard(&w, &h, &[], &[]);
    assert_eq!((g.runs.len(), g.omitted.len()), (1, 1));
    let far = near_edge + 1.07;
    near_path(
        &g.runs[0],
        &[
            (2.12, far),
            (-0.57, far),
            (-0.57, start - 0.07),
            (0.57, start - 0.07),
            (0.57, near_edge - 0.07),
            (2.12, near_edge - 0.07),
        ],
    );
    // The landing's guard is on the left, away from the turn.
    let rails = right.stair_rail(RailSide::Left, Mount::Posts, &h, &[]);
    let far = near_edge + 0.98;
    near_path(
        &rails[1],
        &[(-0.48, near_edge), (-0.48, far), (0.5 - NU, far)],
    );
    near_path(&rails[2], &[(0.5 - NU, far), (2.12, far)]);
    assert_eq!(
        right
            .stair_rail(RailSide::Right, Mount::Posts, &h, &[])
            .len(),
        2
    );
}

/// 7.10 case 6: in a mirrored group the stair that turns right is the stair that turns left.
#[test]
fn stair_7_10_case_06_the_two_hands_are_mirror_images() {
    for shape in [Shape::L, Shape::U] {
        let right = build("irc", &shaped(shape, Turn::Right, 2.7), &USUAL);
        let left = build("irc", &shaped(shape, Turn::Left, 2.7), &USUAL);
        verify(&left);
        for (f, g) in right.flights.iter().zip(&left.flights) {
            for (t, u) in f.treads.iter().zip(&g.treads) {
                near_rect(&mirror(&t.rect), &u.rect);
                assert_eq!((t.top, &t.section), (u.top, &u.section));
            }
        }
        let cells = |l: &StairLayout| -> Vec<Rect2> {
            l.zones
                .iter()
                .flat_map(|z| &z.cells)
                .map(|c| c.rect)
                .collect()
        };
        for (a, b) in cells(&right).iter().zip(&cells(&left)) {
            near_rect(&mirror(a), b);
        }
        // The same through a reflected frame, which is how a group mirrors it.
        let at = V2::new(3.0, 1.0);
        let plain = left.frame(Pin::Foot, at, NORTH);
        let reflected = Frame {
            x: -plain.x,
            ..plain
        };
        assert!(reflected.is_reflection() && !plain.is_reflection());
        let deck = slab(2.7, 0.25);
        let (a, b) = (right.well(&deck).unwrap(), left.well(&deck).unwrap());
        let a = polygon_to_world(&reflected, &a.outline);
        let b = polygon_to_world(&plain, &b.outline);
        assert!(area(&a) > 0.0);
        near_polygon(&a, &b.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>());
        let id = InstId(1);
        for name in left.anchor_names() {
            let a = right.anchor(&name, &reflected, id).unwrap();
            let b = left.anchor(&name, &plain, id).unwrap();
            assert!((a.frame.origin - b.frame.origin).length() < 1e-9, "{name}");
            assert!((a.frame.x - b.frame.x).length() < 1e-12);
            assert!((a.extent - b.extent).length() < 1e-9);
            assert!(!a.frame.is_reflection());
        }
    }
}

#[test]
fn stair_7_10_case_08_model_c_hung() {
    // 9.8: on `tray1`, whose corner is at (−1, −5), at (6.6, 6) facing north, pinned at its top.
    let spec = StairSpec {
        width: Some(1.1),
        ..StairSpec::new(-3.8, 0.0)
    };
    let l = build("none", &spec, &form(Support::Hung, true));
    verify(&l);
    near_mm(l.tread_thickness, 0.081);
    near(l.riser_gap().unwrap(), 0.100);
    assert!(l.flights[0].risers.iter().all(|r| r.board.is_none()));
    // Each tread is as wide as the stair, so a rod at its end stands on it with its outer face in the side plane, which
    // is the plane of the hatch's side.
    let hatch = l.well(&slab(0.0, 0.4)).unwrap();
    assert_eq!(hatch.parts.len(), 1);
    for t in &l.flights[0].treads {
        near(t.rect.min.x, -0.55);
        near(t.rect.max.x, 0.55);
    }
    near(hatch.parts[0].min.x, -0.55);
    near(hatch.parts[0].max.x, 0.55);
    assert!((hatch.parts[0].size().y - 3.63).abs() < 0.005);

    let at = V2::new(-1.0 + 6.6, -5.0 + 6.0);
    let frame = l.frame(Pin::Top, at, NORTH);
    let run = 20.0 * l.solution.going;
    let foot = l.anchor("foot", &frame, InstId(7)).unwrap();
    assert_eq!((foot.class, foot.owner), (AnchorClass::Point, InstId(7)));
    near(foot.frame.origin.x, 5.6);
    near(foot.frame.origin.y, 1.0 - run);
    near(foot.frame.origin.z, -3.8);
    // `plinth … at plunge.foot - (80cm, 1.2m) { size: (1.6m, 1.4m, 90cm) }` carries the whole bottom approach.
    let corner = foot.frame.point(V3::new(-0.8, -1.2, 0.0)).xy();
    let approach = &l.zones[0].cells[0].rect;
    for p in corners(approach) {
        let p = to_world(&frame, p) - corner;
        assert!(p.x >= 0.0 && p.x <= 1.6 && p.y >= 0.0 && p.y <= 1.4);
    }

    // `railing: none` and `well_guard: none` build nothing; asked for, the rail hangs from the rods.
    let h = metric(&profile("none", Shape::Straight));
    for side in RailSide::BOTH {
        assert_eq!(l.stair_rail(side, Railing::None.mount(side), &h, &[]), []);
    }
    let rail = &l.stair_rail(RailSide::Right, Mount::Auto, &h, &[])[0];
    assert_eq!(rail.carrier, Carrier::Rods);
    near(rail.path[0].at.x, 0.55 - 0.035);
}

#[test]
fn stair_7_10_case_09_solid() {
    let spec = StairSpec {
        nosing: 0.0,
        ..StairSpec::new(0.0, 2.7)
    };
    let l = build("irc", &spec, &form(Support::Solid, false));
    verify(&l);
    let f = &l.flights[0];
    // The soffit is 150 mm from the internal corners, measured square to it.
    let soffit = f.soffit.unwrap();
    let k = 2.0 / 3.0;
    let hyp = (1.0_f64 + k * k).sqrt();
    near(soffit.slope, k);
    for i in 0..14 {
        let corner = V2::new(0.27 * f64::from(i), 0.18 * f64::from(i));
        near((corner.y - soffit.at(corner.x)) / hyp, 0.150);
    }
    // Step 1 stands on the slab over its whole depth, and no part of it is below.
    let one = &f.treads[0].section;
    near_polygon(one, &[(0.0, 0.0), (0.27, 0.0), (0.27, 0.18), (0.0, 0.18)]);
    // Step 2 is off it: the soffit leaves the slab 0.4 mm beyond its start, which is less than any edge of a solid.
    near(0.15 * hyp / k, 0.27042);
    near_polygon(
        &f.treads[1].section,
        &[
            (0.27, 0.0),
            (0.54, soffit.at(0.54)),
            (0.54, 0.36),
            (0.27, 0.36),
        ],
    );
    // On a gentler stair it leaves the slab further along: 1 m in six risers of 166.7 mm on 296.7 mm.
    let gentle = build(
        "irc",
        &StairSpec {
            nosing: 0.0,
            ..StairSpec::new(0.0, 1.0)
        },
        &form(Support::Solid, false),
    );
    verify(&gentle);
    let (r, g): (f64, f64) = (1.0 / 6.0, 0.63 - 1.0 / 3.0);
    let leaves = 0.15 * (1.0 + (g / r) * (g / r)).sqrt();
    let section = &gentle.flights[0].treads[1].section;
    assert_eq!(section.len(), 5);
    near(section[1].x, leaves);
    near(section[1].y, 0.0);
    assert!(f.treads.iter().all(|t| t.rect.size().x == 1.0));
    assert!(f.risers.iter().all(|r| r.board.is_none()));
    assert_eq!(l.riser_gap(), None);
    // Its landing meets the soffit of the flight that arrives on it.
    let u = build(
        "irc",
        &StairSpec {
            nosing: 0.0,
            ..shaped(Shape::U, Turn::Left, 2.7)
        },
        &form(Support::Solid, false),
    );
    verify(&u);
    let under = u.landing.as_ref().unwrap().underside;
    let last = u.flights[0].treads.last().unwrap();
    near(last.section[1].y, under);

    let p = profile("irc", Shape::Straight);
    let s = solve(&StairSpec::new(0.0, 2.7), &p).unwrap().solution;
    let d = layout(&s, &form(Support::Solid, false), &p).unwrap_err();
    assert_eq!(d.code, codes::E_RANGE);
    assert!(d.message.contains("nosing"), "{}", d.message);
}

#[test]
fn stair_7_10_case_10_beside_a_wall() {
    // `stair … against w.inside { side: right }`: the right side lies on the face of a wall 200 mm thick.
    let l = build("irc", &StairSpec::new(0.0, 2.7), &USUAL);
    let h = metric(&profile("irc", Shape::Straight));
    let beside = wall(rect(0.5, -2.0, 0.7, 6.0), 0.0, 5.4);
    let walls = [beside.clone()];
    let right = l.stair_rail(RailSide::Right, Mount::Auto, &h, &walls);
    assert_eq!(right.len(), 1);
    assert_eq!((right[0].carrier, right[0].width), (Carrier::Wall, 0.040));
    // 10 to 50 mm from the side, and so clear of the wall.
    near_path(&right[0], &[(0.47, -NU), (0.47, 3.78)]);
    assert!(!overlap(&strips(&right[0])[0], &rect(0.5, -2.0, 0.7, 6.0)));
    let left = l.stair_rail(RailSide::Left, Mount::Auto, &h, &walls);
    assert_eq!(left[0].carrier, Carrier::Posts);
    // The well's guard leaves out that side, and its low end stops 100 mm short of the wall.
    let w = l.well(&slab(2.7, 0.25)).unwrap();
    let start = w.parts[0].min.y;
    let g = l.well_guard(&w, &h, &walls, &[]);
    assert_eq!(g.runs.len(), 1);
    near_path(
        &g.runs[0],
        &[
            (-0.57, 3.78),
            (-0.57, start - 0.07),
            (0.4 - TOL, start - 0.07),
        ],
    );
    let why: Vec<OmitReason> = g.omitted.iter().map(|o| o.why).collect();
    assert_eq!(
        why,
        [OmitReason::Wall, OmitReason::Wall, OmitReason::Arrival]
    );
    near((g.omitted[1].b - g.omitted[1].a).length(), 3.78 - start);

    // `mount: auto` wants the wall within 100 mm, beside 80% of the flight, and as high as the rail.
    let carrier = |w: Standing| l.stair_rail(RailSide::Right, Mount::Auto, &h, &[w])[0].carrier;
    let at = |x: f64, from: f64, high: f64| wall(rect(x, from, x + 0.2, 6.0), 0.0, high);
    assert_eq!(carrier(at(0.6, -2.0, 5.4)), Carrier::Wall);
    assert_eq!(carrier(at(0.602, -2.0, 5.4)), Carrier::Posts);
    // The 100 mm are across the flight, and the 80% is along it: the wall counts for its own length and no more,
    // whether it touches the side or stands 100 mm off.
    let fifth = 0.2 * 3.78;
    for x in [0.5, 0.55, 0.6] {
        assert_eq!(carrier(at(x, fifth - 0.001, 5.4)), Carrier::Wall);
        assert_eq!(carrier(at(x, fifth + 0.001, 5.4)), Carrier::Posts);
    }
    assert_eq!(carrier(at(0.5, -2.0, 2.7)), Carrier::Posts);
    // Two pieces of wall count together: 700 mm between them leave 81.5% of the flight, and 800 mm leave 78.8%.
    for (gap, carrier) in [(0.7, Carrier::Wall), (0.8, Carrier::Posts)] {
        let pieces = [
            wall(rect(0.5, -1.0, 0.7, 1.0), 0.0, 5.4),
            wall(rect(0.5, 1.0 + gap, 0.7, 6.0), 0.0, 5.4),
        ];
        let r = l.stair_rail(RailSide::Right, Mount::Auto, &h, &pieces);
        assert_eq!(r[0].carrier, carrier);
    }
    // `railing: both` and `right` are posts whatever stands there, and `left` leaves the right without.
    for (railing, posts) in [
        (Railing::Both, true),
        (Railing::Right, true),
        (Railing::Left, false),
    ] {
        let mount = railing.mount(RailSide::Right);
        let r = l.stair_rail(RailSide::Right, mount, &h, &walls);
        assert_eq!(
            r.first().map(|r| r.carrier),
            posts.then_some(Carrier::Posts)
        );
    }
    // Any wall that rises above the floor stands where the guard would, however low it is: Model A's shell ends 0.9 m
    // up, under the guard's 1.0 m. Whether it is high enough is for `floor.guard`.
    for above in [0.05, 0.5, 0.9, 0.99, 1.0, 2.5] {
        let low = Standing {
            high: 2.7 + above,
            ..beside.clone()
        };
        let same = l.well_guard(&w, &h, &[low], &[]);
        assert_eq!(same, g, "{above} m above the floor");
    }
    // One that ends at the floor or under it does not guard it, and one over the guard is not in its way.
    for (low, high) in [(0.0, 2.45), (0.0, 2.7), (3.7, 5.4)] {
        let elsewhere = Standing {
            low,
            high,
            ..beside.clone()
        };
        let g = l.well_guard(&w, &h, &[elsewhere], &[]);
        assert_eq!((g.runs[0].path.len(), g.omitted.len()), (4, 1));
    }
}

#[test]
fn stair_7_10_case_11_top_pin() {
    let at = V2::new(5.0, 2.0);
    let c = 0.5_f64.sqrt();
    for facing in [NORTH, EAST, V2::new(-c, c)] {
        for shape in Shape::ALL {
            let mut edges = Vec::new();
            for rise in [2.7, 3.0] {
                let l = build("irc", &shaped(shape, Turn::Left, rise), &USUAL);
                let frame = l.frame(Pin::Top, at, facing);
                near(frame.origin.z, 0.0);
                let a = l.anchor("arrival", &frame, InstId(1)).unwrap();
                assert_eq!(a.class, AnchorClass::Edge);
                near(a.extent.x, 1.0);
                // Its middle is where the author put it, at the upper level.
                let middle = a.frame.point(V3::new(0.5, 0.0, 0.0));
                near(middle.x, 5.0);
                near(middle.y, 2.0);
                near(middle.z, rise);
                edges.push(a.frame.x);
                // Pinned at its foot, the foot is.
                let f = l.frame(Pin::Foot, at, facing);
                let foot = l.anchor("foot", &f, InstId(1)).unwrap().frame;
                assert!((foot.origin - at.with_z(0.0)).length() < 1e-12);
                assert!((foot.y - facing.with_z(0.0)).length() < 1e-12);
            }
            assert!((edges[0] - edges[1]).length() < 1e-12);
        }
    }
    let l = build("irc", &StairSpec::new(0.0, 3.0), &USUAL);
    assert_eq!(l.flights[0].risers.len(), 17);
}

#[test]
fn stair_7_10_case_12_stacked_u() {
    // Model C's tower: a shaft of 2.1 m by 4.3 m through three levels, with walls round it.
    let floor = |from: f64, to: f64| StairSpec {
        from,
        to,
        within: Some(Region {
            width: 2.1,
            depth: 4.3,
            room: true,
        }),
        ..shaped(Shape::U, Turn::Left, 0.0)
    };
    let lower = build("irc", &floor(0.0, 3.1), &USUAL);
    let upper = build("irc", &floor(3.1, 5.9), &USUAL);
    let place = |l: &StairLayout| l.frame(Pin::Foot, l.solution.fit.unwrap().foot, NORTH);
    let (a, b) = (place(&lower), place(&upper));
    let shaft = |r: Rect2| wall(r, 0.0, 8.0);
    let walls: Vec<Standing> = [
        rect(-0.3, -0.3, 0.0, 4.6),
        rect(2.1, -0.3, 2.4, 4.6),
        rect(0.0, 4.3, 2.1, 4.6),
        rect(0.0, -0.3, 2.1, 0.0),
    ]
    .into_iter()
    .map(shaft)
    .collect();
    let seen = |f: &Frame, all: Vec<Standing>| -> Vec<Standing> {
        all.into_iter().map(|s| s.into_own(f)).collect()
    };
    let of_upper: Vec<Standing> = upper
        .standing()
        .into_iter()
        .map(|s| s.into_world(&b))
        .collect();

    // Both wells, each from its own zones.
    let s = &lower.solution;
    let w = lower.well(&slab(3.1, 0.25)).unwrap();
    verify_well(&lower, &w);
    let top = upper.well(&slab(5.9, 0.25)).unwrap();
    verify_well(&upper, &top);

    let h = metric(&profile("irc", Shape::U));
    let g = lower.well_guard(
        &w,
        &h,
        &seen(&a, walls.clone()),
        &seen(&a, of_upper.clone()),
    );
    // What is left is the well's edge beside the lower arrival, from that edge to the corner under the upper flight.
    let start = -NU + (2.85 - H - s.riser) * s.going / s.riser;
    assert_eq!(g.runs.len(), 1, "{:?}", g.runs);
    near_path(&g.runs[0], &[(-0.53, s.going), (-0.53, start)]);
    let across: Vec<&Omission> = g
        .omitted
        .iter()
        .filter(|o| (o.a.y - start).abs() < 1e-6 && (o.b.y - start).abs() < 1e-6)
        .collect();
    assert!(across.iter().any(|o| o.why == OmitReason::Stair));
    // Without the upper stair the guard goes on round the corner.
    let alone = lower.well_guard(&w, &h, &seen(&a, walls.clone()), &[]);
    assert!(alone.runs[0].path.len() == 3, "{:?}", alone.runs);

    // The guard is clear of every tread, landing and approach of the upper stair, and of the rails of both.
    let half = g.runs[0].width / 2.0;
    let line = Rect2::from_points(g.runs[0].path.iter().map(|p| to_world(&a, p.at)));
    let line = rect(line.min.x - half, line.min.y, line.max.x + half, line.max.y);
    for s in &of_upper {
        assert!(!overlap(&line, &Rect2::from_points(s.plan.clone())));
    }
    for (l, f) in [(&lower, &a), (&upper, &b)] {
        for side in RailSide::BOTH {
            for r in l.stair_rail(side, Mount::Auto, &h, &seen(f, walls.clone())) {
                for s in strips(&r) {
                    let s = Rect2::from_points(corners(&s).iter().map(|p| to_world(f, *p)));
                    assert!(!overlap(&line, &s), "{r:?}");
                }
                // Along the walls of the shaft the outer rail is a handrail, and the landing has no guard of its own.
                if side == RailSide::Right {
                    assert_eq!(r.carrier, Carrier::Wall);
                }
            }
        }
    }
}

#[test]
fn stair_7_10_case_13_width() {
    // The clear width is the overall width less both margins, and the landing depth at least the profile's.
    for (rules, width, approach) in [
        ("irc", Some(0.9), 0.9144),
        ("irc", Some(0.9144), 0.9144),
        ("irc", None, 1.0),
        ("ibc", None, 1.1176),
        ("ibc", Some(1.5), 1.5),
    ] {
        let l = build(
            rules,
            &StairSpec {
                width,
                ..StairSpec::new(0.0, 2.7)
            },
            &USUAL,
        );
        verify(&l);
        let w = l.solution.width;
        for z in &l.zones {
            near(z.cells[0].rect.size().x, w - 0.12);
        }
        near(l.zones[0].cells[0].rect.size().y, approach);
        near(l.zones[2].cells[0].rect.size().y, approach);
        // Between the stringers.
        near(l.flights[0].treads[0].rect.size().x, w - 0.08);
        // R1 measures the stair over the stringers.
        near(l.plan_extent().size().x, w);
    }
    let ibc = Heights::new(None, &profile("ibc", Shape::L), UnitSystem::Metric);
    near(ibc.guard, 42.0 * 0.0254);
    let stated = Heights::new(Some(0.95), &profile("ibc", Shape::L), UnitSystem::Metric);
    assert_eq!((stated.rail, stated.guard), (0.95, 0.95));
}

#[test]
fn stair_7_10_case_16_open_risers() {
    let spec = StairSpec::new(0.0, 2.7);
    let open = form(Support::Stringers, true);
    let l = build("irc", &spec, &open);
    near(l.tread_thickness, 0.080);
    near(l.riser_gap().unwrap(), 0.100);
    assert!(l.flights[0].risers.iter().all(|r| r.board.is_none()));
    let thin = Form {
        tread_thickness: Some(0.05),
        ..open
    };
    near(build("irc", &spec, &thin).riser_gap().unwrap(), 0.130);
    assert_eq!(build("irc", &spec, &USUAL).riser_gap(), None);
    // The opening under the last tread before a landing is no larger.
    let u = build("irc", &shaped(Shape::U, Turn::Right, 2.7), &open);
    let landing = u.landing.as_ref().unwrap();
    let below = u.flights[0].treads.last().unwrap().top;
    near(landing.underside - below, 0.100);
    // With closed risers the landing's edge is the riser.
    let u = build("irc", &shaped(Shape::U, Turn::Right, 2.7), &USUAL);
    let landing = u.landing.as_ref().unwrap();
    near(landing.underside, u.flights[0].treads.last().unwrap().top);

    let p = profile("irc", Shape::Straight);
    let s = solve(&spec, &p).unwrap().solution;
    for t in [0.0, 0.0001, 0.19, f64::NAN] {
        let form = Form {
            tread_thickness: Some(t),
            ..open
        };
        let d = layout(&s, &form, &p).unwrap_err();
        assert_eq!((d.code, d.severity), (codes::E_RANGE, Severity::Error));
        assert!(d.message.contains("tread_thickness"));
    }
}

/// 7.10 case 17, for the paths: each support with each railing keeps to its place in the side margin.
#[test]
fn stair_7_10_case_17_railing_and_structure() {
    // (support, from the side to the rail's outer and inner faces)
    let table = [
        (Support::Stringers, (0.005, 0.035), (0.010, 0.050)),
        (Support::Solid, (0.015, 0.045), (0.010, 0.050)),
        (Support::Hung, (0.020, 0.050), (0.016, 0.056)),
    ];
    for (support, posts, on_wall) in table {
        for shape in Shape::ALL {
            for turn in [Turn::Left, Turn::Right] {
                let spec = StairSpec {
                    nosing: if support == Support::Solid { 0.0 } else { NU },
                    ..shaped(shape, turn, 2.7)
                };
                let l = build("irc", &spec, &form(support, false));
                verify(&l);
                let h = metric(&profile("irc", shape));
                for mount in [Mount::Auto, Mount::Posts, Mount::Wall] {
                    let (outer, inner) = if mount == Mount::Wall { on_wall } else { posts };
                    for side in RailSide::BOTH {
                        for r in l.stair_rail(side, mount, &h, &[]) {
                            if let RailPlace::Flight(i) = r.place {
                                let f = &l.flights[i as usize].flight;
                                let off = (r.path[0].at - f.origin).cross(f.dir).abs();
                                near(0.5 - off - r.width / 2.0, outer);
                                near(0.5 - off + r.width / 2.0, inner);
                            }
                        }
                    }
                    rails_are_clear(&l, mount, &h, &[]);
                }
                assert_eq!(l.stair_rail(RailSide::Left, Mount::None, &h, &[]), []);
            }
        }
    }
}

/// Every rail of the stair is out of its zones, and no two overlap.
fn rails_are_clear(l: &StairLayout, mount: Mount, h: &Heights, walls: &[Standing]) {
    let mut all: Vec<Rect2> = Vec::new();
    for side in RailSide::BOTH {
        for r in l.stair_rail(side, mount, h, walls) {
            let mine = strips(&r);
            for s in &mine {
                for z in l.zones.iter().flat_map(|z| &z.cells) {
                    assert!(!overlap(s, &z.rect), "{r:?} is in {z:?}");
                }
                assert!(all.iter().all(|o| !overlap(o, s)), "{r:?}");
            }
            all.extend(mine);
            for p in &r.path {
                let height = if r.place == RailPlace::Landing {
                    h.guard
                } else {
                    h.rail
                };
                assert!((p.top - p.base - height).abs() < 1e-12);
            }
        }
    }
}

#[test]
fn stair_7_10_case_19_u_fitted_to_a_room() {
    let spec = StairSpec {
        within: Some(Region {
            width: 2.1,
            depth: 4.3,
            room: true,
        }),
        ..shaped(Shape::U, Turn::Right, 3.1)
    };
    let l = build("irc", &spec, &USUAL);
    verify(&l);
    // Everything that must be clear is inside the room.
    let foot = l.solution.fit.unwrap().foot;
    for z in l.zones.iter().flat_map(|z| &z.cells) {
        let (a, b) = (z.rect.min + foot, z.rect.max + foot);
        assert!(a.x >= -TOL && a.y >= -TOL && b.x <= 2.1 + TOL && b.y <= 4.3 + TOL);
    }
    near_mm(foot.y - NU - 1.0, 0.178 - NU);
}

// ---- 7.4 to 7.7, beyond the cases ----

#[test]
fn a_tread_without_a_nosing_has_its_board_under_it() {
    let spec = StairSpec {
        nosing: 0.0,
        ..StairSpec::new(0.0, 2.7)
    };
    let l = build("irc", &spec, &USUAL);
    verify(&l);
    // In front of the face line it would stand in the bottom approach.
    let b = l.flights[0].risers[0].board.as_ref().unwrap();
    near(b.s.0, 0.0);
    near(b.s.1, 0.020);
}

#[test]
fn the_nosing_may_be_as_deep_as_50_mm() {
    for shape in Shape::ALL {
        let spec = StairSpec {
            nosing: MAX_NOSING,
            ..shaped(shape, Turn::Left, 2.7)
        };
        verify(&build("irc", &spec, &USUAL));
    }
}

#[test]
fn a_landing_guard_leaves_out_the_edges_at_walls() {
    let l = build("irc", &shaped(Shape::U, Turn::Right, 2.7), &USUAL);
    let h = metric(&profile("irc", Shape::U));
    let near_edge = 7.0 * 0.27;
    let far = near_edge + 1.0;
    // The landing lies along a wall: its two sides are guarded, up to the wall.
    let behind = wall(rect(-3.0, far, 5.0, far + 0.2), 0.0, 5.4);
    let r = l.stair_rail(
        RailSide::Left,
        Mount::Auto,
        &h,
        std::slice::from_ref(&behind),
    );
    let places: Vec<RailPlace> = r.iter().map(|r| r.place).collect();
    assert_eq!(
        places,
        [
            RailPlace::Flight(0),
            RailPlace::Landing,
            RailPlace::Landing,
            RailPlace::Flight(1)
        ]
    );
    near_path(&r[1], &[(-0.48, near_edge), (-0.48, far - 0.1 - TOL)]);
    near_path(&r[2], &[(1.58, far - 0.1 - TOL), (1.58, near_edge + NU)]);
    // One that ends below the landing's guard does not count.
    let low = Standing {
        high: l.landing.as_ref().unwrap().top + 0.5,
        ..behind
    };
    let r = l.stair_rail(RailSide::Left, Mount::Auto, &h, &[low]);
    assert_eq!(r.len(), 3);
    // Flights that touch have nothing between them to guard.
    let spec = StairSpec {
        gap: 0.0,
        ..shaped(Shape::U, Turn::Right, 2.7)
    };
    let l = build("irc", &spec, &USUAL);
    verify(&l);
    assert_eq!(l.landing.as_ref().unwrap().between, None);
    assert_eq!(l.stair_rail(RailSide::Right, Mount::Auto, &h, &[]).len(), 2);
}

/// 7.7: "that includes the stretch of a U landing's near edge between its two flights, however short".
#[test]
fn the_guard_between_the_flights_is_there_however_short() {
    let h = metric(&profile("irc", Shape::U));
    for support in Support::ALL {
        for gap in [0.0005, 0.005, 0.029, 0.030, 0.031, 0.1, 0.3] {
            let spec = StairSpec {
                gap,
                nosing: if support == Support::Solid { 0.0 } else { NU },
                ..shaped(Shape::U, Turn::Right, 2.7)
            };
            let l = build("irc", &spec, &form(support, false));
            let runs = l.stair_rail(RailSide::Right, Mount::Auto, &h, &[]);
            let guard: Vec<&RailRun> = runs
                .iter()
                .filter(|r| r.place == RailPlace::Landing)
                .collect();
            assert_eq!(guard.len(), 1, "{support:?} {gap}");
            // From behind the rail of flight 1, so that it holds a post, to the side of flight 2.
            let s = strips(guard[0])[0];
            assert!(s.size().x >= RAIL_WIDTH && s.min.x < 0.5);
            near(s.max.x, 0.5 + gap);
            near(guard[0].path[0].top, l.landing.as_ref().unwrap().top + 1.0);
            for mount in [Mount::Auto, Mount::Wall] {
                rails_are_clear(&l, mount, &h, &[]);
            }
            // A wall between the flights as high as the guard takes its place.
            let spine = wall(rect(0.5, 0.0, 0.5 + gap, 7.0 * 0.27), 0.0, 5.4);
            let r = l.stair_rail(RailSide::Right, Mount::Auto, &h, &[spine]);
            assert_eq!(r.len(), 2);
        }
    }
}

/// 7.7: the guard omits "the arrival edge, any segment within 100 mm of a wall face, and any segment where another
/// stair's flight, landing or approach stands", and nothing for this stair's own approach. Where the two flights of a U
/// are close it stands nearer to the edge, in the side margin of the approach.
#[test]
fn the_guard_stands_beside_the_stairs_own_top_approach() {
    let h = metric(&profile("irc", Shape::U));
    for turn in [Turn::Left, Turn::Right] {
        for after in [None, Some(10), Some(12)] {
            // (gap, from the edge to the centre line of the guard)
            for (gap, off) in [
                (0.0, 0.035),
                (0.010, 0.045),
                (0.030, 0.065),
                (0.035, 0.070),
                (0.100, 0.070),
            ] {
                let spec = StairSpec {
                    gap,
                    landing_after: after,
                    ..shaped(Shape::U, turn, 2.7)
                };
                let l = build("irc", &spec, &USUAL);
                let w = l.well(&slab(2.7, 0.4)).unwrap();
                let g = l.well_guard(&w, &h, &[], &[]);
                let why = |o: &Omission| o.why == OmitReason::Arrival || o.why == OmitReason::Short;
                assert!(g.omitted.iter().all(why), "{:?}", g.omitted);
                // The whole of flight 1's side of the well, up to the arrival edge, is guarded.
                let arrival = l.solution.arrival().unwrap().0.y;
                let start = w.outline.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
                let beside = |s: &Rect2| {
                    let x = s.center().x * turn.sign();
                    (x - 0.5 - off).abs() < 1e-5 && s.max.y >= arrival - 1e-5
                };
                let guards: Vec<Rect2> = g.runs.iter().flat_map(strips).collect();
                let mine = guards.iter().find(|s| beside(s));
                assert!(start < arrival - 0.05, "{start} {arrival}");
                assert!(
                    mine.is_some_and(|s| s.min.y <= start),
                    "{gap} {after:?} {guards:?}"
                );
                // It is clear of the approach, the opening and the stair's own rails.
                let approach = &l.zones.last().unwrap().cells[0].rect;
                // A rail counts where its top is above the floor: lower down the guard passes over it.
                let rails = RailSide::BOTH.map(|s| l.stair_rail(s, Mount::Auto, &h, &[]));
                let above = |r: &RailRun, s: &Rect2| {
                    let (p, q) = (r.path[0], r.path[r.path.len() - 1]);
                    let top = |y: f64| p.top + (y - p.at.y) / (q.at.y - p.at.y) * (q.top - p.top);
                    r.place == RailPlace::Landing || top(s.min.y).max(top(s.max.y)) > 2.7
                };
                let meets =
                    |s: &Rect2, r: &RailRun| strips(r).iter().any(|o| overlap(s, o)) && above(r, s);
                for s in &guards {
                    assert!(!overlap(s, approach), "{gap} {after:?}");
                    assert!(w.parts.iter().all(|p| !overlap(s, p)));
                    assert!(
                        !rails.iter().flatten().any(|r| meets(s, r)),
                        "{gap} {after:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_u_whose_second_flight_is_short_keeps_no_tongue() {
    // Twelve risers and three: the arrival edge is far up beside flight 1, whose well starts lower down.
    let spec = StairSpec {
        landing_after: Some(12),
        ..shaped(Shape::U, Turn::Right, 2.7)
    };
    let l = build("irc", &spec, &USUAL);
    verify(&l);
    let w = l.well(&slab(2.7, 0.25)).unwrap();
    verify_well(&l, &w);
    let (near_edge, arrival) = (11.0 * 0.27, 9.0 * 0.27);
    let start = -NU + (2.45 - H - 0.18) * 1.5;
    near_polygon(
        &w.outline,
        &[
            (-0.5, start),
            (0.5, start),
            (0.5, arrival),
            (1.6, arrival),
            (1.6, near_edge + 1.0),
            (-0.5, near_edge + 1.0),
        ],
    );
    // The arrival edge and the end of the strip are one edge of the well. Beside the guard of flight 1's side, which runs
    // up to it in the middle of the strip, there is no room for another post.
    let h = metric(&profile("irc", Shape::U));
    let g = l.well_guard(&w, &h, &[], &[]);
    let o: Vec<OmitReason> = g.omitted.iter().map(|o| o.why).collect();
    assert_eq!(o, [OmitReason::Short, OmitReason::Arrival]);
    near(g.omitted[0].a.x, 0.5);
    near(g.omitted[1].a.x, 0.6);
    near(g.omitted[1].b.x, 1.6);
    assert_eq!(g.runs.len(), 1);
    let far = near_edge + 1.07;
    near_path(
        &g.runs[0],
        &[
            (1.67, arrival),
            (1.67, far),
            (-0.57, far),
            (-0.57, start - 0.07),
            (0.57, start - 0.07),
            (0.57, arrival),
        ],
    );
}

#[test]
fn the_anchors_of_7_9() {
    let l = build("irc", &shaped(Shape::L, Turn::Right, 2.7), &USUAL);
    // Facing east from (2, 3): own +y is east and own +x south.
    let frame = l.frame(Pin::Foot, V2::new(2.0, 3.0), EAST);
    let names: Vec<String> = l.anchor_names().iter().map(|n| n.to_string()).collect();
    assert_eq!(names.len(), 3 + 7 + 6);
    assert_eq!(&names[..4], ["foot", "arrival", "landing", "tread[1]"]);
    // The landing is step 8, and riser 15 is the upper floor.
    assert!(!names.contains(&"tread[8]".to_string()));
    let id = InstId(3);
    for name in [
        "tread[8]",
        "tread[15]",
        "tread[0]",
        "tread[",
        "tread[x]",
        "top",
    ] {
        assert!(l.anchor(name, &frame, id).is_none(), "{name}");
    }
    for name in &names {
        let a = l.anchor(name, &frame, id).unwrap();
        assert_eq!(&*a.name, name.as_str());
        assert!(!a.frame.is_reflection());
    }
    let near3 = |p: V3, x: f64, y: f64, z: f64| {
        assert!((p - V3::new(x, y, z)).length() < 1e-5, "{p:?}");
    };
    let foot = l.anchor("foot", &frame, id).unwrap();
    near3(foot.frame.origin, 2.0, 3.0, 0.0);
    // The first tread, nosing at the bottom.
    let t = l.anchor("tread[1]", &frame, id).unwrap();
    assert_eq!(t.class, AnchorClass::Face);
    near3(t.frame.origin, 2.0 - NU, 3.46, 0.18);
    near3(t.frame.y, 1.0, 0.0, 0.0);
    near3(t.frame.z, 0.0, 0.0, 1.0);
    near(t.extent.x, 0.92);
    near(t.extent.y, 0.295);
    // Flight 2 goes south.
    let t = l.anchor("tread[9]", &frame, id).unwrap();
    near3(t.frame.y, 0.0, -1.0, 0.0);
    let landing = l.anchor("landing", &frame, id).unwrap();
    near3(landing.frame.origin, 2.0 + 1.89, 3.5, 1.44);
    near(landing.extent.x, 1.0);
    // The arrival edge, seen from the stair: 1 m wide, its left end first.
    let a = l.anchor("arrival", &frame, id).unwrap();
    near3(a.frame.origin, 2.0 + 1.89 + 1.0, 3.0 - 2.12, 2.7);
    near3(a.frame.x, -1.0, 0.0, 0.0);
    near3(a.frame.z, 0.0, 1.0, 0.0);
    assert_eq!(a.extent, V2::new(1.0, 0.0));
}

#[test]
fn walls_are_read_from_their_plan_members() {
    let strip = corners(&rect(4.0, 0.0, 4.2, 5.0));
    let seg = |top| MemberSeg {
        label: None,
        a: V2::new(4.0, 0.0),
        b: V2::new(4.0, 5.0),
        left: 0.0,
        right: 0.2,
        top,
        strip: strip.clone(),
    };
    let member = PlanMember {
        inst: InstId(9),
        role: PlanRole::Encloses,
        level: None,
        base: 0.5,
        top: None,
        segs: vec![seg(None), seg(Some(3.0))],
        mass: vec![strip.clone()],
    };
    // The tops that 4.5 finds, the segment's and the mass's, stand in for those that are not stated.
    let resolved = |seg| if seg == Some(0) { 2.7 } else { 2.45 };
    let s = Standing::of_member(&member, resolved);
    let highs = |s: &[Standing]| -> Vec<f64> { s.iter().map(|s| s.high).collect() };
    assert_eq!(highs(&s), [2.7, 3.0, 2.45]);
    let stated = PlanMember {
        top: Some(5.4),
        ..member.clone()
    };
    assert_eq!(
        highs(&Standing::of_member(&stated, resolved)),
        [5.4, 3.0, 5.4]
    );
    assert!(s.iter().all(|s| s.low == 0.5 && s.plan == strip));
    // Into the frame of a stair and back.
    let l = build("irc", &StairSpec::new(0.0, 2.7), &USUAL);
    let frame = l.frame(Pin::Foot, V2::new(1.0, 2.0), EAST);
    let own = s[1].clone().into_own(&frame);
    assert_eq!(own.plan, polygon_to_own(&frame, &strip));
    assert_eq!(own.into_world(&frame).plan, strip);
}

// ---- Properties (14) ----

#[derive(Clone, Debug)]
struct Any {
    rules: &'static str,
    spec: StairSpec,
    form: Form,
    deck: f64,
    between: (f64, f64),
    walls: Vec<(f64, f64, f64, f64)>,
    /// how far the walls rise above the upper floor
    above: f64,
}

fn any_stair() -> impl Strategy<Value = Any> {
    let spec = (
        (-5.0f64..5.0, 0.42f64..3.6),
        (0usize..3, any::<bool>(), 0usize..3),
        proptest::option::weighted(0.5, 0.3f64..2.0),
        (0.0f64..0.4, 0.0f64..=0.05),
        proptest::option::weighted(0.3, 2u32..14),
        proptest::option::weighted(0.3, 0.2f64..0.36),
        proptest::option::weighted(0.3, (1.0f64..4.0, 2.0f64..7.0, any::<bool>())),
    );
    let walls =
        proptest::collection::vec((-3.0f64..3.0, -2.0f64..6.0, 0.1f64..3.0, 0.1f64..3.0), 0..4);
    let rest = (
        (0usize..3, any::<bool>()),
        0.05f64..0.6,
        (0.05f64..0.95, 0.05f64..0.4),
        walls,
        prop_oneof![Just(2.5), -0.5f64..1.2],
    );
    (spec, rest).prop_map(
        |(
            ((from, rise), (shape, left, rules), width, (gap, nosing), after, going, within),
            ((support, open), deck, between, walls, above),
        )| {
            let support = Support::ALL[support];
            Any {
                rules: ["irc", "ibc", "none"][rules],
                spec: StairSpec {
                    width,
                    gap,
                    nosing: if support == Support::Solid {
                        0.0
                    } else {
                        nosing
                    },
                    landing_after: after,
                    going,
                    within: within.map(|(width, depth, room)| Region { width, depth, room }),
                    from,
                    to: from + rise,
                    ..shaped(
                        Shape::ALL[shape],
                        if left { Turn::Left } else { Turn::Right },
                        0.0,
                    )
                },
                form: form(support, open),
                deck,
                between,
                walls,
                above,
            }
        },
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1500))]

    /// Treads inside the outline, one riser and one going from each to the next, zones that tile the walking line and
    /// that nothing of the stair is in; and with the wells cut, the profile's headroom everywhere over the pitch line.
    #[test]
    fn any_legal_stair_is_laid_out_and_has_its_headroom(any in any_stair()) {
        let p = profile(any.rules, any.spec.shape);
        let Ok(solved) = solve(&any.spec, &p) else { return Ok(()) };
        let l = layout(&solved.solution, &any.form, &p).unwrap();
        verify(&l);
        let (z0, z1) = (l.base(), l.arrival_level());
        // The floor it arrives on, and one that it passes.
        let floors: Vec<(Slab, Option<Well>)> = [
            slab(z1, any.deck),
            slab(z0 + any.between.0 * (z1 - z0), any.between.1),
        ]
        .into_iter()
        .map(|s| (s, l.well(&s)))
        .collect();
        for (_, w) in &floors {
            verify_well(&l, w.as_ref().unwrap());
        }
        prop_assert!(floors[0].1.as_ref().unwrap().arrives);

        let c = l.solution.clear_width / 2.0 - 1e-4;
        for f in &l.flights {
            let from = -l.solution.nosing + 1e-4;
            let steps = 60;
            for i in 0..=steps {
                let s = from + (f.flight.run - 1e-4 - from) * f64::from(i) / f64::from(steps);
                for w in [-c, 0.0, c] {
                    let at = f.flight.at(s, w);
                    let clear = clear_under(&floors, at, f.pitch.at(s));
                    prop_assert!(clear >= p.headroom - TOL, "{clear} at {s} of {:?}", f.flight);
                }
            }
        }
        // On the landing and the approaches as well.
        for z in &l.zones {
            for cell in &z.cells {
                let at = cell.rect.center();
                prop_assert!(clear_under(&floors, at, cell.floor(at)) >= p.headroom - TOL);
            }
        }
    }

    /// Whatever walls stand about: the rails keep out of the zones and off each other, and every part of a well's edge
    /// has a guard within 100 mm, a wall, a stair, or the arrival.
    #[test]
    fn any_railing_keeps_to_its_place(any in any_stair(), facing in 0.0f64..6.28) {
        let p = profile(any.rules, any.spec.shape);
        let Ok(solved) = solve(&any.spec, &p) else { return Ok(()) };
        let l = layout(&solved.solution, &any.form, &p).unwrap();
        let (z0, z1) = (l.base(), l.arrival_level());
        let h = metric(&p);
        let walls: Vec<Standing> = any
            .walls
            .iter()
            .map(|(x, y, w, d)| wall(rect(*x, *y, x + w, y + d), z0, z1 + any.above))
            .collect();
        rails_are_clear(&l, Mount::Auto, &h, &walls);

        let well = l.well(&slab(z1, any.deck)).unwrap();
        let g = l.well_guard(&well, &h, &walls, &[]);
        let guards: Vec<Rect2> = g.runs.iter().flat_map(strips).collect();
        for s in &guards {
            prop_assert!(well.parts.iter().all(|w| !overlap(s, w)));
            for wall in walls.iter().filter(|w| w.high > z1 + TOL) {
                prop_assert!(!overlap(s, &Rect2::from_points(wall.plan.clone())), "{s:?} {wall:?}");
            }
            let approach = &l.zones.last().unwrap().cells[0].rect;
            prop_assert!(!overlap(s, approach), "{s:?} is in {approach:?}");
        }
        // There is no other stair, and this one is no reason to leave a part of the edge open.
        prop_assert!(g.omitted.iter().all(|o| o.why != OmitReason::Stair), "{:?}", g.omitted);
        if any.above <= 0.0 {
            prop_assert!(g.omitted.iter().all(|o| o.why != OmitReason::Wall), "{:?}", g.omitted);
        }
        for (a, b) in well.outline.iter().zip(well.outline.iter().cycle().skip(1)) {
            for i in 0..=20 {
                let at = *a + (*b - *a) * (f64::from(i) / 20.0);
                let to = |r: &Rect2| {
                    let near = V2::new(at.x.clamp(r.min.x, r.max.x), at.y.clamp(r.min.y, r.max.y));
                    (near - at).length()
                };
                let guarded = guards.iter().any(|g| to(g) <= 0.1);
                let omitted = g.omitted.iter().any(|o| to(&Rect2::from_points([o.a, o.b])) <= 1e-4);
                prop_assert!(guarded || omitted, "{at:?} {g:?}");
            }
        }

        // The plan turns with the stair: a world well is the own one, moved.
        let dir = V2::new(facing.cos(), facing.sin());
        let frame = l.frame(Pin::Top, V2::new(4.0, -2.0), dir);
        let world = polygon_to_world(&frame, &well.outline);
        prop_assert!((area(&world) - area(&well.outline)).abs() < 1e-9);
        for (a, b) in polygon_to_own(&frame, &world).iter().zip(&well.outline) {
            prop_assert!((*a - *b).length() < 1e-9);
        }
        let edge = l.anchor("arrival", &frame, InstId(1)).unwrap();
        let middle = edge.frame.point(V3::new(l.solution.width / 2.0, 0.0, 0.0));
        prop_assert!((middle - V3::new(4.0, -2.0, z1)).length() < 1e-9);
    }
}
