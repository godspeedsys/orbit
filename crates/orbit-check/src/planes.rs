//! Work package: Verification. Implements plane evaluation with margins (5.2 rule 6, 12.2).
//!
//! Every inequality a verdict rests on goes through [`within`]. It is false for a NaN, so a poisoned number can only
//! make a proof fail.

use orbit_base::num::{Plane, FP_BOUND, V2, V3};

/// Two directions this close, component by component, are one direction (5.2, "coplanar faces").
pub const SAME_DIRECTION: f64 = 1.0e-9;

/// `value <= limit`, held with `FP_BOUND` to spare: the evaluated inequality is then true of the stored numbers.
pub fn within(value: f64, limit: f64) -> bool {
    value <= limit - FP_BOUND
}

pub fn finite3(v: V3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

pub fn finite2(v: V2) -> bool {
    v.x.is_finite() && v.y.is_finite()
}

/// `abs(n·n − 1) <= 1e-12` (12.1).
pub fn is_unit(n: V3) -> bool {
    finite3(n) && (n.dot(n) - 1.0).abs() <= 1.0e-12
}

pub fn is_valid(p: &Plane) -> bool {
    p.d.is_finite() && is_unit(p.n)
}

/// The largest `n·v` over the points; minus infinity for none.
pub fn reach(n: V3, points: &[V3]) -> f64 {
    points
        .iter()
        .fold(f64::NEG_INFINITY, |m, p| m.max(n.dot(*p)))
}

/// The smallest `n·v` over the points; infinity for none.
pub fn floor_of(n: V3, points: &[V3]) -> f64 {
    points.iter().fold(f64::INFINITY, |m, p| m.min(n.dot(*p)))
}

pub fn same_direction(a: V3, b: V3) -> bool {
    let d = a - b;
    d.x.abs() <= SAME_DIRECTION && d.y.abs() <= SAME_DIRECTION && d.z.abs() <= SAME_DIRECTION
}

/// Whether every point lies in the half-space of the plane, to within `slack`.
pub fn below(p: &Plane, points: &[V3], slack: f64) -> bool {
    within(reach(p.n, points) - p.d, slack)
}

/// Whether every point lies in the intersection of the half-spaces, to within `slack`.
pub fn inside(region: &[Plane], points: &[V3], slack: f64) -> bool {
    region.iter().all(|p| below(p, points, slack))
}

/// The same plane with its normal pointing up, or None when it is vertical and has no "below".
pub fn facing_up(p: &Plane) -> Option<Plane> {
    if p.n.z.abs() < 1.0e-6 {
        None
    } else if p.n.z > 0.0 {
        Some(*p)
    } else {
        Some(p.flipped())
    }
}

/// The 2D frame of a plane, fixed by its normal alone (5.2): `x` is `ẑ × n` normalised, world +X for a horizontal
/// plane, and `y = n × x`. Coordinates are measured from `origin`, which keeps them small.
#[derive(Clone, Copy, Debug)]
pub struct Basis {
    pub origin: V3,
    pub x: V3,
    pub y: V3,
}

impl Basis {
    pub fn of(n: V3, origin: V3) -> Basis {
        let level = V2::new(-n.y, n.x);
        let x = match level.normalized() {
            Some(u) if level.length() > 1.0e-9 => u.with_z(0.0),
            _ => V3::X,
        };
        Basis {
            origin,
            x,
            y: n.cross(x),
        }
    }

    pub fn project(&self, p: V3) -> V2 {
        let v = p - self.origin;
        V2::new(v.dot(self.x), v.dot(self.y))
    }

    /// The point of the plane through `origin` with these coordinates.
    pub fn lift(&self, p: V2) -> V3 {
        self.origin + self.x * p.x + self.y * p.y
    }
}

/// The height of a plane over a plan point; None when the plane is vertical.
pub fn height_at(p: &Plane, at: V2) -> Option<f64> {
    (p.n.z.abs() > 1.0e-6).then(|| (p.d - p.n.x * at.x - p.n.y * at.y) / p.n.z)
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_base::num::{TOL, T_VTX};

    #[test]
    fn a_margin_is_kept_and_nan_never_passes() {
        assert!(within(0.0, TOL));
        assert!(within(TOL - 2.0 * FP_BOUND, TOL));
        assert!(!within(TOL, TOL));
        assert!(!within(f64::NAN, TOL));
        assert!(!within(f64::INFINITY, TOL));
    }

    #[test]
    fn a_plane_needs_a_finite_unit_normal() {
        let good = Plane {
            n: V3::new(0.6, 0.0, 0.8),
            d: 1.0,
        };
        assert!(is_valid(&good));
        for k in [0.5, 2.0, 1.0 + 1.0e-11] {
            assert!(!is_valid(&Plane {
                n: good.n * k,
                d: 1.0
            }));
        }
        assert!(!is_valid(&Plane {
            n: V3::new(f64::NAN, 0.0, 1.0),
            d: 0.0
        }));
        assert!(!is_valid(&Plane {
            n: V3::Z,
            d: f64::NAN
        }));
        assert!(!is_valid(&Plane {
            n: V3::Z,
            d: f64::INFINITY
        }));
    }

    #[test]
    fn extents_and_half_spaces() {
        let pts = [V3::new(0.0, 0.0, 1.0), V3::new(0.0, 0.0, 3.0)];
        assert_eq!((floor_of(V3::Z, &pts), reach(V3::Z, &pts)), (1.0, 3.0));
        assert!(below(&Plane { n: V3::Z, d: 3.0 }, &pts, T_VTX));
        assert!(!below(&Plane { n: V3::Z, d: 2.9 }, &pts, T_VTX));
        assert!(!inside(&[Plane { n: V3::Z, d: 3.0 }], &[], T_VTX) || reach(V3::Z, &[]) < 0.0);
        assert_eq!(
            facing_up(&Plane { n: -V3::Z, d: -2.0 }),
            Some(Plane { n: V3::Z, d: 2.0 })
        );
        assert_eq!(facing_up(&Plane { n: V3::X, d: 2.0 }), None);
    }

    #[test]
    fn the_basis_is_right_handed_about_the_normal() {
        for n in [
            V3::Z,
            -V3::Z,
            V3::X,
            -V3::Y,
            V3::new(0.6, 0.0, 0.8),
            V3::new(0.36, -0.48, -0.8),
        ] {
            let b = Basis::of(n, V3::ZERO);
            assert!((b.x.cross(b.y) - n).length() < 1e-12, "{n:?}");
            assert!(b.x.z == 0.0);
        }
        // 5.2: world +X for a horizontal plane.
        assert_eq!(Basis::of(V3::Z, V3::ZERO).x, V3::X);
        let b = Basis::of(V3::Z, V3::new(1.0, 2.0, 3.0));
        assert_eq!(b.project(V3::new(4.0, 6.0, 3.0)), V2::new(3.0, 4.0));
    }
}
