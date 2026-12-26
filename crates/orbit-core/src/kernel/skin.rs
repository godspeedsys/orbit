//! Work package: foundation. Implements skin extraction (5.4), the body of 5.1 and `Skin::cut` of 5.3.
//!
//! The skin is closed by construction and not by the accuracy of its points. The faces of a cell, as chains of directed
//! edges between welded vertices, close; so do those of all cells together. Where two faces lie back to back, their
//! common part is worked out once, as one ring of vertices, and taken from both, which adds nothing to the sum. Every edge
//! is split at the vertices on it by a rule that looks at its two ends alone (`chain.rs`), and cutting what is left of a
//! face into convex pieces adds each new edge in both directions. So whatever a tolerance decides, K3 holds; how well the
//! skin fits the faces (K4) is all that depends on it.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::ids::{InstId, MaterialId};
use crate::kernel::chain::{holds, nest, twice_area, unpinched, Chain, Nested, Points};
use crate::kernel::check;
use crate::kernel::decompose::face_pieces;
use crate::kernel::poly::{pairs, plane_axes, ring_width};
use crate::kernel::sliver::{back_to_back, same_plane};
use crate::kernel::split::{is_plane, reduce};
use crate::kernel::tol::{PARALLEL, T_LIE, T_ON, T_VTX};
use crate::kernel::weld::{find, join, weld};
use crate::kernel::{Cell, CellFace, Loop2};
use crate::num::{P3i, Plane, V2, V3};

/// welded vertices, by index
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Skin {
    pub verts: Vec<P3i>,
    pub pieces: Vec<SkinPiece>,
    pub edges: Vec<SkinEdge>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkinPiece {
    pub ring: Vec<u32>,
    pub normal: V3,
    pub material: MaterialId,
    /// (cell, face)
    pub source: (u32, u16),
}

/// Smooth: drawn only where it is a silhouette
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EdgeClass {
    Crease,
    Smooth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkinEdge {
    pub a: u32,
    pub b: u32,
    pub class: EdgeClass,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Body {
    pub id: InstId,
    pub members: Vec<InstId>,
    /// the members' shells, concatenated: the body before anything was cut from it
    pub shell: Vec<Cell>,
    /// the final cells
    pub cells: Vec<Cell>,
    /// slivers that were removed (5.3); normally empty
    pub dropped: Vec<Cell>,
    pub skin: Skin,
}

/// `E-INTERNAL`: why a set of cells has no skin (5.4).
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum SkinError {
    /// faces that are each in one plane with the next, but the first is not with the last
    #[error("face {face} of cell {cell} is in a chain of planes that spreads over more than twice the tolerance")]
    PlaneChain { cell: u32, face: u16 },
}

/// How often the faces are gone through at most. Once is the rule; a second time is for outlines that cross by a few
/// lattice steps, and each time puts more vertices on more edges.
const ROUNDS: usize = 6;

/// A face of a cell on its way to the skin.
struct Side<'a> {
    cell: u32,
    face: u16,
    of: (&'a Cell, &'a CellFace),
    plane: Plane,
    /// welded vertices, counter-clockwise seen from outside
    ring: Vec<u32>,
}

/// Faces that lie in one plane, with the plane's 2D frame.
struct Group {
    x: V3,
    y: V3,
    /// the faces that look along the frame's normal, and those that look against it
    sides: [Vec<usize>; 2],
}

/// A part that two faces lying back to back have in common, as a ring counter-clockwise in the frame of their group.
struct Common {
    ring: Vec<u32>,
    /// the other face
    with: usize,
}

/// "The boundary of the union of its cells, as convex pieces that remember which cell face they came from": weld, group
/// coplanar faces, cancel, make conforming, classify edges. Section 5.4. The material of a piece is the finish of its face,
/// or the nil material where the face has none; `skin_with` takes the cells' own.
pub fn skin(cells: &[Cell]) -> Result<Skin, SkinError> {
    skin_with(cells, |_| MaterialId(0))
}

/// `skin`, with the material of each cell, which only the block that built it knows. A face with a finish of its own keeps
/// that.
pub fn skin_with(
    cells: &[Cell],
    material: impl Fn(&Cell) -> MaterialId,
) -> Result<Skin, SkinError> {
    // 1. Weld.
    let all: Vec<P3i> = cells.iter().flat_map(|c| c.verts.iter().copied()).collect();
    let welded = weld(&all);
    let mut sides: Vec<Side> = Vec::new();
    let mut first = 0;
    for (c, cell) in cells.iter().zip(0u32..) {
        for ((face, plane), f) in c.sides().zip(0u16..) {
            let ring = reduce(
                face.ring
                    .iter()
                    .filter_map(|v| welded.of.get(first + usize::from(*v)))
                    .map(|v| *v as usize),
            );
            if !ring.is_empty() {
                sides.push(Side {
                    cell,
                    face: f,
                    of: (c, face),
                    plane: *plane,
                    ring: ring.into_iter().map(|v| v as u32).collect(),
                });
            }
        }
        first += c.verts.len();
    }
    let mut points = Points::new(welded.verts);

    // 2. Group coplanar faces, and 3. find what lies back to back.
    let groups = coplanar(&sides)?;
    let mut common: Vec<Vec<Common>> = sides.iter().map(|_| Vec::new()).collect();
    let mut place: Vec<(usize, usize)> = vec![(0, 0); sides.len()];
    for (g, group) in groups.iter().enumerate() {
        for (up, members) in group.sides.iter().enumerate() {
            for i in members {
                if let Some(slot) = place.get_mut(*i) {
                    *slot = (g, up);
                }
            }
        }
        for (i, j) in facing_pairs(&sides, group, &points) {
            let (Some(a), Some(b)) = (sides.get(i), sides.get(j)) else {
                continue;
            };
            if let Some(ring) = overlap(&a.ring, &b.ring, group, &mut points) {
                if let Some(list) = common.get_mut(i) {
                    list.push(Common {
                        ring: ring.clone(),
                        with: j,
                    });
                }
                if let Some(list) = common.get_mut(j) {
                    list.push(Common { ring, with: i });
                }
            }
        }
    }

    // 3 and 4. What is left of each face. Where its parts cross by a few steps, the vertices there are put on the edges
    // they are beside, and the faces are gone through again.
    let mut found = Vec::new();
    for round in 0..ROUNDS {
        let (pieces, crossed) = uncovered(&sides, &groups, &place, &common, &points);
        found = pieces;
        let mut again = false;
        for (rings, i) in &crossed {
            if let Some(group) = place.get(*i).and_then(|(g, _)| groups.get(*g)) {
                let at: BTreeMap<u32, V2> = rings
                    .iter()
                    .flatten()
                    .map(|v| (*v, group.flat(points.at(*v))))
                    .collect();
                again |= points.force(rings, |v| at.get(&v).copied().unwrap_or(V2::ZERO));
            }
        }
        if !again || round + 1 == ROUNDS {
            break;
        }
    }

    // 5. Classify edges, and number the vertices that are used.
    let mut used: BTreeMap<u32, u32> = found.iter().flat_map(|(_, r)| r).map(|v| (*v, 0)).collect();
    let mut by_place: Vec<(P3i, u32)> = used.keys().map(|v| (points.at(*v), *v)).collect();
    by_place.sort_unstable();
    for ((_, v), n) in by_place.iter().zip(0u32..) {
        used.insert(*v, n);
    }
    let mut pieces = Vec::with_capacity(found.len());
    let mut meets: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
    for (k, (i, ring)) in found.iter().enumerate() {
        let Some(side) = sides.get(*i) else { continue };
        let ring: Vec<u32> = ring.iter().filter_map(|v| used.get(v).copied()).collect();
        for (a, b) in pairs(&ring) {
            meets.entry((a.min(b), a.max(b))).or_default().push(k);
        }
        let (cell, face) = side.of;
        pieces.push(SkinPiece {
            ring,
            normal: side.plane.n,
            material: face.origin.finish.unwrap_or_else(|| material(cell)),
            source: (side.cell, side.face),
        });
    }
    let about = |k: usize| {
        let (i, _) = found.get(k)?;
        Some((sides.get(*i)?, *place.get(*i)?, pieces.get(k)?.material))
    };
    let edges = meets
        .iter()
        .filter_map(|(&(a, b), by)| {
            let class = match *by.as_slice() {
                [j, k] => {
                    let ((s, g, m), (t, h, n)) = (about(j)?, about(k)?);
                    if g == h && m == n {
                        return None;
                    }
                    let group = |s: &Side| {
                        let (cell, face) = s.of;
                        face.origin
                            .smooth
                            .map(|smooth| (cell.tag.inst, cell.tag.part, smooth))
                    };
                    if group(s).is_some() && group(s) == group(t) {
                        EdgeClass::Smooth
                    } else {
                        EdgeClass::Crease
                    }
                }
                _ => EdgeClass::Crease,
            };
            Some(SkinEdge { a, b, class })
        })
        .collect();
    let skin = Skin {
        verts: by_place.into_iter().map(|(p, _)| p).collect(),
        pieces,
        edges,
    };
    debug_assert_eq!(check::k3(&skin), Ok(()));
    Ok(skin)
}

/// Rings of vertices, each with the number of the face it is a part of.
type Parts = Vec<(usize, Vec<u32>)>;

/// Outlines with their holes, each with the number of the face it is a part of.
type Crossed = Vec<(Vec<Vec<u32>>, usize)>;

/// Steps 3 and 4 of 5.4 for every face: what is left of it when the parts it has in common with the faces against it are
/// taken away, with every edge split at the vertices on it, as convex pieces. Also the outlines that crossed themselves or
/// their holes, with the face each came from.
fn uncovered(
    sides: &[Side],
    groups: &[Group],
    place: &[(usize, usize)],
    common: &[Vec<Common>],
    points: &Points,
) -> (Parts, Crossed) {
    let mut found: Vec<(usize, Vec<u32>)> = Vec::new();
    let mut crossed = Vec::new();
    for (i, (side, taken)) in sides.iter().zip(common).enumerate() {
        let whole = points.conform(&side.ring);
        let Some((group, up)) = place
            .get(i)
            .and_then(|(g, up)| Some((groups.get(*g)?, *up)))
        else {
            continue;
        };
        if taken.is_empty() {
            found.push((i, whole));
            continue;
        }
        // In a frame in which the face is counter-clockwise.
        let hand = if up == 0 { 1.0 } else { -1.0 };
        let flat = |v: u32| {
            let p = group.flat(points.at(v));
            V2::new(p.x * hand, p.y)
        };
        let mut chain = Chain::default();
        chain.add(&whole, 1);
        let rings: Vec<Vec<u32>> = taken.iter().map(|c| points.conform(&c.ring)).collect();
        for ring in &rings {
            chain.add(ring, if up == 0 { -1 } else { 1 });
        }
        // A loop that comes back to a vertex may be a part of the face and a strip of the other one in one.
        let loops = chain
            .loops(flat)
            .into_iter()
            .flat_map(|r| unpinched(r, flat))
            .collect();
        let Nested { outlines, strays } = nest(loops, flat);
        for (contour, holes) in outlines {
            let (pieces, clean) = convex(&contour, &holes, flat);
            found.extend(pieces.into_iter().map(|r| (i, r)));
            if !clean {
                crossed.push(([vec![contour], holes].concat(), i));
            }
        }
        // Where the common part reaches a few steps beyond this face, the face opposite it is what one sees.
        for ring in strays {
            let edges: BTreeSet<(u32, u32)> = pairs(&ring).collect();
            let opposite = rings.iter().zip(taken).find(|(r, _)| {
                pairs(r).any(|(a, b)| edges.contains(&(a, b)) || edges.contains(&(b, a)))
            });
            let from = opposite.map_or(i, |(_, c)| c.with);
            let turned = |v: u32| {
                let p = flat(v);
                V2::new(-p.x, p.y)
            };
            let (pieces, clean) = convex(&ring, &[], turned);
            found.extend(pieces.into_iter().map(|r| (from, r)));
            if !clean {
                crossed.push((vec![ring], i));
            }
        }
    }
    found.sort_by_key(|(i, _)| *i);
    (found, crossed)
}

impl Group {
    fn flat(&self, p: P3i) -> V2 {
        let v = p.to_v3();
        V2::new(self.x.dot(v), self.y.dot(v))
    }
}

/// Step 2 of 5.4: the faces in groups of one plane each. "The grouping is a pure function of the body's cells."
fn coplanar(sides: &[Side]) -> Result<Vec<Group>, SkinError> {
    // A plane and its reverse have the same distance from the origin, so faces that belong together are near one another
    // in this order.
    let mut order: Vec<(f64, usize)> = sides
        .iter()
        .enumerate()
        .map(|(i, s)| (s.plane.d.abs(), i))
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut parent: Vec<usize> = (0..sides.len()).collect();
    for (k, (d, i)) in order.iter().enumerate() {
        let near = order.iter().skip(k + 1).take_while(|(e, _)| e - d <= T_ON);
        for (_, j) in near {
            if let (Some(p), Some(q)) = (sides.get(*i), sides.get(*j)) {
                if same_plane(&p.plane, &q.plane) || back_to_back(&p.plane, &q.plane) {
                    join(&mut parent, *i, *j);
                }
            }
        }
    }
    let mut groups: BTreeMap<usize, Group> = BTreeMap::new();
    let mut spread: BTreeMap<usize, (f64, f64)> = BTreeMap::new();
    for (i, s) in sides.iter().enumerate() {
        let root = find(&mut parent, i);
        // A root is the first of its group, so its plane is the group's.
        let lead = sides.get(root).map_or(s.plane, |r| r.plane);
        let group = groups.entry(root).or_insert_with(|| {
            let (x, y) = plane_axes(lead.n);
            Group {
                x,
                y,
                sides: [Vec::new(), Vec::new()],
            }
        });
        let along = s.plane.n.dot(lead.n) > 0.0;
        let [up, down] = &mut group.sides;
        if along { up } else { down }.push(i);
        let d = if along { s.plane.d } else { -s.plane.d };
        let (lo, hi) = spread.entry(root).or_insert((d, d));
        (*lo, *hi) = (lo.min(d), hi.max(d));
        if *hi - *lo > 2.0 * T_ON {
            return Err(SkinError::PlaneChain {
                cell: s.cell,
                face: s.face,
            });
        }
    }
    Ok(groups.into_values().collect())
}

/// The pairs of faces of a group, one looking each way, whose extents in the plane overlap.
fn facing_pairs(sides: &[Side], group: &Group, points: &Points) -> Vec<(usize, usize)> {
    let [up, down] = &group.sides;
    if up.is_empty() || down.is_empty() {
        return Vec::new();
    }
    let extent = |i: &usize| {
        let ring = sides.get(*i).map_or(&[][..], |s| &s.ring);
        crate::num::Rect2::from_points(ring.iter().map(|v| group.flat(points.at(*v))))
    };
    let mut below: Vec<(crate::num::Rect2, usize)> = down.iter().map(|j| (extent(j), *j)).collect();
    below.sort_by(|a, b| a.0.min.x.total_cmp(&b.0.min.x).then(a.1.cmp(&b.1)));
    let mut out = Vec::new();
    for i in up {
        let a = extent(i);
        out.extend(
            below
                .iter()
                .take_while(|(b, _)| b.min.x < a.max.x)
                .filter(|(b, _)| a.min.x < b.max.x && a.min.y < b.max.y && b.min.y < a.max.y)
                .map(|(_, j)| (*i, *j)),
        );
    }
    out
}

/// The common part of two convex faces in one plane: the vertices of each that are in the other, and the points where their
/// edges cross, in order round their middle. None when it is no wider than twice `T_LIE`: the two then lie side by side.
fn overlap(a: &[u32], b: &[u32], group: &Group, points: &mut Points) -> Option<Vec<u32>> {
    let flat = |r: &[u32], points: &Points| -> Vec<V2> {
        r.iter().map(|v| group.flat(points.at(*v))).collect()
    };
    let (fa, fb) = (flat(a, points), flat(b, points));
    let mut ring: BTreeSet<u32> = BTreeSet::new();
    for (own, at, other) in [(a, &fa, &fb), (b, &fb, &fa)] {
        ring.extend(
            own.iter()
                .zip(at)
                .filter(|(_, p)| holds(other, **p, T_LIE))
                .map(|(v, _)| *v),
        );
    }
    for ((i, j), (p, q)) in pairs(a).zip(pairs(&fa)) {
        for ((k, l), (r, s)) in pairs(b).zip(pairs(&fb)) {
            let (Some(u), Some(w)) = ((q - p).normalized(), (s - r).normalized()) else {
                continue;
            };
            let (sp, sq) = (w.cross(p - r), w.cross(q - r));
            let (sr, ss) = (u.cross(r - p), u.cross(s - p));
            let clear = [sp, sq, sr, ss].iter().all(|s| s.abs() > T_LIE);
            if clear && (sp > 0.0) != (sq > 0.0) && (sr > 0.0) != (ss > 0.0) {
                let on = |a: u32, b: u32, t: f64| {
                    let (a, b) = (points.at(a).to_v3(), points.at(b).to_v3());
                    a + (b - a) * t
                };
                let at = (on(i, j, sp / (sp - sq)) + on(k, l, sr / (sr - ss))) / 2.0;
                ring.insert(points.near_or_new(P3i::snap(at), T_ON));
            }
        }
    }
    let ring: Vec<u32> = ring.into_iter().collect();
    let at = flat(&ring, points);
    if ring.len() < 3 {
        return None;
    }
    let middle = at.iter().fold(V2::ZERO, |s, p| s + *p) / at.len() as f64;
    let mut round: Vec<(f64, u32, V2)> = ring
        .into_iter()
        .zip(at)
        .map(|(v, p)| {
            let d = p - middle;
            (libm::atan2(d.y, d.x), v, p)
        })
        .collect();
    round.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let at: Vec<V2> = round.iter().map(|(_, _, p)| *p).collect();
    let solid: Vec<V3> = at.iter().map(|p| p.with_z(0.0)).collect();
    if twice_area(&at) <= 0.0 || ring_width(&solid, V3::Z) <= 2.0 * T_LIE {
        return None;
    }
    Some(round.into_iter().map(|(_, v, _)| v).collect())
}

/// A region with holes as convex rings, and whether its outline was clean (`face_pieces`).
fn convex(contour: &[u32], holes: &[Vec<u32>], flat: impl Fn(u32) -> V2) -> (Vec<Vec<u32>>, bool) {
    let mut ids: Vec<u32> = contour
        .iter()
        .chain(holes.iter().flatten())
        .copied()
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let local =
        |r: &[u32]| -> Vec<usize> { r.iter().filter_map(|v| ids.binary_search(v).ok()).collect() };
    let pts = ids.iter().map(|v| flat(*v)).collect();
    let holes = holes.iter().map(|h| local(h)).collect();
    let (pieces, clean) = face_pieces(pts, local(contour), holes);
    let rings = pieces
        .into_iter()
        .map(|r| r.into_iter().filter_map(|i| ids.get(i).copied()).collect())
        .collect();
    (rings, clean)
}

impl Skin {
    /// "The closed outlines of a body on a plane, for poche": because the skin is closed and conforming, "the segments
    /// chain into closed loops by identity of their end points, with no tolerance and no repair". Section 5.3. Outlines run
    /// counter-clockwise in the plane's 2D frame, and the holes in them clockwise.
    ///
    /// Half-open: only what rises above the plane by more than `T_ON` is cut. The vertices of a piece that lies on the plane
    /// itself count as not above it even where welding has moved one of them by more than that, or the top of a floor cut
    /// at its own height would show in patches.
    pub fn cut(&self, plane: &Plane) -> Vec<Loop2> {
        if !is_plane(plane) {
            return Vec::new();
        }
        let height: Vec<f64> = self
            .verts
            .iter()
            .map(|v| plane.distance(v.to_v3()))
            .collect();
        let off = |v: &u32| height.get(*v as usize).copied().unwrap_or(0.0);
        let mut above: Vec<bool> = height.iter().map(|h| *h > T_ON).collect();
        for p in &self.pieces {
            let level = p.normal.cross(plane.n).length() <= PARALLEL;
            if level && p.ring.iter().all(|v| off(v).abs() <= T_VTX) {
                for v in &p.ring {
                    if let Some(slot) = above.get_mut(*v as usize) {
                        *slot = false;
                    }
                }
            }
        }
        let up = |v: u32| above.get(v as usize).copied().unwrap_or(false);

        // Each skin edge between the two classes is crossed at one point, whatever piece it is met from.
        let mut crossings: BTreeMap<(u32, u32), u32> = BTreeMap::new();
        for (a, b) in self.pieces.iter().flat_map(|p| pairs(&p.ring)) {
            if up(a) != up(b) {
                crossings.insert((a.min(b), a.max(b)), 0);
            }
        }
        let (x, y) = plane_axes(plane.n);
        let mut at: Vec<V2> = Vec::with_capacity(crossings.len());
        for (&(a, b), n) in crossings.iter_mut() {
            *n = at.len() as u32;
            let (low, high) = if up(a) { (b, a) } else { (a, b) };
            let point = |v: u32| {
                self.verts
                    .get(v as usize)
                    .copied()
                    .unwrap_or_default()
                    .to_v3()
            };
            let (l, h) = (off(&low), off(&high));
            // A vertex just above the plane that counts as on it is where the edge meets the plane.
            let t = if l < 0.0 && h > 0.0 { l / (l - h) } else { 0.0 };
            let p = point(low) + (point(high) - point(low)) * t;
            at.push(V2::new(x.dot(p), y.dot(p)));
        }

        // Seen from outside a ring runs counter-clockwise, so the segment from where it comes down through the plane to
        // where it next goes up has the body on its left.
        let mut chain = Chain::default();
        for p in &self.pieces {
            let turns: Vec<(u32, bool)> = pairs(&p.ring)
                .filter(|(a, b)| up(*a) != up(*b))
                .filter_map(|(a, b)| Some((*crossings.get(&(a.min(b), a.max(b)))?, up(b))))
                .collect();
            for ((from, rises), (to, _)) in pairs(&turns) {
                if !rises {
                    chain.add_edge(from, to);
                }
            }
        }
        let flat = |v: u32| at.get(v as usize).copied().unwrap_or(V2::ZERO);
        chain
            .loops(flat)
            .into_iter()
            .filter_map(|ring| {
                // Edges that meet the plane at a common end cross it at one place.
                let mut pts: Vec<V2> = ring.into_iter().map(flat).collect();
                pts.dedup();
                while pts.len() > 1 && pts.first() == pts.last() {
                    pts.pop();
                }
                (pts.len() > 2 && twice_area(&pts) != 0.0).then_some(Loop2 { pts })
            })
            .collect()
    }

    /// The faces one sees: pieces of one plane and one material that share an edge, by number. Two pieces that no drawn edge
    /// lies between are in one face.
    pub fn faces(&self) -> Vec<Vec<usize>> {
        let drawn: BTreeSet<(u32, u32)> = self.edges.iter().map(|e| (e.a, e.b)).collect();
        let mut parent: Vec<usize> = (0..self.pieces.len()).collect();
        let mut first: BTreeMap<(u32, u32), usize> = BTreeMap::new();
        for (i, p) in self.pieces.iter().enumerate() {
            for (a, b) in pairs(&p.ring) {
                let e = (a.min(b), a.max(b));
                if !drawn.contains(&e) {
                    let j = *first.entry(e).or_insert(i);
                    join(&mut parent, i, j);
                }
            }
        }
        let mut faces: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for i in 0..self.pieces.len() {
            faces.entry(find(&mut parent, i)).or_default().push(i);
        }
        faces.into_values().collect()
    }

    /// The volume the skin encloses, in cubic metres, by the divergence theorem.
    pub fn volume(&self) -> f64 {
        let point = |v: &u32| {
            self.verts
                .get(*v as usize)
                .copied()
                .unwrap_or_default()
                .to_v3()
        };
        let Some(o) = self.verts.first().map(|v| v.to_v3()) else {
            return 0.0;
        };
        self.pieces
            .iter()
            .filter_map(|p| {
                let ring: Vec<V3> = p.ring.iter().map(|v| point(v) - o).collect();
                let first = *ring.first()?;
                Some(
                    pairs(&ring)
                        .map(|(a, b)| first.dot(a.cross(b)))
                        .sum::<f64>(),
                )
            })
            .sum::<f64>()
            / 6.0
    }
}
