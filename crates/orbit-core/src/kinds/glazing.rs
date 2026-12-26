//! Work package: Walls and openings. Implements `glazing` (4.4, 4.6, 8.2): the bays of a run, its mullions, rails and
//! panes, and the bays that a door, a window or an opening takes out of it.
//!
//! Everything here is a pure function. The order of calls is that of a wall: a member ([`PathMember::new`], as thick as the
//! mullions are deep), its bays ([`Glazing::new`]), the anchors of its faces ([`Glazing::face_anchor`]), the voids of its
//! guests, laid in those faces by `opening`, the joints of [`Glazing::standing`], and with all of that
//! [`Glazing::solid`], which builds the rail and the glass over a guest that is lower than the run. Then
//! [`opening::Host::admit`](crate::kinds::opening::Host::admit) looks whether each guest has its mullions.
//!
//! **What a run is made of.** A mullion on every bay line, the whole height; between two mullions a rail at the foot, one at
//! the head, one round each height of `rails`; and a pane in the middle of the depth wherever no rail is. At its ends a
//! run has a mullion inside it, against what it meets. So a run of `n` bays has `n + 1` mullions and `2n` rails, and its
//! head is one level face as deep as the mullions, on which a roof bears.

use super::wall::members::{direction, FaceId, PathMember, WallSide};
use super::wall::runs::{across, along, piece, stretches, Stop, Stops, Stretch};
use crate::diag::codes;
use crate::eval::{Anchor, HostForm};
use crate::ids::Sym;
use crate::kernel::{settle, Cell, Solid};
use crate::kinds::opening::{
    faces_on, is_covered, range, rectangle, say, Host, Materials, Refusal, Void,
};
use crate::kinds::{Catalog, MemberJoints, MemberSeg, Part, PlanMember};
use crate::num::{Plane, MIN_FEATURE, TOL, T_ON, V3};
use crate::units::round_int;

/// Adds what this file defines to the catalogue (15.2). Nothing yet: the kind needs the engine it is bound to.
pub fn register(cat: &mut Catalog) {}

/// A sealed unit of two panes.
pub const GLASS: f64 = 0.024;

/// The least a pane may measure between two members of the frame. Where less is left the members become one.
pub const LEAST_PANE: f64 = 0.020;

/// The parameters of a run (8.2).
#[derive(Clone, Copy, Debug)]
pub struct GlazingSpec<'a> {
    /// its thickness is the depth of the mullions
    pub run: &'a PathMember,
    /// the underside of the bottom rail above the base of the run. Below it nothing is built
    pub sill: f64,
    /// about how wide a bay is
    pub bays: f64,
    /// the middle of each rail between the bottom one and the head, above the sill
    pub rails: &'a [f64],
    /// the width of a mullion and the height of a rail
    pub mullion: f64,
    pub corner_posts: bool,
}

impl<'a> GlazingSpec<'a> {
    /// The mullions of the metric defaults of 8.2 are 50 mm wide and 100 mm deep.
    pub const MULLION: [f64; 2] = [0.05, 0.1];

    /// A run with the metric defaults of 8.2.
    pub fn along(run: &'a PathMember) -> GlazingSpec<'a> {
        GlazingSpec {
            run,
            sill: 0.0,
            bays: 1.2,
            rails: &[],
            mullion: GlazingSpec::MULLION[0],
            corner_posts: true,
        }
    }
}

/// The bays of one segment of the path.
#[derive(Clone, Debug, PartialEq)]
pub struct BayRun {
    /// the path edge between its own vertices
    pub length: f64,
    /// how many equal bays it is divided into, and their width
    pub count: usize,
    pub width: f64,
    /// the bay lines, one more than there are bays, as places along the segment
    pub lines: Vec<f64>,
    /// where the middle of the mullion on each line is. Between two bays that is the line itself; the first and the last
    /// stand inside the run
    pub mullions: Vec<f64>,
}

/// The bays of a run, all of them known before any joint: "the count and width they fix the mullion lines that guests snap
/// to" (4.6).
#[derive(Clone, Debug, PartialEq)]
pub struct Glazing {
    run: PathMember,
    /// the elevation of the underside of the bottom rail
    pub foot: f64,
    /// the middle of each rail in between, as an elevation, bottom up
    rails: Vec<f64>,
    mullion: f64,
    corner_posts: bool,
    pub bays: Vec<BayRun>,
}

/// What a guest takes out of a segment: a range along it and one of elevations.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hole {
    pub seg: usize,
    pub along: [f64; 2],
    pub up: [f64; 2],
}

/// The members of a run of glazing.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct GlazingSolid {
    /// tagged with their role, `mullion`, `rail` or `glass`, and as `part` with the segment they belong to
    pub cells: Vec<Cell>,
    /// what was too thin to keep (`N-SLIVER`)
    pub dropped: Vec<Cell>,
}

const MULLION: &str = "mullion";
const RAIL: &str = "rail";
const PANE: &str = "glass";
const ROLES: [&str; 3] = [MULLION, RAIL, PANE];

type Range = [f64; 2];

fn overlap(a: Range, b: Range) -> f64 {
    a[1].min(b[1]) - a[0].max(b[0])
}

impl Glazing {
    pub fn new(spec: &GlazingSpec) -> Result<Glazing, Refusal> {
        let w = spec.mullion;
        let member = &spec.run.member;
        let deep = member.segs.iter().map(|s| s.left + s.right);
        let deep = deep.fold(f64::INFINITY, f64::min);
        if !(w >= MIN_FEATURE && deep >= 3.0 * MIN_FEATURE) {
            let message = format!(
                "a mullion {} wide and {} deep is too thin to be built",
                say(w),
                say(deep)
            );
            return Err(Refusal::new(codes::E_THIN, message));
        }
        let least = w + LEAST_PANE;
        range(
            "`bays` of a run of glazing",
            spec.bays,
            least,
            f64::INFINITY,
        )?;
        range(
            "the sill of a run of glazing",
            spec.sill,
            0.0,
            f64::INFINITY,
        )?;
        let mut rails = spec.rails.to_vec();
        rails.sort_by(f64::total_cmp);
        // The bottom rail is where a rail at half its height would be.
        let mut below = w / 2.0;
        for r in &rails {
            if !(r - below >= least) {
                let message = format!(
                    "the rail at {} has no pane between it and the rail below, whose middle is at {}: they have to be {} apart",
                    say(*r),
                    say(below),
                    say(least)
                );
                return Err(Refusal::new(codes::E_RANGE, message));
            }
            below = *r;
        }
        let foot = member.base + spec.sill;
        let n = member.segs.len();
        let bays: Result<Vec<BayRun>, Refusal> = member
            .segs
            .iter()
            .enumerate()
            .map(|(i, seg)| {
                let corner = [i > 0, i + 1 < n].map(|inner| inner || spec.run.closed);
                bay_run(seg, spec, corner).ok_or_else(|| {
                    let message = format!(
                        "the bays of `{}`, which is {} long, leave no room for a pane between mullions {} wide",
                        spec.run.edge_name(i),
                        say((seg.b - seg.a).length()),
                        say(w)
                    );
                    Refusal::new(codes::E_RANGE, message)
                })
            })
            .collect();
        Ok(Glazing {
            run: spec.run.clone(),
            foot,
            rails: rails.iter().map(|r| foot + r).collect(),
            mullion: w,
            corner_posts: spec.corner_posts,
            bays: bays?,
        })
    }

    /// The member that the joints are solved with: it stands where the run is built, from its sill up.
    pub fn standing(&self) -> PlanMember {
        PlanMember {
            base: self.foot,
            ..self.run.member.clone()
        }
    }

    // ---- Values (8.2) ----

    pub fn length(&self) -> f64 {
        self.bays.iter().map(|b| b.length).sum()
    }

    pub fn bay_count(&self) -> usize {
        self.bays.iter().map(|b| b.count).sum()
    }

    /// The nominal area of the run, frame and glass, from its sill to the head of each segment.
    pub fn area(&self, heads: &[f64]) -> f64 {
        let head = |i: usize| heads.get(i).or(heads.last()).copied();
        let runs = self.bays.iter().enumerate();
        runs.map(|(i, b)| b.length * (head(i).unwrap_or(self.foot) - self.foot))
            .sum()
    }

    // ---- Anchors ----

    /// A face as an anchor (4.3): that of the member, but what a void in it is bounded by are its mullions. `head` is the
    /// resolved head of the segment.
    pub fn face_anchor(&self, face: FaceId, head: f64) -> Option<Anchor> {
        let anchor = self.run.face_anchor(face, head)?;
        let seg = self.run.member.segs.get(face.seg)?;
        let run = self.bays.get(face.seg)?;
        let on_face = |t: &f64| {
            let p = seg.a + direction(seg) * *t;
            anchor.frame.local_point(p.with_z(0.0)).x
        };
        let mut bays: Vec<f64> = run.mullions.iter().map(on_face).collect();
        if face.side == WallSide::Left {
            bays.reverse();
        }
        Some(Anchor {
            host: HostForm::Framed {
                bays,
                depth: seg.left + seg.right,
                mullion: self.mullion,
            },
            ..anchor
        })
    }

    /// What a void laid in a face takes out of the run.
    pub fn hole(&self, face: FaceId, void: &Void) -> Option<Hole> {
        let seg = self.run.member.segs.get(face.seg)?;
        let at = |u: f64| along(seg, void.frame.point(V3::X * u).xy());
        let [a, b] = void.u.map(at);
        Some(Hole {
            seg: face.seg,
            along: [a.min(b), a.max(b)],
            up: void.v.map(|v| void.frame.origin.z + v),
        })
    }

    // ---- The solid ----

    /// The members of the run (8.2). `heads` are the resolved heads of the segments, `joints` those of
    /// [`Glazing::standing`], `others` the other runs of glazing it may make a corner with, and `holes` what its guests
    /// take, in document order. The bays are filled as if no guest were there, for the claims to empty; but over a guest,
    /// and under one that does not reach the foot, there is a rail with the panes that go on beyond it. A guest that cannot
    /// be where it is ([`Host::admit`] says why) changes nothing.
    pub fn solid(
        &self,
        heads: &[f64],
        joints: &MemberJoints,
        others: &[&PlanMember],
        holes: &[Hole],
    ) -> Result<GlazingSolid, Refusal> {
        let member = &self.run.member;
        let w = self.mullion;
        let mut runs: Vec<&PlanMember> = vec![member];
        runs.extend(others);
        let head = |i: usize| heads.get(i).or(heads.last()).copied();
        let tops: Vec<f64> = (0..member.segs.len())
            .map(|i| head(i).or(member.top).unwrap_or(self.foot))
            .collect();
        let highest = tops.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        if !(highest - self.foot >= 2.0 * w + LEAST_PANE) {
            let message = format!(
                "a run of glazing {} high has no room for a pane between its rails",
                say(highest - self.foot)
            );
            return Err(Refusal::new(codes::E_RANGE, message));
        }
        if let Some(r) = self
            .rails
            .iter()
            .find(|r| *r + w * 1.5 + LEAST_PANE > highest + T_ON)
        {
            let message = format!(
                "the rail at {} does not fit under the head of the run, which is {} above its sill",
                say(r - self.foot),
                say(highest - self.foot)
            );
            return Err(Refusal::new(codes::E_RANGE, message));
        }

        let mut out = GlazingSolid::default();
        for (i, ((seg, bays), top)) in member.segs.iter().zip(&self.bays).zip(tops).enumerate() {
            let mut taken: Vec<&Hole> = Vec::new();
            for hole in holes.iter().filter(|h| h.seg == i) {
                let before: Vec<(Range, Range)> = taken.iter().map(|h| (h.along, h.up)).collect();
                if bays.takes(hole.along, w)
                    && fault(hole.along, hole.up, &before, w, self.foot, top).is_none()
                {
                    taken.push(hole);
                }
            }
            let bands = joints.segs.get(i).map_or(&[][..], Vec::as_slice);
            let split: Vec<_> = bands
                .iter()
                .map(|b| stretches(seg, member.inst, b, &runs))
                .collect();
            for (k, (band, (parts, cuts))) in bands.iter().zip(&split).enumerate() {
                // The stretches of the band that goes on below or above, if one does.
                let next = |k: Option<usize>, z: f64, end: fn(&crate::kinds::JointBand) -> f64| {
                    let k = k.filter(|k| bands.get(*k).is_some_and(|b| (end(b) - z).abs() <= T_ON));
                    k.and_then(|k| split.get(k)).map_or(&[][..], |s| &s.0)
                };
                let column = Columns {
                    glazing: self,
                    seg,
                    bays,
                    holes: &taken,
                    foot: self.foot,
                    top,
                    z: [band.z0, band.z1],
                    below: next(k.checked_sub(1), band.z0, |b| b.z1),
                    above: next(Some(k + 1), band.z1, |b| b.z0),
                };
                let mut cells = Vec::new();
                for part in parts {
                    column.fill(part, &mut cells);
                }
                for cut in cuts {
                    let tagged = cells.into_iter().flat_map(|c: Cell| {
                        let tag = c.tag.clone();
                        let rest = Solid { cells: vec![c] }.subtract_region(cut).0;
                        rest.cells.into_iter().map(move |c| c.stamped(&tag, 0))
                    });
                    cells = tagged.collect();
                }
                for c in &mut cells {
                    c.tag.inst = member.inst;
                    c.tag.part = i as u16;
                }
                out.cells.append(&mut cells);
            }
        }
        if out.cells.iter().any(Cell::is_sliver) {
            let settled = settle(out.cells);
            (out.cells, out.dropped) = (settled.cells, settled.dropped);
        }
        Ok(out)
    }
}

impl GlazingSolid {
    /// The cells of a role: `mullion`, `rail` or `glass`.
    pub fn role<'a>(&'a self, role: &'a str) -> impl Iterator<Item = &'a Cell> {
        self.cells.iter().filter(move |c| *c.tag.role == *role)
    }

    /// One part per segment and role. `materials` has one key for the mullions and the rails, `frame`, but the cells keep
    /// their own role: the checker looks for them by it (12.3 H1).
    pub fn parts(&self, materials: &Materials) -> Vec<Part> {
        let mut out: Vec<Part> = Vec::new();
        for c in &self.cells {
            let known = out
                .iter_mut()
                .find(|p| p.piece == c.tag.part && p.role == c.tag.role);
            match known {
                Some(p) => p.solid.cells.push(c.clone()),
                None => out.push(Part {
                    solid: Solid {
                        cells: vec![c.clone()],
                    },
                    material: if *c.tag.role == *PANE {
                        materials.glass
                    } else {
                        materials.frame
                    },
                    role: c.tag.role.clone(),
                    piece: c.tag.part,
                }),
            }
        }
        let order = |p: &Part| ROLES.iter().position(|r| *p.role == **r);
        out.sort_by_key(|p| (p.piece, order(p)));
        out
    }
}

/// The equal bays of a segment: "`n = max(1, round(L / bays))` equal bays of width `L / n`". None where a bay has no room
/// for a pane.
fn bay_run(seg: &MemberSeg, spec: &GlazingSpec, corner: [bool; 2]) -> Option<BayRun> {
    let w = spec.mullion;
    let length = (seg.b - seg.a).length();
    let count = round_int(length / spec.bays).max(1) as usize;
    let width = length / count as f64;
    let last = count as f64;
    let line = |i: usize| length * (i as f64 / last);
    let lines: Vec<f64> = (0..=count).map(line).collect();
    let mut mullions = lines.clone();
    let [at_start, at_end] = corner;
    // A corner without a post has no mullion, and its line is where the path turns.
    let post = |corner: bool| !corner || spec.corner_posts;
    if let Some(m) = mullions.first_mut().filter(|_| post(at_start)) {
        *m = Stop::nominal(seg, at_start, 1.0).post(w, 0.0, 1.0) - w / 2.0;
    }
    if let Some(m) = mullions.last_mut().filter(|_| post(at_end)) {
        *m = Stop::nominal(seg, at_end, -1.0).post(w, length, -1.0) + w / 2.0;
    }
    let pairs = mullions.iter().zip(mullions.iter().skip(1));
    let wide = pairs.map(|(a, b)| b - a).all(|b| b >= w + LEAST_PANE);
    wide.then_some(BayRun {
        length,
        count,
        width,
        lines,
        mullions,
    })
}

impl BayRun {
    /// Whether a range runs from the face of one mullion to that of another.
    fn takes(&self, [a, b]: Range, mullion: f64) -> bool {
        let on = |t: f64| self.mullions.iter().any(|m| (m - t).abs() <= TOL);
        on(a - mullion / 2.0) && on(b + mullion / 2.0) && b > a
    }
}

// ---- Columns ----

/// The bays and mullions of a segment in one band.
struct Columns<'a> {
    glazing: &'a Glazing,
    seg: &'a MemberSeg,
    bays: &'a BayRun,
    holes: &'a [&'a Hole],
    foot: f64,
    top: f64,
    z: Range,
    /// what stands of the segment right below and right above the band
    below: &'a [Stretch],
    above: &'a [Stretch],
}

/// Two members of a frame with less than a pane between them are one, unless a guest is what lies between.
fn merged(mut bars: Vec<Range>, holes: &[Range]) -> Vec<Range> {
    bars.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let mut out: Vec<Range> = Vec::new();
    for [lo, hi] in bars {
        match out.last_mut() {
            Some(last)
                if lo - last[1] < LEAST_PANE
                    && !holes
                        .iter()
                        .any(|h| h[0] >= last[1] - TOL && h[1] <= lo + TOL) =>
            {
                last[1] = last[1].max(hi);
            }
            _ => out.push([lo, hi]),
        }
    }
    out
}

impl Columns<'_> {
    /// The rails a bay has to have: at its foot, at its head, over and under each guest, and where it stands on or under
    /// something else than its own frame.
    fn frame(&self, holes: &[Range], extra: &[Range]) -> Vec<Range> {
        let (foot, top, w) = (self.foot, self.top, self.glazing.mullion);
        let to_foot = |h: &Range| h[0] <= foot + TOL;
        let mut bars = vec![[(top - w).max(foot), top]];
        if !holes.iter().any(to_foot) {
            bars.push([foot, (foot + w).min(top)]);
        }
        for h in holes {
            bars.push([h[1], (h[1] + w).min(top)]);
            if !to_foot(h) {
                bars.push([(h[0] - w).max(foot), h[0]]);
            }
        }
        let clear = |e: &&Range| holes.iter().all(|h| overlap(**e, *h) <= TOL);
        bars.extend(extra.iter().filter(clear));
        merged(bars, holes)
    }

    /// All the rails of a bay, with those that its guests will take out.
    fn rails(&self, holes: &[Range], extra: &[Range]) -> Vec<Range> {
        let (foot, w) = (self.foot, self.glazing.mullion);
        let frame = self.frame(holes, extra);
        let mut out = frame.clone();
        let mut stops = frame;
        for h in holes.iter().filter(|h| h[0] <= foot + TOL) {
            let bar = [foot, (foot + w).min(h[1])];
            out.push(bar);
            stops.push(bar);
        }
        for r in &self.glazing.rails {
            let bar = [r - w / 2.0, r + w / 2.0];
            if stops.iter().all(|s| overlap(bar, *s) <= -LEAST_PANE + T_ON) && bar[1] < self.top {
                out.push(bar);
            }
        }
        out.sort_by(|a, b| a[0].total_cmp(&b[0]));
        out
    }

    /// Cells over a range of heights, less what is outside the band.
    fn put(&self, ends: [Plane; 2], role: &'static str, [z0, z1]: Range, out: &mut Vec<Cell>) {
        let z = [z0.max(self.z[0]), z1.min(self.z[1])];
        let deep = self.seg.left + self.seg.right;
        let half = (role == PANE).then_some(GLASS.min(deep / 3.0) / 2.0);
        if let Some(mut cell) = piece(self.seg, ends, half, z) {
            cell.tag.role = Sym::from(role);
            out.push(cell);
        }
    }

    /// Rails, and what there is between them.
    fn stack(&self, ends: [Plane; 2], rails: &[Range], between: &'static str, out: &mut Vec<Cell>) {
        let mut from = self.foot;
        for r in rails {
            self.put(ends, between, [from, r[0]], out);
            self.put(ends, RAIL, *r, out);
            from = r[1];
        }
        self.put(ends, between, [from, self.top], out);
    }

    /// The rails that close a bay where it goes on over what it does not stand on itself: the head of a wall its lower part
    /// ends at.
    fn closing(&self, bay: Range) -> Vec<Range> {
        let open = |next: &[Stretch]| {
            let over = |s: &Stretch| overlap(bay, [s.from.mid, s.to.mid]).max(0.0);
            bay[1] - bay[0] - next.iter().map(over).sum::<f64>() > MIN_FEATURE
        };
        let ([z0, z1], w) = (self.z, self.glazing.mullion);
        let mut out = Vec::new();
        if z0 > self.foot + TOL && open(self.below) {
            out.push([z0, (z0 + w).min(self.top)]);
        }
        if z1 < self.top - TOL && open(self.above) {
            out.push([(z1 - w).max(self.foot), z1]);
        }
        out
    }

    /// A bay between two planes, `bay` along the segment.
    fn bay(&self, ends: [Plane; 2], bay: Range, out: &mut Vec<Cell>) {
        let here = self.holes.iter().filter(|h| overlap(bay, h.along) > TOL);
        let holes: Vec<Range> = here.map(|h| h.up).collect();
        self.stack(ends, &self.rails(&holes, &self.closing(bay)), PANE, out);
    }

    /// A mullion between two bays. A guest that takes both of them takes its part of it, and the rail over the guest runs
    /// through under what is left.
    fn mullion(&self, at: f64, out: &mut Vec<Cell>) {
        let half = self.glazing.mullion / 2.0;
        let ends = [
            across(self.seg, at - half).flipped(),
            across(self.seg, at + half),
        ];
        let here = self
            .holes
            .iter()
            .filter(|h| h.along[0] < at && at < h.along[1]);
        let holes: Vec<Range> = here.map(|h| h.up).collect();
        let mut rails = self.frame(&holes, &[]);
        rails.retain(|r| {
            let beside = |h: &Range| (h[1] - r[0]).abs() <= TOL || (h[0] - r[1]).abs() <= TOL;
            holes.iter().any(beside)
        });
        self.stack(ends, &rails, MULLION, out);
    }

    /// The members of one stretch.
    fn fill(&self, s: &Stretch, out: &mut Vec<Cell>) {
        let w = self.glazing.mullion;
        let has_post = |stop: &Stop| stop.how == Stops::Butt || self.glazing.corner_posts;
        let posts = [has_post(&s.from), has_post(&s.to)];
        let face = |post: bool, stop: &Stop, end: f64, way: f64| match post {
            true => stop.post(w, end, way),
            false => stop.whole,
        };
        let mut f0 = face(posts[0], &s.from, 0.0, 1.0);
        let mut f1 = face(posts[1], &s.to, self.bays.length, -1.0);
        let inner = self.bays.lines.len().saturating_sub(1);
        let lines: Vec<f64> = self
            .bays
            .lines
            .iter()
            .take(inner)
            .skip(1)
            .copied()
            .collect();
        // A mullion with no room for a pane between it and an end is one with the post there, or left out where glass meets
        // glass.
        for t in &lines {
            if posts[0] && t + w / 2.0 > f0 && t - w / 2.0 < f0 + LEAST_PANE {
                f0 = t + w / 2.0;
            }
        }
        for t in lines.iter().rev() {
            if posts[1] && t - w / 2.0 < f1 && t + w / 2.0 > f1 - LEAST_PANE {
                f1 = t - w / 2.0;
            }
        }
        let whole = [self.foot, self.top];
        if f1 - f0 < LEAST_PANE && posts != [false; 2] {
            return self.put([s.from.plane, s.to.plane], MULLION, whole, out);
        }
        let mut left = (s.from.plane, f0);
        if posts[0] {
            let inside = across(self.seg, f0);
            self.put([s.from.plane, inside], MULLION, whole, out);
            left.0 = inside.flipped();
        }
        for t in lines {
            let (a, b) = (t - w / 2.0, t + w / 2.0);
            if a < f0 + LEAST_PANE - T_ON || b > f1 - LEAST_PANE + T_ON {
                continue;
            }
            self.bay([left.0, across(self.seg, a)], [left.1, a], out);
            self.mullion(t, out);
            left = (across(self.seg, b).flipped(), b);
        }
        let inside = across(self.seg, f1);
        let end = if posts[1] { inside } else { s.to.plane };
        self.bay([left.0, end], [left.1, f1], out);
        if posts[1] {
            self.put([inside.flipped(), s.to.plane], MULLION, whole, out);
        }
    }
}

// ---- Guests (4.4) ----

/// Why a guest cannot take a range of bays from one height to another, if it cannot: it needs a rail of the run, as high as
/// the mullions are wide, over it, and between it and any other guest.
fn fault(
    u: Range,
    [z0, z1]: Range,
    others: &[(Range, Range)],
    w: f64,
    foot: f64,
    top: f64,
) -> Option<(&'static str, String)> {
    if z1 > top - w + TOL {
        let message = format!(
            "its head would be {} above the foot of the run; under the rail at the head there are {}",
            say(z1 - foot),
            say(top - w - foot)
        );
        return Some((codes::E_OPENING_OFF_FACE, message));
    }
    if z1 < foot + LEAST_PANE {
        let message = "it ends below the run and takes nothing from it".to_string();
        return Some((codes::E_OPENING_OFF_FACE, message));
    }
    if z0 > foot + TOL && z0 < foot + LEAST_PANE {
        let message = format!(
            "its sill is {} above the foot of the run, too little for a rail under it: put it at the foot, or {} above it",
            say(z0 - foot),
            say(w)
        );
        return Some((codes::E_RANGE, message));
    }
    others
        .iter()
        .any(|(along, up)| overlap(u, *along) > TOL && overlap([z0, z1], *up) > -w + TOL)
        .then(|| {
            let message = format!(
                "another guest takes that bay: one over the other they need {} between them for a rail",
                say(w)
            );
            (codes::E_OPENING_OVERLAP, message)
        })
}

/// The mullion lines, their width and the depth of a framed face.
fn framed(face: &Anchor) -> Option<(&[f64], f64, f64)> {
    match &face.host {
        HostForm::Framed {
            bays,
            depth,
            mullion,
        } => Some((bays, *mullion, *depth)),
        _ => None,
    }
}

pub(super) fn is_framed(face: &Anchor) -> bool {
    framed(face).is_some()
}

/// Where a bay begins along a face, right of its left mullion. The bays are counted from the left as seen from outside,
/// from 0.
pub(super) fn bay_start(face: &Anchor, i: u32) -> Result<f64, Refusal> {
    let Some((bays, w, _)) = framed(face) else {
        let message = format!(
            "`bay({i})` is a place in a run of glazing, and `{}` is not one",
            face.name
        );
        return Err(Refusal::new(codes::E_ANCHOR, message));
    };
    let count = bays.len().saturating_sub(1);
    let line = bays.get(i as usize).filter(|_| (i as usize) < count);
    line.map(|b| b + w / 2.0).ok_or_else(|| {
        let message = format!(
            "`bay({i})` is not in `{}`, which has {count} bays; the first is `bay(0)`",
            face.name
        );
        Refusal::new(codes::E_RANGE, message)
    })
}

/// The width between the first mullion of a face and the last.
pub(super) fn all_bays(face: &Anchor) -> Option<f64> {
    let (bays, w, _) = framed(face)?;
    Some(bays.last()? - bays.first()? - w)
}

/// How far up a face the underside of the rail at its head is.
pub(super) fn under_head(face: &Anchor) -> f64 {
    face.extent.y - framed(face).map_or(0.0, |(_, w, _)| w)
}

/// How wide the void of a guest of one bay is, by the bay that a place along the face is in.
pub(super) fn bay_width(face: &Anchor, at: f64) -> Option<f64> {
    let (bays, w, _) = framed(face)?;
    let pairs = bays.iter().zip(bays.iter().skip(1));
    pairs
        .map(|(a, b)| (((a + b) / 2.0 - at).abs(), b - a - w))
        .reduce(|best, next| if next.0 < best.0 - TOL { next } else { best })
        .map(|(_, wide)| wide)
}

/// The range of a guest: "a guest replaces whole bays, and its position snaps to the mullion lines". Of the bays that a
/// guest `width` wide fills from mullion to mullion, those whose middle is nearest to `at`.
pub(super) fn whole_bays(
    face: &Anchor,
    at: f64,
    width: f64,
    class: &str,
) -> Result<Range, Refusal> {
    let (bays, w, _) = framed(face).unwrap_or((&[], 0.0, 0.0));
    let faces = |i: usize, j: usize| Some([bays.get(i)? + w / 2.0, bays.get(j)? - w / 2.0]);
    let every = (0..bays.len()).flat_map(|i| (i + 1..bays.len()).filter_map(move |j| faces(i, j)));
    every
        .filter(|[a, b]| (b - a - width).abs() <= TOL)
        .reduce(|best, next| {
            let off = |[a, b]: Range| ((a + b) / 2.0 - at).abs();
            if off(next) < off(best) - TOL {
                next
            } else {
                best
            }
        })
        .ok_or_else(|| {
            let one = bay_width(face, at).unwrap_or(0.0);
            let message = format!(
                "the {class} is {} wide with its frame, and in `{}` it has to fill whole bays: one here is {} between its mullions. Without `width` it takes that",
                say(width),
                face.name,
                say(one)
            );
            Refusal::new(codes::E_RANGE, message)
        })
}

/// Whether a void may be where it is in a run of glazing: under a rail of the run, clear of other guests, and with its two
/// mullions standing beside it as built, which they do not where the run ends at a joint or in a corner without a post.
pub(super) fn admit(host: &Host, void: &Void, name: &str) -> Result<(), Refusal> {
    let face = host.face;
    let no = |code: &'static str, why: String| {
        let message = format!("the {name} cannot be where it is in `{}`: {why}", face.name);
        Err(Refusal::new(code, message))
    };
    let Some((_, w, depth)) = framed(face) else {
        return no(codes::E_ANCHOR, "that is no run of glazing".into());
    };
    let f = &face.frame;
    let heights = host.built.iter().flat_map(|c| &c.verts);
    let heights = heights.map(|p| f.local_point(p.to_v3()).y);
    let foot = heights.fold(f64::INFINITY, f64::min);
    let others: Vec<(Range, Range)> = host
        .voids
        .iter()
        .filter(|v| v.frame.z.dot(f.z).abs() > 1.0 - 1.0e-9)
        .map(|v| {
            let at = |x: f64, y: f64| f.local_point(v.frame.point(V3::new(x, y, 0.0)));
            let (a, b) = (at(v.u[0], v.v[0]), at(v.u[1], v.v[1]));
            ([a.x.min(b.x), a.x.max(b.x)], [a.y, b.y])
        })
        .collect();
    if let Some((code, why)) = fault(void.u, void.v, &others, w, foot, face.extent.y) {
        return no(code, why);
    }
    let mullions = || host.built.iter().filter(|c| *c.tag.role == *MULLION);
    let sides = [
        faces_on(mullions(), f, 0.0, 1.0),
        faces_on(mullions(), f, -depth, -1.0),
    ];
    let up = [void.v[0].max(foot), void.v[1]];
    let posts = [
        ("left", [void.u[0] - w, void.u[0]]),
        ("right", [void.u[1], void.u[1] + w]),
    ];
    for (side, along) in posts {
        let post = rectangle(along, up);
        if !sides.iter().all(|s| is_covered(&post, s)) {
            let why = format!(
                "no mullion stands on its {side} side over its whole height, because the run ends there at a joint or in a corner without a post"
            );
            return no(codes::E_OPENING_OFF_FACE, why);
        }
    }
    Ok(())
}
