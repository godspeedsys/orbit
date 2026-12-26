//! Work package: Floors, plan, solids, site. What stands in the way in plan: the strips of wall-like members, the
//! footprints of masses and obstacles, how strip ends are drawn on to what they meet (4.7 rule 1), and the small convex
//! polygon geometry the plan solver needs before anything is on the lattice.

use crate::ids::{InstId, Sym};
use crate::kinds::{MemberSeg, PlanMember};
use crate::num::{Rect2, MIN_FEATURE, TOL, T_IN, T_ON, T_SNAP, T_VTX, V2};

/// A range along a line, low end first.
pub(super) type Span = (f64, f64);

/// The sine of the angle from which a strip is taken to run into the side of another and not on from its end.
const ACROSS: f64 = 0.5;

/// Two edges are parallel when the sine of the angle between them is at most this.
const LEVEL: f64 = 1.0e-3;

// ---- Convex polygons ----

/// The items of a ring, each with the one after it, the last with the first.
pub(super) fn sides(ring: &[V2]) -> impl Iterator<Item = (V2, V2)> + '_ {
    ring.iter()
        .copied()
        .zip(ring.iter().copied().cycle().skip(1))
}

/// Positive for a counter-clockwise ring. Measured from the first vertex, so the place in the world costs nothing.
pub(super) fn area(ring: &[V2]) -> f64 {
    let Some(&o) = ring.first() else { return 0.0 };
    sides(ring).map(|(a, b)| (a - o).cross(b - o)).sum::<f64>() / 2.0
}

pub(super) fn perimeter(ring: &[V2]) -> f64 {
    sides(ring).map(|(a, b)| (b - a).length()).sum()
}

/// Whether a polygon is wider than `T_IN` or so, and not a residue of rounding.
pub(super) fn has_width(ring: &[V2]) -> bool {
    ring.len() > 2 && area(ring) > perimeter(ring) * T_IN
}

pub(super) fn middle(ring: &[V2]) -> V2 {
    let sum = ring.iter().fold(V2::ZERO, |s, p| s + *p);
    sum / ring.len().max(1) as f64
}

/// The part of a convex polygon where `f`, an affine function, is not negative.
pub(in crate::kinds) fn clip(ring: &[V2], f: impl Fn(V2) -> f64) -> Vec<V2> {
    let mut out = Vec::with_capacity(ring.len() + 1);
    for (a, b) in sides(ring) {
        let (fa, fb) = (f(a), f(b));
        if fa >= 0.0 {
            out.push(a);
        }
        if (fa > 0.0 && fb < 0.0) || (fa < 0.0 && fb > 0.0) {
            out.push(a + (b - a) * (fa / (fa - fb)));
        }
    }
    out
}

/// The part of one convex polygon that is in another or within `reach` of one of its sides.
pub(super) fn common(ring: &[V2], other: &[V2], reach: f64) -> Vec<V2> {
    let mut out = ring.to_vec();
    for (p, q) in sides(other) {
        if let Some(d) = (q - p).normalized() {
            out = clip(&out, |x| d.cross(x - p) + reach);
        }
    }
    out
}

/// Whether a point is inside a counter-clockwise convex polygon or within `reach` of its side lines.
pub(super) fn holds(ring: &[V2], p: V2, reach: f64) -> bool {
    ring.len() > 2
        && sides(ring)
            .filter_map(|(a, b)| Some((a, (b - a).normalized()?)))
            .all(|(a, d)| d.cross(p - a) >= -reach)
}

/// The point of a segment that is nearest to `p`.
pub(super) fn nearest(p: V2, a: V2, b: V2) -> V2 {
    let ab = b - a;
    let l2 = ab.dot(ab);
    let t = if l2 > 0.0 {
        ((p - a).dot(ab) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    a + ab * t
}

/// Whether the way straight from one point to another crosses a counter-clockwise convex polygon.
pub(super) fn meets(ring: &[V2], from: V2, to: V2) -> bool {
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    for (a, b) in sides(ring) {
        let (f, t) = ((b - a).cross(from - a), (b - a).cross(to - a));
        let at = f / (f - t);
        match (f >= 0.0, t >= 0.0) {
            (true, true) => {}
            (true, false) => hi = hi.min(at),
            (false, true) => lo = lo.max(at),
            (false, false) => return false,
        }
    }
    lo < hi
}

/// The least and the greatest of `f` over some points; None when there are none.
pub(super) fn reach_of(points: &[V2], f: impl Fn(V2) -> f64) -> Option<Span> {
    points
        .iter()
        .map(|p| f(*p))
        .fold(None, |r: Option<Span>, x| match r {
            None => Some((x, x)),
            Some((lo, hi)) => Some((lo.min(x), hi.max(x))),
        })
}

/// Where two edges run along one another: the common range, measured along the first from its start. The shorter is
/// judged against the line of the longer, because a short edge on the lattice has no direction to speak of.
pub(super) fn shared((a, b): (V2, V2), (p, q): (V2, V2), reach: f64) -> Option<Span> {
    let d = (b - a).normalized()?;
    let e = (q - p).normalized()?;
    let (la, lb) = ((b - a).length(), (q - p).length());
    let on = |x: V2, o: V2, along: V2| along.cross(x - o).abs() <= reach;
    let close = if la >= lb {
        on(p, a, d) && on(q, a, d)
    } else {
        on(a, p, e) && on(b, p, e)
    };
    if !close {
        return None;
    }
    let (s, t) = (d.dot(p - a), d.dot(q - a));
    let (lo, hi) = (s.min(t).max(0.0), s.max(t).min(la));
    (hi > lo).then_some((lo, hi))
}

/// The bounds of some points.
pub(super) fn box_of<'a>(points: impl IntoIterator<Item = &'a V2>) -> Rect2 {
    Rect2::from_points(points.into_iter().copied())
}

/// Whether two rectangles come within `reach` of one another.
pub(super) fn near(a: &Rect2, b: &Rect2, reach: f64) -> bool {
    a.min.x <= b.max.x + reach
        && b.min.x <= a.max.x + reach
        && a.min.y <= b.max.y + reach
        && b.min.y <= a.max.y + reach
}

// ---- Walls ----

/// The line a strip runs along.
#[derive(Clone, Debug)]
pub(super) struct Run {
    pub a: V2,
    pub dir: V2,
    pub length: f64,
}

impl Run {
    pub fn along(&self, p: V2) -> f64 {
        self.dir.dot(p - self.a)
    }
}

/// One thing that closes in plan: a segment of a member, or a convex piece of a mass or an obstacle.
#[derive(Clone, Debug)]
pub(super) struct Wall {
    pub inst: InstId,
    /// the segment, or the piece of the footprint
    pub part: u32,
    pub label: Option<Sym>,
    /// None for a mass and for an obstacle
    pub run: Option<Run>,
    /// whether its top is `auto`
    pub auto: bool,
    /// convex and counter-clockwise: the strip first, then what its ends were drawn on by
    pub rings: Vec<Vec<V2>>,
}

impl Wall {
    pub fn of_piece(inst: InstId, part: u32, ring: &[V2]) -> Option<Wall> {
        Some(Wall {
            inst,
            part,
            label: None,
            run: None,
            auto: false,
            rings: vec![wound(ring)?],
        })
    }

    fn of_seg(inst: InstId, part: u32, seg: &MemberSeg, auto: bool) -> Option<Wall> {
        Some(Wall {
            inst,
            part,
            label: seg.label.clone(),
            run: Some(Run {
                a: seg.a,
                dir: (seg.b - seg.a).normalized()?,
                length: (seg.b - seg.a).length(),
            }),
            auto,
            rings: vec![wound(&seg.strip)?],
        })
    }

    /// The parts of the rings within some ranges along the run. A mass has none, and stays whole.
    pub fn within(&self, spans: &[Span]) -> Vec<Vec<V2>> {
        let Some(run) = &self.run else {
            return self.rings.clone();
        };
        spans
            .iter()
            .flat_map(|(lo, hi)| {
                self.rings.iter().map(move |r| {
                    let r = clip(r, |p| run.along(p) - lo);
                    clip(&r, |p| hi - run.along(p))
                })
            })
            .filter_map(|r| wound(&r))
            .collect()
    }

    /// How far the rings reach along the run.
    pub fn extent(&self) -> Option<Span> {
        let run = self.run.as_ref()?;
        let points: Vec<V2> = self.rings.iter().flatten().copied().collect();
        reach_of(&points, |p| run.along(p))
    }
}

/// A ring without the corners that lie within `T_VTX` of the one before: a cut that falls a hair beside a corner leaves
/// two, and the kernel makes no solid, and so no region, with a side that short.
pub(super) fn tidy(ring: &[V2]) -> Vec<V2> {
    let mut out: Vec<V2> = Vec::with_capacity(ring.len());
    let apart = |p: &V2, q: &V2| (*p - *q).length() > 1.5 * T_VTX;
    for p in ring {
        if out.last().is_none_or(|q| apart(p, q)) {
            out.push(*p);
        }
    }
    while out.len() > 1
        && !out
            .first()
            .zip(out.last())
            .is_some_and(|(p, q)| apart(p, q))
    {
        out.pop();
    }
    out
}

/// The ring counter-clockwise; None when it encloses nothing.
fn wound(ring: &[V2]) -> Option<Vec<V2>> {
    let mut ring = tidy(ring);
    if area(&ring) < 0.0 {
        ring.reverse();
    }
    has_width(&ring).then_some(ring)
}

/// The walls of the members, as far as `takes` wants them: it is asked of every segment, and of a mass as a whole.
pub(super) fn walls(
    members: &[PlanMember],
    takes: impl Fn(&PlanMember, Option<&MemberSeg>) -> bool,
) -> Vec<Wall> {
    let mut out = Vec::new();
    for m in members {
        for (i, seg) in (0u32..).zip(&m.segs) {
            if takes(m, Some(seg)) {
                let auto = seg.top.or(m.top).is_none();
                out.extend(Wall::of_seg(m.inst, i, seg, auto));
            }
        }
        if !m.mass.is_empty() && takes(m, None) {
            let pieces = (0u32..).zip(&m.mass);
            out.extend(pieces.filter_map(|(i, p)| Wall::of_piece(m.inst, i, p)));
        }
    }
    draw_on(&mut out);
    out
}

/// "A strip end within `T_SNAP` of another strip is extended to that strip's far face, so corners between separate walls
/// close" (4.7 rule 1). An end that meets the side of a strip goes on to its far face; one that meets the end of a strip
/// or a mass, which has no far face to fill a corner to, goes on until it touches. Where the other wall ends too, the two
/// make a corner, and all of the end goes on to fill it. Where the other wall has its corner already, the part of an end
/// that looks past it has nothing to close and stays where it is.
fn draw_on(walls: &mut [Wall]) {
    let ends_of = |w: &Wall| {
        let ends = w.run.as_ref();
        ends.map(|r| [(r.a, -r.dir), (r.a + r.dir * r.length, r.dir)])
    };
    // Where the member itself goes on there is a mitre already.
    let goes_on = |i: usize, tip: V2| {
        let own = walls.get(i).map(|w| w.inst);
        walls.iter().enumerate().any(|(j, w)| {
            let met = |e: [(V2, V2); 2]| e.iter().any(|(p, _)| (*p - tip).length() <= T_ON);
            j != i && Some(w.inst) == own && ends_of(w).is_some_and(met)
        })
    };
    // Whether the end of a wall that is nearest to a point makes a corner with what comes there: the member does not go on,
    // and it does not run into the side of a third wall.
    let is_free = |j: usize, at: V2, i: usize| {
        let ends = walls.get(j).and_then(ends_of).into_iter().flatten();
        let nearest = ends.reduce(|a, b| match (b.0 - at).length() < (a.0 - at).length() {
            true => b,
            false => a,
        });
        nearest.is_some_and(|(tip, out)| {
            let ahead = tip + out * (2.0 * T_SNAP);
            let mut others = walls.iter().enumerate().filter(|(k, _)| *k != i && *k != j);
            let strip = |w: &Wall| w.rings.first().cloned().unwrap_or_default();
            !goes_on(j, tip) && !others.any(|(_, w)| holds(&strip(w), ahead, -T_SNAP))
        })
    };
    let boxes: Vec<Rect2> = walls
        .iter()
        .map(|w| box_of(w.rings.iter().flatten()))
        .collect();
    let mut found: Vec<(usize, Vec<V2>)> = Vec::new();
    for (i, wall) in walls.iter().enumerate() {
        let (Some(ends), Some(strip)) = (ends_of(wall), wall.rings.first()) else {
            continue;
        };
        let own = box_of(strip);
        for (tip, out) in ends {
            if goes_on(i, tip) {
                continue;
            }
            let others = walls.iter().zip(&boxes).enumerate();
            let others = others.filter(|(j, (_, b))| *j != i && near(&own, b, 2.0 * T_SNAP));
            for (j, (other, _)) in others {
                let corner = is_free(j, tip, i);
                let rings = other.rings.iter();
                let on = rings.filter_map(|r| drawn(strip, out, other.run.as_ref(), r, corner));
                found.extend(on.map(|r| (i, r)));
            }
        }
    }
    for (i, ring) in found {
        if let Some(w) = walls.get_mut(i) {
            w.rings.push(ring);
        }
    }
}

/// What to add at the end of `strip` that looks along `out`, for it to meet `other`: over its whole width where the two
/// make a `corner`, and otherwise where it has the other ahead of it.
fn drawn(strip: &[V2], out: V2, run: Option<&Run>, other: &[V2], corner: bool) -> Option<Vec<V2>> {
    let across = out.perp();
    let (_, end) = reach_of(strip, |p| out.dot(p))?;
    let tip: Vec<V2> = strip
        .iter()
        .copied()
        .filter(|p| out.dot(*p) >= end - T_IN)
        .collect();
    let (mut right, mut left) = reach_of(&tip, |p| across.dot(p))?;
    let width = left - right;
    if width < MIN_FEATURE {
        return None;
    }
    // What of the other lies ahead of this end.
    let ahead = clip(other, |p| out.dot(p) - end);
    let ahead = clip(&ahead, |p| across.dot(p) - right);
    let ahead = clip(&ahead, |p| left - across.dot(p));
    if !has_width(&ahead) {
        return None;
    }
    let (near, _) = reach_of(&ahead, |p| out.dot(p) - end)?;
    if near > T_SNAP + TOL {
        return None;
    }
    let (sine, side) = match run {
        Some(r) => {
            let sine = out.cross(r.dir);
            // The normal of the far face looks the way the end does.
            (
                sine.abs(),
                if sine < 0.0 {
                    r.dir.perp()
                } else {
                    -r.dir.perp()
                },
            )
        }
        None => (0.0, V2::ZERO),
    };
    let length = if sine >= ACROSS {
        let (lo, hi) = reach_of(other, |p| side.dot(p))?;
        near + (hi - lo + width) / sine
    } else {
        // To where the last of its two edges and its middle has reached the other.
        let entry = |c: f64| {
            let line = clip(&ahead, |p| across.dot(p) - (c - T_ON));
            let line = clip(&line, |p| c + T_ON - across.dot(p));
            reach_of(&line, |p| out.dot(p) - end).map(|r| r.0)
        };
        [right + 2.0 * T_ON, (left + right) / 2.0, left - 2.0 * T_ON]
            .into_iter()
            .filter_map(entry)
            .fold(near, f64::max)
            .min(near + 4.0 * width)
    };
    if !corner {
        let met = clip(&ahead, |p| end + length + T_IN - out.dot(p));
        let (lo, hi) = reach_of(&met, |p| across.dot(p))?;
        // What rounding leaves out is no part of the end.
        right = if lo > right + TOL { lo } else { right };
        left = if hi < left - TOL { hi } else { left };
    }
    let at = |c: f64, s: f64| across * c + out * (end + s);
    let ring = vec![
        at(left, 0.0),
        at(right, 0.0),
        at(right, length),
        at(left, length),
    ];
    let ring = if sine > LEVEL {
        let (_, far) = reach_of(other, |p| side.dot(p))?;
        clip(&ring, |p| far - side.dot(p))
    } else {
        ring
    };
    wound(&ring)
}

/// Which side of a wall an edge of one of its rings is on: `Some(true)` for the left of its travel, None for an end.
pub(super) fn side_of(run: &Run, (p, q): (V2, V2)) -> Option<bool> {
    let d = (q - p).normalized()?;
    (d.cross(run.dir).abs() <= LEVEL).then(|| d.dot(run.dir) < 0.0)
}

/// Takes ranges out of a wall, measured along its run: where an opening is.
pub(super) fn pierce(wall: &mut Wall, holes: &[Span]) {
    let Some((lo, hi)) = wall.extent().filter(|_| !holes.is_empty()) else {
        return;
    };
    wall.rings = wall.within(&less((lo, hi), holes));
}

/// Ranges in order, those that come within `reach` of one another as one.
pub(super) fn merged(mut spans: Vec<Span>, reach: f64) -> Vec<Span> {
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<Span> = Vec::new();
    for s in spans {
        match out.last_mut() {
            Some(l) if s.0 <= l.1 + reach => l.1 = l.1.max(s.1),
            _ => out.push(s),
        }
    }
    out
}

/// What the cuts leave of a range, in order, but for ends shorter than the smallest feature.
pub(super) fn less((mut at, end): Span, cuts: &[Span]) -> Vec<Span> {
    let mut cuts = cuts.to_vec();
    cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    for (lo, hi) in cuts {
        out.push((at, lo.min(end)));
        at = at.max(hi);
    }
    out.push((at, end));
    out.retain(|(lo, hi)| hi - lo > MIN_FEATURE);
    out
}
