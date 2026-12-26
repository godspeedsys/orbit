//! The property tests of section 14 for what follows the cuts: the sliver rule (5.3), welding and the skin (5.4), on bodies
//! with holes whose faces are aligned, nearly aligned or neither.

mod kernel_util;

use kernel_util::*;
use orbit_core::kernel::tol::*;
use orbit_core::kernel::{check, settle, skin, Cell, ConvexRegion, Settled, Solid};
use orbit_core::num::{Frame, Plane, V3};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;

type Extent = ([f64; 3], [f64; 3]);

const SIZE: [f64; 3] = [2.0, 1.2, 1.2];

/// The same cases each time, so that the gate does not depend on luck; or as many others as `ORBIT_KERNEL_CASES` says.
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

fn frame() -> impl Strategy<Value = Frame> {
    let square = prop_oneof![Just(0.0), Just(30f64.to_radians()), -3.0..3.0f64];
    let tilt = prop_oneof![3 => Just(0.0), 1 => -1.5..1.5f64];
    (
        [-50.0..50.0f64, -50.0..50.0, -5.0..5.0],
        square,
        tilt.clone(),
        tilt,
    )
        .prop_map(|(o, yaw, pitch, roll)| turned(V3::new(o[0], o[1], o[2]), yaw, pitch, roll))
}

/// Boxes with faces at fifths of a metre. With `near`, half of the faces are off by less than `MIN_FEATURE`, some of them
/// by a few lattice steps.
fn holes(near: bool) -> impl Strategy<Value = Vec<Extent>> {
    let slip = move || {
        if near {
            prop_oneof![
                3 => Just(0.0),
                2 => -0.0009..0.0009f64,
                1 => (-40.0..40.0f64).prop_map(|k| k * RES)
            ]
            .boxed()
        } else {
            Just(0.0).boxed()
        }
    };
    let at = move |lo: i32, hi: i32| (lo..hi, slip()).prop_map(|(k, s)| f64::from(k) / 5.0 + s);
    let corner = [at(-1, 10), at(-1, 6), at(-1, 6)];
    let one =
        (corner, [1..6i32, 1..5, 1..5], [slip(), slip(), slip()]).prop_map(|(lo, size, slip)| {
            let hi = [0, 1, 2].map(|i| lo[i] + f64::from(size[i]) / 5.0 + slip[i]);
            (lo, hi)
        });
    proptest::collection::vec(one, 1..5)
}

fn blocks(f: &Frame, at: &[Extent]) -> Vec<Solid> {
    at.iter().map(|(lo, hi)| block(f, *lo, *hi)).collect()
}

fn cut<'a>(body: &Solid, holes: impl IntoIterator<Item = &'a Solid>) -> Solid {
    holes.into_iter().fold(body.clone(), |b, h| b.subtract(h).0)
}

fn volume(cells: &[Cell]) -> f64 {
    cells.iter().map(Cell::volume).sum()
}

/// The volume that is in one of two bodies and not in the other.
fn difference(a: &[Cell], b: &[Cell]) -> f64 {
    let (a, b) = (Solid { cells: a.to_vec() }, Solid { cells: b.to_vec() });
    a.subtract(&b).0.volume() + b.subtract(&a).0.volume()
}

fn holds(what: Result<(), check::Fault>) -> Result<(), TestCaseError> {
    what.map_err(|f| TestCaseError::fail(f.to_string()))
}

/// K2 to K5 of a settled body, and what its skin encloses.
fn sound(s: &Settled) -> Result<(), TestCaseError> {
    s.cells.iter().try_for_each(|c| holds(check::k1(c)))?;
    holds(check::k2(&s.cells))?;
    holds(check::k5(&s.cells))?;
    let skin = skin(&s.cells).map_err(|e| TestCaseError::fail(e.to_string()))?;
    holds(check::k3(&skin))?;
    holds(check::k4(&s.cells, &skin))?;
    let (inside, whole) = (skin.volume(), volume(&s.cells));
    prop_assert!((inside - whole).abs() < 1e-4, "{inside} m³ in {whole} m³");
    Ok(())
}

/// Whether a cell could have taken a dropped piece whole: a broad face of the piece lies against a face of it, the piece is
/// inside its other planes, and the cell can be split along the sides of the piece without making a sliver of its own. A
/// broad face is one with an extent of `MIN_FEATURE` in every direction of its own; across any other the two would make a
/// cell as thin as the piece.
fn could_absorb(n: &Cell, piece: &Cell) -> bool {
    let within = |p: &Plane| piece.extent(p.n).1 <= p.d + T_ON;
    n.planes.iter().enumerate().any(|(j, q)| {
        let thick = |p: &Plane| {
            let (lo, hi) = piece.extent(p.n);
            hi - lo >= MIN_FEATURE
        };
        let broad = |p: &Plane| {
            let mut others = piece
                .planes
                .iter()
                .filter(|q| p.n.cross(q.n).length() > 0.1);
            !thick(p) && others.all(thick)
        };
        let clean = |p: &Plane| {
            let beyond = n.extent(p.n).1 - p.d;
            beyond <= T_ON || beyond >= MIN_FEATURE
        };
        let against = piece
            .planes
            .iter()
            .filter(|p| {
                broad(p)
                    && piece
                        .planes
                        .iter()
                        .all(|q| p.n.cross(q.n).length() <= 0.1 || clean(q))
            })
            .any(|p| (p.n + q.n).length() <= PARALLEL && (p.d + q.d).abs() <= T_ON);
        against
            && n.planes
                .iter()
                .enumerate()
                .all(|(k, p)| k == j || within(p))
    })
}

proptest! {
    #![proptest_config(cases(120))]

    /// Holes that line up: no sliver arises, and the skin is that of the body.
    #[test]
    fn a_body_with_aligned_holes_has_a_skin(f in frame(), at in holes(false)) {
        let s = settle(cut(&block(&f, [0.0; 3], SIZE), &blocks(&f, &at)).cells);
        prop_assert!(s.dropped.is_empty(), "{} m³ dropped", s.dropped_volume());
        sound(&s)?;
    }

    /// Holes that nearly line up: the slivers go, no volume does, and there still is a skin.
    #[test]
    fn a_body_with_nearly_aligned_holes_has_a_skin(f in frame(), at in holes(true)) {
        let raw = cut(&block(&f, [0.0; 3], SIZE), &blocks(&f, &at));
        let before = raw.volume();
        let s = settle(raw.cells);
        let after = volume(&s.cells) + s.dropped_volume();
        prop_assert!((before - after).abs() < 4e-5, "{before} m³ became {after} m³");
        sound(&s)?;
    }

    /// Holes at any angle to the body and to one another, and slopes through its corners, as a roof makes.
    #[test]
    fn a_body_cut_at_odd_angles_has_a_skin(
        f in frame(),
        at in proptest::collection::vec(
            ([0.0..2.0f64, 0.0..1.2, 0.0..1.2], [0.0..3.0f64, -0.8..0.8, -0.8..0.8], [0.2..1.0f64, 0.2..1.0, 0.2..1.0]),
            0..4,
        ),
        slopes in proptest::collection::vec(([0..3usize, 0..3, 0..3], [-3..4i32, -3..4, -3..4]), 0..3),
    ) {
        let mut body = block(&f, [0.0; 3], SIZE);
        for (o, a, size) in &at {
            let own = f.compose(&turned(V3::new(o[0], o[1], o[2]), a[0], a[1], a[2]));
            body = body.subtract(&block(&own, [0.0; 3], *size)).0;
        }
        for (through, n) in &slopes {
            if *n == [0; 3] {
                continue;
            }
            // Through a corner of the box, the middle of an edge or of a face, or its middle.
            let p: Vec<f64> = (0..3).map(|i| SIZE[i] * through[i] as f64 / 2.0).collect();
            let n = n.map(f64::from);
            let d = (0..3).map(|i| n[i] * p[i]).sum();
            body = body.clip(&ConvexRegion { planes: vec![plane(&f, n, d)] });
        }
        let before = body.volume();
        let s = settle(body.cells);
        let after = volume(&s.cells) + s.dropped_volume();
        prop_assert!((before - after).abs() < 1e-4, "{before} m³ became {after} m³");
        sound(&s)?;
    }

    /// "The union of a body's final cells does not depend on the order of the claims on it": where one order drops nothing,
    /// so does the other, and the bodies are the same to within the lattice. Where something must go, a piece too thin to
    /// keep may be divided from the rest a little differently, and the bodies differ by no more than was dropped.
    /// `kernel_sliver_order` holds what is dropped against what has to be.
    ///
    /// The search for a neighbour has a limit: about one random case in two thousand still loses a crumb in one order only.
    #[test]
    fn the_order_of_the_claims_does_not_matter(
        f in frame(),
        at in prop_oneof![holes(false), holes(true)],
        by in any::<prop::sample::Index>(),
    ) {
        let (body, claims) = (block(&f, [0.0; 3], SIZE), blocks(&f, &at));
        let one = settle(cut(&body, &claims).cells);
        let mut turned: Vec<&Solid> = claims.iter().rev().collect();
        turned.rotate_left(by.index(claims.len()));
        let two = settle(cut(&body, turned).cells);
        let (d, room) = (difference(&one.cells, &two.cells), one.dropped_volume() + two.dropped_volume());
        prop_assert!(d <= room + 4e-5, "{d} m³ differ, and {room} m³ were dropped");
        prop_assert_eq!(one.dropped.is_empty(), two.dropped.is_empty(), "{} m³ and {} m³", one.dropped_volume(), two.dropped_volume());
    }

    /// "No sliver piece is dropped that a neighbour with the same parent shell cell could have absorbed whole, and none is
    /// absorbed across a shell boundary": the second is K6 for a body of two shell cells.
    #[test]
    fn slivers_go_to_their_own_shell_cell(f in frame(), at in holes(true), seam in 0.3..1.7f64) {
        let mut shell = block(&f, [0.0; 3], [seam, 1.2, 1.2]);
        shell.cells.extend(block(&f, [seam, 0.0, 0.0], SIZE).cells);
        for (c, i) in shell.cells.iter_mut().zip(0..) {
            c.parent = i;
        }
        let (mut body, mut all) = (shell.clone(), Vec::new());
        for h in blocks(&f, &at) {
            let (kept, removed) = body.subtract(&h);
            body = kept;
            all.extend(removed.cells);
        }
        let s = settle(body.cells);
        for (i, d) in s.dropped.iter().enumerate() {
            for (k, n) in s.cells.iter().enumerate().filter(|(_, n)| n.parent == d.parent) {
                prop_assert!(!could_absorb(n, d), "cell {k} could take dropped piece {i}, {} m³", d.volume());
            }
        }
        sound(&s)?;
        all.extend(s.cells);
        all.extend(s.dropped);
        holds(check::k6(&shell.cells, &all))?;
    }
}
