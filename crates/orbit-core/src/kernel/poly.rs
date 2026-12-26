//! Work package: foundation. Convex polygons in space: the small helpers that the contact search (5.3), sections and the
//! checkers of 5.5 share. A polygon here is a list of `f64` points, counter-clockwise about a given normal.

use crate::kernel::tol::PARALLEL;
use crate::num::V3;

/// The 2D frame of a plane, "fixed by its normal alone: `x` is the horizontal direction `ẑ × n` normalised (world +X for
/// a horizontal plane), `y = n × x`". Section 5.2.
pub fn plane_axes(n: V3) -> (V3, V3) {
    let across = V3::Z.cross(n);
    let x = if across.length() <= PARALLEL {
        V3::X
    } else {
        across.normalized().unwrap_or(V3::X)
    };
    (x, n.cross(x))
}

/// The items of a ring, each with the one after it, the last with the first.
pub(crate) fn pairs<T: Copy>(ring: &[T]) -> impl Iterator<Item = (T, T)> + Clone + '_ {
    ring.iter()
        .copied()
        .zip(ring.iter().copied().cycle().skip(1))
}

/// The part of a convex polygon where `side` is at most zero. `side` must be affine.
pub(crate) fn clip_ring(ring: &[V3], side: impl Fn(V3) -> f64) -> Vec<V3> {
    let mut out = Vec::with_capacity(ring.len() + 1);
    for (a, b) in pairs(ring) {
        let (sa, sb) = (side(a), side(b));
        if sa <= 0.0 {
            out.push(a);
        }
        if (sa < 0.0 && sb > 0.0) || (sa > 0.0 && sb < 0.0) {
            out.push(a + (b - a) * (sa / (sa - sb)));
        }
    }
    out
}

/// The area of a polygon, positive when it runs counter-clockwise about `n`.
pub(crate) fn ring_area(ring: &[V3], n: V3) -> f64 {
    let Some(&o) = ring.first() else { return 0.0 };
    pairs(ring)
        .map(|(a, b)| (a - o).cross(b - o))
        .fold(V3::ZERO, |s, v| s + v)
        .dot(n)
        / 2.0
}

pub(crate) fn ring_perimeter(ring: &[V3]) -> f64 {
    pairs(ring).map(|(a, b)| (b - a).length()).sum()
}

/// The smallest extent of a convex polygon measured across one of its edges: its width.
pub(crate) fn ring_width(ring: &[V3], n: V3) -> f64 {
    pairs(ring)
        .filter_map(|(a, b)| {
            let inward = n.cross(b - a).normalized()?;
            Some(
                ring.iter()
                    .map(|&p| inward.dot(p - a))
                    .fold(0.0f64, f64::max),
            )
        })
        .fold(f64::INFINITY, f64::min)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square() -> Vec<V3> {
        [(0.0, 0.0), (2.0, 0.0), (2.0, 1.0), (0.0, 1.0)]
            .map(|(x, y)| V3::new(x, y, 5.0))
            .to_vec()
    }

    #[test]
    fn the_frame_of_a_plane_is_fixed_by_its_normal() {
        assert_eq!(plane_axes(V3::Z), (V3::X, V3::Y));
        assert_eq!(plane_axes(-V3::Z), (V3::X, -V3::Y));
        // A south face (normal -y) reads east to the right and up.
        assert_eq!(plane_axes(-V3::Y), (V3::X, V3::Z));
        let n = V3::new(0.6, 0.0, 0.8);
        let (x, y) = plane_axes(n);
        assert_eq!(x, V3::Y);
        assert!((x.cross(y) - n).length() < 1e-15);
    }

    #[test]
    fn a_ring_is_clipped_and_measured() {
        let s = square();
        assert_eq!(ring_area(&s, V3::Z), 2.0);
        assert_eq!(ring_area(&s, -V3::Z), -2.0);
        assert_eq!(ring_perimeter(&s), 6.0);
        assert_eq!(ring_width(&s, V3::Z), 1.0);
        let half = clip_ring(&s, |p| p.x - 0.5);
        assert_eq!(ring_area(&half, V3::Z), 0.5);
        assert!(clip_ring(&s, |p| p.x + 1.0).is_empty());
        assert_eq!(clip_ring(&s, |p| p.x - 9.0), s);
        assert_eq!(ring_area(&[], V3::Z), 0.0);
    }
}
