//! Adversarial review of the stair track (section 7). Every expected value here is worked out from the specification
//! by hand or by an independent re-implementation, never by calling the code under test for the answer.
//!
//! The tests named `finding_*` failed against the code as it was reviewed: each was a defect, since fixed. All stay as
//! regression tests.

use orbit_core::diag::codes;
use orbit_core::ids::InstId;
use orbit_core::kinds::stair::flight::*;
use orbit_core::kinds::stair::plan::polygon_to_world;
use orbit_core::kinds::stair::rail::*;
use orbit_core::kinds::stair::solve::*;
use orbit_core::kinds::stair::zones::*;
use orbit_core::kinds::{ClearanceKind, MemberSeg, PlanMember, PlanRole};
use orbit_core::num::{Rect2, V2};
use orbit_core::rules::rule_registry;
use orbit_core::units::UnitSystem;

const IN: f64 = 0.0254;
const H: f64 = 2.032;
const NORTH: V2 = V2::new(0.0, 1.0);
const EAST: V2 = V2::new(1.0, 0.0);

const USUAL: Form = Form {
    support: Support::Stringers,
    open_risers: false,
    tread_thickness: None,
};

fn profile(name: &str, shape: Shape) -> Profile {
    Profile::from_rules(&rule_registry(), name, shape).unwrap()
}

fn build(name: &str, spec: &StairSpec, form: &Form) -> StairLayout {
    let p = profile(name, spec.shape);
    let s = solve(spec, &p).unwrap_or_else(|r| panic!("{r:?}")).solution;
    layout(&s, form, &p).unwrap_or_else(|d| panic!("{d:?}"))
}

fn metric(shape: Shape) -> Heights {
    Heights::new(None, &profile("irc", shape), UnitSystem::Metric)
}

fn rect_poly(r: &Rect2) -> Vec<V2> {
    vec![
        r.min,
        V2::new(r.max.x, r.min.y),
        r.max,
        V2::new(r.min.x, r.max.y),
    ]
}

/// A wall as a rectangle of the stair's own frame.
fn wall(x0: f64, y0: f64, x1: f64, y1: f64, low: f64, high: f64) -> Standing {
    Standing {
        plan: rect_poly(&Rect2::from_points([V2::new(x0, y0), V2::new(x1, y1)])),
        low,
        high,
    }
}

/// A rectangle of the given length and thickness about a centre, turned by an angle.
fn rotated(cx: f64, cy: f64, len: f64, thick: f64, angle: f64) -> Vec<V2> {
    let d = V2::new(angle.cos(), angle.sin());
    let (a, t) = (d * (len / 2.0), d.perp() * (thick / 2.0));
    let c = V2::new(cx, cy);
    vec![c - a - t, c + a - t, c + a + t, c - a + t]
}

/// The plan rectangles a rail covers: its centre line, half its width to each side.
fn strips(run: &RailRun) -> Vec<Vec<V2>> {
    let half = run.width / 2.0;
    let n = run.path.len();
    let last = if run.closed { n } else { n - 1 };
    (0..last)
        .map(|i| {
            let (a, b) = (run.path[i].at, run.path[(i + 1) % n].at);
            let side = (b - a).normalized().unwrap().perp() * half;
            vec![a - side, b - side, b + side, a + side]
        })
        .collect()
}

/// Whether two convex polygons share more than `e` of depth (separating axes).
fn convex_overlap(a: &[V2], b: &[V2], e: f64) -> bool {
    for (p, q) in [(a, b), (b, a)] {
        for i in 0..p.len() {
            let d = p[(i + 1) % p.len()] - p[i];
            let Some(n) = d.perp().normalized() else {
                continue;
            };
            let span = |poly: &[V2]| {
                poly.iter()
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| {
                        (l.min(v.dot(n)), h.max(v.dot(n)))
                    })
            };
            let ((lo_p, hi_p), (lo_q, hi_q)) = (span(p), span(q));
            if hi_p <= lo_q + e || hi_q <= lo_p + e {
                return false;
            }
        }
    }
    true
}

/// The distance from a point to a convex polygon: 0 inside it.
fn distance(p: V2, poly: &[V2]) -> f64 {
    let n = poly.len();
    let twice_area: f64 = (0..n).map(|i| poly[i].cross(poly[(i + 1) % n])).sum();
    let sense = if twice_area < 0.0 { -1.0 } else { 1.0 };
    let (mut inside, mut best) = (true, f64::INFINITY);
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        let e = b - a;
        if sense * e.cross(p - a) < 0.0 {
            inside = false;
        }
        let t = ((p - a).dot(e) / e.dot(e)).clamp(0.0, 1.0);
        best = best.min((p - (a + e * t)).length());
    }
    if inside {
        0.0
    } else {
        best
    }
}

/// How far the nearest guard of `g` stands from the point, in plan.
fn nearest_guard(g: &WellGuard, at: V2) -> f64 {
    g.runs
        .iter()
        .flat_map(strips)
        .map(|s| distance(at, &s))
        .fold(f64::INFINITY, f64::min)
}

fn inside(r: &Rect2, p: V2, e: f64) -> bool {
    p.x > r.min.x + e && p.x < r.max.x - e && p.y > r.min.y + e && p.y < r.max.y - e
}

/// A small deterministic generator, so that a failure is reproduced by running the test again.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64) / ((1u64 << 53) as f64)
    }

    fn range(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.next()
    }

    fn pick(&mut self, n: usize) -> usize {
        (self.next() * n as f64) as usize % n
    }

    fn chance(&mut self, p: f64) -> bool {
        self.next() < p
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Findings, all fixed.
// ---------------------------------------------------------------------------------------------------------------------

/// 7.7: the well guard "omits the arrival edge, any segment within 100 mm of a wall face", and 7.10 case 10 says of a stair against a
/// wall: "that side gets a wall handrail whose brackets touch the wall, and no guard; no collision".
///
/// Model A's own shell is `{ top: loft + 90cm }` (9.6): 900 mm above the loft, less than the 1.0 m guard. The code
/// counted a wall for the guard only when it was as high as the guard, so beside this one it built the guard anyway, 50
/// to 90 mm outside the stair's side plane: inside the wall.
#[test]
fn finding_the_well_guard_is_built_inside_a_wall_lower_than_the_guard() {
    let l = build("irc", &StairSpec::new(0.0, 2.7), &USUAL);
    let h = metric(Shape::Straight);
    let well = l
        .well(&Slab {
            top: 2.7,
            underside: 2.45,
        })
        .unwrap();
    // The right side of the stair lies on the wall's face; the wall is 200 mm thick and stands from the ground to
    // loft + 90 cm.
    let shell = wall(0.5, -2.0, 0.7, 6.0, 0.0, 2.7 + 0.9);
    let g = l.well_guard(&well, &h, std::slice::from_ref(&shell), &[]);
    for s in g.runs.iter().flat_map(strips) {
        assert!(
            !convex_overlap(&s, &shell.plan, 1e-3),
            "a guard stands inside the wall: {s:?}"
        );
    }
}

/// 7.7: "each side of each flight gets posts unless a wall's nominal face lies within 100 mm of that side for at least
/// 80% of the flight".
///
/// The code measured the distance to the wall in every direction, so each end of a wall counted for up to 100 mm of
/// flight that the wall is not beside. Model A's flight runs 3.78 m. A wall in contact with its right side from 0.40 m
/// to 3.30 m is beside 2.90 m of it: 76.7%. That is not 80%, and the side keeps its posts and balusters.
#[test]
fn finding_a_wall_beside_77_percent_of_a_flight_takes_its_railing_away() {
    let l = build("irc", &StairSpec::new(0.0, 2.7), &USUAL);
    let h = metric(Shape::Straight);
    assert!((l.flights[0].flight.run - 3.78).abs() < 1e-9);
    let carrier = |from: f64, to: f64| {
        let w = wall(0.5, from, 0.7, to, 0.0, 6.0);
        l.stair_rail(RailSide::Right, Mount::Auto, &h, &[w])[0].carrier
    };
    // Well clear of the limit on both sides, the rule holds.
    assert_eq!(carrier(0.2, 3.6), Carrier::Wall, "89.9% of the flight");
    assert_eq!(carrier(1.0, 3.0), Carrier::Posts, "52.9% of the flight");
    // And close to it, where the ends of the wall used to count.
    assert_eq!(carrier(0.4, 3.3), Carrier::Posts, "76.7% of the flight");
}

/// The same on a short flight, where the two ends of the wall are a large share: four risers, three goings of 270 mm,
/// run 0.81 m. A wall beside 0.45 m of it is beside 55.6%, and the code handed the side to it.
#[test]
fn finding_a_wall_beside_56_percent_of_a_short_flight_takes_its_railing_away() {
    let l = build("irc", &StairSpec::new(0.0, 0.72), &USUAL);
    let s = &l.solution;
    assert_eq!(s.risers, 4);
    assert!((s.going - 0.27).abs() < 1e-9 && (l.flights[0].flight.run - 0.81).abs() < 1e-9);
    let h = metric(Shape::Straight);
    let w = wall(0.5, 0.20, 0.7, 0.65, 0.0, 6.0);
    let rail = l.stair_rail(RailSide::Right, Mount::Auto, &h, &[w]);
    assert_eq!(rail[0].carrier, Carrier::Posts, "55.6% of the flight");
}

/// 7.7: the free edges of a landing get a guard, and "that includes the stretch of a U landing's near edge between its
/// two flights, however short".
///
/// With `gap: 20mm` the stretch is 20 mm long and the code left it out, because a piece shorter than the railing is
/// wide was dropped.
#[test]
fn finding_the_gap_stretch_of_a_u_landing_has_no_guard_when_it_is_short() {
    for gap in [0.100, 0.031, 0.020] {
        let spec = StairSpec {
            shape: Shape::U,
            turn: Turn::Right,
            gap,
            ..StairSpec::new(0.0, 2.7)
        };
        let l = build("irc", &spec, &USUAL);
        // Eight risers and seven: the near edge of the landing is 7 goings of 270 mm from the first riser, and the
        // stretch runs from flight 1's side (x = 0.5) to flight 2's (x = 0.5 + gap).
        let near_edge = 7.0 * 0.27;
        let h = metric(Shape::U);
        // The stretch belongs to the rail on the side of the turn.
        let runs = l.stair_rail(RailSide::Right, Mount::Auto, &h, &[]);
        let landing: Vec<&RailRun> = runs
            .iter()
            .filter(|r| r.place == RailPlace::Landing)
            .collect();
        assert_eq!(
            landing.len(),
            1,
            "gap {} mm: no guard between the flights",
            gap * 1000.0
        );
        let middle = V2::new(0.5 + gap / 2.0, near_edge);
        let near = strips(landing[0])
            .iter()
            .map(|s| distance(middle, s))
            .fold(f64::INFINITY, f64::min);
        assert!(near <= 0.06, "gap {gap}: the guard is {near} m away");
        let top = landing[0].path[0].top;
        assert!((top - (8.0 * 0.18 + h.guard)).abs() < 1e-5, "gap {gap}: top {top}");
    }
}

/// 2.7: `PlanMember.top` "is None while the parameter is `auto` (4.5)". That is the usual wall, and 4.5 says where it
/// ends: at the lowest of the cover over it, the next storey level, or its base plus 2.7 m. "A ground-floor ring with
/// no top stops at the level above ... A wall meant to be two storeys tall states its top."
///
/// `Standing::of_member` gave such a wall no upper end at all. Beside a stair it was then taken to stand on the floor
/// above as well, so the guard of the well was left out along it with the reason "a wall stands there", although the
/// wall ends under that floor and the edge of the well is an open drop. It now takes the resolved top from its caller,
/// because the member alone does not say it.
#[test]
fn finding_a_wall_with_an_automatic_top_is_taken_to_be_endlessly_high() {
    // Model A's stair: `at (2m, 3m) facing east`. Its right side is the line y = 2.5, from x = 2 to x = 5.78.
    let l = build("irc", &StairSpec::new(0.0, 2.7), &USUAL);
    let frame = l.frame(Pin::Foot, V2::new(2.0, 3.0), EAST);
    // A partition on the ground floor along that side, 200 mm thick, with no stated top: by 4.5 it stops at the loft,
    // 2.7 m, under the loft's floor.
    let strip = vec![
        V2::new(0.0, 2.3),
        V2::new(8.0, 2.3),
        V2::new(8.0, 2.5),
        V2::new(0.0, 2.5),
    ];
    let partition = PlanMember {
        inst: InstId(7),
        role: PlanRole::Encloses,
        level: None,
        base: 0.0,
        top: None,
        segs: vec![MemberSeg {
            label: None,
            a: V2::new(0.0, 2.4),
            b: V2::new(8.0, 2.4),
            left: 0.1,
            right: 0.1,
            top: None,
            strip,
        }],
        mass: Vec::new(),
    };
    let loft = 2.7;
    let walls: Vec<Standing> = Standing::of_member(&partition, |_| loft)
        .into_iter()
        .map(|s| s.into_own(&frame))
        .collect();
    assert_eq!(walls.len(), 1);
    // In the stair's own frame the partition lies along the right side, from x = 0.5 to 0.7.
    let across = Rect2::from_points(walls[0].plan.clone());
    assert!((across.min.x - 0.5).abs() < 1e-9 && (across.max.x - 0.7).abs() < 1e-9);

    let h = metric(Shape::Straight);
    let well = l
        .well(&Slab {
            top: 2.7,
            underside: 2.45,
        })
        .unwrap();
    let g = l.well_guard(&well, &h, &walls, &[]);
    // The middle of the well's right edge: the well runs from 0.332 m to 3.78 m. The loft's floor there is 2.7 m above
    // the ground and nothing stands on it, so the guard must: 50 mm back from the edge.
    let near = nearest_guard(&g, V2::new(0.5, 2.0));
    assert!(
        near <= 0.1,
        "the nearest guard is {near:.3} m from the open edge of the well: {:?}",
        g.omitted
    );
}

/// 7.7 lists what the well guard leaves out: "the arrival edge, any segment within 100 mm of a wall face, and any
/// segment where another stair's flight, landing or approach stands". The code also left out the segments beside
/// the stair's own top approach.
///
/// A U with `gap: 0` and a landing after 12 of its 15 risers arrives beside its own first flight. The top approach is
/// in the lane of flight 2, and along its whole length the well of flight 1 is open beside it, 1.3 m and more down to
/// the treads. That metre of edge got no guard, and the note said "a stair passes there".
#[test]
fn finding_the_well_beside_the_stairs_own_top_approach_is_left_open() {
    let spec = StairSpec {
        shape: Shape::U,
        turn: Turn::Right,
        gap: 0.0,
        landing_after: Some(12),
        ..StairSpec::new(0.0, 2.7)
    };
    let l = build("irc", &spec, &USUAL);
    let s = &l.solution;
    assert_eq!((s.risers, s.flights[0].risers), (15, 12));
    let well = l
        .well(&Slab {
            top: 2.7,
            underside: 2.45,
        })
        .unwrap();
    // Flight 1 is cut from s* = 0.332 m to the landing, 11 goings up; flight 2 comes back 2 goings and arrives at
    // y = 9·0.27 = 2.43 m in the lane beside it, x from 0.5 to 1.5. So x = 0.5 is an edge of the well from 0.332 m to
    // 2.43 m, and the top approach (1.0 m deep) is the floor beside it from 1.43 m to 2.43 m.
    let top = l.zones.last().unwrap();
    assert_eq!(top.kind, ClearanceKind::Approach { top: true });
    assert!((top.cells[0].rect.min.y - 1.43).abs() < 1e-9);
    assert!((top.cells[0].rect.max.y - 2.43).abs() < 1e-9);
    let g = l.well_guard(&well, &metric(Shape::U), &[], &[]);
    // Lower down the same edge has its guard, 50 mm back.
    assert!(nearest_guard(&g, V2::new(0.5, 1.0)) <= 0.1);
    for y in [1.6, 1.9, 2.3] {
        let near = nearest_guard(&g, V2::new(0.5, y));
        assert!(
            near <= 0.1,
            "beside the top approach at y = {y} the nearest guard is {near:.3} m away: {:?}",
            g.omitted
        );
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// What held at the review.
// ---------------------------------------------------------------------------------------------------------------------

/// 7.3 as it is written, for a straight stair with nothing pinned: the riser count, the going and whether the result
/// is in the comfort band.
fn solver_of_7_3(
    h: f64,
    r_max: f64,
    r_min: Option<f64>,
    g_min: f64,
    flight_max: f64,
    r_pref: f64,
) -> Option<(u32, f64, bool)> {
    if h > flight_max + 1e-9 {
        return None;
    }
    let first = ((h / r_max) - 1e-9).ceil().max(2.0) as u32;
    let mut best: Option<((bool, i64, u32), f64)> = None;
    for n in first..first + 6 {
        let r = h / f64::from(n);
        if r_min.is_some_and(|m| r < m - 1e-9) {
            continue;
        }
        let g = (0.630 - 2.0 * r).clamp(g_min, 0.355);
        let comfort = 2.0 * r + g;
        let outside = !(0.600 - 1e-9..=0.640 + 1e-9).contains(&comfort);
        let key = (outside, ((r - r_pref).abs() * 1e9).round() as i64, n);
        if best.as_ref().is_none_or(|(k, _)| key < *k) {
            best = Some((key, g));
        }
    }
    best.map(|((outside, _, n), g)| (n, g, !outside))
}

/// 7.3, the property test: every rise from 300 mm to 6 m in 1 mm steps, against the steps of 7.3 worked independently.
/// The limits are typed here from the table of 7.2, not read from the registry.
#[test]
fn the_solver_agrees_with_7_3_worked_by_hand_for_every_rise() {
    for (name, r_max, r_min, g_min, flight_max, r_pref) in [
        ("irc", 7.75 * IN, None, 10.0 * IN, 151.0 * IN, 0.180),
        ("ibc", 7.0 * IN, Some(4.0 * IN), 11.0 * IN, 144.0 * IN, 0.165),
    ] {
        let p = profile(name, Shape::Straight);
        for h in 300..=6000 {
            let rise = f64::from(h) / 1000.0;
            let want = solver_of_7_3(rise, r_max, r_min, g_min, flight_max, r_pref);
            let got = solve(&StairSpec::new(0.0, rise), &p);
            match (want, got) {
                (None, Err(r)) => assert_eq!(r.code, codes::E_STAIR_NOFIT, "{name} {h}"),
                (Some(a), Ok(b)) => {
                    let b = &b.solution;
                    assert_eq!(a.0, b.risers, "{name} {h}: risers");
                    assert!((a.1 - b.going).abs() < 1e-9, "{name} {h}: going");
                    assert_eq!(a.2, b.comfortable, "{name} {h}: comfort");
                    // 7.3: under `irc` always in the band; under `ibc` out of it exactly from 356 to 367 mm.
                    let out = name == "ibc" && (356..=367).contains(&h);
                    assert_eq!(b.comfortable, !out, "{name} {h}");
                }
                (want, got) => panic!("{name} {h}: {want:?} against {:?}", got.map(|s| s.solution)),
            }
        }
    }
}

/// 7.10 cases 5, 15, 18 and 20, and inputs no author should write: each is a stair or a diagnostic, never a panic.
#[test]
fn odd_inputs_are_refused_or_built_and_never_panic() {
    let base = StairSpec::new(0.0, 2.7);
    let code = |name: &str, spec: &StairSpec| {
        let p = profile(name, spec.shape);
        solve(spec, &p).map(|_| ()).map_err(|r| r.code)
    };
    // No rise at all, and a rise too small for two risers (case 20), under every profile.
    assert_eq!(code("irc", &StairSpec::new(1.0, 1.0)), Err(codes::E_STAIR_SHORT));
    for name in ["irc", "ibc", "none"] {
        assert_eq!(code(name, &StairSpec::new(0.0, 0.15)), Err(codes::E_STAIR_SHORT));
    }
    // The ends of the world: a refusal for the flight's rise.
    for shape in Shape::ALL {
        let spec = StairSpec {
            shape,
            ..StairSpec::new(-8192.0, 8192.0)
        };
        assert_eq!(code("irc", &spec), Err(codes::E_STAIR_NOFIT));
    }
    // A landing after no riser, after one, and after more than there are.
    for (after, want) in [
        (0, Err(codes::E_RANGE)),
        (1, Err(codes::E_RANGE)),
        (2, Ok(())),
        (13, Ok(())),
        (100, Err(codes::E_RANGE)),
    ] {
        let spec = StairSpec {
            shape: Shape::U,
            landing_after: Some(after),
            ..base.clone()
        };
        assert_eq!(code("irc", &spec), want, "landing_after: {after}");
    }
    // A nosing past its limit.
    let long_nose = StairSpec {
        nosing: 0.0501,
        ..base.clone()
    };
    assert_eq!(code("irc", &long_nose), Err(codes::E_RANGE));
    // Case 5: a U that cannot fit.
    let tight = StairSpec {
        shape: Shape::U,
        within: Some(Region {
            width: 2.4,
            depth: 2.2,
            room: false,
        }),
        ..base.clone()
    };
    assert_eq!(code("irc", &tight), Err(codes::E_STAIR_NOFIT));
    // Case 15: 4.1 m in one flight is refused, and forced with `riser_count: 23` it is built and breaks the rule.
    assert_eq!(code("irc", &StairSpec::new(0.0, 4.1)), Err(codes::E_STAIR_NOFIT));
    let forced = StairSpec {
        riser_count: Some(23),
        ..StairSpec::new(0.0, 4.1)
    };
    let p = profile("irc", Shape::Straight);
    let s = solve(&forced, &p).unwrap().solution;
    let broken: Vec<String> = s
        .breaches(&p)
        .iter()
        .map(|b| format!("{:?}", b.rule))
        .collect();
    assert!(broken.iter().any(|r| r.contains("stair.flight.max")), "{broken:?}");
    // Sizes no one would build: every part of the layout is still made.
    for spec in [
        StairSpec {
            going: Some(0.001),
            ..base.clone()
        },
        StairSpec {
            shape: Shape::U,
            width: Some(0.121),
            ..base.clone()
        },
        StairSpec {
            shape: Shape::U,
            gap: 5000.0,
            ..base.clone()
        },
    ] {
        let p = profile("irc", spec.shape);
        if let Ok(solved) = solve(&spec, &p) {
            if let Ok(l) = layout(&solved.solution, &USUAL, &p) {
                let z = l.arrival_level();
                let well = l.well(&Slab {
                    top: z,
                    underside: z - 0.25,
                });
                let h = metric(spec.shape);
                for side in RailSide::BOTH {
                    let _ = l.stair_rail(side, Mount::Auto, &h, &[]);
                }
                if let Some(well) = well {
                    let _ = l.well_guard(&well, &h, &[], &l.standing());
                }
            }
        }
    }
}

/// 9.8, the notes on `plunge`: "the arrival edge is 6.6 m and 6 m from the tray's corner, 21 risers of 181 mm descend
/// southward beneath the tray on a 268 mm going ... The hatch is 3.63 m long and ends 0.82 m short of the sill wall's
/// inner face; the top approach, 1.1 m deep". The sill wall's centre line is at y = 1.4 m and it is 300 mm thick.
#[test]
fn model_c_the_hatch_is_where_9_8_says() {
    let spec = StairSpec {
        width: Some(1.1),
        ..StairSpec::new(-3.8, 0.0)
    };
    let form = Form {
        support: Support::Hung,
        open_risers: true,
        tread_thickness: None,
    };
    let l = build("none", &spec, &form);
    let s = &l.solution;
    let (r, g) = (3.8 / 21.0, 0.630 - 2.0 * 3.8 / 21.0);
    assert_eq!(s.risers, 21);
    assert!((s.riser - r).abs() < 1e-12 && (s.going - g).abs() < 1e-12);
    // 7.10 case 8: treads 81 mm thick, the `irc` gap number kept under `rules: none`.
    assert!((l.tread_thickness - (r - 0.100)).abs() < 1e-12);
    assert!((l.riser_gap().unwrap() - 0.100).abs() < 1e-12);

    // Pinned at the top, facing north, in the tray's coordinates.
    let frame = l.frame(Pin::Top, V2::new(6.6, 6.0), NORTH);
    let run = 20.0 * g;
    let foot = l.anchor("foot", &frame, InstId(1)).unwrap().frame.origin;
    assert!((foot.x - 6.6).abs() < 1e-9 && (foot.y - (6.0 - run)).abs() < 1e-9);
    assert!((foot.z + 3.8).abs() < 1e-5);

    // The hatch through the 400 mm tray: s* = −ν + (z_u − h − R − z_from)·G / R.
    let tray = Slab {
        top: 0.0,
        underside: -0.4,
    };
    let start = -0.025 + (-0.4 - H - r + 3.8) * g / r;
    let well = l.well(&tray).unwrap();
    assert!(well.arrives);
    let hatch = Rect2::from_points(polygon_to_world(&frame, &well.outline));
    assert!((hatch.size().y - (run - start)).abs() < 1e-5);
    assert_eq!(format!("{:.2}", hatch.size().y), "3.63");
    assert!((hatch.max.y - 6.0).abs() < 1e-9);
    assert_eq!(format!("{:.2}", hatch.min.y - (1.4 + 0.15)), "0.82");
    assert!((hatch.min.x - 6.05).abs() < 1e-9 && (hatch.max.x - 7.15).abs() < 1e-9);

    // The top approach: 1.1 m beyond the arrival edge, over the clear width of 980 mm.
    let top = l.zones.last().unwrap();
    assert_eq!(top.kind, ClearanceKind::Approach { top: true });
    let zone = Rect2::from_points(polygon_to_world(&frame, &rect_poly(&top.cells[0].rect)));
    assert!((zone.min.y - 6.0).abs() < 1e-9 && (zone.max.y - 7.1).abs() < 1e-9);
    assert!((zone.min.x - 6.11).abs() < 1e-9 && (zone.max.x - 7.09).abs() < 1e-9);
}

/// 7.7: a solid stair has "one convex cell per step, from the riser's face line to the next, between the tread top and
/// a soffit plane parallel to the pitch plane. The waist, 150 mm, is measured perpendicular to the soffit from the line
/// of the steps' internal corners". 7.4: nothing is below `z_from`.
#[test]
fn a_solid_stair_has_a_waist_of_150_mm_square_to_its_soffit() {
    let spec = StairSpec {
        nosing: 0.0,
        ..StairSpec::new(0.0, 2.7)
    };
    let form = Form {
        support: Support::Solid,
        ..USUAL
    };
    let l = build("irc", &spec, &form);
    let f = &l.flights[0];
    assert_eq!(f.treads.len(), 14);
    let slope: f64 = 0.18 / 0.27;
    let drop = 0.150 * (1.0 + slope * slope).sqrt();
    for (k, t) in (1..).zip(&f.treads) {
        let k = f64::from(k);
        let (front, back) = (0.27 * (k - 1.0), 0.27 * k);
        assert!((t.s.0 - front).abs() < 1e-9 && (t.s.1 - back).abs() < 1e-9);
        assert!((t.top - 0.18 * k).abs() < 1e-5);
        // The internal corner behind this step is (back, top); the soffit is `drop` below it, and never below ground.
        let low = t
            .section
            .iter()
            .filter(|p| (p.x - back).abs() < 1e-9)
            .map(|p| p.y)
            .fold(f64::INFINITY, f64::min);
        assert!((low - (0.18 * k - drop).max(0.0)).abs() < 1e-5, "step {k}");
        assert!(t.section.iter().all(|p| p.y >= -1e-12));
        assert!((t.rect.size().x - 1.0).abs() < 1e-12);
    }
}

/// 7.5 and the bound of 12.3 G5 for a `Well`: "in plan, the stair's validated zones where they reach the slab's height
/// range, widened by the side margin and extended to the arrival edge, with the strip between two side-by-side flights".
/// Sampled over the plan of random stairs and slabs: where a zone is in the slab the well is open, and the well is
/// nowhere outside the bound. (The strip of a U is allowed to run on beside a bottom approach that is cut as well, which
/// the stage 2 report states as its reading.)
#[test]
fn wells_hold_their_zones_and_stay_inside_their_bound() {
    let mut rng = Rng(7);
    let mut checked = 0;
    for _ in 0..4000 {
        let shape = Shape::ALL[rng.pick(3)];
        let from = rng.range(-3.0, 3.0);
        let rise = rng.range(0.45, 7.0);
        let spec = StairSpec {
            shape,
            turn: if rng.chance(0.5) {
                Turn::Left
            } else {
                Turn::Right
            },
            width: rng.chance(0.4).then(|| rng.range(0.5, 1.6)),
            gap: if rng.chance(0.3) {
                rng.range(0.0, 0.5)
            } else {
                0.1
            },
            nosing: if rng.chance(0.5) {
                rng.range(0.0, 0.05)
            } else {
                0.025
            },
            landing_after: rng.chance(0.4).then(|| 2 + rng.pick(20) as u32),
            riser_count: rng.chance(0.2).then(|| 4 + rng.pick(30) as u32),
            going: rng.chance(0.2).then(|| rng.range(0.15, 0.4)),
            ..StairSpec::new(from, from + rise)
        };
        let name = ["irc", "ibc", "none"][rng.pick(3)];
        let p = profile(name, shape);
        let Ok(solved) = solve(&spec, &p) else {
            continue;
        };
        let form = Form {
            support: [Support::Stringers, Support::Hung][rng.pick(2)],
            open_risers: rng.chance(0.3),
            tread_thickness: None,
        };
        let Ok(l) = layout(&solved.solution, &form, &p) else {
            continue;
        };
        let (z0, z1) = (l.base(), l.arrival_level());
        for k in 0..3 {
            let top = if k == 0 {
                z1
            } else {
                z0 + rng.range(0.02, 1.0) * (z1 - z0)
            };
            let slab = Slab {
                top,
                underside: top - rng.range(0.05, 0.6),
            };
            let well = l.well(&slab);
            check_well(&l, &slab, well.as_ref(), &spec);
            checked += 1;
        }
    }
    assert!(checked > 6000, "{checked}");
}

fn check_well(l: &StairLayout, slab: &Slab, well: Option<&Well>, spec: &StairSpec) {
    let s = &l.solution;
    let h = l.headroom;
    let half = s.width / 2.0;
    let reaches = |z: f64| z < slab.top - 1e-6 && z + h > slab.underside + 1e-6;

    // The bound, built from the zones and the flights alone.
    let (mut bound, mut lanes, mut foot) = (Vec::new(), Vec::new(), None);
    for z in &l.zones {
        let cell = &z.cells[0];
        match z.kind {
            ClearanceKind::Headroom { flight } => {
                let f = &l.flights[flight as usize];
                let (p, run) = (f.pitch, f.flight.run);
                let enters = ((slab.underside - h - p.z) / p.slope).max(-s.nosing);
                let leaves = ((slab.top - p.z) / p.slope).min(run);
                if leaves > enters + 1e-6 {
                    let r =
                        Rect2::from_points([f.flight.at(enters, -half), f.flight.at(run, half)]);
                    bound.push(r);
                    lanes.push(r);
                }
            }
            ClearanceKind::Landing if reaches(cell.line.z) => {
                bound.push(l.landing.as_ref().unwrap().rect);
            }
            ClearanceKind::Approach { top } if reaches(cell.line.z) => {
                let r = Rect2 {
                    min: V2::new(cell.rect.min.x - SIDE_MARGIN, cell.rect.min.y - SIDE_MARGIN),
                    max: V2::new(cell.rect.max.x + SIDE_MARGIN, cell.rect.max.y + SIDE_MARGIN),
                };
                bound.push(r);
                if !top {
                    foot = Some(r);
                }
            }
            _ => {}
        }
    }
    if let (Shape::U, [a, b]) = (s.shape, lanes.as_slice()) {
        let a = foot.map_or(*a, |f| a.union(&f));
        let strip = Rect2 {
            min: V2::new(a.max.x.min(b.max.x), a.min.y.max(b.min.y)),
            max: V2::new(a.min.x.max(b.min.x), a.max.y.min(b.max.y)),
        };
        if strip.max.x > strip.min.x && strip.max.y > strip.min.y {
            bound.push(strip);
        }
    }

    let ext = l.plan_extent();
    let reach = s.approach + 0.3;
    let (x0, y0) = (ext.min.x - reach, ext.min.y - reach);
    let (x1, y1) = (ext.max.x + reach, ext.max.y + reach);
    let n = 90;
    for i in 0..n {
        for j in 0..n {
            let p = V2::new(
                x0 + (x1 - x0) * (f64::from(i) + 0.5) / f64::from(n),
                y0 + (y1 - y0) * (f64::from(j) + 0.5) / f64::from(n),
            );
            let needed = l.zones.iter().flat_map(|z| &z.cells).any(|c| {
                inside(&c.rect, p, 1e-4)
                    && c.floor(p) < slab.top - 1e-4
                    && c.floor(p) + c.height > slab.underside + 1e-4
            });
            let cut = well.is_some_and(|w| w.parts.iter().any(|r| inside(r, p, 0.0)));
            let allowed = bound.iter().any(|r| inside(r, p, -1e-4));
            assert!(
                !needed || cut,
                "the slab is in a zone at {p:?}: {spec:?} {slab:?}"
            );
            assert!(
                !cut || allowed,
                "the well is outside its bound at {p:?}: {spec:?} {slab:?}"
            );
        }
    }
}

/// 7.7: the guard of a well is left out within 100 mm of a wall, and nothing of it may stand in one. Walls at any
/// angle to the stair, half of them as high as the storey above and half ending anywhere from 10 mm to 1.2 m above the
/// floor (the first finding): no guard overlaps a wall, and no point of the well's edge other
/// than the arrival edge is more than a quarter of a metre from a guard or a wall (100 mm, and what a stretch too short
/// for a post adds at a corner).
#[test]
fn no_guard_stands_in_a_wall_at_any_angle() {
    let mut rng = Rng(11);
    for _ in 0..6000 {
        let shape = Shape::ALL[rng.pick(3)];
        let spec = StairSpec {
            shape,
            turn: if rng.chance(0.5) {
                Turn::Left
            } else {
                Turn::Right
            },
            landing_after: rng.chance(0.3).then(|| 2 + rng.pick(12) as u32),
            ..StairSpec::new(0.0, rng.range(2.4, 3.6))
        };
        let p = profile("irc", shape);
        let Ok(solved) = solve(&spec, &p) else {
            continue;
        };
        let l = layout(&solved.solution, &USUAL, &p).unwrap();
        let z1 = l.arrival_level();
        let well = l
            .well(&Slab {
                top: z1,
                underside: z1 - 0.25,
            })
            .unwrap();
        let ext = l.plan_extent();
        let walls: Vec<Standing> = (0..1 + rng.pick(3))
            .map(|_| {
                let angle = if rng.chance(0.5) {
                    rng.range(0.0, std::f64::consts::PI)
                } else {
                    [0.0, std::f64::consts::FRAC_PI_2][rng.pick(2)]
                };
                Standing {
                    plan: rotated(
                        rng.range(ext.min.x - 0.5, ext.max.x + 0.5),
                        rng.range(ext.min.y - 0.5, ext.max.y + 0.5),
                        rng.range(0.3, 4.0),
                        rng.range(0.1, 0.4),
                        angle,
                    ),
                    low: 0.0,
                    high: z1
                        + if rng.chance(0.5) {
                            3.0
                        } else {
                            rng.range(0.01, 1.2)
                        },
                }
            })
            .collect();
        let g = l.well_guard(&well, &metric(shape), &walls, &[]);
        let guards: Vec<Vec<V2>> = g.runs.iter().flat_map(strips).collect();
        for s in &guards {
            for w in &walls {
                assert!(!convex_overlap(s, &w.plan, 2e-3), "{spec:?} {walls:?}");
            }
            // The guard stands on the floor, 50 mm back from the edge: never over the opening.
            for part in &well.parts {
                assert!(
                    !convex_overlap(s, &rect_poly(part), 1e-3),
                    "a guard over the well: {spec:?} {walls:?}"
                );
            }
        }
        let (left, right) = l.solution.arrival().unwrap();
        let edges = well.outline.iter().zip(well.outline.iter().cycle().skip(1));
        for (a, b) in edges {
            for i in 0..=40 {
                let at = *a + (*b - *a) * (f64::from(i) / 40.0);
                let along = right - left;
                let t = (at - left).dot(along) / along.dot(along);
                let arrival = (at - (left + along * t)).length() < 1e-6
                    && (-1e-9..=1.0 + 1e-9).contains(&t);
                let near = guards
                    .iter()
                    .chain(walls.iter().map(|w| &w.plan))
                    .map(|s| distance(at, s))
                    .fold(f64::INFINITY, f64::min);
                assert!(
                    arrival || near <= 0.245,
                    "{at:?} is {near} m from a guard or a wall: {spec:?} {walls:?}"
                );
            }
        }
    }
}
