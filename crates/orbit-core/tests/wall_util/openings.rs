//! What the tests of openings share: a host with the voids laid in it, and what 12.3 asks of a hosted block, tested by
//! points and without the code under test.

use orbit_core::eval::Anchor;
use orbit_core::kernel::{check, contact, separate, Cell, Separation};
use orbit_core::kinds::opening::{Guest, Host, Materials, Refusal, Void};
use orbit_core::{InstId, MaterialId, TOL, V2, V3};

use super::solids::*;
use super::*;

pub const FRAME: MaterialId = MaterialId(81);
pub const LEAF: MaterialId = MaterialId(82);
pub const GLASS: MaterialId = MaterialId(83);

pub fn materials() -> Materials {
    Materials {
        frame: FRAME,
        leaf: LEAF,
        glass: GLASS,
    }
}

pub fn guest_id(i: usize) -> InstId {
    InstId(900 + i as u128)
}

/// One wall of a plan as a host, the others joined to it.
pub struct Wallside {
    pub face: Anchor,
    pub reversed: bool,
    /// the guests are mirrored with the wall
    pub mirrored: bool,
    pub cells: Vec<Cell>,
    pub joined: Vec<(InstId, Vec<Cell>)>,
}

impl Wallside {
    pub fn new(b: &Built, wall: usize, face: &str) -> Wallside {
        let (face, reversed) = b.face(wall, face);
        let others = (0..b.solids.len()).filter(|i| *i != wall);
        Wallside {
            face,
            reversed,
            mirrored: false,
            cells: b.cells(wall),
            joined: others.map(|i| (inst(i), b.cells(i))).collect(),
        }
    }

    pub fn with<T>(&self, voids: &[Void], ask: impl FnOnce(&Host) -> T) -> T {
        let joined: Vec<(InstId, &[Cell])> = self
            .joined
            .iter()
            .map(|(i, c)| (*i, c.as_slice()))
            .collect();
        ask(&Host {
            face: &self.face,
            reversed: self.reversed,
            mirrored: self.mirrored,
            floor: self.face.frame.origin.z,
            built: &self.cells,
            voids,
            joined: &joined,
        })
    }

    /// Lays a void and has the host admit it.
    pub fn lay(
        &self,
        voids: &[Void],
        name: &str,
        lay: impl FnOnce(&Host) -> Result<Void, Refusal>,
    ) -> Result<Void, Refusal> {
        self.with(voids, |host| {
            let void = lay(host)?;
            host.admit(&void, name)?;
            Ok(void)
        })
    }
}

pub fn inside(c: &Cell, p: V3) -> bool {
    c.sides().all(|(_, s)| s.distance(p) <= 0.0)
}

/// The bounds of a cell in the frame of a void.
pub fn local(void: &Void, c: &Cell) -> [[f64; 2]; 3] {
    let pts: Vec<V3> = c
        .verts
        .iter()
        .map(|p| void.frame.local_point(p.to_v3()))
        .collect();
    [V3::X, V3::Y, V3::Z].map(|a| {
        let on = pts.iter().map(|p| p.dot(a));
        [
            on.clone().fold(f64::INFINITY, f64::min),
            on.fold(f64::NEG_INFINITY, f64::max),
        ]
    })
}

#[track_caller]
pub fn same_box(got: [[f64; 2]; 3], want: [[f64; 2]; 3]) {
    for (g, w) in got.iter().flatten().zip(want.iter().flatten()) {
        assert!((g - w).abs() <= TOL, "got {got:?}, want {want:?}");
    }
}

pub fn guest_cells(g: &Guest) -> Vec<Cell> {
    g.parts.iter().flat_map(|p| p.solid.cells.clone()).collect()
}

pub fn role<'a>(g: &'a Guest, role: &str) -> &'a [Cell] {
    let part = g.parts.iter().find(|p| &*p.role == role);
    part.map_or(&[], |p| &p.solid.cells)
}

fn steps([a, b]: [f64; 2], n: usize) -> impl Iterator<Item = f64> + Clone {
    (0..n).map(move |i| a + (b - a) * (i as f64 + 0.5) / n as f64)
}

/// H1 for a rectangular void in a slab: nothing of the host stands in it, and on both faces the ring as wide as the margins
/// asked for is host.
#[track_caller]
pub fn surrounded(void: &Void, body: &[Cell], margins: [f64; 4]) {
    let [left, right, bottom, top] = margins;
    let ([u0, u1], [v0, v1]) = (void.u, void.v);
    let in_body = |u: f64, v: f64, z: f64| {
        let p = void.frame.point(V3::new(u, v, z));
        body.iter().any(|c| inside(c, p))
    };
    let skin = 1.0e-3;
    for z in [-skin, -void.depth / 2.0, -void.depth + skin] {
        for u in steps([u0 + skin, u1 - skin], 9) {
            for v in steps([v0 + skin, v1 - skin], 9) {
                assert!(
                    !in_body(u, v, z),
                    "something stands in the void at {u}, {v}, {z}"
                );
            }
        }
        for t in steps([0.0, 1.0], 11) {
            let u = u0 - left + skin + t * (u1 - u0 + left + right - 2.0 * skin);
            let v = v0 - bottom + skin + t * (v1 - v0 + bottom + top - 2.0 * skin);
            let ring = [
                (left, u0 - left + skin, v),
                (right, u1 + right - skin, v),
                (bottom, u, v0 - bottom + skin),
                (top, u, v1 + top - skin),
            ];
            for (m, u, v) in ring {
                assert!(m == 0.0 || in_body(u, v, z), "no host at {u}, {v}, {z}");
            }
        }
    }
}

/// The perimeter rule: "along each edge with a margin the strip from `fill` to `fill` + 10 mm" is covered by the guest as
/// seen on the face, the void drawn in by `fill` all round. The guest's cells are boxes in the frame of the face.
#[track_caller]
pub fn fills(void: &Void, guest: &Guest, margins: [f64; 4]) {
    let fill = 0.005;
    let boxes: Vec<_> = guest_cells(guest).iter().map(|c| local(void, c)).collect();
    let covered = |u: f64, v: f64| {
        let has = |[a, b]: [f64; 2], x: f64| a <= x && x <= b;
        boxes.iter().any(|b| has(b[0], u) && has(b[1], v))
    };
    let u = [void.u[0] + fill, void.u[1] - fill];
    let v = [void.v[0] + fill, void.v[1] - fill];
    for t in steps([0.0, 1.0], 40) {
        let (along, up) = (u[0] + t * (u[1] - u[0]), v[0] + t * (v[1] - v[0]));
        for deep in [0.0, 0.0049, 0.01] {
            let edges = [
                (margins[0], u[0] + deep, up),
                (margins[1], u[1] - deep, up),
                (margins[2], along, v[0] + deep),
                (margins[3], along, v[1] - deep),
            ];
            for (m, u, v) in edges {
                assert!(m == 0.0 || covered(u, v), "open at {u}, {v}");
            }
        }
    }
}

/// A guest and its host: each cell sound, all of the guest one piece that holds together and stands in its host, nothing in
/// anything else, and what is between the two faces inside the void (H1 clause 4).
#[track_caller]
pub fn sits(void: &Void, guest: &Guest, body: &[Cell]) {
    let own = guest_cells(guest);
    check_cells(&own);
    for a in &own {
        for b in body {
            assert!(
                matches!(separate(a, b), Separation::Apart(_)),
                "guest and host share volume"
            );
        }
        let [u, v, z] = local(void, a);
        if z[1] > -void.depth + TOL && z[0] < -TOL {
            let within = |r: [f64; 2], o: [f64; 2]| r[0] >= o[0] - TOL && r[1] <= o[1] + TOL;
            assert!(
                within(u, void.u) && within(v, void.v),
                "a cell leaves the void"
            );
        }
    }
    // From the cells that touch the host on, everything is reached.
    let mut held: Vec<bool> = own
        .iter()
        .map(|a| {
            body.iter()
                .any(|b| contact(a, b).is_some_and(|c| c.area > 0.25e-4))
        })
        .collect();
    assert!(held.iter().any(|h| *h), "nothing touches the host");
    for _ in 0..own.len() {
        for i in 0..own.len() {
            let mut others = own.iter().zip(&held);
            let touches = |b: &Cell| contact(&own[i], b).is_some_and(|c| c.area > 0.25e-4);
            if !held[i] && others.any(|(b, h)| *h && touches(b)) {
                held[i] = true;
            }
        }
    }
    assert!(
        held.iter().all(|h| *h),
        "a part of the guest hangs in the air"
    );
    for c in &own {
        check::k1(c).unwrap();
    }
}

/// Points of a cell in the frame of a void, along the face and out of it.
pub fn plan_points(void: &Void, c: &Cell) -> Vec<V2> {
    let at = c.verts.iter().map(|p| void.frame.local_point(p.to_v3()));
    at.map(|p| v(p.x, p.z)).collect()
}
