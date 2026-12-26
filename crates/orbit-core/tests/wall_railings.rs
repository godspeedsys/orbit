//! Railings and guards (7.7, 8.2): posts, rail and infill, their spacing against the rule registry, corners, joints with
//! walls, and the guard round a stair well. Every test runs on the plan as drawn and turned 30 degrees.

mod wall_util;

use orbit_core::diag::codes;
use orbit_core::eval::HostForm;
use orbit_core::kernel::{check, contact, Cell, Solid};
use orbit_core::kinds::stair::rail::{Carrier, RailPlace, RailPoint, RailRun};
use orbit_core::kinds::wall::joints::JoinClass;
use orbit_core::kinds::wall::members::Justify;
use orbit_core::kinds::wall::railing::*;
use orbit_core::kinds::PlanMember;
use orbit_core::rules::{rule_registry, Cmp, Measure};
use orbit_core::value::Path2;
use orbit_core::{Frame, MaterialId, Plane, V3};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use wall_util::solids::*;
use wall_util::*;

const EPS: f64 = 1e-5;

/// A railing as a test writes it: 1 m high on the floor at 0.
#[derive(Clone, Debug)]
struct Rail {
    wall: Wall,
    infill: Infill,
    spacing: f64,
}

fn rail(points: &[(f64, f64)]) -> Rail {
    rail_along(path(points, false, &[]))
}

fn rail_along(path: Path2) -> Rail {
    Rail {
        wall: along(path, POST)
            .just(Justify::Center)
            .from_to(0.0, RailingSpec::HEIGHT)
            .class(JoinClass::Railing),
        infill: Infill::Balusters,
        spacing: 1.2,
    }
}

impl Rail {
    fn with(self, infill: Infill) -> Rail {
        Rail { infill, ..self }
    }
}

struct Railed {
    plan: Plan,
    solids: Vec<RailingSolid>,
}

/// Railings, and after them walls: K1 to K5 of each railing, and nothing shares volume.
fn railed(rails: &[Rail], walls: &[Wall], degrees: f64) -> Railed {
    let mut all: Vec<Wall> = rails.iter().map(|r| r.wall.clone()).collect();
    all.extend(walls.iter().cloned());
    let plan = plan_at(&all, degrees);
    let mut cells = Vec::new();
    let mut solids = Vec::new();
    for (i, r) in rails.iter().enumerate() {
        let others: Vec<&PlanMember> = (0..rails.len())
            .filter(|j| *j != i)
            .map(|j| &plan.walls[j].member)
            .collect();
        let spec = RailingSpec {
            run: &plan.walls[i],
            infill: r.infill,
            post_spacing: r.spacing,
        };
        let s = railing_solid(&spec, &plan.joints[i], &others).expect("a railing");
        if !s.cells.is_empty() {
            check_cells(&s.cells);
        }
        cells.extend(s.cells.iter().cloned());
        solids.push(s);
    }
    for w in rails.len()..all.len() {
        cells.extend(plan.cells[w].iter().cloned());
    }
    check::k2(&cells).expect("railings and walls are disjoint");
    Railed { plan, solids }
}

fn both(rails: &[Rail], walls: &[Wall], test: impl Fn(&Railed)) {
    for degrees in [0.0, 30.0] {
        let r = railed(rails, walls, degrees);
        assert!(r.solids.iter().all(|s| s.dropped.is_empty()));
        test(&r);
    }
}

type Box3 = [[f64; 2]; 3];

impl Railed {
    /// The bounds of the cells of a role on a segment: along it, across it from its middle, and up.
    fn boxes(&self, i: usize, seg: usize, role: &str) -> Vec<Box3> {
        let s = &self.plan.walls[i].member.segs[seg];
        let u = (s.b - s.a) / (s.b - s.a).length();
        let bounds = |c: &Cell, f: &dyn Fn(V3) -> f64| {
            let at = c.verts.iter().map(|p| f(p.to_v3()));
            let low = at.clone().fold(f64::INFINITY, f64::min);
            [low, at.fold(f64::NEG_INFINITY, f64::max)]
        };
        let of = |c: &&Cell| *c.tag.role == *role && usize::from(c.tag.part) == seg;
        let mut out: Vec<Box3> = self.solids[i]
            .cells
            .iter()
            .filter(of)
            .map(|c| {
                [
                    bounds(c, &|p| (p.xy() - s.a).dot(u)),
                    bounds(c, &|p| (p.xy() - s.a).dot(u.perp())),
                    bounds(c, &|p| p.z),
                ]
            })
            .collect();
        let key = |b: &Box3| ((b[0][0] * 1e4).round(), (b[2][0] * 1e4).round());
        out.sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap());
        out
    }

    fn count(&self, i: usize, role: &str) -> usize {
        self.solids[i].role(role).count()
    }
}

#[track_caller]
fn same(got: &[[f64; 2]], want: &[[f64; 2]]) {
    assert_eq!(got.len(), want.len(), "got {got:?}, want {want:?}");
    for (g, w) in got.iter().flatten().zip(want.iter().flatten()) {
        assert!((g - w).abs() < EPS, "got {got:?}, want {want:?}");
    }
}

fn axis(boxes: &[Box3], i: usize) -> Vec<[f64; 2]> {
    boxes.iter().map(|b| b[i]).collect()
}

/// The widest clear distance between neighbours of a row of intervals.
fn widest(mut row: Vec<[f64; 2]>) -> f64 {
    row.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut far = row[0][1];
    let mut out: f64 = 0.0;
    for r in &row[1..] {
        out = out.max(r[0] - far);
        far = far.max(r[1]);
    }
    out
}

/// Every member hangs together with one that stands on something at the height `foot`.
#[track_caller]
fn stands(cells: &[Cell], foot: f64) {
    let mut held: Vec<bool> = cells
        .iter()
        .map(|c| (c.aabb().min.z - foot).abs() < EPS)
        .collect();
    let touch = |a: &Cell, b: &Cell| contact(a, b).is_some_and(|c| c.area > 0.25e-4);
    for _ in 0..cells.len() {
        let before = held.clone();
        for i in 0..cells.len() {
            held[i] |= (0..cells.len()).any(|j| before[j] && touch(&cells[i], &cells[j]));
        }
        if held == before {
            break;
        }
    }
    assert!(held.iter().all(|h| *h), "a member hangs in the air");
}

// ---- One run ----

#[test]
fn posts_stand_at_equal_distances_under_a_rail_from_end_to_end() {
    // From middle to middle of the end posts 4.76 m: four spans of 1.19 m, and with 1.2 m to 4.84 m still four.
    for (l, spans) in [(4.8, 4usize), (4.84, 4), (4.85, 5), (1.0, 1)] {
        both(&[rail(&[(0.0, 0.0), (l, 0.0)])], &[], |r| {
            let posts = r.boxes(0, 0, "post");
            let step = (l - POST) / spans as f64;
            let want: Vec<[f64; 2]> = (0..=spans)
                .map(|i| [step * i as f64, step * i as f64 + POST])
                .collect();
            same(&axis(&posts, 0), &want);
            assert!(step <= 1.2 + 1e-9);
            // 40 mm square, from the floor to the rail, which is 40 by 40 mm and ends at 1 m.
            same(&axis(&posts, 1), &vec![[-0.02, 0.02]; spans + 1]);
            same(&axis(&posts, 2), &vec![[0.0, 0.96]; spans + 1]);
            let rail = r.boxes(0, 0, "rail");
            same(&axis(&rail, 0), &[[0.0, l]]);
            same(&axis(&rail, 1), &[[-0.02, 0.02]]);
            same(&axis(&rail, 2), &[[0.96, 1.0]]);
            stands(&r.solids[0].cells, 0.0);
        });
    }
}

#[test]
fn balusters_are_as_few_as_the_gap_allows() {
    // One span with 1.2 m clear between two posts: ten bars leave 11 gaps of 98.2 mm; nine would leave 109 mm.
    both(&[rail(&[(0.0, 0.0), (1.28, 0.0)])], &[], |r| {
        assert_eq!(r.count(0, "post"), 3);
    });
    let mut wide = rail(&[(0.0, 0.0), (1.28, 0.0)]);
    wide.spacing = 1.5;
    both(&[wide], &[], |r| {
        let bars = r.boxes(0, 0, "baluster");
        let gap = (1.2 - 10.0 * BALUSTER) / 11.0;
        let want: Vec<[f64; 2]> = (0..10)
            .map(|i| POST + gap + (gap + BALUSTER) * i as f64)
            .map(|a| [a, a + BALUSTER])
            .collect();
        same(&axis(&bars, 0), &want);
        same(&axis(&bars, 1), &[[-0.006, 0.006]; 10]);
        same(&axis(&bars, 2), &[[0.0, 0.96]; 10]);
        stands(&r.solids[0].cells, 0.0);
    });
    // Exactly one gap between two posts needs none.
    both(&[rail(&[(0.0, 0.0), (0.18, 0.0)])], &[], |r| {
        assert_eq!((r.count(0, "post"), r.count(0, "baluster")), (2, 0));
    });
    both(&[rail(&[(0.0, 0.0), (0.181, 0.0)])], &[], |r| {
        assert_eq!((r.count(0, "post"), r.count(0, "baluster")), (2, 1));
    });
}

#[test]
fn every_infill() {
    let run = rail(&[(0.0, 0.0), (2.0, 0.0)]);
    for infill in Infill::ALL {
        assert_eq!(Infill::from_word(infill.name()), Some(infill));
        both(&[run.clone().with(infill)], &[], |r| {
            // Two spans of 980 mm, 940 mm clear.
            assert_eq!((r.count(0, "post"), r.count(0, "rail")), (3, 1));
            let (bars, sheets) = (r.count(0, "baluster"), r.count(0, "panel"));
            match infill {
                Infill::None => assert_eq!((bars, sheets), (0, 0)),
                // (940 - 100) / 112 = 7.5: eight bars to a span.
                Infill::Balusters => assert_eq!((bars, sheets), (16, 0)),
                // (960 - 100) / 112 = 7.7: eight bars over one another.
                Infill::Rails => {
                    assert_eq!((bars, sheets), (16, 0));
                    let first = &r.boxes(0, 0, "baluster")[..8];
                    same(&axis(first, 0), &[[0.04, 0.98]; 8]);
                    let gap = (0.96 - 8.0 * 0.012) / 9.0;
                    let up: Vec<[f64; 2]> = (0..8)
                        .map(|i| gap + (gap + 0.012) * f64::from(i))
                        .map(|a| [a, a + 0.012])
                        .collect();
                    same(&axis(first, 2), &up);
                }
                Infill::Panel => {
                    assert_eq!((bars, sheets), (0, 2));
                    let p = r.boxes(0, 0, "panel");
                    same(&axis(&p, 0), &[[0.04, 0.98], [1.02, 1.96]]);
                    same(&axis(&p, 1), &[[-0.006, 0.006]; 2]);
                    same(&axis(&p, 2), &[[0.0, 0.96]; 2]);
                }
            }
            stands(&r.solids[0].cells, 0.0);
        });
    }
    assert_eq!(Infill::from_word("glass"), None);
}

// ---- The rule registry ----

#[test]
fn the_largest_opening_of_a_guard_is_under_the_limit_of_every_profile() {
    let limits: Vec<f64> = rule_registry()
        .iter()
        .filter(|r| r.measure == Measure::Gap)
        .map(|r| {
            assert_eq!(r.cmp, Cmp::AtMost);
            r.limit.metres()
        })
        .collect();
    assert!(!limits.is_empty());
    let least = limits.iter().copied().fold(f64::INFINITY, f64::min);
    assert!(GAP < least);
    for l in (3..60).map(|i| f64::from(i) * 0.097) {
        for infill in [Infill::Balusters, Infill::Rails] {
            let r = railed(&[rail(&[(0.0, 0.0), (l, 0.0)]).with(infill)], &[], 30.0);
            let mut members = r.boxes(0, 0, "post");
            members.extend(r.boxes(0, 0, "baluster"));
            // Upright bars: along the run, with the posts. Level ones: up between the floor and the rail.
            let open = if infill == Infill::Balusters {
                widest(axis(&members, 0))
            } else {
                let mut up = axis(&r.boxes(0, 0, "baluster"), 2);
                up.extend([[0.0, 0.0], [0.96, 1.0]]);
                if up.len() == 2 {
                    continue;
                }
                widest(up)
            };
            assert!(open <= GAP + EPS && open < least, "{open} at {l}");
        }
    }
}

#[test]
fn a_railing_with_the_default_height_is_a_guard_where_36_in_is_asked_for() {
    let least = |profile: &str| {
        let rules = rule_registry();
        let row = rules
            .iter()
            .find(|r| r.measure == Measure::FloorGuard && &*r.profile == profile);
        row.map(|r| r.limit.metres()).unwrap()
    };
    both(&[rail(&[(0.0, 0.0), (3.0, 0.0)])], &[], |r| {
        // The checker takes the top of each cell of role `rail`: the lowest of them is the height of the guard.
        let low = r.solids[0]
            .role("rail")
            .map(|c| c.aabb().max.z)
            .fold(f64::INFINITY, f64::min);
        within(low, 1.0, EPS);
        assert!(low >= least("irc") && low < least("ibc"));
    });
}

// ---- Corners ----

#[test]
fn one_post_fills_a_corner() {
    both(&[rail(&[(0.0, 0.0), (2.0, 0.0), (2.0, 1.5)])], &[], |r| {
        // The corner post is 40 mm square about the vertex, made of two halves; three posts, and two, stand elsewhere.
        let cells = r.solids[0].role("post").cloned().collect::<Vec<_>>();
        let cut = Plane::through(V3::Z * 0.5, V3::Z);
        let area = Solid { cells }.section(&cut).area();
        let (a, b) = (r.boxes(0, 0, "post"), r.boxes(0, 1, "post"));
        // 2.0 m from the middle of the first to the vertex less 20 mm: two spans. 1.48 m: two.
        assert_eq!((a.len(), b.len()), (3, 3));
        within(area, 5.0 * POST * POST, 1e-6);
        same(&[a[2][0], b[0][0]], &[[1.98, 2.02], [-0.02, 0.02]]);
        // The rail is mitred over it.
        let rails: f64 = r.solids[0].role("rail").map(Cell::volume).sum();
        within(rails, 3.5 * POST * POST, 1e-6);
        stands(&r.solids[0].cells, 0.0);
    });
}

#[test]
fn a_closed_railing_has_a_post_at_every_corner() {
    both(&[rail_along(rect(2.0, 1.0))], &[], |r| {
        let halves = r.count(0, "post");
        // Eight halves at the corners, and one post in the middle of each long side.
        assert_eq!(halves, 8 + 2);
        assert_eq!(r.count(0, "rail"), 4);
        stands(&r.solids[0].cells, 0.0);
    });
}

#[test]
fn two_railings_that_meet_make_one_corner() {
    let a = rail(&[(0.0, 0.0), (2.0, 0.0)]);
    let b = rail(&[(2.0, 0.0), (2.0, 1.5)]);
    both(&[a, b], &[], |r| {
        let cells: Vec<Cell> = r.solids.iter().flat_map(|s| s.cells.clone()).collect();
        let rails: f64 = cells
            .iter()
            .filter(|c| &*c.tag.role == "rail")
            .map(Cell::volume)
            .sum();
        within(rails, 3.5 * POST * POST, 1e-6);
        stands(&cells, 0.0);
    });
}

// ---- Beside walls ----

#[test]
fn a_railing_between_two_walls_has_a_post_against_each() {
    let across = |x: f64| wall(&[(x, -1.0), (x, 1.0)], 0.2);
    let run = rail(&[(0.0, 0.0), (3.0, 0.0)]);
    both(&[run], &[across(0.0), across(3.0)], |r| {
        let posts = r.boxes(0, 0, "post");
        same(&[posts[0][0]], &[[0.1, 0.14]]);
        same(&[posts[posts.len() - 1][0]], &[[2.86, 2.9]]);
        same(&axis(&r.boxes(0, 0, "rail"), 0), &[[0.1, 2.9]]);
    });
}

#[test]
fn a_railing_goes_on_over_a_low_wall() {
    // A kerb 400 mm high and 200 mm thick across the middle of the run.
    let kerb = wall(&[(1.5, -1.0), (1.5, 1.0)], 0.2).from_to(0.0, 0.4);
    both(&[rail(&[(0.0, 0.0), (3.0, 0.0)])], &[kerb], |r| {
        // The rail runs through, in as many pieces as there are levels to stand on.
        same(
            &axis(&r.boxes(0, 0, "rail"), 0),
            &[[0.0, 1.4], [1.4, 1.6], [1.6, 3.0]],
        );
        let posts = r.boxes(0, 0, "post");
        let over: Vec<&Box3> = posts
            .iter()
            .filter(|b| b[0][0] > 1.399 && b[0][1] < 1.601)
            .collect();
        assert!(!over.is_empty() && over.iter().all(|b| (b[2][0] - 0.4).abs() < EPS));
        // No opening over it is wider than elsewhere.
        let mut row = axis(&posts, 0);
        row.extend(axis(&r.boxes(0, 0, "baluster"), 0));
        assert!(widest(row) <= GAP + EPS);
    });
}

#[test]
fn a_railing_in_a_wall_has_no_cells() {
    let r = railed(&[rail(&[(0.0, 0.0), (0.3, 0.0)])], &[], 0.0);
    assert!(!r.solids[0].cells.is_empty());
    // Along the inside of a wall that crosses it nothing is left of a short run.
    let across = wall(&[(0.15, -1.0), (0.15, 1.0)], 0.5);
    both(&[rail(&[(0.0, 0.0), (0.3, 0.0)])], &[across], |r| {
        assert!(r.solids[0].cells.is_empty());
    });
}

// ---- What is refused ----

#[test]
fn what_cannot_be_a_railing_is_refused() {
    let ask = |r: &Rail| {
        let p = plan(&[r.wall.clone()]);
        let spec = RailingSpec {
            run: &p.walls[0],
            infill: r.infill,
            post_spacing: r.spacing,
        };
        railing_solid(&spec, &p.joints[0], &[]).map_err(|e| e.code)
    };
    let run = rail(&[(0.0, 0.0), (3.0, 0.0)]);
    assert!(ask(&run).is_ok());
    let mut near = run.clone();
    near.spacing = 0.07;
    assert_eq!(ask(&near), Err(codes::E_RANGE));
    let mut low = run.clone();
    low.wall.top = 0.05;
    assert_eq!(ask(&low), Err(codes::E_RANGE));
    let mut thin = run.clone();
    thin.wall.thickness = 0.01;
    assert_eq!(ask(&thin), Err(codes::E_THIN));
}

// ---- Parts and faces ----

#[test]
fn parts_and_faces_of_a_railing() {
    both(&[rail(&[(0.0, 0.0), (2.0, 0.0), (2.0, 1.5)])], &[], |r| {
        let parts = r.solids[0].parts(MaterialId(7));
        let kinds: Vec<(u16, &str)> = parts.iter().map(|p| (p.piece, &*p.role)).collect();
        let roles = ["post", "rail", "baluster"];
        let want: Vec<(u16, &str)> = (0..2).flat_map(|i| roles.map(|r| (i, r))).collect();
        assert_eq!(kinds, want);
        assert!(parts.iter().all(|p| p.material == MaterialId(7)));
        let count: usize = parts.iter().map(|p| p.solid.cells.len()).sum();
        assert_eq!(count, r.solids[0].cells.len());
        let run = &r.plan.walls[0];
        let face = face_anchor(run, run.find_face("e1").unwrap(), 1.0).unwrap();
        assert_eq!(face.host, HostForm::None);
        close(face.extent.y, 1.0);
    });
}

// ---- The guard of a stair well ----

#[test]
fn the_guard_of_a_well_is_a_railing_along_the_run_the_stair_laid_out() {
    // Three sides of a well 1 m wide, 70 mm out from its edge, on a floor at 2.7 m (`stair_layout`).
    let ways = [(-0.57, 3.78), (-0.57, 1.0), (0.57, 1.0), (0.57, 3.78)];
    let run = |tops: [f64; 4]| RailRun {
        place: RailPlace::Well,
        carrier: Carrier::Posts,
        width: POST,
        path: ways
            .iter()
            .zip(tops)
            .map(|(p, top)| RailPoint {
                at: v(p.0, p.1),
                base: 2.7,
                top,
            })
            .collect(),
        closed: false,
    };
    // The stair stands at (5, 1) and climbs to the west.
    let frame = Frame {
        origin: V3::new(5.0, 1.0, 0.0),
        x: V3::Y,
        y: -V3::X,
        z: V3::Z,
    };
    let (path, [base, top]) = guard_path(&run([3.7; 4]), &frame).unwrap();
    assert_eq!((base, top), (2.7, 3.7));
    // Own x is north and own y is west.
    same_point(path.pts[0], v(5.0 - 3.78, 1.0 - 0.57));
    same_point(path.pts[2], v(5.0 - 1.0, 1.0 + 0.57));
    let mut guard = rail_along(path);
    guard.wall = guard.wall.from_to(base, top);
    both(&[guard], &[], |r| {
        assert_eq!(r.plan.walls[0].member.segs.len(), 3);
        stands(&r.solids[0].cells, 2.7);
        let tops = r.solids[0].role("rail").map(|c| c.aabb().max.z);
        tops.for_each(|z| within(z, 3.7, EPS));
    });
    // A rail that climbs is not this kind's business.
    assert!(guard_path(&run([3.7, 3.7, 3.7, 3.8]), &frame).is_none());
}

// ---- Any run ----

fn cases(n: u32) -> ProptestConfig {
    let set: Option<u32> = std::env::var("ORBIT_WALL_CASES")
        .ok()
        .and_then(|n| n.parse().ok());
    ProptestConfig {
        cases: set.unwrap_or(n),
        rng_seed: set.map_or(RngSeed::Fixed(12), |_| RngSeed::Random),
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

proptest! {
    #![proptest_config(cases(40))]

    /// `railed` checks K1 to K5 and that nothing shares volume with the walls. The members of a railing hold together.
    #[test]
    fn railings_of_any_shape_stand_and_have_no_wide_opening(
        (a, b) in (0.2..4.0f64, 0.2..4.0f64),
        turn in -120.0..120.0f64,
        spacing in 0.3..2.0f64,
        infill in prop::sample::select(Infill::ALL.to_vec()),
        (kerb, thick) in (0.1..1.5f64, 0.05..0.5f64),
        place in 0.0..1.0f64,
        degrees in 0.0..360.0f64,
    ) {
        let end = v(a, 0.0) + turned(v(b, 0.0), turn);
        let mut run = rail(&[(0.0, 0.0), (a, 0.0), (end.x, end.y)]).with(infill);
        run.spacing = spacing;
        // Alone.
        let r = railed(&[run.clone()], &[], degrees);
        stands(&r.solids[0].cells, 0.0);
        if infill == Infill::Balusters {
            for seg in 0..r.plan.walls[0].member.segs.len() {
                let mut row = axis(&r.boxes(0, seg, "post"), 0);
                row.extend(axis(&r.boxes(0, seg, "baluster"), 0));
                prop_assert!(widest(row) <= GAP + EPS);
            }
        }
        // And across a wall of any height.
        let x = place * a;
        // Not one that the second leg runs along or only grazes: that is a collision and no joint (4.6).
        if turn.abs() < 70.0 {
            let across = wall(&[(x, -9.0), (x, 9.0)], thick).from_to(0.0, kerb);
            railed(&[run], &[across], degrees);
        }
    }
}
