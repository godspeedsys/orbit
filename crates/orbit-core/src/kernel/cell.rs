//! Work package: foundation. Implements the cell of 5.1 and its operations of 5.3 other than the split (`split.rs`).

use serde::{Deserialize, Serialize};

use crate::ids::{InstId, MaterialId, Sym};
use crate::kernel::check;
use crate::kernel::poly::pairs;
use crate::kernel::split::is_plane;
use crate::kernel::tol::{RES, T_ON, T_VTX, WORLD_MAX};
use crate::num::{to_lattice, Aabb, Frame, P3i, Plane, V2, V3};

/// the intersection of the half-spaces n·x <= d; may be unbounded
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct ConvexRegion {
    pub planes: Vec<Plane>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cell {
    /// H-representation: primary, never refitted
    pub planes: Vec<Plane>,
    /// lattice vertices derived from the planes
    pub verts: Vec<P3i>,
    /// one per plane that has a face
    pub faces: Vec<CellFace>,
    pub tag: CellTag,
    /// the shell cell of its body that it was cut from (5.5 K6)
    pub parent: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CellFace {
    pub plane: u16,
    /// ring counter-clockwise seen from outside
    pub ring: Vec<u16>,
    pub origin: FaceOrigin,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FaceOrigin {
    pub feature: u32,
    pub smooth: Option<u16>,
    pub finish: Option<MaterialId>,
}

/// inst: the member block that built the cell (a rail, a dormer's wall, a member of a definition), never its
/// ancestor. part: a group the kind defines, else 0: the run of a `gross` kind (4.5), the flight of a stair (7.7).
/// E.g. role "tread", index 7
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellTag {
    pub inst: InstId,
    pub part: u16,
    pub role: Sym,
    pub index: u32,
}

impl FaceOrigin {
    /// The origin of a face made by a cut that says nothing about itself.
    pub const CUT: FaceOrigin = FaceOrigin::feature(u32::MAX);

    /// A plain face made from the construction's `feature`-th plane: for a prism the edges of the path in order (the
    /// contour, then each hole), then the bottom, then the top; for `from_planes` the plane's index.
    pub const fn feature(feature: u32) -> FaceOrigin {
        FaceOrigin {
            feature,
            smooth: None,
            finish: None,
        }
    }
}

impl CellTag {
    /// The tag of a cell that no block has claimed yet: the kind that builds it sets the real one.
    pub fn untagged() -> CellTag {
        CellTag {
            inst: InstId(0),
            part: 0,
            role: Sym::from(""),
            index: 0,
        }
    }
}

impl From<&Cell> for ConvexRegion {
    /// The region a cell fills.
    fn from(cell: &Cell) -> ConvexRegion {
        ConvexRegion {
            planes: cell.planes.clone(),
        }
    }
}

impl ConvexRegion {
    /// Whether the region is bounded, as a `Claim`'s must be (5.1): whether there is no direction in which one can walk
    /// for ever without leaving any of the half-spaces. An empty region of bounding directions is bounded too.
    pub fn is_bounded(&self) -> bool {
        // The directions depend on the normals only, so every plane is moved to one metre from the origin. The region
        // then holds the origin, and it is unbounded exactly when it still reaches the end of the world.
        let near = self.planes.iter().map(|p| Plane { n: p.n, d: 1.0 });
        world_clipped(near.map(|p| (p, FaceOrigin::CUT)))
            .is_some_and(|c| c.faces.iter().all(|f| f.origin.feature != WORLD_FEATURE))
    }
}

/// The origin of a face on the world box.
const WORLD_FEATURE: u32 = u32::MAX - 1;

/// The world box, cut by each plane in turn.
pub(crate) fn world_clipped(planes: impl IntoIterator<Item = (Plane, FaceOrigin)>) -> Option<Cell> {
    let mut cell = world_box();
    for (p, origin) in planes {
        if !is_plane(&p) {
            return None;
        }
        cell = cell.split_with(&p, &origin).0?;
    }
    Some(cell)
}

fn world_box() -> Cell {
    let m = to_lattice(WORLD_MAX);
    // Vertex i has its x, y and z at the far end where bits 0, 1 and 2 of i are set.
    let end = |i: u8, bit: u8| if i >> bit & 1 == 1 { m } else { -m };
    let face = |plane: u16, ring: [u16; 4]| CellFace {
        plane,
        ring: ring.to_vec(),
        origin: FaceOrigin::feature(WORLD_FEATURE),
    };
    Cell {
        planes: [-V3::X, V3::X, -V3::Y, V3::Y, -V3::Z, V3::Z]
            .map(|n| Plane { n, d: WORLD_MAX })
            .to_vec(),
        verts: (0..8u8)
            .map(|i| P3i([end(i, 0), end(i, 1), end(i, 2)]))
            .collect(),
        faces: vec![
            face(0, [0, 4, 6, 2]),
            face(1, [1, 3, 7, 5]),
            face(2, [0, 1, 5, 4]),
            face(3, [2, 6, 7, 3]),
            face(4, [0, 2, 3, 1]),
            face(5, [4, 5, 7, 6]),
        ],
        tag: CellTag::untagged(),
        parent: 0,
    }
}

/// The plane through the plan edge from `a` to `b` of a frame, standing along the frame's z, with its normal to the
/// right of travel. The two pieces on either side of an edge get the same plane, bit for bit.
fn side_plane(frame: &Frame, a: V2, b: V2) -> Option<Plane> {
    let ordered = (a.x, a.y) <= (b.x, b.y);
    let (p, q) = if ordered { (a, b) } else { (b, a) };
    let n = -(q - p).normalized()?.perp();
    let plane = Plane::through(frame.point(p.with_z(0.0)), frame.vector(n.with_z(0.0)));
    Some(if ordered { plane } else { plane.flipped() })
}

/// The plane on a very short edge from `a` to `b` of a convex plan polygon that has the polygon behind it. The line through
/// two lattice points a few steps apart points almost anywhere, and further on the polygon lies on both sides of it. Of the
/// lines that pass by both ends and leave every other corner behind, each to within a tolerance, this is the one that is
/// turned least from the edge's own. None when there is no such line: the polygon is not convex.
fn supporting(frame: &Frame, ring: &[V2], a: V2, b: V2) -> Option<Plane> {
    use std::f64::consts::{PI, TAU};
    let out = -(b - a).normalized()?.perp();
    let angle = |v: V2| libm::atan2(v.y, v.x);
    [T_ON, T_VTX / 2.0, 0.99 * T_VTX].into_iter().find_map(|room| {
        // Seen from an end of the edge, a corner lies outside the line while the normal is within this of its direction.
        let (mut least, mut most) = (-PI, PI);
        for end in [a, b] {
            for v in ring.iter().map(|v| *v - end) {
                let ratio = 2.0 * room / v.length();
                if ratio >= 1.0 {
                    continue;
                }
                let off = angle(v) - angle(out);
                let off = off - TAU * libm::round(off / TAU);
                if off > 0.0 {
                    most = most.min(off - libm::acos(ratio));
                } else {
                    least = least.max(off + libm::acos(ratio));
                }
            }
        }
        if least > most {
            return None;
        }
        let turn = 0f64.clamp(least, most);
        let n = out * libm::cos(turn) + out.perp() * libm::sin(turn);
        let far = ring.iter().map(|v| n.dot(*v)).fold(f64::NEG_INFINITY, f64::max);
        let at = n * ((far + n.dot(a).min(n.dot(b))) / 2.0);
        Some(Plane::through(frame.point(at.with_z(0.0)), frame.vector(n.with_z(0.0))))
    })
}

impl Cell {
    /// Clips the world box by each plane in turn. "Returns the bounded polytope with redundant planes removed, or `None`
    /// if empty or thinner than `MIN_FEATURE`." Section 5.3. Planes that leave a side open keep the faces of the world
    /// box there; `ConvexRegion::is_bounded` tells.
    pub fn from_planes(planes: &[Plane]) -> Option<Cell> {
        Cell::from_faces(
            planes
                .iter()
                .enumerate()
                .map(|(i, p)| (*p, FaceOrigin::feature(i as u32))),
        )
    }

    /// `from_planes`, with the origin each plane gives its face.
    pub fn from_faces(planes: impl IntoIterator<Item = (Plane, FaceOrigin)>) -> Option<Cell> {
        world_clipped(planes).filter(|c| !c.is_sliver())
    }

    /// The upright prism over a convex plan polygon, counter-clockwise, from `z0` up to `z1`, both read in `frame`; its
    /// vertices are the polygon's own points, so that pieces which share a point share the vertex. `side` gives the
    /// origin of the face on the edge that starts at each point. `Ok(None)` when nothing is left on the lattice; the error
    /// is the number of a point outside the world.
    pub(crate) fn prism_in(
        frame: &Frame,
        ring: &[V2],
        side: &[FaceOrigin],
        ends: [(f64, FaceOrigin); 2],
    ) -> Result<Option<Cell>, usize> {
        let [(z0, bottom), (z1, top)] = ends;
        let n = ring.len();
        let mut verts = Vec::with_capacity(2 * n);
        for z in [z0, z1] {
            for (vertex, p) in ring.iter().enumerate() {
                let at = frame.point(p.with_z(z));
                let v = P3i::snap(at);
                if !(at.length().is_finite() && v.in_world()) {
                    return Err(vertex);
                }
                verts.push(v);
            }
        }
        let mut planes = Vec::with_capacity(n + 2);
        let mut faces = Vec::with_capacity(n + 2);
        for (((i, j), (a, b)), origin) in pairs(&(0..n).collect::<Vec<_>>())
            .zip(pairs(ring))
            .zip(side)
        {
            let Some(plane) = side_plane(frame, a, b) else {
                return Ok(None);
            };
            let is_side = verts.iter().all(|v| plane.distance(v.to_v3()) <= T_VTX);
            let turned = || supporting(frame, ring, a, b).unwrap_or(plane);
            planes.push(if is_side { plane } else { turned() });
            faces.push((vec![i, j, j + n, i + n], origin.clone()));
        }
        planes.push(Plane::through(frame.point(V3::Z * z0), -frame.z));
        faces.push(((0..n).rev().collect(), bottom));
        planes.push(Plane::through(frame.point(V3::Z * z1), frame.z));
        faces.push(((n..2 * n).collect(), top));

        let mirrored = frame.is_reflection();
        let faces = faces
            .into_iter()
            .enumerate()
            .map(|(plane, (mut ring, origin))| {
                if mirrored {
                    ring.reverse();
                }
                CellFace {
                    plane: plane as u16,
                    ring: ring.into_iter().map(|v| v as u16).collect(),
                    origin,
                }
            })
            .collect();
        let cell = Cell {
            planes,
            verts,
            faces,
            tag: CellTag::untagged(),
            parent: 0,
        };
        if cell.volume6() <= 0 {
            return Ok(None);
        }
        debug_assert_eq!(check::k1(&cell), Ok(()));
        Ok(Some(cell))
    }

    /// The part of the upright prism over a convex plan polygon, counter-clockwise, that lies below `top` and above
    /// `bottom` (both planes with their normals out of the cell): a slab between two slopes. None when that is empty or
    /// thinner than `MIN_FEATURE`. The faces are numbered as a prism's.
    pub fn between(ring: &[V2], bottom: &Plane, top: &Plane) -> Option<Cell> {
        let sides = pairs(ring)
            .map(|(a, b)| side_plane(&Frame::WORLD, a, b))
            .collect::<Option<Vec<_>>>()?;
        if sides.len() < 3 {
            return None;
        }
        let planes: Vec<Plane> = sides.into_iter().chain([*bottom, *top]).collect();
        Cell::from_planes(&planes)
    }

    /// The cell with the parent and the tag of another: what a kind stamps on the cells it builds.
    pub fn stamped(mut self, tag: &CellTag, parent: u32) -> Cell {
        self.tag = tag.clone();
        self.parent = parent;
        self
    }

    /// The lattice points of a face's ring, in order.
    pub fn ring<'a>(&'a self, face: &'a CellFace) -> impl Iterator<Item = P3i> + 'a {
        face.ring
            .iter()
            .filter_map(|v| self.verts.get(usize::from(*v)).copied())
    }

    /// The faces with their outward planes.
    pub fn sides(&self) -> impl Iterator<Item = (&CellFace, &Plane)> {
        self.faces
            .iter()
            .filter_map(|f| Some((f, self.planes.get(usize::from(f.plane))?)))
    }

    /// The extent of the cell along a direction: the least and the greatest `n·v` over its vertices.
    pub fn extent(&self, n: V3) -> (f64, f64) {
        self.verts
            .iter()
            .map(|v| n.dot(v.to_v3()))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), s| {
                (l.min(s), h.max(s))
            })
    }

    /// The triangles of the surface, as lattice offsets from the first vertex. Each face is a fan from its smallest
    /// lattice point, so two cells that share a face cut it into the same triangles and their volumes add up exactly.
    fn fans(&self) -> impl Iterator<Item = [[i128; 3]; 3]> + '_ {
        let o = self.verts.first().copied().unwrap_or_default();
        let rel = move |p: P3i| {
            let ([px, py, pz], [ox, oy, oz]) = (p.0.map(i128::from), o.0.map(i128::from));
            [px - ox, py - oy, pz - oz]
        };
        self.faces.iter().flat_map(move |f| {
            let ring: Vec<P3i> = self.ring(f).collect();
            let low = ring.iter().min().copied().unwrap_or_default();
            pairs(&ring)
                .filter(move |(a, b)| *a != low && *b != low)
                .map(move |(a, b)| [rel(low), rel(a), rel(b)])
                .collect::<Vec<_>>()
        })
    }

    /// Six times the volume, in cubic lattice steps: exact.
    pub(crate) fn volume6(&self) -> i128 {
        self.fans().map(det).sum()
    }

    /// The volume in cubic metres: "exact for the stored polytope up to `f64` summation". Section 5.3.
    pub fn volume(&self) -> f64 {
        self.volume6() as f64 / 6.0 * (RES * RES * RES)
    }

    /// The centre of volume: "exact for the stored polytope up to `f64` summation". Section 5.3. A cell without volume
    /// has none, and gives its first vertex.
    pub fn centroid(&self) -> V3 {
        let o = self.verts.first().copied().unwrap_or_default().to_v3();
        let mut sum = V3::ZERO;
        for t in self.fans() {
            let [a, b, c] = t.map(|[x, y, z]| V3::new(x as f64, y as f64, z as f64));
            sum += (a + b + c) * det(t) as f64;
        }
        match self.volume6() {
            0 => o,
            v => o + sum / (4.0 * v as f64) * RES,
        }
    }

    /// The area of the surface in square metres.
    pub fn surface_area(&self) -> f64 {
        self.fans()
            .map(|t| {
                let [a, b, c] = t.map(|[x, y, z]| V3::new(x as f64, y as f64, z as f64));
                (b - a).cross(c - a).length() / 2.0
            })
            .sum::<f64>()
            * (RES * RES)
    }

    /// The bounding box of the lattice vertices: exact. Section 5.3.
    pub fn aabb(&self) -> Aabb {
        Aabb::from_points(self.verts.iter().map(|v| v.to_v3()))
    }
}

fn det([[ax, ay, az], [bx, by, bz], [cx, cy, cz]]: [[i128; 3]; 3]) -> i128 {
    ax * (by * cz - bz * cy) + ay * (bz * cx - bx * cz) + az * (bx * cy - by * cx)
}
