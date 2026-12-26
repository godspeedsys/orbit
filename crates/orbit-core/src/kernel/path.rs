//! Work package: foundation. Implements the path operations of 5.3 on `Path2` (2.2).

use std::collections::BTreeSet;

use crate::kernel::chain::twice_area;
use crate::kernel::decompose::{in_plan, inside, orient, segments_meet};
use crate::kernel::poly::pairs;
use crate::kernel::tol::{MIN_FEATURE, T_ON};
use crate::num::{to_lattice, V2};
use crate::value::Path2;

/// `E-PATH`: why a path is refused, "with the offending vertex" (5.3). A vertex is an index into `Path2::pts`, or into
/// `Path2::holes[hole]` where a hole is named.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    #[error("{} crosses itself at vertex {vertex}", ring_name(hole))]
    SelfIntersection { hole: Option<usize>, vertex: usize },
    #[error("hole {hole} leaves the outline at its vertex {vertex}")]
    HoleOutside { hole: usize, vertex: usize },
    #[error("the edge of {} that starts at vertex {vertex} is shorter than the smallest feature a solid may have", ring_name(hole))]
    ShortEdge { hole: Option<usize>, vertex: usize },
    #[error("the path is open where a closed one is needed")]
    Open,
    #[error("nothing is left of the path")]
    Vanished,
    #[error("the solid over the path is thinner than the smallest feature a solid may have")]
    Thin,
    #[error("vertex {vertex} of {} lies outside the world", ring_name(hole))]
    OutOfWorld { hole: Option<usize>, vertex: usize },
    /// The frame the path is read in has axes that are not of unit length and square to one another.
    #[error("the frame of the path is not orthonormal")]
    Frame,
}

/// What a message calls the contour, or one of the holes.
fn ring_name(hole: &Option<usize>) -> String {
    match hole {
        None => "the path".into(),
        Some(hole) => format!("hole {hole}"),
    }
}

/// A plan point on the lattice.
pub(crate) fn snap2(p: V2) -> [i64; 2] {
    [to_lattice(p.x), to_lattice(p.y)]
}

/// Twice the signed area of a ring of lattice points, in square lattice steps: exact.
pub(crate) fn area2(ring: &[[i64; 2]]) -> i128 {
    let Some(&o) = ring.first() else { return 0 };
    pairs(ring).map(|(a, b)| orient(o, a, b)).sum()
}

/// The distance of a point from a segment.
pub(crate) fn off_segment(p: V2, a: V2, b: V2) -> f64 {
    let along = b - a;
    let t = match along.dot(along) {
        l if l > 0.0 => ((p - a).dot(along) / l).clamp(0.0, 1.0),
        _ => 0.0,
    };
    (p - a - along * t).length()
}

/// A vertex on its way through `normalise`: its place, what `Path2` says of it, and its index in the path as given.
#[derive(Clone)]
pub(crate) struct Corner {
    pub at: V2,
    fixed: bool,
    label: Option<crate::ids::Sym>,
    index: usize,
}

impl Corner {
    /// A vertex of which only the place is known.
    pub(crate) fn bare(at: V2, index: usize) -> Corner {
        Corner {
            at,
            fixed: false,
            label: None,
            index,
        }
    }
}

/// Drops the vertices that repeat the one before.
fn distinct(ring: Vec<Corner>, closed: bool) -> Vec<Corner> {
    let mut out: Vec<Corner> = Vec::with_capacity(ring.len());
    for c in ring {
        match out.last_mut() {
            Some(last) if (c.at - last.at).length() <= T_ON => {
                // The edge between them is gone, and its label with it.
                last.label = c.label;
                last.fixed |= c.fixed;
            }
            _ => out.push(c),
        }
    }
    if closed {
        while let [first, .., last] = out.as_mut_slice() {
            if (first.at - last.at).length() > T_ON {
                break;
            }
            first.fixed |= last.fixed;
            out.pop();
        }
    }
    out
}

/// Whether a path from `p` over `c` to `q` goes straight on at `c`, its two edges carrying the same label or none.
fn goes_straight(p: &Corner, c: &Corner, q: &Corner) -> bool {
    p.label == c.label
        && (c.at - p.at).dot(q.at - c.at) > 0.0
        && off_segment(c.at, p.at, q.at) <= T_ON
}

/// Drops the vertices that repeat the one before, and those in the middle of a straight run whose two edges carry the
/// same label or none. The path that is left passes within `T_ON` of every vertex dropped: along a gentle curve each vertex
/// is on the line between its neighbours, but the curve is no line. A path without two such edges comes back as it was, so
/// doing this twice is the same as doing it once.
pub(crate) fn simplify(ring: Vec<Corner>, closed: bool) -> Vec<Corner> {
    let ring = distinct(ring, closed);
    let n = ring.len();
    let around = |i: usize| {
        Some((
            ring.get((i + n - 1) % n)?,
            ring.get(i)?,
            ring.get((i + 1) % n)?,
        ))
    };
    let end = |i: usize| !closed && (i == 0 || i + 1 == n);
    if n < 3
        || !(0..n).any(|i| !end(i) && around(i).is_some_and(|(p, c, q)| goes_straight(p, c, q)))
    {
        return ring;
    }

    // Where the label changes, and where the path turns back on itself, there is a corner whatever lies about it.
    let corners: BTreeSet<usize> = (0..n)
        .filter(|&i| {
            let turns = |(p, c, q): (&Corner, &Corner, &Corner)| {
                p.label != c.label || (c.at - p.at).dot(q.at - c.at) <= 0.0
            };
            end(i) || around(i).is_some_and(turns)
        })
        .collect();
    let mut kept = corners.clone();
    if kept.is_empty() {
        // The first point from the left is a corner of the convex hull, wherever the ring starts.
        kept.extend(
            ring.iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| by_place(a.at, b.at))
                .map(|(i, _)| i),
        );
    }
    let next = |kept: &BTreeSet<usize>, i: usize| {
        let after = kept.range(i + 1..).next().copied();
        after.or_else(|| kept.first().copied().filter(|_| closed).map(|j| j + n))
    };
    for from in kept.clone() {
        if let Some(to) = next(&kept, from) {
            kept.extend(bends(&ring, from, to));
        }
    }

    // Each vertex that was kept is off the line between two others, but not always off that between its neighbours. Where it
    // is not, the furthest vertex from that line, if one is off it, is the better one to keep.
    for _ in 0..n {
        let found = kept.iter().filter(|_| kept.len() > 2).find_map(|&i| {
            let q = next(&kept, i)?;
            let p = kept
                .range(..i)
                .next_back()
                .or_else(|| kept.last())
                .copied()?;
            let straight = goes_straight(ring.get(p)?, ring.get(i)?, ring.get(q % n)?);
            (straight && !corners.contains(&i)).then_some((i, p, q))
        });
        let Some((i, p, q)) = found else { break };
        kept.remove(&i);
        kept.extend(bends(&ring, p, if q > p { q } else { q + n }));
    }
    let keep = |(i, c): (usize, Corner)| kept.contains(&i).then_some(c);
    ring.into_iter().enumerate().filter_map(keep).collect()
}

fn by_place(a: V2, b: V2) -> std::cmp::Ordering {
    a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y))
}

/// The vertices strictly between two of a ring that must stay for the path to pass within `T_ON` of them all: the one
/// furthest from the line between the two if it is further off than that, and the same again on either side of it. `to` may
/// count on past the end of the ring, and what comes back does not.
fn bends(ring: &[Corner], from: usize, to: usize) -> Vec<usize> {
    let n = ring.len();
    let at = |i: usize| ring.get(i % n).map(|c| c.at);
    let mut out = Vec::new();
    let mut open = vec![(from, to)];
    while let Some((a, b)) = open.pop() {
        let (Some(p), Some(q)) = (at(a), at(b)) else {
            continue;
        };
        let furthest = (a + 1..b)
            .filter_map(|i| Some((i, off_segment(at(i)?, p, q))))
            .max_by(|(i, s), (j, t)| s.total_cmp(t).then(j.cmp(i)));
        if let Some((i, _)) = furthest.filter(|(_, off)| *off > T_ON) {
            out.push(i % n);
            open.extend([(a, i), (i, b)]);
        }
    }
    out
}

/// The vertex of `ring` at which it first touches itself other than at the corners it has, or None for a simple ring.
fn self_touch(ring: &[Corner], closed: bool) -> Option<usize> {
    let n = ring.len();
    let edges: Vec<(&Corner, &Corner)> = ring
        .iter()
        .zip(ring.iter().cycle().skip(1))
        .take(if closed { n } else { n.saturating_sub(1) })
        .collect();
    for (i, (a, b)) in edges.iter().enumerate() {
        for (j, (c, d)) in edges.iter().enumerate().skip(i + 1) {
            let bad = if j == i + 1 && std::ptr::eq(*b, *c) && !(closed && n == 2) {
                // Neighbours share a corner; the path must not fold back along itself there.
                folds(a.at, b.at, d.at)
            } else if closed && i == 0 && j + 1 == n {
                folds(c.at, a.at, b.at)
            } else {
                touch((a.at, b.at), (c.at, d.at))
            };
            if bad {
                return Some(c.index);
            }
        }
    }
    None
}

fn folds(a: V2, b: V2, c: V2) -> bool {
    (b - a).dot(c - b) < 0.0 && (off_segment(c, a, b) <= T_ON || off_segment(a, b, c) <= T_ON)
}

fn touch((a, b): (V2, V2), (c, d): (V2, V2)) -> bool {
    segments_meet(snap2(a), snap2(b), snap2(c), snap2(d))
        || off_segment(a, c, d) <= T_ON
        || off_segment(b, c, d) <= T_ON
        || off_segment(c, a, b) <= T_ON
        || off_segment(d, a, b) <= T_ON
}

impl Path2 {
    /// Removes repeated points, "merges two collinear edges only when they carry the same label or none", and winds a
    /// closed path counter-clockwise and its holes clockwise. A self-intersection, a hole outside the contour or an edge
    /// shorter than `MIN_FEATURE` is an error. Section 5.3.
    pub fn normalise(&self) -> Result<Path2, PathError> {
        for (hole, pts) in rings(&self.pts, &self.holes) {
            if let Some(vertex) = pts.iter().position(|p| !in_plan(*p)) {
                return Err(PathError::OutOfWorld { hole, vertex });
            }
        }
        let corners = self.pts.iter().enumerate().map(|(index, &at)| Corner {
            at,
            fixed: self.fixed.get(index).copied().unwrap_or(false),
            label: self.labels.get(index).cloned().flatten(),
            index,
        });
        let mut ring = simplify(corners.collect(), self.closed);
        if ring.len() < if self.closed { 3 } else { 2 } {
            return Err(PathError::Vanished);
        }
        is_simple(None, &ring, self.closed)?;
        if self.closed && area2(&ring.iter().map(|c| snap2(c.at)).collect::<Vec<_>>()) < 0 {
            // The other way round from the same first point: each edge now starts where it ended.
            let mut labels: Vec<_> = ring.iter().map(|c| c.label.clone()).collect();
            labels.reverse();
            if let Some((_, rest)) = ring.split_first_mut() {
                rest.reverse();
            }
            for (c, label) in ring.iter_mut().zip(labels) {
                c.label = label;
            }
        }

        let mut holes: Vec<Vec<Corner>> = Vec::with_capacity(self.holes.len());
        if self.closed {
            for (hole, pts) in self.holes.iter().enumerate() {
                let corners = pts.iter().enumerate();
                let corners = corners.map(|(index, &at)| Corner::bare(at, index));
                let mut inner = simplify(corners.collect(), true);
                if inner.len() < 3 {
                    return Err(PathError::Vanished);
                }
                is_simple(Some(hole), &inner, true)?;
                if area2(&inner.iter().map(|c| snap2(c.at)).collect::<Vec<_>>()) > 0 {
                    if let Some((_, rest)) = inner.split_first_mut() {
                        rest.reverse();
                    }
                }
                hole_fits(hole, &inner, &ring, true)?;
                for other in &holes {
                    hole_fits(hole, &inner, other, false)?;
                }
                holes.push(inner);
            }
        }
        Ok(Path2 {
            pts: ring.iter().map(|c| c.at).collect(),
            closed: self.closed,
            fixed: ring.iter().map(|c| c.fixed).collect(),
            labels: ring.iter().map(|c| c.label.clone()).collect(),
            holes: holes
                .iter()
                .map(|h| h.iter().map(|c| c.at).collect())
                .collect(),
            ends: self.ends.clone(),
        })
    }

    /// "The path moved `d` to its left with mitred corners (`inset(d)` on a closed path is `offset(d)`; `outset(d)` is
    /// `offset(−d)`)". An error if the result self-intersects or vanishes. Section 5.3.
    ///
    /// The path is normalised first, so the left of a closed path is its inside, and the left of a hole is the side its
    /// region is on: an inset narrows the region from every side. Each edge keeps its label and its direction. An edge too
    /// short for the offset would turn round; that is a self-intersection, not an edge to be left out. The ends of an open
    /// path move square to their edges, and `ends` still names the faces they were given on.
    pub fn offset(&self, d: f64) -> Result<Path2, PathError> {
        let from = self.normalise()?;
        let pts = moved(None, &from.pts, from.closed, d)?;
        let holes = from
            .holes
            .iter()
            .enumerate()
            .map(|(i, h)| moved(Some(i), h, true, d))
            .collect::<Result<_, _>>()?;
        Path2 { pts, holes, ..from }.normalise()
    }
}

/// The points of a simple path moved `d` to its left, each to where the lines of its two edges meet.
fn moved(hole: Option<usize>, pts: &[V2], closed: bool, d: f64) -> Result<Vec<V2>, PathError> {
    let count = if closed {
        pts.len()
    } else {
        pts.len().saturating_sub(1)
    };
    let along: Vec<V2> = pairs(pts)
        .take(count)
        .enumerate()
        .map(|(vertex, (a, b))| {
            (b - a)
                .normalized()
                .ok_or(PathError::ShortEdge { hole, vertex })
        })
        .collect::<Result<_, _>>()?;
    let ways = |i: usize| {
        let after = along.get(i).copied();
        let before = match i.checked_sub(1) {
            Some(j) => along.get(j).copied(),
            None if closed => along.last().copied(),
            None => None,
        };
        Some((before.or(after)?, after.or(before)?))
    };
    let mut out = Vec::with_capacity(pts.len());
    for (vertex, p) in pts.iter().enumerate() {
        let (u, v) = ways(vertex).ok_or(PathError::Vanished)?;
        // Half the turn has the cosine c with 2c² = 1 + u·v, and the mitre is 1/c long. `normalise` keeps the path from
        // folding back on itself, where it has none.
        let q = *p + (u.perp() + v.perp()) * (d / (1.0 + u.dot(v)));
        if !in_plan(q) {
            return Err(PathError::OutOfWorld { hole, vertex });
        }
        out.push(q);
    }
    let turned: Vec<usize> = pairs(&out)
        .zip(&along)
        .enumerate()
        .filter(|(_, ((a, b), u))| (*b - *a).dot(**u) <= 0.0)
        .map(|(i, _)| i)
        .collect();
    match turned.first() {
        None => Ok(out),
        // A path past its middle has nothing left; one that is only too narrow in places crosses itself there.
        Some(_) if closed && vanishes(pts, &out) => Err(PathError::Vanished),
        Some(&vertex) => Err(PathError::SelfIntersection { hole, vertex }),
    }
}

/// Whether a closed path moved past its middle: it now runs the other way round, or every edge has turned.
fn vanishes(from: &[V2], to: &[V2]) -> bool {
    twice_area(from) * twice_area(to) <= 0.0
        || pairs(from)
            .zip(pairs(to))
            .all(|((a, b), (c, d))| (b - a).dot(d - c) <= 0.0)
}

/// Whether a ring has no edge shorter than `MIN_FEATURE` and does not touch itself. `hole` is its number, None for the
/// contour.
fn is_simple(hole: Option<usize>, ring: &[Corner], closed: bool) -> Result<(), PathError> {
    let count = ring.len().saturating_sub(usize::from(!closed));
    let mut edges = ring.iter().zip(ring.iter().cycle().skip(1)).take(count);
    if let Some((a, _)) = edges.find(|(a, b)| (b.at - a.at).length() < MIN_FEATURE) {
        let vertex = a.index;
        return Err(PathError::ShortEdge { hole, vertex });
    }
    match self_touch(ring, closed) {
        Some(vertex) => Err(PathError::SelfIntersection { hole, vertex }),
        None => Ok(()),
    }
}

/// The contour, then each hole with its number.
fn rings<'a>(
    contour: &'a [V2],
    holes: &'a [Vec<V2>],
) -> impl Iterator<Item = (Option<usize>, &'a [V2])> {
    let holes = holes
        .iter()
        .enumerate()
        .map(|(i, h)| (Some(i), h.as_slice()));
    std::iter::once((None, contour)).chain(holes)
}

/// The error for a vertex numbered through the contour and all the holes, as `decompose` numbers them.
pub(crate) fn numbered(
    path: &Path2,
    mut vertex: usize,
    error: fn(Option<usize>, usize) -> PathError,
) -> PathError {
    for (hole, pts) in rings(&path.pts, &path.holes) {
        if vertex < pts.len() {
            return error(hole, vertex);
        }
        vertex -= pts.len();
    }
    error(None, 0)
}

/// Whether a hole keeps clear of another ring and is on the right side of it: inside the contour, outside another hole.
fn hole_fits(
    hole: usize,
    inner: &[Corner],
    ring: &[Corner],
    within: bool,
) -> Result<(), PathError> {
    let outline: Vec<[i64; 2]> = ring.iter().map(|c| snap2(c.at)).collect();
    for (a, b) in inner.iter().zip(inner.iter().cycle().skip(1)) {
        let crosses = ring
            .iter()
            .zip(ring.iter().cycle().skip(1))
            .any(|(c, d)| touch((a.at, b.at), (c.at, d.at)));
        if crosses || inside(snap2(a.at), &outline) != within {
            return Err(PathError::HoleOutside {
                hole,
                vertex: a.index,
            });
        }
    }
    // The other ring may still lie wholly within this hole.
    let own: Vec<[i64; 2]> = inner.iter().map(|c| snap2(c.at)).collect();
    match (ring.first(), inner.first()) {
        (Some(c), Some(a)) if inside(snap2(c.at), &own) => Err(PathError::HoleOutside {
            hole,
            vertex: a.index,
        }),
        _ => Ok(()),
    }
}
