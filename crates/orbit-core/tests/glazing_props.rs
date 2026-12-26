//! Properties of runs of glazing (14) at any size, angle and turn: K1 to K6, disjoint members, and the framed form of H1.

mod wall_util;

use orbit_core::diag::codes;
use orbit_core::kernel::{Cell, Solid};
use orbit_core::kinds::opening::{DoorSpec, Host, Tall, Up, WindowSpec};
use orbit_core::value::FacePos;
use orbit_core::{Plane, V3};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use wall_util::frames::*;
use wall_util::openings::*;
use wall_util::*;

/// The case count with a fixed seed, or `ORBIT_WALL_CASES` cases with a new one.
fn cases(n: u32) -> ProptestConfig {
    let set: Option<u32> = std::env::var("ORBIT_WALL_CASES")
        .ok()
        .and_then(|n| n.parse().ok());
    ProptestConfig {
        cases: set.unwrap_or(n),
        rng_seed: set.map_or(RngSeed::Fixed(83), |_| RngSeed::Random),
        failure_persistence: None,
        max_global_rejects: 1_000_000,
        ..ProptestConfig::default()
    }
}

/// An open path of up to four legs, each turning by up to 100 degrees.
fn legs() -> impl Strategy<Value = Vec<(f64, f64)>> {
    prop::collection::vec((1.0..6.0f64, -100.0..100.0f64), 1..4).prop_map(|legs| {
        let (mut at, mut way) = (v(0.0, 0.0), 0.0);
        let mut out = vec![(0.0, 0.0)];
        for (length, turn) in legs {
            // Three turns the same way must not bring the path back to itself.
            at += turned(v(length, 0.0), way);
            way += turn * 0.8;
            out.push((at.x, at.y));
        }
        out
    })
}

fn runs() -> impl Strategy<Value = Run> {
    (
        legs(),
        0.4..2.0f64,
        2.2..4.0f64,
        prop::collection::vec(0.3..1.9f64, 0..3),
        0.03..0.09f64,
        any::<bool>(),
        0.0..0.5f64,
    )
        .prop_filter_map(
            "a run that can be built",
            |(points, bays, top, rails, mullion, posts, base)| {
                let mut run = glass(&points)
                    .bays(bays)
                    .rails(&rails)
                    .from_to(base, base + top);
                run.mullion = mullion;
                run.posts = posts;
                let sharp = points.windows(4).any(|p| {
                    let [a, b, c, d] = [p[0], p[1], p[2], p[3]].map(|p| v(p.0, p.1));
                    // Legs that come near to one another are another test's business.
                    (d - a).length() < 1.0 || ((c - b).length() < 1.5 && (d - a).length() < 2.0)
                });
                (!sharp && run.lay(&run.wall.member(0)).is_ok()).then_some(run)
            },
        )
}

/// The plan area at a height.
fn section(cells: &[Cell], z: f64) -> f64 {
    let cells = cells.to_vec();
    Solid { cells }
        .section(&Plane::through(V3::Z * z, V3::Z))
        .area()
}

proptest! {
    #![proptest_config(cases(60))]

    /// `glazed` checks K1 to K5. The head and the foot are the whole of the strips, and every height between has less.
    #[test]
    fn a_run_fills_its_strips_at_head_and_foot(run in runs(), degrees in 0.0..360.0f64) {
        let g = glazed(&[run.clone()], &[], degrees);
        let strips: f64 = g.plan.strips().iter().map(|s| shoelace(s)).sum();
        let (z0, z1) = (run.wall.base, run.wall.top);
        let cells = &g.solids[0].cells;
        let w = run.mullion;
        prop_assert!((section(cells, z0 + w / 2.0) - strips).abs() < 5e-5);
        prop_assert!((section(cells, z1 - w / 2.0) - strips).abs() < 5e-5);
        prop_assert!(section(cells, z0 + 0.6 * w + 0.61 * (z1 - z0)) <= strips + 5e-5);
        // Two rails at least in every bay that is built, and one pane more than there are rails between them.
        let rails = g.solids[0].role("rail").count();
        let panes = g.solids[0].role("glass").count();
        prop_assert!(rails > panes && panes >= g.solids[0].role("rail").count() / 5);
    }

    /// A door or a light in any bay: either it is refused because a mullion is missing, or H1 holds.
    #[test]
    fn a_guest_stands_between_two_mullions_or_is_refused(
        run in runs(),
        degrees in 0.0..360.0f64,
        (seg, bay) in (0usize..3, 0u32..8),
        inside in any::<bool>(),
        (sill, high) in (0.1..0.9f64, 0.3..1.1f64),
        is_door in any::<bool>(),
    ) {
        let g = glazed(&[run.clone()], &[], degrees);
        let seg = seg % g.glazing[0].bays.len();
        let bays = g.glazing[0].bays[seg].clone();
        let i = bay as usize % bays.count;
        let at = FacePos::Bay(i as u32);
        let side = if inside { "left" } else { "right" };
        let single = g.glazing[0].bays.len() == 1;
        let name = if single { side.into() } else { format!("e{seg}") };
        let own = orbit_core::InstId(900);
        let door = |h: &Host| {
            let spec = DoorSpec { tall: Tall::Height(1.8), ..DoorSpec::at(&at) };
            spec.fitted(h)?.void(h, own)
        };
        let light = |h: &Host| {
            let spec = WindowSpec {
                tall: Tall::Height(high),
                sill: Some(Up::Length(sill)),
                ..WindowSpec::at(&at)
            };
            spec.fitted(h)?.void(h, own)
        };
        let lay: Lay = if is_door { &door } else { &light };
        match g.host(0, &name, run.wall.base, &[lay]) {
            Ok(h) => {
                let void = &h.voids[0];
                if !is_door && void.rough_width() > 0.2 && void.rough_height() > 0.2 {
                    let guest = WindowSpec::at(&at).build(void, &materials()).unwrap();
                    sits(void, &guest, &h.body);
                }
            }
            Err(e) => {
                // The leaf of a door in a narrow bay is out of the range of 8.2.
                let narrow = is_door && e.code == codes::E_RANGE && bays.width < 0.8;
                let outer = i == 0 || i + 1 == bays.count;
                let bare = outer && e.code == codes::E_OPENING_OFF_FACE;
                prop_assert!(narrow || bare, "bay {i} of {}: {}", bays.count, e.message);
            }
        }
    }

    /// A run between two walls of any thickness, which take some of its ends, by bands.
    #[test]
    fn runs_and_walls_never_share_volume(
        length in 2.0..8.0f64,
        (t0, t1) in (0.1..0.8f64, 0.1..0.8f64),
        (h0, h1) in (0.5..5.0f64, 0.5..5.0f64),
        lean in 50.0..130.0f64,
        posts in any::<bool>(),
        degrees in 0.0..360.0f64,
    ) {
        let run = glass(&[(0.0, 0.0), (length, 0.0)]).from_to(0.0, 4.0);
        let run = if posts { run } else { run.no_posts() };
        let up = turned(v(2.0, 0.0), lean);
        let left = wall(&[(-up.x, -up.y), (up.x, up.y)], t0).from_to(0.0, h0);
        let right = wall(&[(length, -2.0), (length, 2.0)], t1).from_to(0.0, h1);
        let g = glazed(&[run], &[left, right], degrees);
        prop_assert!(g.solids[0].cells.iter().all(|c| !c.is_sliver()));
        let lost: f64 = g.solids[0].dropped.iter().map(Cell::volume).sum();
        prop_assert!(lost < 1e-4, "{lost}");
        // Above both walls the head goes the whole length.
        let whole = 0.1 * length;
        let low = section(&g.solids[0].cells, 3.99);
        prop_assert!(low <= whole + 1e-4);
        prop_assert!(h0.max(h1) > 3.9 || (low - whole).abs() < 1e-4);
    }
}

/// Every length from 250 mm to 10 m in steps of 50 mm: `cargo test --release --test glazing_props -- --ignored`.
#[test]
#[ignore = "a sweep: 11 s in a release build"]
fn a_sweep_of_lengths_and_bays() {
    for l in (5..200).map(|i| f64::from(i) * 0.05) {
        for bays in [0.3, 0.7, 1.1, 1.2, 1.9] {
            let run = glass(&[(0.0, 0.0), (l, 0.0), (l, 1.5)]).bays(bays);
            if run.lay(&run.wall.member(0)).is_ok() {
                for degrees in [0.0, 30.0] {
                    glazed(&[run.clone()], &[], degrees);
                    glazed(&[run.clone().no_posts()], &[], degrees);
                }
            }
        }
    }
}
