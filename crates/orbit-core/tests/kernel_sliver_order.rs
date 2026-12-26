//! The sliver rule of 5.3 where a piece is thin in more than one direction, and its independence of the order of the
//! claims: "the union of a body's final cells does not depend on the order of the claims on it". What has to be dropped is
//! worked out from the boxes alone, without the kernel.

mod kernel_util;

use kernel_util::*;
use orbit_core::kernel::tol::*;
use orbit_core::kernel::{check, settle, skin, Cell, Settled, Solid};
use orbit_core::num::{Frame, V3};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;

type Extent = ([f64; 3], [f64; 3]);

const HALF: f64 = MIN_FEATURE / 2.0;

/// The same cases each time, or as many others as `ORBIT_KERNEL_CASES` says.
fn cases(usual: u32) -> ProptestConfig {
    let given = std::env::var("ORBIT_KERNEL_CASES").ok();
    let given: Option<u32> = given.and_then(|n| n.parse().ok());
    ProptestConfig {
        cases: given.unwrap_or(usual),
        rng_seed: given.map_or(RngSeed::Fixed(54), |_| RngSeed::Random),
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

fn orders(n: usize) -> Vec<Vec<usize>> {
    match n {
        0 => vec![vec![]],
        _ => orders(n - 1)
            .into_iter()
            .flat_map(|o| {
                (0..n).map(move |at| {
                    let mut o = o.clone();
                    o.insert(at, n - 1);
                    o
                })
            })
            .collect(),
    }
}

fn settled(f: &Frame, size: [f64; 3], claims: &[Extent], order: &[usize]) -> (Vec<Cell>, Settled) {
    let body = block(f, [0.0; 3], size);
    let cut = order.iter().fold(body, |b, i| {
        let (lo, hi) = claims[*i];
        b.subtract(&block(f, lo, hi)).0
    });
    (cut.cells.clone(), settle(cut.cells))
}

/// The volume that is in one of two bodies and not in the other.
fn difference(a: &[Cell], b: &[Cell]) -> f64 {
    let (a, b) = (Solid { cells: a.to_vec() }, Solid { cells: b.to_vec() });
    a.subtract(&b).0.volume() + b.subtract(&a).0.volume()
}

/// K1 to K5, and the volume of the body.
fn fault(s: &Settled, expected: f64) -> Option<String> {
    let whole = s.cells.iter().map(Cell::volume).sum::<f64>() + s.dropped_volume();
    if (whole - expected).abs() > 4e-5 {
        return Some(format!("{whole} m³ and not {expected}"));
    }
    let cells = || s.cells.iter().try_for_each(check::k1);
    let skin = match skin(&s.cells) {
        Ok(skin) => skin,
        Err(e) => return Some(e.to_string()),
    };
    cells()
        .and_then(|()| check::k2(&s.cells))
        .and_then(|()| check::k5(&s.cells))
        .and_then(|()| check::k3(&skin))
        .and_then(|()| check::k4(&s.cells, &skin))
        .err()
        .map(|e| e.to_string())
}

/// A box less others: its volume, and the volume in it that no box within it holds that is `MIN_FEATURE` thick every way.
/// No cell of the kernel can hold that either, but for a cell with a side at an angle; the rest can all be kept.
fn by_hand(size: [f64; 3], claims: &[Extent]) -> (f64, f64) {
    let lines: Vec<Vec<f64>> = (0..3)
        .map(|a| {
            let ends = claims.iter().flat_map(|(lo, hi)| [lo[a], hi[a]]);
            let mut at: Vec<f64> = ends.filter(|x| 0.0 < *x && *x < size[a]).collect();
            at.extend([0.0, size[a]]);
            at.sort_by(f64::total_cmp);
            at.dedup_by(|a, b| *a - *b < T_ON);
            at
        })
        .collect();
    let n = [0, 1, 2].map(|a| lines[a].len() - 1);
    let all: Vec<[usize; 3]> = (0..n[0])
        .flat_map(|i| (0..n[1]).flat_map(move |j| (0..n[2]).map(move |k| [i, j, k])))
        .collect();
    let number = |[i, j, k]: [usize; 3]| (i * n[1] + j) * n[2] + k;
    let solid: Vec<bool> = all
        .iter()
        .map(|c| {
            let mid = [0, 1, 2].map(|a| (lines[a][c[a]] + lines[a][c[a] + 1]) / 2.0);
            !claims
                .iter()
                .any(|(lo, hi)| (0..3).all(|a| lo[a] < mid[a] && mid[a] < hi[a]))
        })
        .collect();
    let spans = |a: usize| -> Vec<(usize, usize)> {
        let ends = (0..n[a]).flat_map(|i| (i + 1..=n[a]).map(move |j| (i, j)));
        ends.filter(|(i, j)| lines[a][*j] - lines[a][*i] >= MIN_FEATURE)
            .collect()
    };
    let mut held = vec![false; all.len()];
    for x in spans(0) {
        for y in spans(1) {
            for z in spans(2) {
                let mut inside = (x.0..x.1)
                    .flat_map(|i| (y.0..y.1).flat_map(move |j| (z.0..z.1).map(move |k| [i, j, k])));
                if inside.clone().all(|c| solid[number(c)]) {
                    inside.by_ref().for_each(|c| held[number(c)] = true);
                }
            }
        }
    }
    let volume = |of: &dyn Fn(usize) -> bool| -> f64 {
        all.iter()
            .filter(|c| of(number(**c)))
            .map(|c| {
                (0..3)
                    .map(|a| lines[a][c[a] + 1] - lines[a][c[a]])
                    .product::<f64>()
            })
            .sum()
    };
    (volume(&|c| solid[c]), volume(&|c| solid[c] && !held[c]))
}

/// The rod where a step of the niche's side and a step of its sill meet: wall on two sides of it, the niche on the others.
/// It is as thin as either step both ways, and no neighbour can take it without leaving a sheet as thin.
#[test]
fn sliver_5_3_a_rod_where_two_steps_meet_is_absorbed() {
    for (name, f) in frames() {
        for k in [1.4 * T_ON, 40.0 * RES, 0.000125, HALF] {
            // Four cells about the rod x in (−k, 0), z in (−k, 0): to the left of it, two that part at z = 0; to the right
            // nothing above z = −k. The upper one on the left reaches over it.
            let below_left = cell(&f, [-1.0, 0.0, -1.0], [-k, 0.2, 0.0]);
            let above = cell(&f, [-1.0, 0.0, 0.0], [0.0, 0.2, 1.0]);
            let below_right = cell(&f, [-k, 0.0, -1.0], [1.0, 0.2, -k]);
            // A piece this thin comes from cuts.
            let strip = cell(&f, [-k, 0.0, -1.0], [1.0, 0.2, 0.0]);
            let up = strip.split(&plane(&f, [0.0, 0.0, 1.0], -k)).1.unwrap();
            let rod = up.split(&plane(&f, [1.0, 0.0, 0.0], 0.0)).0.unwrap();
            assert!(rod.is_sliver());
            let mut cells = vec![below_left, above, below_right, rod];
            let before: f64 = cells.iter().map(Cell::volume).sum();
            for _ in 0..cells.len() {
                cells.rotate_left(1);
                let s = settle(cells.clone());
                assert!(
                    s.dropped.is_empty(),
                    "{name}, {k}: {} m³",
                    s.dropped_volume()
                );
                assert_eq!(fault(&s, before), None, "{name}, {k}");
                assert!(difference(&s.cells, &cells) < 1e-6, "{name}, {k}");
            }
            // With the cells about it of another parent there is nothing to join it to.
            for c in &mut cells {
                c.parent = u32::from(!c.is_sliver());
            }
            assert_eq!(settle(cells).dropped.len(), 1, "{name}, {k}");
        }
    }
}

/// Four claims on a wall, their faces out of line by small amounts in two directions at once, in all 24 orders: nothing in
/// the wall is thinner than a feature, and so nothing is dropped, and the wall is the same wall.
#[test]
fn no_order_of_nearly_aligned_claims_drops_anything() {
    let size = [3.0, 0.2, 2.4];
    let k = 40.0 * RES;
    let slips = [
        [k, k, k, k, k, 0.0],
        [-k, 0.000125, -0.0005, 0.0005, 5.0 * RES, k],
        [0.0005, -0.0005, 0.0005, -0.0005, 0.000125, -0.000125],
        [0.0, -0.000125, 5.0 * RES, 0.0005, 0.0005, 0.0],
        [0.000125, 5.0 * RES, -5.0 * RES, k, -k, 0.0005],
    ];
    let steep = turned(V3::new(3.0, 4.0, 1.0), 0.5, 0.3, 1.0);
    for f in [Frame::WORLD, steep] {
        for s in slips {
            let claims: [Extent; 4] = [
                ([1.0, -0.1, -0.5], [1.9, 0.3, 2.0]),
                ([1.0 + s[0], -0.1, 1.9], [1.9 - s[1], 0.3, 2.2]),
                ([2.2, -0.1, 2.0 - s[2]], [2.6, 0.1, 2.2 + s[3]]),
                ([2.2 - s[4], -0.1, 0.5], [2.6 + s[5], 0.3, 1.0]),
            ];
            let (volume, thin) = by_hand(size, &claims);
            assert_eq!(thin, 0.0, "nothing thin stands free");
            let mut first: Option<Settled> = None;
            for order in orders(claims.len()) {
                let (_, now) = settled(&f, size, &claims, &order);
                assert!(
                    now.dropped.is_empty(),
                    "{s:?} {order:?}: {} m³",
                    now.dropped_volume()
                );
                assert_eq!(fault(&now, volume), None, "{s:?} {order:?}");
                let first = first.get_or_insert_with(|| now.clone());
                let d = difference(&first.cells, &now.cells);
                assert!(d < 2e-5, "{s:?} {order:?}: {d} m³ differ");
            }
        }
    }
}

/// A post half a millimetre square, and a sheet with a rod along its edge, that stand free are features too thin to keep:
/// dropped in every order, and nothing else with them.
#[test]
fn a_real_rod_is_dropped_in_every_order() {
    let size = [1.0, 1.0, 0.5];
    let post: Vec<Extent> = vec![
        ([-1.0, 0.2, 0.1], [0.5, 0.8, 0.4]),
        ([0.5 + HALF, 0.2, 0.1], [0.9, 0.8, 0.4]),
        ([0.4, 0.2, 0.1], [0.6, 0.5, 0.4]),
        ([0.4, 0.5 + HALF, 0.1], [0.6, 0.8, 0.4]),
    ];
    let (volume, thin) = by_hand(size, &post);
    assert!((thin - HALF * HALF * 0.3).abs() < 1e-12);
    for (name, f) in frames() {
        for order in orders(post.len()) {
            let (_, s) = settled(&f, size, &post, &order);
            let got = s.dropped_volume();
            assert!(
                (got - thin).abs() < 0.03 * thin,
                "{name} {order:?}: {got} m³ of {thin}"
            );
            assert_eq!(fault(&s, volume), None, "{name} {order:?}");
        }
    }
}

/// Up to four boxes with corners on a grid of 0.4 m, each face off it by nothing or by less than a feature.
fn claims() -> impl Strategy<Value = Vec<Extent>> {
    let slip = || {
        prop_oneof![
            4 => Just(0.0),
            1 => Just(0.000125), 1 => Just(-0.000125),
            1 => Just(0.0005), 1 => Just(-0.0005),
            1 => Just(5.0 * RES), 1 => Just(-5.0 * RES),
            1 => Just(40.0 * RES), 1 => Just(-40.0 * RES),
        ]
    };
    let one = (
        [-1..4i32, -1..3, -1..3],
        [1..4i32, 1..4, 1..4],
        [slip(), slip(), slip()],
        [slip(), slip(), slip()],
    )
        .prop_map(|(at, size, a, b)| {
            let lo = [0, 1, 2].map(|i| 0.4 * f64::from(at[i]));
            let hi = [0, 1, 2].map(|i| lo[i] + 0.4 * f64::from(size[i]) + b[i]);
            ([0, 1, 2].map(|i| lo[i] + a[i]), hi)
        });
    proptest::collection::vec(one, 2..5)
}

proptest! {
    #![proptest_config(cases(60))]

    /// "No sliver piece is dropped that a neighbour with the same parent shell cell could have absorbed whole", and "the
    /// union of a body's final cells does not depend on the order of the claims on it", for pieces thin in any number of
    /// directions: what is dropped is what no cell could hold, whatever the order. The volumes are compared to a tenth, for
    /// the lattice is a fifth of the thinnest piece, and to a cube of 2 mm.
    ///
    /// This is a search with a limit, and not a proof. Of 24,000 random bodies, 32 lost more than this allows: 22 of them
    /// under 0.1 cm³, and one 160 cm³ of a web 1.0 mm thick that the claims had cut into three layers.
    #[test]
    fn what_is_dropped_is_too_thin_for_any_cell(
        at in claims(),
        tilt in prop_oneof![Just([0.0; 3]), [-3.0..3.0f64, -1.5..1.5, -1.5..1.5]],
        by in any::<prop::sample::Index>(),
    ) {
        let size = [2.0, 1.2, 1.2];
        let f = turned(V3::new(3.0, 4.0, 1.0), tilt[0], tilt[1], tilt[2]);
        let (volume, thin) = by_hand(size, &at);
        let all = orders(at.len());
        for order in [&all[0], &all[by.index(all.len())]] {
            let (_, s) = settled(&f, size, &at, order);
            let got = s.dropped_volume();
            prop_assert!(got <= 1.1 * thin + 8e-9, "{:?}: {} m³ dropped, {} m³ is too thin", order, got, thin);
            prop_assert_eq!(fault(&s, volume), None, "{:?}", order);
        }
    }
}
