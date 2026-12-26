//! Work package: foundation. Implements the plane split of 5.3, "the only 3D boolean primitive", and the one function that
//! makes a vertex (5.2 rule 2).

use std::collections::BTreeMap;

use crate::kernel::poly::{pairs, ring_area, ring_perimeter};
use crate::kernel::tol::{DAMPING, DET_MIN, MEET_DRIFT, SPLIT_WIDTHS, T_ON, UNIT};
use crate::kernel::{check, Cell, CellFace, FaceOrigin};
use crate::num::{P3i, Plane, V3};

/// Whether a plane is one: finite, with a unit normal.
pub(crate) fn is_plane(p: &Plane) -> bool {
    p.d.is_finite() && (p.n.length() - 1.0).abs() <= UNIT
}

/// The plane as an unoriented set of points: of its two spellings, the one whose first non-zero coefficient is positive,
/// without negative zeros. The two children of a split hold the cut plane with opposite normals and must still make the
/// same vertices from it.
fn unoriented(p: &Plane) -> Plane {
    let lead = [p.n.x, p.n.y, p.n.z]
        .into_iter()
        .find(|c| *c != 0.0)
        .unwrap_or(1.0);
    let q = if lead < 0.0 { p.flipped() } else { *p };
    Plane {
        n: V3::new(q.n.x + 0.0, q.n.y + 0.0, q.n.z + 0.0),
        d: q.d + 0.0,
    }
}

fn bits(p: &Plane) -> [u64; 4] {
    [p.n.x, p.n.y, p.n.z, p.d].map(f64::to_bits)
}

/// The lattice point of three planes "taken in a canonical order (sorted by the bit patterns of their coefficients), so
/// every cell that makes a vertex from the same three planes gets the same lattice point". A plane and its flip count as
/// the same plane. None when the planes do not meet in one point of the world. Section 5.2 rule 2.
pub fn meet(p: &Plane, q: &Plane, r: &Plane) -> Option<P3i> {
    let mut of = [unoriented(p), unoriented(q), unoriented(r)];
    of.sort_by_key(bits);
    let [a, b, c] = of;
    let (bc, ca, ab) = (b.n.cross(c.n), c.n.cross(a.n), a.n.cross(b.n));
    let det = a.n.dot(bc);
    // A NaN fails both tests, and so is no point either.
    let at = (bc * a.d + ca * b.d + ab * c.d) / det;
    if det.abs() >= DET_MIN && at.length().is_finite() {
        let at = P3i::snap(at);
        at.in_world().then_some(at)
    } else {
        None
    }
}

/// `q` moved the least distance that brings it near all three planes, without following the directions in which they are
/// nearly dependent: the damped least-squares step. It is what `meet` is where that is well conditioned.
fn settle(q: V3, planes: [&Plane; 3]) -> V3 {
    let mut m = [
        V3::new(DAMPING, 0.0, 0.0),
        V3::new(0.0, DAMPING, 0.0),
        V3::new(0.0, 0.0, DAMPING),
    ];
    let mut rhs = V3::ZERO;
    for p in planes {
        m[0] += p.n * p.n.x;
        m[1] += p.n * p.n.y;
        m[2] += p.n * p.n.z;
        rhs -= p.n * p.distance(q);
    }
    // The matrix is symmetric and at least `DAMPING` times the identity, so the determinant is positive.
    let (c0, c1, c2) = (m[1].cross(m[2]), m[2].cross(m[0]), m[0].cross(m[1]));
    q + V3::new(c0.dot(rhs), c1.dot(rhs), c2.dot(rhs)) / m[0].dot(c0)
}

/// Where a cut crosses an edge.
struct Crossing {
    /// the lattice point of the three planes, where they meet on the edge
    meet: Option<P3i>,
    /// the point nearest the crossing interpolated between the stored ends that is near all three planes
    near: P3i,
}

impl Crossing {
    /// Whether the planes meet so far along the edge from the interpolated crossing that the rings about it may have
    /// become dented.
    fn is_far(&self) -> bool {
        self.meet
            .is_some_and(|p| (p.to_v3() - self.near.to_v3()).length() > MEET_DRIFT)
    }
}

/// Where the edge from `a` to `b`, between the faces on `f` and `g`, crosses `plane`; `sa` and `sb` are the signed
/// distances of its ends, one clearly above and one clearly below.
///
/// The three planes alone decide, wherever they meet on the edge: at a point between its ends and beside it by no more than
/// its ends may be off the line of `f` and `g`. How far along the edge that is from the crossing interpolated between the
/// stored ends says nothing about it: where the plane meets the edge at a small angle, the interpolated crossing is off by
/// the ends' own error over the sine of the angle. Only where `f` and `g` are nearly parallel, so that their line can run
/// far from the edge, does the point depend on the edge as stored.
fn crossing(a: (P3i, f64), b: (P3i, f64), f: &Plane, g: &Plane, plane: &Plane) -> Crossing {
    // The same edge seen from its other face, or in the other child, must give the same point.
    let ((a, sa), (b, sb)) = if a.0 <= b.0 { (a, b) } else { (b, a) };
    let (a, b) = (a.to_v3(), b.to_v3());
    let q = a + (b - a) * (sa / (sa - sb));
    let along = b - a;
    let on_edge = |p: &P3i| {
        let v = p.to_v3() - a;
        let t = v.dot(along) / along.dot(along);
        t > 0.0 && t < 1.0 && (v - along * t).length() <= MEET_DRIFT
    };
    let is_near = |p: &P3i| (p.to_v3() - q).length() <= MEET_DRIFT;
    let meet = meet(f, g, plane).filter(on_edge);
    let near = meet
        .filter(is_near)
        .or_else(|| {
            let settled = P3i::snap(settle(q, [f, g, plane]));
            Some(settled).filter(|p| on_edge(p) && is_near(p))
        })
        .unwrap_or_else(|| P3i::snap(q));
    Crossing { meet, near }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Below,
    On,
    Above,
}

/// What one side of a cut leaves.
enum Child {
    Cell(Cell),
    /// thinner than the lattice can say: no volume
    Nothing,
    /// not a closed polytope at this classification width
    Broken,
}

/// Drops repeats and spikes (`a b a`) until none is left. Both leave the directed edges of the ring balanced.
pub(crate) fn reduce(ring: impl IntoIterator<Item = usize>) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    for v in ring {
        push_reduced(&mut out, v);
    }
    // The same across the seam.
    while let [first, second, .., before, last] = *out.as_slice() {
        if first == last || before == first {
            out.pop();
        } else if last == second {
            out.remove(0);
        } else {
            break;
        }
    }
    if out.len() < 3 {
        out.clear();
    }
    out
}

fn push_reduced(out: &mut Vec<usize>, v: usize) {
    match *out.as_slice() {
        [.., last] if last == v => {}
        [.., before, _] if before == v => {
            out.pop();
        }
        _ => out.push(v),
    }
}

/// The directed edges left over when every edge is cancelled against its reverse, or None when an edge is used twice.
fn open_edges(faces: &[(usize, Vec<usize>)]) -> Option<BTreeMap<usize, usize>> {
    let mut all: BTreeMap<(usize, usize), ()> = BTreeMap::new();
    for (_, ring) in faces {
        for e in pairs(ring) {
            if all.insert(e, ()).is_some() {
                return None;
            }
        }
    }
    let mut open = BTreeMap::new();
    for &(a, b) in all.keys() {
        if !all.contains_key(&(b, a)) && open.insert(b, a).is_some() {
            return None;
        }
    }
    Some(open)
}

/// The one loop that `next` runs through, or None when it is not one loop.
fn single_loop(next: &BTreeMap<usize, usize>) -> Option<Vec<usize>> {
    let start = *next.keys().next()?;
    let mut ring = vec![start];
    let mut at = *next.get(&start)?;
    while at != start {
        if ring.len() >= next.len() {
            return None;
        }
        ring.push(at);
        at = *next.get(&at)?;
    }
    (ring.len() == next.len()).then_some(ring)
}

/// Removes the vertices that only two faces use: points along an edge, not corners.
fn drop_flat_vertices(faces: &mut Vec<(usize, Vec<usize>)>) {
    loop {
        let mut uses: BTreeMap<usize, usize> = BTreeMap::new();
        for v in faces.iter().flat_map(|(_, r)| r) {
            *uses.entry(*v).or_default() += 1;
        }
        let before = faces.len();
        let mut changed = false;
        for (_, ring) in faces.iter_mut() {
            let len = ring.len();
            ring.retain(|v| uses.get(v).is_some_and(|n| *n > 2));
            changed |= ring.len() != len;
        }
        faces.retain(|(_, r)| r.len() >= 3);
        if !changed && faces.len() == before {
            return;
        }
    }
}

/// A cut in progress: the cell, the plane, and the vertices of both children.
struct Cut<'a> {
    cell: &'a Cell,
    plane: Plane,
    origin: &'a FaceOrigin,
    sides: Vec<Side>,
    /// the cell's vertices, then the crossings
    verts: Vec<P3i>,
    /// the first vertex at the same lattice point
    same: Vec<usize>,
    /// the crossing on the edge between two vertices, the smaller index first
    cross: BTreeMap<(u16, u16), usize>,
}

impl Cut<'_> {
    fn side(&self, v: u16) -> Option<Side> {
        self.sides.get(usize::from(v)).copied()
    }

    /// The part of the cell on one side, closed by a face on the cut plane. None for a malformed cell.
    ///
    /// Two things that are a few lattice steps across can stand in the way of a closed polytope. A face with every vertex
    /// on the plane is replaced by the cap, but where the cut runs through it one child needs it. And crossings that
    /// snap to one lattice point are one vertex, unless joining them would pinch the cell. Each is tried both ways.
    fn child(&self, keep: Side) -> Option<Child> {
        for (join, flat) in [(true, false), (true, true), (false, false), (false, true)] {
            match self.child_with(keep, join, flat)? {
                Child::Broken => {}
                found => return Some(found),
            }
        }
        Some(Child::Broken)
    }

    fn child_with(&self, keep: Side, join: bool, flat: bool) -> Option<Child> {
        let vertex = |v: usize| {
            if join {
                self.same.get(v).copied()
            } else {
                Some(v)
            }
        };
        let cap = self.cell.faces.len();
        let mut faces: Vec<(usize, Vec<usize>)> = Vec::with_capacity(cap + 1);
        for (i, face) in self.cell.faces.iter().enumerate() {
            let mut ring = Vec::with_capacity(face.ring.len() + 1);
            let mut reaches = false;
            let mut on = flat;
            for (a, b) in pairs(&face.ring) {
                let (sa, sb) = (self.side(a)?, self.side(b)?);
                reaches |= sa == keep;
                on &= sa == Side::On;
                if sa == keep || sa == Side::On {
                    ring.push(vertex(usize::from(a))?);
                }
                if sa != sb && sa != Side::On && sb != Side::On {
                    ring.push(vertex(*self.cross.get(&(a.min(b), a.max(b)))?)?);
                }
            }
            // A face with nothing strictly on this side lies along the cut and is replaced by the cap.
            let ring = if reaches || on {
                reduce(ring)
            } else {
                Vec::new()
            };
            if !ring.is_empty() {
                faces.push((i, ring));
            }
        }
        let Some(open) = open_edges(&faces) else {
            return Some(Child::Broken);
        };
        if !open.is_empty() {
            match single_loop(&open) {
                Some(ring) => faces.push((cap, ring)),
                None => return Some(Child::Broken),
            }
        }
        drop_flat_vertices(&mut faces);
        if faces.len() < 4 {
            return Some(Child::Nothing);
        }
        let Some(cell) = self.build(&faces, keep) else {
            return Some(Child::Broken);
        };
        if !check::is_closed(&cell) {
            return Some(Child::Broken);
        }
        Some(if cell.volume6() > 0 {
            Child::Cell(cell)
        } else {
            Child::Nothing
        })
    }

    /// The cell of these rings, with its vertices and planes renumbered in order.
    fn build(&self, faces: &[(usize, Vec<usize>)], keep: Side) -> Option<Cell> {
        let mut number: BTreeMap<usize, u16> =
            faces.iter().flat_map(|(_, r)| r).map(|v| (*v, 0)).collect();
        let mut verts = Vec::with_capacity(number.len());
        for (v, n) in number.iter_mut() {
            *n = u16::try_from(verts.len()).ok()?;
            verts.push(*self.verts.get(*v)?);
        }
        let mut planes = Vec::with_capacity(faces.len());
        let mut out = Vec::with_capacity(faces.len());
        for (i, ring) in faces {
            let (plane, origin) = match self.cell.faces.get(*i) {
                Some(f) => (*self.cell.planes.get(usize::from(f.plane))?, &f.origin),
                None if keep == Side::Below => (self.plane, self.origin),
                None => (self.plane.flipped(), self.origin),
            };
            out.push(CellFace {
                plane: u16::try_from(planes.len()).ok()?,
                ring: ring
                    .iter()
                    .map(|v| number.get(v).copied())
                    .collect::<Option<_>>()?,
                origin: origin.clone(),
            });
            planes.push(plane);
        }
        Some(Cell {
            planes,
            verts,
            faces: out,
            tag: self.cell.tag.clone(),
            parent: self.cell.parent,
        })
    }
}

impl Cell {
    /// "Returns the parts below and above. If every vertex is on or below, returns the cell unchanged as below (no new
    /// geometry)." The children share the cut plane with opposite normals and inherit `parent`. A child for which
    /// `is_sliver` holds is returned all the same, and the caller applies the sliver rule. Section 5.3.
    ///
    /// A plane without a unit normal cuts nothing.
    pub fn split(&self, plane: &Plane) -> (Option<Cell>, Option<Cell>) {
        self.split_with(plane, &FaceOrigin::CUT)
    }

    /// `split`, with the origin the two new faces get: a hole cut by a round shape has smooth sides.
    pub fn split_with(&self, plane: &Plane, origin: &FaceOrigin) -> (Option<Cell>, Option<Cell>) {
        if !is_plane(plane) {
            return (Some(self.clone()), None);
        }
        let at: Vec<f64> = self
            .verts
            .iter()
            .map(|v| plane.distance(v.to_v3()))
            .collect();
        for width in SPLIT_WIDTHS {
            if let Some((below, above)) = self.split_within(plane, origin, &at, width) {
                debug_assert_eq!(below.as_ref().map_or(Ok(()), check::k1), Ok(()));
                debug_assert_eq!(above.as_ref().map_or(Ok(()), check::k1), Ok(()));
                return (below, above);
            }
        }
        // No width gives two polytopes, which no input is known to do: leave the cell whole, on the side it is mostly on.
        let (lo, hi) = at
            .iter()
            .fold((0.0f64, 0.0f64), |(l, h), s| (l.min(*s), h.max(*s)));
        if hi <= -lo {
            (Some(self.clone()), None)
        } else {
            (None, Some(self.clone()))
        }
    }

    /// The split with vertices within `width` of the plane taken to be on it, or None when a child is not a
    /// polytope or not sound.
    ///
    /// Where a cut grazes an edge that other cuts have grazed, the point of the three planes can lie so far along the edge
    /// that the faces about it are dented. The cell must be sound before all else, so the crossings are then taken near
    /// the stored edge, and where that is dented too, the next width is tried.
    fn split_within(
        &self,
        plane: &Plane,
        origin: &FaceOrigin,
        at: &[f64],
        width: f64,
    ) -> Option<(Option<Cell>, Option<Cell>)> {
        self.split_by(plane, origin, at, width, false)
            .or_else(|| self.split_by(plane, origin, at, width, true))
    }

    /// The split with each new vertex at the point of its three planes where they meet on the edge, or, with `near`, near
    /// the crossing interpolated between the stored ends.
    fn split_by(
        &self,
        plane: &Plane,
        origin: &FaceOrigin,
        at: &[f64],
        width: f64,
        near: bool,
    ) -> Option<(Option<Cell>, Option<Cell>)> {
        let sides: Vec<Side> = at
            .iter()
            .map(|s| match *s {
                s if s > width => Side::Above,
                s if s < -width => Side::Below,
                _ => Side::On,
            })
            .collect();
        if !sides.contains(&Side::Above) {
            return Some((Some(self.clone()), None));
        }
        if !sides.contains(&Side::Below) {
            return Some((None, Some(self.clone())));
        }

        let mut face_of: BTreeMap<(u16, u16), &Plane> = BTreeMap::new();
        for f in &self.faces {
            let plane = self.planes.get(usize::from(f.plane))?;
            face_of.extend(pairs(&f.ring).map(|e| (e, plane)));
        }
        let mut verts = self.verts.clone();
        let mut cross = BTreeMap::new();
        // Nothing but a crossing far along its edge is known to dent a ring, so only then is it worth looking.
        let mut doubtful = near;
        for (&(a, b), f) in face_of.range(..).filter(|((a, b), _)| a < b) {
            let (i, j) = (usize::from(a), usize::from(b));
            let (sa, sb) = (*sides.get(i)?, *sides.get(j)?);
            if sa == sb || sa == Side::On || sb == Side::On {
                continue;
            }
            let g = face_of.get(&(b, a))?;
            let (a_at, b_at) = (
                (*self.verts.get(i)?, *at.get(i)?),
                (*self.verts.get(j)?, *at.get(j)?),
            );
            cross.insert((a, b), verts.len());
            let c = crossing(a_at, b_at, f, g, plane);
            doubtful |= c.is_far();
            verts.push(c.meet.filter(|_| !near).unwrap_or(c.near));
        }
        let mut first: BTreeMap<P3i, usize> = BTreeMap::new();
        let same = verts
            .iter()
            .enumerate()
            .map(|(i, v)| *first.entry(*v).or_insert(i))
            .collect();

        let cut = Cut {
            cell: self,
            plane: *plane,
            origin,
            sides,
            verts,
            same,
            cross,
        };
        let part = |keep| match cut.child(keep)? {
            Child::Cell(c) => Some(Some(c)),
            Child::Nothing => Some(None),
            Child::Broken => None,
        };
        let (below, above) = (part(Side::Below)?, part(Side::Above)?);
        // Two crossings a step or two apart on edges that a cut meets at a small angle may come to lie the wrong way round,
        // and the face between them is turned over. That is seen at once, on the face the cut made: the last.
        let turned_over = |c: &Cell| {
            let ring = |f| c.ring(f).map(|v| v.to_v3()).collect::<Vec<V3>>();
            c.sides().last().is_some_and(|(f, p)| {
                let ring = ring(f);
                ring_area(&ring, p.n) <= -T_ON * ring_perimeter(&ring)
            })
        };
        doubtful |= [&below, &above].into_iter().flatten().any(turned_over);
        // K1 lets a ring be dented next to a face that is nearly in its plane, by far more than a cut can cope with that
        // later runs through the dent. No crossing is moved along its edge at that price.
        let level = |c: &Cell| {
            c.sides().all(|(f, p)| {
                let ring: Vec<V3> = c.ring(f).map(|v| v.to_v3()).collect();
                check::is_convex_ring(&ring, p.n, |_| 0.0)
            })
        };
        let sound = || {
            let mut children = [&below, &above].into_iter().flatten();
            children.all(|c| check::k1(c).is_ok() && (near || level(c)))
        };
        (!doubtful || sound()).then_some((below, above))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::tol::{RES, T_VTX};
    use proptest::prelude::*;

    fn plane(n: (f64, f64, f64), d: f64) -> Plane {
        Plane {
            n: V3::new(n.0, n.1, n.2).normalized().unwrap(),
            d,
        }
    }

    #[test]
    fn meet_is_one_point_whatever_the_order_and_the_sides() {
        let (p, q, r) = (
            plane((1.0, 0.3, 0.1), 2.0),
            plane((-0.2, 1.0, 0.4), 1.0),
            plane((0.1, -0.6, 1.0), 3.0),
        );
        let at = meet(&p, &q, &r).unwrap();
        for of in [[p, r, q], [q, p, r], [q, r, p], [r, p, q], [r, q, p]] {
            assert_eq!(meet(&of[0], &of[1], &of[2]), Some(at));
        }
        for i in 0..8 {
            let f = |p: Plane, bit: i32| if i & bit != 0 { p.flipped() } else { p };
            assert_eq!(meet(&f(p, 1), &f(q, 2), &f(r, 4)), Some(at));
        }
        for s in [p, q, r] {
            assert!(s.distance(at.to_v3()).abs() <= 0.87 * RES);
        }
    }

    #[test]
    fn meet_of_planes_without_a_common_point_is_none() {
        let (x, y) = (plane((1.0, 0.0, 0.0), 1.0), plane((0.0, 1.0, 0.0), 1.0));
        assert_eq!(meet(&x, &x, &y), None);
        assert_eq!(meet(&x, &y, &plane((1.0, 1.0, 0.0), 7.0)), None);
        assert_eq!(meet(&x, &y, &plane((0.0, 0.0, 1.0), f64::NAN)), None);
        // Nearly parallel, so the point is far outside the world.
        assert_eq!(meet(&x, &y, &plane((1.0, 0.0, 2.0e-5), 2.0)), None);
        assert_eq!(
            meet(&x, &y, &plane((0.0, 0.0, 1.0), 1.0)),
            Some(P3i::snap(V3::new(1.0, 1.0, 1.0)))
        );
    }

    #[test]
    fn settling_equals_meeting_where_the_planes_are_square_and_stays_near_where_they_are_not() {
        let (x, y, z) = (
            plane((1.0, 0.0, 0.0), 1.0),
            plane((0.0, 1.0, 0.0), 2.0),
            plane((0.0, 0.0, 1.0), 3.0),
        );
        let off = V3::new(2.0, -3.0, 1.0) * RES;
        let at = settle(V3::new(1.0, 2.0, 3.0) + off, [&x, &y, &z]);
        assert!((at - V3::new(1.0, 2.0, 3.0)).length() < 0.05 * RES);
        // Two planes a hundred-thousandth apart in direction, meeting 0.3 m away.
        let tilted = plane((1.0, 1.0e-5, 0.0), 1.0 + 3.0 * RES + 2.0e-5);
        let from = V3::new(1.0, 2.0, 3.0);
        let at = settle(from, [&x, &tilted, &z]);
        assert!((at - from).length() < T_ON);
        assert!(x.distance(at).abs() < 2.0 * RES && tilted.distance(at).abs() < 2.0 * RES);
    }

    #[test]
    fn rings_are_reduced() {
        for (from, to) in [
            (vec![1, 1, 2, 3, 3, 1], vec![1, 2, 3]),
            (vec![1, 2, 3, 2, 4], vec![1, 2, 4]),
            (vec![2, 1, 3, 4, 1], vec![1, 3, 4]),
            (vec![1, 2, 1, 2], vec![]),
            (vec![5], vec![]),
            (vec![], vec![]),
        ] {
            assert_eq!(reduce(from.clone()), to, "{from:?}");
        }
    }

    /// A cell cut from a box by planes that graze what is already there: near its vertices and nearly along its faces.
    fn grazing() -> impl Strategy<Value = Vec<Graze>> {
        let offset = prop_oneof![(-8.0..8.0).prop_map(|k: f64| k * RES), -0.2..0.2, Just(0.0)];
        let tilt = prop_oneof![Just(0.0), -8.0..0.0f64];
        proptest::collection::vec(
            (
                0..64usize,
                0..64usize,
                tilt,
                [-1.0..1.0f64, -1.0..1.0, -1.0..1.0],
                offset,
            ),
            1..24,
        )
    }

    type Graze = (usize, usize, f64, [f64; 3], f64);

    /// Whatever the plane, some width gives two polytopes that satisfy K1 and tile the cell, and no vertex is further than
    /// that width and one step from a plane it lies on.
    fn cut_all(cuts: &[Graze]) -> Result<(), TestCaseError> {
        let mut cell = Cell::from_planes(&[
            plane((1.0, 0.2, 0.1), 1.0),
            plane((-1.0, -0.2, -0.1), 1.0),
            plane((-0.2, 1.0, 0.3), 1.0),
            plane((0.2, -1.0, -0.3), 1.0),
            plane((0.1, -0.3, 1.0), 1.0),
            plane((-0.1, 0.3, -1.0), 1.0),
        ])
        .unwrap();
        let mut worst = T_ON;
        for (v, f, tilt, dir, off) in cuts.iter().copied() {
            let at = cell.verts[v % cell.verts.len()].to_v3();
            let face = cell.planes[f % cell.planes.len()].n;
            let k = if tilt == 0.0 { 0.0 } else { 10f64.powf(tilt) };
            let n = (face + V3::new(dir[0], dir[1], dir[2]) * k)
                .normalized()
                .unwrap();
            let p = Plane {
                n,
                d: n.dot(at) + off,
            };
            let s: Vec<f64> = cell.verts.iter().map(|v| p.distance(v.to_v3())).collect();
            let found = SPLIT_WIDTHS
                .iter()
                .find_map(|w| Some((*w, cell.split_within(&p, &FaceOrigin::CUT, &s, *w)?)));
            prop_assert!(found.is_some(), "no width gave two polytopes");
            let (width, (below, above)) = found.unwrap();
            worst = worst.max(width);
            let mut volume = 0.0;
            for c in below.iter().chain(&above) {
                prop_assert_eq!(check::k1(c), Ok(()));
                volume += c.volume();
                for (f, p) in c.sides() {
                    for v in c.ring(f) {
                        let off = p.distance(v.to_v3()).abs();
                        prop_assert!(off <= worst + RES, "{} RES off", off / RES);
                    }
                }
            }
            prop_assert!((volume - cell.volume()).abs() <= cell.surface_area() * T_VTX);
            let bigger = |a: &Option<Cell>, b: &Option<Cell>| {
                a.as_ref().map_or(0.0, Cell::volume) >= b.as_ref().map_or(0.0, Cell::volume)
            };
            cell = if bigger(&below, &above) { below } else { above }.unwrap();
        }
        Ok(())
    }

    /// Cuts that graze the same tip again and again. With the point of the three planes taken wherever it is on the edge,
    /// the first left a dented ring, and the second a ring dented within K1's allowance beside a face nearly in the same
    /// plane, which the next cut entered twice, so that no width gave two polytopes.
    #[test]
    fn a_tip_grazed_again_and_again_stays_sound() {
        cut_all(&[
            (
                3,
                5,
                -2.681592503833586,
                [-0.6843251209092541, 0.1895144362283962, 0.6277998933953852],
                0.0,
            ),
            (
                10,
                53,
                -0.7809708308516711,
                [-0.132801854288705, -0.5048514454016922, -0.6482667043394569],
                -4.216088398974119e-6,
            ),
            (
                10,
                18,
                -4.363949617042704,
                [0.5124706585433008, -0.2818201178873284, -0.7999676777407785],
                0.0,
            ),
            (
                24,
                26,
                -2.845774040200533,
                [
                    -0.6558385881293944,
                    -0.30013367747448344,
                    -0.9128225522459255,
                ],
                7.2549523639823466e-6,
            ),
            (21, 13, 0.0, [0.0, 0.0, 0.0], -0.0007600139196553647),
            (46, 41, 0.0, [0.0, 0.0, 0.0], 0.19483158698156167),
            (36, 9, 0.0, [0.0, 0.0, 0.0], 4.224303435964942e-6),
            (50, 50, 0.0, [0.0, 0.0, 0.0], 0.0),
            (0, 52, 0.0, [0.0, 0.0, 0.0], -2.7735876122040197e-6),
        ])
        .unwrap();
        cut_all(&[
            (
                6,
                30,
                -5.193963630679056,
                [0.0, 0.9168732098180976, -0.2418296822148547],
                1.583872417944748e-6,
            ),
            (41, 6, 0.0, [0.0, 0.0, 0.0], 5.61378065484124e-6),
            (
                13,
                49,
                -5.164346864045632,
                [0.0, -0.6359954141274538, 0.7007946508714294],
                -2.100580561334086e-6,
            ),
            (
                10,
                0,
                -1.8627701222775321,
                [0.0, 0.8130826072272452, 0.3143417404640837],
                3.561980234821789e-6,
            ),
            (53, 10, 0.0, [0.0, 0.0, 0.0], 0.0),
        ])
        .unwrap();
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            failure_persistence: None,
            ..ProptestConfig::with_cases(1000)
        })]

        /// Of 7.2 million such cuts, 123 needed the second width, 2 the third and 2 the fourth, and none failed.
        #[test]
        fn grazing_cuts_give_polytopes(cuts in grazing()) {
            cut_all(&cuts)?;
        }
    }
}
