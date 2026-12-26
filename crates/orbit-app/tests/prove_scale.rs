//! What the prover costs on models with many of one thing (section 14): four times the blocks take about four times as long,
//! whatever hangs between them.

mod prove_kit;

use std::time::{Duration, Instant};

use orbit_base::bundle::*;
use orbit_base::ids::InstId;
use orbit_core::eval::Model;
use prove_kit::build::*;
use prove_kit::*;

/// The quickest of three runs.
fn proving(m: &Model) -> Duration {
    let run = || {
        let t = Instant::now();
        assert!(!m.prove(&[]).evidence.is_empty());
        t.elapsed()
    };
    run().min(run()).min(run())
}

/// `n` boards 1 m long, each lying on one shelf of a rack that is a single block, and declared `on` the rack.
fn racked(n: usize) -> Model {
    let f = turned(30.0);
    let mut k = Kit::new(f);
    let at = |i: usize| ((i % 50) as f64 * 1.5, (i / 50) as f64 * 1.5);
    let slab = cuboid(
        &f,
        [-1.0, 80.0],
        [-1.0, 1.5 * n as f64 / 50.0 + 1.0],
        [-0.3, 0.0],
    );
    k.solid("slab", "box", slab);
    let shelves = (0..n).map(at);
    let shelves = shelves.flat_map(|(x, y)| cuboid(&f, [x, x + 1.0], [y, y + 1.0], [0.0, 0.5]));
    let rack = k.solid("rack", "extrude", shelves.collect());
    for i in 0..n {
        let (x, y) = at(i);
        let board = cuboid(&f, [x, x + 1.0], [y, y + 1.0], [0.5, 0.6]);
        let board = k.solid(&format!("board{i}_"), "box", board);
        k.relate(RelationKind::On, board, rack, 0.0);
    }
    k.model()
}

/// `n` blocks of one definition in a row, all of one body, each declared to join the one before it.
fn joined(n: usize) -> Model {
    let f = turned(30.0);
    let mut k = Kit::new(f);
    let all = k.block("row", "row");
    let mut pieces = Vec::new();
    let mut last: Option<InstId> = None;
    for i in 0..n {
        let id = k.block(&format!("row.b{i}_"), "box");
        k.inst(id).parent = Some(all);
        let x = i as f64 * 0.5;
        pieces.push(piece(id, cuboid(&f, [x, x + 0.5], [0.0, 1.0], [0.0, 1.0])));
        if let Some(last) = last.replace(id) {
            k.relate(RelationKind::Joins, id, last, 0.0);
        }
    }
    k.body(pieces);
    k.model()
}

/// A wall with `n` openings, 1 m by 1 m, 1.5 m apart, in one body.
fn windowed(n: usize) -> Model {
    let f = turned(30.0);
    let mut k = Kit::new(f);
    let long = 1.5 * n as f64 + 1.0;
    let wall = k.solid(
        "shell",
        "wall",
        cuboid(&f, [0., long], [0., THICK], [0., 2.7]),
    );
    let face = front_face(
        &k,
        wall,
        0.0,
        0.0,
        long,
        HostForm::Slab { thickness: THICK },
    );
    for i in 0..n {
        let x = 0.5 + 1.5 * i as f64;
        let id = k.block(&format!("w{i}_"), "opening");
        let void = hole(&face, [x, x + 1.0], [0.8, 1.8], THICK);
        k.host(id, &face, VoidRole::Opening, vec![void]);
    }
    k.model()
}

/// `n` boxes, each with a zone that it declares free.
fn zoned(n: usize) -> Model {
    let f = turned(30.0);
    let mut k = Kit::new(f);
    for i in 0..n {
        let x = 3.0 * i as f64;
        let id = k.solid(
            &format!("b{i}_"),
            "box",
            cuboid(&f, [x, x + 1.0], [0., 1.], [0., 1.]),
        );
        k.declare_free(id, [x + 1.0, x + 2.0], [0., 1.], [0., 1.]);
    }
    k.model()
}

/// One test, so that its parts are not timed against each other. Work that grew with the square would take 16 times as long.
#[test]
fn four_times_the_blocks_take_four_times_as_long() {
    let cases: [(&str, fn(usize) -> Model, usize); 4] = [
        ("boards on the shelves of one rack", racked, 200),
        ("blocks of one body, each joined to the next", joined, 200),
        ("openings in one wall", windowed, 40),
        ("boxes with zones", zoned, 200),
    ];
    for (what, make, few) in cases {
        let [a, b] = [few, 4 * few].map(|n| proving(&make(n)));
        let times = b.as_secs_f64() / a.as_secs_f64();
        assert!(times < 12.0, "{what}: {times:.1} times, {a:?} and {b:?}");
    }
}

/// The models that are timed are sound ones: the time is not that of giving up early.
#[test]
fn the_models_that_are_timed_are_accepted() {
    accepted("a rack", &racked(20).prove(&[]));
    accepted("a row", &joined(20).prove(&[]));
    accepted("a wall", &windowed(20).prove(&[]));
    accepted("zones", &zoned(20).prove(&[]));
}
