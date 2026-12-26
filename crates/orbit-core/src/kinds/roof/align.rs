//! Work package: Roof. Walls a hair out of line (5.2 rule 4, 5.3).
//!
//! "Within `T_ON` two things are the same thing. Beyond `MIN_FEATURE` they are distinct." In between, two walls drawn along
//! one line each give the roof a plane, less than a millimetre from the other over the whole slope. Nobody draws that on
//! purpose: it comes from a soft conversion of units, or from corners typed at an angle.
//!
//! - Out of line by no more than `T_IN`, by which two solids that touch may miss one another, they are one wall to the roof
//!   ([`aligned`]). What two planes that near leave between them is no thicker than the lattice can tell.
//! - Beyond that the roof is built as drawn, and the layout says so with `W-NEAR-ALIGNED` ([`out_of_line`]), which 5.3 has
//!   for two cuts that close.

use super::plan2::{ring_pairs, Line};
use super::shapes::OutlineEdge;
use crate::num::{MIN_FEATURE, T_IN, T_ON, V2};

/// The most a corner may move. Where two walls meet at a small angle, moving one of them a little moves the corner far.
const FURTHEST: f64 = 4.0 * T_IN;

/// Edges of an outline that nearly are on one line.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct OutOfLine {
    /// by index, the longest first
    pub edges: Vec<usize>,
    /// how far the ends of the others are from its line, at most
    pub off: f64,
}

/// The groups of edges that lie along the line of the longest of them, off it by more than `T_IN` and less than
/// `MIN_FEATURE`.
pub(super) fn out_of_line(outline: &[OutlineEdge]) -> Vec<OutOfLine> {
    let none = vec![false; outline.len()];
    let mut all = groups(outline, &none, MIN_FEATURE);
    all.retain(|g| g.off > T_IN);
    all
}

/// The outline with every group of walls that are out of one line by no more than `T_IN` in that line. The number and the
/// order of the edges stay. Everything about a corner that would move further than [`FURTHEST`] is left as it is.
pub(super) fn aligned(outline: &[OutlineEdge]) -> Vec<OutlineEdge> {
    let n = outline.len();
    let lines: Vec<Line> = ring_pairs(outline)
        .filter(|(e, f)| (f.at - e.at).length() >= MIN_FEATURE)
        .filter_map(|(e, f)| Line::through(e.at, f.at))
        .collect();
    if lines.len() < n {
        // What is no outline is for `roof_parts` to refuse.
        return outline.to_vec();
    }
    // Edges that keep their own line whatever is near it.
    let mut alone = vec![false; n];
    loop {
        let groups = groups(outline, &alone, T_IN);
        let mut line_of: Vec<(Line, bool)> = lines.iter().map(|l| (*l, false)).collect();
        for g in groups.iter().filter(|g| g.off > 0.0) {
            let leader = g.edges.first().and_then(|i| lines.get(*i)).copied();
            for i in &g.edges {
                if let (Some(to), Some(l)) = (line_of.get_mut(*i), leader) {
                    *to = (l, true);
                }
            }
        }
        let corner = |i: usize| -> Option<V2> {
            let (at, before) = (outline.get(i % n)?.at, (i + n - 1) % n);
            let ((l, moved), (m, also)) = (line_of.get(before)?, line_of.get(i % n)?);
            if !moved && !also {
                return Some(at);
            }
            let to = if l == m {
                l.p + l.d * l.along(at)
            } else {
                l.meet(m)?
            };
            Some(to).filter(|q| (*q - at).length() <= FURTHEST)
        };
        let spoilt = (0..n).find(|i| match (corner(*i), corner(i + 1)) {
            (Some(a), Some(b)) => (b - a).length() < MIN_FEATURE,
            _ => true,
        });
        let lone = |i: usize| alone.get(i) == Some(&true);
        let Some(i) = spoilt else {
            let moved = outline.iter().enumerate();
            return moved
                .map(|(i, e)| OutlineEdge {
                    at: corner(i).unwrap_or(e.at),
                    ..e.clone()
                })
                .collect();
        };
        let about = [(i + n - 1) % n, i, (i + 1) % n];
        if about.iter().all(|k| lone(*k)) {
            return outline.to_vec();
        }
        for k in about {
            if let Some(a) = alone.get_mut(k) {
                *a = true;
            }
        }
    }
}

/// The groups of edges near one line, that of the longest. An edge is in one group at most, that of the longest leader.
///
/// Walls of different kind, pitch or plate are never in one: their planes are not nearly one, and on one line they would
/// be a conflict (6.3).
fn groups(outline: &[OutlineEdge], alone: &[bool], within: f64) -> Vec<OutOfLine> {
    let mut order: Vec<(usize, (V2, V2), Line, &OutlineEdge)> = ring_pairs(outline)
        .enumerate()
        .filter(|(i, _)| alone.get(*i) == Some(&false))
        .filter_map(|(i, (e, f))| Some((i, (e.at, f.at), Line::through(e.at, f.at)?, e)))
        .collect();
    let length = |s: &(V2, V2)| (s.1 - s.0).length();
    order.sort_by(|p, q| length(&q.1).total_cmp(&length(&p.1)).then(p.0.cmp(&q.0)));
    let mut out: Vec<(OutOfLine, Line, &OutlineEdge)> = Vec::new();
    for (i, (a, b), l, e) in order {
        let near = out.iter_mut().find_map(|g| {
            let off = g.1.dist(a).abs().max(g.1.dist(b).abs());
            let one = g.1.d.dot(l.d) > 0.0 && off < within && agree(g.2, e);
            one.then_some((g, off))
        });
        match near {
            Some((g, off)) => {
                g.0.edges.push(i);
                g.0.off = g.0.off.max(off);
            }
            None => {
                let first = OutOfLine {
                    edges: vec![i],
                    off: 0.0,
                };
                out.push((first, l, e));
            }
        }
    }
    out.into_iter()
        .map(|g| g.0)
        .filter(|g| g.edges.len() > 1)
        .collect()
}

fn agree(a: &OutlineEdge, b: &OutlineEdge) -> bool {
    (a.set.kind, a.set.pitch) == (b.set.kind, b.set.pitch) && (a.plate() - b.plate()).abs() <= T_ON
}
