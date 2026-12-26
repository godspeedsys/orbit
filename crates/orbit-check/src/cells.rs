//! Work package: Verification. Implements G1 and G2: cells are valid polytopes, and those of one body are disjoint
//! (12.3).
//!
//! This file holds the statements about one cell and about two; which pairs owe one is decided in `report.rs`.

use std::collections::{BTreeMap, BTreeSet};

use orbit_base::bundle::CellRow;
use orbit_base::num::{Plane, FP_BOUND, MIN_FEATURE, TOL, T_IN, T_SEP, T_VTX, V2, V3};

use crate::clip::{area, around, ring_is_convex_but, volume, Convex};
use crate::planes::{floor_of, reach, within, Basis};
use crate::sweep::Box3;

/// A length as a message prints it.
pub fn mm(metres: f64) -> String {
    format!("{:.3} mm", metres * 1000.0)
}

/// What the checker derives from a cell's vertices alone. A cell denotes the convex hull of its vertices (12.2).
#[derive(Clone, Debug)]
pub struct Cell3 {
    /// in metres, exactly
    pub pts: Vec<V3>,
    pub bounds: Box3,
}

impl Cell3 {
    pub fn of(row: &CellRow) -> Cell3 {
        let mut lo = [i64::MAX; 3];
        let mut hi = [i64::MIN; 3];
        for v in &row.verts {
            for ((l, h), c) in lo.iter_mut().zip(hi.iter_mut()).zip(v.0) {
                *l = (*l).min(c);
                *h = (*h).max(c);
            }
        }
        Cell3 {
            pts: row.verts.iter().map(|v| v.to_v3()).collect(),
            bounds: Box3 { lo, hi },
        }
    }
}

/// The faces of a cell: the plane of each and its corners. A face with an index out of range is left out.
pub fn faces<'a>(row: &'a CellRow, cell: &'a Cell3) -> impl Iterator<Item = (Plane, Vec<V3>)> + 'a {
    row.faces.iter().filter_map(|(plane, ring)| {
        let corners: Option<Vec<V3>> = ring
            .iter()
            .map(|i| cell.pts.get(usize::from(*i)).copied())
            .collect();
        Some((*row.planes.get(usize::from(*plane))?, corners?))
    })
}

/// The part of a cell between two parallel planes, seen along their normal: the hull of its points, in the coordinates
/// `local` gives, whose third is the distance along the normal. Flat when nothing lies between them.
pub fn slice(row: &CellRow, cell: &Cell3, local: impl Fn(V3) -> V3, z0: f64, z1: f64) -> Convex {
    let pts: Vec<V3> = cell.pts.iter().map(|p| local(*p)).collect();
    if pts.iter().all(|p| p.z <= z0) || pts.iter().all(|p| p.z >= z1) {
        return Convex::default();
    }
    let mut out: Vec<V2> = pts
        .iter()
        .filter(|p| p.z >= z0 && p.z <= z1)
        .map(|p| p.xy())
        .collect();
    for (a, b) in row.faces.iter().flat_map(|(_, ring)| around(ring)) {
        if let (Some(p), Some(q)) = (pts.get(usize::from(a)), pts.get(usize::from(b))) {
            for z in [z0, z1] {
                if (p.z < z && q.z > z) || (p.z > z && q.z < z) {
                    out.push((*p + (*q - *p) * ((z - p.z) / (q.z - p.z))).xy());
                }
            }
        }
    }
    Convex::hull(out)
}

/// The section of a cell with the plane `z = 0` of the coordinates `local` gives.
pub fn section(row: &CellRow, cell: &Cell3, local: impl Fn(V3) -> V3) -> Convex {
    let pts: Vec<V3> = cell.pts.iter().map(|p| local(*p)).collect();
    let mut out: Vec<V2> = Vec::new();
    for (a, b) in row.faces.iter().flat_map(|(_, ring)| around(ring)) {
        if let (Some(p), Some(q)) = (pts.get(usize::from(a)), pts.get(usize::from(b))) {
            if p.z == 0.0 {
                out.push(p.xy());
            } else if p.z * q.z < 0.0 {
                out.push((*p + (*q - *p) * (p.z / (p.z - q.z))).xy());
            }
        }
    }
    Convex::hull(out)
}

/// A cell seen from above.
pub fn plan(cell: &Cell3) -> Convex {
    Convex::hull(cell.pts.iter().map(|p| p.xy()))
}

/// The heights between which a cell stands over a plan point, by its planes.
pub fn heights(row: &CellRow, at: V2) -> (f64, f64) {
    row.planes
        .iter()
        .fold(
            (f64::NEG_INFINITY, f64::INFINITY),
            |(lo, hi), p| match crate::planes::height_at(p, at) {
                Some(z) if p.n.z > 0.0 => (lo, hi.min(z)),
                Some(z) => (lo.max(z), hi),
                None => (lo, hi),
            },
        )
}

/// For each face of a cell and each edge of its ring, how far a corner beside that edge may be dented inward.
///
/// Where two faces meet at a small angle, a vertex within `T_VTX` of both their planes can lie anywhere in a strip along
/// their line that is `T_VTX` over the sine of the angle wide. The cell is convex to within `T_VTX` all the same.
pub fn strips(row: &CellRow) -> Vec<Vec<f64>> {
    let normal = |plane: u16| row.planes.get(usize::from(plane)).map(|p| p.n);
    let mut beside: BTreeMap<(u16, u16), V3> = BTreeMap::new();
    for (plane, ring) in &row.faces {
        beside.extend(around(ring).filter_map(|e| Some((e, normal(*plane)?))));
    }
    let strip = |plane: u16, (a, b): (u16, u16)| {
        let (n, m) = (normal(plane)?, beside.get(&(b, a))?);
        Some(T_VTX / n.cross(*m).length())
    };
    row.faces
        .iter()
        .map(|(plane, ring)| {
            around(ring)
                .map(|e| strip(*plane, e).unwrap_or(0.0))
                .collect()
        })
        .collect()
}

/// G1 for one cell: the first thing wrong with it, in words. `min_width` is set for a final cell.
///
/// The faces must form one closed, consistently oriented surface (each edge once in each direction, Euler
/// characteristic 2) whose every vertex is below every plane: together that makes them the boundary of the hull.
/// A ring may be dented as far as [`strips`] says: the first test shows that the cell is convex all the same.
pub fn check_cell(row: &CellRow, min_width: bool) -> Result<(), String> {
    let pts: Vec<V3> = row.verts.iter().map(|v| v.to_v3()).collect();
    if row.verts.iter().collect::<BTreeSet<_>>().len() != pts.len() {
        return Err("two vertices are the same lattice point".into());
    }
    for (i, plane) in row.planes.iter().enumerate() {
        for (k, p) in pts.iter().enumerate() {
            let over = plane.distance(*p);
            if !within(over, T_VTX) {
                return Err(format!("vertex {k} is {} above plane {i}", mm(over)));
            }
        }
    }
    let mut edges: BTreeMap<(u16, u16), u32> = BTreeMap::new();
    let mut used_planes = BTreeSet::new();
    let mut used_verts = BTreeSet::new();
    for (f, ((plane_index, ring), strips)) in row.faces.iter().zip(strips(row)).enumerate() {
        let Some(plane) = row.planes.get(usize::from(*plane_index)) else {
            return Err(format!("face {f} names a plane that does not exist"));
        };
        if !used_planes.insert(*plane_index) {
            return Err(format!("two faces lie on plane {plane_index}"));
        }
        let corners: Option<Vec<V3>> = ring
            .iter()
            .map(|i| pts.get(usize::from(*i)).copied())
            .collect();
        let Some(corners) = corners else {
            return Err(format!("face {f} names a vertex that does not exist"));
        };
        if ring.len() < 3 || ring.iter().collect::<BTreeSet<_>>().len() != ring.len() {
            return Err(format!("face {f} is not a ring of distinct vertices"));
        }
        for (i, p) in ring.iter().zip(&corners) {
            let off = plane.distance(*p).abs();
            if !within(off, T_VTX) {
                return Err(format!(
                    "vertex {i} is {} off plane {plane_index} of its face {f}",
                    mm(off)
                ));
            }
        }
        let basis = Basis::of(plane.n, corners.first().copied().unwrap_or_default());
        let flat: Vec<V2> = corners.iter().map(|p| basis.project(*p)).collect();
        // The edges before and after the corner at place `k`.
        let room = |k: usize| {
            let before = k.checked_sub(1).unwrap_or(strips.len().saturating_sub(1));
            [before, k]
                .iter()
                .filter_map(|e| strips.get(*e))
                .fold(0.0, |m: f64, s| m.max(*s))
        };
        if !ring_is_convex_but(&flat, T_IN, room) {
            return Err(if area(&flat) < 0.0 {
                format!("face {f} is wound clockwise seen from outside")
            } else {
                format!("face {f} is not convex")
            });
        }
        used_verts.extend(ring.iter().copied());
        for e in around(ring) {
            *edges.entry(e).or_default() += 1;
        }
    }
    for ((a, b), n) in &edges {
        if *n != 1 || edges.get(&(*b, *a)) != Some(&1) {
            return Err(format!(
                "edge {a}-{b} is not shared by exactly two faces that run it in opposite directions"
            ));
        }
    }
    if used_verts.len() != pts.len() {
        return Err("a vertex lies on no face".into());
    }
    let (v, e, f) = (pts.len(), edges.len() / 2, row.faces.len());
    if v + f != e + 2 || !connected(&edges) {
        return Err(format!(
            "the faces are not one closed surface: {v} vertices, {e} edges, {f} faces"
        ));
    }
    if volume(row) <= 0.0 {
        return Err("the faces enclose no volume".into());
    }
    if min_width {
        for i in used_planes {
            let Some(plane) = row.planes.get(usize::from(i)) else {
                continue;
            };
            let width = reach(plane.n, &pts) - floor_of(plane.n, &pts);
            // In the design's favour (12.2): each of the two sides may have moved by `T_VTX`.
            if width < MIN_FEATURE - 2.0 * T_VTX - FP_BOUND {
                return Err(format!(
                    "the cell is {} wide across plane {i}, less than the smallest feature",
                    mm(width)
                ));
            }
        }
    }
    Ok(())
}

/// Whether the edge graph is one piece.
fn connected(edges: &BTreeMap<(u16, u16), u32>) -> bool {
    let mut next: BTreeMap<u16, Vec<u16>> = BTreeMap::new();
    for (a, b) in edges.keys() {
        next.entry(*a).or_default().push(*b);
    }
    let Some(first) = next.keys().next().copied() else {
        return false;
    };
    let mut seen = BTreeSet::from([first]);
    let mut todo = vec![first];
    while let Some(v) = todo.pop() {
        for w in next.get(&v).into_iter().flatten() {
            if seen.insert(*w) {
                todo.push(*w);
            }
        }
    }
    seen.len() == next.len()
}

/// How far `a` reaches past `b` along `n`: `max over a of n·v − min over b of n·v`.
pub fn overlap_along(n: V3, a: &Cell3, b: &Cell3) -> f64 {
    reach(n, &a.pts) - floor_of(n, &b.pts)
}

/// Checks a separation certificate: `a` below the plane, `b` above it, the overlap along its normal at most `TOL`. The
/// proof needs the direction alone; the offset is held to `TOL` as well, so a certificate that names a plane somewhere
/// else is rejected and not silently repaired.
pub fn check_separation(plane: &Plane, a: &Cell3, b: &Cell3) -> Result<(), String> {
    let overlap = overlap_along(plane.n, a, b);
    if !within(overlap, TOL) {
        return Err(format!(
            "the cells overlap by {} across the plane",
            mm(overlap)
        ));
    }
    let (above, below) = (
        reach(plane.n, &a.pts) - plane.d,
        plane.d - floor_of(plane.n, &b.pts),
    );
    if !within(above, TOL) || !within(below, TOL) {
        return Err("the plane does not lie between the cells".into());
    }
    Ok(())
}

/// Checks a collision witness: a ball of radius at least `T_SEP / 2`, and the stated radius, inside every plane of both
/// cells.
pub fn check_ball(centre: V3, radius: f64, a: &CellRow, b: &CellRow) -> Result<(), String> {
    if !within(T_SEP / 2.0, radius) {
        return Err(format!("the ball's radius, {}, is too small", mm(radius)));
    }
    for (name, row) in [("first", a), ("second", b)] {
        for (i, plane) in row.planes.iter().enumerate() {
            if !within(plane.distance(centre) + radius, 0.0) {
                return Err(format!(
                    "the ball is not inside plane {i} of the {name} cell"
                ));
            }
        }
    }
    Ok(())
}

fn edge_directions(row: &CellRow, pts: &[V3]) -> Vec<V3> {
    let mut out: Vec<V3> = Vec::new();
    for (a, b) in row.faces.iter().flat_map(|(_, ring)| around(ring)) {
        if let (true, Some(p), Some(q)) = (a < b, pts.get(usize::from(a)), pts.get(usize::from(b)))
        {
            if let Some(d) = (*q - *p).normalized() {
                if !out.iter().any(|e| e.cross(d).length() < 1.0e-6) {
                    out.push(d);
                }
            }
        }
    }
    out
}

/// The direction of least overlap over both cells' face normals and the cross products of their edges, with that overlap
/// (negative: apart). It proves nothing here: a verdict needs the prover's certificate. It is the measure that an
/// undecided pair is reported with (12.4).
pub fn least_overlap(a: (&CellRow, &Cell3), b: (&CellRow, &Cell3)) -> (f64, V3) {
    let mut axes: Vec<V3> = a.0.planes.iter().chain(&b.0.planes).map(|p| p.n).collect();
    for d in edge_directions(a.0, &a.1.pts) {
        for e in edge_directions(b.0, &b.1.pts) {
            let c = d.cross(e);
            if c.length() > 1.0e-6 {
                axes.extend(c.normalized());
            }
        }
    }
    axes.iter()
        .flat_map(|n| [*n, -*n])
        .map(|n| (overlap_along(n, a.1, b.1), n))
        .fold((f64::INFINITY, V3::Z), |best, next| {
            if next.0 < best.0 {
                next
            } else {
                best
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{box_cell, prism_cell, Pose};
    use orbit_base::num::{P3i, RES};
    use proptest::prelude::*;

    fn unit(pose: Pose) -> CellRow {
        box_cell(pose, [0., 1.], [0., 2.], [0., 3.])
    }

    fn refuted(row: &CellRow, words: &str) {
        let why = check_cell(row, true).unwrap_err();
        assert!(why.contains(words), "{why:?} does not say {words:?}");
    }

    #[test]
    fn g1_accepts_straight_and_oblique_cells() {
        for pose in [Pose::at(0., 0., 0.), Pose::turned30(3., -2., 1.)] {
            assert_eq!(check_cell(&unit(pose), true), Ok(()));
        }
        let hexagon: Vec<(f64, f64)> = (0..6)
            .map(|k| f64::from(k) * std::f64::consts::FRAC_PI_3 + 0.3)
            .map(|t| (t.cos(), t.sin()))
            .collect();
        let row = prism_cell(Pose::turned30(0., 0., 0.), &hexagon, 0.0, 0.5);
        assert_eq!(check_cell(&row, true), Ok(()));
        let area = 1.5 * 3f64.sqrt();
        assert!((volume(&row) - area * 0.5).abs() < 1e-5);
    }

    #[test]
    fn g1_a_vertex_at_and_past_its_tolerance() {
        for (steps, ok) in [(15, true), (17, false)] {
            let mut row = unit(Pose::at(0., 0., 0.));
            row.verts[7].0[2] += steps;
            assert_eq!(check_cell(&row, true).is_ok(), ok, "{steps}");
            let mut row = unit(Pose::at(0., 0., 0.));
            row.verts[7].0[2] -= steps;
            assert_eq!(check_cell(&row, true).is_ok(), ok, "-{steps}");
        }
    }

    #[test]
    fn g1_a_flipped_face() {
        let mut row = unit(Pose::turned30(0., 0., 0.));
        row.faces[2].1.reverse();
        refuted(&row, "wound clockwise");
        let mut row = unit(Pose::at(0., 0., 0.));
        row.planes[5] = row.planes[5].flipped();
        refuted(&row, "above plane 5");
    }

    #[test]
    fn g1_a_non_convex_cell() {
        let ell = [(0., 0.), (2., 0.), (2., 1.), (1., 1.), (1., 2.), (0., 2.)];
        refuted(
            &prism_cell(Pose::at(0., 0., 0.), &ell, 0., 1.),
            "above plane",
        );
    }

    #[test]
    fn g1_an_open_or_doubled_surface() {
        let good = unit(Pose::at(0., 0., 0.));
        let mut row = good.clone();
        row.faces.pop();
        refuted(&row, "not shared by exactly two faces");
        let mut row = good.clone();
        row.faces.push(row.faces[0].clone());
        refuted(&row, "two faces lie on plane 0");
        let mut row = good.clone();
        row.faces.clear();
        refuted(&row, "a vertex lies on no face");
        let mut row = good.clone();
        row.verts.push(P3i::snap(V3::new(0.5, 0.5, 0.5)));
        refuted(&row, "a vertex lies on no face");
        let mut row = good.clone();
        row.verts[1] = row.verts[0];
        refuted(&row, "same lattice point");
        let mut row = good.clone();
        row.faces[0].1.truncate(2);
        refuted(&row, "not a ring");
        let mut row = good.clone();
        row.faces[0].0 = 77;
        refuted(&row, "plane that does not exist");
        let mut row = good;
        row.faces[0].1[0] = 77;
        refuted(&row, "vertex that does not exist");
    }

    #[test]
    fn g1_k5_the_thinnest_cell() {
        let slab =
            |steps: f64| box_cell(Pose::at(0., 0., 0.), [0., steps * RES], [0., 1.], [0., 1.]);
        assert!(check_cell(&slab(1024.), true).is_ok());
        assert!(check_cell(&slab(992.), true).is_ok());
        refuted(&slab(990.), "less than the smallest feature");
        // A dropped sliver may be thinner.
        assert!(check_cell(&slab(200.), false).is_ok());
    }

    #[test]
    fn a_separation_holds_up_to_the_tolerance() {
        let cell = |x: f64| Cell3::of(&box_cell(Pose::at(x, 0., 0.), [0., 1.], [0., 1.], [0., 1.]));
        let (a, plane) = (cell(0.), Plane { n: V3::X, d: 1. });
        for (steps, ok) in [
            (-5., true),
            (0., true),
            (1., true),
            (63., true),
            (64., false),
            (65., false),
        ] {
            let b = cell(1. - steps * RES);
            assert_eq!(check_separation(&plane, &a, &b).is_ok(), ok, "{steps}");
        }
        // Swapped cells, and a plane that is not between them.
        assert!(check_separation(&plane, &cell(1.), &a).is_err());
        let moved = Plane { n: V3::X, d: 1.01 };
        assert!(check_separation(&moved, &a, &cell(1.)).is_err());
        assert!(check_separation(&plane.flipped(), &cell(1.), &a).is_ok());
    }

    #[test]
    fn a_witness_ball_must_fit_in_both() {
        let row = |x: f64| box_cell(Pose::turned30(x, 0., 0.), [0., 1.], [0., 1.], [0., 1.]);
        let (a, b) = (row(0.), row(0.5));
        let c = Pose::turned30(0.5, 0., 0.).point(0.3, 0.4, 0.5);
        assert!(check_ball(c, 0.05, &a, &b).is_ok());
        assert!(check_ball(c, 0.5, &a, &b).is_err());
        assert!(check_ball(c, 100. * RES, &a, &b)
            .unwrap_err()
            .contains("too small"));
        assert!(check_ball(c, f64::NAN, &a, &b).is_err());
        assert!(check_ball(V3::new(9., 9., 9.), 0.05, &a, &b).is_err());
    }

    #[test]
    fn edge_against_edge_needs_a_crossed_axis() {
        // Two long bars leaning across each other, whose face normals alone do not separate them.
        let tilt = |s: f64| {
            let (c, k) = (0.8, 0.6 * s);
            let pose = Pose {
                origin: V3::ZERO,
                x: V3::new(c, 0., k),
                y: V3::Y,
                z: V3::new(-k, 0., c),
            };
            box_cell(pose, [-5., 5.], [-0.1, 0.1], [-0.1, 0.1])
        };
        let (a, b) = (tilt(1.), tilt(-1.));
        let (ga, gb) = (Cell3::of(&a), Cell3::of(&b));
        assert!(least_overlap((&a, &ga), (&b, &gb)).0 > 0.19);
        let mut far = b.clone();
        far.verts.iter_mut().for_each(|v| v.0[1] += 1 << 18);
        far.planes.iter_mut().for_each(|p| p.d += p.n.y * 0.25);
        let gf = Cell3::of(&far);
        let (gap, n) = least_overlap((&a, &ga), (&far, &gf));
        assert!(
            (gap + 0.05).abs() < 1e-5 && n.y.abs() > 0.999,
            "{gap} {n:?}"
        );
    }

    proptest! {
        /// The oracle of 12.7 for C1: boxes with small integer corners, decided by comparing integers, then the same boxes
        /// turned through an arbitrary angle and snapped.
        #[test]
        fn c1_oracle_on_integer_boxes_turned_and_snapped(
            p in (-3i32..3, -3i32..3, -3i32..3),
            s in (1i32..4, 1i32..4, 1i32..4),
            q in (-3i32..3, -3i32..3, -3i32..3),
            t in (1i32..4, 1i32..4, 1i32..4),
            angle in 0.0..std::f64::consts::TAU,
        ) {
            let deep = |a: i32, la: i32, b: i32, lb: i32| (a + la).min(b + lb) - a.max(b);
            let overlaps = deep(p.0, s.0, q.0, t.0) > 0
                && deep(p.1, s.1, q.1, t.1) > 0
                && deep(p.2, s.2, q.2, t.2) > 0;
            for pose in [Pose::at(0., 0., 0.), Pose::angled(angle, 5., 7., -2.)] {
                let row = |p: (i32, i32, i32), s: (i32, i32, i32)| box_cell(
                    pose,
                    [f64::from(p.0), f64::from(p.0 + s.0)],
                    [f64::from(p.1), f64::from(p.1 + s.1)],
                    [f64::from(p.2), f64::from(p.2 + s.2)],
                );
                let (a, b) = (row(p, s), row(q, t));
                prop_assert_eq!(check_cell(&a, true), Ok(()));
                let (ga, gb) = (Cell3::of(&a), Cell3::of(&b));
                let (depth, n) = least_overlap((&a, &ga), (&b, &gb));
                let plane = Plane { n, d: reach(n, &ga.pts) };
                prop_assert_eq!(check_separation(&plane, &ga, &gb).is_ok(), !overlaps, "{}", depth);
                let mid = |a: i32, la: i32, b: i32, lb: i32| f64::from((a + la).min(b + lb) + a.max(b)) / 2.0;
                let c = pose.point(
                    mid(p.0, s.0, q.0, t.0),
                    mid(p.1, s.1, q.1, t.1),
                    mid(p.2, s.2, q.2, t.2),
                );
                prop_assert_eq!(check_ball(c, 0.4, &a, &b).is_ok(), overlaps);
            }
        }
    }
}
