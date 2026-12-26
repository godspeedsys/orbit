//! Work package: foundation. Implements the plane region of 5.1 and its operations of 5.3: "the 2D counterparts, built on a
//! split by a line with the same classification (`T_ON`) and the same sliver rule".
//!
//! They are not a second implementation. For the length of an operation a piece stands up as a prism one metre high, and
//! the operation is that of `Solid` followed by `settle`; what is left is read off the bottom faces. So a line cuts a
//! polygon just as a plane cuts a cell, and there is one split and one sliver rule to get right.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::kernel::chain::{holds, nest, unpinched, Chain, Points};
use crate::kernel::check::is_convex_ring;
use crate::kernel::decompose::{decompose, in_plan};
use crate::kernel::path::{area2, simplify, snap2, Corner};
use crate::kernel::poly::pairs;
use crate::kernel::tol::{RES, T_IN, T_VTX};
use crate::kernel::weld::{find, join, weld, Welded};
use crate::kernel::{settle, Cell, ConvexRegion, FaceOrigin, PathError, Solid};
use crate::num::{from_lattice, Frame, P3i, Plane, V2, V3};
use crate::value::Path2;

/// the same idea in a plane: disjoint convex polygons
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Region2 {
    pub pieces: Vec<Vec<[i64; 2]>>,
}

/// One closed outline of a body on a plane, in the plane's 2D frame (5.2): what `Skin::cut` returns (5.3).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Loop2 {
    pub pts: Vec<V2>,
}

impl Region2 {
    /// "Decomposes a simple polygon with holes into convex pieces (ear clipping, then merging)." Section 5.3.
    pub fn from_path(path: &Path2) -> Result<Region2, PathError> {
        let pieces = decompose(&path.normalise()?)?;
        Ok(Region2 {
            pieces: pieces
                .rings
                .iter()
                .map(|r| {
                    r.iter()
                        .filter_map(|i| pieces.pts.get(*i))
                        .map(|p| snap2(*p))
                        .collect()
                })
                .collect(),
        })
    }

    /// The points in either region, as disjoint convex pieces: the 2D counterpart of `Solid::union`. Section 5.3.
    pub fn union(&self, other: &Region2) -> Region2 {
        lying(Solid::union(&self.standing(), &other.standing()))
    }

    /// The points of this region outside `other`: the 2D counterpart of `Solid::subtract`. Section 5.3.
    pub fn subtract(&self, other: &Region2) -> Region2 {
        lying(self.standing().subtract(&other.standing()).0)
    }

    /// The points in both regions: the 2D counterpart of `Solid::intersect`. Section 5.3.
    pub fn intersect(&self, other: &Region2) -> Region2 {
        lying(Solid::intersect(&self.standing(), &other.standing()))
    }

    /// The pieces as prisms from 0 to 1 m. A piece without area, or beyond the ends of the world, is none.
    fn standing(&self) -> Solid {
        let ends = [(0.0, FaceOrigin::CUT), (1.0, FaceOrigin::CUT)];
        Solid {
            cells: self
                .pieces
                .iter()
                .map(|p| {
                    // A cut can leave a corner twice, and no plane stands on an edge without length.
                    let mut ring = p.clone();
                    ring.dedup();
                    if ring.len() > 1 && ring.first() == ring.last() {
                        ring.pop();
                    }
                    ring
                })
                .flat_map(|p| upright(p.iter().map(|v| flat(*v)).collect()))
                .filter_map(|ring| {
                    let sides = vec![FaceOrigin::CUT; ring.len()];
                    Cell::prism_in(&Frame::WORLD, &ring, &sides, ends.clone())
                        .ok()
                        .flatten()
                })
                .collect(),
        }
    }

    /// "Returns boundary loops with holes; shared edges are cancelled with the tolerant on-segment test, as intervals
    /// along their common line." One closed path for each outer loop, with its holes. Section 5.3.
    ///
    /// The contours run counter-clockwise and the holes clockwise, and a vertex in the middle of a straight run is left
    /// out, so the outline does not show how the region is divided. Two parts that touch at a vertex have an outline each.
    pub fn outline(&self) -> Vec<Path2> {
        let (points, rings) = self.conformed();
        let mut chain = Chain::default();
        for r in &rings {
            chain.add(r, 1);
        }
        let at = |v: u32| points.at(v).to_v3().xy();
        let loops = chain
            .loops(at)
            .into_iter()
            .flat_map(|r| unpinched(r, at))
            .collect();
        // A stray is what two pieces overlap by, a few lattice steps wide.
        nest(loops, at)
            .outlines
            .into_iter()
            .filter_map(|(contour, holes)| {
                let straight = |ring: Vec<u32>| -> Option<Vec<V2>> {
                    let corners = ring.into_iter().enumerate();
                    let corners = corners.map(|(i, v)| Corner::bare(at(v), i)).collect();
                    let ring = simplify(corners, true);
                    (ring.len() > 2).then(|| ring.into_iter().map(|c| c.at).collect())
                };
                let pts = straight(contour)?;
                Some(Path2 {
                    fixed: vec![false; pts.len()],
                    labels: vec![None; pts.len()],
                    pts,
                    closed: true,
                    holes: holes.into_iter().filter_map(straight).collect(),
                    ..Path2::default()
                })
            })
            .collect()
    }

    /// The vertices of the pieces, welded, and each piece's ring with its edges split at the vertices on them.
    fn conformed(&self) -> (Points, Vec<Vec<u32>>) {
        let all: Vec<P3i> = self
            .pieces
            .iter()
            .flatten()
            .map(|[x, y]| P3i([*x, *y, 0]))
            .collect();
        let Welded { verts, of } = weld(&all);
        let points = Points::new(verts);
        let mut of = of.into_iter();
        let rings = self
            .pieces
            .iter()
            .map(|p| points.conform(&of.by_ref().take(p.len()).collect::<Vec<u32>>()))
            .collect();
        (points, rings)
    }

    /// The area in square metres. Section 5.3.
    pub fn area(&self) -> f64 {
        let twice: i128 = self.pieces.iter().map(|p| area2(p)).sum();
        twice as f64 / 2.0 * (RES * RES)
    }

    /// Whether the point is in the region, by the tolerant in-plane test of 5.2: inside a piece or within `T_IN` of it.
    /// A point outside the world is in no region. Section 5.3.
    pub fn contains(&self, p: V2) -> bool {
        in_plan(p)
            && self.pieces.iter().any(|piece| {
                let ring: Vec<V2> = piece.iter().map(|v| flat(*v)).collect();
                holds(&ring, p, T_IN)
            })
    }

    /// "Keeps the part of a region on one side of a line": the part to the left of the line from `a` to `b`. Section 5.3.
    /// Two points that are one give no line, and nothing is cut.
    pub fn clip(&self, a: V2, b: V2) -> Region2 {
        let Some(along) = (b - a).normalized() else {
            return self.clone();
        };
        let line = Plane::through(a.with_z(0.0), (-along.perp()).with_z(0.0));
        lying(self.standing().clip(&ConvexRegion { planes: vec![line] }))
    }

    /// "Returns its connected components with a convexity flag", true when the component is convex. Section 5.3. Pieces
    /// that share a stretch of an edge are connected; pieces that touch at a point are not. Convex is to within `T_IN` and
    /// is a property of the component's outline, however many pieces it is in.
    pub fn components(&self) -> Vec<(Region2, bool)> {
        let (_, rings) = self.conformed();
        let mut parent: Vec<usize> = (0..rings.len()).collect();
        let mut owner: BTreeMap<(u32, u32), usize> = BTreeMap::new();
        for (i, r) in rings.iter().enumerate() {
            owner.extend(pairs(r).map(|e| (e, i)));
        }
        for (&(a, b), &i) in &owner {
            if let Some(&j) = owner.get(&(b, a)) {
                join(&mut parent, i, j);
            }
        }
        let mut parts: BTreeMap<usize, Region2> = BTreeMap::new();
        for (i, p) in self.pieces.iter().enumerate() {
            let part = parts.entry(find(&mut parent, i)).or_default();
            part.pieces.push(p.clone());
        }
        parts
            .into_values()
            .map(|r| {
                let convex = match r.outline().as_slice() {
                    [one] if one.holes.is_empty() => {
                        let ring: Vec<V3> = one.pts.iter().map(|p| p.with_z(0.0)).collect();
                        is_convex_ring(&ring, V3::Z, |_| 0.0)
                    }
                    _ => false,
                };
                (r, convex)
            })
            .collect()
    }
}

/// How far the farthest vertex of a ring is to the right of the line of one of its edges.
fn overhang(ring: &[V2]) -> f64 {
    let edges = ring.iter().zip(ring.iter().cycle().skip(1));
    let lines = edges.filter_map(|(a, b)| Some((*a, (*b - *a).normalized()?)));
    lines
        .flat_map(|(a, u)| ring.iter().map(move |p| -u.cross(*p - a)))
        .fold(0.0, f64::max)
}

/// A piece in parts that each stand on their own edges. A piece is convex where it was made, but its corners have been
/// rounded to the lattice since, and the line of a short edge then misses a corner far along it by more than a cell may
/// have (K1). Such a piece is cut from corner to corner, so there are no new vertices.
fn upright(ring: Vec<V2>) -> Vec<Vec<V2>> {
    let (n, over) = (ring.len(), overhang(&ring));
    if over <= T_VTX / 2.0 || n < 4 {
        return vec![ring];
    }
    let part = |i: usize, j: usize| -> Vec<V2> {
        let from = ring.iter().cycle().skip(i);
        from.take((j + n - i) % n + 1).copied().collect()
    };
    let cuts = (0..n).flat_map(|i| (i + 2..n).map(move |j| (i, j)));
    let best = cuts
        .filter(|(i, j)| (*i, *j) != (0, n - 1))
        .map(|(i, j)| [part(i, j), part(j, i)])
        .map(|[a, b]| (overhang(&a).max(overhang(&b)), a, b))
        .min_by(|a, b| a.0.total_cmp(&b.0));
    match best {
        Some((left, a, b)) if left < over => [a, b].into_iter().flat_map(upright).collect(),
        _ => vec![ring],
    }
}

fn flat([x, y]: [i64; 2]) -> V2 {
    V2::new(from_lattice(x), from_lattice(y))
}

/// The region that prisms stand on, after the sliver rule. All pieces of a region are parts of one thing, so a strip too
/// narrow to keep goes to whatever lies beside it.
fn lying(prisms: Solid) -> Region2 {
    let pieces = settle(prisms.cells)
        .cells
        .iter()
        .filter_map(|c| {
            let (bottom, _) = c.sides().min_by(|(_, p), (_, q)| p.n.z.total_cmp(&q.n.z))?;
            let mut ring: Vec<[i64; 2]> = c.ring(bottom).map(|P3i([x, y, _])| [x, y]).collect();
            // Seen from outside, which is from below.
            ring.reverse();
            (area2(&ring) > 0).then_some(ring)
        })
        .collect();
    Region2 { pieces }
}
