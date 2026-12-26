//! Work package: foundation. Every tolerance the kernel uses, in one place. The first group is the budget of 2.1 and 5.2,
//! defined in `orbit-base` because the checker needs it too; the second is private to the kernel's own numerics.

pub use crate::num::{FP_BOUND, MIN_FEATURE, RES, TOL, T_IN, T_ON, T_SEP, T_VTX, WORLD_MAX};

/// Two unit normals are parallel when they differ by no more than this (5.2, "coplanar faces").
pub const PARALLEL: f64 = 1.0e-9;

/// How far the length of a "unit" normal may be from one.
pub const UNIT: f64 = 1.0e-9;

/// Three planes meet in a point when the determinant of their normals is at least this. An `f64` solution is off by
/// about 2e-12 m over the determinant, so above it the solution is far better than the lattice.
pub const DET_MIN: f64 = 1.0e-5;

/// A crossing of an edge by a plane is taken from `meet` only when that point is this close to the line of the stored
/// edge. The line of two nearly parallel planes can run far from the edge between their faces, whose ends are within
/// `T_ON` of both; half of `T_VTX` leaves room for the edge's own error inside the bound of K1.
pub const MEET_DRIFT: f64 = T_VTX / 2.0;

/// The damping of the least-squares crossing that replaces `meet` where three planes are ill-conditioned.
pub const DAMPING: f64 = 1.0e-2;

/// The classification widths a split tries in turn. The first is the rule of 5.2; the others are used only when the
/// first leaves a child that is not a closed polytope or not sound, and the last is the bound K1 allows a vertex anyway.
pub const SPLIT_WIDTHS: [f64; 4] = [T_ON, 2.0 * T_ON, 4.0 * T_ON, T_VTX - FP_BOUND];

/// How deep a construction tree may be nested. Evaluating it recurses, and a tree of any depth must give an error at worst,
/// not run out of stack: a level takes under 2 kB in a debug build, and a thread has 2 MB.
pub const SHAPE_DEPTH: u32 = 256;

/// The most vertices a convex plan piece may have before it becomes several cells: rings and planes are indexed by `u16`.
pub const RING_MAX: usize = 256;

/// Two opposite faces whose angle has at most this sine are in contact in the part of them that is within `TOL` of both
/// planes.
pub const CONTACT_SKEW: f64 = 1.0e-2;

/// Faces that lean further from each other, up to this sine (2.56 degrees), are in contact only when everything they have in
/// common is within `TOL`: a face a few millimetres wide on a slight fall. Of wider ones that is a strip along an edge, which
/// is no face of either. The checker calls no faces back to back beyond a cosine of 0.999, which is a hair more.
pub const CONTACT_LEAN: f64 = 4.471e-2;

/// How far a vertex may be from an edge or a face boundary and still be taken to lie on it when the skin is made. A cut
/// leaves vertices up to `T_ON` off an edge they are on, and the lattice a step or two more. The spec's `T_IN` is six
/// times as much, and two cuts that a body tells apart, more than `T_ON` from one another, would run into one.
pub const T_LIE: f64 = 5.0 * RES;
