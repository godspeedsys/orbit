//! Work package: Floors, plan, solids, site. What the walls leave of the plan: the free ground cut into convex pieces,
//! which of them the outside reaches (4.7 rule 2, 13.6 steps 1 to 4), and the outlines round the rest.

use std::collections::{BTreeMap, VecDeque};

use super::strips::{
    area, box_of, clip, has_width, less, middle, near, perimeter, shared, sides, tidy, Span, Wall,
};
use crate::ids::Sym;
use crate::kernel::path::snap2;
use crate::kernel::Region2;
use crate::num::{from_lattice, Rect2, MIN_FEATURE, T_IN, T_SEP, T_SNAP, V2, WORLD_MAX};
use crate::value::Path2;

/// How far the plan reaches beyond the walls: "a rectangle one metre larger" (13.6).
const MARGIN: f64 = 1.0;

/// Free ground, in convex pieces, grouped into the parts that hang together.
#[derive(Debug)]
pub(super) struct Field {
    pub pieces: Vec<Vec<V2>>,
    boxes: Vec<Rect2>,
    /// the group of each piece
    pub group: Vec<usize>,
    /// by group: whether the outside reaches it
    pub outside: Vec<bool>,
    pub frame: Rect2,
}

/// The walls' bounds and a margin; None without walls.
pub(super) fn frame_of<'a>(rings: impl Iterator<Item = &'a Vec<V2>>) -> Option<Rect2> {
    let b = Rect2::from_points(rings.flatten().copied());
    let inside = |v: f64| v.clamp(-WORLD_MAX, WORLD_MAX);
    (!b.is_empty()).then(|| Rect2 {
        min: V2::new(inside(b.min.x - MARGIN), inside(b.min.y - MARGIN)),
        max: V2::new(inside(b.max.x + MARGIN), inside(b.max.y + MARGIN)),
    })
}

pub(super) fn region<'a>(rings: impl IntoIterator<Item = &'a Vec<V2>>) -> Region2 {
    let snap = |r: &Vec<V2>| r.iter().map(|p| snap2(*p)).collect();
    Region2 {
        pieces: rings.into_iter().map(snap).collect(),
    }
}

pub(super) fn flat(region: &Region2) -> Vec<Vec<V2>> {
    let point = |[x, y]: &[i64; 2]| V2::new(from_lattice(*x), from_lattice(*y));
    region
        .pieces
        .iter()
        .map(|p| p.iter().map(point).collect())
        .collect()
}

fn corners(r: &Rect2) -> Vec<V2> {
    vec![
        r.min,
        V2::new(r.max.x, r.min.y),
        r.max,
        V2::new(r.min.x, r.max.y),
    ]
}

impl Field {
    /// Nothing at all: what there is without walls.
    pub fn empty() -> Field {
        Field {
            pieces: Vec::new(),
            boxes: Vec::new(),
            group: Vec::new(),
            outside: Vec::new(),
            frame: Rect2::EMPTY,
        }
    }

    /// What the rings leave of the frame, cut along the lines, which nothing crosses.
    pub fn new<'a>(
        frame: Rect2,
        rings: impl IntoIterator<Item = &'a Vec<V2>>,
        lines: &[(V2, V2)],
    ) -> Field {
        let ground = region([&corners(&frame)]).subtract(&region(rings));
        Field::cut(frame, flat(&ground), lines)
    }

    /// The same pieces, with more lines.
    pub fn with_lines(&self, lines: &[(V2, V2)]) -> Field {
        Field::cut(self.frame, self.pieces.clone(), lines)
    }

    fn cut(frame: Rect2, mut pieces: Vec<Vec<V2>>, lines: &[(V2, V2)]) -> Field {
        for l in lines {
            pieces = pieces.into_iter().flat_map(|p| split(p, *l)).collect();
        }
        let next = neighbours(&pieces, lines);
        let on_border = |p: &V2| {
            let off = [
                p.x - frame.min.x,
                p.y - frame.min.y,
                frame.max.x - p.x,
                frame.max.y - p.y,
            ];
            off.iter().any(|d| *d <= T_IN)
        };
        // The outside is one group whatever it falls into: it is what the border reaches.
        let mut group: Vec<Option<usize>> = vec![None; pieces.len()];
        let mut outside = Vec::new();
        let border: Vec<usize> = (0..pieces.len())
            .filter(|i| pieces.get(*i).is_some_and(|p| p.iter().any(on_border)))
            .collect();
        let mut flood = |from: Vec<usize>, out: bool| {
            let mut open: VecDeque<usize> = from.into();
            let mut any = false;
            while let Some(i) = open.pop_front() {
                match group.get_mut(i) {
                    Some(g) if g.is_none() => *g = Some(outside.len()),
                    _ => continue,
                }
                any = true;
                open.extend(next.get(i).into_iter().flatten().copied());
            }
            if any {
                outside.push(out);
            }
        };
        flood(border, true);
        for i in 0..pieces.len() {
            flood(vec![i], false);
        }
        Field {
            group: group.into_iter().map(|g| g.unwrap_or(0)).collect(),
            boxes: pieces.iter().map(box_of).collect(),
            pieces,
            outside,
            frame,
        }
    }

    pub fn is_outside(&self, group: usize) -> bool {
        self.outside.get(group).copied().unwrap_or(true)
    }

    /// The pieces of a group.
    pub fn of(&self, group: usize) -> impl Iterator<Item = &Vec<V2>> {
        let pairs = self.pieces.iter().zip(&self.group);
        pairs.filter(move |(_, g)| **g == group).map(|(p, _)| p)
    }

    /// The group that a point is in, or on the edge of.
    pub fn at(&self, p: V2) -> Option<usize> {
        let found = |reach: f64| {
            let mut pairs = self.pieces.iter().zip(&self.group);
            pairs.find_map(|(r, g)| super::strips::holds(r, p, reach).then_some(*g))
        };
        found(0.0).or_else(|| found(T_IN))
    }

    /// Where the groups touch an edge from its right, measured along the edge.
    pub fn touching(&self, edge: (V2, V2)) -> Vec<(Span, usize)> {
        let mut out = Vec::new();
        let own = box_of(&[edge.0, edge.1]);
        let pieces = self.pieces.iter().zip(&self.group).zip(&self.boxes);
        for ((piece, group), _) in pieces.filter(|(_, b)| near(&own, b, T_SEP)) {
            for (p, q) in sides(piece) {
                if (q - p).dot(edge.1 - edge.0) < 0.0 {
                    out.extend(shared(edge, (p, q), T_SEP).map(|s| (s, *group)));
                }
            }
        }
        out
    }

    /// The enclosed groups that are wide enough to be a place and not the crack between two walls.
    pub fn enclosed(&self) -> Vec<usize> {
        let wide = |g: &usize| {
            // Of the pieces and not of the outline: a crack has no wide piece.
            self.of(*g).any(|p| 2.0 * area(p) > perimeter(p) * T_SNAP)
        };
        (0..self.outside.len())
            .filter(|g| !self.is_outside(*g))
            .filter(wide)
            .collect()
    }
}

/// Cuts a piece along a line where the line runs through it for more than the smallest feature. A part thinner than that
/// is not cut off.
fn split(piece: Vec<V2>, (a, b): (V2, V2)) -> Vec<Vec<V2>> {
    let Some(d) = (b - a).normalized() else {
        return vec![piece];
    };
    let thick = |r: &[V2]| {
        let off = r.iter().map(|p| d.cross(*p - a).abs());
        r.len() > 2 && off.fold(0.0, f64::max) > MIN_FEATURE
    };
    let left = clip(&piece, |p| d.cross(p - a));
    let right = clip(&piece, |p| -d.cross(p - a));
    if !thick(&left) || !thick(&right) {
        return vec![piece];
    }
    let on: Vec<V2> = left
        .iter()
        .copied()
        .filter(|p| d.cross(*p - a).abs() <= T_IN)
        .collect();
    let through = super::strips::reach_of(&on, |p| d.dot(p - a))
        .is_some_and(|(lo, hi)| hi.min((b - a).length()) - lo.max(0.0) > MIN_FEATURE);
    if !through {
        return vec![piece];
    }
    let on_lattice =
        |r: Vec<V2>| -> Vec<V2> { flat(&region([&tidy(&r)])).pop().unwrap_or_default() };
    [left, right]
        .into_iter()
        .map(on_lattice)
        .filter(|r| area(r) > 0.0)
        .collect()
}

/// How far apart two pieces of free ground may lie and still be one place: the cuts between them are off by some lattice
/// steps, and nothing that stands between two places is thinner than the smallest feature.
const APART: f64 = MIN_FEATURE / 2.0;

/// Which pieces share a stretch of an edge longer than the smallest feature that no line runs along.
fn neighbours(pieces: &[Vec<V2>], lines: &[(V2, V2)]) -> Vec<Vec<usize>> {
    let boxes: Vec<Rect2> = pieces.iter().map(box_of).collect();
    let open = |a: &[V2], b: &[V2]| {
        sides(a).any(|e| {
            sides(b)
                .filter(|(p, q)| (*q - *p).dot(e.1 - e.0) < 0.0)
                .filter_map(|f| shared(e, f, APART))
                .any(|span| {
                    // A line a hair beside the edge closes it too: it was not worth a cut of its own.
                    let closed: Vec<Span> = lines
                        .iter()
                        .filter_map(|l| shared(e, *l, MIN_FEATURE))
                        .collect();
                    !less(span, &closed).is_empty()
                })
        })
    };
    let mut out = vec![Vec::new(); pieces.len()];
    for (i, (p, pb)) in pieces.iter().zip(&boxes).enumerate() {
        for (j, (q, qb)) in pieces.iter().zip(&boxes).enumerate().skip(i + 1) {
            if near(pb, qb, APART) && open(p, q) {
                if let Some(o) = out.get_mut(i) {
                    o.push(j);
                }
                if let Some(o) = out.get_mut(j) {
                    o.push(i);
                }
            }
        }
    }
    out
}

// ---- Outlines ----

/// A face that may be what an outline runs along: its line, exactly, and what it is called.
pub(super) struct Face {
    pub a: V2,
    pub b: V2,
    pub label: Option<Sym>,
    /// the wall it is of
    pub wall: usize,
    /// whether the wall runs the way the face does, seen with the wall on the right
    pub with: bool,
}

/// The two sides of a line that nothing crosses.
pub(super) fn sides_of((a, b): (V2, V2)) -> [Face; 2] {
    [(a, b), (b, a)].map(|(a, b)| Face {
        a,
        b,
        label: None,
        wall: usize::MAX,
        with: false,
    })
}

/// The faces of the walls. A label belongs to an edge with the outside on the right of its travel (4.3), so a compass
/// word is of use only to an outline that goes round the same way.
pub(super) fn faces(walls: &[Wall]) -> Vec<Face> {
    let mut out = Vec::new();
    for (wall, w) in walls.iter().enumerate() {
        for (a, b) in w.rings.iter().flat_map(|r| sides(r)) {
            let along = w.run.as_ref().and_then(|r| {
                let on_side = super::strips::side_of(r, (a, b)).is_some();
                on_side.then(|| (b - a).dot(r.dir) > 0.0)
            });
            out.push(Face {
                a,
                b,
                label: along.and_then(|_| w.label.clone()),
                wall,
                with: along.unwrap_or(false),
            });
        }
    }
    out
}

/// One of the eight compass words of 2.2.
fn is_compass(label: &str) -> bool {
    matches!(
        label,
        "north" | "south" | "east" | "west" | "northeast" | "northwest" | "southeast" | "southwest"
    )
}

/// An edge on its way through `true_up`.
#[derive(Clone)]
struct Side {
    /// where it starts
    at: V2,
    /// its line: a point and the direction of travel
    on: V2,
    dir: V2,
    label: Option<Sym>,
}

/// Where the line of one side meets that of the next, near `p`. Lines that hardly turn meet too far away to say; there the
/// corner stays where it is, on the second line.
fn corner(s: &Side, t: &Side, p: V2) -> V2 {
    let turn = s.dir.cross(t.dir);
    if turn.abs() > 1.0e-6 {
        let q = s.on + s.dir * ((t.on - s.on).cross(t.dir) / turn);
        if (q - p).length() <= T_SEP {
            return q;
        }
    }
    p
}

/// A ring off the lattice again: each side on the very plane of the face it runs along, so that a floor touches its walls
/// exactly, with that face's label; and no side shorter than a solid may have. Two walls half a millimetre out of line
/// leave such a side between them. It goes, and one of its neighbours moves over by as much, into the region.
fn true_up(ring: &[V2], faces: &[Face]) -> Option<(Vec<V2>, Vec<Option<Sym>>)> {
    let ring = tidy(ring);
    let mut round: Vec<Side> = Vec::with_capacity(ring.len());
    for (a, b) in sides(&ring) {
        let along = faces
            .iter()
            .filter_map(|f| Some((f, shared((a, b), (f.a, f.b), T_IN)?)))
            .map(|(f, (lo, hi))| (f, hi - lo));
        // The first of the longest.
        let best = along.fold(None, |best: Option<(&Face, f64)>, (f, l)| match best {
            Some((_, m)) if m >= l => best,
            _ => Some((f, l)),
        });
        let dir = (b - a).normalized()?;
        let line = best.and_then(|(f, _)| Some((f.a, (f.b - f.a).normalized()?, f)));
        // On a short side the lattice point is as good as the face.
        round.push(match line {
            Some((on, d, f)) => {
                let same = d.dot(dir) > 0.0;
                let round_the_same_way = same == f.with;
                Side {
                    at: a,
                    on,
                    dir: if same { d } else { -d },
                    label: f
                        .label
                        .clone()
                        .filter(|l| round_the_same_way || !is_compass(l)),
                }
            }
            None => Side {
                at: a,
                on: a,
                dir,
                label: None,
            },
        });
    }
    // On the lattice an oblique line through several pieces turns a little at each. On its face it is one side. And where
    // two places touch along such a line there can be a slit of no width between them, which the ring goes into and back.
    let mut i = 0;
    while i < round.len() && round.len() > 3 {
        let n = round.len();
        let (last, after) = ((i + n - 1) % n, (i + 1) % n);
        let (Some(s), Some(t), Some(u)) = (round.get(last), round.get(i), round.get(after)) else {
            break;
        };
        let level = s.dir.cross(t.dir).abs() < 1.0e-6 && s.dir.cross(t.at - s.on).abs() <= T_IN;
        let back = s.dir.dot(t.dir) < 0.0;
        if !level || (!back && s.label != t.label) {
            i += 1;
            continue;
        }
        if back && (t.at - s.at).length() < (u.at - t.at).length() {
            // The way back is the longer: it starts where the way in did.
            let from = s.at;
            if let Some(t) = round.get_mut(i) {
                t.at = from;
            }
            round.remove(last);
        } else {
            round.remove(i);
        }
        // What is next to one another now was not before.
        i = 0;
    }

    let before = |i: usize, n: usize| (i + n - 1) % n;
    let met: Vec<V2> = (0..round.len())
        .filter_map(|i| {
            let (s, t) = (round.get(before(i, round.len()))?, round.get(i)?);
            Some(corner(s, t, t.at))
        })
        .collect();
    for (s, p) in round.iter_mut().zip(met) {
        s.at = p;
    }

    for _ in 0..ring.len() {
        let n = round.len();
        if n < 3 {
            return None;
        }
        let at = |i: usize| round.get(i % n).map(|s| s.at);
        let short = (0..n).find(|i| {
            let ends = at(*i).zip(at(i + 1));
            ends.is_some_and(|(p, q)| (q - p).length() < MIN_FEATURE)
        });
        let Some(i) = short else { break };
        if n < 4 {
            return None;
        }
        let (p, q) = at(i).zip(at(i + 1))?;
        let (last, next) = (
            round.get(before(i, n))?.clone(),
            round.get((i + 1) % n)?.clone(),
        );
        let after = round.get((i + 2) % n)?.clone();
        // The region is on the left. A line that moves to its left takes from it.
        let (last, next, joint) = if next.dir.cross(p - next.on) > 0.0 {
            (last, Side { on: p, ..next }, p)
        } else if last.dir.cross(q - last.on) > 0.0 {
            (Side { on: q, ..last }, next, q)
        } else {
            (last, next, p)
        };
        let meet = |s: &Side, t: &Side, or: V2| {
            let turn = s.dir.cross(t.dir);
            // The lines are at most the smallest feature from the corner, and steep enough to meet not far from it.
            if turn.abs() > 0.02 {
                s.on + s.dir * ((t.on - s.on).cross(t.dir) / turn)
            } else {
                or
            }
        };
        let ahead = round.get(before(before(i, n), n))?.clone();
        let own = Side {
            at: meet(&last, &next, joint),
            ..next.clone()
        };
        let beyond = Side {
            at: meet(&next, &after, after.at),
            ..after
        };
        let back = Side {
            at: meet(&ahead, &last, last.at),
            ..last
        };
        for (k, s) in [
            ((i + 1) % n, own),
            ((i + 2) % n, beyond),
            (before(i, n), back),
        ] {
            if let Some(place) = round.get_mut(k) {
                *place = s;
            }
        }
        round.remove(i);
    }
    Some(round.into_iter().map(|s| (s.at, s.label)).unzip())
}

/// The ring from its lowest corner, of several the leftmost: for a rectangle that `rect` made, where that starts.
fn from_the_lowest(ring: Vec<V2>) -> Vec<V2> {
    let low = ring.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
    let first = ring
        .iter()
        .enumerate()
        .filter(|(_, p)| p.y <= low + T_IN)
        .min_by(|(_, p), (_, q)| p.x.total_cmp(&q.x))
        .map_or(0, |(i, _)| i);
    let mut ring = ring;
    ring.rotate_left(first);
    ring
}

/// Pieces that meet corner to corner again. Cut after cut, a corner that several pieces share comes to lie a few lattice
/// steps apart in each, and the kernel, which welds less than that, then finds a slit between them. Corners within `reach`
/// become the first of them, and an edge turns at every corner that is as near to it.
fn welded(pieces: &[Vec<V2>], reach: f64) -> Region2 {
    let mut corners: Vec<V2> = Vec::new();
    let mut rings: Vec<Vec<usize>> = Vec::new();
    for piece in pieces {
        let mut ring: Vec<usize> = Vec::with_capacity(piece.len());
        for p in piece {
            let known = corners.iter().position(|c| (*c - *p).length() <= reach);
            ring.push(known.unwrap_or_else(|| {
                corners.push(*p);
                corners.len() - 1
            }));
        }
        ring.dedup();
        if ring.len() > 1 && ring.first() == ring.last() {
            ring.pop();
        }
        if ring.len() > 2 {
            rings.push(ring);
        }
    }
    let at = |i: usize| corners.get(i).copied().unwrap_or(V2::ZERO);
    let turned = |ring: &Vec<usize>| -> Vec<usize> {
        let mut out = Vec::with_capacity(ring.len());
        for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            out.push(*a);
            let (p, q) = (at(*a), at(*b));
            let Some(d) = (q - p).normalized() else {
                continue;
            };
            let length = (q - p).length();
            let near = corners.iter().enumerate().filter_map(|(i, c)| {
                let along = d.dot(*c - p);
                let on = along > reach && along < length - reach;
                (on && d.cross(*c - p).abs() <= reach).then_some((along, i))
            });
            let mut near: Vec<(f64, usize)> = near.collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            out.extend(near.into_iter().map(|(_, i)| i));
        }
        out
    };
    // An edge that turns at a corner passes others by a little less or more than before.
    for _ in 0..2 {
        rings = rings.iter().map(turned).collect();
    }
    let rings: Vec<Vec<V2>> = rings
        .into_iter()
        .map(|r| r.into_iter().map(at).collect())
        .collect();
    region(&rings)
}

/// The parts of some pieces that hang together.
fn parted(pieces: &[Vec<V2>]) -> Vec<Vec<Vec<V2>>> {
    let next = neighbours(pieces, &[]);
    let mut seen = vec![false; pieces.len()];
    let mut out = Vec::new();
    for i in 0..pieces.len() {
        let mut open = vec![i];
        let mut part = Vec::new();
        while let Some(j) = open.pop() {
            if let Some(s) = seen.get_mut(j).filter(|s| !**s) {
                *s = true;
                part.extend(pieces.get(j).cloned());
                open.extend(next.get(j).into_iter().flatten());
            }
        }
        if !part.is_empty() {
            out.push(part);
        }
    }
    out
}

/// The outline round pieces that hang together. While there are several, or it crosses itself, it is torn, and corners are
/// looked for a little farther apart.
fn traced(part: &[Vec<V2>]) -> Vec<Path2> {
    let mut out = Vec::new();
    for reach in [T_IN, T_SEP, APART] {
        out = welded(part, reach).outline();
        for p in &mut out {
            // What pieces that ought to meet leave between them, and not a hole that anyone could make.
            p.holes
                .retain(|h| 2.0 * area(h).abs() > perimeter(h) * MIN_FEATURE);
        }
        if out.len() <= 1 && are_sound(&out) {
            break;
        }
    }
    out
}

fn are_sound(paths: &[Path2]) -> bool {
    paths.iter().all(|p| p.normalise().is_ok())
}

/// How many corners at which an outline touches itself are looked at, one within another.
const PINCHES: usize = 4;

/// The outlines round pieces that hang together. There is one, unless it touches itself at a corner, as the floor round a
/// room does when that room's own floor comes out to the inner corner of an L-shaped house. No path does that, so the
/// ground is cut through the corner, in line with one of the edges there, into parts that lie against one another.
fn opened(part: &[Vec<V2>], depth: usize) -> Vec<Path2> {
    let whole = traced(part);
    if depth == 0 || are_sound(&whole) {
        return whole;
    }
    let rings: Vec<&Vec<V2>> = whole
        .iter()
        .flat_map(|p| std::iter::once(&p.pts).chain(&p.holes))
        .collect();
    let mut cuts: Vec<(V2, V2)> = Vec::new();
    for (i, ring) in rings.iter().enumerate() {
        for (k, (a, b)) in sides(ring).enumerate() {
            let on = |p: V2| {
                let edges = rings.iter().enumerate().flat_map(|(j, r)| {
                    let count = r.len();
                    let edges = sides(r).enumerate();
                    edges.filter(move |(m, _)| i != j || (*m != k && (*m + 1) % count != k))
                });
                let mut edges =
                    edges.map(|(_, (q, r))| (super::strips::nearest(p, q, r) - p).length());
                edges.any(|d| d <= T_SEP)
            };
            if on(a) {
                let before = ring
                    .iter()
                    .cycle()
                    .skip(k + ring.len().saturating_sub(1))
                    .next();
                cuts.push((a, b));
                cuts.extend(before.map(|q| (a, *q)));
            }
        }
    }
    for (at, to) in cuts {
        let Some(d) = (to - at).normalized() else {
            continue;
        };
        let far = d * (2.0 * WORLD_MAX);
        let pieces = part
            .iter()
            .flat_map(|p| split(p.clone(), (at - far, at + far)));
        let (left, right): (Vec<_>, Vec<_>) = pieces.partition(|p| d.cross(middle(p) - at) > 0.0);
        if left.is_empty() || right.is_empty() {
            continue;
        }
        let halves = parted(&left).into_iter().chain(parted(&right));
        let found: Vec<Path2> = halves.flat_map(|h| opened(&h, depth - 1)).collect();
        if are_sound(&found) {
            return found;
        }
    }
    whole
}

/// The outlines round some pieces, in order from the lowest: contours counter-clockwise with their holes, whose edges carry
/// the labels of what they run along. Labels that come twice are numbered.
pub(super) fn outlines<'a>(
    pieces: impl IntoIterator<Item = &'a Vec<V2>>,
    faces: &[Face],
) -> Vec<Path2> {
    let pieces: Vec<Vec<V2>> = pieces.into_iter().cloned().collect();
    let mut found: Vec<Path2> = parted(&pieces)
        .into_iter()
        .flat_map(|part| opened(&part, PINCHES))
        .filter_map(|p| {
            let trued = || {
                let (pts, labels) = true_up(&from_the_lowest(p.pts.clone()), faces)?;
                let holes = p.holes.iter().cloned().map(from_the_lowest);
                let holes = holes.filter_map(|h| Some(true_up(&h, faces)?.0)).collect();
                let path = Path2 {
                    fixed: vec![true; pts.len()],
                    pts,
                    labels,
                    closed: true,
                    holes,
                    ..Path2::default()
                };
                path.normalise().ok()
            };
            // What does not come true is still a place, a lattice step off its faces and without their names.
            trued().or_else(|| p.normalise().ok())
        })
        .filter(|p| 2.0 * area(&p.pts) > perimeter(&p.pts) * T_SNAP)
        .collect();
    found.sort_by_key(lowest);
    for p in &mut found {
        let at = places(p);
        number(&mut p.labels, &at);
    }
    found
}

/// Where a path starts, in whole millimetres, so that a rounding of the lattice does not decide an order.
fn lowest(p: &Path2) -> (i64, i64) {
    let at = p.pts.first().copied().unwrap_or(V2::ZERO);
    let mm = |v: f64| libm::round(v * 1000.0) as i64;
    (mm(at.y), mm(at.x))
}

/// "The parts are named in path order `west_1`, `west_2`" (4.3): a label that comes more than once is numbered, past any
/// name that is there already. `place` says where each stands among those of its label.
pub(super) fn number(labels: &mut [Option<Sym>], place: &[f64]) {
    let mut by_label: BTreeMap<Sym, Vec<(f64, usize)>> = BTreeMap::new();
    for (i, (l, at)) in labels.iter().zip(place).enumerate() {
        if let Some(l) = l {
            by_label.entry(l.clone()).or_default().push((*at, i));
        }
    }
    let taken: Vec<Sym> = by_label.keys().cloned().collect();
    for (label, mut same) in by_label.into_iter().filter(|(_, s)| s.len() > 1) {
        same.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut names = (1u32..)
            .map(|n| Sym::from(format!("{label}_{n}")))
            .filter(|n| !taken.contains(n));
        for (_, i) in same {
            if let (Some(l), Some(name)) = (labels.get_mut(i), names.next()) {
                *l = Some(name);
            }
        }
    }
}

/// Where each edge of a contour stands among those of its label: along the way they run when that is one way, as it is for
/// the parts of one wall's face, so that the numbers do not depend on where the contour starts, which a turn of the plan
/// changes. Otherwise in the order of the contour.
fn places(p: &Path2) -> Vec<f64> {
    let edges: Vec<(V2, V2)> = sides(&p.pts).collect();
    let labels = &p.labels;
    let mut out = Vec::with_capacity(edges.len());
    for (i, (label, (a, b))) in labels.iter().zip(&edges).enumerate() {
        let same: Vec<V2> = labels
            .iter()
            .zip(&edges)
            .filter(|(l, _)| *l == label)
            .filter_map(|(_, (p, q))| (*q - *p).normalized())
            .collect();
        let way = same.first().copied().unwrap_or(V2::ZERO);
        let one_way = same
            .iter()
            .all(|d| d.dot(way) > 0.0 && d.cross(way).abs() < 1.0e-3);
        out.push(match one_way && *a != *b {
            true => way.dot(*a),
            false => i as f64,
        });
    }
    out
}

/// The part of a wall's plan to weigh a place by: the middle of its strip.
pub(super) fn centre(rings: &[Vec<V2>]) -> Option<V2> {
    let widest =
        rings
            .iter()
            .filter(|r| has_width(r))
            .fold(None, |w: Option<&Vec<V2>>, r| match w {
                Some(x) if area(x) >= area(r) => w,
                _ => Some(r),
            });
    widest.map(|r| middle(r))
}
