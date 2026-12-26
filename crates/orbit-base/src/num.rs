//! Work package: foundation. Implements 2.1 (the numeric lattice, vectors, frames, boxes, planes) and the constants of
//! the tolerance budget of 5.2.

use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

use serde::{Deserialize, Serialize};

/// 2^-20 m, about 0.954 micrometres: the vertex lattice
pub const RES: f64 = 1.0 / 1_048_576.0;

/// kernel classification: a vertex is "on" a plane within this; the weld radius
pub const T_ON: f64 = 3.0 * RES;

/// after welding, every vertex is within this of each plane it lies on
pub const T_VTX: f64 = 16.0 * RES;

/// in-plane tolerance: on a segment, inside a polygon, covers, display ties
pub const T_IN: f64 = 32.0 * RES;

/// 61 micrometres: contact and proof tolerance
pub const TOL: f64 = 64.0 * RES;

/// 0.244 mm: smallest overlap reported as a collision
pub const T_SEP: f64 = 256.0 * RES;

/// 0.98 mm: no feature of a solid is narrower than this
pub const MIN_FEATURE: f64 = 1024.0 * RES;

/// 10 mm: plan ends this close to a wall-like member meet it (4.6)
pub const T_SNAP: f64 = 0.010;

/// 0.25 cm²: the smallest contact that counts (12.3)
pub const A_MIN: f64 = 0.25e-4;

/// bound on f64 error of one plane evaluation
pub const FP_BOUND: f64 = 1.0e-9;

/// |coordinate| limit in metres
pub const WORLD_MAX: f64 = 8192.0;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct V2 {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct V3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

/// lattice point; metres = k * RES, |k| <= 2^33
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
pub struct P3i(pub [i64; 3]);

/// orthonormal; right-handed except under a mirror (4.2)
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub origin: V3,
    pub x: V3,
    pub y: V3,
    pub z: V3,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rect2 {
    pub min: V2,
    pub max: V2,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Aabb {
    pub min: V3,
    pub max: V3,
}

/// unit normal; the plane is n·x = d; n points out of a cell
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plane {
    pub n: V3,
    pub d: f64,
}

impl V2 {
    pub const ZERO: V2 = V2 { x: 0.0, y: 0.0 };

    pub const fn new(x: f64, y: f64) -> V2 {
        V2 { x, y }
    }

    pub fn dot(self, o: V2) -> f64 {
        self.x * o.x + self.y * o.y
    }

    /// The z component of the 3D cross product: positive when `o` is counter-clockwise from `self`.
    pub fn cross(self, o: V2) -> f64 {
        self.x * o.y - self.y * o.x
    }

    pub fn length(self) -> f64 {
        self.dot(self).sqrt()
    }

    /// The unit vector along this one, or None for a vector with no direction.
    pub fn normalized(self) -> Option<V2> {
        let l = self.length();
        (l.is_finite() && l > 0.0).then(|| self / l)
    }

    /// Turned a quarter turn counter-clockwise: the left of a direction of travel.
    pub fn perp(self) -> V2 {
        V2::new(-self.y, self.x)
    }

    pub const fn with_z(self, z: f64) -> V3 {
        V3 {
            x: self.x,
            y: self.y,
            z,
        }
    }
}

impl V3 {
    pub const ZERO: V3 = V3 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    pub const X: V3 = V3 {
        x: 1.0,
        y: 0.0,
        z: 0.0,
    };
    pub const Y: V3 = V3 {
        x: 0.0,
        y: 1.0,
        z: 0.0,
    };
    pub const Z: V3 = V3 {
        x: 0.0,
        y: 0.0,
        z: 1.0,
    };

    pub const fn new(x: f64, y: f64, z: f64) -> V3 {
        V3 { x, y, z }
    }

    pub fn dot(self, o: V3) -> f64 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    pub fn cross(self, o: V3) -> V3 {
        V3::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }

    pub fn length(self) -> f64 {
        self.dot(self).sqrt()
    }

    /// The unit vector along this one, or None for a vector with no direction.
    pub fn normalized(self) -> Option<V3> {
        let l = self.length();
        (l.is_finite() && l > 0.0).then(|| self / l)
    }

    /// The plan part: plan tests drop the z coordinate (5.2).
    pub const fn xy(self) -> V2 {
        V2 {
            x: self.x,
            y: self.y,
        }
    }
}

macro_rules! vector_ops {
    ($t:ident, $($f:ident),+) => {
        impl Add for $t {
            type Output = $t;
            fn add(self, o: $t) -> $t {
                $t { $($f: self.$f + o.$f),+ }
            }
        }
        impl Sub for $t {
            type Output = $t;
            fn sub(self, o: $t) -> $t {
                $t { $($f: self.$f - o.$f),+ }
            }
        }
        impl AddAssign for $t {
            fn add_assign(&mut self, o: $t) {
                *self = *self + o;
            }
        }
        impl SubAssign for $t {
            fn sub_assign(&mut self, o: $t) {
                *self = *self - o;
            }
        }
        impl Neg for $t {
            type Output = $t;
            fn neg(self) -> $t {
                $t { $($f: -self.$f),+ }
            }
        }
        impl Mul<f64> for $t {
            type Output = $t;
            fn mul(self, k: f64) -> $t {
                $t { $($f: self.$f * k),+ }
            }
        }
        impl Div<f64> for $t {
            type Output = $t;
            fn div(self, k: f64) -> $t {
                $t { $($f: self.$f / k),+ }
            }
        }
    };
}
vector_ops!(V2, x, y);
vector_ops!(V3, x, y, z);

/// The lattice step nearest to a length in metres. A tie goes away from zero. `RES` is a power of two, so the division
/// is exact and the only rounding is the snap itself.
pub fn to_lattice(metres: f64) -> i64 {
    (metres / RES).round() as i64
}

/// The length in metres of a number of lattice steps: exact for every coordinate within `WORLD_MAX`.
pub fn from_lattice(steps: i64) -> f64 {
    steps as f64 * RES
}

impl P3i {
    /// The lattice point nearest to `p`: at most half a `RES` away in each coordinate.
    pub fn snap(p: V3) -> P3i {
        P3i([to_lattice(p.x), to_lattice(p.y), to_lattice(p.z)])
    }

    /// The position in metres: exact.
    pub fn to_v3(self) -> V3 {
        let [x, y, z] = self.0;
        V3::new(from_lattice(x), from_lattice(y), from_lattice(z))
    }

    /// The Chebyshev distance in lattice steps: the measure of "same vertex" (5.2).
    pub fn chebyshev(self, o: P3i) -> u64 {
        let ([ax, ay, az], [bx, by, bz]) = (self.0, o.0);
        ax.abs_diff(bx).max(ay.abs_diff(by)).max(az.abs_diff(bz))
    }

    /// Whether every coordinate is within `WORLD_MAX`.
    pub fn in_world(self) -> bool {
        let max = to_lattice(WORLD_MAX).unsigned_abs();
        self.0.iter().all(|c| c.unsigned_abs() <= max)
    }
}

impl Frame {
    /// The world frame: x to plan east, y to plan north, z up.
    pub const WORLD: Frame = Frame {
        origin: V3::ZERO,
        x: V3::X,
        y: V3::Y,
        z: V3::Z,
    };

    /// A point given in this frame, in the frame this one is expressed in.
    pub fn point(&self, p: V3) -> V3 {
        self.origin + self.vector(p)
    }

    /// An offset given along this frame's axes, in the frame this one is expressed in.
    pub fn vector(&self, v: V3) -> V3 {
        self.x * v.x + self.y * v.y + self.z * v.z
    }

    /// The inverse of `point`. The axes are orthonormal, so this holds for a reflection too.
    pub fn local_point(&self, p: V3) -> V3 {
        self.local_vector(p - self.origin)
    }

    /// The inverse of `vector`.
    pub fn local_vector(&self, v: V3) -> V3 {
        V3::new(v.dot(self.x), v.dot(self.y), v.dot(self.z))
    }

    /// `self ∘ inner`: a frame expressed in this one, in the frame this one is expressed in (2.5).
    pub fn compose(&self, inner: &Frame) -> Frame {
        Frame {
            origin: self.point(inner.origin),
            x: self.vector(inner.x),
            y: self.vector(inner.y),
            z: self.vector(inner.z),
        }
    }

    /// Whether the frame is left-handed, which happens only under a mirror (4.2).
    pub fn is_reflection(&self) -> bool {
        self.x.cross(self.y).dot(self.z) < 0.0
    }
}

impl Default for Frame {
    fn default() -> Frame {
        Frame::WORLD
    }
}

impl Rect2 {
    /// The rectangle that holds nothing: the start of a union. Its bounds are infinite, which JSON cannot carry, so it is
    /// not a `Default` and never belongs in a value that is written out.
    pub const EMPTY: Rect2 = Rect2 {
        min: V2 {
            x: f64::INFINITY,
            y: f64::INFINITY,
        },
        max: V2 {
            x: f64::NEG_INFINITY,
            y: f64::NEG_INFINITY,
        },
    };

    pub fn from_points(pts: impl IntoIterator<Item = V2>) -> Rect2 {
        pts.into_iter()
            .fold(Rect2::EMPTY, |r, p| r.union(&Rect2 { min: p, max: p }))
    }

    pub fn is_empty(&self) -> bool {
        self.min.x > self.max.x || self.min.y > self.max.y
    }

    pub fn union(&self, o: &Rect2) -> Rect2 {
        Rect2 {
            min: V2::new(self.min.x.min(o.min.x), self.min.y.min(o.min.y)),
            max: V2::new(self.max.x.max(o.max.x), self.max.y.max(o.max.y)),
        }
    }

    pub fn size(&self) -> V2 {
        self.max - self.min
    }

    pub fn center(&self) -> V2 {
        (self.min + self.max) * 0.5
    }
}

impl Aabb {
    /// The box that holds nothing: the start of a union. Its bounds are infinite, which JSON cannot carry, so it is not a
    /// `Default` and never belongs in a value that is written out.
    pub const EMPTY: Aabb = Aabb {
        min: V3 {
            x: f64::INFINITY,
            y: f64::INFINITY,
            z: f64::INFINITY,
        },
        max: V3 {
            x: f64::NEG_INFINITY,
            y: f64::NEG_INFINITY,
            z: f64::NEG_INFINITY,
        },
    };

    pub fn from_points(pts: impl IntoIterator<Item = V3>) -> Aabb {
        pts.into_iter()
            .fold(Aabb::EMPTY, |b, p| b.union(&Aabb { min: p, max: p }))
    }

    pub fn is_empty(&self) -> bool {
        self.min.x > self.max.x || self.min.y > self.max.y || self.min.z > self.max.z
    }

    pub fn union(&self, o: &Aabb) -> Aabb {
        Aabb {
            min: V3::new(
                self.min.x.min(o.min.x),
                self.min.y.min(o.min.y),
                self.min.z.min(o.min.z),
            ),
            max: V3::new(
                self.max.x.max(o.max.x),
                self.max.y.max(o.max.y),
                self.max.z.max(o.max.z),
            ),
        }
    }

    /// The box moved outward by `d` on every side.
    pub fn grown(&self, d: f64) -> Aabb {
        let d = V3::new(d, d, d);
        Aabb {
            min: self.min - d,
            max: self.max + d,
        }
    }

    /// Whether the two closed boxes share a point.
    pub fn overlaps(&self, o: &Aabb) -> bool {
        self.min.x <= o.max.x
            && o.min.x <= self.max.x
            && self.min.y <= o.max.y
            && o.min.y <= self.max.y
            && self.min.z <= o.max.z
            && o.min.z <= self.max.z
    }

    pub fn size(&self) -> V3 {
        self.max - self.min
    }

    pub fn center(&self) -> V3 {
        (self.min + self.max) * 0.5
    }
}

impl Plane {
    /// The plane through `p` with unit normal `n`.
    pub fn through(p: V3, n: V3) -> Plane {
        Plane { n, d: n.dot(p) }
    }

    /// `n·p − d`: positive on the side the normal points to.
    pub fn distance(&self, p: V3) -> f64 {
        self.n.dot(p) - self.d
    }

    /// The same plane seen from the other side.
    pub fn flipped(&self) -> Plane {
        Plane {
            n: -self.n,
            d: -self.d,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn the_tolerance_budget_closes() {
        // 2.1: each stage's error fits inside the next stage's tolerance.
        assert!(T_ON + 3f64.sqrt() * 2.0 * T_ON <= T_VTX);
        assert!(2.0 * T_VTX <= T_IN);
        assert_eq!(T_IN, TOL / 2.0);
        assert!(TOL < T_SEP / 2.0);
        assert!(T_SEP < MIN_FEATURE / 2.0);
        assert_eq!(RES, 2f64.powi(-20));
    }

    #[test]
    fn the_world_fits_the_lattice() {
        assert_eq!(to_lattice(WORLD_MAX), 1i64 << 33);
        assert_eq!(from_lattice(1i64 << 33), WORLD_MAX);
        let corner = P3i::snap(V3::new(WORLD_MAX, -WORLD_MAX, 0.0));
        assert!(corner.in_world());
        assert!(!P3i([(1i64 << 33) + 1, 0, 0]).in_world());
        assert!(!P3i([i64::MIN, 0, 0]).in_world());
    }

    #[test]
    fn snapping_rounds_to_the_nearest_step() {
        assert_eq!(to_lattice(1.0), 1 << 20);
        assert_eq!(to_lattice(RES * 0.49), 0);
        assert_eq!(to_lattice(RES * 0.5), 1);
        assert_eq!(to_lattice(-RES * 0.5), -1);
        assert_eq!(to_lattice(-RES * 0.49), 0);
        assert_eq!(P3i([1, 2, 3]).chebyshev(P3i([4, 0, 3])), 3);
    }

    #[test]
    fn frames_compose_and_invert() {
        // A quarter turn to the left at (1, 2, 3).
        let f = Frame {
            origin: V3::new(1.0, 2.0, 3.0),
            x: V3::Y,
            y: -V3::X,
            z: V3::Z,
        };
        assert_eq!(f.point(V3::X), V3::new(1.0, 3.0, 3.0));
        assert_eq!(
            f.local_point(f.point(V3::new(4.0, 5.0, 6.0))),
            V3::new(4.0, 5.0, 6.0)
        );
        assert_eq!(Frame::WORLD.compose(&f), f);
        assert_eq!(f.compose(&Frame::WORLD), f);
        assert_eq!(f.compose(&f).point(V3::X), f.point(f.point(V3::X)));
        assert!(!f.is_reflection());
        assert!(Frame { x: -f.x, ..f }.is_reflection());
    }

    #[test]
    fn boxes_and_planes() {
        let b = Aabb::from_points([V3::ZERO, V3::new(2.0, 4.0, 6.0)]);
        assert_eq!(b.center(), V3::new(1.0, 2.0, 3.0));
        assert!(Aabb::EMPTY.is_empty() && !b.is_empty());
        assert!(!Aabb::EMPTY.overlaps(&b));
        let c = Aabb {
            min: V3::new(2.5, 0.0, 0.0),
            max: V3::new(3.0, 1.0, 1.0),
        };
        assert!(!b.overlaps(&c) && b.grown(0.5).overlaps(&c));
        let r = Rect2::from_points([V2::new(3.0, 1.0), V2::new(1.0, 5.0)]);
        assert_eq!(
            (r.size(), r.center()),
            (V2::new(2.0, 4.0), V2::new(2.0, 3.0))
        );

        let p = Plane::through(V3::new(0.0, 0.0, 2.0), V3::Z);
        assert_eq!(p.distance(V3::new(9.0, 9.0, 5.0)), 3.0);
        assert_eq!(p.flipped().distance(V3::new(9.0, 9.0, 5.0)), -3.0);
        assert_eq!(V3::X.cross(V3::Y), V3::Z);
        assert_eq!(V2::new(1.0, 0.0).perp(), V2::new(0.0, 1.0));
        assert_eq!(V3::ZERO.normalized(), None);
        assert_eq!(V3::new(0.0, 0.0, 5.0).normalized(), Some(V3::Z));
    }

    proptest! {
        #[test]
        fn lattice_points_survive_the_round_trip(k in -(1i64 << 33)..=(1i64 << 33)) {
            prop_assert_eq!(to_lattice(from_lattice(k)), k);
        }

        #[test]
        fn a_snap_moves_a_point_by_at_most_half_a_step(x in -WORLD_MAX..WORLD_MAX) {
            prop_assert!((from_lattice(to_lattice(x)) - x).abs() <= RES / 2.0);
        }
    }
}
