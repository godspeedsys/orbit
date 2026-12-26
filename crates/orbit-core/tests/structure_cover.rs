//! The heights of a cover over a block (4.5): the surface that several regions make together, one over another in any
//! order. "What is under the cover is under any of them", so its underside is the highest of theirs at each point.

mod structure_util;

use orbit_core::ids::InstId;
use orbit_core::kernel::ConvexRegion;
use orbit_core::kinds::structure::{automatic_top, level_top, Cover, Heights, Meets};
use orbit_core::num::{Frame, Plane, V3};
use proptest::prelude::*;
use structure_util::*;

/// A region over a rectangle of a pose, under planes that are `z` high at the pose's origin and rise by `sx` and `sy`.
fn under(f: &Frame, x: (f64, f64), y: (f64, f64), lids: &[(f64, f64, f64)]) -> ConvexRegion {
    let sides = [(-V3::X, -x.0), (V3::X, x.1), (-V3::Y, -y.0), (V3::Y, y.1)]
        .map(|(n, d)| Plane::through(f.point(n * d), f.vector(n)));
    let lids = lids.iter().map(|(z, sx, sy)| slope(f, *z, *sx, *sy));
    ConvexRegion {
        planes: sides.into_iter().chain(lids).collect(),
    }
}

fn cover(regions: Vec<ConvexRegion>) -> Cover {
    Cover {
        inst: InstId(10),
        under: regions.clone(),
        upto: regions,
    }
}

/// The heights over a rectangle, whatever the order of the regions.
fn heights(f: &Frame, regions: &[ConvexRegion], x: (f64, f64), y: (f64, f64)) -> Option<Heights> {
    let plan =
        orbit_core::kinds::floor::written_outline(f, &rect(x.0, y.0, x.1 - x.0, y.1 - y.0), &[]);
    let plan = plan.unwrap();
    let one = cover(regions.to_vec()).underside(&plan).unwrap();
    let back = cover(regions.iter().rev().cloned().collect());
    let other = back.underside(&plan).unwrap();
    assert_eq!(one.is_some(), other.is_some());
    if let (Some(a), Some(b)) = (one, other) {
        within(a.low, b.low, 1e-6);
        within(a.high, b.high, 1e-6);
        assert_eq!(a.whole, b.whole);
    }
    one
}

#[test]
fn the_highest_of_what_lies_over_a_block() {
    let all = (-5.0, 5.0);
    for f in poses() {
        let flat = under(&f, all, all, &[(3.0, 0.0, 0.0)]);
        let low = under(&f, all, all, &[(2.0, 0.0, 0.0)]);
        let half = under(&f, (-5.0, 0.0), all, &[(4.0, 0.0, 0.0)]);
        let ramp = under(&f, all, all, &[(3.0, 1.0, 0.0)]);
        let ridge = under(&f, all, all, &[(4.0, 1.0, 0.0), (4.0, -1.0, 0.0)]);
        // Over 2 by 2 m round the origin: (the regions, low, high, whole).
        for (regions, want_low, want_high, whole) in [
            (vec![flat.clone()], 3.0, 3.0, true),
            // One wholly under another says nothing.
            (vec![flat.clone(), low.clone()], 3.0, 3.0, true),
            // A higher one over half of the plan.
            (vec![flat.clone(), half.clone()], 3.0, 4.0, true),
            (vec![half.clone()], 4.0, 4.0, false),
            // A ramp from 2 to 4 m that comes up through a level at 3 m on its middle line.
            (vec![flat.clone(), ramp.clone()], 3.0, 4.0, true),
            // The valley between two ramps is at its lowest where they cross.
            (
                vec![ramp.clone(), under(&f, all, all, &[(3.0, -1.0, 0.0)])],
                3.0,
                4.0,
                true,
            ),
            // A ridge at 4 m, which falls to 3 m at both sides; with a level at 3.5 m its feet are hidden.
            (vec![ridge.clone()], 3.0, 4.0, true),
            (
                vec![ridge.clone(), under(&f, all, all, &[(3.5, 0.0, 0.0)])],
                3.5,
                4.0,
                true,
            ),
            // A second ridge across it: lowest at the four corners.
            (
                vec![
                    ridge.clone(),
                    under(&f, all, all, &[(4.0, 0.0, 1.0), (4.0, 0.0, -1.0)]),
                ],
                3.0,
                4.0,
                true,
            ),
        ] {
            let h = heights(&f, &regions, (-1.0, 1.0), (-1.0, 1.0)).unwrap();
            within(h.low, want_low, 1e-5);
            within(h.high, want_high, 1e-5);
            assert_eq!(h.whole, whole);
        }
        assert_eq!(heights(&f, &[flat], (6.0, 7.0), (0.0, 1.0)), None);
    }
}

#[test]
fn a_block_under_a_low_region_that_a_higher_one_hides() {
    // What the heights are for: the top of a column, `under`, and rule 3.
    for f in poses() {
        let all = (-5.0, 5.0);
        let regions = [
            under(&f, all, all, &[(1.0, 0.0, 0.0)]),
            under(&f, all, all, &[(3.0, 0.0, 0.0)]),
        ];
        let plan = rect(-0.5, -0.5, 1.0, 1.0);
        let plan = orbit_core::kinds::floor::written_outline(&f, &plan, &[]).unwrap();
        for order in [[0, 1], [1, 0]] {
            let c = cover(order.map(|i: usize| regions[i].clone()).to_vec());
            let top = automatic_top(&plan, 1.5, &[c.clone()], 2.7).unwrap();
            assert_eq!(top.under, Some(InstId(10)));
            within(top.z, 3.0, 1e-6);
            within(level_top(&plan, &c).unwrap(), 3.0, 1e-6);
            assert_eq!(c.meets(&plan, 0.0, 2.0).unwrap(), Meets::Clear);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, failure_persistence: None, ..ProptestConfig::default() })]

    /// Against the surface looked at on a grid: no sample is outside the two heights, and no height is farther from the
    /// samples than the steepest slope takes it over one step.
    #[test]
    fn the_heights_of_random_regions_are_those_of_a_grid_of_samples(
        parts in prop::collection::vec(
            (
                (0i32..8, 1i32..9), (0i32..8, 1i32..9),
                prop::collection::vec((2.0f64..6.0, -1.0f64..1.0, -1.0f64..1.0), 1..4),
            ),
            1..5,
        ),
        pose in 0usize..5,
    ) {
        const N: i32 = 40;
        let f = poses()[pose];
        // The rectangles are on a grid of 250 mm in the 2 by 2 m of the plan, and the samples between its lines.
        let line = |i: i32| f64::from(i.min(8)) * 0.25;
        let span = |(a, l): (i32, i32)| (line(a), line(a + l));
        let regions: Vec<ConvexRegion> = parts.iter().map(|(x, y, l)| under(&f, span(*x), span(*y), l)).collect();
        let mut seen: Option<(f64, f64)> = None;
        let mut whole = true;
        for i in 0..N {
            for j in 0..N {
                let (x, y) = ((f64::from(i) + 0.5) * 2.0 / f64::from(N), (f64::from(j) + 0.5) * 2.0 / f64::from(N));
                let over = parts.iter().filter(|(a, b, _)| {
                    let (a, b) = (span(*a), span(*b));
                    a.0 < x && x < a.1 && b.0 < y && y < b.1
                });
                let each = over.map(|(_, _, l)| l.iter().map(|(z, sx, sy)| z + sx * x + sy * y).fold(f64::INFINITY, f64::min));
                match each.reduce(f64::max) {
                    Some(z) => seen = Some(seen.map_or((z, z), |(l, h)| (l.min(z), h.max(z)))),
                    None => whole = false,
                }
            }
        }
        let got = heights(&f, &regions, (0.0, 2.0), (0.0, 2.0));
        prop_assert_eq!(got.is_some(), seen.is_some());
        if let (Some(h), Some((low, high))) = (got, seen) {
            // Half a step each way at a slope of 1 along both axes.
            let step = 2.0 / f64::from(N) + 1e-5;
            prop_assert!(h.low <= low + 1e-5 && h.low >= low - step, "{} and {}", h.low, low);
            prop_assert!(h.high >= high - 1e-5 && h.high <= high + step, "{} and {}", h.high, high);
            prop_assert_eq!(h.whole, whole);
        }
    }
}
