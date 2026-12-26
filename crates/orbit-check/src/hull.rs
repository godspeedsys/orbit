//! Work package: Verification. The convex hull of lattice points, for the bound of a `gross` kind's passage (12.3).
//!
//! Orientation is decided exactly in `i128`, so the hull is a closed convex surface for any input. The planes handed on
//! are supporting planes of the points: the region they bound contains every one of them.

use std::collections::BTreeSet;

use orbit_base::num::{P3i, Plane, RES, T_VTX, V3};

use crate::clip::{normal_i, side_i, to_v3};

type Tri = [P3i; 3];

fn first_tetrahedron(pts: &[P3i]) -> Option<[P3i; 4]> {
    let a = *pts.first()?;
    let b = *pts.iter().find(|p| **p != a)?;
    let c = *pts.iter().find(|p| normal_i(a, b, **p) != [0, 0, 0])?;
    let d = *pts.iter().find(|p| side_i(a, b, c, **p) != 0)?;
    Some(if side_i(a, b, c, d) < 0 {
        [a, b, c, d]
    } else {
        [a, c, b, d]
    })
}

fn triangles(pts: &[P3i]) -> Option<Vec<Tri>> {
    // `d` is below `abc`, so each of these faces away from the fourth point.
    let [a, b, c, d] = first_tetrahedron(pts)?;
    let mut faces: Vec<Tri> = vec![[a, b, c], [a, d, b], [b, d, c], [c, d, a]];
    for p in pts {
        let (seen, kept): (Vec<Tri>, Vec<Tri>) = faces
            .iter()
            .partition(|[a, b, c]| side_i(*a, *b, *c, *p) > 0);
        if seen.is_empty() {
            continue;
        }
        let edges: BTreeSet<(P3i, P3i)> = seen
            .iter()
            .flat_map(|[a, b, c]| [(*a, *b), (*b, *c), (*c, *a)])
            .collect();
        faces = kept;
        faces.extend(
            edges
                .iter()
                .filter(|(a, b)| !edges.contains(&(*b, *a)))
                .map(|(a, b)| [*a, *b, *p]),
        );
    }
    Some(faces)
}

/// The planes that bound the convex hull of the points, or None when they have no volume.
///
/// Points snapped from one oblique face give a few triangles no wider than the snap, whose normals mean nothing; their
/// planes are left out, which can only enlarge the region, by no more than that width.
pub fn hull_planes(points: &[P3i]) -> Option<Vec<Plane>> {
    let pts: Vec<P3i> = points
        .iter()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let metres: Vec<V3> = pts.iter().map(|p| p.to_v3()).collect();
    let mut planes: Vec<Plane> = Vec::new();
    for [a, b, c] in triangles(&pts)? {
        let area2 = to_v3(normal_i(a, b, c));
        let longest = [(a, b), (b, c), (c, a)]
            .iter()
            .map(|(p, q)| (q.to_v3() - p.to_v3()).length())
            .fold(0.0, f64::max);
        let height = area2.length() * RES * RES / longest;
        let Some(n) = area2.normalized() else {
            continue;
        };
        if height < 2.0 * T_VTX {
            continue;
        }
        let d = crate::planes::reach(n, &metres);
        if !planes
            .iter()
            .any(|q| crate::planes::same_direction(q.n, n) && (q.d - d).abs() < RES)
        {
            planes.push(Plane { n, d });
        }
    }
    (planes.len() >= 4).then_some(planes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planes::inside;
    use proptest::prelude::*;

    fn box_points(lo: V3, hi: V3) -> Vec<P3i> {
        let mut out = Vec::new();
        for x in [lo.x, hi.x] {
            for y in [lo.y, hi.y] {
                for z in [lo.z, hi.z] {
                    out.push(P3i::snap(V3::new(x, y, z)));
                }
            }
        }
        out
    }

    #[test]
    fn the_hull_of_a_row_of_posts_is_one_slab() {
        let mut pts = Vec::new();
        for i in 0..6 {
            let x = f64::from(i);
            pts.extend(box_points(V3::new(x, 0., 0.), V3::new(x + 0.05, 0.05, 2.)));
        }
        let planes = hull_planes(&pts).unwrap();
        assert_eq!(planes.len(), 6, "{planes:?}");
        let between = [V3::new(2.5, 0.02, 1.0)];
        assert!(inside(&planes, &between, T_VTX));
        assert!(!inside(&planes, &[V3::new(2.5, 0.2, 1.0)], T_VTX));
    }

    #[test]
    fn points_without_volume_have_no_hull() {
        let flat = box_points(V3::ZERO, V3::new(1., 1., 0.));
        assert_eq!(hull_planes(&flat), None);
        assert_eq!(hull_planes(&[]), None);
        assert_eq!(hull_planes(&[P3i([1, 2, 3])]), None);
    }

    proptest! {
        #[test]
        fn the_exact_hull_is_closed_and_convex(
            raw in prop::collection::vec((-6i64..6, -6i64..6, -6i64..6), 4..30),
        ) {
            let pts: Vec<P3i> = raw.iter().map(|(x, y, z)| P3i([*x, *y, *z])).collect();
            if let Some(faces) = triangles(&pts) {
                let mut edges = BTreeSet::new();
                for [a, b, c] in &faces {
                    prop_assert!(normal_i(*a, *b, *c) != [0, 0, 0]);
                    for p in &pts {
                        prop_assert!(side_i(*a, *b, *c, *p) <= 0);
                    }
                    for e in [(*a, *b), (*b, *c), (*c, *a)] {
                        prop_assert!(edges.insert(e));
                    }
                }
                prop_assert!(edges.iter().all(|(a, b)| edges.contains(&(*b, *a))));
            }
        }

        #[test]
        fn a_turned_box_is_bounded_tightly(turn in 0.0..6.3f64, lean in 0.0..1.5f64) {
            let x = V3::new(turn.cos(), turn.sin(), 0.0);
            let z = V3::new(-turn.sin() * lean.sin(), turn.cos() * lean.sin(), lean.cos());
            let y = z.cross(x);
            let mut pts = Vec::new();
            for a in [0.0, 1.0, 2.0, 3.0] {
                for b in [0.0, 1.5] {
                    for c in [0.0, 0.7] {
                        pts.push(P3i::snap(x * a + y * b + z * c));
                    }
                }
            }
            let planes = hull_planes(&pts).unwrap();
            let metres: Vec<V3> = pts.iter().map(|p| p.to_v3()).collect();
            prop_assert!(inside(&planes, &metres, T_VTX));
            for (n, d) in [(x, 3.0), (-x, 0.0), (y, 1.5), (-y, 0.0), (z, 0.7), (-z, 0.0)] {
                let mid = x * 1.5 + y * 0.75 + z * 0.35;
                let out = mid + n * (d - n.dot(mid) + 2.0 * T_VTX);
                prop_assert!(!inside(&planes, &[out], T_VTX / 2.0), "{n:?}");
            }
        }
    }
}
