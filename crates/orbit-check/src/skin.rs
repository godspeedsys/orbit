//! Work package: Verification. Implements G3 and G4: the skin is closed, and is exactly the boundary (12.3).
//!
//! The checker does not rebuild the skin piece by piece, which would be a second kernel. It rebuilds what the skin must
//! amount to: for every face of every final cell, the area no opposite face covers. The pieces the bundle states must lie
//! in their faces, overlap nothing, and add up to exactly that.

use std::collections::BTreeMap;

use orbit_base::bundle::{BodyRow, CellRow, SkinRow};
use orbit_base::num::{Plane, FP_BOUND, T_IN, T_ON, V2, V3};

use crate::cells::{mm, strips, Cell3};
use crate::clip::{around, is_reversed, ring_is_convex_but, to_segment, Convex};
use crate::planes::{same_direction, within, Basis};
use crate::sweep::Box3;

/// G3: every directed edge, as a pair of welded vertex indices, occurs as often as its reverse.
pub fn closed(body: &BodyRow) -> Result<(), String> {
    let mut edges: BTreeMap<(u32, u32), i64> = BTreeMap::new();
    for (i, piece) in body.skin.iter().enumerate() {
        for (a, b) in around(&piece.ring) {
            if a == b {
                return Err(format!("skin piece {i} repeats vertex {a}"));
            }
            *edges.entry((a, b)).or_default() += 1;
        }
    }
    for ((a, b), n) in &edges {
        let back = edges.get(&(*b, *a)).copied().unwrap_or(0);
        if *n != back {
            return Err(format!(
                "skin edge {a}-{b} is run {n} times one way and {back} times the other"
            ));
        }
    }
    Ok(())
}

struct Face {
    cell: usize,
    face: usize,
    plane: Plane,
    points: Vec<V3>,
    /// per edge of the ring: its ends in the face's basis, and how far a corner on it may be dented
    strips: Vec<(V2, V2, f64)>,
    bounds: Box3,
    basis: Basis,
    shape: Convex,
}

fn bounds_of(points: &[V3]) -> Box3 {
    let mut lo = [i64::MAX; 3];
    let mut hi = [i64::MIN; 3];
    for p in points {
        for ((l, h), c) in lo.iter_mut().zip(hi.iter_mut()).zip([p.x, p.y, p.z]) {
            let c = orbit_base::num::to_lattice(c);
            *l = (*l).min(c);
            *h = (*h).max(c);
        }
    }
    Box3 { lo, hi }
}

fn faces_of(cells: &[CellRow], geometry: &[Cell3]) -> Option<Vec<Face>> {
    let mut out = Vec::new();
    for (cell, (row, geo)) in cells.iter().zip(geometry).enumerate() {
        for (face, ((plane, ring), widths)) in row.faces.iter().zip(strips(row)).enumerate() {
            let plane = *row.planes.get(usize::from(*plane))?;
            let points: Vec<V3> = ring
                .iter()
                .map(|i| geo.pts.get(usize::from(*i)).copied())
                .collect::<Option<_>>()?;
            let basis = Basis::of(plane.n, *points.first()?);
            let flat: Vec<V2> = points.iter().map(|p| basis.project(*p)).collect();
            out.push(Face {
                cell,
                face,
                plane,
                bounds: bounds_of(&points),
                strips: (around(&flat).zip(widths))
                    .map(|((a, b), w)| (a, b, w))
                    .collect(),
                shape: Convex::hull(flat),
                basis,
                points,
            });
        }
    }
    Some(out)
}

/// A union-find over indices; the root of a set is its lowest member.
pub struct Groups(pub Vec<usize>);

impl Groups {
    pub fn root(&self, mut i: usize) -> usize {
        while let Some(up) = self.0.get(i).copied() {
            if up == i {
                break;
            }
            i = up;
        }
        i
    }

    pub fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        if let Some(slot) = self.0.get_mut(a.max(b)) {
            *slot = a.min(b);
        }
    }
}

/// Groups of coplanar faces: normals parallel or opposite within 1e-9 and offsets within `T_ON`, chained (5.2, 5.4).
fn coplanar(faces: &[Face]) -> Vec<Vec<usize>> {
    let near = T_ON + FP_BOUND;
    let mut order: Vec<(f64, usize)> = faces
        .iter()
        .enumerate()
        .map(|(i, f)| (f.plane.d.abs(), i))
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut groups = Groups((0..faces.len()).collect());
    let mut rest = order.as_slice();
    while let [(d, i), tail @ ..] = rest {
        rest = tail;
        let Some(f) = faces.get(*i) else { continue };
        for (e, j) in tail {
            if e - d > near {
                break;
            }
            let Some(g) = faces.get(*j) else { continue };
            let same =
                same_direction(f.plane.n, g.plane.n) && (f.plane.d - g.plane.d).abs() <= near;
            let back =
                same_direction(f.plane.n, -g.plane.n) && (f.plane.d + g.plane.d).abs() <= near;
            if same || back {
                groups.join(*i, *j);
            }
        }
    }
    let mut out: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..faces.len() {
        out.entry(groups.root(i)).or_default().push(i);
    }
    out.into_values().collect()
}

/// The parts of G4 that concern one piece and the face it names; returns the piece as a polygon in the face's basis.
fn check_piece(piece: &SkinRow, face: &Face, verts: &[V3]) -> Result<Convex, String> {
    if !same_direction(piece.normal, face.plane.n) {
        return Err("its normal is not the outward normal of its source face".into());
    }
    let points: Option<Vec<V3>> = piece
        .ring
        .iter()
        .map(|i| verts.get(*i as usize).copied())
        .collect();
    let Some(points) = points else {
        return Err("it names a vertex that does not exist".into());
    };
    if points.len() < 3 {
        return Err("it is not a polygon".into());
    }
    for p in &points {
        let off = face.plane.distance(*p).abs();
        if !within(off, T_IN) {
            return Err(format!(
                "a vertex is {} off the plane of its source face",
                mm(off)
            ));
        }
    }
    let ring: Vec<V2> = points.iter().map(|p| face.basis.project(*p)).collect();
    if is_reversed(&ring) {
        return Err("it is not wound counter-clockwise about its normal".into());
    }
    // A piece is dented where its face is (G1).
    let room = |k: usize| {
        ring.get(k).map_or(0.0, |p| {
            face.strips
                .iter()
                .filter(|(a, b, w)| *w > T_IN && to_segment(*p, *a, *b) <= T_IN)
                .fold(0.0, |m: f64, (_, _, w)| m.max(*w))
        })
    };
    if !ring_is_convex_but(&ring, T_IN, room) {
        return Err("it is not convex".into());
    }
    if !ring.iter().all(|p| face.shape.contains(*p, T_IN)) {
        return Err("it reaches outside its source face".into());
    }
    Ok(Convex::hull(ring))
}

/// G4: the skin is exactly the boundary of the body's cells, facing out. The cells are taken to satisfy G1 and G2.
pub fn is_boundary(body: &BodyRow, geometry: &[Cell3]) -> Result<(), String> {
    let faces = faces_of(&body.cells, geometry).ok_or("a cell face names a missing vertex")?;
    let index: BTreeMap<(usize, usize), usize> = faces
        .iter()
        .enumerate()
        .map(|(i, f)| ((f.cell, f.face), i))
        .collect();
    let verts: Vec<V3> = body.skin_verts.iter().map(|v| v.to_v3()).collect();
    // Per face: its pieces, by index into the skin.
    let mut pieces: BTreeMap<usize, Vec<(usize, Convex)>> = BTreeMap::new();
    for (k, piece) in body.skin.iter().enumerate() {
        let (cell, face) = (piece.source.0 as usize, usize::from(piece.source.1));
        let Some((i, f)) = index
            .get(&(cell, face))
            .and_then(|i| faces.get(*i).map(|f| (*i, f)))
        else {
            return Err(format!(
                "skin piece {k} names a cell face that does not exist"
            ));
        };
        let shape =
            check_piece(piece, f, &verts).map_err(|why| format!("skin piece {k}: {why}"))?;
        pieces.entry(i).or_default().push((k, shape));
    }
    let none = Vec::new();
    for group in coplanar(&faces) {
        let members: Vec<(usize, &Face)> = group
            .iter()
            .filter_map(|i| faces.get(*i).map(|f| (*i, f)))
            .collect();
        for (i, f) in &members {
            let own = pieces.get(i).unwrap_or(&none);
            let mut expected = f.shape.area();
            for (j, g) in &members {
                // Two faces of one plane whose boxes are further apart than the in-plane tolerance do not meet.
                if i == j || f.bounds.gap(&g.bounds) > 32 {
                    continue;
                }
                if f.plane.n.dot(g.plane.n) < 0.0 {
                    let other = Convex::hull(g.points.iter().map(|p| f.basis.project(*p)));
                    expected -= f.shape.intersect(&other).area();
                    if let Some((k, _)) = own.iter().find(|(_, p)| !p.apart(&other, T_IN)) {
                        return Err(format!(
                            "skin piece {k} lies where face {} of cell {} covers face {} of cell {}: it is inside the body",
                            g.face, g.cell, f.face, f.cell
                        ));
                    }
                } else if i < j {
                    for (m, _) in pieces.get(j).unwrap_or(&none) {
                        // The other piece, in this face's basis.
                        let ring = body.skin.get(*m).map_or(&[][..], |p| &p.ring);
                        let q = Convex::hull(
                            ring.iter()
                                .filter_map(|v| verts.get(*v as usize))
                                .map(|p| f.basis.project(*p)),
                        );
                        if let Some((k, _)) = own.iter().find(|(_, p)| !p.apart(&q, T_IN)) {
                            return Err(format!("skin pieces {k} and {m} overlap"));
                        }
                    }
                }
            }
            for (n, (k, p)) in own.iter().enumerate() {
                if let Some((m, _)) = own.iter().skip(n + 1).find(|(_, q)| !p.apart(q, T_IN)) {
                    return Err(format!("skin pieces {k} and {m} overlap"));
                }
            }
            let stated: f64 = own.iter().map(|(_, p)| p.area()).sum();
            let slack = f.shape.perimeter() * T_IN;
            if !within((stated - expected).abs(), slack) {
                return Err(format!(
                    "face {} of cell {} has {:.6} m² of skin and {:.6} m² of it is boundary",
                    f.face, f.cell, stated, expected
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{grid_body, Fate, Pose};
    use orbit_base::num::P3i;
    use proptest::prelude::*;

    /// A slab of 3 × 3 cells with the middle one gone: an annulus, whose skin has a hole.
    fn ring(pose: Pose) -> BodyRow {
        grid_body(
            pose,
            &[0., 1., 2., 3.],
            &[0., 1., 2.5, 3.],
            &[0., 0.2],
            |i, j, _| {
                if (i, j) == (1, 1) {
                    Fate::Removed(0)
                } else {
                    Fate::Keep
                }
            },
        )
        .0
    }

    fn g4(body: &BodyRow) -> Result<(), String> {
        let geo: Vec<Cell3> = body.cells.iter().map(Cell3::of).collect();
        is_boundary(body, &geo)
    }

    fn refuted(body: &BodyRow, words: &str) {
        let why = g4(body).unwrap_err();
        assert!(why.contains(words), "{why:?} does not say {words:?}");
    }

    const POSES: [Pose; 2] = [Pose::at(1., 2., 3.), Pose::turned30(1., 2., 3.)];

    #[test]
    fn g3_g4_a_body_with_a_hole() {
        for pose in POSES {
            let body = ring(pose);
            // 8 cells: 16 horizontal faces, 12 outer sides, 4 sides of the hole.
            assert_eq!(body.skin.len(), 32);
            assert_eq!(closed(&body), Ok(()));
            assert_eq!(g4(&body), Ok(()));
        }
    }

    #[test]
    fn g3_a_flipped_or_missing_piece() {
        let mut body = ring(POSES[1]);
        body.skin[3].ring.reverse();
        assert!(closed(&body).unwrap_err().contains("skin edge"));
        let mut body = ring(POSES[1]);
        body.skin.pop();
        assert!(closed(&body).unwrap_err().contains("0 times the other"));
        let mut body = ring(POSES[1]);
        let again = body.skin[0].ring[0];
        body.skin[0].ring.insert(0, again);
        assert!(closed(&body).unwrap_err().contains("repeats"));
    }

    #[test]
    fn g4_the_winding_of_every_piece_reversed() {
        let mut body = ring(POSES[0]);
        body.skin.iter_mut().for_each(|p| p.ring.reverse());
        // Closed, and inside out: only G4 can see it.
        assert_eq!(closed(&body), Ok(()));
        refuted(&body, "not wound counter-clockwise");
        body.skin.iter_mut().for_each(|p| p.normal = -p.normal);
        refuted(&body, "not the outward normal");
    }

    #[test]
    fn g4_an_internal_membrane() {
        for pose in POSES {
            let mut body = ring(pose);
            // The face between cells 0 and 1, stated from both sides, keeps every edge balanced.
            let shared = |body: &BodyRow, cell: usize, face: usize| {
                let row = &body.cells[cell];
                let (plane, ring) = &row.faces[face];
                SkinRow {
                    ring: ring
                        .iter()
                        .map(|i| row.verts[usize::from(*i)])
                        .map(|v| body.skin_verts.iter().position(|w| *w == v).unwrap() as u32)
                        .collect(),
                    normal: row.planes[usize::from(*plane)].n,
                    source: (cell as u32, face as u16),
                }
            };
            // Cells are numbered with the last axis fastest: cell 3 is the neighbour of cell 0 along x.
            let (a, b) = (shared(&body, 0, 1), shared(&body, 3, 0));
            body.skin.extend([a, b]);
            assert_eq!(closed(&body), Ok(()));
            refuted(&body, "inside the body");
        }
    }

    #[test]
    fn g4_an_uncovered_face_a_doubled_piece_and_a_wrong_source() {
        // A closed box of skin is missing altogether.
        let mut body = ring(POSES[1]);
        body.skin.clear();
        assert_eq!(closed(&body), Ok(()));
        refuted(&body, "of it is boundary");
        let mut body = ring(POSES[1]);
        let twice = body.skin[0].clone();
        body.skin.push(twice);
        refuted(&body, "overlap");
        let mut body = ring(POSES[1]);
        body.skin[0].source = (0, 99);
        refuted(&body, "does not exist");
        // A piece of another cell's face in the same plane.
        let mut body = ring(POSES[1]);
        let top = |c: u32| move |p: &SkinRow| p.source == (c, 5);
        let (a, b) = (
            body.skin.iter().position(top(0)).unwrap(),
            body.skin.iter().position(top(1)).unwrap(),
        );
        body.skin[a].source = body.skin[b].source;
        refuted(&body, "outside its source face");
    }

    #[test]
    fn g4_a_vertex_at_and_past_its_tolerance() {
        for (steps, ok) in [(30, true), (34, false)] {
            let mut body = ring(POSES[0]);
            body.skin_verts[0].0[2] -= steps;
            assert_eq!(g4(&body).is_ok(), ok, "{steps}");
        }
    }

    #[test]
    fn g4_pieces_split_at_a_conforming_vertex() {
        // One piece cut in two along a line through snapped points of two of its edges: the same skin, on oblique geometry.
        let mut body = ring(POSES[1]);
        let k = body.skin.iter().position(|p| p.source == (0, 5)).unwrap();
        let piece = body.skin[k].clone();
        let [a, b, c, d] = piece.ring[..] else {
            panic!()
        };
        let mid = |p: u32, q: u32| {
            let (p, q) = (body.skin_verts[p as usize].0, body.skin_verts[q as usize].0);
            P3i([(p[0] + q[0]) / 2, (p[1] + q[1]) / 2, (p[2] + q[2]) / 2])
        };
        let (m, n) = (mid(a, b), mid(c, d));
        let at = body.skin_verts.len() as u32;
        body.skin_verts.extend([m, n]);
        body.skin[k].ring = vec![a, at, at + 1, d];
        body.skin.push(SkinRow {
            ring: vec![at, b, c, at + 1],
            ..piece
        });
        assert_eq!(g4(&body), Ok(()));
        // Not conforming with the neighbours any more, which is G3's business.
        assert!(closed(&body).is_err());
    }

    #[test]
    fn g4_two_faces_are_coplanar_within_t_on() {
        use orbit_base::num::RES;
        for (steps, ok) in [(0., true), (3., true), (4., false)] {
            // Welded cells share their vertices; the planes they were cut by may differ a little.
            let mut body = grid_body(POSES[1], &[0., 1.], &[0., 1.], &[0., 1., 2.], |_, _, _| {
                Fate::Keep
            })
            .0;
            body.cells[1].planes[4].d -= steps * RES;
            assert_eq!(g4(&body).is_ok(), ok, "{steps}");
        }
    }

    proptest! {
        /// The oracle of 12.7 for G3 and G4: random unions of grid boxes, whose boundary is known by counting, on small
        /// integer coordinates and turned through an arbitrary angle.
        #[test]
        fn g4_oracle_on_random_unions(
            mask in prop::collection::vec(any::<bool>(), 27),
            angle in 0.0..std::f64::consts::TAU,
            which in any::<prop::sample::Index>(),
        ) {
            for pose in [Pose::at(0., 0., 0.), Pose::angled(angle, 4., -6., 1.)] {
                let ticks = [0., 1., 2., 4.];
                let body = grid_body(pose, &ticks, &ticks, &ticks, |i, j, k| {
                    if mask[9 * i + 3 * j + k] { Fate::Keep } else { Fate::Removed(0) }
                })
                .0;
                prop_assert_eq!(closed(&body), Ok(()));
                prop_assert_eq!(g4(&body), Ok(()));
                if body.skin.is_empty() {
                    continue;
                }
                let at = which.index(body.skin.len());
                let mut less = body.clone();
                less.skin.remove(at);
                prop_assert!(closed(&less).is_err() && g4(&less).is_err());
                let mut more = body.clone();
                more.skin.push(body.skin[at].clone());
                prop_assert!(closed(&more).is_err() && g4(&more).is_err());
                let mut turned = body.clone();
                turned.skin[at].ring.reverse();
                prop_assert!(closed(&turned).is_err() && g4(&turned).is_err());
            }
        }
    }
}
