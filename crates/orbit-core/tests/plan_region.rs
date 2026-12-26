//! What the plan solver asks of `Region2` (5.3): a region that came out of one operation goes whole into the next.

mod plan_support;

use orbit_core::kernel::Region2;
use plan_support::*;

#[test]
fn a_piece_whose_corners_were_rounded_keeps_its_area() {
    // A 6.06 by 9.02 m plan with two rooms cut out of its left side, 200 mm apart. The line of that 200 mm edge, rounded to
    // the lattice, misses the far corners by more than a cell may have.
    let t = Turn {
        name: "found by a sweep",
        by: 3.5150952524433263,
        to: v(9.50815323427279, -16.581003899816913),
    };
    let plan = path(
        &[
            (6.06, 9.02),
            (2.41, 9.02),
            (2.41, 5.2),
            (0.0, 5.2),
            (0.0, 1.44),
            (2.41, 1.44),
            (2.41, 1.24),
            (0.0, 1.24),
            (0.0, 0.0),
            (6.06, 0.0),
        ],
        &t,
    );
    let want = 6.06 * 9.02 - 2.41 * (9.02 - 5.2) - 2.41 * 0.2;
    let region = Region2::from_path(&plan).unwrap();
    let all = Region2::from_path(&rect(-1.0, -1.0, 9.0, 12.0, &t)).unwrap();
    for r in [
        region.union(&Region2::default()),
        region.intersect(&all),
        region.intersect(&region),
    ] {
        assert!((r.area() - want).abs() < 1e-3, "{} of {want}", r.area());
    }
    assert!((all.subtract(&region).area() - (9.0 * 12.0 - want)).abs() < 1e-3);
}

#[test]
fn a_piece_with_a_corner_twice_is_still_a_piece() {
    // As an operation can leave one, in lattice steps: 2 m by 1 m.
    let m = 1i64 << 20;
    for ring in [
        vec![[0, 0], [0, 0], [2 * m, 0], [2 * m, m], [0, m]],
        vec![[0, 0], [2 * m, 0], [2 * m, m], [0, m], [0, 0]],
    ] {
        let region = Region2 { pieces: vec![ring] };
        assert!((region.union(&Region2::default()).area() - 2.0).abs() < 1e-9);
    }
}
