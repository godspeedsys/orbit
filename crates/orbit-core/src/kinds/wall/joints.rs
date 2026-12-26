//! Work package: Walls and openings. Implements the joint solver: mitres, butts and crossings by height band (4.6).
//!
//! The solver works on [`PlanMember`]s and resolved tops alone. For a segment and a height band it finds
//!
//! 1. how far the segment **reaches** at each end: the plane of the path's own corner, the face an end was given on, the
//!    mitre with a member of equal rank, the far face of a member it outranks (so that the corner between them closes),
//!    or, at a free end, square across the end of the path;
//! 2. what members of higher rank **take** out of that: all that they build, so two members never share volume. What is
//!    left past the member an end butts against, and does not hang together with the rest, is not built;
//! 3. the least that says so: the plane of the face that is met as `start` or `end` wherever one plane does, and `gaps`
//!    for the rest.
//!
//! **What a [`JointBand`] means.** The segment is what lies between its two face planes ([`face_plane`]), from `z0` to
//! `z1`, behind the planes `start` and `end`, whose normals point out of the segment, less every region of `gaps`. A
//! `start` or `end` that is `None` is a free end, square across the path at the segment's `a` or `b`. [`band_solid`] builds
//! exactly this. A segment has no band where another member takes all of it.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use super::members::{diag, direction, face_plane, is_straight, WallSide, SIN_STRAIGHT};
use crate::diag::{codes, Diag, Severity};
use crate::ids::{InstId, MaterialId};
use crate::kernel::path::off_segment;
use crate::kernel::poly::{clip_ring, pairs, ring_area, ring_width};
use crate::kernel::{Cell, ConvexRegion, FaceOrigin, Solid};
use crate::kinds::{Catalog, JointBand, MemberJoints, MemberSeg, PlanMember};
use crate::num::{Plane, MIN_FEATURE, T_IN, T_ON, T_SNAP, V2, V3, WORLD_MAX};
use crate::units::message_millimetres;

/// Puts the joint solver in `cat.solvers.joints`, in place of the stub (15.2). Nothing yet: the solver is a pure function
/// until the engine it is bound to is there.
pub fn register(cat: &mut Catalog) {}

/// Two walls whose lines make less than this angle (its sine) do not run through one another at an end: the thinner one
/// butts the end of the thicker, as collinear ones do. 45 degrees.
const SIN_STEEP: f64 = std::f64::consts::FRAC_1_SQRT_2 - 1.0e-9;

/// What a member is when it is ranked: a mass is no wall and has no joints of its own, so whatever meets it yields, and
/// "`glazing`, `parapet` and `railing` always come after every wall, in that order among themselves" (4.6 rule 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum JoinClass {
    Mass,
    Wall,
    Glazing,
    Parapet,
    Railing,
}

/// The face an end of a path was given on (`Path2::ends`, 4.3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EndFace {
    pub owner: InstId,
    /// the plane of the face, its normal out of the owner: the z of the anchor's frame
    pub plane: Plane,
}

/// A member with what the joints need to know beside it.
#[derive(Clone, Debug)]
pub struct Jointed<'a> {
    pub member: &'a PlanMember,
    pub class: JoinClass,
    /// the resolved nominal top of each segment (4.5), or of the mass. A missing one is the member's own top
    pub tops: Vec<f64>,
    /// the height the member is built to where a roof or a floor over it trims it (`Tall`, 4.5): its joints go on up to
    /// there. Rank and mitres go by the nominal tops
    pub built: Option<f64>,
    pub ends: [Option<EndFace>; 2],
}

/// `N-WALL-CROSS`: a wall drawn through another, and what the one that is split lost.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crossing {
    pub split: InstId,
    pub by: InstId,
    /// in cubic metres
    pub volume: f64,
}

impl Crossing {
    /// The caller adds the subject and the location.
    pub fn note(&self, by: &str) -> Diag {
        diag(
            codes::N_WALL_CROSS,
            Severity::Note,
            format!(
                "`{by}` runs through this wall, which loses {:.3} m³ to it",
                self.volume
            ),
        )
    }
}

/// Where the wall an end misses lies from that end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Miss {
    /// in front of it: the end stops short
    Ahead,
    /// behind it: the path went through the wall and stops just past it
    Past,
    /// to one side of it
    Beside,
}

/// `W-WALL-NEAR`: an end "between 10 mm and one thickness away" from the footprint of a wall it does not meet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NearWall {
    /// 0: the start of the path; 1: its end
    pub end: usize,
    pub other: InstId,
    /// the segment of the other member, and the face that `to <face>` would name: the one the path runs into, or the
    /// one it stops in front of. None for a mass, and where that is an end or a corner of the other wall
    pub face: Option<(usize, WallSide)>,
    /// from the end of the path to the other's nominal footprint
    pub gap: f64,
    pub miss: Miss,
    /// the gap is the other wall's thickness: with its body on the other side of its path the two would meet
    pub justify: bool,
}

impl NearWall {
    /// The caller adds the subject, the location and the fix.
    pub fn warning(&self, other: &str) -> Diag {
        let end = if self.end == 0 { "start" } else { "end" };
        let gap = message_millimetres(self.gap);
        let mut message = match self.miss {
            Miss::Ahead => format!("the {end} of this wall stops {gap} short of `{other}`"),
            Miss::Past => format!("the {end} of this wall goes {gap} past `{other}`"),
            Miss::Beside => {
                format!("the {end} of this wall is {gap} from `{other}` and does not meet it")
            }
        };
        if self.justify {
            message.push_str(
                ", which is just its thickness: is its body on the wrong side of its path?",
            );
        }
        diag(codes::W_WALL_NEAR, Severity::Warning, message)
    }
}

/// A segment, or a convex piece of a mass.
struct Piece {
    member: usize,
    seg: usize,
    class: JoinClass,
    base: f64,
    /// the nominal top
    top: f64,
    /// the height it is built to
    high: f64,
    /// the nominal footprint
    plan: Vec<V2>,
    /// the two face planes, or all the sides of a mass
    sides: Vec<Plane>,
    run: Option<Run>,
}

/// The path edge of a segment. Its ends are numbered 0 and 1.
struct Run {
    ends: [V2; 2],
    u: V2,
    left: f64,
    right: f64,
    /// the segment of the same path that goes on at each end; None at an end of the path
    mates: [Option<usize>; 2],
    /// the plane of the corner with it, its normal out of this segment
    corners: [Option<Plane>; 2],
    given: [Option<EndFace>; 2],
}

impl Run {
    /// Out of the segment at an end.
    fn way(&self, e: usize) -> V2 {
        if e == 0 {
            -self.u
        } else {
            self.u
        }
    }

    fn end(&self, e: usize) -> V2 {
        let [a, b] = self.ends;
        if e == 0 {
            a
        } else {
            b
        }
    }

    /// Whether an end is an end of the path.
    fn is_end(&self, e: usize) -> bool {
        self.mate(e).is_none()
    }

    fn mate(&self, e: usize) -> Option<usize> {
        self.mates.get(e).copied().flatten()
    }

    fn given(&self, e: usize) -> Option<EndFace> {
        self.given.get(e).copied().flatten()
    }

    fn thickness(&self) -> f64 {
        self.left + self.right
    }

    /// A line along the segment: the path, moved to its left, from the end `e`.
    fn line(&self, e: usize, off: f64) -> V2 {
        self.end(e) + self.u.perp() * off
    }

    /// The middle of the body at an end.
    fn middle(&self, e: usize) -> V2 {
        self.line(e, (self.left - self.right) / 2.0)
    }

    /// The path square across at an end, `by` further on.
    fn square(&self, e: usize, by: f64) -> Plane {
        let way = self.way(e);
        Plane {
            n: way.with_z(0.0),
            d: way.dot(self.end(e)) + by,
        }
    }
}

/// How a segment stands to another member's segment or mass that it meets, crosses or turns inside.
#[derive(Clone, Copy)]
struct Link {
    to: usize,
    /// which ends of this path meet the other
    meets: [bool; 2],
    /// which ends of the other's path meet this one
    met: [bool; 2],
}

impl Link {
    fn meets(&self, e: usize) -> bool {
        self.meets.get(e).copied().unwrap_or(false)
    }
}

/// The plane an end is cut by, its normal out of the segment, and what is there.
#[derive(Clone, Copy)]
struct Cut {
    plane: Plane,
    met: Option<InstId>,
}

/// What is known so far of the pieces in one band. Every piece has one shape there, whoever asks.
#[derive(Default)]
struct Memo {
    reaches: BTreeMap<usize, Option<[Cut; 2]>>,
    shapes: BTreeMap<usize, Option<Rc<Shape>>>,
    /// what is being worked out
    reaching: BTreeSet<usize>,
    shaping: BTreeSet<usize>,
    /// Something was asked for while it was being worked out. Only faces that ends were given on can make members outrank
    /// each other in a circle. Then the one asked for first counts as not there for the others, so that what was found
    /// depends on who asked.
    looped: bool,
}

/// What is built of a segment in a band.
struct Shape {
    reach: [Cut; 2],
    /// all that lies between its faces and its reach
    body: Ring,
    /// who takes something of it, the highest first, and the convex regions they take
    over: Vec<Link>,
    taken: Vec<(usize, Vec<Plane>)>,
    /// what is left, in convex pieces
    kept: Vec<Ring>,
    /// and what is not built although nobody takes it
    left: Vec<Ring>,
}

/// A convex polygon at z = 0, counter-clockwise.
type Ring = Vec<V3>;
type Range = (f64, f64);

/// The members round a joint, and which of their segments meet. Section 4.6.
///
/// The members are given in document order, which breaks ties. For the joints of one member it is enough to give the
/// members whose footprints come within one thickness of its own, and those near these: how far a neighbour reaches may
/// depend on what it meets in turn. Members further away change nothing.
pub struct Junctions<'a> {
    members: &'a [Jointed<'a>],
    pieces: Vec<Piece>,
    links: Vec<Vec<Link>>,
    /// by the bits of the two ends of a band
    known: RefCell<BTreeMap<(u64, u64), Memo>>,
}

impl<'a> Junctions<'a> {
    pub fn new(members: &'a [Jointed<'a>]) -> Junctions<'a> {
        let mut pieces = Vec::new();
        for (m, j) in members.iter().enumerate() {
            pieces_of(m, j, &mut pieces);
        }
        let mut out = Junctions {
            members,
            links: pieces.iter().map(|_| Vec::new()).collect(),
            pieces,
            known: RefCell::default(),
        };
        out.link();
        out
    }

    fn inst(&self, p: usize) -> InstId {
        let member = self.pieces.get(p).and_then(|p| self.members.get(p.member));
        member.map_or(InstId(0), |m| m.member.inst)
    }

    fn run(&self, p: usize) -> Option<&Run> {
        self.pieces.get(p)?.run.as_ref()
    }

    fn links_of(&self, p: usize) -> &[Link] {
        self.links.get(p).map_or(&[], Vec::as_slice)
    }

    // ---- What meets what ----

    fn link(&mut self) {
        for p in 0..self.pieces.len() {
            for q in p + 1..self.pieces.len() {
                if let Some((there, back)) = self.relation(p, q) {
                    self.add(p, q, there, back);
                }
            }
        }
        // A wall that meets one leg of a corner may lie across the joint of the two: then it has to do with both.
        for _ in 0..2 {
            let mut more = Vec::new();
            for p in 0..self.pieces.len() {
                for l in self.links_of(p) {
                    let Some(run) = self.run(l.to) else { continue };
                    for e in 0..2 {
                        let Some(mate) = run.mate(e) else { continue };
                        if self.corner_in(l.to, e, p) && self.may_link(p, mate) {
                            more.push((p, mate));
                        }
                    }
                }
            }
            for (p, q) in more {
                if !self.links_of(p).iter().any(|l| l.to == q) {
                    self.add(p, q, self.met_by(p, q), self.met_by(q, p));
                }
            }
        }
        for l in &mut self.links {
            l.sort_by_key(|l| l.to);
        }
    }

    fn add(&mut self, p: usize, q: usize, meets: [bool; 2], met: [bool; 2]) {
        if let Some(l) = self.links.get_mut(p) {
            l.push(Link { to: q, meets, met });
        }
        if let Some(l) = self.links.get_mut(q) {
            l.push(Link {
                to: p,
                meets: met,
                met: meets,
            });
        }
    }

    /// Which ends of the path of `p` meet `q`: "its path end lies within `T_SNAP` of that member's nominal footprint".
    fn met_by(&self, p: usize, q: usize) -> [bool; 2] {
        let (Some(run), Some(q)) = (self.run(p), self.pieces.get(q)) else {
            return [false; 2];
        };
        [0, 1].map(|e| run.is_end(e) && off_plan(run.end(e), &q.plan) <= T_SNAP)
    }

    /// Whether two pieces could share a joint at all: they share a height, are not neighbours on one path, and do not
    /// simply lie in one another along their length. That is a collision, and no joint may hide it.
    fn may_link(&self, p: usize, q: usize) -> bool {
        let (Some(a), Some(b)) = (self.pieces.get(p), self.pieces.get(q)) else {
            return false;
        };
        if p == q || a.high.min(b.high) - a.base.max(b.base) <= MIN_FEATURE {
            return false;
        }
        let (Some(r), Some(s)) = (&a.run, &b.run) else {
            return a.member != b.member;
        };
        if r.mates.contains(&Some(q)) {
            return false;
        }
        if r.u.cross(s.u).abs() >= SIN_STRAIGHT {
            return true;
        }
        let along = |v: V2| (v - r.end(0)).dot(r.u);
        let (s0, s1) = (along(s.end(0)), along(s.end(1)));
        let shared = s0.max(s1).min((r.end(1) - r.end(0)).length()) - s0.min(s1).max(0.0);
        shared <= r.thickness().max(s.thickness()) + T_SNAP
    }

    /// The ends of each path that meet the other, if the two have a joint: an end or a corner of one path lies in the
    /// other's footprint, or the paths cross.
    fn relation(&self, p: usize, q: usize) -> Option<([bool; 2], [bool; 2])> {
        let (a, b) = (self.pieces.get(p)?, self.pieces.get(q)?);
        if !near(&a.plan, &b.plan) || !self.may_link(p, q) {
            return None;
        }
        let (meets, met) = (self.met_by(p, q), self.met_by(q, p));
        if a.member == b.member {
            // Only an end of the path can come back to it: a path that crosses itself is refused.
            return (meets.contains(&true) || met.contains(&true)).then_some((meets, met));
        }
        let vertex_in = |x: &Piece, y: &Piece| {
            let ends = x.run.as_ref().map(|r| r.ends);
            ends.is_some_and(|e| e.iter().any(|v| off_plan(*v, &y.plan) <= T_ON))
        };
        let crosses = |x: &Piece, y: &Piece| {
            let r = x.run.as_ref();
            r.is_some_and(|r| match &y.run {
                Some(s) => segments_cross(r.ends, s.ends),
                None => runs_through(r.ends, &y.plan),
            })
        };
        (meets.contains(&true)
            || met.contains(&true)
            || vertex_in(a, b)
            || vertex_in(b, a)
            || crosses(a, b)
            || crosses(b, a))
        .then_some((meets, met))
    }

    /// Whether the joint at a corner of `q`'s path runs through the footprint of `p`.
    fn corner_in(&self, q: usize, e: usize, p: usize) -> bool {
        let (Some(q), Some(p)) = (self.pieces.get(q), self.pieces.get(p)) else {
            return false;
        };
        let ends = match (e, q.plan.as_slice()) {
            (0, [r, _, _, l]) | (1, [_, r, l, _]) => [*r, *l],
            _ => return false,
        };
        runs_through(ends, &p.plan)
    }

    // ---- Rank ----

    /// Whether `q` runs through and `p` butts (4.6 rule 2): "ordered by thickness (greater first), then height, then
    /// document order", after the class. An end given on a face is cut by that face (4.3), and so yields to its owner
    /// whatever the two are.
    fn outranks(&self, q: usize, p: usize) -> bool {
        let (Some(a), Some(b)) = (self.pieces.get(q), self.pieces.get(p)) else {
            return false;
        };
        if a.member == b.member {
            let stops = |x: usize, y: usize| self.met_by(x, y).contains(&true);
            return match (stops(p, q), stops(q, p)) {
                (true, false) => true,
                (false, true) => false,
                _ => q < p,
            };
        }
        let given = |x: &Piece, y: usize| {
            let faces = x.run.iter().flat_map(|r| r.given.iter().flatten());
            faces.into_iter().any(|f| f.owner == self.inst(y))
        };
        match (given(b, q), given(a, p)) {
            (true, false) => return true,
            (false, true) => return false,
            _ => {}
        }
        let (size_a, size_b) = (self.size(q, b.member), self.size(p, a.member));
        let by = |x: f64, y: f64| {
            if (x - y).abs() <= T_ON {
                Ordering::Equal
            } else {
                y.total_cmp(&x)
            }
        };
        a.class
            .cmp(&b.class)
            .then(by(size_a.0, size_b.0))
            .then(by(size_a.1, size_b.1))
            .then(a.member.cmp(&b.member))
            .is_lt()
    }

    /// The thickness and the height a segment is ranked by against another member: where a corner of its path is in the
    /// joint, the greater of the two segments'.
    fn size(&self, p: usize, against: usize) -> (f64, f64) {
        let own = |i: usize| {
            let piece = self.pieces.get(i);
            let t = piece
                .and_then(|p| p.run.as_ref())
                .map_or(0.0, Run::thickness);
            (t, piece.map_or(0.0, |p| p.top - p.base))
        };
        let there = |i: &usize| {
            let mut to = self
                .links_of(*i)
                .iter()
                .filter_map(|l| self.pieces.get(l.to));
            to.any(|q| q.member == against)
        };
        let mates = self.run(p).map_or([None; 2], |r| r.mates);
        let mates = mates.into_iter().flatten().filter(there);
        mates
            .map(own)
            .fold(own(p), |a, b| (a.0.max(b.0), a.1.max(b.1)))
    }

    /// Whether a piece stands in a band. Bands begin and end where members do, give or take `MIN_FEATURE`, so a piece
    /// fills nearly all of one or next to nothing.
    fn present(&self, p: usize, (z0, z1): Range) -> bool {
        let piece = self.pieces.get(p);
        piece.is_some_and(|p| p.high.min(z1) - p.base.max(z0) > (z1 - z0) / 2.0)
    }

    /// "Two different members of equal rank (equal thickness and top)", both of them ending here.
    fn equal(&self, (p, e): (usize, usize), (q, f): (usize, usize)) -> bool {
        let (Some(a), Some(b)) = (self.pieces.get(p), self.pieces.get(q)) else {
            return false;
        };
        let (Some(r), Some(s)) = (&a.run, &b.run) else {
            return false;
        };
        a.class == b.class
            && (r.thickness() - s.thickness()).abs() <= T_ON
            && (a.top - b.top).abs() <= T_ON
            && r.given(e).is_none()
            && s.given(f).is_none()
    }

    /// The ends of equal rank that meet the end `e` of `p` and are met by it.
    fn peers(&self, p: usize, e: usize) -> Vec<(usize, usize)> {
        let Some(run) = self.run(p) else {
            return Vec::new();
        };
        let links = self.links_of(p).iter().filter(|l| l.meets(e));
        links
            .filter_map(|l| {
                let other = self.run(l.to)?;
                let ends = [0, 1].into_iter().zip(l.met).filter(|(_, met)| *met);
                let off = |f: usize| (other.end(f) - run.end(e)).length();
                let f = ends
                    .map(|(f, _)| f)
                    .min_by(|a, b| off(*a).total_cmp(&off(*b)))?;
                self.equal((p, e), (l.to, f)).then_some((l.to, f))
            })
            .collect()
    }

    /// The end the end `e` of `p` mitres with in a band. Only the first two of a joint do: "every other member butts".
    fn partner(&self, p: usize, e: usize, z: Range) -> Option<(usize, usize)> {
        let first_two = |p: usize, e: usize| {
            let peers = self.peers(p, e);
            let mut here: Vec<(usize, usize)> =
                peers.into_iter().filter(|q| self.present(q.0, z)).collect();
            here.push((p, e));
            let outsider = self.links_of(p).iter().any(|l| {
                l.meets(e)
                    && self.present(l.to, z)
                    && !here.iter().any(|q| q.0 == l.to)
                    && self.outranks(l.to, p)
            });
            here.sort_by(|a, b| match self.outranks(a.0, b.0) {
                true => Ordering::Less,
                false if a == b => Ordering::Equal,
                false => Ordering::Greater,
            });
            match here.as_slice() {
                [a, b, ..] if !outsider => Some([*a, *b]),
                _ => None,
            }
        };
        let two = first_two(p, e)?;
        let other = match two {
            [a, b] if a == (p, e) => b,
            [a, b] if b == (p, e) => a,
            _ => return None,
        };
        (first_two(other.0, other.1) == Some(two)).then_some(other)
    }

    // ---- How far a segment reaches ----

    /// The mitre of two ends (4.6 rule 3): "the vertical plane through the intersection of the two outer face lines and the
    /// intersection of the two inner face lines", or square across where they go straight on. Its normal is out of `p`, and
    /// the two sides get the same plane, bit for bit.
    fn mitre(&self, p: (usize, usize), q: (usize, usize)) -> Option<Plane> {
        if self.outranks(q.0, p.0) {
            return self.mitre(q, p).map(|m| m.flipped());
        }
        let (r, s) = (self.run(p.0)?, self.run(q.0)?);
        // Away from the joint, along each body.
        let (d, c) = (-r.way(p.1), -s.way(q.1));
        if is_straight(-d, c) {
            let n = (c - d).normalized()?;
            return Some(Plane::through(r.end(p.1).with_z(0.0), n.with_z(0.0)));
        }
        let line = |r: &Run, e: usize, left: bool| {
            // The left of what looks away from the joint is the left of travel at the start of a path only.
            let off = if left == (e == 0) { r.left } else { -r.right };
            (r.line(e, off), r.u)
        };
        let one = meet(line(r, p.1, true), line(s, q.1, false))?;
        let two = meet(line(r, p.1, false), line(s, q.1, true))?;
        let n = (two - one).normalized()?.perp();
        let n = if n.dot(d) > 0.0 { -n } else { n };
        Some(Plane::through(one.with_z(0.0), n.with_z(0.0)))
    }

    /// The face of `q` that something running the way `way` through `from` leaves it by, and how far on that is.
    fn far_face(&self, q: usize, from: V2, way: V2) -> Option<(f64, Plane)> {
        let far = self.pieces.get(q)?.sides.iter();
        far.filter(|s| s.n.xy().dot(way) >= SIN_STEEP)
            .map(|s| (-s.distance(from.with_z(0.0)) / s.n.xy().dot(way), *s))
            .next()
    }

    /// Where the end `e` of `p` stops in a band before any member of higher rank takes its part.
    fn reach(&self, p: usize, e: usize, z: Range, memo: &mut Memo) -> Option<Cut> {
        let run = self.run(p)?;
        let way = run.way(e);
        let middle = run.middle(e);
        if let Some(mate) = run.mate(e) {
            let corner = Cut {
                plane: run.corners.get(e).copied().flatten()?,
                met: Some(self.inst(p)),
            };
            if self.present(mate, z) {
                return Some(corner);
            }
            // Above or below the other leg this one goes on over the whole corner, flush with what is there.
            let far = self.far_face(mate, middle, way);
            return Some(far.map_or(corner, |(_, plane)| Cut { plane, ..corner }));
        }
        let links = || self.links_of(p).iter().filter(|l| l.meets(e));
        if let Some(face) = run.given(e) {
            // The plane its owner is built with is the same to within rounding, and then the contact is exact.
            let owned = links().filter(|l| self.inst(l.to) == face.owner);
            let sides = owned
                .filter_map(|l| self.pieces.get(l.to))
                .flat_map(|q| &q.sides);
            let same = |s: &&Plane| {
                s.n.dot(face.plane.n) > 1.0 - FACE_SKEW
                    && s.distance(run.end(e).with_z(0.0)).abs() <= T_ON
            };
            let plane = sides.into_iter().find(same).unwrap_or(&face.plane);
            return Some(Cut {
                plane: plane.flipped(),
                met: Some(face.owner),
            });
        }
        if let Some(other) = self.partner(p, e, z) {
            return Some(Cut {
                plane: self.mitre((p, e), other)?,
                met: Some(self.inst(other.0)),
            });
        }
        let over = || links().filter(|l| self.present(l.to, z) && self.outranks(l.to, p));
        if let Some(first) = over().next() {
            // It butts. Until the other's face is reached all the way across, it goes on; but where two ends meet at a
            // gentle turn it is the other's end that counts, not a side it would run along for a long way.
            let faces = [run.left, -run.right].map(|off| run.line(e, off));
            let mut on = [f64::INFINITY; 2];
            for l in over() {
                let turn = self.run(l.to).map_or(1.0, |r| r.u.cross(run.u).abs());
                let end_to_end = l.met.contains(&true) && turn < SIN_STEEP;
                let least = if end_to_end { SIN_STEEP } else { 0.0 };
                let Some(q) = self.quad(l.to, z, memo) else {
                    continue;
                };
                for (face, on) in faces.iter().zip(&mut on) {
                    let Some((t, past, near)) = span(&q, *face, way) else {
                        continue;
                    };
                    let across = q.get(near).is_some_and(|s| -s.n.xy().dot(way) >= least);
                    if past > 0.0 {
                        // What comes after the first thing a face runs into is behind that.
                        *on = on.min(if across { t.max(0.0) } else { 0.0 });
                    }
                }
            }
            let by = on.into_iter().filter(|t| t.is_finite()).fold(0.0, f64::max);
            return Some(Cut {
                plane: run.square(e, by),
                met: Some(self.inst(first.to)),
            });
        }
        // It runs through: to the far face of what it outranks, which closes the corner between the two. It does so over its
        // whole height, where the other stands beside it and where it does not.
        let class = self.pieces.get(p)?.class;
        let peers = self.peers(p, e);
        let under = || {
            links().filter(|l| {
                let bounds = self
                    .pieces
                    .get(l.to)
                    .is_some_and(|q| q.class > JoinClass::Glazing);
                (!bounds || class > JoinClass::Glazing)
                    && (!self.outranks(l.to, p) || peers.iter().any(|q| q.0 == l.to))
            })
        };
        let far = under()
            .filter_map(|l| self.far_face(l.to, middle, way).map(|(t, s)| (t, s, l.to)))
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.2.cmp(&a.2)));
        if let Some((_, plane, q)) = far {
            return Some(Cut {
                plane,
                met: Some(self.inst(q)),
            });
        }
        let beside = under().find(|l| self.present(l.to, z));
        Some(Cut {
            plane: run.square(e, 0.0),
            met: beside.map(|l| self.inst(l.to)),
        })
    }

    /// Where a segment stops at each end.
    fn reaches(&self, p: usize, z: Range, memo: &mut Memo) -> Option<[Cut; 2]> {
        if let Some(known) = memo.reaches.get(&p) {
            return *known;
        }
        if !memo.reaching.insert(p) {
            memo.looped = true;
            return None;
        }
        let start = self.reach(p, 0, z, memo);
        let end = self.reach(p, 1, z, memo);
        let out = start.zip(end).map(|(a, b)| [a, b]);
        memo.reaching.remove(&p);
        memo.reaches.insert(p, out);
        out
    }

    /// The planes round all that a piece reaches in a band: its two faces, then its two ends; or the sides of a mass.
    fn quad(&self, p: usize, z: Range, memo: &mut Memo) -> Option<Vec<Plane>> {
        let piece = self.pieces.get(p)?;
        let mut planes = piece.sides.clone();
        if piece.run.is_some() {
            planes.extend(self.reaches(p, z, memo)?.map(|c| c.plane));
        }
        Some(planes)
    }

    // ---- The joints of a segment ----

    /// The heights at which something begins or ends that has to do with a segment, inside its own range. Heights closer
    /// than `MIN_FEATURE` are one: the highest top of them, so that nothing below is cut too low, or else the lowest base.
    fn bands(&self, p: usize) -> Vec<Range> {
        let Some(piece) = self.pieces.get(p) else {
            return Vec::new();
        };
        let mut round = vec![p];
        // How far a neighbour reaches changes where one of its own neighbours begins or ends.
        for _ in 0..2 {
            let mates = round
                .iter()
                .filter_map(|p| self.run(*p))
                .flat_map(|r| r.mates);
            let mut next: Vec<usize> = mates.flatten().collect();
            next.extend(round.iter().flat_map(|p| self.links_of(*p)).map(|l| l.to));
            round.extend(next);
            round.sort_unstable();
            round.dedup();
        }
        let mut at: Vec<(f64, bool)> = round
            .iter()
            .filter_map(|q| self.pieces.get(*q))
            .flat_map(|q| [(q.base, false), (q.high, true)])
            .filter(|(z, _)| *z > piece.base + MIN_FEATURE && *z < piece.high - MIN_FEATURE)
            .collect();
        at.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut out = Vec::new();
        let mut from = piece.base;
        let mut rest = at.as_slice();
        while let Some((first, _)) = rest.first() {
            let count = rest
                .iter()
                .take_while(|(z, _)| z - first <= MIN_FEATURE)
                .count();
            let (here, after) = rest.split_at(count);
            let top = here
                .iter()
                .filter(|(_, top)| *top)
                .map(|(z, _)| *z)
                .next_back();
            let to = top.unwrap_or(*first);
            out.push((from, to));
            from = to;
            rest = after;
        }
        if piece.high - from > T_ON {
            out.push((from, piece.high));
        }
        out
    }

    /// The joints of a member: per segment, height bands bottom up. A mass has none.
    pub fn joints(&self, member: usize) -> MemberJoints {
        MemberJoints {
            inst: self
                .members
                .get(member)
                .map_or(InstId(0), |m| m.member.inst),
            segs: self
                .segments(member)
                .map(|p| {
                    let mut out: Vec<JointBand> = Vec::new();
                    for z in self.bands(p) {
                        let Some((band, _)) = self.cut(p, z) else {
                            continue;
                        };
                        match out.last_mut() {
                            // The member that began or ended here made no difference.
                            Some(last)
                                if last.z1 == band.z0
                                    && last.start == band.start
                                    && last.end == band.end
                                    && last.gaps == band.gaps =>
                            {
                                last.z1 = band.z1;
                            }
                            _ => out.push(band),
                        }
                    }
                    out
                })
                .collect(),
        }
    }

    fn segments(&self, member: usize) -> impl Iterator<Item = usize> + '_ {
        let pieces = self.pieces.iter().enumerate();
        pieces
            .filter(move |(_, p)| p.member == member && p.run.is_some())
            .map(|(i, _)| i)
    }

    /// The members that run through this one from side to side, in document order, with what it loses to each: a crossing
    /// "as opposed to a corner or a T".
    pub fn crossings(&self, member: usize) -> Vec<Crossing> {
        let split = self
            .members
            .get(member)
            .map_or(InstId(0), |m| m.member.inst);
        let mut lost: Vec<f64> = vec![0.0; self.members.len()];
        for p in self.segments(member) {
            for z in self.bands(p) {
                let Some((_, areas)) = self.cut(p, z) else {
                    continue;
                };
                for (q, area) in areas {
                    let by = self.pieces.get(q).map(|q| q.member);
                    if let Some(sum) = by.and_then(|m| lost.get_mut(m)) {
                        *sum += area * (z.1 - z.0);
                    }
                }
            }
        }
        let by = self.members.iter().zip(lost).filter(|(_, v)| *v > 0.0);
        by.map(|(m, volume)| Crossing {
            split,
            by: m.member.inst,
            volume,
        })
        .collect()
    }

    /// Whether `p` and `q` cross: neither path ends in the other, and each goes on on both sides.
    fn is_crossing(&self, p: usize, l: &Link) -> bool {
        let passes = |x: usize, y: usize| {
            let (Some(r), Some(q)) = (self.run(x), self.pieces.get(y)) else {
                // A mass does not go anywhere, and is passed when a wall comes out on the other side.
                return true;
            };
            // Of an end that turns inside the other, what counts is where the path goes on to.
            let far = |e: usize| {
                let inside = off_plan(r.end(e), &q.plan) <= T_ON;
                let on = r.mate(e).filter(|_| inside).and_then(|m| self.run(m));
                on.map_or(r.end(e), |m| {
                    let [a, b] = m.ends;
                    if (a - r.end(e)).length() > (b - r.end(e)).length() {
                        a
                    } else {
                        b
                    }
                })
            };
            let (a, b) = (far(0).with_z(0.0), far(1).with_z(0.0));
            let outside = |v: V3| q.sides.iter().position(|s| s.distance(v) > T_ON);
            matches!((outside(a), outside(b)), (Some(i), Some(j)) if i != j)
        };
        !l.meets.contains(&true) && !l.met.contains(&true) && passes(p, l.to) && passes(l.to, p)
    }

    /// What is built of a segment in a band; None where nothing is left. A wall that many others end in has to do with all
    /// of them, and each of them with it: it is worked out once for all.
    fn built(&self, p: usize, z: Range) -> Option<Rc<Shape>> {
        let mut known = self.known.borrow_mut();
        let known = known.entry((z.0.to_bits(), z.1.to_bits())).or_default();
        let shape = self.shape(p, z, known);
        if !known.looped {
            return shape;
        }
        // What depends on who asks is not for others.
        *known = Memo::default();
        self.shape(p, z, &mut Memo::default())
    }

    fn shape(&self, p: usize, z: Range, memo: &mut Memo) -> Option<Rc<Shape>> {
        if let Some(known) = memo.shapes.get(&p) {
            return known.clone();
        }
        if !memo.shaping.insert(p) {
            memo.looped = true;
            return None;
        }
        let out = self.shape_of(p, z, memo).map(Rc::new);
        memo.shaping.remove(&p);
        memo.shapes.insert(p, out.clone());
        out
    }

    fn shape_of(&self, p: usize, z: Range, memo: &mut Memo) -> Option<Shape> {
        let run = self.run(p)?;
        let piece = self.pieces.get(p)?;
        let reach = self.reaches(p, z, memo)?;
        let body = self.body(p, reach.map(|c| Some(c.plane)))?;

        // What others take, the highest of them first.
        let partners = [0, 1].map(|e| self.partner(p, e, z).map(|q| q.0));
        let mut over: Vec<Link> = self
            .links_of(p)
            .iter()
            .filter(|l| self.present(l.to, z) && self.outranks(l.to, p))
            .filter(|l| !partners.contains(&Some(l.to)))
            .copied()
            .collect();
        over.sort_by(|a, b| match self.outranks(a.to, b.to) {
            true => Ordering::Less,
            false if a.to == b.to => Ordering::Equal,
            false => Ordering::Greater,
        });
        let mut taken: Vec<(usize, Vec<Plane>)> = Vec::new();
        // How far along the body, from each end of the path outward, it first runs into something that end meets.
        let mut stop = [f64::INFINITY; 2];
        for l in &over {
            for mut planes in self.takes(l.to, z, memo) {
                for (e, stop) in stop.iter_mut().enumerate().filter(|(e, _)| l.meets(*e)) {
                    if let Some((t, near)) = enters(&planes, run.middle(e), run.way(e)) {
                        *stop = stop.min(t);
                        planes.swap(0, near);
                    }
                }
                taken.push((l.to, planes));
            }
        }
        let rest = taken
            .iter()
            .fold(vec![body.clone()], |rest, (_, r)| peel(rest, r));
        let [kept, left] = self.hanging(piece, run, rest, stop);
        Some(Shape {
            reach,
            body,
            over,
            taken,
            kept,
            left,
        })
    }

    /// The convex regions a piece takes from what it outranks. That is all it reaches, for whoever it yields to itself comes
    /// first there; but where something of it is left out behind another member, only what is built of it.
    fn takes(&self, q: usize, z: Range, memo: &mut Memo) -> Vec<Vec<Plane>> {
        let Some(reach) = self.quad(q, z, memo) else {
            return Vec::new();
        };
        if self.run(q).is_none() {
            return vec![reach];
        }
        let Some(shape) = self.shape(q, z, memo) else {
            return Vec::new();
        };
        if shape.left.is_empty() {
            return vec![reach];
        }
        // On the very planes the piece is cut by, wherever an edge lies on one.
        let cuts = shape.taken.iter().flat_map(|(_, r)| r).map(Plane::flipped);
        let cuts: Vec<Plane> = reach.into_iter().chain(cuts).collect();
        let side = |a: V3, b: V3, own: Plane| {
            let mut on = cuts.iter().filter(|c| {
                c.distance(a).abs() <= T_ON && c.distance(b).abs() <= T_ON && c.n.dot(own.n) > 0.0
            });
            on.next().copied().unwrap_or(own)
        };
        let planes = |ring: &Ring| {
            let plan: Vec<V2> = ring.iter().map(|v| v.xy()).collect();
            pairs(ring)
                .zip(edges(&plan))
                .map(|((a, b), own)| side(a, b, own))
                .collect()
        };
        shape.kept.iter().map(planes).collect()
    }

    /// The cuts of a segment in a band, and the plan area it loses to each member it crosses; None where nothing is left.
    #[allow(clippy::type_complexity)]
    fn cut(&self, p: usize, z: Range) -> Option<(JointBand, Vec<(usize, f64)>)> {
        let run = self.run(p)?;
        let shape = self.built(p, z)?;
        let Shape {
            reach,
            body,
            over,
            taken,
            kept,
            left,
        } = shape.as_ref();
        if kept.is_empty() {
            return None;
        }
        let crossed: Vec<(usize, f64)> = over
            .iter()
            .filter(|l| self.is_crossing(p, l))
            .map(|l| {
                let own = taken.iter().filter(|t| t.0 == l.to);
                let lost = own.flat_map(|(_, region)| {
                    let others = taken.iter().filter(|t| t.0 != l.to);
                    others.fold(vec![within(body, region)], |rest, (_, r)| peel(rest, r))
                });
                (l.to, lost.map(|r| ring_area(&r, V3::Z)).sum())
            })
            .collect();

        // Say it with as few planes as will do: first without the planes that only bound what is not built anyway, then
        // without the regions the others cover.
        let mut gaps = taken.clone();
        if let Some(by) = over
            .iter()
            .find(|l| l.meets.contains(&true))
            .or(over.first())
        {
            let plan = |r: &Ring| r.iter().map(|v| v.xy()).collect::<Vec<V2>>();
            gaps.extend(left.iter().map(|r| (by.to, edges(&plan(r)).collect())));
        }
        for (_, planes) in &mut gaps {
            for i in (0..planes.len()).rev() {
                let mut fewer = planes.clone();
                fewer.remove(i);
                if kept.iter().all(|r| misses(r, &fewer)) {
                    *planes = fewer;
                }
            }
        }
        for i in (0..gaps.len()).rev() {
            let own = gaps.get(i).map_or(&[][..], |g| g.1.as_slice());
            // Only what reaches into this one can cover it.
            let here = within(body, own);
            let others = gaps
                .iter()
                .enumerate()
                .filter(|(j, (_, r))| *j != i && within(&here, r).len() > 2);
            let rest = others.fold(vec![body.clone()], |rest, (_, (_, r))| peel(rest, r));
            if rest.iter().all(|r| misses(r, own)) {
                gaps.remove(i);
            }
        }

        // One plane across an end is the end.
        let mut gaps: Vec<(ConvexRegion, InstId)> = gaps
            .into_iter()
            .map(|(q, planes)| (ConvexRegion { planes }, self.inst(q)))
            .collect();
        let mut ends = *reach;
        for (e, end) in ends.iter_mut().enumerate() {
            let (from, way) = (run.middle(e), run.way(e));
            let across = |r: &ConvexRegion| match r.planes.as_slice() {
                [one] if one.n.xy().dot(way) < -SIN_STRAIGHT => {
                    Some(-one.distance(from.with_z(0.0)) / one.n.xy().dot(way))
                }
                _ => None,
            };
            let first = gaps
                .iter()
                .enumerate()
                .filter_map(|(i, (r, _))| Some((i, across(r)?)))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let Some((i, _)) = first else {
                // The end is where it was before. If that is a face, it is cut by the plane its owner is built with.
                let sides = [run.left, -run.right].map(|off| run.line(e, off));
                let crosses = |s: &Plane, v: V2| -s.distance(v.with_z(0.0)) / s.n.xy().dot(way);
                let on = |s: &Plane| {
                    s.n.xy().dot(way) < -SIN_STRAIGHT
                        && sides
                            .iter()
                            .all(|v| (crosses(s, *v) - crosses(&end.plane, *v)).abs() <= T_IN)
                };
                let mut faces = taken
                    .iter()
                    .flat_map(|(q, r)| r.iter().map(move |s| (*q, s)));
                if let Some((q, face)) = faces.find(|(_, s)| on(s)) {
                    *end = Cut {
                        plane: face.flipped(),
                        met: Some(self.inst(q)),
                    };
                }
                continue;
            };
            let (region, met) = gaps.remove(i);
            let Some(plane) = region.planes.first().map(Plane::flipped) else {
                continue;
            };
            let was = std::mem::replace(
                end,
                Cut {
                    plane,
                    met: Some(met),
                },
            );
            // Where the end was before may still matter beside the new one: the corner of a path inside another wall.
            let mut open = reach.map(|c| Some(c.plane));
            if let Some(o) = open.get_mut(e) {
                *o = Some(plane);
            }
            let past = ConvexRegion {
                planes: vec![was.plane.flipped()],
            };
            let body = self.body(p, open)?;
            let rest = gaps
                .iter()
                .fold(vec![body], |rest, (r, _)| peel(rest, &r.planes));
            if !rest.iter().all(|r| misses(r, &past.planes)) {
                gaps.push((past, was.met.unwrap_or(met)));
            }
        }
        let [start, end] = ends.map(|c| c.met.map(|m| (c.plane, m)));
        let band = JointBand {
            z0: z.0,
            z1: z.1,
            start,
            end,
            gaps,
        };
        Some((band, crossed))
    }

    /// The plan of a segment between its faces and the planes at its ends.
    fn body(&self, p: usize, ends: [Option<Plane>; 2]) -> Option<Ring> {
        let run = self.run(p)?;
        let far = run.u * WORLD_MAX;
        let ring = vec![
            (run.line(0, -run.right) - far).with_z(0.0),
            (run.line(1, -run.right) + far).with_z(0.0),
            (run.line(1, run.left) + far).with_z(0.0),
            (run.line(0, run.left) - far).with_z(0.0),
        ];
        let ends: Vec<Plane> = ends.into_iter().flatten().collect();
        let ring = within(&ring, &ends);
        (!is_nothing(&ring)).then_some(ring)
    }

    /// What is built of the pieces of a segment, and what is not. Past the wall that an end meets, only what hangs together
    /// with the rest is, and no tongue narrower than the distance at which two things count as meeting. A railing or a
    /// parapet has nothing there at all.
    fn hanging(
        &self,
        piece: &Piece,
        run: &Run,
        rings: Vec<Ring>,
        stop: [f64; 2],
    ) -> [Vec<Ring>; 2] {
        let past = |r: &Ring| {
            let sum = r.iter().fold(V3::ZERO, |a, b| a + *b) * (1.0 / r.len().max(1) as f64);
            let mut ends = stop.iter().enumerate();
            ends.any(|(e, stop)| (sum.xy() - run.middle(e)).dot(run.way(e)) > *stop + T_ON)
        };
        let (mut kept, open): (Vec<Ring>, Vec<Ring>) = rings.into_iter().partition(|r| !past(r));
        let wide = |r: &Ring| piece.class <= JoinClass::Glazing && ring_width(r, V3::Z) >= T_SNAP;
        let (mut open, mut left): (Vec<Ring>, Vec<Ring>) = open.into_iter().partition(wide);
        loop {
            let (on, off): (Vec<Ring>, Vec<Ring>) = open
                .into_iter()
                .partition(|r| kept.iter().any(|k| touch(k, r)));
            if on.is_empty() {
                left.extend(off);
                return [kept, left];
            }
            kept.extend(on);
            open = off;
        }
    }

    // ---- Ends that miss ----

    /// `W-WALL-NEAR`: the ends of a member that meet nothing and lie "between 10 mm and one thickness away" from the
    /// footprint of another, wherever that is from the end. An end that comes back to its own path is looked for only in
    /// front of it: ends that nearly close a path have a warning of their own.
    pub fn near(&self, member: usize) -> Vec<NearWall> {
        let mut out = Vec::new();
        for p in self.segments(member) {
            let (Some(piece), Some(run)) = (self.pieces.get(p), self.run(p)) else {
                continue;
            };
            for e in 0..2 {
                let free = run.is_end(e) && run.given(e).is_none();
                if !free || self.links_of(p).iter().any(|l| l.meets(e)) {
                    continue;
                }
                let others = self.pieces.iter().enumerate().filter(|(q, other)| {
                    *q != p
                        && !run.mates.contains(&Some(*q))
                        && piece.high.min(other.high) - piece.base.max(other.base) > MIN_FEATURE
                });
                let missed = others.filter_map(|(_, q)| {
                    let other = self.members.get(q.member)?.member.inst;
                    let (gap, miss, side) = missed(run, e, q)?;
                    // The strip of a segment runs along its right face, across its end, back along the left one.
                    let face = match side {
                        Some(0) => Some((q.seg, WallSide::Right)),
                        Some(2) => Some((q.seg, WallSide::Left)),
                        _ => None,
                    };
                    let face = face.filter(|_| q.run.is_some());
                    let one = |t: f64| (gap - t).abs() <= T_SNAP;
                    let t = q.run.as_ref().map(Run::thickness);
                    (q.member != piece.member || miss == Miss::Ahead).then_some(NearWall {
                        end: e,
                        other,
                        face,
                        gap,
                        miss,
                        justify: miss != Miss::Past && face.is_some() && t.is_some_and(one),
                    })
                });
                out.extend(missed.min_by(|a, b| a.gap.total_cmp(&b.gap)));
            }
        }
        out
    }
}

/// How far the end `e` of a path is from the footprint of a piece it does not meet, where that is no more than the greater
/// of the two thicknesses; where the piece lies from there; and the side of it that the path runs into or lies in front of.
fn missed(run: &Run, e: usize, q: &Piece) -> Option<(f64, Miss, Option<usize>)> {
    let (end, way) = (run.end(e), run.way(e));
    let gap = off_plan(end, &q.plan);
    let reach = q.run.as_ref().map_or(0.0, Run::thickness);
    let reach = reach.max(run.thickness()) + T_ON;
    if gap <= T_SNAP || gap > reach {
        return None;
    }
    let sides: Vec<Plane> = edges(&q.plan).collect();
    let length = (run.end(1) - run.end(0)).length();
    match span(&sides, end, way) {
        Some((t, _, near)) if t >= 0.0 && t <= reach => {
            return Some((gap, Miss::Ahead, Some(near)))
        }
        // The path came in by one face and went out by the other.
        Some((from, t, near)) if t <= 0.0 && -t <= reach && -from <= length => {
            return Some((gap, Miss::Past, Some(near)));
        }
        _ => {}
    }
    // The side it lies in front of, or none off a corner.
    let mut before = sides.iter().map(|s| s.distance(end.with_z(0.0)));
    let side = before.position(|d| (d - gap).abs() <= T_ON);
    Some((gap, Miss::Beside, side))
}

/// Points of a polygon closer than this, far below the lattice, are one.
const SAME: f64 = 1.0e-9;

/// The face an end was given on and the face of its owner's member are one when the cosine between their normals is
/// within this of one.
const FACE_SKEW: f64 = 1.0e-9;

/// The joints of every member of a set, in the order given.
pub fn solve(members: &[Jointed]) -> Vec<MemberJoints> {
    let all = Junctions::new(members);
    (0..members.len()).map(|m| all.joints(m)).collect()
}

/// The solid of a segment in one band: what a [`JointBand`] means. The faces of the cell before its gaps are cut are
/// numbered right, left, start, end, bottom, top.
pub fn band_solid(seg: &MemberSeg, band: &JointBand) -> Solid {
    band_finished(seg, band, [None; 4])
}

/// `band_solid`, with a finish of their own on the right and the left face and on the two ends.
pub(super) fn band_finished(
    seg: &MemberSeg,
    band: &JointBand,
    [right, left, start, end]: [Option<MaterialId>; 4],
) -> Solid {
    let u = direction(seg);
    let square = |at: V2, n: V2| Plane::through(at.with_z(0.0), n.with_z(0.0));
    let planes = [
        (face_plane(seg, WallSide::Right), right),
        (face_plane(seg, WallSide::Left), left),
        (band.start.map_or(square(seg.a, -u), |s| s.0), start),
        (band.end.map_or(square(seg.b, u), |s| s.0), end),
        (Plane::through(V3::Z * band.z0, -V3::Z), None),
        (Plane::through(V3::Z * band.z1, V3::Z), None),
    ];
    let cell = Cell::from_faces(planes.into_iter().zip(0u32..).map(|((plane, finish), i)| {
        let origin = FaceOrigin {
            finish,
            ..FaceOrigin::feature(i)
        };
        (plane, origin)
    }));
    let whole = Solid {
        cells: cell.into_iter().collect(),
    };
    let gaps = band.gaps.iter();
    gaps.fold(whole, |rest, (gap, _)| rest.subtract_region(gap).0)
}

// ---- Pieces ----

fn pieces_of(m: usize, j: &Jointed, out: &mut Vec<Piece>) {
    let first = out.len();
    let segs = &j.member.segs;
    let n = segs.len();
    let follows = |a: &MemberSeg, b: &MemberSeg| (a.b - b.a).length() <= T_ON;
    let after = |i: usize| {
        let next = if i + 1 < n { i + 1 } else { 0 };
        let (a, b) = (segs.get(i)?, segs.get(next)?);
        // Two segments that go to and fro between the same points are no closed path.
        (next != i && (next > 0 || n > 2) && follows(a, b)).then_some(next)
    };
    let before = |i: usize| (0..n).find(|b| after(*b) == Some(i));
    let top = |i: usize| {
        let stated = j.tops.get(i).or(j.tops.last()).copied();
        stated.or(j.member.top).unwrap_or(j.member.base)
    };
    let high = |top: f64| j.built.map_or(top, |b| b.max(top));
    for (i, s) in segs.iter().enumerate() {
        let corner = |a: usize, b: usize| own_corner(segs.get(a)?, segs.get(b)?);
        let [given_start, given_end] = j.ends;
        let (prev, next) = (before(i), after(i));
        out.push(Piece {
            member: m,
            seg: i,
            class: j.class,
            base: j.member.base,
            top: top(i),
            high: high(top(i)),
            plan: s.strip.clone(),
            sides: vec![
                face_plane(s, WallSide::Right),
                face_plane(s, WallSide::Left),
            ],
            run: Some(Run {
                ends: [s.a, s.b],
                u: direction(s),
                left: s.left,
                right: s.right,
                mates: [prev.map(|p| first + p), next.map(|p| first + p)],
                corners: [
                    prev.and_then(|p| corner(p, i)).map(|c| c.flipped()),
                    next.and_then(|q| corner(i, q)),
                ],
                given: [
                    given_start.filter(|_| i == 0),
                    given_end.filter(|_| i + 1 == n),
                ],
            }),
        });
    }
    for (i, plan) in j.member.mass.iter().enumerate() {
        out.push(Piece {
            member: m,
            seg: i,
            class: JoinClass::Mass,
            base: j.member.base,
            top: top(0),
            high: high(top(0)),
            plan: plan.clone(),
            sides: edges(plan).collect(),
            run: None,
        });
    }
}

/// The plane of a path's own corner, its normal out of the segment before: through the points at which the strips end.
/// Where the two are of unequal thickness and meet square, the thicker one's end is the longer.
fn own_corner(before: &MemberSeg, after: &MemberSeg) -> Option<Plane> {
    let wide = |s: &MemberSeg| s.left + s.right;
    let (right, left) = if wide(before) >= wide(after) {
        match before.strip.as_slice() {
            [_, r, l, _] => (*r, *l),
            _ => return None,
        }
    } else {
        match after.strip.as_slice() {
            [r, _, _, l] => (*r, *l),
            _ => return None,
        }
    };
    let n = -(left - right).normalized()?.perp();
    Some(Plane::through(right.with_z(0.0), n.with_z(0.0)))
}

// ---- Plan geometry ----

/// The upright planes on the edges of a counter-clockwise polygon, their normals out of it.
fn edges(plan: &[V2]) -> impl Iterator<Item = Plane> + '_ {
    pairs(plan).map(|(a, b)| {
        let n = -(b - a).normalized().unwrap_or(V2::ZERO).perp();
        Plane::through(a.with_z(0.0), n.with_z(0.0))
    })
}

/// How far a point is from a convex polygon; 0 inside.
fn off_plan(v: V2, plan: &[V2]) -> f64 {
    if !plan.is_empty() && edges(plan).all(|e| e.distance(v.with_z(0.0)) <= 0.0) {
        return 0.0;
    }
    let off = pairs(plan).map(|(a, b)| off_segment(v, a, b));
    off.fold(f64::INFINITY, f64::min)
}

/// Whether the bounds of two polygons come within the reach of a joint.
fn near(a: &[V2], b: &[V2]) -> bool {
    let bounds = |p: &[V2]| crate::num::Rect2::from_points(p.iter().copied());
    let (a, b) = (bounds(a), bounds(b));
    a.min.x <= b.max.x + T_SNAP
        && b.min.x <= a.max.x + T_SNAP
        && a.min.y <= b.max.y + T_SNAP
        && b.min.y <= a.max.y + T_SNAP
}

/// Where two lines, each a point and a direction, meet.
fn meet((p, u): (V2, V2), (q, v): (V2, V2)) -> Option<V2> {
    let s = u.cross(v);
    (s != 0.0).then(|| p + u * ((q - p).cross(v) / s))
}

/// Whether two segments cross or touch.
fn segments_cross([a, b]: [V2; 2], [c, d]: [V2; 2]) -> bool {
    let apart = |a: V2, b: V2, c: V2, d: V2| {
        let n = (b - a).perp();
        let (s, t) = (n.dot(c - a), n.dot(d - a));
        s.min(t) > 0.0 || s.max(t) < 0.0
    };
    !apart(a, b, c, d) && !apart(c, d, a, b)
}

/// Whether more than a touch of a segment lies in a convex polygon.
fn runs_through([a, b]: [V2; 2], plan: &[V2]) -> bool {
    let sides: Vec<Plane> = edges(plan).collect();
    let Some(way) = (b - a).normalized() else {
        return false;
    };
    span(&sides, a, way)
        .is_some_and(|(from, to, _)| to.min((b - a).length()) - from.max(0.0) > T_IN)
}

/// The stretch of a line behind all of the planes, as distances along it, and the plane it comes in by.
fn span(planes: &[Plane], from: V2, way: V2) -> Option<(f64, f64, usize)> {
    let (mut t0, mut t1, mut near) = (f64::NEG_INFINITY, f64::INFINITY, 0);
    for (i, s) in planes.iter().enumerate() {
        let (slope, off) = (s.n.xy().dot(way), s.distance(from.with_z(0.0)));
        if slope.abs() < 1.0e-12 {
            if off > T_ON {
                return None;
            }
        } else if slope < 0.0 {
            if -off / slope > t0 {
                (t0, near) = (-off / slope, i);
            }
        } else {
            t1 = t1.min(-off / slope);
        }
    }
    (t0 < t1 && t0.is_finite()).then_some((t0, t1, near))
}

/// Where a line comes into a convex region, and by which of its planes.
fn enters(planes: &[Plane], from: V2, way: V2) -> Option<(f64, usize)> {
    span(planes, from, way).map(|(t, _, near)| (t, near))
}

/// The part of a polygon behind all of the planes.
fn within(ring: &[V3], planes: &[Plane]) -> Ring {
    planes
        .iter()
        .fold(ring.to_vec(), |ring, plane| clip(&ring, *plane))
}

/// The part of a polygon behind a plane. Where the plane goes through a corner, rounding may leave two points for it with an
/// edge between them that points anywhere, and no width can be measured across that: they are one.
fn clip(ring: &[V3], plane: Plane) -> Ring {
    let mut out = clip_ring(ring, |v| plane.distance(v));
    let one = |a: &V3, b: &V3| (*a - *b).length() <= SAME;
    out.dedup_by(|b, a| one(a, b));
    while out.len() > 1 && out.first().zip(out.last()).is_some_and(|(a, b)| one(a, b)) {
        out.pop();
    }
    out
}

/// Whether a polygon is no wider than the tolerance in the plane.
fn is_nothing(ring: &[V3]) -> bool {
    ring.len() < 3 || ring_width(ring, V3::Z) <= T_IN
}

/// Whether a convex region reaches no deeper into a polygon than the tolerance. The common part being thin does not say so:
/// the tip of a sharp corner is thin and may be long, and then no plane keeps the two apart. For convex polygons the least
/// depth is across an edge of one of them.
fn misses(ring: &[V3], region: &[Plane]) -> bool {
    if within(ring, region).len() < 3 {
        return true;
    }
    if region
        .iter()
        .any(|s| ring.iter().all(|v| s.distance(*v) >= -T_IN))
    {
        return true;
    }
    let w = WORLD_MAX;
    let all = [(-w, -w), (w, -w), (w, w), (-w, w)].map(|(x, y)| V3::new(x, y, 0.0));
    let region = within(&all, region);
    let plan: Vec<V2> = ring.iter().map(|v| v.xy()).collect();
    let mut sides = edges(&plan);
    sides.any(|e| region.iter().all(|v| e.distance(*v) >= -T_IN))
}

/// The polygons less a convex region, as convex pieces.
fn peel(rings: Vec<Ring>, region: &[Plane]) -> Vec<Ring> {
    let mut out = Vec::with_capacity(rings.len());
    for ring in rings {
        if misses(&ring, region) {
            out.push(ring);
            continue;
        }
        let mut rest = ring;
        for plane in region {
            let outside = clip(&rest, plane.flipped());
            if !is_nothing(&outside) {
                out.push(outside);
            }
            rest = clip(&rest, *plane);
        }
    }
    out
}

/// Whether two disjoint polygons share a stretch of an edge.
fn touch(a: &[V3], b: &[V3]) -> bool {
    pairs(a).any(|(p, q)| {
        let (p, q) = (p.xy(), q.xy());
        let Some(u) = (q - p).normalized() else {
            return false;
        };
        pairs(b).any(|(r, s)| {
            let (r, s) = (r.xy() - p, s.xy() - p);
            let on = r.dot(u.perp()).abs() <= T_IN && s.dot(u.perp()).abs() <= T_IN;
            let (from, to) = (s.dot(u).max(0.0), r.dot(u).min((q - p).length()));
            on && to - from > MIN_FEATURE
        })
    })
}
