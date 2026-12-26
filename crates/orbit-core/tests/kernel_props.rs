//! The kernel's property tests of section 14 that concern cells and solids: volumes add up, what is left after a
//! subtraction is disjoint from what was subtracted, and every result satisfies K1 and K2.

mod kernel_util;

use kernel_util::*;
use orbit_core::kernel::tol::{RES, T_VTX};
use orbit_core::kernel::{check, contact, separate, Cell, ConvexRegion, Separation, Solid};
use orbit_core::num::{Frame, Plane, V3};
use proptest::prelude::*;

fn frame() -> impl Strategy<Value = Frame> {
    let square = prop_oneof![
        Just(0.0),
        Just(30f64.to_radians()),
        Just(std::f64::consts::FRAC_PI_2),
        -3.0..3.0f64
    ];
    let tilt = prop_oneof![3 => Just(0.0), 1 => -1.5..1.5f64];
    (
        [-50.0..50.0f64, -50.0..50.0, -5.0..5.0],
        square,
        tilt.clone(),
        tilt,
    )
        .prop_map(|(o, yaw, pitch, roll)| turned(V3::new(o[0], o[1], o[2]), yaw, pitch, roll))
}

/// A box of up to 4 m a side near the origin of its frame. A third of the sizes are whole, so that faces, edges and
/// corners of two boxes in one frame often coincide.
fn extents() -> impl Strategy<Value = ([f64; 3], [f64; 3])> {
    let place = || prop_oneof![2 => -2.0..2.0f64, 1 => (-2..3i32).prop_map(f64::from)];
    let size = || prop_oneof![2 => 0.05..4.0f64, 1 => (1..4i32).prop_map(f64::from)];
    ([place(), place(), place()], [size(), size(), size()])
        .prop_map(|(lo, s)| (lo, [lo[0] + s[0], lo[1] + s[1], lo[2] + s[2]]))
}

/// A box with some corners cut off, in a frame of its own or in the shared one.
fn convex(shared: Frame) -> impl Strategy<Value = Solid> {
    let own = prop_oneof![
        Just(shared),
        frame().prop_map(move |f| Frame {
            origin: shared.origin,
            ..f
        })
    ];
    let cut = ([-1.0..1.0f64, -1.0..1.0, -1.0..1.0], 0.3..1.0f64);
    (own, extents(), proptest::collection::vec(cut, 0..4)).prop_map(|(f, (lo, hi), cuts)| {
        let whole = block(&f, lo, hi);
        let mut c = whole.cells[0].clone();
        for (n, at) in cuts {
            if let Some(n) = V3::new(n[0], n[1], n[2]).normalized() {
                let (l, h) = c.extent(n);
                let d = l + (h - l) * at;
                c = c.split(&Plane { n, d }).0.unwrap_or(c);
            }
        }
        Solid { cells: vec![c] }
    })
}

/// A solid of up to three such pieces, united.
fn solid(shared: Frame) -> impl Strategy<Value = Solid> {
    proptest::collection::vec(convex(shared), 1..4).prop_map(|parts| {
        parts
            .iter()
            .fold(Solid::default(), |u, p| Solid::union(&u, p))
    })
}

fn two_solids() -> impl Strategy<Value = (Solid, Solid)> {
    frame().prop_flat_map(|f| (solid(f), solid(f)))
}

fn surface(s: &Solid) -> f64 {
    s.cells.iter().map(Cell::surface_area).sum()
}

fn sound(s: &Solid) -> Result<(), TestCaseError> {
    for c in &s.cells {
        prop_assert_eq!(check::k1(c), Ok(()));
    }
    prop_assert_eq!(check::k2(&s.cells), Ok(()));
    Ok(())
}

/// Two boxes that nearly share faces: the second has sides moved from the first's by a few lattice steps, by fractions of a
/// millimetre or not at all, and is turned from it by next to nothing.
fn nearly_aligned() -> impl Strategy<Value = (Solid, Solid)> {
    let slip = || {
        prop_oneof![
            Just(0.0),
            (-6.0..6.0f64).prop_map(|k| k * RES),
            (-300.0..300.0f64).prop_map(|k| k * RES),
            Just(1.0),
            Just(-1.0)
        ]
    };
    let tilt = || prop_oneof![2 => Just(0.0), 3 => (-8.0..-1.0f64).prop_map(|e| 10f64.powf(e))];
    (
        frame(),
        extents(),
        [slip(), slip(), slip()],
        [slip(), slip(), slip()],
        [tilt(), tilt(), tilt()],
    )
        .prop_filter_map("the second box is gone", |(f, (lo, hi), a, b, t)| {
            let g = f.compose(&turned(V3::ZERO, t[0], t[1], t[2]));
            let l = [lo[0] + a[0], lo[1] + a[1], lo[2] + a[2]];
            let h = [hi[0] + b[0], hi[1] + b[1], hi[2] + b[2]];
            (0..3)
                .all(|i| h[i] - l[i] > 0.01)
                .then(|| (block(&f, lo, hi), block(&g, l, h)))
        })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 400, failure_persistence: None, ..ProptestConfig::default() })]

    /// "vol(A) = vol(A − B) + vol(A ∩ B)", and the removed part is the intersection.
    #[test]
    fn volumes_add_up((a, b) in two_solids()) {
        let (kept, removed) = a.subtract(&b);
        let both = Solid::intersect(&a, &b);
        sound(&kept)?;
        sound(&removed)?;
        sound(&both)?;
        let room = (surface(&a) + surface(&b) + surface(&kept) + surface(&removed)) * 3.0 * RES;
        prop_assert!((a.volume() - kept.volume() - both.volume()).abs() <= room);
        prop_assert!((removed.volume() - both.volume()).abs() <= room);
        prop_assert!((both.volume() - Solid::intersect(&b, &a).volume()).abs() <= room);
        let union = Solid::union(&a, &b);
        sound(&union)?;
        prop_assert!((union.volume() - a.volume() - b.volume() + both.volume()).abs() <= room);
    }

    /// Disjointness after subtraction: every kept cell is separated from every cell of what was subtracted, and every
    /// removed cell lies inside one of them.
    #[test]
    fn a_subtraction_leaves_nothing_inside((a, b) in two_solids()) {
        let (kept, removed) = a.subtract(&b);
        for (i, k) in kept.cells.iter().enumerate() {
            for (j, c) in b.cells.iter().enumerate() {
                let s = separate(k, c);
                prop_assert!(matches!(s, Separation::Apart(_)), "kept {} and {}: {:?}", i, j, s);
            }
        }
        for r in &removed.cells {
            let inside = |c: &Cell| c.planes.iter().all(|p| r.extent(p.n).1 - p.d <= T_VTX);
            prop_assert!(b.cells.iter().any(inside));
        }
        let mut all = kept.clone();
        all.cells.extend(removed.cells);
        prop_assert_eq!(check::k2(&all.cells), Ok(()));
    }

    /// The same where the two all but coincide, which is where classification has to be right: every cell stays sound,
    /// nothing is lost, and the kept part does not reach into what was cut out.
    #[test]
    fn nearly_aligned_solids_are_cut_soundly((a, b) in nearly_aligned()) {
        let (kept, removed) = a.subtract(&b);
        for s in [&kept, &removed, &Solid::intersect(&b, &a)] {
            sound(s)?;
        }
        let room = (surface(&a) + surface(&kept) + surface(&removed)) * 3.0 * RES;
        prop_assert!((a.volume() - kept.volume() - removed.volume()).abs() <= room);
        for k in &kept.cells {
            let s = separate(k, &b.cells[0]);
            prop_assert!(matches!(s, Separation::Apart(_)), "{:?}", s);
        }
        let (again, none) = kept.subtract(&b);
        prop_assert!(none.volume() <= room && (again.volume() - kept.volume()).abs() <= room);
    }

    /// Two parts of one cut touch along the whole of it, and either part put back by itself leaves the other.
    #[test]
    fn the_halves_of_a_cut_are_in_contact(
        c in frame().prop_flat_map(convex),
        n in [-1.0..1.0f64, -1.0..1.0, -1.0..1.0],
        at in 0.05..0.95f64,
    ) {
        let Some(n) = V3::new(n[0], n[1], n[2]).normalized() else { return Ok(()) };
        let c = &c.cells[0];
        let (lo, hi) = c.extent(n);
        let p = Plane { n, d: lo + (hi - lo) * at };
        let (Some(low), Some(high)) = c.split(&p) else {
            return Err(TestCaseError::fail("the plane is well inside"));
        };
        prop_assert!((low.volume() + high.volume() - c.volume()).abs() <= c.surface_area() * 2.0 * RES);
        prop_assert!(matches!(separate(&low, &high), Separation::Apart(_)));
        let section = Solid { cells: vec![c.clone()] }.section(&p).area();
        let shared = contact(&low, &high).map_or(0.0, |c| c.area);
        // A cut a few steps wide is no contact.
        prop_assert!((section - shared).abs() <= 40.0 * RES * (1.0 + c.aabb().size().length()));
        let (rest, _) = Solid { cells: vec![c.clone()] }.subtract_region(&ConvexRegion::from(&low));
        prop_assert!((rest.volume() - high.volume()).abs() <= c.surface_area() * 2.0 * RES);
    }

    /// A clip and a peel by one region are complementary, and clipping is the same in any order of the planes.
    #[test]
    fn clipping_does_not_depend_on_the_order_of_the_planes(
        (a, b) in frame().prop_flat_map(|f| (solid(f), convex(f))),
    ) {
        let region = ConvexRegion::from(&b.cells[0]);
        let mut back = region.clone();
        back.planes.reverse();
        let (one, two) = (a.clip(&region), a.clip(&back));
        sound(&one)?;
        let room = (surface(&a) + surface(&b)) * 3.0 * RES;
        prop_assert!((one.volume() - two.volume()).abs() <= room);
        let (kept, removed) = a.subtract_region(&region);
        prop_assert!((removed.volume() - one.volume()).abs() <= room);
        prop_assert!((kept.volume() + removed.volume() - a.volume()).abs() <= room);
    }

    /// `from_planes` of a cell's own planes, in any rotation, is the cell again.
    #[test]
    fn a_cell_is_the_cell_of_its_planes(c in frame().prop_flat_map(convex), k in 0..16usize) {
        let c = &c.cells[0];
        let mut planes = c.planes.clone();
        let by = k % planes.len();
        planes.rotate_left(by);
        match Cell::from_planes(&planes) {
            Some(again) => {
                prop_assert_eq!(check::k1(&again), Ok(()));
                prop_assert!((again.volume() - c.volume()).abs() <= c.surface_area() * 4.0 * RES);
                prop_assert!((again.centroid() - c.centroid()).length() <= 1.0e-3);
            }
            None => prop_assert!(c.width() < 1030.0 * RES),
        }
    }
}
