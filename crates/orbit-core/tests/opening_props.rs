//! Properties of hosted blocks and capped walls (14), at any size, place and turn.

mod wall_util;

use orbit_core::diag::codes;
use orbit_core::kernel::Cell;
use orbit_core::kinds::opening::*;
use orbit_core::value::FacePos;
use orbit_core::{RES, V2};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use wall_util::openings::*;
use wall_util::solids::*;
use wall_util::*;

/// The case count with a fixed seed, so that every run looks at the same cases, or `ORBIT_WALL_CASES` for a longer run on
/// cases of its own.
fn cases(n: u32) -> ProptestConfig {
    let set = std::env::var("ORBIT_WALL_CASES")
        .ok()
        .and_then(|n| n.parse().ok());
    ProptestConfig {
        cases: set.unwrap_or(n),
        rng_seed: set.map_or(RngSeed::Fixed(64), |_| RngSeed::Random),
        failure_persistence: None,
        max_global_rejects: 1_000_000,
        ..ProptestConfig::default()
    }
}

fn style() -> impl Strategy<Value = WindowStyle> {
    prop::sample::select(vec![
        WindowStyle::Fixed,
        WindowStyle::Casement,
        WindowStyle::DoubleHung,
        WindowStyle::Slider,
    ])
}

/// The part of a convex polygon where an affine function is not above zero.
fn clip(ring: &[V2], side: impl Fn(V2) -> f64) -> Vec<V2> {
    let mut out = Vec::new();
    for (i, p) in ring.iter().enumerate() {
        let q = ring[(i + 1) % ring.len()];
        let (f, g) = (side(*p), side(q));
        if f <= 0.0 {
            out.push(*p);
        }
        if f * g < 0.0 {
            out.push(*p + (q - *p) * (f / (f - g)));
        }
    }
    out
}

fn area(ring: &[V2]) -> f64 {
    integral(ring, |_| 1.0)
}

/// The integral of an affine function over a convex polygon, as a fan of triangles.
fn integral(ring: &[V2], f: impl Fn(V2) -> f64) -> f64 {
    let fan = (1..ring.len().max(2) - 1).map(|i| {
        let (a, b, c) = (ring[0], ring[i], ring[i + 1]);
        (b - a).cross(c - a) / 2.0 * f((a + b + c) / 3.0)
    });
    fan.sum()
}

proptest! {
    #![proptest_config(cases(64))]

    /// A window is admitted just where the wall surrounds it by its margins, and then it sits there.
    #[test]
    fn a_window_anywhere_in_a_wall(
        (length, height, t) in (2.0f64..7.0, 2.0f64..4.0, 0.05f64..0.5),
        (w, h) in (0.5f64..2.5, 0.5f64..2.0),
        (x, y) in (0.0f64..1.0, 0.0f64..1.0),
        inside_face in any::<bool>(),
        style in style(),
        degrees in 0.0f64..360.0,
    ) {
        let b = build(&[wall(&[(-1.0, 3.0), (length - 1.0, 3.0)], t).from_to(0.25, 0.25 + height)], &[], degrees);
        let side = Wallside::new(&b, 0, if inside_face { "left" } else { "right" });
        // Now and then a little out of the wall.
        let u = -0.2 + x * (length - w + 0.4);
        let sill = -0.2 + y * (height - h + 0.4);
        let at = FacePos::Left(u);
        let spec = WindowSpec {
            width: w,
            tall: Tall::Height(h),
            sill: Some(Up::Length(sill)),
            style,
            ..WindowSpec::at(&at)
        };
        let room = [u, length - u - w, sill, height - sill - h].into_iter().fold(f64::INFINITY, f64::min) - 0.05;
        prop_assume!(room.abs() > 1e-4);
        match side.lay(&[], "window", |host| spec.void(host, guest_id(0))) {
            Ok(void) => {
                prop_assert!(room > 0.0, "{room}");
                let guest = spec.build(&void, &materials()).unwrap();
                let done = cut(&side.cells, &[void.clone()]);
                within(volume(&done.body), (length * height - w * h) * t, 40.0 * RES * length * height);
                surrounded(&void, &done.body, [0.05; 4]);
                fills(&void, &guest, [0.05; 4]);
                sits(&void, &guest, &done.body);
            }
            Err(e) => {
                prop_assert!(room < 0.0, "{room}: {e}");
                prop_assert_eq!(e.code, codes::E_OPENING_OFF_FACE);
            }
        }
    }

    /// Whatever its size, hand and swing, a door stands in its void and its leaf has room to turn.
    #[test]
    fn a_door_anywhere_in_a_wall(
        (width, tall) in (0.5f64..2.0, 1.8f64..2.4),
        (frame_width, leaf_thickness) in (0.03f64..0.1, 0.025f64..0.06),
        t in 0.08f64..0.4,
        (out, right) in (any::<bool>(), any::<bool>()),
        x in 0.0f64..1.0,
        degrees in 0.0f64..360.0,
    ) {
        let b = build(&[wall(&[(0.0, 0.0), (5.0, 0.0)], t)], &[], degrees);
        let side = Wallside::new(&b, 0, "right");
        let at = FacePos::Left(0.06 + x * (5.0 - width - 2.0 * frame_width - 0.12));
        let spec = DoorSpec {
            width,
            tall: Tall::Height(tall),
            frame_width,
            leaf_thickness,
            swing: if out { Swing::Out } else { Swing::In },
            hinge: if right { Hinge::Right } else { Hinge::Left },
            ..DoorSpec::at(&at)
        };
        let void = side.lay(&[], "door", |h| spec.void(h, guest_id(0))).unwrap();
        let guest = spec.build(&void, &materials()).unwrap();
        let done = cut(&side.cells, &[void.clone()]);
        let gone = (width + 2.0 * frame_width) * (tall + frame_width) * t;
        within(volume(&done.removed[0]), gone, 1e-4);
        let margins = [0.05, 0.05, 0.0, 0.05];
        surrounded(&void, &done.body, margins);
        fills(&void, &guest, margins);
        sits(&void, &guest, &done.body);
        let zone = guest.swing.as_ref().unwrap();
        for z in &zone.cells {
            for c in done.body.iter().chain(&guest_cells(&guest)) {
                let apart = orbit_core::kernel::separate(z, c);
                prop_assert!(matches!(apart, orbit_core::kernel::Separation::Apart(_)));
            }
        }
    }

    /// Two windows in one wall are both admitted just where 50 mm of wall stay between them.
    #[test]
    fn two_windows_keep_their_distance(
        (a, b) in (0.05f64..3.7, 0.05f64..3.7),
        (up, down) in (0.1f64..1.4, 0.1f64..1.4),
        from_behind in any::<bool>(),
        degrees in 0.0f64..360.0,
    ) {
        // Two of 1.2 by 1.0 in a wall of 5 by 2.7. The second may be placed in the other face.
        let built = build(&[wall(&[(0.0, 0.0), (5.0, 0.0)], 0.2)], &[], degrees);
        let front = Wallside::new(&built, 0, "right");
        let back = Wallside::new(&built, 0, "left");
        let spec = |at, sill| WindowSpec {
            tall: Tall::Height(1.0),
            sill: Some(Up::Length(sill)),
            ..WindowSpec::at(at)
        };
        let left = FacePos::Left(a);
        let first = front.lay(&[], "window", |h| spec(&left, up).void(h, guest_id(0))).unwrap();
        let (side, at) = if from_behind { (&back, FacePos::Right(b)) } else { (&front, FacePos::Left(b)) };
        let apart = ((a - b).abs() - 1.2).max((up - down).abs() - 1.0) - 0.05;
        prop_assume!(apart.abs() > 1e-4);
        let voids = [first];
        match side.lay(&voids, "window", |h| spec(&at, down).void(h, guest_id(1))) {
            Ok(second) => {
                prop_assert!(apart > 0.0);
                let done = cut(&front.cells, &[voids[0].clone(), second]);
                within(volume(&done.body), (13.5 - 2.4) * 0.2, 1e-4);
            }
            Err(e) => {
                prop_assert!(apart < 0.0);
                prop_assert_eq!(e.code, codes::E_OPENING_OVERLAP);
            }
        }
    }

    /// Under a cover of any slopes, a wall stands to the underside where the cover is over it and to its own top beyond.
    #[test]
    fn a_wall_under_any_cover(
        slopes in prop::collection::vec((2.0f64..4.0, -0.4f64..0.4, -0.4f64..0.4), 1..4),
        (x0, x1) in (-2.0f64..2.0, 3.0f64..9.0),
        angle in 0.0f64..180.0,
        t in 0.05f64..0.4,
        degrees in 0.0f64..360.0,
    ) {
        let over = Under {
            plan: vec![(x0, -9.0), (x1, -9.0), (x1, 9.0), (x0, 9.0)],
            slopes: slopes.iter().map(|(z, x, y)| Slope(*z, *x, *y)).collect(),
        };
        let way = turned(v(4.0, 0.0), angle);
        let w = wall(&[(2.5 - way.x, -way.y), (2.5 + way.x, way.y)], t).from_to(-3.0, 1.0);
        let b = build(&[w], &[over], degrees);
        // Over the part of the plan where one slope is the lowest, the volume is the area times the height at its middle.
        let side = way.perp() * (t / 8.0);
        let (a, e) = (v(2.5, 0.0) - way, v(2.5, 0.0) + way);
        let plan = [a - side, e - side, e + side, a + side];
        let covered = clip(&clip(&plan, |q| x0 - q.x), |q| q.x - x1);
        let height = |(z, x, y): (f64, f64, f64), q: V2| z + x * q.x + y * q.y + 3.0;
        let mut want = (area(&plan) - area(&covered)) * 4.0;
        for (i, s) in slopes.iter().enumerate() {
            let others = slopes.iter().enumerate().filter(|(j, _)| *j != i);
            let part = others.fold(covered.clone(), |p, (_, o)| clip(&p, |q| height(*s, q) - height(*o, q)));
            want += integral(&part, |q| height(*s, q));
        }
        let lost: f64 = b.solids[0].dropped.iter().map(Cell::volume).sum();
        within(b.solids[0].volume() + lost, want, 4e-4);
    }
}
