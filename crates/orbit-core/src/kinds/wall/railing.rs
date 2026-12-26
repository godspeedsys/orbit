//! Work package: Walls and openings. Implements `railing` (8.2): a guard along a path, of posts, a rail over them and an
//! infill between them.
//!
//! The posts stand on the floor, or on the head of a low wall that the railing runs over, and carry the rail, which goes
//! through over them from joint to joint. At its ends a railing has a post against what it meets, and at a corner of its path
//! one post fills the corner. The infill leaves no opening wider than [`GAP`].
//!
//! Only the rail at the top is of role `rail`: the checker measures the height of a guard at every cell of that role (12.3).
//! The bars of `infill: rails` are balusters that lie down, and are of role `baluster`.
//!
//! The joints are solved with the class [`JoinClass::Railing`](super::joints::JoinClass), so a railing yields to all else.

use super::members::{FaceId, PathMember};
use super::runs::{across, common, piece, stretches, Stop, Stretch};
use crate::diag::codes;
use crate::eval::{Anchor, HostForm};
use crate::ids::{MaterialId, Sym};
use crate::kernel::{settle, Cell, Solid};
use crate::kinds::opening::{range, say, Refusal};
use crate::kinds::stair::plan::to_world;
use crate::kinds::stair::rail::RailRun;
use crate::kinds::{Catalog, MemberJoints, MemberSeg, Part, PlanMember};
use crate::num::{Frame, Plane, MIN_FEATURE, TOL, T_ON};
use crate::units::ceil_int;
use crate::value::Path2;

/// Adds what this file defines to the catalogue (15.2). Nothing yet: the kind needs the engine it is bound to.
pub fn register(cat: &mut Catalog) {}

/// "Posts 40 mm square" (8.2). The rail is as wide and as high.
pub const POST: f64 = 0.040;

/// "Balusters 12 mm", and never thinner: the area a bar of this size stands on is well over what a support needs (7.7).
pub const BALUSTER: f64 = 0.012;

/// The clear opening between two members of the infill, and between one and a post, the floor or the rail: "at most 100 mm
/// clear" (7.7), which is under the 4 in of `stair.gap.max` in every profile of the rule registry.
pub const GAP: f64 = 0.100;

/// What there is between the posts (8.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Infill {
    /// upright bars
    Balusters,
    /// level bars
    Rails,
    /// a sheet
    Panel,
    None,
}

impl Infill {
    pub const ALL: [Infill; 4] = [
        Infill::Balusters,
        Infill::Rails,
        Infill::Panel,
        Infill::None,
    ];

    /// The word as it is written in OIL.
    pub fn name(self) -> &'static str {
        match self {
            Infill::Balusters => "balusters",
            Infill::Rails => "rails",
            Infill::Panel => "panel",
            Infill::None => "none",
        }
    }

    pub fn from_word(word: &str) -> Option<Infill> {
        Infill::ALL.into_iter().find(|i| i.name() == word)
    }
}

/// The parameters of a railing (8.2).
#[derive(Clone, Copy, Debug)]
pub struct RailingSpec<'a> {
    /// [`POST`] thick; its top is that of the rail
    pub run: &'a PathMember,
    pub infill: Infill,
    /// the greatest distance between the middles of two posts
    pub post_spacing: f64,
}

impl<'a> RailingSpec<'a> {
    /// The height of a railing in the metric defaults of 8.2.
    pub const HEIGHT: f64 = 1.0;

    /// A railing with the metric defaults of 8.2.
    pub fn along(run: &'a PathMember) -> RailingSpec<'a> {
        RailingSpec {
            run,
            infill: Infill::Balusters,
            post_spacing: 1.2,
        }
    }
}

/// The members of a railing. There are none where walls take all of it: that is no fault.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct RailingSolid {
    /// tagged with their role, `post`, `rail`, `baluster` or `panel`, and as `part` with the segment they belong to
    pub cells: Vec<Cell>,
    /// what was too thin to keep (`N-SLIVER`)
    pub dropped: Vec<Cell>,
}

const POSTS: &str = "post";
const RAIL: &str = "rail";
const BAR: &str = "baluster";
const PANEL: &str = "panel";
const ROLES: [&str; 4] = [POSTS, RAIL, BAR, PANEL];

/// A part of a segment where the railing stands on one level.
#[derive(Clone, Copy, Debug)]
struct Zone {
    at: Stretch,
    foot: f64,
    head: f64,
}

/// The least number of members `thick` that leave no opening wider than [`GAP`] in a clear length, and their middles.
fn spread(from: f64, to: f64, thick: f64) -> Vec<f64> {
    let clear = to - from;
    let count = ceil_int((clear - GAP) / (GAP + thick)).max(0);
    let gap = (clear - thick * count as f64) / (count + 1) as f64;
    let middle = |i: i64| from + (gap + thick) * i as f64 + gap + thick / 2.0;
    (0..count).map(middle).collect()
}

/// Checks what the parameters say on their own, before the path is known to have room for them.
fn checked(spec: &RailingSpec) -> Result<(), Refusal> {
    let member = &spec.run.member;
    let low = POST + BALUSTER;
    range(
        "`post_spacing` of a railing",
        spec.post_spacing,
        2.0 * POST,
        f64::INFINITY,
    )?;
    let tops = member.segs.iter().map(|s| s.top.or(member.top));
    for top in tops {
        let height = top.map_or(0.0, |t| t - member.base);
        range("the height of a railing", height, low, f64::INFINITY)?;
    }
    let thin = |s: &&MemberSeg| s.left + s.right < BALUSTER;
    if let Some(s) = member.segs.iter().find(thin) {
        let message = format!(
            "a railing {} wide is thinner than its balusters, which are {}",
            say(s.left + s.right),
            say(BALUSTER)
        );
        return Err(Refusal::new(codes::E_THIN, message));
    }
    Ok(())
}

/// The members of a railing (8.2). `joints` are those of its member, and `others` the other railings it may make a corner
/// with. The member must have a stated top: a railing "keeps its height".
pub fn railing_solid(
    spec: &RailingSpec,
    joints: &MemberJoints,
    others: &[&PlanMember],
) -> Result<RailingSolid, Refusal> {
    checked(spec)?;
    let member = &spec.run.member;
    let mut runs: Vec<&PlanMember> = vec![member];
    runs.extend(others);
    let mut out = RailingSolid::default();
    for (i, seg) in member.segs.iter().enumerate() {
        let bands = joints.segs.get(i).map_or(&[][..], Vec::as_slice);
        let mut zones: Vec<Zone> = Vec::new();
        let mut cuts = Vec::new();
        // From the top down: the rail is what makes a railing, and what stands below another member has none.
        for (k, band) in bands.iter().enumerate().rev() {
            let (parts, mut regions) = stretches(seg, member.inst, band, &runs);
            cuts.append(&mut regions);
            if k + 1 == bands.len() {
                let zone = |at: Stretch| Zone {
                    at,
                    foot: band.z0,
                    head: band.z1,
                };
                zones = parts.into_iter().map(zone).collect();
            } else {
                zones = zones
                    .iter()
                    .flat_map(|z| lowered(z, &parts, [band.z0, band.z1]))
                    .collect();
            }
        }
        let mut cells = Vec::new();
        for zone in &zones {
            fill(spec, seg, zone, &mut cells);
        }
        for cut in &cuts {
            let less = |c: Cell| {
                let tag = c.tag.clone();
                let rest = Solid { cells: vec![c] }.subtract_region(cut).0;
                rest.cells.into_iter().map(move |c| c.stamped(&tag, 0))
            };
            cells = cells.into_iter().flat_map(less).collect();
        }
        for c in &mut cells {
            c.tag.inst = member.inst;
            c.tag.part = i as u16;
        }
        out.cells.append(&mut cells);
    }
    if out.cells.iter().any(Cell::is_sliver) {
        let settled = settle(out.cells);
        (out.cells, out.dropped) = (settled.cells, settled.dropped);
    }
    Ok(out)
}

/// A zone with the band below it: where that has room for the railing too it goes on down, and elsewhere it stays on the
/// head of what is there.
fn lowered(zone: &Zone, below: &[Stretch], [z0, z1]: [f64; 2]) -> Vec<Zone> {
    if (z1 - zone.foot).abs() > T_ON {
        return vec![*zone];
    }
    let mut down = common(&[zone.at], below);
    down.sort_by(|a, b| a.from.mid.total_cmp(&b.from.mid));
    let mut out = Vec::new();
    let mut from = zone.at.from;
    let high = |from: Stop, to: Stop| {
        // Less than a bar can stand on is left open: it is narrower than any gap.
        let wide = to.mid - from.mid >= BALUSTER;
        wide.then_some(Zone {
            at: Stretch { from, to },
            ..*zone
        })
    };
    for at in down {
        out.extend(high(from, at.from.beyond()));
        out.push(Zone {
            at,
            foot: z0,
            head: zone.head,
        });
        from = at.to.beyond();
    }
    out.extend(high(from, zone.at.to));
    out
}

/// The members in one zone.
fn fill(spec: &RailingSpec, seg: &MemberSeg, zone: &Zone, out: &mut Vec<Cell>) {
    let Stretch { from, to } = zone.at;
    let under = zone.head - POST;
    let mut put = |ends: [Plane; 2], role: &'static str, half: Option<f64>, z: [f64; 2]| {
        if let Some(mut cell) = piece(seg, ends, half, z) {
            cell.tag.role = Sym::from(role);
            out.push(cell);
        }
    };
    let whole = [from.plane, to.plane];
    put(whole, RAIL, None, [under.max(zone.foot), zone.head]);
    if under - zone.foot < BALUSTER {
        return;
    }
    let up = [zone.foot, under];
    let length = (seg.b - seg.a).length();
    // The faces of the two end posts that look into the zone.
    let first = from.post(POST, 0.0, 1.0);
    let last = to.post(POST, length, -1.0);
    if last - first < BALUSTER {
        return put(whole, POSTS, None, up);
    }
    put([from.plane, across(seg, first)], POSTS, None, up);
    put([across(seg, last).flipped(), to.plane], POSTS, None, up);
    // The posts in between, at equal distances from middle to middle.
    let (c0, c1) = (first - POST / 2.0, last + POST / 2.0);
    let spans = ceil_int((c1 - c0) / spec.post_spacing).max(1);
    let middle = |i: i64| c0 + (c1 - c0) * (i as f64 / spans as f64);
    let bar = BALUSTER.min(seg.left + seg.right) / 2.0;
    let mut left = first;
    for i in 1..=spans {
        let right = if i == spans {
            last
        } else {
            middle(i) - POST / 2.0
        };
        let between = |a: f64, b: f64| [across(seg, a).flipped(), across(seg, b)];
        match spec.infill {
            Infill::None => {}
            Infill::Balusters => {
                for m in spread(left, right, BALUSTER) {
                    put(between(m - bar, m + bar), BAR, Some(bar), up);
                }
            }
            Infill::Rails => {
                for m in spread(zone.foot, under, BALUSTER) {
                    put(between(left, right), BAR, Some(bar), [m - bar, m + bar]);
                }
            }
            Infill::Panel => put(between(left, right), PANEL, Some(bar), up),
        }
        if i < spans {
            put(between(right, right + POST), POSTS, None, up);
            left = right + POST;
        }
    }
}

impl RailingSolid {
    /// The cells of a role: `post`, `rail`, `baluster` or `panel`.
    pub fn role<'a>(&'a self, role: &'a str) -> impl Iterator<Item = &'a Cell> {
        self.cells.iter().filter(move |c| *c.tag.role == *role)
    }

    /// One part per segment and role, all of one material (4.8).
    pub fn parts(&self, material: MaterialId) -> Vec<Part> {
        let segs = self
            .cells
            .iter()
            .map(|c| c.tag.part)
            .max()
            .map_or(0, |m| m + 1);
        let mut out = Vec::new();
        for piece in 0..segs {
            for role in ROLES {
                let of = |c: &&Cell| c.tag.part == piece && *c.tag.role == *role;
                let cells: Vec<Cell> = self.cells.iter().filter(of).cloned().collect();
                if !cells.is_empty() {
                    out.push(Part {
                        solid: Solid { cells },
                        material,
                        role: role.into(),
                        piece,
                    });
                }
            }
        }
        out
    }
}

/// A face of a run as an anchor (4.3). Nothing is hosted in a railing.
pub fn face_anchor(run: &PathMember, face: FaceId, top: f64) -> Option<Anchor> {
    let anchor = run.face_anchor(face, top)?;
    Some(Anchor {
        host: HostForm::None,
        ..anchor
    })
}

/// The path of a guard that a stair has laid out round its well (7.7), from the stair's own frame to the world, with the
/// elevations of the floor and of its top. A `well_guard` is a railing along this path.
pub fn guard_path(run: &RailRun, frame: &Frame) -> Option<(Path2, [f64; 2])> {
    let first = run.path.first()?;
    // Only a guard on one floor is a railing; what follows a flight is a `stair_rail`.
    let level = |p: &crate::kinds::stair::rail::RailPoint| {
        (p.base - first.base).abs() <= TOL && (p.top - first.top).abs() <= TOL
    };
    if !run.path.iter().all(level) || first.top - first.base < MIN_FEATURE {
        return None;
    }
    let pts: Vec<_> = run.path.iter().map(|p| to_world(frame, p.at)).collect();
    let path = Path2 {
        fixed: vec![true; pts.len()],
        labels: vec![None; pts.len()],
        pts,
        closed: run.closed,
        ..Path2::default()
    };
    Some((path, [first.base, first.top]))
}
