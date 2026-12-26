//! The contact table (12.1, 12.5) between faces that lean a little from each other: the polygon is there when all that two
//! narrow faces have in common is within `TOL`, whichever cell is asked, and is one the checker can take.

use orbit_core::kernel::tol::{CONTACT_LEAN, CONTACT_SKEW, RES, TOL};
use orbit_core::kernel::{contact, Cell};
use orbit_core::num::{Frame, Plane, A_MIN, V3};
use proptest::prelude::*;

fn turned(turn: f64) -> Frame {
    let (sin, cos) = turn.sin_cos();
    Frame {
        origin: V3::new(1.25, -3.5, 0.75),
        x: V3::new(cos, sin, 0.0),
        y: V3::new(-sin, cos, 0.0),
        z: V3::Z,
    }
}

/// The cell under a plane through the frame's origin that rises along x with this sine, 1 m deep and 2 m wide, and a plate
/// `thick` along x and 1 m along y whose level foot is `gap` over the slope at its far edge.
fn plate_on_slope(f: &Frame, sine: f64, thick: f64, gap: f64) -> [Cell; 2] {
    let at = |p: V3, n: V3| Plane::through(f.point(p), f.vector(n));
    let cos = (1.0 - sine * sine).sqrt();
    let cell = |lo: V3, hi: V3, floor: V3, top: V3, up: V3| {
        let planes = [
            at(lo, -V3::X),
            at(hi, V3::X),
            at(lo, -V3::Y),
            at(hi, V3::Y),
            at(floor, -V3::Z),
            at(top, up),
        ];
        Cell::from_planes(&planes).expect("a cell")
    };
    let foot = thick * sine / cos + gap;
    let slope = V3::new(-sine, 0.0, cos);
    let (lo, hi) = (V3::new(-1.0, -1.0, 0.0), V3::new(1.0, 2.0, 0.0));
    let deck = cell(lo, hi, V3::new(0.0, 0.0, -1.0), V3::ZERO, slope);
    let (lo, hi) = (V3::ZERO, V3::new(thick, 1.0, 0.0));
    let floor = V3::new(0.0, 0.0, foot);
    let plate = cell(lo, hi, floor, V3::new(0.0, 0.0, foot + 1.0), V3::Z);
    [deck, plate]
}

/// "Its vertices are within `TOL` of a face plane of each cell" (12.2).
#[track_caller]
fn assert_shared(a: &Cell, b: &Cell) {
    let c = contact(a, b).expect("a contact");
    for v in &c.ring {
        for cell in [a, b] {
            let v = v.to_v3();
            let near = |p: &Plane| p.distance(v).abs() < TOL && p.n.dot(c.plane.n).abs() > 0.999;
            assert!(cell.planes.iter().any(near), "{v:?}");
        }
    }
}

#[test]
fn a_foot_of_four_millimetres_stands_on_a_fall_of_one_in_eighty() {
    let sine = 1.0 / 80.0f64.hypot(1.0);
    assert!((CONTACT_SKEW..CONTACT_LEAN).contains(&sine));
    for turn in [0.0, 0.5, 2.0] {
        // At most 4 mm / 80 = 50 µm off the slope, all of its 40 cm².
        let [deck, plate] = plate_on_slope(&turned(turn), sine, 0.004, 0.0);
        assert_shared(&deck, &plate);
        assert_shared(&plate, &deck);
        let c = contact(&deck, &plate).expect("a contact");
        assert!((c.area - 0.004).abs() < 1.0e-5 && c.area > 100.0 * A_MIN);
        // 8 mm: 100 µm off at one side. The strip along the other is no face of either.
        let [deck, plate] = plate_on_slope(&turned(turn), sine, 0.008, 0.0);
        assert_eq!(contact(&deck, &plate), None);
        assert_eq!(contact(&plate, &deck), None);
    }
}

/// Beyond 2.56 degrees no two faces are back to back, for the checker either, however narrow.
#[test]
fn a_steeper_face_is_no_contact() {
    let f = turned(0.5);
    // The narrowest plate is 1.2 mm, which is 54 µm off a slope of this sine and more than that off a steeper one.
    let [deck, plate] = plate_on_slope(&f, 0.0445, 0.0012, 0.0);
    assert!(contact(&deck, &plate).is_some());
    let [deck, plate] = plate_on_slope(&f, 0.0450, 0.0012, 0.0);
    assert_eq!(contact(&deck, &plate), None);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]
    /// For any fall between the two limits the contact is there exactly when the far edge of the foot is near enough.
    #[test]
    fn a_leaning_foot_is_in_contact_when_all_of_it_is_near(
        turn in 0.0..std::f64::consts::TAU,
        sine in 0.0102..0.0444f64,
        thick in 0.0012..0.008f64,
        gap in 0.0..TOL,
    ) {
        let far = gap + thick * sine / (1.0 - sine * sine).sqrt();
        // The lattice moves each corner by a step or so.
        prop_assume!((far - TOL).abs() > 4.0 * RES);
        let [deck, plate] = plate_on_slope(&turned(turn), sine, thick, gap);
        let found = [contact(&deck, &plate), contact(&plate, &deck)];
        for c in found {
            prop_assert_eq!(c.is_some(), far < TOL, "{} steps", far / RES);
            if let Some(c) = c {
                prop_assert!((c.area - thick).abs() < 0.02 * thick, "{} of {}", c.area, thick);
            }
        }
    }
}
