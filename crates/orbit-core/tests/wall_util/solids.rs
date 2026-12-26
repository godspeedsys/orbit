//! Built walls for the tests of solids and openings: covers written as slopes, the invariants K1 to K6, and the cutting of
//! voids as the engine will do it.

use orbit_core::eval::Anchor;
use orbit_core::kernel::{check, settle, skin, Cell, ConvexRegion, Solid};
use orbit_core::kinds::opening::Void;
use orbit_core::kinds::wall::members::{seg_tops, WallSide};
use orbit_core::kinds::wall::{tall_top, wall_solid, WallShape, WallSolid};
use orbit_core::{MaterialId, Plane, V3};

use super::*;

pub const OUTSIDE: MaterialId = MaterialId(71);
pub const INSIDE: MaterialId = MaterialId(72);
pub const CORE: MaterialId = MaterialId(73);

/// An underside `z = at + gx·x + gy·y` in the plan as written.
#[derive(Clone, Copy, Debug)]
pub struct Slope(pub f64, pub f64, pub f64);

/// What lies under a cover: over a convex polygon, below every one of the slopes.
#[derive(Clone, Debug)]
pub struct Under {
    pub plan: Vec<(f64, f64)>,
    pub slopes: Vec<Slope>,
}

impl Under {
    pub fn region(&self, degrees: f64) -> ConvexRegion {
        let n = self.plan.len();
        let at = |i: usize| turned(v(self.plan[i % n].0, self.plan[i % n].1), degrees);
        let mut planes: Vec<Plane> = (0..n)
            .map(|i| {
                let (a, b) = (at(i), at(i + 1));
                let out = -((b - a) / (b - a).length()).perp();
                Plane::through(a.with_z(0.0), out.with_z(0.0))
            })
            .collect();
        for Slope(z, gx, gy) in &self.slopes {
            let g = turned(v(*gx, *gy), degrees);
            let up = V3::new(-g.x, -g.y, 1.0);
            planes.push(Plane::through(V3::Z * *z, up / up.length()));
        }
        ConvexRegion { planes }
    }
}

/// The underside of a gable roof over `rect(w, d)` with its ridge along x.
pub fn gable(w: f64, d: f64, plate: f64, pitch: f64, over: f64) -> Under {
    Under {
        plan: vec![
            (-over, -over),
            (w + over, -over),
            (w + over, d + over),
            (-over, d + over),
        ],
        slopes: vec![
            Slope(plate, 0.0, pitch),
            Slope(plate + pitch * d, 0.0, -pitch),
        ],
    }
}

/// Walls with their solids.
pub struct Built {
    pub plan: Plan,
    pub solids: Vec<WallSolid>,
    pub walls: Vec<Wall>,
}

/// Every wall under the same cover, its bands as high as that needs.
pub fn build(walls: &[Wall], under: &[Under], degrees: f64) -> Built {
    let cover: Vec<ConvexRegion> = under.iter().map(|u| u.region(degrees)).collect();
    build_under(walls, &cover, degrees)
}

/// The same under regions given in the turned plan.
pub fn build_under(walls: &[Wall], cover: &[ConvexRegion], degrees: f64) -> Built {
    let mut walls = walls.to_vec();
    if !cover.is_empty() {
        let members = plan_at(&walls, degrees).walls;
        for (w, m) in walls.iter_mut().zip(&members) {
            let tops = seg_tops(&m.member, |_| w.top);
            w.built = Some(tall_top(&m.member, &tops, cover));
        }
    }
    let plan = plan_at(&walls, degrees);
    let solids = plan
        .walls
        .iter()
        .zip(&plan.joints)
        .zip(&walls)
        .map(|((m, joints), w)| {
            wall_solid(&WallShape {
                member: &m.member,
                joints,
                tops: &seg_tops(&m.member, |_| w.top),
                cover,
                outside: Some(OUTSIDE),
                inside: Some(INSIDE),
            })
        })
        .collect();
    let out = Built {
        plan,
        solids,
        walls,
    };
    for i in 0..out.solids.len() {
        check_cells(&out.cells(i));
        // Only what is thinner than any feature may go, and it is listed (5.3).
        assert!(out.solids[i].dropped.iter().all(Cell::is_sliver));
    }
    let all: Vec<Cell> = (0..out.solids.len()).flat_map(|i| out.cells(i)).collect();
    check::k2(&all).expect("the walls are disjoint");
    out
}

/// Runs a test on the walls as written and turned by 30 degrees.
pub fn built_both_ways(walls: &[Wall], under: &[Under], test: impl Fn(&Built)) {
    for degrees in [0.0, 30.0] {
        let b = build(walls, under, degrees);
        assert!(b.solids.iter().all(|s| s.dropped.is_empty()));
        test(&b);
    }
}

impl Built {
    pub fn cells(&self, wall: usize) -> Vec<Cell> {
        self.solids[wall].cells().cloned().collect()
    }

    /// The one cell of a segment.
    #[track_caller]
    pub fn one(&self, wall: usize, seg: usize) -> &Cell {
        let [cell] = self.solids[wall].segs[seg].cells.as_slice() else {
            panic!("{} cells", self.solids[wall].segs[seg].cells.len());
        };
        cell
    }

    /// The face of a wall by its name, and whether its path runs from right to left there.
    pub fn face(&self, wall: usize, name: &str) -> (Anchor, bool) {
        let m = &self.plan.walls[wall];
        // The compass words are the member's; a test names edges by label or by side.
        let id: FaceId = m.find_face(name).expect("a face");
        let top = seg_tops(&m.member, |_| self.walls[wall].top)[id.seg];
        (m.face_anchor(id, top).unwrap(), id.side == WallSide::Left)
    }

    /// The corners of a cell in the plan as written.
    pub fn corners(&self, cell: &Cell) -> Vec<V3> {
        let back = |p: V3| turned(p.xy(), -self.plan.degrees).with_z(p.z);
        cell.verts.iter().map(|p| back(p.to_v3())).collect()
    }

    /// The highest point of a cell over a place in the plan as written.
    #[track_caller]
    pub fn height(&self, cell: &Cell, x: f64, y: f64) -> f64 {
        let on = self
            .corners(cell)
            .into_iter()
            .filter(|p| (p.xy() - v(x, y)).length() < 1e-5);
        let top = on.map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
        assert!(top.is_finite(), "no corner at {x}, {y}");
        top
    }
}

/// K1 to K5 on the cells of a body.
#[track_caller]
pub fn check_cells(cells: &[Cell]) {
    for c in cells {
        check::k1(c).unwrap();
    }
    check::k2(cells).unwrap();
    check::k5(cells).unwrap();
    let skin = skin(cells).unwrap();
    check::k3(&skin).unwrap();
    check::k4(cells, &skin).unwrap();
}

/// A host after its voids: what is left, and what each void took.
pub struct Cut {
    pub body: Vec<Cell>,
    pub removed: Vec<Vec<Cell>>,
}

/// Cuts voids out of a shell in order, settles the body, and checks K1 to K6.
#[track_caller]
pub fn cut(shell: &[Cell], voids: &[Void]) -> Cut {
    let mut rest: Vec<Cell> = shell.to_vec();
    for (c, i) in rest.iter_mut().zip(0u32..) {
        c.parent = i;
    }
    let mut removed = Vec::new();
    for void in voids {
        let mut gone = Vec::new();
        for region in void.region() {
            assert!(region.is_bounded());
            let mut kept = Vec::new();
            for cell in rest {
                let parent = cell.parent;
                let (k, r) = Solid { cells: vec![cell] }.subtract_region(&region);
                let own = |mut c: Cell| {
                    c.parent = parent;
                    c
                };
                kept.extend(k.cells.into_iter().map(own));
                gone.extend(r.cells.into_iter().map(own));
            }
            rest = kept;
        }
        removed.push(gone);
    }
    let settled = settle(rest);
    check_cells(&settled.cells);
    let children = settled.cells.iter().chain(&settled.dropped);
    let children: Vec<Cell> = children.chain(removed.iter().flatten()).cloned().collect();
    check::k6(shell, &children).unwrap();
    Cut {
        body: settled.cells,
        removed,
    }
}

pub fn volume<'a>(cells: impl IntoIterator<Item = &'a Cell>) -> f64 {
    cells.into_iter().map(Cell::volume).sum()
}
