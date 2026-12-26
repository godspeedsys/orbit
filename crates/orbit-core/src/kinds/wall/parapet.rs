//! Work package: Walls and openings. Implements `parapet` (4.7, 8.2): an upstand along the edges of a floor or a flat roof.
//!
//! A parapet is a wall in all but its path and its place in the joints. Its path is the edges of its support's outline: the
//! free ones, which the layout of the level finds ([`EdgeRun`]), or those that are listed. The pieces that meet at a corner
//! of the outline are mitred there as the corner of one path is, and the others end square. The rest is as for a wall: its
//! joints are solved with the class [`JoinClass::Parapet`](super::joints::JoinClass), its solid is
//! [`wall_solid`](super::wall_solid), and openings are laid in its faces as in any wall.
//!
//! It stands on its support, so the two are fused (4.5) by sharing a face; no part of either is taken from the other.

use std::collections::VecDeque;

use super::members::{Justify, MemberSpec, PathMember};
use crate::diag::codes;
use crate::ids::{InstId, Sym};
use crate::kernel::Region2;
use crate::kinds::opening::{range, say, Refusal};
use crate::kinds::{Catalog, EdgeRun, MemberSeg, PlanRole};
use crate::num::{to_lattice, Frame, MIN_FEATURE, T_ON, V2};
use crate::value::Path2;

/// Adds what this file defines to the catalogue (15.2). Nothing yet: the kind needs the engine it is bound to.
pub fn register(cat: &mut Catalog) {}

/// The area two strips share when they do more than touch, whatever rounding to the lattice does along ten metres.
const A_SHARED: f64 = 1.0e-4;

/// `edges:` of a parapet.
#[derive(Clone, Copy, Debug)]
pub enum RimEdges<'a> {
    /// `free`: what `LevelPlan::free_edges` has for the support
    Free(&'a [EdgeRun]),
    Listed(&'a [RimEdge<'a>]),
}

/// One entry of a list of edges.
#[derive(Clone, Copy, Debug)]
pub enum RimEdge<'a> {
    /// every edge of the outline with this label
    Label(&'a str),
    /// `outline.edge(west, from: 0, to: 8m)`, or any other path in the world with the support to its left
    Path(&'a Path2),
}

/// The parameters of a parapet (8.2).
#[derive(Clone, Copy, Debug)]
pub struct ParapetSpec<'a> {
    pub inst: InstId,
    pub level: Option<InstId>,
    /// of the support, in the world and in canonical form (`Path2::normalise`): the edges of its contour are numbered
    /// from 0, and those of its holes go on from there
    pub outline: &'a Path2,
    /// the own frame of the support, for compass words
    pub frame: Frame,
    pub edges: RimEdges<'a>,
    /// the elevation of the support's top
    pub base: f64,
    pub height: f64,
    pub thickness: f64,
    pub justify: Justify,
}

impl<'a> ParapetSpec<'a> {
    /// A parapet with the metric defaults of 8.2: 900 mm high and 150 mm thick, its outer face over the edge.
    pub fn on(inst: InstId, outline: &'a Path2, base: f64, edges: RimEdges<'a>) -> ParapetSpec<'a> {
        ParapetSpec {
            inst,
            level: None,
            outline,
            frame: Frame::WORLD,
            edges,
            base,
            height: 0.9,
            thickness: 0.15,
            justify: Justify::default_for(outline.closed, true),
        }
    }
}

/// Where a parapet runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Parapet {
    /// its segments are the runs, each named after its edge. Those that meet follow one another. It counts as closed, for
    /// its outside is known: a compass word means an outer face
    pub run: PathMember,
    /// free parts of an edge that are shorter than the parapet is thick: nothing stands there
    pub left_out: Vec<EdgeRun>,
}

impl Parapet {
    /// `length` (8.2): along the edges.
    pub fn length(&self) -> f64 {
        let segs = self.run.member.segs.iter();
        segs.map(|s| (s.b - s.a).length()).sum()
    }
}

/// One edge of a parapet's path.
#[derive(Clone, Debug)]
struct Piece {
    a: V2,
    b: V2,
    label: Option<Sym>,
}

/// The edges of a path: of its contour, with their labels, and then of its holes.
fn edges_of(path: &Path2) -> Vec<Piece> {
    let around = |pts: &[V2], closed: bool, label: &dyn Fn(usize) -> Option<Sym>| -> Vec<Piece> {
        let count = if closed {
            pts.len()
        } else {
            pts.len().saturating_sub(1)
        };
        let next = pts.iter().cycle().skip(1);
        let edge = |(i, (a, b)): (usize, (&V2, &V2))| Piece {
            a: *a,
            b: *b,
            label: label(i),
        };
        pts.iter()
            .zip(next)
            .take(count)
            .enumerate()
            .map(edge)
            .collect()
    };
    let mut out = around(&path.pts, path.closed, &|i| {
        path.labels.get(i).cloned().flatten()
    });
    for hole in &path.holes {
        out.extend(around(hole, true, &|_| None));
    }
    out
}

/// A free part of an edge: its distances from the two ends of the edge.
struct Part<'a> {
    run: &'a EdgeRun,
    edge: usize,
    from: f64,
    past: f64,
}

/// Keeps the free parts at a corner off one another. Parts that both reach the corner are mitred there. Otherwise there is
/// a gap at the corner, and two parts that come near to it would share the room inside it: the one that comes nearer keeps
/// its place, and the other stops where the first one's strip ends. Neither reaches over the other edge of the outline.
fn part_corners(edges: &[Piece], parts: &mut [Part], left: f64, right: f64) {
    let length = |i: usize| edges.get(i).map_or(0.0, |e| (e.b - e.a).length());
    for i in 0..edges.len() {
        let Some(before) = edges.get(i) else { continue };
        let follows = |e: &Piece| (e.a - before.b).length() <= T_ON;
        let Some((j, after)) = edges
            .iter()
            .enumerate()
            .find(|(j, e)| *j != i && follows(e))
        else {
            continue;
        };
        let (Some(u), Some(v)) = (
            (before.b - before.a).normalized(),
            (after.b - after.a).normalized(),
        ) else {
            continue;
        };
        let sine = u.cross(v).abs();
        // The side the bodies come together on, and the cosine of the angle they have there.
        let (thick, cosine) = (if u.cross(v) > 0.0 { left } else { right }, -u.dot(v));
        if sine < super::members::SIN_STRAIGHT || thick <= 0.0 {
            continue;
        }
        let last = |p: &&mut Part| p.edge == i && p.past < length(i);
        let first = |p: &&mut Part| p.edge == j && p.from < length(j);
        // Of the parts of an edge the last is the nearest to its end, and the first to its start.
        let near_end = parts
            .iter_mut()
            .filter(last)
            .map(|p| p.past)
            .reduce(f64::min);
        let near_start = parts
            .iter_mut()
            .filter(first)
            .map(|p| p.from)
            .reduce(f64::min);
        let nearest = |d: Option<f64>| d.unwrap_or(f64::INFINITY);
        let (d0, d1) = (nearest(near_end), nearest(near_start));
        if d0 <= T_ON && d1 <= T_ON {
            continue;
        }
        let clear = thick * (1.0 + cosine.max(0.0)) / sine;
        let inside = thick * cosine.max(0.0) / sine;
        // One that reaches the corner itself runs into whatever has taken the other edge.
        let least = |own: f64, other: f64, first: bool| {
            let yields = own > other || (own == other && !first);
            match (yields && other < clear, own <= T_ON) {
                (true, _) => clear,
                (false, true) => 0.0,
                (false, false) => inside,
            }
        };
        let (end, start) = (least(d0, d1, true), least(d1, d0, false));
        for p in parts.iter_mut() {
            if p.edge == i {
                p.past = p.past.max(end);
            }
            if p.edge == j {
                p.from = p.from.max(start);
            }
        }
    }
}

/// The free runs as pieces, and those too short to build.
fn free(
    edges: &[Piece],
    runs: &[EdgeRun],
    (left, right): (f64, f64),
) -> Result<(Vec<Piece>, Vec<EdgeRun>), Refusal> {
    let mut parts = Vec::with_capacity(runs.len());
    let long = |e: &Piece| (e.b - e.a).length();
    for run in runs {
        let edge = run.edge as usize;
        let Some(length) = edges.get(edge).map(long) else {
            let message = format!("the support has no edge {}", run.edge);
            return Err(Refusal::new(codes::E_PATH, message));
        };
        let (from, past) = (run.from.max(0.0), (length - run.to).max(0.0));
        parts.push(Part {
            run,
            edge,
            from,
            past,
        });
    }
    parts.sort_by(|a, b| a.edge.cmp(&b.edge).then(a.from.total_cmp(&b.from)));
    part_corners(edges, &mut parts, left, right);
    let (mut out, mut left_out) = (Vec::new(), Vec::new());
    for part in parts {
        let Some(edge) = edges.get(part.edge) else {
            continue;
        };
        let length = long(edge);
        let whole = part.from <= T_ON && part.past <= T_ON;
        if !whole && length - part.from - part.past < (left + right).max(MIN_FEATURE) {
            left_out.push(part.run.clone());
            continue;
        }
        let at = |t: f64| edge.a + (edge.b - edge.a) * (t / length);
        // The corners of the outline are kept to the bit, so that runs that meet there do.
        out.push(Piece {
            a: if part.from <= T_ON {
                edge.a
            } else {
                at(part.from)
            },
            b: if part.past <= T_ON {
                edge.b
            } else {
                at(length - part.past)
            },
            label: Some(part.run.name.clone()),
        });
    }
    Ok((out, left_out))
}

/// The listed edges as pieces: those of the outline in its order, then the paths.
fn listed(edges: &[Piece], list: &[RimEdge]) -> Result<Vec<Piece>, Refusal> {
    let mut chosen = vec![false; edges.len()];
    let mut paths = Vec::new();
    for entry in list {
        match entry {
            RimEdge::Path(path) => {
                let path = path.normalise().map_err(|e| {
                    Refusal::new(codes::E_PATH, format!("a path in the list of edges: {e}"))
                })?;
                paths.extend(edges_of(&path));
            }
            RimEdge::Label(label) => {
                let index = |i: usize| label.strip_prefix('e') == Some(i.to_string().as_str());
                let named = |i: usize, e: &Piece| match &e.label {
                    Some(l) => **l == **label,
                    None => index(i),
                };
                let mut any = false;
                for (i, (edge, chosen)) in edges.iter().zip(&mut chosen).enumerate() {
                    if named(i, edge) {
                        (any, *chosen) = (true, true);
                    }
                }
                if !any {
                    let name = |(i, e): (usize, &Piece)| match &e.label {
                        Some(l) => format!("`{l}`"),
                        None => format!("`e{i}`"),
                    };
                    let mut names: Vec<String> = edges.iter().enumerate().map(name).collect();
                    names.dedup();
                    let message = format!(
                        "the outline of the support has no edge `{label}`; its edges are {}",
                        names.join(", ")
                    );
                    return Err(Refusal::new(codes::E_ANCHOR, message));
                }
            }
        }
    }
    let picked = edges
        .iter()
        .zip(chosen)
        .enumerate()
        .filter(|(_, (_, c))| *c);
    let named = picked.map(|(i, (e, _))| Piece {
        label: e.label.clone().or_else(|| Some(format!("e{i}").into())),
        ..e.clone()
    });
    Ok(named.chain(paths).collect())
}

/// How much of a piece another one runs along, either way.
fn doubled(p: &Piece, q: &Piece) -> f64 {
    let Some(u) = (p.b - p.a).normalized() else {
        return 0.0;
    };
    let at = |v: V2| ((v - p.a).dot(u), (v - p.a).cross(u).abs());
    let ((s0, d0), (s1, d1)) = (at(q.a), at(q.b));
    if d0.max(d1) > T_ON {
        return 0.0;
    }
    s0.max(s1).min((p.b - p.a).length()) - s0.min(s1).max(0.0)
}

/// Pieces that follow one another, end to start, as paths, and whether each closes. A path is as long as it can be: it
/// begins where nothing comes before it, or it is closed.
fn chains(pieces: Vec<Piece>) -> Vec<(Vec<Piece>, bool)> {
    let meets = |a: &Piece, b: &Piece| (a.b - b.a).length() <= T_ON;
    let mut waiting: VecDeque<Piece> = pieces.into();
    let mut out = Vec::new();
    while let Some(first) = waiting.pop_front() {
        let mut chain = VecDeque::from([first]);
        let mut closed = false;
        while let (Some(first), Some(last)) = (chain.front(), chain.back()) {
            if chain.len() > 2 && meets(last, first) {
                closed = true;
                break;
            }
            let after = waiting.iter().position(|p| meets(last, p));
            let before = waiting.iter().position(|p| meets(p, first));
            if let Some(p) = after.and_then(|i| waiting.remove(i)) {
                chain.push_back(p);
            } else if let Some(p) = before.and_then(|i| waiting.remove(i)) {
                chain.push_front(p);
            } else {
                break;
            }
        }
        out.push((chain.into(), closed));
    }
    out
}

impl Parapet {
    pub fn new(spec: &ParapetSpec) -> Result<Parapet, Refusal> {
        range(
            "the height of a parapet",
            spec.height,
            MIN_FEATURE,
            f64::INFINITY,
        )?;
        let edges = edges_of(spec.outline);
        let (pieces, left_out) = match spec.edges {
            RimEdges::Free(runs) => free(&edges, runs, spec.justify.offsets(spec.thickness))?,
            RimEdges::Listed(list) => (listed(&edges, list)?, Vec::new()),
        };
        if pieces.is_empty() {
            let message = match spec.edges {
                RimEdges::Free(_) => "no edge of the support has a free part as long as the parapet is thick: something stands on each of them",
                RimEdges::Listed(_) => "the list of edges is empty: the parapet has nowhere to stand",
            };
            return Err(Refusal::new(codes::E_PATH, message));
        }
        for (i, p) in pieces.iter().enumerate() {
            let twice = pieces
                .iter()
                .skip(i + 1)
                .any(|q| doubled(p, q) > MIN_FEATURE);
            if twice {
                let name = p.label.as_deref().unwrap_or("an edge");
                let message = format!("the parapet would run along `{name}` twice");
                return Err(Refusal::new(codes::E_PATH, message));
            }
        }

        let mut run: Option<PathMember> = None;
        for (chain, closed) in chains(pieces) {
            let mut pts: Vec<V2> = chain.iter().map(|p| p.a).collect();
            let mut labels: Vec<Option<Sym>> = chain.iter().map(|p| p.label.clone()).collect();
            if !closed {
                pts.extend(chain.last().map(|p| p.b));
                labels.push(None);
            }
            let path = Path2 {
                fixed: vec![true; pts.len()],
                pts,
                closed,
                labels,
                ..Path2::default()
            };
            let member = MemberSpec {
                inst: spec.inst,
                role: PlanRole::Bounds,
                level: spec.level,
                path: &path,
                frame: spec.frame,
                thickness: spec.thickness,
                justify: spec.justify,
                edges: &[],
                base: spec.base,
                top: Some(spec.base + spec.height),
            };
            let part = PathMember::laid(&member, &path).map_err(|e| {
                let message = format!("a parapet {} thick: {e}", say(spec.thickness));
                Refusal::new(e.diag().code, message)
            })?;
            match &mut run {
                Some(run) => run.member.segs.extend(part.member.segs),
                None => run = Some(part),
            }
        }
        let Some(mut run) = run else {
            return Err(Refusal::new(codes::E_PATH, "the parapet has no path"));
        };
        run.closed = true;
        // Two runs of one parapet have no joint but the corner of its path.
        let strip = |s: &MemberSeg| Region2 {
            pieces: vec![s
                .strip
                .iter()
                .map(|p| [to_lattice(p.x), to_lattice(p.y)])
                .collect()],
        };
        let strips: Vec<Region2> = run.member.segs.iter().map(strip).collect();
        for (i, a) in strips.iter().enumerate() {
            let over = |b: &Region2| a.intersect(b).area() > A_SHARED;
            if let Some(j) = strips.iter().skip(i + 1).position(over) {
                let message = format!(
                    "at {} thick the parapet over `{}` runs into that over `{}`",
                    say(spec.thickness),
                    run.edge_name(i),
                    run.edge_name(i + 1 + j)
                );
                return Err(Refusal::new(codes::E_PATH, message));
            }
        }
        Ok(Parapet { run, left_out })
    }
}
