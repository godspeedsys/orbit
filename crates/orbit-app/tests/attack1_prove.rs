//! Adversarial tests of the prover (section 12): inputs the engineer's tests do not try, judged from first principles.
//! A sound model must be accepted by `orbit-check`, and the prover must stay fast and state nothing that is not so.
//!
//! The tests are in two groups, and all of them stay as regression tests. Those under "defects" each found one, now
//! repaired; their comments say what was wrong at the time. Those under "what holds" passed from the start.

mod prove_kit;

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use orbit_base::bundle::*;
use orbit_base::ids::InstId;
use orbit_base::num::{Frame, P3i, V3};
use orbit_core::kernel::{Cell, ConvexRegion};
use orbit_core::kinds::roof::shapes::{RoofShape, RoofSpec};
use orbit_core::kinds::stair::flight::Support;
use orbit_core::kinds::stair::solve::Shape;
use prove_kit::build::*;
use prove_kit::*;

const LONG: f64 = 4.0;
const HIGH: f64 = 2.7;

/// The frames of the engineer's tests, a leaning one and four more: mirrored ones and ones at right angles.
fn frames() -> Vec<(&'static str, Frame)> {
    let mut frames = upright();
    frames.push(("leaning", leaning()));
    frames.push(("mirrored at 30", mirrored(turned(30.0))));
    frames.push(("mirrored", mirrored(Frame::WORLD)));
    frames.push(("a quarter turn", turned(90.0)));
    frames.push(("45 degrees", turned(45.0)));
    frames
}

/// A wall 4 m long, 2.7 m high and 200 mm thick, and its front face.
fn wall(k: &mut Kit) -> (InstId, FaceRow) {
    let f = k.f;
    let wall = k.solid(
        "shell",
        "wall",
        cuboid(&f, [0., LONG], [0., THICK], [0., HIGH]),
    );
    let face = front_face(k, wall, 0.0, 0.0, LONG, HostForm::Slab { thickness: THICK });
    (wall, face)
}

/// A bare `opening` through the wall: a block without cells, whose margins are all zero (4.4).
fn opening(k: &mut Kit, face: &FaceRow, region: ConvexRegion) -> InstId {
    let id = k.block("hole", "opening");
    k.host(id, face, VoidRole::Opening, vec![region]);
    k.relate(RelationKind::In, id, face.owner, 0.0);
    id
}

/// A rectangular opening in the wall.
fn holed(f: Frame, x: Span, y: Span) -> ProofBundle {
    let mut k = Kit::new(f);
    let (_, face) = wall(&mut k);
    opening(&mut k, &face, hole(&face, x, y, THICK));
    k.prove()
}

/// An opening that is a regular polygon on the face: `sides` sides round a circle of radius `r` about `centre`.
fn polygon(f: Frame, sides: usize, centre: (f64, f64), r: f64) -> ProofBundle {
    let mut k = Kit::new(f);
    let (_, face) = wall(&mut k);
    let ff = face.frame;
    let mut planes = vec![
        plane_in(&ff, V3::ZERO, V3::Z),
        plane_in(&ff, V3::new(0.0, 0.0, -THICK), -V3::Z),
    ];
    for i in 0..sides {
        let a = std::f64::consts::TAU * (i as f64 + 0.25) / sides as f64;
        let n = V3::new(a.cos(), a.sin(), 0.0);
        planes.push(plane_in(&ff, V3::new(centre.0, centre.1, 0.0) + n * r, n));
    }
    opening(&mut k, &face, ConvexRegion { planes });
    k.prove()
}

/// The pieces of the covers of H1 that are no polygon: fewer than three corners that differ.
fn no_polygons(b: &ProofBundle) -> Vec<(Surface, Vec<P3i>)> {
    let mut out = Vec::new();
    for o in b.evidence.iter().filter(|o| o.class == ObligationClass::H1) {
        let Evidence::Certificates(list) = &o.evidence else {
            continue;
        };
        for c in list {
            let Certificate::Cover(rows) = c else {
                continue;
            };
            for (surface, pieces) in rows {
                for p in pieces {
                    let corners: BTreeSet<P3i> = p.iter().copied().collect();
                    if corners.len() < 3 {
                        out.push((*surface, p.clone()));
                    }
                }
            }
        }
    }
    out
}

/// A block with an id of its own choosing: the kit's own ids run out after a thousand blocks.
fn block_at(k: &mut Kit, id: u128, path: &str, kind: &str, class: &str) -> InstId {
    use orbit_base::ids::{KindRef, RecordId};
    use orbit_core::eval::InstInfo;
    let id = InstId(id);
    let reference = KindRef::Builtin(kind.into());
    k.facts.kinds.insert(
        reference.clone(),
        KindRow {
            name: kind.into(),
            class: class.into(),
            physical: true,
            may_be_empty: false,
            roles: vec![],
            expects: vec![],
        },
    );
    k.facts.order.push(id);
    k.insts.insert(
        id,
        InstInfo {
            kind: reference,
            class: class.into(),
            record: Some(RecordId(id.0 + 1)),
            parent: None,
            path: path.into(),
            state: InstState::Evaluated,
            bodies: vec![],
            storeys: vec![],
            facts: InstFacts {
                rules: "none".into(),
                facts: vec![],
            },
        },
    );
    id
}

/// `n` boxes of 1 m on one slab, 1.5 m apart, each declared `on` the slab when `related`.
fn field(n: usize, related: bool) -> orbit_core::eval::Model {
    let f = turned(30.0);
    let mut k = Kit::new(f);
    let slab = block_at(&mut k, 1, "slab", "box", "object");
    k.body(vec![piece(
        slab,
        cuboid(&f, [-1.0, 200.0], [-1.0, 200.0], [-0.3, 0.0]),
    )]);
    for i in 0..n {
        let (x, y) = ((i % 100) as f64 * 1.5, (i / 100) as f64 * 1.5);
        let id = block_at(&mut k, 10 + i as u128, &format!("b{i}"), "box", "object");
        k.body(vec![piece(
            id,
            cuboid(&f, [x, x + 1.0], [y, y + 1.0], [0.0, 1.0]),
        )]);
        if related {
            k.relate(RelationKind::On, id, slab, 0.0);
        }
    }
    k.model()
}

/// The quickest of three runs.
fn proving(m: &orbit_core::eval::Model) -> Duration {
    let run = || {
        let t = Instant::now();
        let b = m.prove(&[]);
        assert!(!b.evidence.is_empty());
        t.elapsed()
    };
    run().min(run()).min(run())
}

// ---- defects ----

/// 12.3 H1, 12.2: "every piece of a cover is a true statement by itself: a convex part of the surface it names".
///
/// A plain opening 1 m wide and 950 mm high, 1 m along a wall and 800 mm up it, in a group that is mirrored and turned by
/// 30 degrees. Its margins are zero, the wall goes on for a metre and more on every side but below, and the same opening
/// passes in the nine other frames: it is sound. The prover stated a cover piece of a single corner for it, which the
/// checker rightly calls no part of the skin, and the bundle was not accepted.
#[test]
fn an_opening_in_a_mirrored_wall_is_accepted() {
    let b = holed(mirrored(turned(30.0)), [1.0, 2.0], [0.8, 1.75]);
    accepted("an opening in a mirrored wall", &b);
}

/// The same defect in the frame of the world: a triangular opening, its flat side down, 600 mm from its middle to each
/// side, in the middle of the wall. Its corners are at x = 0.96 and 3.04, and from 0.8 m to 2.6 m up: within the wall.
#[test]
fn a_triangular_opening_is_accepted() {
    let b = polygon(Frame::WORLD, 3, (2.0, 1.4), 0.6);
    accepted("a triangular opening", &b);
}

/// What the two tests above failed of, seen in the bundle and not through the checker: a polygon has three corners.
#[test]
fn every_piece_of_a_cover_is_a_polygon() {
    let cases = [
        (
            "mirrored at 30",
            holed(mirrored(turned(30.0)), [1.0, 2.0], [0.8, 1.75]),
        ),
        ("a triangle", polygon(Frame::WORLD, 3, (2.0, 1.4), 0.6)),
    ];
    for (name, b) in cases {
        assert_eq!(no_polygons(&b), [], "{name}");
    }
}

/// Two hundred plain openings at round and at odd places, in ten frames. Each is at least 200 mm from the ends of the
/// wall and from its top and its foot, so each is sound whatever its margins.
#[test]
fn random_openings_are_accepted() {
    let mut dice = Dice(77);
    let mut wrong = Vec::new();
    for round in 0..200 {
        let x0 = dice.within(0.2, 2.5);
        let x1 = x0 + dice.within(0.3, 1.2);
        let y0 = dice.within(0.2, 1.2);
        let y1 = y0 + dice.within(0.3, 1.2);
        let snap = |v: f64| {
            if round % 2 == 0 {
                (v * 20.0).round() / 20.0
            } else {
                v
            }
        };
        let (x, y) = ([snap(x0), snap(x1)], [snap(y0), snap(y1)]);
        for (name, f) in frames() {
            let fs = faults(&holed(f, x, y));
            if let Some(first) = fs.first() {
                wrong.push(format!(
                    "{name}, x {x:?}, y {y:?}: {:?} {}",
                    first.0, first.3
                ));
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

/// 12.3 C2 and 12.5: a contact is a shared face region within `TOL`.
///
/// A sheet 4 mm thick and 1 m long stands on a deck that falls 1 in 80 across the sheet (0.72 degrees; 1 in 80 is the
/// usual fall of a terrace). The foot of the sheet is level and touches the deck along its upper edge, so nowhere is it
/// more than 4 mm / 80 = 50 µm off the deck, which is less than `TOL` (61 µm): 40 cm² of contact, where `A_MIN` is
/// 0.25 cm². The checker measures that contact itself. The kernel's `contact` gave none for faces that lean from each
/// other by more than 0.6 degrees, so the contact table had no row, and S1 and C2 were left undecided.
#[test]
fn a_thin_sheet_on_a_fall_is_borne() {
    for (name, f) in frames() {
        for fall in [80.0, 90.0] {
            let mut k = Kit::new(f);
            let p = |q: V3, n: V3| plane_in(&f, q, n);
            let up = V3::new(-1.0, 0.0, fall).normalized().expect("a slope");
            let deck = Cell::from_planes(&[
                p(V3::new(0.0, 0.0, -0.3), -V3::Z),
                p(V3::ZERO, up),
                p(V3::new(-1.0, 0.0, 0.0), -V3::X),
                p(V3::new(1.0, 0.0, 0.0), V3::X),
                p(V3::new(0.0, -1.0, 0.0), -V3::Y),
                p(V3::new(0.0, 2.0, 0.0), V3::Y),
            ])
            .expect("a deck");
            let deck = k.solid("deck", "box", vec![deck]);
            let thick = 0.004;
            // The deck is at x / fall, so the sheet clears it everywhere and touches it at its far edge.
            let foot = thick / fall;
            let sheet = k.solid(
                "sheet",
                "box",
                cuboid(&f, [0.0, thick], [0.0, 1.0], [foot, 1.0]),
            );
            k.relate(RelationKind::On, sheet, deck, 0.0);
            accepted(
                &format!("a sheet on a fall of 1 in {fall}, {name}"),
                &k.prove(),
            );
        }
    }
}

/// Section 14 (the budget: model C in 15 s) and the brief: no hidden quadratic cost.
///
/// Boxes on a slab, each declared `on` it: four times the boxes is four times the work. Without the relations the prover
/// takes four times as long, as it should. With them it took more than twenty times as long, because `Cells::of` and
/// `Cells::has` walked every instance that has cells, and its ancestors, for each relation. In a release build 8000 such
/// boxes took 6 s to prove, against 0.05 s without the relations.
#[test]
fn relations_cost_the_prover_no_more_than_their_number() {
    let (few, many) = (1000, 4000);
    let plain = [few, many].map(|n| proving(&field(n, false)));
    let related = [few, many].map(|n| proving(&field(n, true)));
    let times = |t: [Duration; 2]| t[1].as_secs_f64() / t[0].as_secs_f64();
    println!("without relations {plain:?}, with them {related:?}");
    assert!(
        times(related) < 10.0,
        "four times the blocks took {:.1} times as long ({:?} and {:?}); without relations {:.1} times ({:?} and {:?})",
        times(related),
        related[0],
        related[1],
        times(plain),
        plain[0],
        plain[1],
    );
}

/// The engineer's report of the checker, confirmed (it is `orbit-check`'s defect, in `tiling.rs`, and not the prover's):
/// G5 allowed a shell cell's volume to differ from its pieces' by its surface times `T_VTX`, less `FP_BOUND`, which is
/// less than nothing for a cell smaller than a cube of 3.3 mm. Such a cell, whole and uncut, was refused. `MIN_FEATURE`
/// is 1 mm, so a block of 2 mm is legal.
#[test]
fn a_cube_of_two_millimetres_is_accepted() {
    let f = turned(30.0);
    for side in [0.01, 0.004, 0.003, 0.002] {
        let mut k = Kit::new(f);
        k.solid(
            "slab",
            "box",
            cuboid(&f, [-1.0, 1.0], [-1.0, 1.0], [-0.3, 0.0]),
        );
        k.solid(
            "cube",
            "box",
            cuboid(&f, [0.0, side], [0.0, side], [0.0, side]),
        );
        accepted(&format!("a cube of {} mm", side * 1000.0), &k.prove());
    }
}

// ---- what holds ----

/// A ramp with a feather edge: level underneath, rising 1 in `run` along x of the frame, `long` by 1 m wide.
fn ramp(f: &Frame, run: f64, long: f64, at: V3) -> Vec<Cell> {
    let p = |q: V3, n: V3| plane_in(f, at + q, n);
    let up = V3::new(-1.0, 0.0, run).normalized().expect("a slope");
    let planes = [
        p(V3::ZERO, -V3::Z),
        p(V3::ZERO, up),
        p(V3::new(long, 0.0, 0.0), V3::X),
        p(V3::ZERO, -V3::Y),
        p(V3::new(0.0, 1.0, 0.0), V3::Y),
    ];
    Cell::from_planes(&planes).into_iter().collect()
}

/// A wedge that comes to nothing along one edge lies flat on a slab: 2 m² of contact, whatever its slope.
#[test]
fn a_ramp_with_a_feather_edge_stands_on_its_slab() {
    let mut all = upright();
    all.push(("another", turned(77.7)));
    for (name, f) in all {
        for run in [8.0, 12.0, 20.0, 50.0, 100.0] {
            for shift in [0.0, 0.0137, 0.2291] {
                let mut k = Kit::new(f);
                let slab = k.solid(
                    "slab",
                    "box",
                    cuboid(&f, [-1.0, 5.0], [-1.0, 3.0], [-0.3, 0.0]),
                );
                let cells = ramp(&f, run, 2.0, V3::new(shift, shift * 0.37, 0.0));
                assert_eq!(cells.len(), 1, "{name}, 1 in {run}");
                let id = k.solid("ramp", "extrude", cells);
                k.relate(RelationKind::On, id, slab, 0.0);
                accepted(&format!("{name}, 1 in {run}, at {shift}"), &k.prove());
            }
        }
    }
}

fn window_in(k: &mut Kit, wall: InstId, x: Span, y: Span) {
    let face = front_face(k, wall, 0.0, 0.0, LONG, HostForm::Slab { thickness: THICK });
    let made = framed_pane(&face, x, y, [-0.15, -0.05], 0.05);
    let id = guest(k, "front", "window", made);
    k.host(id, &face, VoidRole::Opening, vec![hole(&face, x, y, THICK)]);
    k.relate(RelationKind::In, id, wall, 0.0);
}

/// A wall of three layers through its thickness, each of its own material, with a window through all of them; and a wall
/// built in two lengths, or in two lifts, with a window across the joint. The host is the wall, however many cells.
#[test]
fn a_window_goes_through_layers_and_across_joints() {
    for (name, f) in frames() {
        let cells = |x: Span, y: Span, z: Span| cuboid(&f, x, y, z);
        let whole = [0., LONG];
        let builds: [(&str, Vec<Vec<Cell>>); 3] = [
            (
                "layers",
                vec![
                    cells(whole, [0.0, 0.02], [0., HIGH]),
                    cells(whole, [0.02, 0.18], [0., HIGH]),
                    cells(whole, [0.18, THICK], [0., HIGH]),
                ],
            ),
            (
                "lengths",
                vec![
                    cells([0., 1.7], [0., THICK], [0., HIGH]),
                    cells([1.7, LONG], [0., THICK], [0., HIGH]),
                ],
            ),
            (
                "lifts",
                vec![
                    cells(whole, [0., THICK], [0., 1.5]),
                    cells(whole, [0., THICK], [1.5, HIGH]),
                ],
            ),
        ];
        for (what, parts) in builds {
            let mut k = Kit::new(f);
            let wall = k.block("shell", "wall");
            let pieces = (0u32..).zip(parts).map(|(i, cells)| Piece {
                material: u128::from(i) + 1,
                first: i,
                ..piece(wall, cells)
            });
            k.body(pieces.collect());
            window_in(&mut k, wall, [1.0, 2.2], [0.9, 2.1]);
            accepted(&format!("{what}, {name}"), &k.prove());
        }
    }
}

/// A round opening: a void of many sides, none of them along the face's axes.
#[test]
fn a_round_opening_is_accepted() {
    for (name, f) in frames() {
        for sides in [5usize, 8, 16, 48] {
            let b = polygon(f, sides, (2.0, 1.4), 0.6);
            accepted(&format!("{sides} sides, {name}"), &b);
        }
    }
}

/// Windows and doors at round and at odd places, in ten frames, each clear of the wall's ends and top by its margins.
#[test]
fn random_windows_and_doors_are_accepted() {
    let mut dice = Dice(991);
    for round in 0..60 {
        let kind = ["window", "door"][round % 2];
        let x0 = dice.within(0.2, 2.5);
        let x1 = x0 + dice.within(0.5, 1.2);
        let y0 = if kind == "door" {
            0.0
        } else {
            dice.within(0.2, 1.2)
        };
        let y1 = y0 + dice.within(0.5, 1.2);
        let snap = |v: f64| {
            if round % 4 < 2 {
                (v * 20.0).round() / 20.0
            } else {
                v
            }
        };
        let (x, y) = ([snap(x0), snap(x1)], [snap(y0), snap(y1)]);
        for (name, f) in frames() {
            let mut k = Kit::new(f);
            let (wall, face) = wall(&mut k);
            let made = framed_pane(&face, x, y, [-0.15, -0.05], 0.05);
            let id = guest(&mut k, "front", kind, made);
            if kind == "door" {
                k.state(id, &[("motion", "none")]);
            }
            k.host(id, &face, VoidRole::Opening, vec![hole(&face, x, y, THICK)]);
            k.relate(RelationKind::In, id, wall, 0.0);
            let b = k.prove();
            accepted(&format!("a {kind}, {name}, x {x:?}, y {y:?}"), &b);
            assert_eq!(no_polygons(&b), [], "a {kind}, {name}, x {x:?}, y {y:?}");
        }
    }
}

/// Roofs over outlines the engineer's tests do not have: a T and a U, with valleys and wings, mirrored too.
#[test]
fn roofs_over_a_t_and_a_u_are_accepted() {
    let tee = [
        (0., 0.),
        (12., 0.),
        (12., 5.),
        (8., 5.),
        (8., 9.),
        (4., 9.),
        (4., 5.),
        (0., 5.),
    ];
    let you = [
        (0., 0.),
        (12., 0.),
        (12., 9.),
        (8., 9.),
        (8., 5.),
        (4., 5.),
        (4., 9.),
        (0., 9.),
    ];
    let mut all = upright();
    all.push(("mirrored", mirrored(turned(30.0))));
    for (plan, outline) in [("T", tee), ("U", you)] {
        for shape in [
            RoofShape::Gable,
            RoofShape::Hip,
            RoofShape::Flat,
            RoofShape::Mansard,
            RoofShape::Gambrel,
        ] {
            for (name, f) in &all {
                let mut k = Kit::new(*f);
                house(&mut k, &outline, HIGH, RoofSpec::new(shape), |_, cells| {
                    cells
                });
                accepted(&format!("{plan}, {shape:?}, {name}"), &k.prove());
            }
        }
    }
}

/// Every shape of stair on every support, at four widths, as written and mirrored, in five frames.
#[test]
fn stairs_of_every_shape_and_support_are_accepted() {
    let mut all = upright();
    all.push(("a quarter turn", turned(90.0)));
    all.push(("turned back", turned(-63.0)));
    for shape in Shape::ALL {
        for support in Support::ALL {
            for width in [0.92, 1.0, 1.137, 1.4] {
                for mirror in [false, true] {
                    for (name, f) in &all {
                        let p = Plan {
                            shape,
                            support,
                            width,
                            mirrored: mirror,
                            rails: support == Support::Stringers,
                            ..straight()
                        };
                        let mut k = Kit::new(*f);
                        climb(&mut k, &p);
                        let what =
                            format!("{shape:?}, {support:?}, {width} m, mirrored {mirror}, {name}");
                        accepted(&what, &k.prove());
                    }
                }
            }
        }
    }
}
