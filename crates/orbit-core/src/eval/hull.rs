//! Work package: foundation. The passage of a run of thin members: a kind made of thin members (glazing, railings) passes
//! as the convex hull of each run instead (4.5).

use std::collections::BTreeSet;

use crate::kernel::{Cell, ConvexRegion};
use crate::num::{P3i, Plane, RES, T_VTX, V3};

type I3 = [i128; 3];

fn sub(a: P3i, b: P3i) -> I3 {
    let ([ax, ay, az], [bx, by, bz]) = (a.0.map(i128::from), b.0.map(i128::from));
    [ax - bx, ay - by, az - bz]
}

fn cross([ax, ay, az]: I3, [bx, by, bz]: I3) -> I3 {
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}

/// How far `p` is on the outer side of the triangle: exact, and of no unit. World points have 34 bits, so this has 106.
fn outside([a, b, c]: [P3i; 3], p: P3i) -> i128 {
    let ([nx, ny, nz], [x, y, z]) = (cross(sub(b, a), sub(c, a)), sub(p, a));
    nx * x + ny * y + nz * z
}

/// The surface of the convex hull as triangles that face outwards; None for points in one plane. Points in the plane of a
/// triangle do not see it, so a face with many points on it may be left as several triangles of one plane.
fn surface(pts: &[P3i]) -> Option<Vec<[P3i; 3]>> {
    let a = *pts.first()?;
    let b = *pts.iter().find(|p| **p != a)?;
    let c = *pts.iter().find(|p| cross(sub(b, a), sub(**p, a)) != [0; 3])?;
    let d = *pts.iter().find(|p| outside([a, b, c], **p) != 0)?;
    let (b, c) = if outside([a, b, c], d) < 0 { (b, c) } else { (c, b) };
    let mut faces = vec![[a, b, c], [a, d, b], [b, d, c], [c, d, a]];
    for p in pts {
        let (seen, hidden): (Vec<_>, Vec<_>) = faces.into_iter().partition(|f| outside(*f, *p) > 0);
        faces = hidden;
        let edges: BTreeSet<(P3i, P3i)> = seen.iter().flat_map(|[a, b, c]| [(*a, *b), (*b, *c), (*c, *a)]).collect();
        let rim = edges.iter().filter(|(a, b)| !edges.contains(&(*b, *a)));
        faces.extend(rim.map(|(a, b)| [*a, *b, *p]));
    }
    Some(faces)
}

/// The smallest convex region round some cells, and `clear` more on every side; None when they have no volume.
pub(crate) fn hull(cells: &[&Cell], clear: f64) -> Option<ConvexRegion> {
    let pts: Vec<P3i> = cells.iter().flat_map(|c| c.verts.iter().copied()).collect::<BTreeSet<_>>().into_iter().collect();
    let at: Vec<V3> = pts.iter().map(|p| p.to_v3()).collect();
    let mut found: Vec<(f64, Plane)> = Vec::new();
    for [a, b, c] in surface(&pts)? {
        let n = cross(sub(b, a), sub(c, a));
        let Some(n) = V3::new(n[0] as f64, n[1] as f64, n[2] as f64).normalized() else { continue };
        let (a, b, c) = (a.to_v3(), b.to_v3(), c.to_v3());
        let longest = [b - a, c - b, a - c].map(V3::length).into_iter().fold(0.0, f64::max);
        let height = (b - a).cross(c - a).length() / longest;
        // The points of a slanted face are rounded, and some triangles between them are no wider than that: their planes
        // mean nothing, and without them the region is larger by no more than their width.
        if height > 2.0 * T_VTX {
            let d = at.iter().map(|p| n.dot(*p)).fold(f64::NEG_INFINITY, f64::max);
            found.push((height, Plane { n, d }));
        }
    }
    // One plane for each face: that of its widest triangle, which the rounding turned the least.
    found.sort_by(|(a, _), (b, _)| b.total_cmp(a));
    let mut planes: Vec<Plane> = Vec::new();
    for (height, p) in found {
        let turned = 4.0 * RES / height;
        if !planes.iter().any(|q| (q.n - p.n).length() <= turned) {
            planes.push(p);
        }
    }
    let region = ConvexRegion { planes: planes.into_iter().map(|p| Plane { n: p.n, d: p.d + clear }).collect() };
    region.is_bounded().then_some(region)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::Solid;
    use crate::num::{Frame, V2};
    use crate::value::Path2;
    use proptest::prelude::*;

    fn block(frame: &Frame, low: V3, size: V3) -> Cell {
        let pts = [(0., 0.), (size.x, 0.), (size.x, size.y), (0., size.y)];
        let pts = pts.map(|(x, y)| V2::new(low.x + x, low.y + y)).to_vec();
        let path = Path2 { pts, closed: true, ..Path2::default() };
        Solid::prism_in(frame, &path, low.z, low.z + size.z, None).unwrap().cells.remove(0)
    }

    fn volume(r: &ConvexRegion) -> f64 {
        Cell::from_planes(&r.planes).unwrap().volume()
    }

    #[test]
    fn a_row_of_posts_passes_as_one_block() {
        for turn in [0.0, 0.3, 1.1] {
            let (s, c) = (libm::sin(turn), libm::cos(turn));
            let frame = Frame { origin: V3::new(3.0, -2.0, 1.0), x: V3::new(c, s, 0.0), y: V3::new(-s, c, 0.0), z: V3::Z };
            let posts: Vec<Cell> =
                (0..9).map(|i| block(&frame, V3::new(f64::from(i), 0.0, 0.0), V3::new(0.05, 0.1, 2.0))).collect();
            let all: Vec<&Cell> = posts.iter().collect();
            let tight = hull(&all, 0.0).unwrap();
            assert_eq!(tight.planes.len(), 6, "turned by {turn}");
            assert!((volume(&tight) - 8.05 * 0.1 * 2.0).abs() < 1e-4);
            // One centimetre on every side.
            assert!((volume(&hull(&all, 0.01).unwrap()) - 8.07 * 0.12 * 2.02).abs() < 1e-4);
        }
    }

    #[test]
    fn steps_make_a_slope() {
        // The hull of a low and a high post: a hexagonal prism, 1 m wide. In section the corners are (0,0) (3,0) (3,3) (2,3)
        // (0,1): 9 less the triangle of 2 by 2.
        let f = Frame::WORLD;
        let low = block(&f, V3::ZERO, V3::new(1.0, 1.0, 1.0));
        let high = block(&f, V3::new(2.0, 0.0, 0.0), V3::new(1.0, 1.0, 3.0));
        let r = hull(&[&low, &high], 0.0).unwrap();
        assert_eq!(r.planes.len(), 7);
        assert!((volume(&r) - 7.0).abs() < 1e-5);
        assert!((volume(&hull(&[&low], 0.0).unwrap()) - 1.0).abs() < 1e-9);
        assert!(hull(&[], 0.0).is_none());
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 64, failure_persistence: None, ..ProptestConfig::default() })]
        /// Every cell is inside, and every plane touches one.
        #[test]
        fn the_hull_holds_what_it_is_of(
            boxes in prop::collection::vec((-5.0..5.0f64, -5.0..5.0f64, 0.0..5.0f64, 0.01..2.0f64, 0.0..6.3f64), 1..12),
        ) {
            let cells: Vec<Cell> = boxes.iter().map(|(x, y, z, size, turn)| {
                let (s, c) = (libm::sin(*turn), libm::cos(*turn));
                let frame = Frame { origin: V3::new(*x, *y, *z), x: V3::new(c, s, 0.0), y: V3::new(-s, c, 0.0), z: V3::Z };
                block(&frame, V3::ZERO, V3::new(*size, 0.3, *size / 2.0))
            }).collect();
            let all: Vec<&Cell> = cells.iter().collect();
            let r = hull(&all, 0.0).unwrap();
            for p in &r.planes {
                let reach = cells.iter().map(|c| c.extent(p.n).1).fold(f64::NEG_INFINITY, f64::max);
                prop_assert!((reach - p.d).abs() < 1e-9, "{} {}", reach, p.d);
            }
        }
    }
}
