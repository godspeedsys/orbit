//! The measure of `floor.guard` (7.2): what stands along a floor's free edges and wells, how high, and where the drop asks
//! for it.

mod plan_support;

use std::sync::Arc;

use orbit_base::rules::rule_registry;
use orbit_core::ids::InstId;
use orbit_core::kinds::floor::{guard_row, guards, Ground, Guarded, Slab, WellEdges};
use orbit_core::kinds::plan::free_edges;
use orbit_core::kinds::stair::rail::Standing;
use orbit_core::kinds::EdgeRun;
use orbit_core::num::{Frame, V2};
use plan_support::*;
use proptest::prelude::*;

const INCH: f64 = 0.0254;
/// "Where the drop exceeds 30 in."
const DROP: f64 = 30.0 * INCH;
const TOP: f64 = 2.7;

fn deck(t: &Turn) -> Slab {
    Slab {
        inst: InstId(10),
        frame: Frame::WORLD,
        outline: vec![Arc::new(rect(0.0, 0.0, 8.0, 6.0, t))],
        top: TOP,
        thickness: 0.25,
    }
}

fn block(t: &Turn, x: (f64, f64), y: (f64, f64)) -> Vec<V2> {
    let ring = [(x.0, y.0), (x.1, y.0), (x.1, y.1), (x.0, y.1)];
    ring.iter().map(|p| t.of(v(p.0, p.1))).collect()
}

fn standing(t: &Turn, x: (f64, f64), y: (f64, f64), low: f64, high: f64) -> Standing {
    Standing {
        plan: block(t, x, y),
        low,
        high,
    }
}

fn all_free(s: &Slab) -> Vec<EdgeRun> {
    free_edges(&s.outline, (TOP, TOP + 0.9), &[], &[0.0, TOP])
}

fn least(found: &[Guarded]) -> f64 {
    found.iter().map(|g| g.height).fold(f64::INFINITY, f64::min)
}

fn length(found: &[Guarded], wanted: impl Fn(&Guarded) -> bool) -> f64 {
    let some = found.iter().filter(|g| wanted(g));
    some.map(|g| (g.to - g.from).length()).sum()
}

/// A parapet all round, 180 mm thick, inside the edge.
fn rim(t: &Turn, high: f64) -> Vec<Standing> {
    vec![
        standing(t, (0.0, 8.0), (0.0, 0.18), TOP, TOP + high),
        standing(t, (7.82, 8.0), (0.0, 6.0), TOP, TOP + high),
        standing(t, (0.0, 8.0), (5.82, 6.0), TOP, TOP + high),
        standing(t, (0.0, 0.18), (0.0, 6.0), TOP, TOP + high),
    ]
}

#[test]
fn a_bare_edge_is_unguarded_and_a_parapet_has_its_height() {
    for t in TURNS {
        let s = deck(&t);
        let free = all_free(&s);
        let bare = guards(&s, &free, &[], &[], &[], DROP);
        assert_eq!(least(&bare), 0.0);
        assert!((length(&bare, |_| true) - 28.0).abs() < 1e-6);
        assert!(bare.iter().all(|g| g.drop == f64::INFINITY));
        // Model C's 850 mm, which is under the 36 in of `irc`.
        let found = guards(&s, &free, &[], &rim(&t, 0.85), &[], DROP);
        assert!((least(&found) - 0.85).abs() < 1e-9 && least(&found) < 36.0 * INCH);
        assert!((length(&found, |_| true) - 28.0).abs() < 1e-6);
    }
}

#[test]
fn only_a_drop_of_more_than_30_inches_asks_for_a_guard() {
    let t = TURNS[2];
    let s = deck(&t);
    let free = all_free(&s);
    for (down, asked) in [
        (0.5, false),
        (DROP, false),
        (DROP + 0.001, true),
        (2.7, true),
    ] {
        let ground = Ground {
            plan: block(&t, (-5.0, 13.0), (-5.0, 11.0)),
            top: TOP - down,
        };
        let found = guards(&s, &free, &[], &[], &[ground], DROP);
        assert_eq!(!found.is_empty(), asked, "{down}");
        assert!(found.iter().all(|g| (g.drop - down).abs() < 1e-9));
    }
}

#[test]
fn a_terrace_beside_a_part_of_an_edge() {
    for t in TURNS {
        let s = deck(&t);
        let below = [
            Ground {
                plan: block(&t, (-5.0, 13.0), (-5.0, 11.0)),
                top: 0.0,
            },
            // 300 mm down, along the south edge from x = 2 to 5.
            Ground {
                plan: block(&t, (2.0, 5.0), (-3.0, 0.0)),
                top: TOP - 0.3,
            },
            // Something above the floor is nowhere to fall to.
            Ground {
                plan: block(&t, (-5.0, 13.0), (-5.0, 11.0)),
                top: 5.4,
            },
        ];
        let found = guards(&s, &all_free(&s), &[], &[], &below, DROP);
        assert!((length(&found, |_| true) - 25.0).abs() < 1e-6);
        assert!(found.iter().all(|g| (g.drop - 2.7).abs() < 1e-9));
    }
}

#[test]
fn what_is_within_100_mm_of_the_edge_counts() {
    let t = TURNS[2];
    let s = deck(&t);
    let south: Vec<EdgeRun> = all_free(&s).into_iter().filter(|r| r.edge == 0).collect();
    for (off, counts) in [
        (0.0, true),
        (0.05, true),
        (0.1, true),
        (0.102, false),
        (0.5, false),
    ] {
        for y in [(off, off + 0.04), (-off - 0.04, -off)] {
            let rail = standing(&t, (0.0, 8.0), y, TOP, TOP + 1.0);
            let found = guards(&s, &south, &[], &[rail], &[], DROP);
            assert_eq!((least(&found) - 1.0).abs() < 1e-9, counts, "{off} {y:?}");
        }
    }
}

#[test]
fn a_gap_in_the_rail_is_found_and_the_corner_of_a_guard_is_not_one() {
    for t in TURNS {
        let s = deck(&t);
        let south: Vec<EdgeRun> = all_free(&s).into_iter().filter(|r| r.edge == 0).collect();
        // 50 mm back from the edge and from the two corners, with 1 m missing in the middle.
        let rail = |x: (f64, f64)| standing(&t, x, (0.05, 0.09), TOP, TOP + 1.0);
        let whole = guards(&s, &south, &[], &[rail((0.05, 7.95))], &[], DROP);
        assert!((least(&whole) - 1.0).abs() < 1e-9, "{whole:?}");
        let found = guards(
            &s,
            &south,
            &[],
            &[rail((0.05, 3.0)), rail((4.0, 7.95))],
            &[],
            DROP,
        );
        assert_eq!(least(&found), 0.0);
        // The 100 mm are square to the edge, so the gap is as wide as it is drawn.
        let open = length(&found, |g| g.height == 0.0);
        assert!((open - 1.0).abs() < 1e-6, "{open}");
    }
}

#[test]
fn glazing_on_a_sill_wall_reaches_to_its_own_head() {
    let t = TURNS[0];
    let s = deck(&t);
    let south: Vec<EdgeRun> = all_free(&s).into_iter().filter(|r| r.edge == 0).collect();
    let sill = standing(&t, (0.0, 8.0), (0.0, 0.3), TOP, TOP + 0.5);
    let glass = |low: f64| standing(&t, (0.0, 8.0), (0.1, 0.15), TOP + low, TOP + 2.4);
    let height = |things: &[Standing]| least(&guards(&s, &south, &[], things, &[], DROP));
    assert!((height(&[sill.clone()]) - 0.5).abs() < 1e-9);
    assert!((height(&[glass(0.5), sill.clone()]) - 2.4).abs() < 1e-9);
    // A window band that starts 700 mm above the sill guards nothing.
    assert!((height(&[glass(1.2), sill]) - 0.5).abs() < 1e-9);
    // Nor does a wall of the storey below.
    let under = standing(&t, (0.0, 8.0), (0.0, 0.3), 0.0, TOP - 0.25);
    assert_eq!(height(&[under]), 0.0);
}

#[test]
fn a_low_wall_beside_a_well_is_measured() {
    // What 7.7 leaves to this rule: the stair builds no guard where a wall stands beside its well, however low.
    for t in TURNS {
        let s = deck(&t);
        let ring = block(&t, (2.0, 3.0), (1.0, 4.0));
        let arrival = Some((t.of(v(2.0, 4.0)), t.of(v(3.0, 4.0))));
        let rail = |x, y| standing(&t, x, y, TOP, TOP + 1.0);
        let low_wall = standing(&t, (1.8, 2.0), (0.0, 5.0), 0.0, TOP + 0.4);
        let things = [
            rail((2.95 + 0.1, 3.09), (0.95, 4.0)),
            rail((1.95, 3.09), (0.91, 0.95)),
            low_wall,
        ];
        for ring in [ring.clone(), ring.iter().rev().copied().collect()] {
            let well = WellEdges {
                outline: ring,
                arrival,
            };
            let found = guards(&s, &[], &[well], &things, &[], DROP);
            // The arrival edge is open and not asked about: 3 + 1 + 3 m.
            assert!((length(&found, |_| true) - 7.0).abs() < 1e-6, "{}", t.name);
            assert!((least(&found) - 0.4).abs() < 1e-9);
            let low = length(&found, |g| g.height < 0.5);
            assert!((low - 3.0).abs() < 0.11, "{low}");
        }
        let well = WellEdges {
            outline: ring,
            arrival: None,
        };
        let found = guards(&s, &[], &[well], &things, &[], DROP);
        assert_eq!(least(&found), 0.0);
    }
}

#[test]
fn a_floor_without_a_free_edge_has_nothing_to_measure() {
    let t = TURNS[0];
    let m = members(&[shell(1, -0.2, -0.2, 8.4, 6.4).top(5.4)], &t);
    let s = deck(&t);
    let free = free_edges(&s.outline, (TOP, TOP + 0.9), &m, &[0.0, TOP]);
    assert_eq!(free, []);
    assert_eq!(guards(&s, &free, &[], &[], &[], DROP), []);
}

// ---- Gaps ----

fn south_of(s: &Slab) -> Vec<EdgeRun> {
    all_free(s).into_iter().filter(|r| r.edge == 0).collect()
}

#[test]
fn a_gap_is_as_wide_as_it_is_drawn_and_one_over_100_mm_is_one() {
    for t in TURNS {
        let s = deck(&t);
        for (gap, bare) in [
            (0.05, false),
            (0.1, false),
            (0.12, true),
            (0.18, true),
            (0.29, true),
            (0.5, true),
        ] {
            let rail = |x| standing(&t, x, (0.05, 0.09), TOP, TOP + 1.0);
            let rails = [rail((0.0, 3.0)), rail((3.0 + gap, 8.0))];
            let found = guards(&s, &south_of(&s), &[], &rails, &[], DROP);
            let open = length(&found, |g| g.height == 0.0);
            let want = if bare { gap } else { 0.0 };
            assert!((open - want).abs() < 1e-6, "{}: {gap} gives {open}", t.name);
        }
    }
}

#[test]
fn a_gap_that_is_low_for_a_part_is_measured_whole() {
    // 80 mm with nothing and 80 mm with a kerb: neither alone is a gap, and together they are 160 mm.
    let t = TURNS[2];
    let s = deck(&t);
    let thing = |x, high| standing(&t, x, (0.0, 0.05), TOP, TOP + high);
    let height = |kerb: f64| {
        let things = [
            thing((0.0, 3.0), 1.0),
            thing((3.08, 3.08 + kerb), 0.3),
            thing((3.08 + kerb, 8.0), 1.0),
        ];
        guards(&s, &south_of(&s), &[], &things, &[], DROP)
    };
    let found = height(0.08);
    // The part with nothing is 80 mm wide between the rail and the kerb: it is as high as the kerb.
    assert!((least(&found) - 0.3).abs() < 1e-9);
    assert!((length(&found, |g| g.height < 0.9) - 0.16).abs() < 1e-6);
    // With 20 mm of kerb the whole is 100 mm, which is none.
    assert!((least(&height(0.02)) - 1.0).abs() < 1e-9);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, failure_persistence: None, ..ProptestConfig::default() })]

    /// Things of random heights along an edge, over ground in random pieces. For a guard height of 0.9 m the edge lacks
    /// one along every stretch of more than 100 mm where nothing that high stands: worked out here on a grid of 10 mm.
    #[test]
    fn an_edge_lacks_a_guard_along_every_stretch_over_100_mm(
        things in prop::collection::vec((0usize..780, 5usize..300, 0usize..3), 0..9),
        cuts in prop::collection::vec(1usize..799, 0..4),
        turn in 0usize..4,
    ) {
        let t = TURNS[turn];
        let s = deck(&t);
        let heights = [0.3, 0.9, 1.1];
        let mut high = [false; 800];
        let mut standing_there = Vec::new();
        for (from, long, h) in &things {
            let to = (from + long).min(800);
            let x = (*from as f64 / 100.0, to as f64 / 100.0);
            standing_there.push(standing(&t, x, (0.02, 0.06), TOP, TOP + heights[*h]));
            if *h > 0 {
                high[*from..to].iter_mut().for_each(|c| *c = true);
            }
        }
        let mut want = 0usize;
        let mut at = 0;
        while at < 800 {
            let run = high[at..].iter().take_while(|h| **h == high[at]).count();
            if !high[at] && run > 10 {
                want += run;
            }
            at += run;
        }
        let mut ends = cuts.clone();
        ends.extend([0, 800]);
        ends.sort();
        let ground: Vec<Ground> = ends
            .windows(2)
            .filter(|w| w[1] > w[0])
            .map(|w| Ground {
                plan: block(&t, (w[0] as f64 / 100.0, w[1] as f64 / 100.0), (-3.0, 0.0)),
                top: 0.0,
            })
            .collect();
        let found = guards(&s, &south_of(&s), &[], &standing_there, &ground, DROP);
        prop_assert!((length(&found, |_| true) - 8.0).abs() < 1e-6);
        let low = length(&found, |g| g.height < 0.9 - 1e-6);
        prop_assert!((low - want as f64 / 100.0).abs() < 1e-5, "{} and not {}", low, want as f64 / 100.0);
    }
}

// ---- The rule ----

#[test]
fn the_row_of_floor_guard() {
    let t = TURNS[2];
    let s = deck(&t);
    // (profile, the height of the parapet, whether it holds): 36 in under `irc`, 42 in under `ibc`.
    for (profile, high, holds) in [
        ("irc", 36.0 * INCH, true),
        ("irc", 0.85, false),
        ("irc", 1.0, true),
        ("ibc", 1.0, false),
        ("ibc", 42.0 * INCH, true),
        ("ibc", 1.1, true),
    ] {
        let found = guards(&s, &all_free(&s), &[], &rim(&t, high), &[], DROP);
        let row = guard_row(s.inst, profile, &found).unwrap();
        assert_eq!(
            (&*row.rule, row.subject, row.holds),
            ("floor.guard", s.inst, holds),
            "{profile} {high}"
        );
        assert!((row.measured.unwrap() - high).abs() < 1e-9);
        assert!(
            row.message.contains(&format!("{high:.3} m")),
            "{}",
            row.message
        );
        // The checker compares the number with the same limit.
        let rule = rule_registry()
            .into_iter()
            .find(|r| &*r.id == "floor.guard" && &*r.profile == profile)
            .unwrap();
        assert_eq!(row.measured.unwrap() >= rule.limit.metres() - 1e-6, holds);
    }
    // No profile, no rule.
    assert_eq!(guard_row(s.inst, "none", &[]), None);
    // A slab on the ground has no edge that needs a guard.
    let ground = Ground {
        plan: block(&t, (-5.0, 13.0), (-5.0, 11.0)),
        top: TOP - 0.2,
    };
    let row = guard_row(
        s.inst,
        "irc",
        &guards(&s, &all_free(&s), &[], &[], &[ground], DROP),
    )
    .unwrap();
    assert_eq!((row.holds, row.measured), (true, None));
}

#[test]
fn a_wall_too_low_beside_a_well_fails_the_rule_and_says_where() {
    // The stair leaves its guard out beside a wall, however low (7.7, `N-GUARD-OMIT`). This is what reports the wall.
    let t = TURNS[0];
    let s = deck(&t);
    let well = |arrival| WellEdges {
        outline: block(&t, (2.0, 3.0), (1.0, 4.0)),
        arrival,
    };
    let arrival = Some((v(2.0, 4.0), v(3.0, 4.0)));
    let things = |wall: f64| {
        [
            standing(&t, (3.05, 3.09), (0.91, 4.0), TOP, TOP + 1.0),
            standing(&t, (1.95, 3.09), (0.91, 0.95), TOP, TOP + 1.0),
            standing(&t, (1.8, 2.0), (0.0, 5.0), 0.0, TOP + wall),
        ]
    };
    let row = |wall, arrival| {
        let found = guards(&s, &[], &[well(arrival)], &things(wall), &[], DROP);
        guard_row(s.inst, "irc", &found).unwrap()
    };
    let low = row(0.4, arrival);
    assert!(!low.holds);
    assert!((low.measured.unwrap() - 0.4).abs() < 1e-9);
    assert!(
        low.message.contains("0.400 m high") && low.message.contains("(2.000 m, "),
        "{}",
        low.message
    );
    assert!(row(1.2, arrival).holds);
    // With `well_guard: none` round a hatch nothing stands on the fourth side.
    let open = row(1.2, None);
    assert!(
        !open.holds && open.message.contains("nothing stands there"),
        "{}",
        open.message
    );
}
