//! The checkers of K3 and K4 (5.5) on skins written by hand: they accept the boundary of a body and refuse each way in
//! which a skin can differ from it. Skin extraction itself has tests of its own.

mod kernel_util;

use kernel_util::*;
use orbit_core::kernel::check::{self, Invariant};
use orbit_core::kernel::{Cell, Skin, SkinPiece};
use orbit_core::num::{Frame, P3i, V3};
use orbit_core::MaterialId;

/// The faces of the cells as a skin, without the ones named, and with vertices welded by identity.
fn skin_without(cells: &[Cell], hidden: &[(usize, usize)]) -> Skin {
    let mut skin = Skin::default();
    for (c, cell) in cells.iter().enumerate() {
        for (f, (face, plane)) in cell.sides().enumerate() {
            if hidden.contains(&(c, f)) {
                continue;
            }
            let ring: Vec<P3i> = cell.ring(face).collect();
            push(&mut skin, &ring, plane.n, (c as u32, f as u16));
        }
    }
    skin
}

fn push(skin: &mut Skin, ring: &[P3i], normal: V3, source: (u32, u16)) {
    let mut index = |v: &P3i| match skin.verts.iter().position(|w| w == v) {
        Some(i) => i as u32,
        None => {
            skin.verts.push(*v);
            skin.verts.len() as u32 - 1
        }
    };
    let ring = ring.iter().map(&mut index).collect();
    skin.pieces.push(SkinPiece {
        ring,
        normal,
        material: MaterialId(0),
        source,
    });
}

/// The face of a cell whose plane looks along `n`.
fn facing(c: &Cell, n: V3) -> usize {
    c.sides().position(|(_, p)| p.n.dot(n) > 0.999).unwrap()
}

/// Two boxes side by side, and which faces they share.
fn pair(f: &Frame) -> (Vec<Cell>, [(usize, usize); 2]) {
    let cells = vec![
        cell(f, [0.0; 3], [2.0, 1.0, 1.0]),
        cell(f, [2.0, 0.0, 0.0], [3.0, 1.0, 1.0]),
    ];
    let shared = [(0, facing(&cells[0], f.x)), (1, facing(&cells[1], -f.x))];
    (cells, shared)
}

#[test]
fn the_boundary_of_one_box_and_of_two() {
    // Mirrored too: the frame's x is then still the direction from the one box to the other.
    for (name, f) in frames() {
        let (cells, shared) = pair(&f);
        for (cells, hidden) in [(&cells[..1], &shared[..0]), (&cells[..], &shared[..])] {
            let s = skin_without(cells, hidden);
            assert_eq!(check::k3(&s), Ok(()), "{name}");
            assert_eq!(check::k4(cells, &s), Ok(()), "{name}");
        }
    }
    assert_eq!(check::k3(&Skin::default()), Ok(()));
    assert_eq!(check::k4(&[], &Skin::default()), Ok(()));
}

#[test]
fn a_small_box_on_a_large_one_shows_the_ring_around_it() {
    let f = Frame::WORLD;
    let cells = vec![
        cell(&f, [0.0; 3], [3.0, 1.0, 1.0]),
        cell(&f, [1.0, 0.0, 1.0], [2.0, 1.0, 2.0]),
    ];
    let (top, under) = (
        (0, facing(&cells[0], V3::Z)),
        (1, facing(&cells[1], -V3::Z)),
    );
    let mut s = skin_without(&cells, &[top, under]);
    let source = (0, top.1 as u16);
    let ring = |x0: f64, x1: f64| {
        [(x0, 0.0), (x1, 0.0), (x1, 1.0), (x0, 1.0)].map(|(x, y)| P3i::snap(V3::new(x, y, 1.0)))
    };
    push(&mut s, &ring(0.0, 1.0), V3::Z, source);
    // One side missing: the area is short, and the edges do not balance.
    assert_eq!(check::k4(&cells, &s).unwrap_err().invariant, Invariant::K4);
    assert_eq!(check::k3(&s).unwrap_err().invariant, Invariant::K3);
    push(&mut s, &ring(2.0, 3.0), V3::Z, source);
    assert_eq!(check::k4(&cells, &s), Ok(()));
    // K3 still fails: the long sides run past the corners of the small box until they are made conforming (5.4 step 4).
    assert_eq!(check::k3(&s).unwrap_err().invariant, Invariant::K3);
}

#[test]
fn k3_finds_an_edge_without_its_reverse() {
    let (cells, shared) = pair(&Frame::WORLD);
    let good = skin_without(&cells, &shared);
    let mut hole = good.clone();
    hole.pieces.pop();
    let mut turned = good.clone();
    turned.pieces[0].ring.reverse();
    let mut lost = good.clone();
    lost.pieces[0].ring[0] = 99;
    let mut stuck = good.clone();
    stuck.pieces[0].ring[1] = stuck.pieces[0].ring[0];
    for (what, s) in [
        ("a hole", hole),
        ("a piece turned over", turned),
        ("no such vertex", lost),
        ("an edge to itself", stuck),
    ] {
        assert_eq!(
            check::k3(&s).unwrap_err().invariant,
            Invariant::K3,
            "{what}"
        );
    }
    // Two bodies along one edge: each directed edge there occurs twice, and so does its reverse.
    let f = Frame::WORLD;
    let touching = [
        cell(&f, [0.0; 3], [1.0; 3]),
        cell(&f, [1.0, 1.0, 0.0], [2.0, 2.0, 1.0]),
    ];
    assert_eq!(check::k3(&skin_without(&touching, &[])), Ok(()));
}

#[test]
fn k4_finds_every_way_in_which_a_skin_is_not_the_boundary() {
    for (name, f) in frames() {
        let (cells, shared) = pair(&f);
        let good = skin_without(&cells, &shared);
        let broken = |what: &str, s: Skin| {
            let found = check::k4(&cells, &s);
            assert_eq!(
                found.map_err(|e| e.invariant),
                Err(Invariant::K4),
                "{name}: {what}"
            );
        };
        broken(
            "the membrane between the two is shown",
            skin_without(&cells, &[]),
        );
        broken(
            "one side of the membrane is shown",
            skin_without(&cells, &shared[..1]),
        );
        let mut s = good.clone();
        s.pieces.remove(3);
        broken("a piece is missing", s);
        let mut s = good.clone();
        s.pieces.push(s.pieces[2].clone());
        broken("a piece is there twice", s);
        let mut s = good.clone();
        s.pieces[2].normal = -s.pieces[2].normal;
        broken("a normal points inward", s);
        let mut s = good.clone();
        s.pieces[2].ring.reverse();
        broken("a ring runs the wrong way", s);
        let mut s = good.clone();
        s.pieces[2].source = (7, 0);
        broken("a piece names a cell that is not there", s);
        let mut s = good.clone();
        s.pieces[2].source.0 = 1 - s.pieces[2].source.0;
        broken("a piece names the wrong cell", s);
        let mut s = good.clone();
        let v = s.pieces[2].ring[0] as usize;
        s.verts[v].0[2] += 200;
        s.verts[v].0[0] += 200;
        s.verts[v].0[1] += 200;
        broken("a vertex is moved", s);
    }
}
