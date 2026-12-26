//! Properties of level plans and rooms over random houses: regions and floors do not overlap, lie inside what the walls
//! enclose, and leave nothing of it out; nothing depends on how the plan is turned.

mod plan_support;

use orbit_core::ids::InstId;
use orbit_core::kernel::{Region2, Solid};
use orbit_core::kinds::plan::{level_plan, rooms, LevelInput, RoomInput};
use orbit_core::kinds::PlanMember;
use orbit_core::num::V2;
use orbit_core::value::Path2;
use plan_support::*;
use proptest::prelude::*;

/// A house of `nx` by `ny` cells between grid lines: partitions on some of the lines' stretches, 200 mm and centred, with
/// or without a top, and a shell round it.
#[derive(Clone, Debug)]
struct House {
    xs: Vec<f64>,
    ys: Vec<f64>,
    /// for each inner stretch of a grid line: no wall, one without a top, one with
    upright: Vec<Vec<u8>>,
    level: Vec<Vec<u8>>,
    turn: (f64, f64, f64),
}

fn house() -> impl Strategy<Value = House> {
    let lines = || {
        prop::collection::vec(1.2f64..4.0, 1..4).prop_map(|steps| {
            let mut at = 0.0;
            let mut out = vec![0.0];
            for s in steps {
                at += (s * 100.0).round() / 100.0;
                out.push(at);
            }
            out
        })
    };
    (
        lines(),
        lines(),
        (0.0f64..6.3, -50.0f64..50.0, -50.0f64..50.0),
    )
        .prop_flat_map(|(xs, ys, turn)| {
            let (nx, ny) = (xs.len() - 1, ys.len() - 1);
            let grid =
                |a: usize, b: usize| prop::collection::vec(prop::collection::vec(0u8..3, b), a);
            (grid(nx - 1, ny), grid(ny - 1, nx)).prop_map(move |(upright, level)| House {
                xs: xs.clone(),
                ys: ys.clone(),
                upright,
                level,
                turn,
            })
        })
}

impl House {
    fn turn(&self) -> Turn {
        Turn {
            name: "random",
            by: self.turn.0,
            to: V2::new(self.turn.1, self.turn.2),
        }
    }

    fn size(&self) -> (f64, f64) {
        (*self.xs.last().unwrap(), *self.ys.last().unwrap())
    }

    /// The shell's inside faces are on the outermost grid lines.
    fn members(&self) -> Vec<PlanMember> {
        let (w, d) = self.size();
        let mut all = vec![shell(1, -0.2, -0.2, w + 0.4, d + 0.4).top(3.6)];
        let mut n = 2;
        let mut add = |from: (f64, f64), to: (f64, f64), kind: u8| {
            if kind > 0 {
                let p = wall(n, &[from, to]);
                all.push(if kind == 2 { p.top(3.6) } else { p });
                n += 1;
            }
        };
        for (i, col) in self.upright.iter().enumerate() {
            for (j, kind) in col.iter().enumerate() {
                add(
                    (self.xs[i + 1], self.ys[j]),
                    (self.xs[i + 1], self.ys[j + 1]),
                    *kind,
                );
            }
        }
        for (j, row) in self.level.iter().enumerate() {
            for (i, kind) in row.iter().enumerate() {
                add(
                    (self.xs[i], self.ys[j + 1]),
                    (self.xs[i + 1], self.ys[j + 1]),
                    *kind,
                );
            }
        }
        members(&all, &self.turn())
    }

    /// The number of places the cells fall into when a stretch with a wall of `closes` divides them.
    fn places(&self, closes: impl Fn(u8) -> bool) -> usize {
        let (nx, ny) = (self.xs.len() - 1, self.ys.len() - 1);
        let mut of: Vec<usize> = (0..nx * ny).collect();
        let mut join = |a: usize, b: usize| {
            let (a, b) = (of[a], of[b]);
            of.iter_mut().filter(|g| **g == a).for_each(|g| *g = b);
        };
        for i in 0..nx {
            for j in 0..ny {
                if i + 1 < nx && !closes(self.upright[i][j]) {
                    join(i * ny + j, (i + 1) * ny + j);
                }
                if j + 1 < ny && !closes(self.level[j][i]) {
                    join(i * ny + j, i * ny + j + 1);
                }
            }
        }
        of.sort();
        of.dedup();
        of.len()
    }
}

fn region(paths: &[&Path2]) -> Region2 {
    let mut out = Region2::default();
    for p in paths {
        out.pieces.extend(Region2::from_path(p).unwrap().pieces);
    }
    out
}

/// Disjoint, inside `within` to `slack` square metres.
fn apart(paths: &[&Path2], within: &Path2, slack: f64) -> Result<f64, TestCaseError> {
    let mut sum = 0.0;
    for (i, p) in paths.iter().enumerate() {
        sum += area_of(p);
        for q in paths.iter().skip(i + 1) {
            let shared = region(&[p]).intersect(&region(&[q])).area();
            prop_assert!(shared < slack, "{shared} m2 in two regions");
        }
    }
    let out = region(paths).subtract(&region(&[within])).area();
    prop_assert!(out < slack, "{out} m2 outside");
    Ok(sum)
}

fn check(h: &House) -> Result<(), TestCaseError> {
    const SLACK: f64 = 1e-3;
    let t = h.turn();
    let m = h.members();
    let (w, d) = h.size();
    let inner = rect(0.0, 0.0, w, d, &t);
    let outer = rect(-0.2, -0.2, w + 0.4, d + 0.4, &t);

    // The floor above: one region for each place that walls with a written top close.
    let up = level_plan(&LevelInput {
        level: LOFT,
        elevation: 2.7,
        storeys: &[0.0, 2.7],
        members: &m,
        openings: &[],
        floors: &[auto(900, 2.7)],
    });
    prop_assert_eq!(&up.problems, &[]);
    let regions: Vec<&Path2> = up.plan.regions.iter().map(|r| &*r.outline).collect();
    apart(&regions, &inner, SLACK)?;
    let deck: Vec<&Path2> = up.plan.floors.iter().map(|f| &*f.1).collect();
    apart(&deck, &inner, SLACK)?;
    prop_assert_eq!(regions.len(), h.places(|k| k == 2));
    for (inst, _) in &up.plan.interior {
        let of = m.iter().find(|x| x.inst == *inst).unwrap();
        prop_assert!(of.top.is_none(), "a wall with a stated top is covered");
    }

    // The slab on the ground is the whole house, to its outer faces, in one piece.
    let down = level_plan(&LevelInput {
        level: GROUND,
        elevation: 0.0,
        storeys: &[0.0, 2.7],
        members: &m,
        openings: &[],
        floors: &[auto(900, 0.0)],
    });
    prop_assert_eq!(&down.problems, &[]);
    let regions: Vec<&Path2> = down.plan.regions.iter().map(|r| &*r.outline).collect();
    apart(&regions, &outer, SLACK)?;
    let slab: Vec<&Path2> = down.plan.floors.iter().map(|f| &*f.1).collect();
    let sum = apart(&slab, &outer, SLACK)?;
    prop_assert!(
        (sum - area_of(&outer)).abs() < SLACK,
        "{} of {}",
        sum,
        area_of(&outer)
    );
    prop_assert!(down.plan.free_edges[0].1.is_empty());

    // Rooms: every wall closes them, and what no wall stands on belongs to one.
    let r = rooms(&RoomInput {
        level: GROUND,
        elevation: 0.0,
        storeys: &[0.0, 2.7],
        members: &m,
        openings: &[],
        obstacles: &[],
        boundaries: &[],
    });
    prop_assert_eq!(r.pieces.len(), h.places(|k| k > 0));
    let paths: Vec<&Path2> = r.pieces.iter().map(|p| &*p.outline).collect();
    let sum = apart(&paths, &inner, SLACK)?;
    let mut strips = Region2::default();
    for s in m.iter().skip(1).flat_map(|m| &m.segs) {
        let strip = Path2 {
            pts: s.strip.clone(),
            closed: true,
            fixed: vec![true; 4],
            labels: vec![None; 4],
            ..Path2::default()
        };
        strips = strips.union(&Region2::from_path(&strip).unwrap());
    }
    let walls = strips.intersect(&region(&[&inner])).area();
    // Ends that were drawn on fill corners that the strips themselves leave open: 100 mm by 100 mm each.
    let joints = 0.01 * 2.0 * m.len() as f64;
    prop_assert!(sum <= w * d - walls + SLACK && sum >= w * d - walls - joints - SLACK);
    for p in &r.pieces {
        prop_assert!(p.leak.is_none() && p.bounded_by.iter().all(|i| *i != InstId(900)));
    }
    // Everything is something a slab can be.
    for p in deck.iter().chain(&slab).chain(&paths) {
        prop_assert!(Solid::prism(p, 0.0, 0.25).is_ok());
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn regions_are_disjoint_and_inside_the_walls(h in house()) {
        check(&h)?;
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 4000, max_shrink_iters: 2000, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    #[ignore = "a sweep of a minute or more"]
    fn regions_are_disjoint_and_inside_the_walls_sweep(h in house()) {
        check(&h)?;
    }
}

#[test]
fn the_same_input_gives_the_same_plan() {
    let t = TURNS[3];
    let m = members(
        &[
            shell(1, 0.0, 0.0, 8.0, 6.0).top(3.6),
            wall(2, &[(5.0, 0.2), (5.0, 5.8)]),
        ],
        &t,
    );
    let solve = || on_loft(&m, &[], &[auto(10, 2.7)]);
    assert_eq!(solve(), solve());
}

/// Houses that the sweep found: where three cuts meet, corners came apart by a few lattice steps, and the outline was torn,
/// had a slit in it, or was refused.
#[test]
fn houses_whose_corners_come_apart() {
    let house = |xs: &[f64], ys: &[f64], upright: &[&[u8]], level: &[&[u8]], turn| House {
        xs: xs.to_vec(),
        ys: ys.to_vec(),
        upright: upright.iter().map(|c| c.to_vec()).collect(),
        level: level.iter().map(|c| c.to_vec()).collect(),
        turn,
    };
    for h in [
        house(
            &[0.0, 2.31, 6.0600000000000005],
            &[0.0, 1.34, 5.3, 9.02],
            &[&[1, 0, 2]],
            &[&[2, 1], &[2, 0]],
            (3.5150952524433263, 9.50815323427279, -16.581003899816913),
        ),
        house(
            &[0.0, 2.74, 3.9400000000000004],
            &[0.0, 3.18, 4.38, 7.18],
            &[&[1, 2, 0]],
            &[&[2, 0], &[2, 0]],
            (6.059728707306944, -15.574932063088143, 47.069962436110465),
        ),
        house(
            &[0.0, 1.2, 3.5700000000000003],
            &[0.0, 3.36, 5.82, 8.56],
            &[&[0, 0, 0]],
            &[&[0, 0], &[0, 0]],
            (4.7680644932216545, -46.19241654663965, 17.847718547130324),
        ),
        house(
            &[0.0, 1.42, 3.9499999999999997, 6.76],
            &[0.0, 3.53, 5.35],
            &[&[0, 2], &[0, 0]],
            &[&[2, 0, 0]],
            (3.7316261059358267, 45.9098457900299, -14.12838489261469),
        ),
        house(
            &[0.0, 3.53, 5.81, 8.379999999999999],
            &[0.0, 3.84],
            &[&[2], &[2]],
            &[],
            (0.9639556536590829, 8.489488004824459, 16.179069881702112),
        ),
        house(
            &[0.0, 1.48, 5.220000000000001, 7.080000000000001],
            &[0.0, 3.64, 5.63, 9.27],
            &[&[0, 0, 2], &[0, 1, 1]],
            &[&[0, 0, 2], &[0, 1, 1]],
            (2.562383592419839, 3.3743819529799275, 31.11362260989364),
        ),
        house(
            &[0.0, 1.84, 3.04, 6.5],
            &[0.0, 1.34, 4.66, 7.640000000000001],
            &[&[0, 1, 0], &[0, 1, 1]],
            &[&[0, 1, 2], &[2, 1, 1]],
            (4.84061852670953, -2.3385438885258103, 5.767549582807681),
        ),
    ] {
        check(&h).unwrap();
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, failure_persistence: None, ..ProptestConfig::default() })]

    /// One opening down to the floor in the outer wall of one room: the room is not one, and the leak is as wide as it.
    #[test]
    fn a_leak_is_as_wide_as_the_opening(
        (w, d) in (4.0f64..9.0, 4.0f64..9.0),
        side in 0usize..4,
        (at, wide) in (0.0f64..1.0, 0.05f64..2.5),
        (by, x, y) in (0.0f64..6.3, -50.0f64..50.0, -50.0f64..50.0),
    ) {
        let t = Turn { name: "random", by, to: V2::new(x, y) };
        let m = members(&[shell(1, 0.0, 0.0, w, d).top(3.6)], &t);
        let along = if side % 2 == 0 { w } else { d };
        let from = 0.3 + at * (along - 0.6 - wide);
        let opening = orbit_core::kinds::plan::MemberOpening {
            member: InstId(1),
            seg: side as u32,
            from,
            to: from + wide,
            bottom: 0.0,
            top: Some(2.1),
        };
        let r = rooms(&RoomInput {
            level: GROUND,
            elevation: 0.0,
            storeys: &[0.0, 2.7],
            members: &m,
            openings: &[opening],
            obstacles: &[],
            boundaries: &[],
        });
        prop_assert_eq!(r.pieces.len(), 1);
        let (a, b) = r.pieces[0].leak.unwrap();
        prop_assert!(((b - a).length() - wide).abs() < 1e-5, "{} {}", (b - a).length(), wide);
        let inside = (w - 0.4) * (d - 0.4);
        let area = area_of(&r.pieces[0].outline);
        prop_assert!(area > inside - 1e-3 && area < inside + 0.2 * wide + 1e-3);
    }
}
