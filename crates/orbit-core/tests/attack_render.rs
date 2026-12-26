//! Adversarial tests of the scene and of picking (section 11.1 of docs/ARCHITECTURE.md), on inputs the unit tests do
//! not try: oblique and turned cells, the edge of the world, rays along edges and through vertices, hidden members of
//! a shared body. Every expected value is worked out here by hand or from first principles, never by calling the code
//! under test.

use std::collections::{BTreeMap, BTreeSet};

use orbit_core::eval::{InstFacts, InstInfo, InstState, Model};
use orbit_core::ids::{InstId, KindRef, MaterialId, RecordId};
use orbit_core::kernel::{
    Body, Cell, CellFace, CellTag, EdgeClass, FaceOrigin, Skin, SkinEdge, SkinPiece,
};
use orbit_core::num::{Aabb, P3i, Plane, MIN_FEATURE, V3};
use orbit_core::scene::{ItemMesh, Material, Scene, SceneStyle};

fn v(x: f64, y: f64, z: f64) -> V3 {
    V3::new(x, y, z)
}

/// A convex cell from its vertices and its faces, each a ring counter-clockwise seen from outside. The vertices are
/// snapped to the lattice first and the planes are taken from the snapped rings.
fn cell(inst: u128, verts: &[V3], rings: &[&[usize]]) -> Cell {
    let snapped: Vec<P3i> = verts.iter().map(|p| P3i::snap(*p)).collect();
    let at = |i: usize| snapped[i].to_v3();
    let planes: Vec<Plane> = rings
        .iter()
        .map(|r| {
            let n = (at(r[1]) - at(r[0]))
                .cross(at(r[2]) - at(r[0]))
                .normalized()
                .expect("a face has area");
            Plane::through(at(r[0]), n)
        })
        .collect();
    Cell {
        planes,
        verts: snapped,
        faces: rings
            .iter()
            .enumerate()
            .map(|(i, r)| CellFace {
                plane: i as u16,
                ring: r.iter().map(|v| *v as u16).collect(),
                origin: FaceOrigin {
                    feature: 0,
                    smooth: None,
                    finish: None,
                },
            })
            .collect(),
        tag: CellTag {
            inst: InstId(inst),
            part: 0,
            role: "body".into(),
            index: 0,
        },
        parent: 0,
    }
}

/// A body of cells that do not touch: its skin is the faces of its cells, and every edge of a cell is a crease.
fn body(id: u128, cells: Vec<Cell>, material: u128) -> Body {
    let mut skin = Skin::default();
    for (c, cell) in cells.iter().enumerate() {
        let base = skin.verts.len() as u32;
        skin.verts.extend(&cell.verts);
        let mut edges = BTreeSet::new();
        for (f, face) in cell.faces.iter().enumerate() {
            let ring: Vec<u32> = face.ring.iter().map(|v| base + u32::from(*v)).collect();
            for i in 0..ring.len() {
                let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
                edges.insert((a.min(b), a.max(b)));
            }
            skin.pieces.push(SkinPiece {
                ring,
                normal: cell.planes[f].n,
                material: MaterialId(material),
                source: (c as u32, f as u16),
            });
        }
        skin.edges.extend(edges.into_iter().map(|(a, b)| SkinEdge {
            a,
            b,
            class: EdgeClass::Crease,
        }));
    }
    Body {
        id: InstId(id),
        members: cells.iter().map(|c| c.tag.inst).collect(),
        shell: cells.clone(),
        cells,
        dropped: Vec::new(),
        skin,
    }
}

fn info(path: &str, parent: Option<u128>) -> InstInfo {
    InstInfo {
        kind: KindRef::Builtin("solid".into()),
        class: "object".into(),
        record: Some(RecordId(1)),
        parent: parent.map(InstId),
        path: path.into(),
        state: InstState::Evaluated,
        bodies: vec![],
        storeys: vec![],
        facts: InstFacts {
            rules: "none".into(),
            facts: vec![],
        },
    }
}

fn model(insts: Vec<(u128, InstInfo)>, bodies: Vec<Body>) -> Model {
    Model {
        seq: 0,
        insts: insts.into_iter().map(|(i, x)| (InstId(i), x)).collect(),
        bodies,
        claims: vec![],
        relations: vec![],
        roofs: vec![],
        stairs: vec![],
        presentations: BTreeMap::new(),
        diags: vec![],
        style: SceneStyle::default(),
        proof: Default::default(),
    }
}

const BOX_RINGS: [&[usize]; 6] = [
    &[0, 4, 6, 2],
    &[1, 3, 7, 5],
    &[0, 1, 5, 4],
    &[2, 6, 7, 3],
    &[0, 2, 3, 1],
    &[4, 5, 7, 6],
];

/// The corners of a box, numbered x + 2y + 4z, turned by an angle about the vertical through `about`.
fn box_verts(a: V3, b: V3, turn: f64, about: V3) -> Vec<V3> {
    let (s, c) = turn.sin_cos();
    (0..8)
        .map(|i| {
            let p = v(
                if i & 1 == 0 { a.x } else { b.x },
                if i & 2 == 0 { a.y } else { b.y },
                if i & 4 == 0 { a.z } else { b.z },
            ) - about;
            about + v(c * p.x - s * p.y, s * p.x + c * p.y, p.z)
        })
        .collect()
}

fn box_cell(inst: u128, a: V3, b: V3) -> Cell {
    cell(inst, &box_verts(a, b, 0.0, V3::ZERO), &BOX_RINGS)
}

/// The corner tetrahedron: the origin and the three unit points.
fn tetrahedron(inst: u128, at: V3) -> Cell {
    let verts = [
        at,
        at + V3::X,
        at + V3::Y,
        at + V3::Z,
    ];
    // bottom, south, west, and the oblique face x + y + z = 1
    cell(inst, &verts, &[&[0, 2, 1], &[0, 1, 3], &[0, 3, 2], &[1, 2, 3]])
}

fn close(a: f64, b: f64, by: f64) -> bool {
    (a - b).abs() <= by
}

// Picking against cells (11.1: "a ray against cells through an R-tree, returning the instance").

#[test]
fn a_tetrahedron_is_met_on_its_oblique_face_where_the_arithmetic_says() {
    let m = model(vec![], vec![body(1, vec![tetrahedron(7, V3::ZERO)], 1)]);
    // Along the face's own normal from (1, 1, 1): the face x + y + z = 1 is met at (1/3, 1/3, 1/3), 2/sqrt(3) away.
    let hit = m.pick(v(1.0, 1.0, 1.0), v(-3.0, -3.0, -3.0)).expect("met");
    assert_eq!(hit.inst, InstId(7));
    assert!(close(hit.t, 2.0 / 3f64.sqrt(), 1e-9), "{}", hit.t);
    for c in [hit.point.x, hit.point.y, hit.point.z] {
        assert!(close(c, 1.0 / 3.0, 1e-9), "{:?}", hit.point);
    }
    // Straight down at (0.2, 0.2): the face is at z = 0.6.
    let hit = m.pick(v(0.2, 0.2, 5.0), -V3::Z).expect("met");
    assert!(close(hit.t, 4.4, 1e-9) && close(hit.point.z, 0.6, 1e-9), "{hit:?}");
    // At (0.6, 0.6) the ray is inside the bounding box and outside the cell: x + y > 1 already.
    assert_eq!(m.pick(v(0.6, 0.6, 5.0), -V3::Z), None);
    // From below it is the bottom that is met, and from inside the cell is met at once.
    let hit = m.pick(v(0.2, 0.2, -2.0), V3::Z).expect("met");
    assert!(close(hit.t, 2.0, 1e-9), "{hit:?}");
    assert_eq!(m.pick(v(0.1, 0.1, 0.1), V3::X).map(|h| h.t), Some(0.0));
    // Behind the oblique face, looking away.
    assert_eq!(m.pick(v(1.0, 1.0, 1.0), v(1.0, 1.0, 1.0)), None);
}

#[test]
fn a_turned_box_is_met_on_its_turned_face() {
    // A box 4 by 2 by 3, turned 30 degrees about the vertical through the origin. Its south face, y = -1 before the
    // turn, has the normal (sin 30, -cos 30, 0) and still passes at distance 1 from the axis.
    let turn = 30f64.to_radians();
    let verts = box_verts(v(-2.0, -1.0, 0.0), v(2.0, 1.0, 3.0), turn, V3::ZERO);
    let m = model(vec![], vec![body(1, vec![cell(3, &verts, &BOX_RINGS)], 1)]);
    let n = v(turn.sin(), -turn.cos(), 0.0);
    // A ray straight north along x = 0 at z = 1: n·(0, y, 1) = 1 gives y = -1 / cos 30.
    let hit = m.pick(v(0.0, -10.0, 1.0), V3::Y).expect("met");
    let y = -1.0 / turn.cos();
    assert!(close(hit.point.y, y, 1e-5) && close(hit.t, 10.0 + y, 1e-5), "{hit:?}");
    assert!(close(n.dot(hit.point), 1.0, 1e-5));
    // The unturned box would be met at x = 1.9, y = -5 looking north (y = -1). The turned one has its south-east corner
    // at (2 cos 30 + sin 30, 2 sin 30 - cos 30) = (2.232, 0.134), so at x = 2.3 the ray passes east of it.
    assert_eq!(m.pick(v(2.3, -10.0, 1.0), V3::Y), None);
    // And at x = -2.3 it meets the west end, which the turn swung south: the unturned box ends at x = -2.
    assert!(m.pick(v(-2.2, -10.0, 1.0), V3::Y).is_some());
}

#[test]
fn a_thin_plate_at_the_edge_of_the_world_is_met_from_the_other_edge() {
    // The thinnest feature a solid may have (2.1), 8000 m east of the origin, and a ray that starts 8000 m west.
    let a = v(8000.0, -1.0, -1.0);
    let b = v(8000.0 + MIN_FEATURE, 1.0, 1.0);
    let far = v(-8000.0, 30.0, 0.0);
    let m = model(
        vec![],
        vec![
            body(1, vec![box_cell(1, a, b)], 1),
            body(2, vec![box_cell(2, far - v(1.0, 1.0, 1.0), far + v(1.0, 1.0, 1.0))], 1),
        ],
    );
    let hit = m.pick(v(-8000.0, 0.25, 0.5), V3::X).expect("met");
    assert_eq!(hit.inst, InstId(1));
    assert!(close(hit.t, 16000.0, 1e-6), "{}", hit.t);
    // One millimetre above the plate's top it is missed.
    assert_eq!(m.pick(v(-8000.0, 0.25, 1.001), V3::X), None);
    // The scene of the same model, whose f32 positions are relative to an origin between the two (11.1), agrees to
    // the rounding of f32 at 8000 m, which is half a millimetre.
    let s = m.scene();
    let (i, drawn) = s.pick(v(-8000.0, 0.25, 0.5), V3::X).expect("met");
    assert_eq!(s.items[i].inst, InstId(1));
    assert!(close(drawn.t, 16000.0, 1e-3), "{}", drawn.t);
}

#[test]
fn the_nearest_cell_wins_whatever_the_order_of_the_bodies() {
    let near = || body(1, vec![box_cell(1, v(0.0, 0.0, 0.0), v(1.0, 1.0, 1.0))], 1);
    let far = || body(2, vec![box_cell(2, v(3.0, 0.0, 0.0), v(4.0, 1.0, 1.0))], 1);
    for bodies in [vec![near(), far()], vec![far(), near()]] {
        let m = model(vec![], bodies);
        let from_west = m.pick(v(-5.0, 0.5, 0.5), V3::X).expect("met");
        assert_eq!((from_west.inst, from_west.t), (InstId(1), 5.0));
        let from_east = m.pick(v(9.0, 0.5, 0.5), -V3::X).expect("met");
        assert_eq!((from_east.inst, from_east.t), (InstId(2), 5.0));
    }
}

#[test]
fn rays_along_edges_and_through_corners_are_answered_without_a_panic() {
    let m = model(
        vec![],
        vec![
            body(1, vec![box_cell(1, v(0.0, 0.0, 0.0), v(1.0, 1.0, 1.0))], 1),
            body(2, vec![tetrahedron(2, v(3.0, 0.0, 0.0))], 1),
        ],
    );
    let s = m.scene();
    let rays = [
        (v(-1.0, 0.0, 0.0), V3::X),               // along an edge of the box
        (v(-1.0, -1.0, -1.0), v(1.0, 1.0, 1.0)),  // through two opposite corners
        (v(-1.0, 0.5, 1.0), V3::X),               // in the plane of the top
        (v(0.5, 0.5, 1.0), V3::Z),                // starts on the top, leaves
        (v(3.0, 0.0, -1.0), V3::Z),               // through a vertex of the tetrahedron
        (v(2.0, 0.5, 0.5), V3::X),                // into the edge x + z = 1 at y = 0.5 ... of the oblique face
        (v(0.5, 0.5, 0.5), v(1e-300, 0.0, 0.0)),  // a direction too short to square
        (v(0.5, 0.5, 0.5), v(1e200, 1e200, 0.0)), // and one too long
    ];
    for (o, d) in rays {
        let hit = m.pick(o, d);
        let drawn = s.pick(o, d);
        for t in hit.iter().map(|h| h.t).chain(drawn.iter().map(|(_, h)| h.t)) {
            assert!(t.is_finite() && t >= 0.0, "{o:?} {d:?}: {t}");
        }
    }
    // Through two opposite corners of the unit box the ray is inside from the first corner on: sqrt(3) away.
    let hit = m.pick(v(-1.0, -1.0, -1.0), v(1.0, 1.0, 1.0)).expect("met");
    assert!(close(hit.t, 3f64.sqrt(), 1e-9), "{}", hit.t);
    // A ray that starts on the top and leaves upward has the box at its foot.
    assert_eq!(m.pick(v(0.5, 0.5, 1.0), V3::Z).map(|h| (h.inst, h.t)), Some((InstId(1), 0.0)));
}

// The scene (11.1).

#[test]
fn the_scene_of_an_oblique_cell_is_closed_wound_outward_and_edged_once() {
    let at = v(40.0, -70.0, 3.0);
    let m = model(vec![(5, info("t", None))], vec![body(1, vec![tetrahedron(5, at)], 9)]);
    let s = m.scene();
    assert_eq!((s.items.len(), s.batches.len()), (1, 1));
    let item = &s.items[0];
    let triangles: Vec<[V3; 3]> = s
        .triangles(item)
        .map(|t| t.map(|[x, y, z]| s.origin + v(x.into(), y.into(), z.into())))
        .collect();
    assert_eq!(triangles.len(), 4, "four triangular faces, one triangle each");
    // "Every f32 position is relative to" the origin: the corners come back exactly, they are lattice points near it.
    let corners: BTreeSet<[i64; 3]> = triangles
        .iter()
        .flatten()
        .map(|p| P3i::snap(*p).0)
        .collect();
    let want: BTreeSet<[i64; 3]> = [at, at + V3::X, at + V3::Y, at + V3::Z]
        .iter()
        .map(|p| P3i::snap(*p).0)
        .collect();
    assert_eq!(corners, want);
    // Outward: the volume by the divergence theorem is that of the corner tetrahedron, 1/6, and positive.
    let volume: f64 = triangles
        .iter()
        .map(|[a, b, c]| (*a - at).dot((*b - at).cross(*c - at)) / 6.0)
        .sum();
    assert!(close(volume, 1.0 / 6.0, 1e-9), "{volume}");
    // The stored normals are those of the faces: the oblique one is (1, 1, 1) / sqrt(3).
    let h = (1.0f32 / 3.0).sqrt();
    let oblique = s.batches[0]
        .normals
        .iter()
        .filter(|n| n.iter().all(|c| (c - h).abs() < 1e-6))
        .count();
    assert_eq!(oblique, 3);
    // Six edges, each a crease and each in the wireframe once ("shared edges once").
    assert_eq!((item.lines, item.wire), ((0, 6), (0, 6)));
    let mut seen = BTreeSet::new();
    for [a, b] in &s.outlines {
        let key = |p: &[f32; 3]| p.map(|c| (f64::from(c) * 1024.0).round() as i64);
        let (a, b) = (key(a), key(b));
        assert!(seen.insert((a.min(b), a.max(b))), "an outline is there twice");
    }
    assert_eq!(s.bounds, Aabb { min: at, max: at + v(1.0, 1.0, 1.0) });
    assert_eq!(item.bounds, s.bounds);
}

#[test]
fn a_scene_far_from_the_world_origin_keeps_its_lattice_points() {
    // A house-sized scene in the far corner of the world: the origin moves there, so the positions stay small.
    let a = v(-8100.0, 8150.0, 900.0);
    let step = orbit_core::num::RES;
    let b = a + v(12.0 + 3.0 * step, 9.0 + step, 6.0 + 5.0 * step);
    let red = Material::new(MaterialId(1), "red", [1.0, 0.0, 0.0, 1.0]);
    let mut item = ItemMesh::new(InstId(1), "far", "box", "object");
    item.push_solid(&box_verts(a, b, 0.0, V3::ZERO), &BOX_RINGS, &red)
        .unwrap();
    let s = Scene::assemble(vec![red], vec![item], vec![]);
    for p in &s.batches[0].positions {
        let world = s.origin + v(p[0].into(), p[1].into(), p[2].into());
        for (got, (lo, hi)) in [world.x, world.y, world.z]
            .into_iter()
            .zip([(a.x, b.x), (a.y, b.y), (a.z, b.z)])
        {
            assert!(got == lo || got == hi, "{got} is neither {lo} nor {hi}");
        }
    }
    // The picking of what is drawn meets the top at its height to the lattice.
    let (_, hit) = s.pick(v(-8095.0, 8155.0, 1000.0), -V3::Z).expect("met");
    assert!(close(hit.point.z, b.z, 1e-9), "{}", hit.point.z);
}

#[test]
fn hiding_one_member_of_a_shared_body_leaves_the_other_whole() {
    // Two members in one body, apart from one another, and a third instance that is the parent of the first.
    let cells = vec![
        box_cell(1, v(0.0, 0.0, 0.0), v(1.0, 1.0, 1.0)),
        box_cell(2, v(5.0, 0.0, 0.0), v(6.0, 2.0, 3.0)),
    ];
    let m = model(
        vec![(1, info("g.a", Some(3))), (2, info("b", None)), (3, info("g", None))],
        vec![body(1, cells, 4)],
    );
    let all = m.scene();
    assert_eq!(all.items.len(), 2);
    let style = SceneStyle {
        hidden: [InstId(3)].into(),
        ..SceneStyle::default()
    };
    let s = m.scene_with(&style);
    assert_eq!(s.items.iter().map(|i| i.inst).collect::<Vec<_>>(), [InstId(2)]);
    // Nothing of the hidden member is left in what is drawn or in the bounds (11.1: "a hidden block has no item").
    assert_eq!(s.bounds, Aabb { min: v(5.0, 0.0, 0.0), max: v(6.0, 2.0, 3.0) });
    assert_eq!(s.batches[0].indices.len(), 36);
    assert_eq!((s.edges.len(), s.outlines.len()), (12, 12));
    for p in &s.batches[0].positions {
        let x = s.origin.x + f64::from(p[0]);
        assert!((5.0..=6.0).contains(&x), "{x}");
    }
    // Picking in the scene no longer meets it; picking in the model still does (hidden is presentation only, 2.3).
    assert!(s.pick(v(0.5, 0.5, 9.0), -V3::Z).is_none());
    assert_eq!(m.pick(v(0.5, 0.5, 9.0), -V3::Z).map(|h| h.inst), Some(InstId(1)));
}

#[test]
fn the_scene_does_not_depend_on_the_order_of_the_bodies() {
    let a = || body(1, vec![box_cell(1, v(0.0, 0.0, 0.0), v(1.0, 1.0, 1.0))], 4);
    let b = || body(2, vec![tetrahedron(2, v(3.0, 0.0, 0.0))], 5);
    let insts = || vec![(1, info("a", None)), (2, info("b", None))];
    let one = model(insts(), vec![a(), b()]).scene();
    let other = model(insts(), vec![b(), a()]).scene();
    assert_eq!(one, other);
    // and it can be written out and read back as plain data
    let json = serde_json::to_string(&one).unwrap();
    assert_eq!(serde_json::from_str::<Scene>(&json).unwrap(), one);
}

#[test]
fn a_ray_through_the_seam_of_a_fan_does_not_slip_through_what_is_drawn() {
    // The top of a slab is drawn as two triangles. A ray down any point of either diagonal must meet it.
    let grey = Material::new(MaterialId(1), "grey", [0.5, 0.5, 0.5, 1.0]);
    let (a, b) = (v(-700.3, 210.7, 0.0), v(-688.1, 245.9, 0.4));
    let mut item = ItemMesh::new(InstId(1), "slab", "box", "object");
    item.push_solid(&box_verts(a, b, 0.0, V3::ZERO), &BOX_RINGS, &grey)
        .unwrap();
    let s = Scene::assemble(vec![grey], vec![item], vec![]);
    for i in 1..200 {
        let t = f64::from(i) / 200.0;
        for (x, y) in [
            (a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t),
            (a.x + (b.x - a.x) * t, b.y - (b.y - a.y) * t),
        ] {
            let (_, hit) = s.pick(v(x, y, 50.0), -V3::Z).expect("the slab is under the ray");
            assert!(close(hit.t, 50.0 - 0.4, 1e-4), "{x} {y}: {}", hit.t);
        }
    }
}
