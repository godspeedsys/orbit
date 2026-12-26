//! The floor's slab (4.7, 8.2): cells from an outline and a thickness, wells cut out of it, faces and anchors (4.3). Every
//! number expected is worked out here from the case's own dimensions.

mod plan_support;

use std::f64::consts::PI;
use std::sync::Arc;

use orbit_base::bundle::HostForm;
use orbit_core::ids::InstId;
use orbit_core::kernel::{check, settle, skin, ConvexRegion, PathError, Solid};
use orbit_core::kinds::floor::{shaft, written_outline, Slab};
use orbit_core::kinds::plan::free_edges;
use orbit_core::kinds::AnchorClass;
use orbit_core::num::{Frame, V2, V3};
use orbit_core::value::Path2;
use plan_support::*;

const PLAIN: Turn = TURNS[0];
const FLOOR: InstId = InstId(10);

/// A frame at (x, y, z) turned by `by`, mirrored in its own x first when asked.
fn frame(x: f64, y: f64, z: f64, by: f64, mirrored: bool) -> Frame {
    let (s, c) = by.sin_cos();
    let flip = if mirrored { -1.0 } else { 1.0 };
    Frame {
        origin: V3::new(x, y, z),
        x: V3::new(c, s, 0.0) * flip,
        y: V3::new(-s, c, 0.0),
        z: V3::Z,
    }
}

fn poses() -> [Frame; 5] {
    [
        Frame::WORLD,
        frame(3.7, -2.1, 0.0, PI / 6.0, false),
        frame(-812.3, 433.7, 12.0, 1.234, false),
        frame(5.0, 1.0, 0.0, 0.0, true),
        frame(3.7, -2.1, 0.0, PI / 6.0, true),
    ]
}

/// The path as a document writes it: every vertex in the block's own frame, none a point.
fn written(path: &Path2) -> Path2 {
    Path2 {
        fixed: Vec::new(),
        ..path.clone()
    }
}

fn slab(frame: Frame, outline: &Path2, top: f64, thickness: f64) -> Slab {
    let outline = written_outline(&frame, &written(outline), &[]).unwrap();
    Slab {
        inst: FLOOR,
        frame,
        outline: vec![Arc::new(outline)],
        top,
        thickness,
    }
}

fn volume(cells: &[orbit_core::kernel::Cell]) -> f64 {
    cells.iter().map(|c| c.volume()).sum()
}

fn plane_count(cells: &[orbit_core::kernel::Cell], n: V3) -> usize {
    let sides = cells.iter().flat_map(|c| c.sides());
    sides.filter(|(_, p)| (p.n - n).length() < 1e-9).count()
}

// ---- The outline ----

#[test]
fn a_vertex_that_is_a_point_stays_where_it_is() {
    // 4.2: an anchor's point in a path is in the world, and the vertices written beside it are in the block's frame.
    for f in poses() {
        let world = |x: f64, y: f64| f.point(V3::new(x, y, 0.0)).xy();
        let own = rect(0.0, 0.0, 8.0, 6.0, &PLAIN);
        let mixed = Path2 {
            pts: vec![v(0.0, 0.0), world(8.0, 0.0), world(8.0, 6.0), v(0.0, 6.0)],
            fixed: vec![false, true, true, false],
            ..own.clone()
        };
        let all = Path2 {
            pts: own.pts.iter().map(|p| world(p.x, p.y)).collect(),
            fixed: vec![true; 4],
            ..own.clone()
        };
        let want = written_outline(&f, &written(&own), &[]).unwrap();
        for path in [mixed, all] {
            let got = written_outline(&f, &path, &[]).unwrap();
            assert_eq!(got.labels, want.labels);
            assert_eq!(got.fixed, vec![true; 4]);
            for (a, b) in got.pts.iter().zip(&want.pts) {
                assert!((*a - *b).length() < 1e-9);
            }
        }
    }
}

#[test]
fn a_hole_is_placed_as_it_is_written() {
    // The same hole four ways: its own path, as points or not, and in the outline's, with the outline as points or not.
    for f in poses() {
        let world = |x: f64, y: f64| f.point(V3::new(x, y, 0.0)).xy();
        let outer = written(&rect(0.0, 0.0, 8.0, 6.0, &PLAIN));
        let hole = written(&rect(2.0, 1.0, 3.0, 2.0, &PLAIN));
        let points = |p: &Path2| Path2 {
            pts: p.pts.iter().map(|p| world(p.x, p.y)).collect(),
            fixed: vec![true; 4],
            ..p.clone()
        };
        let with = |outer: Path2, ring: &Path2| Path2 {
            holes: vec![ring.pts.clone()],
            ..outer
        };
        for (outline, holes) in [
            (outer.clone(), vec![hole.clone()]),
            (outer.clone(), vec![points(&hole)]),
            (with(outer.clone(), &hole), vec![]),
            (with(points(&outer), &points(&hole)), vec![]),
        ] {
            let got = written_outline(&f, &outline, &holes).unwrap();
            assert_eq!(got.holes.len(), 1);
            for (x, y) in [(2.0, 1.0), (5.0, 1.0), (5.0, 3.0), (2.0, 3.0)] {
                let near = |p: &V2| (*p - world(x, y)).length() < 1e-9;
                assert_eq!(got.holes[0].iter().filter(|p| near(p)).count(), 1);
            }
            let cells = Solid::prism(&got, 0.0, 0.25).unwrap().cells;
            assert!((volume(&cells) - (48.0 - 6.0) * 0.25).abs() < 1e-4);
        }
    }
}

// ---- Cells ----

#[test]
fn a_slab_hangs_below_its_top() {
    for f in poses() {
        let s = slab(f, &rect(0.0, 0.0, 8.0, 6.0, &PLAIN), 2.7, 0.25);
        let cut = s.cut(&[]).unwrap();
        assert_eq!(cut.cells.len(), 1);
        assert_eq!((cut.dropped.len(), cut.removed.len()), (0, 0));
        assert!((volume(&cut.cells) - 8.0 * 6.0 * 0.25).abs() < 1e-4);
        assert!((s.area() - 48.0).abs() < 1e-4);
        assert_eq!(s.base(), 2.45);
        for v in &cut.cells[0].verts {
            let z = v.to_v3().z;
            assert!((z - 2.7).abs() < 1e-6 || (z - 2.45).abs() < 1e-6);
        }
        assert_eq!(cut.cells[0].tag.inst, FLOOR);
        assert_eq!(&*cut.cells[0].tag.role, "slab");
    }
}

#[test]
fn a_side_face_has_the_number_of_its_edge() {
    // Two parts, the first with a hole: 4 + 4 edges, then 4. So the bottom is 12 and the top 13.
    let hole = path(&[(1.0, 1.0), (2.0, 1.0), (2.0, 2.0), (1.0, 2.0)], &PLAIN);
    let first = written_outline(&Frame::WORLD, &rect(0.0, 0.0, 4.0, 3.0, &PLAIN), &[hole]).unwrap();
    let second = rect(10.0, 0.0, 2.0, 2.0, &PLAIN);
    let s = Slab {
        inst: FLOOR,
        frame: Frame::WORLD,
        outline: vec![Arc::new(first), Arc::new(second)],
        top: 0.0,
        thickness: 0.3,
    };
    assert!((s.area() - (12.0 - 1.0 + 4.0)).abs() < 1e-5);
    let cells = s.shell().unwrap();
    assert!((volume(&cells) - 15.0 * 0.3).abs() < 1e-5);
    let mut seen = std::collections::BTreeSet::new();
    let all = orbit_core::kinds::plan::edges(&s.outline);
    assert_eq!(all.len(), 12);
    for (i, c) in cells.iter().enumerate() {
        assert_eq!((c.tag.index, c.parent), (i as u32, i as u32));
        for (face, plane) in c.sides() {
            let f = face.origin.feature;
            match f {
                12 => assert!(plane.n.z < -0.999),
                13 => assert!(plane.n.z > 0.999),
                f if (f as usize) < 12 => {
                    let e = &all[f as usize];
                    let out = -(e.b - e.a).normalized().unwrap().perp();
                    assert!((plane.n - out.with_z(0.0)).length() < 1e-6, "{f}");
                    assert!((plane.n.dot(e.a.with_z(0.0)) - plane.d).abs() < 1e-5);
                }
                _ => assert_eq!(f, u32::MAX),
            }
            seen.insert(f);
        }
    }
    for f in 0..14 {
        assert!(seen.contains(&f), "{f}");
    }
}

#[test]
fn both_spellings_of_a_tray_give_the_same_cells() {
    // 4.2: `floor tray1 on living at (-1m, -5m) { outline: rect(15m, 10m) }` and the outline written where it lies.
    let at = slab(
        frame(-1.0, -5.0, 0.0, 0.0, false),
        &rect(0.0, 0.0, 15.0, 10.0, &PLAIN),
        0.0,
        0.4,
    );
    let there = slab(
        Frame::WORLD,
        &rect(-1.0, -5.0, 15.0, 10.0, &PLAIN),
        0.0,
        0.4,
    );
    assert_eq!(at.shell().unwrap(), there.shell().unwrap());
}

#[test]
fn an_l_slab_is_convex_cells_that_do_not_overlap() {
    let l = path(
        &[
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 4.0),
            (5.0, 4.0),
            (5.0, 9.0),
            (0.0, 9.0),
        ],
        &PLAIN,
    );
    for f in poses() {
        let cut = slab(f, &l, 0.0, 0.25).cut(&[]).unwrap();
        for c in &cut.cells {
            assert_eq!(check::k1(c), Ok(()));
        }
        for (i, a) in cut.cells.iter().enumerate() {
            for b in cut.cells.iter().skip(i + 1) {
                let of = |c: &orbit_core::kernel::Cell| Solid {
                    cells: vec![c.clone()],
                };
                assert!(Solid::intersect(&of(a), &of(b)).volume() < 1e-6);
            }
        }
        assert!((volume(&cut.cells) - (10.0 * 4.0 + 5.0 * 5.0) * 0.25).abs() < 1e-4);
    }
}

#[test]
fn what_is_no_slab() {
    let open = Path2 {
        closed: false,
        ..rect(0.0, 0.0, 2.0, 2.0, &PLAIN)
    };
    assert_eq!(
        written_outline(&Frame::WORLD, &open, &[]),
        Err(PathError::Open)
    );
    let ok = rect(0.0, 0.0, 2.0, 2.0, &PLAIN);
    assert_eq!(
        written_outline(&Frame::WORLD, &ok, &[open]),
        Err(PathError::Open)
    );
    let outside = path(&[(5.0, 5.0), (6.0, 5.0), (6.0, 6.0)], &PLAIN);
    assert!(matches!(
        written_outline(&Frame::WORLD, &ok, &[outside]),
        Err(PathError::HoleOutside { .. })
    ));
    assert_eq!(
        slab(Frame::WORLD, &ok, 0.0, 0.0).shell(),
        Err(PathError::Thin)
    );
}

// ---- Wells ----

#[test]
fn a_well_is_cut_through_the_whole_slab() {
    // Model A's deck, 7.6 by 5.6 m, and a well of 1.0 by 2.86 m in it.
    for f in poses() {
        let s = slab(f, &rect(0.0, 0.0, 7.6, 5.6, &PLAIN), 2.7, 0.25);
        let ring = [(2.0, 1.0), (3.0, 1.0), (3.0, 3.86), (2.0, 3.86)];
        let ring: Vec<V2> = ring
            .iter()
            .map(|p| f.point(V3::new(p.0, p.1, 0.0)).xy())
            .collect();
        let cut = s.cut(&[shaft(&ring).unwrap()]).unwrap();
        assert!((volume(&cut.cells) - (7.6 * 5.6 - 2.86) * 0.25).abs() < 1e-4);
        assert!((cut.removed[0].volume() - 2.86 * 0.25).abs() < 1e-4);
        assert_eq!(cut.dropped, []);
        for c in &cut.cells {
            assert_eq!(check::k1(c), Ok(()));
            assert_eq!(c.parent, 0);
        }
        // Its skin is that of a plate with one hole: 4 + 4 upright faces, a top and a bottom.
        let skin = skin(&cut.cells).unwrap();
        assert_eq!(skin.faces().len(), 10);
        assert!((skin.volume() - (7.6 * 5.6 - 2.86) * 0.25).abs() < 1e-4);
    }
}

#[test]
fn a_shaft_does_not_mind_the_sense_of_its_ring() {
    let ring = [v(1.0, 1.0), v(2.0, 1.0), v(2.0, 2.0)];
    let back: Vec<V2> = ring.iter().rev().copied().collect();
    let s = slab(Frame::WORLD, &rect(0.0, 0.0, 3.0, 3.0, &PLAIN), 0.0, 0.2);
    for r in [&ring[..], &back] {
        let cut = s.cut(&[shaft(r).unwrap()]).unwrap();
        assert!((cut.removed[0].volume() - 0.5 * 0.2).abs() < 1e-6);
    }
    assert_eq!(shaft(&[v(0.0, 0.0), v(1.0, 0.0), v(2.0, 0.0)]), None);
    assert_eq!(shaft(&[]), None);
}

#[test]
fn wells_that_abut_or_overlap_are_cut_once() {
    // The well of a U comes as two flights and the strip between them (7.5). A second one laps over the first.
    let s = slab(Frame::WORLD, &rect(0.0, 0.0, 6.0, 5.0, &PLAIN), 0.0, 0.25);
    let r = |x0: f64, x1: f64| shaft(&[v(x0, 1.0), v(x1, 1.0), v(x1, 3.0), v(x0, 3.0)]).unwrap();
    let cut = s
        .cut(&[r(1.0, 2.0), r(2.0, 2.1), r(2.1, 3.1), r(3.0, 4.0)])
        .unwrap();
    assert!((volume(&cut.cells) - (30.0 - 6.0) * 0.25).abs() < 1e-5);
    let taken: Vec<f64> = cut.removed.iter().map(|r| r.volume() / 0.5).collect();
    for (got, want) in taken.iter().zip([1.0, 0.1, 1.0, 0.9]) {
        assert!((got - want).abs() < 1e-5, "{taken:?}");
    }
    // One beside the slab takes nothing and cuts nothing.
    let cut = s.cut(&[r(8.0, 9.0)]).unwrap();
    assert_eq!((cut.cells.len(), cut.removed[0].cells.len()), (1, 0));
}

#[test]
fn a_well_over_the_edge_leaves_a_notch_and_no_sliver() {
    let s = slab(Frame::WORLD, &rect(0.0, 0.0, 6.0, 5.0, &PLAIN), 0.0, 0.25);
    // A hatch that ends a third of a millimetre short of the slab's edge.
    let well = shaft(&[v(2.0, 3.0), v(3.0, 3.0), v(3.0, 4.9997), v(2.0, 4.9997)]).unwrap();
    let cut = s.cut(&[well]).unwrap();
    assert!(cut.cells.iter().all(|c| !c.is_sliver()));
    let left = volume(&cut.cells) + volume(&cut.dropped) + cut.removed[0].volume();
    assert!((left - 30.0 * 0.25).abs() < 1e-4);
}

#[test]
fn a_blind_pocket_leaves_the_slab_under_it() {
    let s = slab(Frame::WORLD, &rect(0.0, 0.0, 6.0, 5.0, &PLAIN), 0.0, 0.25);
    let mut pocket = shaft(&[v(1.0, 1.0), v(2.0, 1.0), v(2.0, 2.0), v(1.0, 2.0)]).unwrap();
    pocket.planes.push(orbit_core::num::Plane::through(
        V3::new(0.0, 0.0, -0.1),
        -V3::Z,
    ));
    let cut = s.cut(&[pocket]).unwrap();
    assert!((cut.removed[0].volume() - 0.1).abs() < 1e-6);
    // One face looking up inside the pocket, 100 mm down.
    let floors = cut.cells.iter().flat_map(|c| c.sides());
    let down = floors
        .filter(|(_, p)| p.n.z > 0.999 && (p.d + 0.1).abs() < 1e-6)
        .count();
    assert!(down >= 1);
    assert!(plane_count(&cut.cells, -V3::Z) >= 1);
    let _: &ConvexRegion = &shaft(&[v(0.0, 0.0), v(1.0, 0.0), v(0.0, 1.0)]).unwrap();
}

#[test]
fn a_mirrored_floor_is_the_mirror_image() {
    // The required test of 4.2, for an L with a hole and a well.
    let l = path(
        &[
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 4.0),
            (5.0, 4.0),
            (5.0, 9.0),
            (0.0, 9.0),
        ],
        &PLAIN,
    );
    let ring = |f: &Frame| -> Vec<V2> {
        [(1.0, 1.0), (3.0, 1.0), (3.0, 3.0), (1.0, 3.0)]
            .iter()
            .map(|p| f.point(V3::new(p.0, p.1, 0.0)).xy())
            .collect()
    };
    let solve = |mirrored: bool| {
        let f = frame(0.0, 0.0, 0.0, 0.0, mirrored);
        slab(f, &l, 0.0, 0.25)
            .cut(&[shaft(&ring(&f)).unwrap()])
            .unwrap()
            .cells
    };
    let (plain, mirrored) = (solve(false), solve(true));
    // Reflect the first in x = 0 and compare as point sets.
    let mut image = Solid::default();
    for c in &mirrored {
        let planes: Vec<_> = c
            .planes
            .iter()
            .map(|p| orbit_core::num::Plane {
                n: V3::new(-p.n.x, p.n.y, p.n.z),
                d: p.d,
            })
            .collect();
        image
            .cells
            .extend(orbit_core::kernel::Cell::from_planes(&planes));
    }
    let plain = Solid { cells: plain };
    assert!((plain.volume() - image.volume()).abs() < 1e-5);
    assert!((Solid::intersect(&plain, &image).volume() - plain.volume()).abs() < 1e-5);
    assert_eq!(settle(plain.cells).dropped, []);
}

// ---- Anchors ----

#[test]
fn the_faces_of_a_slab() {
    for f in poses() {
        let s = slab(f, &rect(0.0, 0.0, 8.0, 6.0, &PLAIN), 2.7, 0.25);
        for (name, normal, size, slab_host) in [
            ("top_face", V3::Z, (8.0, 6.0), true),
            ("bottom_face", -V3::Z, (8.0, 6.0), true),
            ("south", -V3::Y, (8.0, 0.25), false),
            ("east", V3::X, (6.0, 0.25), false),
            ("north", V3::Y, (8.0, 0.25), false),
            ("west", -V3::X, (6.0, 0.25), false),
        ] {
            let a = s.anchor(name, &[]).unwrap();
            assert_eq!(
                (a.class, a.owner, &*a.name),
                (AnchorClass::Face, FLOOR, name)
            );
            assert!(!a.frame.is_reflection(), "{name}");
            // Its normal is that of the floor's own frame, carried along.
            assert!((a.frame.z - f.vector(normal)).length() < 1e-9, "{name}");
            assert!(
                (a.extent - v(size.0, size.1)).length() < 1e-9,
                "{name} {:?}",
                a.extent
            );
            let want = if slab_host {
                HostForm::Slab { thickness: 0.25 }
            } else {
                HostForm::None
            };
            assert_eq!(a.host, want);
            // The four corners of the face are corners of the slab: the frame starts at the bottom left.
            for (x, y) in [
                (0.0, 0.0),
                (a.extent.x, 0.0),
                (a.extent.x, a.extent.y),
                (0.0, a.extent.y),
            ] {
                let p = a.frame.point(V3::new(x, y, 0.0));
                let own = f.local_point(p);
                assert!(
                    [0.0, 8.0].iter().any(|c| (own.x - c).abs() < 1e-9),
                    "{name} {own:?}"
                );
                assert!(
                    [0.0, 6.0].iter().any(|c| (own.y - c).abs() < 1e-9),
                    "{name} {own:?}"
                );
                assert!(
                    [2.45, 2.7].iter().any(|c| (p.z - c).abs() < 1e-9),
                    "{name} {p:?}"
                );
            }
            if !slab_host {
                assert!((a.frame.y - V3::Z).length() < 1e-9, "y is up the face");
            }
        }
    }
}

#[test]
fn the_points_of_a_slab() {
    for f in poses() {
        let s = slab(f, &rect(-1.0, -5.0, 15.0, 10.0, &PLAIN), 0.0, 0.4);
        for (name, x, y) in [
            ("sw", -1.0, -5.0),
            ("se", 14.0, -5.0),
            ("ne", 14.0, 5.0),
            ("nw", -1.0, 5.0),
            ("center", 6.5, 0.0),
            ("south.start", -1.0, -5.0),
            ("south.end", 14.0, -5.0),
            ("west.start", -1.0, 5.0),
            ("west.end", -1.0, -5.0),
        ] {
            let a = s.anchor(name, &[]).unwrap();
            assert_eq!(
                (a.class, a.extent, &a.host),
                (AnchorClass::Point, V2::ZERO, &HostForm::None)
            );
            let want = f.point(V3::new(x, y, 0.0)).xy().with_z(-0.4);
            assert!(
                (a.frame.origin - want).length() < 1e-9,
                "{name}: {:?} {want:?}",
                a.frame.origin
            );
            assert!(!a.frame.is_reflection());
        }
        for none in ["", "south.middle", "up", "north_1", ".start", "e0"] {
            assert_eq!(s.anchor(none, &[]), None, "{none}");
        }
    }
}

#[test]
fn the_corners_of_an_l_are_those_of_its_box() {
    let l = path(
        &[
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 4.0),
            (5.0, 4.0),
            (5.0, 9.0),
            (0.0, 9.0),
        ],
        &PLAIN,
    );
    let s = slab(Frame::WORLD, &l, 0.0, 0.25);
    assert_eq!(
        s.anchor("ne", &[]).unwrap().frame.origin,
        V3::new(10.0, 9.0, -0.25)
    );
    // No labels: the edges go by their numbers.
    let e = s.anchor("e2", &[]).unwrap();
    assert_eq!(
        (e.frame.origin, e.extent),
        (V3::new(10.0, 4.0, -0.25), v(5.0, 0.25))
    );
}

#[test]
fn the_free_runs_have_faces() {
    for t in TURNS {
        // A wall in the middle of the west side, from y = 2.5 to 4.
        let s = Slab {
            inst: FLOOR,
            frame: Frame::WORLD,
            outline: vec![Arc::new(rect(0.0, 0.0, 8.0, 6.0, &t))],
            top: 0.0,
            thickness: 0.25,
        };
        let w = wall(1, &[(0.0, 4.0), (0.0, 2.5)]).body(Body::Left).top(2.7);
        let free = free_edges(&s.outline, (0.0, 0.9), &members(&[w], &t), &[0.0, 2.7]);
        let names = s.anchor_names(&free);
        for n in &names {
            assert!(s.anchor(n, &free).is_some(), "{n}");
        }
        let once: std::collections::BTreeSet<_> = names.iter().collect();
        assert_eq!(once.len(), names.len(), "{names:?}");
        // The northern part is 2 m long and starts at the corner; the other 2.5 m, and starts at the wall's end.
        for (name, y, length) in [
            ("west_1", 6.0, 2.0),
            ("west_2", 2.5, 2.5),
            ("west", 6.0, 6.0),
        ] {
            let a = s.anchor(name, &free).unwrap();
            assert!(
                (t.back(a.frame.origin.xy()) - v(0.0, y)).length() < 1e-6,
                "{name}"
            );
            assert!((a.extent.x - length).abs() < 1e-6, "{name}");
        }
    }
}

#[test]
fn a_floor_in_two_parts_names_their_edges_apart() {
    let s = Slab {
        inst: FLOOR,
        frame: Frame::WORLD,
        outline: vec![
            Arc::new(rect(0.0, 0.0, 2.0, 2.0, &PLAIN)),
            Arc::new(rect(5.0, 0.0, 3.0, 2.0, &PLAIN)),
        ],
        top: 0.0,
        thickness: 0.25,
    };
    assert_eq!(s.anchor("south_1", &[]).unwrap().extent.x, 2.0);
    assert_eq!(s.anchor("south_2", &[]).unwrap().extent.x, 3.0);
    assert_eq!(s.anchor("south", &[]), None);
    assert_eq!(s.anchor("top_face", &[]).unwrap().extent, v(8.0, 2.0));
    assert!((volume(&s.cut(&[]).unwrap().cells) - 10.0 * 0.25).abs() < 1e-6);
}

// ---- From the plan to the slab ----

#[test]
fn the_two_floors_of_model_a() {
    // An 8 by 6 m house with 200 mm walls and no heights written: the slab lies under the walls, the deck between them.
    for t in TURNS {
        let m = members(
            &[
                shell(1, 0.0, 0.0, 8.0, 6.0),
                wall(2, &[(5.0, 0.2), (5.0, 5.8)]),
            ],
            &t,
        );
        let ground = on_ground(&m, &[], &[auto(10, 0.0)]);
        let loft = on_loft(&m, &[], &[auto(10, 2.7)]);
        for (s, top, size) in [(ground, 0.0, 8.0 * 6.0), (loft, 2.7, 7.6 * 5.6)] {
            let floor = Slab {
                inst: FLOOR,
                frame: Frame::WORLD,
                outline: parts(&s, 10),
                top,
                thickness: 0.25,
            };
            let cut = floor.cut(&[]).unwrap();
            assert_eq!(cut.cells.len(), 1);
            assert!((volume(&cut.cells) - size * 0.25).abs() < 1e-3);
            assert!((floor.area() - size).abs() < 1e-3);
            assert!(floor.anchor("south", &[]).is_some());
        }
    }
}

#[test]
fn a_tray_that_cantilevers_past_what_carries_it() {
    // Model C's second tray at `tray1.at(3m, 80cm)`, 9 by 13 m and 400 mm thick, 2.9 m up, whatever stands below.
    let tray1 = frame(-1.0, -5.0, 0.0, 0.0, false);
    let at = tray1.point(V3::new(3.0, 0.8, 2.9));
    let own = frame(at.x, at.y, at.z, 0.0, false);
    let s = slab(own, &rect(0.0, 0.0, 9.0, 13.0, &PLAIN), 2.9, 0.4);
    let sw = s.anchor("sw", &[]).unwrap().frame.origin;
    assert!((sw - V3::new(2.0, -4.2, 2.5)).length() < 1e-9);
    // The core passes it: 3.4 by 2.8 m from (6, 2.4).
    let core = shaft(&[v(6.0, 2.4), v(9.4, 2.4), v(9.4, 5.2), v(6.0, 5.2)]).unwrap();
    let cut = s.cut(&[core]).unwrap();
    assert!((volume(&cut.cells) - (9.0 * 13.0 - 3.4 * 2.8) * 0.4).abs() < 1e-4);
}
