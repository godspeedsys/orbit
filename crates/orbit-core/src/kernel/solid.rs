//! Work package: foundation. Implements the solid of 5.1 and its operations of 5.3.

use serde::{Deserialize, Serialize};

use crate::kernel::decompose::decompose;
use crate::kernel::path::{area2, numbered, snap2};
use crate::kernel::poly::{pairs, plane_axes, ring_area};
use crate::kernel::split::is_plane;
use crate::kernel::tol::{MIN_FEATURE, SHAPE_DEPTH, T_ON, UNIT};
use crate::kernel::{check, settle, Cell, ConvexRegion, FaceOrigin, PathError, Region2, Settled};
use crate::num::{Aabb, Frame, P3i, Plane, V2, V3};
use crate::value::{Path2, ShapeExpr};

/// interiors pairwise disjoint
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Solid {
    pub cells: Vec<Cell>,
}

/// Why a construction tree gives no solid (5.3).
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ShapeError {
    /// `E-PATH`: a path in the tree has no region.
    #[error(transparent)]
    Path(#[from] PathError),
    /// `E-THIN`: an authored dimension is below `MIN_FEATURE`, zero or negative.
    #[error("a dimension of the shape is thinner than the smallest feature a solid may have")]
    Thin,
    /// A frame in the tree, or the one it is read in, has axes that are not of unit length and square to one another.
    #[error("the frame of the shape is not orthonormal")]
    Frame,
    /// A `cut` by a plane that is not finite or whose normal is not a unit vector.
    #[error("the shape is cut by a plane without a unit normal")]
    Plane,
    /// The tree is nested deeper than `SHAPE_DEPTH`.
    #[error("the shape is nested more than {SHAPE_DEPTH} deep")]
    TooDeep,
    /// The tree evaluates to nothing.
    #[error("the shape is empty")]
    Empty,
}

/// A plane that cuts, with the origin it gives the faces it makes.
type Cutter = (Plane, FaceOrigin);

/// Whether an authored dimension is one a solid may have; a NaN is not.
fn is_thick(d: f64) -> bool {
    d >= MIN_FEATURE
}

/// Whether a frame is what its type says, for its fields are public: axes of unit length, square to one another. In any
/// other the planes of a prism would not have unit normals, or not contain its vertices. A reflection is one too.
pub(crate) fn is_orthonormal(f: &Frame) -> bool {
    let units = [f.x, f.y, f.z]
        .iter()
        .all(|a| (a.length() - 1.0).abs() <= UNIT);
    let square = [(f.x, f.y), (f.y, f.z), (f.z, f.x)];
    units && square.iter().all(|(a, b)| a.dot(*b).abs() <= UNIT)
}

/// The planes of a cell as cutters: a hole's sides are of the feature and the smooth group of the shape that made it.
fn cutters(cell: &Cell) -> Vec<Cutter> {
    cell.sides().map(|(f, p)| (*p, f.origin.clone())).collect()
}

fn region_cutters(region: &ConvexRegion) -> Vec<Cutter> {
    region
        .planes
        .iter()
        .zip(0u32..)
        .map(|(p, i)| (*p, FaceOrigin::feature(i)))
        .collect()
}

/// Peels a region off a cell: the pieces outside it, and the remainder inside. A cell that the region does not reach
/// comes back whole, not cut along planes that turned out not to matter.
fn peel(cell: &Cell, region: &[Cutter]) -> (Vec<Cell>, Option<Cell>) {
    let mut rest = cell.clone();
    let mut kept = Vec::new();
    for (plane, origin) in region {
        match rest.split_with(plane, origin) {
            (Some(inside), outside) => {
                kept.extend(outside);
                rest = inside;
            }
            (None, _) => return (vec![cell.clone()], None),
        }
    }
    debug_assert_eq!(
        check::is_tiled(cell, &kept.iter().chain([&rest]).collect::<Vec<_>>()),
        Ok(())
    );
    (kept, Some(rest))
}

/// The part of a cell inside a region.
fn clip_cell(cell: &Cell, region: &[Cutter]) -> Option<Cell> {
    region
        .iter()
        .try_fold(cell.clone(), |rest, (plane, origin)| {
            rest.split_with(plane, origin).0
        })
}

impl Solid {
    /// "The path's region, holes removed, decomposed into convex pieces, one cell per piece", from `z0` up to `z1`.
    /// Section 5.3. A side face's feature is the number of its edge in the normalised path: the contour's edges, then
    /// each hole's. The bottom and the top have the next two numbers.
    pub fn prism(path: &Path2, z0: f64, z1: f64) -> Result<Solid, PathError> {
        Solid::prism_in(&Frame::WORLD, path, z0, z1, None)
    }

    /// `prism` over a path in a frame's own plan, standing along the frame's z. `smooth` is the group of its sides when
    /// they facet one curved surface. A vertex in an error is one of the path as given when `normalise` refuses it, and of
    /// the normalised path when the prism over it leaves the world.
    pub fn prism_in(
        frame: &Frame,
        path: &Path2,
        z0: f64,
        z1: f64,
        smooth: Option<u16>,
    ) -> Result<Solid, PathError> {
        if !path.closed {
            return Err(PathError::Open);
        }
        if !is_orthonormal(frame) {
            return Err(PathError::Frame);
        }
        if !is_thick(z1 - z0) {
            return Err(PathError::Thin);
        }
        let path = path.normalise()?;
        let pieces = decompose(&path)?;
        let sides = pieces.edges.len() as u32;
        let mut cells = Vec::with_capacity(pieces.rings.len());
        for ring in &pieces.rings {
            let points: Vec<V2> = ring
                .iter()
                .filter_map(|i| pieces.pts.get(*i).copied())
                .collect();
            let origins: Vec<FaceOrigin> = pairs(ring)
                .map(|e| match pieces.edges.get(&e) {
                    Some(edge) => FaceOrigin {
                        smooth,
                        ..FaceOrigin::feature(*edge)
                    },
                    None => FaceOrigin::CUT,
                })
                .collect();
            let ends = [
                (z0, FaceOrigin::feature(sides)),
                (z1, FaceOrigin::feature(sides + 1)),
            ];
            let cell = Cell::prism_in(frame, &points, &origins, ends).map_err(|i| {
                let vertex = ring.get(i).copied().unwrap_or(0);
                numbered(&path, vertex, |hole, vertex| PathError::OutOfWorld {
                    hole,
                    vertex,
                })
            })?;
            cells.extend(cell);
        }
        Ok(Solid { cells })
    }

    /// "Evaluates a construction tree in a world frame, using the operations below." Section 5.3. A box has its corner at
    /// its own origin; a cylinder is the regular prism inscribed in its circle, centred on the origin with its first
    /// vertex on +x; both stand on z = 0. Each cylinder in the tree is a smooth group of its own.
    ///
    /// The sliver rule has been applied to the result. What it dropped is not in it; `from_shape_settled` tells.
    pub fn from_shape(shape: &ShapeExpr, frame: &Frame) -> Result<Solid, ShapeError> {
        Solid::from_shape_settled(shape, frame).map(|s| Solid { cells: s.cells })
    }

    /// `from_shape`, with the slivers that were dropped, for the `N-SLIVER` note.
    pub fn from_shape_settled(shape: &ShapeExpr, frame: &Frame) -> Result<Settled, ShapeError> {
        let mut groups = 0;
        let settled = settle(evaluate(shape, frame, &mut groups, 0)?.cells);
        match (settled.cells.is_empty(), settled.dropped.is_empty()) {
            (false, _) => Ok(settled),
            (true, false) => Err(ShapeError::Thin),
            (true, true) => Err(ShapeError::Empty),
        }
    }

    /// "Intersection with a convex region: each cell is split by each plane, keeping the inside." Section 5.3.
    pub fn clip(&self, region: &ConvexRegion) -> Solid {
        let region = region_cutters(region);
        Solid {
            cells: self
                .cells
                .iter()
                .filter_map(|c| clip_cell(c, &region))
                .collect(),
        }
    }

    /// Peel: "for each cell, split by the region's planes in order; each outside piece is kept, the inside remainder
    /// continues". Returns (kept, removed), which are disjoint and tile the input. Section 5.3. A piece may be a sliver
    /// (`Cell::is_sliver`).
    pub fn subtract_region(&self, region: &ConvexRegion) -> (Solid, Solid) {
        self.peeled(&region_cutters(region), None)
    }

    /// `reach` is the box of the region where it is known: cells clear of it are not cut.
    fn peeled(&self, region: &[Cutter], reach: Option<Aabb>) -> (Solid, Solid) {
        let (mut kept, mut removed) = (Vec::new(), Vec::new());
        for c in &self.cells {
            if reach.is_some_and(|b| !b.overlaps(&c.aabb())) {
                kept.push(c.clone());
                continue;
            }
            let (outside, inside) = peel(c, region);
            kept.extend(outside);
            removed.extend(inside);
        }
        (Solid { cells: kept }, Solid { cells: removed })
    }

    /// "`subtract_region` for each cell of the argument, pruned by bounding boxes." Returns (kept, removed). Section 5.3.
    pub fn subtract(&self, other: &Solid) -> (Solid, Solid) {
        let mut kept = self.clone();
        let mut removed = Solid::default();
        for c in &other.cells {
            let (outside, inside) = kept.peeled(&cutters(c), Some(c.aabb()));
            kept = outside;
            removed.cells.extend(inside.cells);
        }
        (kept, removed)
    }

    /// "`a` plus `b.subtract(a)`. Used inside one block's own construction (a `solid`'s shape tree); never between
    /// blocks." Section 5.3.
    pub fn union(a: &Solid, b: &Solid) -> Solid {
        let mut cells = a.cells.clone();
        cells.extend(b.subtract(a).0.cells);
        Solid { cells }
    }

    /// "The union over cell pairs of `clip`." Section 5.3.
    pub fn intersect(a: &Solid, b: &Solid) -> Solid {
        let mut cells = Vec::new();
        for d in &b.cells {
            let (region, reach) = (cutters(d), d.aabb());
            cells.extend(
                a.cells
                    .iter()
                    .filter(|c| reach.overlaps(&c.aabb()))
                    .filter_map(|c| clip_cell(c, &region)),
            );
        }
        Solid { cells }
    }

    /// "The polygons `cell ∩ plane`, in the plane's 2D frame, for areas." Half-open: "a cell contributes only if it
    /// extends above the plane by more than `T_ON`". Section 5.3.
    pub fn section(&self, plane: &Plane) -> Region2 {
        let (x, y) = plane_axes(plane.n);
        let flat = |p: P3i| {
            let v = p.to_v3();
            snap2(V2::new(x.dot(v), y.dot(v)))
        };
        let pieces = self
            .cells
            .iter()
            .filter_map(|c| {
                let mut ring: Vec<[i64; 2]> =
                    section_ring(c, plane)?.into_iter().map(flat).collect();
                ring.dedup();
                if ring.first() == ring.last() {
                    ring.pop();
                }
                match area2(&ring) {
                    0 => None,
                    a => {
                        if a < 0 {
                            ring.reverse();
                        }
                        Some(ring)
                    }
                }
            })
            .collect();
        Region2 { pieces }
    }

    /// The volume in cubic metres: "exact for the stored polytope up to `f64` summation". Section 5.3.
    pub fn volume(&self) -> f64 {
        self.cells.iter().map(Cell::volume).sum()
    }

    /// The centre of volume: "exact for the stored polytope up to `f64` summation". Section 5.3. The origin for an empty
    /// solid.
    pub fn centroid(&self) -> V3 {
        let (mut sum, mut volume) = (V3::ZERO, 0.0);
        for c in &self.cells {
            let v = c.volume();
            sum += c.centroid() * v;
            volume += v;
        }
        if volume > 0.0 {
            sum / volume
        } else {
            V3::ZERO
        }
    }

    /// The bounding box of the cells: exact. Section 5.3.
    pub fn aabb(&self) -> Aabb {
        self.cells
            .iter()
            .fold(Aabb::EMPTY, |b, c| b.union(&c.aabb()))
    }
}

/// The polygon in which a plane meets a cell that rises above it: where the cell is cut, or the face it stands on.
fn section_ring(cell: &Cell, plane: &Plane) -> Option<Vec<P3i>> {
    if !is_plane(plane) {
        return None;
    }
    let (lo, hi) = cell.extent(plane.n);
    if hi - plane.d <= T_ON || lo - plane.d > T_ON {
        return None;
    }
    if let (_, Some(above)) = cell.split(plane) {
        // The face on the plane, whether the cut made it or the cell had it; a face smaller than the tolerance could
        // lie there beside it.
        let on = |v: &P3i| plane.distance(v.to_v3()).abs() <= T_ON;
        let spread = |r: &[P3i]| {
            let r: Vec<V3> = r.iter().map(|v| v.to_v3()).collect();
            ring_area(&r, plane.n).abs()
        };
        return above
            .faces
            .iter()
            .map(|f| above.ring(f).collect::<Vec<_>>())
            .filter(|r| r.iter().all(on))
            .max_by(|a, b| spread(a).total_cmp(&spread(b)));
    }
    None
}

fn evaluate(
    shape: &ShapeExpr,
    frame: &Frame,
    groups: &mut u16,
    depth: u32,
) -> Result<Solid, ShapeError> {
    if depth >= SHAPE_DEPTH {
        return Err(ShapeError::TooDeep);
    }
    if !is_orthonormal(frame) {
        return Err(ShapeError::Frame);
    }
    let depth = depth + 1;
    let closed = |pts: Vec<V2>| Path2 {
        pts,
        closed: true,
        ..Path2::default()
    };
    let thin = |d: f64| !is_thick(d);
    let prism = |path: &Path2, h: f64, smooth| {
        Solid::prism_in(frame, path, 0.0, h, smooth).map_err(|e| match e {
            PathError::Thin => ShapeError::Thin,
            PathError::Frame => ShapeError::Frame,
            e => ShapeError::Path(e),
        })
    };
    let all =
        |of: &[std::sync::Arc<ShapeExpr>], groups: &mut u16, join: fn(&Solid, &Solid) -> Solid| {
            let mut parts = of.iter();
            let Some(first) = parts.next() else {
                return Ok(Solid::default());
            };
            let mut out = evaluate(first, frame, groups, depth)?;
            for p in parts {
                out = join(&out, &evaluate(p, frame, groups, depth)?);
            }
            Ok(out)
        };
    match shape {
        ShapeExpr::Box { size } => {
            if thin(size.x) || thin(size.y) || thin(size.z) {
                return Err(ShapeError::Thin);
            }
            let ring = vec![
                V2::ZERO,
                V2::new(size.x, 0.0),
                V2::new(size.x, size.y),
                V2::new(0.0, size.y),
            ];
            prism(&closed(ring), size.z, None)
        }
        ShapeExpr::Cylinder { r, h, facets } => {
            let step = std::f64::consts::TAU / f64::from(*facets);
            // The chord also bounds the number of facets, so the loop below is short.
            if *facets < 3 || thin(*h) || thin(2.0 * r * libm::sin(step / 2.0)) {
                return Err(ShapeError::Thin);
            }
            let group = *groups;
            *groups = groups.wrapping_add(1);
            let ring = (0..*facets)
                .map(|i| {
                    let a = step * f64::from(i);
                    V2::new(r * libm::cos(a), r * libm::sin(a))
                })
                .collect();
            prism(&closed(ring), *h, Some(group))
        }
        ShapeExpr::Prism { path, h } => prism(path, *h, None),
        ShapeExpr::Placed(inner, of) => evaluate(of, &frame.compose(inner), groups, depth),
        ShapeExpr::Union(of) => all(of, groups, Solid::union),
        ShapeExpr::Inter(of) => all(of, groups, Solid::intersect),
        ShapeExpr::Diff(a, b) => {
            let a = evaluate(a, frame, groups, depth)?;
            Ok(a.subtract(&evaluate(b, frame, groups, depth)?).0)
        }
        ShapeExpr::Cut(of, plane) => {
            if !is_plane(plane) {
                return Err(ShapeError::Plane);
            }
            let of = evaluate(of, frame, groups, depth)?;
            let world = Plane::through(frame.point(plane.n * plane.d), frame.vector(plane.n));
            Ok(of.clip(&ConvexRegion {
                planes: vec![world],
            }))
        }
    }
}
