//! Work package: foundation. The invariants K1 to K6 of 5.5 as functions: what debug builds assert after a kernel
//! operation and what every kernel test calls. The proof of a model does not rest on them: `orbit-check` decides the same
//! properties again with code of its own (12.3).

use std::collections::BTreeMap;
use std::fmt;

use crate::kernel::path::off_segment;
use crate::kernel::poly::{clip_ring, pairs, plane_axes, ring_area, ring_perimeter};
use crate::kernel::sliver::{back_to_back, same_plane};
use crate::kernel::split::is_plane;
use crate::kernel::tol::{FP_BOUND, PARALLEL, TOL, T_IN, T_ON, T_VTX};
use crate::kernel::weld::{find, join};
use crate::kernel::{separate, Cell, CellFace, Separation, Skin, SkinPiece};
use crate::num::{Aabb, Plane, V2, V3};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Invariant {
    K1,
    K2,
    K3,
    K4,
    K5,
    K6,
}

/// An invariant that does not hold, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    pub invariant: Invariant,
    pub detail: String,
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.invariant, self.detail)
    }
}

fn fault<T>(invariant: Invariant, detail: impl Into<String>) -> Result<T, Fault> {
    Err(Fault {
        invariant,
        detail: detail.into(),
    })
}

/// Whether the faces of a cell close it: every ring a simple loop of three or more of its vertices, every directed edge
/// used once and matched by its reverse, every vertex used, and Euler characteristic 2. The combinatorial half of K1.
pub fn is_closed(cell: &Cell) -> bool {
    let mut edges: BTreeMap<(u16, u16), ()> = BTreeMap::new();
    let mut used = vec![0usize; cell.verts.len()];
    for (i, f) in cell.faces.iter().enumerate() {
        if f.ring.len() < 3 {
            return false;
        }
        for (a, b) in pairs(&f.ring) {
            // `used` holds the last face that touched each vertex, so a ring that comes back to one is caught.
            match used.get_mut(usize::from(a)) {
                Some(last) if *last <= i => *last = i + 1,
                _ => return false,
            }
            if a == b || edges.insert((a, b), ()).is_some() {
                return false;
            }
        }
    }
    edges.keys().all(|&(a, b)| edges.contains_key(&(b, a)))
        && used.iter().all(|last| *last > 0)
        && cell.verts.len() + cell.faces.len() == edges.len() / 2 + 2
}

/// Whether a ring is convex and counter-clockwise about `n`, to within `T_IN`: it goes round once, and no vertex is further
/// than `T_IN` inside the ring's convex hull. `room(v)` is a larger dent allowed at vertex `v`.
///
/// This is not the literal test of 5.2, "true after moving each edge line outward by `T_IN`". The line of an edge between
/// two lattice points turns by up to a `RES` over the edge's length, so 10 m further on it is off by 100 `RES` for an edge
/// of 10 cm that continues a long one, and a sound face fails. Here distances are measured where the vertices are.
pub(crate) fn is_convex_ring(ring: &[V3], n: V3, room: impl Fn(usize) -> f64) -> bool {
    // A face a few steps across, or a few steps wide, can be turned over by the snapping of its vertices.
    if ring_area(ring, n) <= -T_ON * ring_perimeter(ring) {
        return false;
    }
    // Vertices closer than the tolerance have no order to speak of.
    let mut far: Vec<(usize, V3)> = Vec::with_capacity(ring.len());
    for (i, &v) in ring.iter().enumerate() {
        if far.last().is_none_or(|(_, l)| (v - *l).length() > T_IN) {
            far.push((i, v));
        }
    }
    while let [(_, first), .., (_, last)] = *far.as_slice() {
        if (first - last).length() > T_IN {
            break;
        }
        far.pop();
    }
    if far.len() < 3 {
        return true;
    }
    let mut turned = 0.0;
    for (((_, a), (i, b)), (_, (_, c))) in pairs(&far).zip(pairs(&far).cycle().skip(1)) {
        let (u, v) = (b - a, c - b);
        let left = u.cross(v).dot(n);
        let turn = libm::atan2(left, u.dot(v));
        if u.dot(v) < 0.0 && left.abs() <= T_IN * u.length().max(v.length()) {
            // A tip narrower than the tolerance: which way it turns is below the lattice.
            turned += turn.abs();
            continue;
        }
        turned += turn;
        // Not needed for the result, but this finds nearly every dent at once.
        if left < -T_IN * (c - a).length() && left < -room(i) * (c - a).length() {
            return false;
        }
    }
    (turned - std::f64::consts::TAU).abs() < 1.0 && is_near_hull(ring, n, room)
}

/// Whether every vertex of a ring is within `T_IN`, or its own room, of the convex hull's edge between the corners of the
/// hull before and after it. The nearest edge of the hull would not do: in a narrow ring that is the one opposite.
fn is_near_hull(ring: &[V3], n: V3, room: impl Fn(usize) -> f64) -> bool {
    let (x, y) = plane_axes(n);
    let flat: Vec<V2> = ring.iter().map(|v| V2::new(x.dot(*v), y.dot(*v))).collect();
    let mut order: Vec<(usize, V2)> = flat.iter().copied().enumerate().collect();
    order.sort_by(|(_, p), (_, q)| p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y)));
    // The lower side from left to right, then the upper side back.
    let mut hull: Vec<(usize, V2)> = Vec::with_capacity(ring.len() + 1);
    let mut side = |points: &mut dyn Iterator<Item = &(usize, V2)>| {
        let from = hull.len();
        for (i, p) in points {
            while let [.., (_, a), (_, b)] = hull.get(from..).unwrap_or(&[]) {
                if (*b - *a).cross(*p - *b) > 0.0 {
                    break;
                }
                hull.pop();
            }
            hull.push((*i, *p));
        }
        // Where one side ends the other begins.
        hull.pop();
    };
    side(&mut order.iter());
    side(&mut order.iter().rev());
    // In the order of the ring.
    hull.sort_by_key(|(i, _)| *i);
    let near = pairs(&hull).all(|((i, a), (j, b))| {
        let between = |k: &usize| {
            if i < j {
                i < *k && *k < j
            } else {
                *k > i || *k < j
            }
        };
        flat.iter()
            .enumerate()
            .filter(|(k, _)| between(k))
            .all(|(k, p)| {
                let depth = off_segment(*p, a, b);
                depth <= T_IN || depth <= room(k)
            })
    });
    near
}

/// How far each vertex of a face may be dented inward because a neighbouring face is nearly in the same plane. Where two
/// planes meet at a small angle, a vertex within the tolerance of both can lie anywhere in a wide strip along their line,
/// while the cell stays convex to within `T_VTX`: the strip is `T_VTX` over the sine of the angle.
fn dent_room(cell: &Cell, face: &CellFace, plane: &Plane) -> Vec<f64> {
    let edges = edge_room(cell, face, plane);
    // The vertex at place `i` lies between the edges that start at places `i - 1` and `i`.
    edges
        .iter()
        .zip(edges.iter().cycle().skip(edges.len().saturating_sub(1)))
        .map(|(after, before)| after.max(*before))
        .collect()
}

/// The same for each edge of the face: the width of that strip.
fn edge_room(cell: &Cell, face: &CellFace, plane: &Plane) -> Vec<f64> {
    pairs(&face.ring)
        .map(|(a, b)| {
            cell.sides()
                .find(|(g, _)| pairs(&g.ring).any(|e| e == (b, a)))
                .map_or(0.0, |(_, q)| T_VTX / q.n.cross(plane.n).length())
        })
        .collect()
}

/// The same for a corner of a skin piece of the face: the piece is dented where the face is.
fn piece_room(cell: &Cell, face: &CellFace, plane: &Plane, corner: V3) -> f64 {
    let (x, y) = plane_axes(plane.n);
    let flat = |v: V3| V2::new(x.dot(v), y.dot(v));
    let ring: Vec<V2> = cell.ring(face).map(|v| flat(v.to_v3())).collect();
    pairs(&ring)
        .zip(edge_room(cell, face, plane))
        .filter(|((a, b), _)| off_segment(flat(corner), *a, *b) <= T_IN)
        .fold(0.0, |most, (_, room)| most.max(room))
}

/// **K1.** "Each cell is a closed convex polytope: every vertex within `T_VTX` of each plane it is on and not above any
/// other by more than `T_VTX`; every face ring planar and convex by the tolerant test, counter-clockwise from outside;
/// every edge shared by exactly two faces of the cell; Euler characteristic 2."
///
/// The two distances keep `FP_BOUND` to spare, as every inequality the checker accepts must (5.2 rule 6, 12.2): a cell
/// that is sound here is then sound there.
pub fn k1(cell: &Cell) -> Result<(), Fault> {
    if !is_closed(cell) {
        return fault(Invariant::K1, "the faces do not close the cell");
    }
    let mut planes_used = vec![false; cell.planes.len()];
    for (i, f) in cell.faces.iter().enumerate() {
        match planes_used.get_mut(usize::from(f.plane)) {
            Some(used) if !*used => *used = true,
            _ => return fault(Invariant::K1, format!("face {i} has no plane of its own")),
        }
    }
    if planes_used.contains(&false) {
        return fault(Invariant::K1, "a plane has no face");
    }
    for (i, p) in cell.planes.iter().enumerate() {
        if !is_plane(p) {
            return fault(Invariant::K1, format!("plane {i} has no unit normal"));
        }
        let above = cell.extent(p.n).1 - p.d;
        if above > T_VTX - FP_BOUND {
            return fault(
                Invariant::K1,
                format!("a vertex is {above} m above plane {i}"),
            );
        }
    }
    for (i, (f, p)) in cell.sides().enumerate() {
        let ring: Vec<V3> = cell.ring(f).map(|v| v.to_v3()).collect();
        if let Some(off) = ring
            .iter()
            .map(|v| p.distance(*v))
            .find(|s| s.abs() > T_VTX - FP_BOUND)
        {
            return fault(
                Invariant::K1,
                format!("a vertex of face {i} is {off} m off its plane"),
            );
        }
        // The allowance is dear to work out and hardly ever needed.
        let room = std::cell::OnceCell::new();
        let room = |v: usize| {
            let all = room.get_or_init(|| dent_room(cell, f, p));
            all.get(v).copied().unwrap_or(0.0)
        };
        if !is_convex_ring(&ring, p.n, room) {
            return fault(
                Invariant::K1,
                format!("the ring of face {i} is not convex and counter-clockwise"),
            );
        }
    }
    Ok(())
}

/// The index pairs of the boxes that overlap by more than the contact tolerance, by a sweep along x.
fn overlapping(boxes: &[Aabb]) -> Vec<(usize, usize)> {
    let mut order: Vec<(usize, Aabb)> = boxes
        .iter()
        .map(|b| b.grown(-TOL / 2.0))
        .enumerate()
        .collect();
    order.sort_by(|(i, a), (j, b)| a.min.x.total_cmp(&b.min.x).then(i.cmp(j)));
    let mut out = Vec::new();
    for (k, (i, a)) in order.iter().enumerate() {
        out.extend(
            order
                .iter()
                .skip(k + 1)
                .take_while(|(_, b)| b.min.x <= a.max.x)
                .filter(|(_, b)| a.overlaps(b))
                .map(|(j, _)| (*i.min(j), *i.max(j))),
        );
    }
    out.sort_unstable();
    out
}

fn disjoint(invariant: Invariant, cells: &[&Cell]) -> Result<(), Fault> {
    let boxes: Vec<Aabb> = cells.iter().map(|c| c.aabb()).collect();
    for (i, j) in overlapping(&boxes) {
        if let (Some(a), Some(b)) = (cells.get(i), cells.get(j)) {
            match separate(a, b) {
                Separation::Apart(_) => {}
                other => {
                    return fault(invariant, format!("cells {i} and {j} overlap: {other:?}"));
                }
            }
        }
    }
    Ok(())
}

/// **K2.** "Cells of a body have pairwise disjoint interiors, whichever members they came from."
pub fn k2(cells: &[Cell]) -> Result<(), Fault> {
    disjoint(Invariant::K2, &cells.iter().collect::<Vec<_>>())
}

/// **K3.** "The skin is closed and oriented: every directed edge, as a pair of welded vertex indices, is matched by its
/// reverse an equal number of times." Combinatorial: no coordinate enters it.
pub fn k3(skin: &Skin) -> Result<(), Fault> {
    let mut balance: BTreeMap<(u32, u32), i64> = BTreeMap::new();
    for (i, p) in skin.pieces.iter().enumerate() {
        for (a, b) in pairs(&p.ring) {
            if a.max(b) as usize >= skin.verts.len() || a == b {
                return fault(
                    Invariant::K3,
                    format!("piece {i} has the edge {a} to {b}, which is none"),
                );
            }
            *balance.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
        }
    }
    match balance.iter().find(|(_, n)| **n != 0) {
        Some(((a, b), n)) => fault(
            Invariant::K3,
            format!("the edge {a} to {b} is unbalanced by {n}"),
        ),
        None => Ok(()),
    }
}

/// The part of the convex polygon `a` inside the convex polygon `b`; both lie in planes with normal `n` or `-n`.
///
/// The line of a short edge is turned by the snapping of its ends, and further on may cut `b` itself; so each line is moved
/// outward until all of `b` is behind it.
fn common(a: &[V3], b: &[V3], n: V3) -> Vec<V3> {
    let turn = ring_area(b, n).signum();
    pairs(b).fold(a.to_vec(), |rest, (p, q)| {
        match ((q - p).cross(n) * turn).normalized() {
            Some(out) => {
                let far = b.iter().map(|v| out.dot(*v - p)).fold(0.0, f64::max);
                clip_ring(&rest, |v| out.dot(v - p) - far)
            }
            None => rest,
        }
    })
}

/// **K4.** "The skin is exactly the boundary: on every plane, the skin pieces equal the uncancelled parts of the cell
/// faces to within `T_IN` at their edges, each wound about its outward normal, no two overlapping." The test is the
/// certificate of G4: each piece lies in the face it names, no two pieces overlap, no piece lies against an opposite
/// face, and the pieces of a face have the area of the face less what opposite faces cover, within its perimeter times
/// `T_IN`.
pub fn k4(cells: &[Cell], skin: &Skin) -> Result<(), Fault> {
    struct Side<'a> {
        id: (usize, usize),
        face: &'a CellFace,
        plane: Plane,
        ring: Vec<V3>,
        pieces: Vec<(usize, Vec<V3>)>,
        /// faces with one number are in one plane, looking either way
        group: usize,
    }
    let mut sides: Vec<Side> = Vec::new();
    for (c, cell) in cells.iter().enumerate() {
        for (f, (face, plane)) in cell.sides().enumerate() {
            sides.push(Side {
                id: (c, f),
                face,
                plane: *plane,
                ring: cell.ring(face).map(|v| v.to_v3()).collect(),
                pieces: Vec::new(),
                group: 0,
            });
        }
    }
    // "Two faces are joined when their planes pass the coplanarity test" (5.4), and so are faces that a third joins.
    let mut group: Vec<usize> = (0..sides.len()).collect();
    for (i, a) in sides.iter().enumerate() {
        for (j, b) in sides.iter().enumerate().skip(i + 1) {
            if same_plane(&a.plane, &b.plane) || back_to_back(&a.plane, &b.plane) {
                join(&mut group, i, j);
            }
        }
    }
    for (i, s) in sides.iter_mut().enumerate() {
        s.group = find(&mut group, i);
    }
    let points = |p: &SkinPiece| -> Option<Vec<V3>> {
        p.ring
            .iter()
            .map(|v| Some(skin.verts.get(*v as usize)?.to_v3()))
            .collect()
    };
    for (i, piece) in skin.pieces.iter().enumerate() {
        let source = (piece.source.0 as usize, usize::from(piece.source.1));
        let side = sides.iter_mut().find(|s| s.id == source);
        let (Some(side), Some(ring)) = (side, points(piece)) else {
            return fault(Invariant::K4, format!("piece {i} names no face"));
        };
        if (piece.normal - side.plane.n).length() > PARALLEL {
            return fault(Invariant::K4, format!("piece {i} does not face outward"));
        }
        if ring.iter().any(|v| side.plane.distance(*v).abs() > T_IN) {
            return fault(Invariant::K4, format!("piece {i} is off its face's plane"));
        }
        let room = |k: usize| {
            let cell = cells.get(side.id.0);
            cell.zip(ring.get(k))
                .map_or(0.0, |(c, v)| piece_room(c, side.face, &side.plane, *v))
        };
        if !is_convex_ring(&ring, piece.normal, room) {
            return fault(
                Invariant::K4,
                format!("piece {i} is not convex and counter-clockwise"),
            );
        }
        let inside = ring_area(&common(&ring, &side.ring, side.plane.n), side.plane.n);
        if ring_area(&ring, side.plane.n) - inside > ring_perimeter(&ring) * T_IN {
            return fault(Invariant::K4, format!("piece {i} leaves its face"));
        }
        side.pieces.push((i, ring));
    }

    for (k, s) in sides.iter().enumerate() {
        let n = s.plane.n;
        let allowance = ring_perimeter(&s.ring) * T_IN;
        let mut open = ring_area(&s.ring, n);
        for (m, t) in sides.iter().enumerate().filter(|(m, _)| *m != k) {
            let same = t.group == s.group && t.plane.n.dot(n) > 0.0;
            let opposite = t.group == s.group && t.plane.n.dot(n) < 0.0;
            if opposite {
                open -= ring_area(&common(&s.ring, &t.ring, n), n);
            }
            for (i, a) in s.pieces.iter().filter(|_| same && m > k || opposite) {
                let against: Vec<&[V3]> = if opposite {
                    vec![&t.ring]
                } else {
                    t.pieces.iter().map(|(_, r)| r.as_slice()).collect()
                };
                for b in against {
                    if ring_area(&common(a, b, n), n) > ring_perimeter(a) * T_IN {
                        return fault(
                            Invariant::K4,
                            format!("piece {i} overlaps another on its plane"),
                        );
                    }
                }
            }
        }
        let mut shown = 0.0;
        for (j, (i, a)) in s.pieces.iter().enumerate() {
            shown += ring_area(a, n);
            for (_, b) in s.pieces.iter().skip(j + 1) {
                if ring_area(&common(a, b, n), n) > ring_perimeter(a) * T_IN {
                    return fault(
                        Invariant::K4,
                        format!("piece {i} overlaps another of its face"),
                    );
                }
            }
        }
        if (shown - open).abs() > allowance {
            return fault(
                Invariant::K4,
                format!(
                    "face {:?} (feature {}) shows {shown} m² and should show {open} m²",
                    s.id, s.face.origin.feature
                ),
            );
        }
    }
    Ok(())
}

/// **K5.** "No final cell is thinner than `MIN_FEATURE`; no coordinate exceeds `WORLD_MAX`."
pub fn k5(cells: &[Cell]) -> Result<(), Fault> {
    for (i, c) in cells.iter().enumerate() {
        if c.is_sliver() {
            return fault(Invariant::K5, format!("cell {i} is {} m wide", c.width()));
        }
        if !c.verts.iter().all(|v| v.in_world()) {
            return fault(Invariant::K5, format!("cell {i} leaves the world"));
        }
    }
    Ok(())
}

/// **K6** for one shell cell: its children "lie inside it, are pairwise disjoint, and their volumes sum to its volume".
/// Inside is to within `T_VTX`, and the volumes agree within the shell cell's surface area times `T_VTX` (12.3, G5).
pub fn is_tiled(shell: &Cell, children: &[&Cell]) -> Result<(), Fault> {
    for (i, c) in children.iter().enumerate() {
        for (j, p) in shell.planes.iter().enumerate() {
            let above = c.extent(p.n).1 - p.d;
            if above > T_VTX - FP_BOUND {
                return fault(
                    Invariant::K6,
                    format!("child {i} is {above} m outside plane {j} of its shell cell"),
                );
            }
        }
    }
    disjoint(Invariant::K6, children)?;
    let (whole, sum) = (
        shell.volume(),
        children.iter().map(|c| c.volume()).sum::<f64>(),
    );
    if (whole - sum).abs() > shell.surface_area() * T_VTX {
        return fault(
            Invariant::K6,
            format!("the shell cell has {whole} m³ and its children {sum} m³"),
        );
    }
    Ok(())
}

/// **K6.** "Nothing is lost: every shell cell is tiled by its children": the final, removed and dropped cells that name it
/// as `parent`, given together.
pub fn k6(shell: &[Cell], children: &[Cell]) -> Result<(), Fault> {
    if let Some(c) = children.iter().find(|c| c.parent as usize >= shell.len()) {
        return fault(
            Invariant::K6,
            format!("a cell names shell cell {}, which is none", c.parent),
        );
    }
    for (i, s) in shell.iter().enumerate() {
        let own: Vec<&Cell> = children.iter().filter(|c| c.parent as usize == i).collect();
        is_tiled(s, &own).map_err(|f| Fault {
            detail: format!("shell cell {i}: {}", f.detail),
            ..f
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::tol::{MIN_FEATURE, RES};

    fn ring(at: &[(f64, f64)]) -> Vec<V3> {
        at.iter().map(|(x, y)| V3::new(*x, *y, 0.0)).collect()
    }

    fn convex(at: &[(f64, f64)]) -> bool {
        is_convex_ring(&ring(at), V3::Z, |_| 0.0)
    }

    #[test]
    fn a_ring_may_be_dented_by_t_in_and_no_more() {
        let dented = |d: f64| convex(&[(0.0, 0.0), (1.0, d), (2.0, 0.0), (2.0, 1.0), (0.0, 1.0)]);
        assert!(dented(0.0) && dented(-0.1) && dented(0.99 * T_IN));
        assert!(!dented(1.01 * T_IN));
        assert!(
            !convex(&[(0.0, 0.0), (0.0, 1.0), (1.0, 1.0), (1.0, 0.0)]),
            "clockwise"
        );
        // Twice round.
        let twice = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].repeat(2);
        assert!(!convex(&twice));
    }

    /// Each vertex is hardly inside the line between its neighbours, which are near, but the two together are.
    #[test]
    fn a_dent_of_several_short_edges_is_a_dent() {
        let short = MIN_FEATURE / 2.0;
        let r = [
            (0.0, 0.0),
            (1.0 - short, short),
            (1.0, short),
            (1.0 + short, short),
            (2.0, 0.0),
            (1.0, 5.0),
        ];
        assert!(!convex(&r));
        // In a ring so narrow that the vertex is near the other side.
        let x = 8.0 * RES;
        assert!(!convex(&[
            (0.0, 0.0),
            (x, 0.0),
            (x, 1.0),
            (0.0, 1.0),
            (0.0, 0.2 + short),
            (0.0, 0.2),
            (-0.2, 0.0)
        ]));
        let shallow = r.map(|(x, y)| (x, if y == short { 20.0 * RES } else { y }));
        assert!(convex(&shallow));
    }

    /// The line of an edge of 40 steps that the lattice turned by one step in 40.
    #[test]
    fn the_common_part_does_not_follow_the_line_of_a_short_edge() {
        let e = 40.0 * RES;
        let b = ring(&[
            (0.0, 0.0),
            (1.0, 0.0),
            (1.0 - RES, e),
            (1.0, 1.0),
            (0.0, 1.0),
        ]);
        let a = ring(&[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]);
        let both = ring_area(&common(&a, &b, V3::Z), V3::Z);
        assert!((both - 1.0).abs() < 4.0 * T_IN, "{both}");
        let half = ring(&[(0.5, -1.0), (3.0, -1.0), (3.0, 2.0), (0.5, 2.0)]);
        let both = ring_area(&common(&half, &b, V3::Z), V3::Z);
        assert!((both - 0.5).abs() < 4.0 * T_IN, "{both}");
    }
}
