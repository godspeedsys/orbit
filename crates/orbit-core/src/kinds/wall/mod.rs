//! Work package: Walls and openings. Implements the solid of a wall (4.5, 4.6, 6.6, 8.2): what its joints leave of each
//! segment, capped by what covers it, with the finishes of its two faces.
//!
//! Everything here is a pure function. A binder makes the member ([`members::PathMember`]), asks [`tall_top`] how high the
//! bands of a covered wall have to go, solves the joints with that ([`joints::Jointed::built`]) and calls [`wall_solid`].

pub mod joints;
pub mod members;
pub mod parapet;
pub mod railing;
pub(in crate::kinds) mod runs;
pub mod wing;

use self::joints::band_finished;
use self::members::{diag, direction, face_plane, PathMember, WallSide};
use crate::diag::{codes, Diag, Severity};
use crate::ids::MaterialId;
use crate::kernel::{settle, Cell, ConvexRegion, Solid};
use crate::kinds::{Catalog, JointBand, MemberJoints, PlanMember};
use crate::num::{Plane, T_ON, V2, V3};

/// Adds what this directory defines to the catalogue (15.2): the kinds of this file, then those of its other files.
pub fn register(cat: &mut Catalog) {
    members::register(cat);
    joints::register(cat);
    wing::register(cat);
    parapet::register(cat);
    railing::register(cat);
}

/// The greatest thickness a wall may have (8.2), and so how far past its strip a joint may take one.
const THICKEST: f64 = 1.5;

/// A plane whose normal rises by less than this bounds a cover in plan and not from above.
const UPRIGHT: f64 = 1.0e-9;

/// What the solid of a wall is made from.
#[derive(Clone, Copy, Debug)]
pub struct WallShape<'a> {
    pub member: &'a PlanMember,
    /// where each segment ends, band by band. For a covered wall the bands go up to [`tall_top`]
    pub joints: &'a MemberJoints,
    /// the nominal top of each segment ([`members::seg_tops`])
    pub tops: &'a [f64],
    /// what lies under the covers, as convex regions that may overlap: the vertical planes round a piece of the cover's plan
    /// and the planes of its underside (`roof::assembly::under_region`). Empty for a wall without a cover
    pub cover: &'a [ConvexRegion],
    /// the finish of the faces to the right of travel: `outside` (4.8)
    pub outside: Option<MaterialId>,
    /// and of those to the left
    pub inside: Option<MaterialId>,
}

/// The shell of a wall, all of role `core`.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct WallSolid {
    /// the cells of each segment of the path
    pub segs: Vec<Solid>,
    /// what was too thin to keep (`N-SLIVER`)
    pub dropped: Vec<Cell>,
    /// the segments that run out from under a cover and keep their own top there (`W-CAP-PARTIAL`)
    pub partial: Vec<usize>,
}

impl WallSolid {
    pub fn cells(&self) -> impl Iterator<Item = &Cell> {
        self.segs.iter().flat_map(|s| &s.cells)
    }

    pub fn volume(&self) -> f64 {
        self.segs.iter().map(Solid::volume).sum()
    }

    /// `W-CAP-PARTIAL`: which segments a cover trims over a part of their length only. The caller adds the subject.
    pub fn partial_cover(&self, wall: &PathMember) -> Option<Diag> {
        let names = self
            .partial
            .iter()
            .map(|i| format!("`{}`", wall.edge_name(*i)));
        let names: Vec<String> = names.collect();
        (!names.is_empty()).then(|| {
            let message = format!(
                "the cover over the wall ends part of the way along {}: beyond it the wall keeps its own top",
                names.join(", ")
            );
            diag(codes::W_CAP_PARTIAL, Severity::Warning, message)
        })
    }
}

fn top_of(tops: &[f64], member: &PlanMember, seg: usize) -> f64 {
    let stated = tops.get(seg).or(tops.last()).copied();
    stated.or(member.top).unwrap_or(member.base)
}

/// The vertical planes of a cover region: its plan.
fn plan_of(cover: &ConvexRegion) -> ConvexRegion {
    let upright = cover.planes.iter().filter(|p| p.n.z.abs() <= UPRIGHT);
    ConvexRegion {
        planes: upright.copied().collect(),
    }
}

/// How high the bands of a covered wall have to go: "the highest point of the cover's underside over the block's footprint"
/// (4.5), or its own nominal top where that is higher. Along the wall it looks as far past the strip as a joint may take it.
pub fn tall_top(member: &PlanMember, tops: &[f64], cover: &[ConvexRegion]) -> f64 {
    let mut out = member.base;
    for (i, seg) in member.segs.iter().enumerate() {
        out = out.max(top_of(tops, member, i));
        let u = direction(seg);
        let square = |at: V2, n: V2| Plane::through((at + n * THICKEST).with_z(0.0), n.with_z(0.0));
        let round = [
            face_plane(seg, WallSide::Right),
            face_plane(seg, WallSide::Left),
            square(seg.a, -u),
            square(seg.b, u),
            Plane::through(V3::Z * member.base, -V3::Z),
        ];
        for region in cover {
            let planes: Vec<Plane> = round.iter().chain(&region.planes).copied().collect();
            if let Some(cell) = Cell::from_planes(&planes) {
                out = out.max(cell.aabb().max.z);
            }
        }
    }
    out
}

/// The shell of a wall (4.5, 6.6):
///
/// ```text
/// Shell = ( Tall ∩ ⋃ Cover )  ∪  ( Envelope \ prism( plan(⋃ Cover) ) )
/// ```
///
/// Without a cover that is what the joints leave of each segment up to its nominal top. Several covers are made disjoint by
/// peeling, in the order given, so under one convex cover each band of a segment stays one convex cell.
pub fn wall_solid(shape: &WallShape) -> WallSolid {
    let member = shape.member;
    let mut out = WallSolid::default();
    for (i, seg) in member.segs.iter().enumerate() {
        let top = Plane::through(V3::Z * top_of(shape.tops, member, i), V3::Z);
        let below = ConvexRegion { planes: vec![top] };
        let bands = shape.joints.segs.get(i).map_or(&[][..], Vec::as_slice);
        let (mut under, mut beyond) = (Vec::new(), Vec::new());
        for band in bands {
            let mut rest = band_finished(seg, band, finishes(shape, i, band));
            for region in shape.cover {
                let (kept, removed) = rest.subtract_region(region);
                under.extend(removed.cells);
                rest = kept;
            }
            for region in shape.cover {
                rest = rest.subtract_region(&plan_of(region)).0;
            }
            // Without this a wall that ends at its nominal top would be cut there again, by the same plane.
            let tall = band.z1 > top.d + T_ON;
            beyond.extend(if tall { rest.clip(&below) } else { rest }.cells);
        }
        if !under.is_empty() && beyond.iter().any(|c| !c.is_sliver()) {
            out.partial.push(i);
        }
        under.append(&mut beyond);
        let settled = settle(under);
        out.segs.push(Solid {
            cells: settled.cells,
        });
        out.dropped.extend(settled.dropped);
    }
    out
}

/// The finishes of the faces of a band: right, left, start, end. An end that carries on a face of another segment of the
/// same wall, as over the corner with a lower one, is finished like that face; every other end is bare.
fn finishes(shape: &WallShape, i: usize, band: &JointBand) -> [Option<MaterialId>; 4] {
    let sides = [
        (WallSide::Right, shape.outside),
        (WallSide::Left, shape.inside),
    ];
    let end = |cut: &Option<(Plane, _)>| {
        let (plane, _) = cut.as_ref()?;
        let others = shape
            .member
            .segs
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i);
        others
            .flat_map(|(_, s)| sides.map(|(side, finish)| (face_plane(s, side), finish)))
            .find(|(f, _)| f.n.dot(plane.n) > 1.0 - 1.0e-9 && (f.d - plane.d).abs() <= T_ON)
            .and_then(|(_, finish)| finish)
    };
    [
        shape.outside,
        shape.inside,
        end(&band.start),
        end(&band.end),
    ]
}
