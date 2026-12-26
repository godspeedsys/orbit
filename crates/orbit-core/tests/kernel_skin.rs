//! Skin extraction (5.4) and `Skin::cut` (5.3), on bodies whose skins can be counted by hand.

mod kernel_util;

use kernel_util::*;
use orbit_core::kernel::tol::*;
use orbit_core::kernel::{
    check, settle, skin, skin_with, Cell, EdgeClass, FaceOrigin, Loop2, Skin, SkinError, Solid,
};
use orbit_core::num::{Frame, Plane, V2};
use orbit_core::value::ShapeExpr;
use orbit_core::MaterialId;
use std::sync::Arc;

/// A skin that is closed, fits its cells and holds their volume.
#[track_caller]
fn sound(cells: &[Cell], what: &str) -> Skin {
    let s = skin(cells).unwrap_or_else(|e| panic!("{what}: {e}"));
    assert_eq!(check::k3(&s), Ok(()), "{what}");
    assert_eq!(check::k4(cells, &s), Ok(()), "{what}");
    let volume: f64 = cells.iter().map(Cell::volume).sum();
    assert!(
        (s.volume() - volume).abs() < 1e-3,
        "{what}: {} and {volume}",
        s.volume()
    );
    s
}

fn creases(s: &Skin) -> usize {
    s.edges
        .iter()
        .filter(|e| e.class == EdgeClass::Crease)
        .count()
}

fn area(l: &Loop2) -> f64 {
    let n = l.pts.len();
    (0..n)
        .map(|i| l.pts[i].cross(l.pts[(i + 1) % n]))
        .sum::<f64>()
        / 2.0
}

fn total(loops: &[Loop2]) -> f64 {
    loops.iter().map(area).sum()
}

fn level(f: &Frame, h: f64) -> Plane {
    plane(f, [0.0, 0.0, 1.0], h)
}

#[test]
fn the_skin_of_a_box() {
    for (name, f) in frames() {
        let s = sound(&block(&f, [0.0; 3], [3.0, 2.0, 1.0]).cells, name);
        assert_eq!(
            (s.verts.len(), s.pieces.len(), s.edges.len()),
            (8, 6, 12),
            "{name}"
        );
        assert_eq!(creases(&s), 12);
        assert_eq!(s.faces().len(), 6);
        assert!(
            s.verts.windows(2).all(|w| w[0] < w[1]),
            "{name}: vertices in order"
        );
    }
    assert_eq!(skin(&[]), Ok(Skin::default()));
}

#[test]
fn cells_that_share_a_face_have_one_skin() {
    for (name, f) in frames() {
        let a = cell(&f, [0.0; 3], [2.0, 2.0, 1.0]);
        // Of the same height and depth: a box again, with no edge drawn where the two meet.
        let s = sound(
            &[a.clone(), cell(&f, [2.0, 0.0, 0.0], [5.0, 2.0, 1.0])],
            name,
        );
        assert_eq!(s.pieces.len(), 10, "{name}");
        assert_eq!(s.faces().len(), 6, "{name}");
        // Its four long edges are each in two parts.
        assert_eq!(creases(&s), 16, "{name}");
        // Half as high: the upper half of the shared face shows, and the edge between the cells is a crease.
        let s = sound(
            &[a.clone(), cell(&f, [2.0, 0.0, 0.0], [5.0, 2.0, 0.5])],
            name,
        );
        assert_eq!(s.faces().len(), 8, "{name}");
        // A smaller box on the middle of the top: the top has a hole in it.
        let s = sound(
            &[a.clone(), cell(&f, [0.5, 0.5, 1.0], [1.5, 1.5, 2.0])],
            name,
        );
        assert_eq!((s.faces().len(), s.verts.len()), (11, 16), "{name}");
        assert_eq!(creases(&s), 24, "{name}");
        // Two on it, that share a part of an edge each with the top's border.
        let s = sound(
            &[
                a,
                cell(&f, [0.0, 0.0, 1.0], [0.5, 0.5, 2.0]),
                cell(&f, [1.5, 1.0, 1.0], [2.0, 2.0, 2.0]),
            ],
            name,
        );
        // Each covers a corner of the top and shows a top and two sides of its own; the other two go on below.
        assert_eq!(s.faces().len(), 6 + 2 * 3, "{name}");
    }
}

#[test]
fn the_skin_of_a_wall_with_a_window() {
    for (name, f) in frames() {
        let wall = block(&f, [0.0; 3], [4.0, 0.2, 2.7]);
        let (cut, _) = wall.subtract(&block(&f, [1.0, -1.0, 0.9], [2.2, 1.0, 2.1]));
        let s = sound(&cut.cells, name);
        // The wall's six faces and the four sides of the hole; the wall's twelve edges and the hole's.
        assert_eq!(s.faces().len(), 10, "{name}");
        let drawn = |s: &Skin| {
            let v = |i: u32| s.verts[i as usize].to_v3();
            s.edges
                .iter()
                .map(|e| (v(e.a) - v(e.b)).length())
                .sum::<f64>()
        };
        let expected = 4.0 * (4.0 + 0.2 + 2.7) + 4.0 * (1.2 + 1.2 + 0.2);
        assert!((drawn(&s) - expected).abs() < 1e-3, "{name}: {}", drawn(&s));
    }
}

/// "Equal multiplicity, not exactly once: two cells may touch along an edge."
#[test]
fn cells_that_touch_along_an_edge_or_at_a_corner() {
    for (name, f) in frames() {
        let a = cell(&f, [0.0; 3], [1.0, 1.0, 1.0]);
        for (what, lo, verts) in [
            ("an edge", [1.0, 1.0, 0.0], 14),
            ("a corner", [1.0, 1.0, 1.0], 15),
            ("nothing", [1.0, 1.0, 1.5], 16),
        ] {
            let b = cell(&f, lo, [lo[0] + 1.0, lo[1] + 1.0, lo[2] + 1.0]);
            let s = sound(&[a.clone(), b], &format!("{name}, {what}"));
            assert_eq!(
                (s.pieces.len(), s.verts.len()),
                (12, verts),
                "{name}, {what}"
            );
        }
    }
}

/// A coarse edge meets finer ones: every vertex on it is taken in.
#[test]
fn an_edge_takes_the_vertices_of_its_neighbours() {
    for (name, f) in frames() {
        let mut cells = vec![cell(&f, [0.0, 0.0, 0.0], [6.0, 1.0, 1.0])];
        for i in 0..6 {
            let x = f64::from(i);
            cells.push(cell(&f, [x, 1.0, 0.0], [x + 1.0, 2.0, 1.0]));
        }
        let s = sound(&cells, name);
        assert_eq!(s.faces().len(), 6, "{name}: a box");
        // The top of the large cell has the seam's five inner vertices.
        let top = s
            .pieces
            .iter()
            .find(|p| p.source.0 == 0 && p.normal.dot(f.z) > 0.9)
            .unwrap();
        assert_eq!(top.ring.len(), 9, "{name}");
    }
}

#[test]
fn facets_of_one_surface_are_smooth() {
    let column = |r: f64| {
        Arc::new(ShapeExpr::Cylinder {
            r,
            h: 3.0,
            facets: 16,
        })
    };
    for (name, f) in frames() {
        let one = Solid::from_shape(&column(0.3), &f).unwrap();
        let s = sound(&one.cells, name);
        assert_eq!(s.pieces.len(), 18, "{name}");
        assert_eq!(
            (creases(&s), s.edges.len()),
            (32, 48),
            "{name}: the two rims, and the facets' edges"
        );
        // Bored out: the inner surface is a group of its own.
        let pipe = Arc::new(ShapeExpr::Diff(
            column(0.3),
            at(
                0.0,
                0.0,
                -1.0,
                Arc::new(ShapeExpr::Cylinder {
                    r: 0.2,
                    h: 5.0,
                    facets: 16,
                }),
            ),
        ));
        let pipe = Solid::from_shape(&pipe, &f).unwrap();
        let s = sound(&pipe.cells, name);
        let long = |e: &&orbit_core::kernel::SkinEdge| {
            let v = |i: u32| s.verts[i as usize].to_v3();
            let d = v(e.a) - v(e.b);
            (d.length() - 3.0).abs() < 1e-3
        };
        let up: Vec<EdgeClass> = s.edges.iter().filter(long).map(|e| e.class).collect();
        assert_eq!(up, vec![EdgeClass::Smooth; 32], "{name}");
    }
}

#[test]
fn pieces_carry_the_material_and_the_finish() {
    let f = Frame::WORLD;
    let mut a = cell(&f, [0.0; 3], [2.0, 2.0, 1.0]);
    let b = cell(&f, [2.0, 0.0, 0.0], [4.0, 2.0, 1.0]);
    let top = a.sides().position(|(_, p)| p.n.z > 0.9).unwrap();
    a.faces[top].origin = FaceOrigin {
        finish: Some(MaterialId(9)),
        ..FaceOrigin::CUT
    };
    let cells = [a, b];
    let s = skin_with(&cells, |c| {
        if *c == cells[0] {
            MaterialId(1)
        } else {
            MaterialId(2)
        }
    })
    .unwrap();
    assert_eq!(check::k3(&s), Ok(()));
    for p in &s.pieces {
        let expected = match p.source {
            (0, face) if usize::from(face) == top => 9,
            (cell, _) => u128::from(cell) + 1,
        };
        assert_eq!(p.material, MaterialId(expected), "{:?}", p.source);
    }
    // "An edge shared by two coplanar pieces of the same material is interior": of two materials it is drawn.
    assert_eq!(s.faces().len(), 10);
    assert_eq!(
        skin(&cells).unwrap().faces().len(),
        7,
        "the finished top is still a face of its own"
    );
}

/// "A group that chains across more than `2·T_ON` is `E-INTERNAL`."
#[test]
fn faces_in_a_chain_of_planes_are_refused() {
    let f = Frame::WORLD;
    let steps = |n: i32| -> Vec<Cell> {
        (0..n)
            .map(|i| {
                cell(
                    &f,
                    [f64::from(i), 0.0, 0.0],
                    [f64::from(i) + 1.0, 1.0, 1.0 + 2.9 * RES * f64::from(i)],
                )
            })
            .collect()
    };
    assert!(skin(&steps(3)).is_ok());
    assert!(matches!(skin(&steps(4)), Err(SkinError::PlaneChain { .. })));
}

#[test]
fn a_skin_does_not_depend_on_the_order_of_the_cells() {
    for (name, f) in frames() {
        let body = block(&f, [0.0; 3], [3.0, 2.0, 1.0]);
        let cut = body
            .subtract(&block(&f, [1.0, 0.5, -1.0], [2.0, 1.5, 0.6]))
            .0;
        let one = sound(&cut.cells, name);
        assert_eq!(skin(&cut.cells).unwrap(), one, "{name}: twice the same");
        let mut back = cut.cells.clone();
        back.reverse();
        let two = sound(&back, name);
        assert_eq!(
            (&one.verts, one.faces().len()),
            (&two.verts, two.faces().len()),
            "{name}"
        );
        let ends = |s: &Skin| s.edges.iter().map(|e| (e.a, e.b)).collect::<Vec<_>>();
        assert_eq!(ends(&one), ends(&two), "{name}: the same lines are drawn");
    }
}

#[test]
fn cut_is_half_open() {
    for (name, f) in frames() {
        // A floor from 0 to 0.3 with a post on it.
        let floor = cell(&f, [0.0; 3], [4.0, 3.0, 0.3]);
        let post = cell(&f, [1.0, 1.0, 0.3], [1.5, 1.5, 2.0]);
        let s = sound(&[floor, post], name);
        for (h, count, expected) in [
            (-0.1, 0, 0.0),
            (0.0, 1, 12.0),
            (0.15, 1, 12.0),
            // "A cut exactly at a floor's top shows what stands on the floor, once."
            (0.3, 1, 0.25),
            (1.0, 1, 0.25),
            (2.0, 0, 0.0),
            (3.0, 0, 0.0),
        ] {
            for h in [h, h + 0.5 * RES, h - 0.5 * RES] {
                let loops = s.cut(&level(&f, h));
                assert_eq!(loops.len(), count, "{name} at {h}");
                assert!(
                    (total(&loops) - expected).abs() < 1e-4,
                    "{name} at {h}: {}",
                    total(&loops)
                );
                assert!(loops.iter().all(|l| l.pts.len() == 4), "{name} at {h}");
            }
        }
    }
}

#[test]
fn cut_gives_contours_and_holes_that_agree_with_the_section() {
    for (name, f) in frames() {
        let body = block(&f, [0.0; 3], [4.0, 3.0, 2.0]);
        let shaft = block(&f, [1.0, 1.0, -1.0], [2.0, 2.0, 3.0]);
        let notch = block(&f, [3.0, -1.0, 1.0], [5.0, 1.0, 3.0]);
        let s = settle(body.subtract(&shaft).0.subtract(&notch).0.cells);
        let solid = Solid { cells: s.cells };
        let skin = sound(&solid.cells, name);
        let low = skin.cut(&level(&f, 0.5));
        let mut areas: Vec<f64> = low.iter().map(area).collect();
        areas.sort_by(f64::total_cmp);
        assert_eq!(areas.len(), 2, "{name}");
        assert!(
            (areas[0] + 1.0).abs() < 1e-4,
            "{name}: a hole runs clockwise"
        );
        assert!((areas[1] - 12.0).abs() < 1e-4, "{name}");
        let planes = [
            level(&f, 0.5),
            level(&f, 1.0),
            level(&f, 1.7),
            plane(&f, [1.0, 0.0, 0.0], 1.5),
            plane(&f, [1.0, 0.0, 0.0], 1.0),
            plane(&f, [0.3, -0.5, 0.8], 0.9),
            plane(&f, [1.0, 1.0, 1.0], 2.0),
        ];
        for (i, p) in planes.iter().enumerate() {
            let (by_skin, by_cells) = (total(&skin.cut(p)), solid.section(p).area());
            assert!(
                (by_skin - by_cells).abs() < 1e-3,
                "{name}, plane {i}: {by_skin} and {by_cells}"
            );
        }
        assert!(
            skin.cut(&Plane {
                n: f.z * 2.0,
                d: 1.0
            })
            .is_empty(),
            "no plane"
        );
        assert!(Skin::default().cut(&level(&f, 0.0)).is_empty());
    }
}

/// The loops read in the frame of the plane (5.2): `x` is the horizontal direction `ẑ × n`, `y = n × x`.
#[test]
fn cut_reads_in_the_frame_of_the_plane() {
    let s = skin(&[cell(&Frame::WORLD, [1.0, 2.0, 3.0], [2.0, 4.0, 7.0])]).unwrap();
    let extent = |p: Plane| {
        let l = s.cut(&p).remove(0);
        let (x, y): (Vec<f64>, Vec<f64>) = l.pts.iter().map(|p: &V2| (p.x, p.y)).unzip();
        let span = |v: &[f64]| {
            (
                v.iter().copied().fold(f64::MAX, f64::min),
                v.iter().copied().fold(f64::MIN, f64::max),
            )
        };
        (span(&x), span(&y))
    };
    let w = Frame::WORLD;
    assert_eq!(extent(level(&w, 5.0)), ((1.0, 2.0), (2.0, 4.0)));
    // Looking at a section from the south, x is east and y up.
    assert_eq!(
        extent(plane(&w, [0.0, -1.0, 0.0], -3.0)),
        ((1.0, 2.0), (3.0, 7.0))
    );
    assert_eq!(
        extent(plane(&w, [1.0, 0.0, 0.0], 1.5)),
        ((2.0, 4.0), (3.0, 7.0))
    );
}
