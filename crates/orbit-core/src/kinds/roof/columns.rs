//! Work package: Roof. The roof as upright columns: the plan cut into convex polygons over each of which one plane is the
//! top and one the underside (6.5). `cells.rs` makes one cell of each.
//!
//! The formula of 6.5 can also be carried out literally, by cutting every part along the planes of every other. That goes
//! wrong where two planes are nearly one, which walls a millimetre out of line are enough for: between them lies a wedge
//! thinner than the kernel keeps, over square metres. Here two such planes never cut one cell. They only meet in a line in
//! plan, and that is as good as any other.
//!
//! What is left to look after is the plan itself. Its lines may run together, and then there are columns narrower than
//! `MIN_FEATURE`. Such a one is shared out between the columns on its two long sides ([`shared`]), and the sliver
//! rule of 5.3 then joins each part to the column it goes with.

use super::assembly::{bounds, meet, partition, Trim};
use super::part::Slope;
use super::plan2::{ring_pairs, sides_between, Line};
use super::profile::Face;
use crate::kinds::RoofPart;
use crate::num::{Plane, Rect2, FP_BOUND, MIN_FEATURE, T_IN, T_ON, T_VTX, V2};

/// Below this a column counts as narrow. The snapping of its corners may make it a little narrower than it is here.
const NARROW: f64 = MIN_FEATURE + T_VTX;

/// How often the narrow columns are gone through. Between one of them and a wide one there may be others as narrow, and
/// what does not lie in front of its neighbour waits for the next turn. No plan has many in a row.
const ROUNDS: usize = 16;

/// A corner of a column and the side that starts there.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Corner {
    at: V2,
    /// the line of the side, by number, and whether the side runs its way
    line: usize,
    forward: bool,
}

type Ring = Vec<Corner>;

/// The lines of all sides, each once: sides within `T_ON` of one line have that line, so the faces of two columns side by
/// side lie in one plane to the last bit.
#[derive(Default)]
struct Lines(Vec<Line>);

impl Lines {
    fn of(polygons: &[&Vec<V2>]) -> Lines {
        let mut all: Vec<(f64, Line)> = polygons
            .iter()
            .flat_map(|p| sides_between(p))
            .map(|(a, b, l)| ((b - a).length(), l))
            .collect();
        // The direction of a long side is the more certain one. The sort is stable, so the order is that of the polygons.
        all.sort_by(|p, q| q.0.total_cmp(&p.0));
        let mut out = Lines::default();
        for (length, l) in all {
            if out.find(l.p, l.p + l.d * length).is_none() {
                out.0.push(l);
            }
        }
        out
    }

    /// The line of the side from `a` to `b`. A side a few `T_ON` long is that near many lines, and must have one that runs
    /// about its way, or the column would lie on the wrong side of it.
    fn find(&self, a: V2, b: V2) -> Option<(usize, bool)> {
        let (d, length) = (b - a, (b - a).length());
        let on = |l: &Line| {
            l.dist(a).abs() <= T_ON && l.dist(b).abs() <= T_ON && l.d.cross(d).abs() <= length / 2.0
        };
        let i = self.0.iter().position(on)?;
        self.0.get(i).map(|l| (i, l.d.dot(b - a) > 0.0))
    }

    /// The line of a side, running its way.
    fn along(&self, line: usize, forward: bool) -> Option<Line> {
        let l = self.0.get(line)?;
        Some(if forward { *l } else { l.reversed() })
    }

    fn ring(&self, polygon: &[V2]) -> Ring {
        let corners = sides_between(polygon).filter_map(|(a, b, _)| {
            self.find(a, b).map(|(line, forward)| Corner {
                at: a,
                line,
                forward,
            })
        });
        clean(corners.collect())
    }

    /// The part of a ring to the left of a line. A corner within `T_ON` of the line is on it, and stays where it is.
    fn clip(&self, ring: &Ring, line: usize, forward: bool) -> Ring {
        let Some(l) = self.along(line, forward) else {
            return Ring::new();
        };
        let side = |q: V2| {
            let d = l.dist(q);
            if d.abs() <= T_ON {
                0.0
            } else {
                d
            }
        };
        let mut out = Ring::with_capacity(ring.len() + 1);
        for (a, b) in ring_pairs(ring) {
            let (da, db) = (side(a.at), side(b.at));
            let cut = |at| Corner { at, line, forward };
            let crossing = || a.at + (b.at - a.at) * (da / (da - db));
            if da > 0.0 {
                out.push(*a);
                if db < 0.0 {
                    out.push(cut(crossing()));
                }
            } else if da == 0.0 {
                // What follows on the line itself is the line's.
                out.push(if db > 0.0 { *a } else { cut(a.at) });
            } else if db > 0.0 {
                out.push(Corner {
                    at: crossing(),
                    ..*a
                });
            }
        }
        clean(out)
    }

    /// The least width of a ring, square to one of its sides.
    fn width(&self, ring: &Ring) -> f64 {
        ring.iter()
            .filter_map(|c| self.along(c.line, c.forward))
            .map(|l| ring.iter().map(|c| l.dist(c.at)).fold(0.0, f64::max))
            .reduce(f64::min)
            .unwrap_or(0.0)
    }
}

/// A ring without the sides no longer than `T_ON`, and without corners in the middle of a side.
fn clean(mut ring: Ring) -> Ring {
    let mut i = 0;
    while i < ring.len() && ring.len() >= 3 {
        let n = ring.len();
        let (Some(c), Some(next), Some(before)) = (
            ring.get(i).copied(),
            ring.get((i + 1) % n).copied(),
            ring.get((i + n - 1) % n).copied(),
        ) else {
            break;
        };
        // The corner that stays has the side that goes on from it.
        let short = (next.at - c.at).length() <= T_ON;
        let straight = (before.line, before.forward) == (c.line, c.forward);
        if short || straight {
            ring.remove(i);
            // What was before may be straight now.
            i = i.saturating_sub(1);
        } else {
            i += 1;
        }
    }
    if ring.len() < 3 {
        ring.clear();
    }
    ring
}

#[derive(Clone)]
struct Draft {
    ring: Ring,
    part: usize,
    top: Slope,
    under: Slope,
    /// see [`Column::cut`]
    cut: Option<Plane>,
    /// see [`Column::home`]
    home: usize,
}

impl Draft {
    /// Another piece of the plan under the planes of this one.
    fn over(&self, ring: Ring, cut: Option<Plane>) -> Draft {
        Draft {
            ring,
            cut,
            ..self.clone()
        }
    }
}

/// The roof over one convex polygon of the plan, all of it under one plane and above another.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Column {
    /// counter-clockwise
    pub plan: Vec<V2>,
    /// per side of `plan`, starting at that corner: its upright plane, facing out. Columns side by side have the same.
    pub sides: Vec<Plane>,
    /// the part whose plane is the top, by index
    pub part: usize,
    pub top: Slope,
    pub under: Slope,
    /// where it shares a narrow place with the column on the other side: the plane between the two, facing out
    pub cut: Option<Plane>,
    /// The number of the column it goes with: its own, or for a narrow one that of the wide one it was given to, whose
    /// planes it has.
    pub home: usize,
}

impl Column {
    pub fn around(&self) -> Rect2 {
        bounds(&self.plan)
    }
}

/// The columns of an assembly: disjoint, and together its whole extended footprint, but for films no wider than `T_ON`.
pub(super) fn columns(parts: &[RoofPart]) -> Vec<Column> {
    let (tops, unders) = (partition(parts, Face::Top), partition(parts, Face::Under));
    let polygons: Vec<&Vec<V2>> = tops.iter().chain(&unders).flat_map(|t| &t.0.plan).collect();
    let lines = Lines::of(&polygons);
    let rings = |t: &(Trim, Slope)| -> Vec<(Rect2, Ring)> {
        let plan = t.0.plan.iter();
        plan.map(|p| (bounds(p), lines.ring(p)))
            .filter(|(_, r)| lines.width(r) > T_ON)
            .collect()
    };
    let below: Vec<(Slope, Vec<(Rect2, Ring)>)> = unders.iter().map(|u| (u.1, rings(u))).collect();
    let (mut wide, mut narrow) = (Vec::new(), Vec::new());
    for t in &tops {
        for (around, ring) in rings(t) {
            for (under, theirs) in &below {
                for (_, other) in theirs.iter().filter(|(b, _)| meet(b, &around)) {
                    let ring = other
                        .iter()
                        .fold(ring.clone(), |r, c| lines.clip(&r, c.line, c.forward));
                    let width = lines.width(&ring);
                    if width <= T_ON {
                        continue;
                    }
                    let to = if width < NARROW {
                        &mut narrow
                    } else {
                        &mut wide
                    };
                    to.push(Draft {
                        ring,
                        part: t.0.part,
                        top: t.1,
                        under: *under,
                        cut: None,
                        home: 0,
                    });
                }
            }
        }
    }
    for (i, d) in wide.iter_mut().enumerate() {
        d.home = i;
    }
    widened(&lines, &mut wide, narrow);
    in_touch(&lines, &mut wide);
    wide.iter().map(|d| finished(&lines, d)).collect()
}

/// Shares each narrow column out among those beside it: first the part in front of the one it has the longest border with,
/// between that one and the one on the other side, then the rest again.
fn widened(lines: &Lines, wide: &mut Vec<Draft>, mut narrow: Vec<Draft>) {
    for _ in 0..ROUNDS {
        let mut left = Vec::new();
        for s in narrow {
            // The plan is cut up more finely than the planes ask for. One that goes on under the same two planes changes
            // nothing by taking the narrow place too.
            let same = |d: &Draft| (d.top, d.under) == (s.top, s.under);
            if let Some(near) = beside(lines, &s.ring, wide, None, same) {
                let ring = in_front(lines, &s, &near, &mut left);
                wide.push(near.of.over(ring, None));
                continue;
            }
            let Some(near) = beside(lines, &s.ring, wide, None, |_| true) else {
                left.push(s);
                continue;
            };
            let mut ring = in_front(lines, &s, &near, &mut left);
            let far = beside(lines, &ring, wide, Some(near.side), |_| true);
            if let Some(far) = &far {
                ring = in_front(lines, &s.over(ring, None), far, &mut left);
            }
            let new = match far.and_then(|f| Some((shared(lines, &ring, &near, &f)?, f))) {
                None => vec![near.of.over(ring, None)],
                Some((Share::Far, f)) => vec![f.of.over(ring, None)],
                Some((Share::Both(cut), f)) => vec![
                    near.of.over(ring.clone(), Some(cut)),
                    f.of.over(ring, Some(cut.flipped())),
                ],
            };
            wide.extend(new);
        }
        narrow = left;
        if narrow.is_empty() {
            return;
        }
    }
    // One with nothing beside it keeps its own planes, and the sliver rule decides.
    for mut s in narrow {
        s.home = wide.len();
        wide.push(s);
    }
}

/// A column beside another.
struct Beside {
    of: Draft,
    /// the side of the narrow one that they share
    side: (usize, bool),
    /// the other sides of `of`, which bound what lies in front of it
    others: Vec<(usize, bool)>,
}

/// The column that fits and has the longest border with a ring; when `across` is given, a border that faces that side of
/// the ring.
fn beside(
    lines: &Lines,
    ring: &Ring,
    all: &[Draft],
    across: Option<(usize, bool)>,
    fits: impl Fn(&Draft) -> bool,
) -> Option<Beside> {
    let across = across.and_then(|(l, f)| lines.along(l, f));
    let mut best: Option<(f64, Beside)> = None;
    let fits = |d: &&Draft| fits(d);
    for (a, b) in ring_pairs(ring) {
        let faces = |l: &Line| across.is_none_or(|o| o.d.dot(l.d) < -0.5);
        if !lines.along(a.line, a.forward).is_some_and(|l| faces(&l)) {
            continue;
        }
        for d in all.iter().filter(fits) {
            let common = border(lines, a, b, &d.ring).unwrap_or(0.0);
            if common <= best.as_ref().map_or(T_IN, |(most, _)| most + T_ON) {
                continue;
            }
            let found = Beside {
                of: d.clone(),
                side: (a.line, a.forward),
                others: d
                    .ring
                    .iter()
                    .map(|c| (c.line, c.forward))
                    .filter(|side| *side != (a.line, !a.forward))
                    .collect(),
            };
            let front = found
                .others
                .iter()
                .fold(ring.clone(), |r, (l, f)| lines.clip(&r, *l, *f));
            if lines.width(&front) > T_ON {
                best = Some((common, found));
            }
        }
    }
    best.map(|(_, found)| found)
}

/// The part of `s` that lies in front of a column beside it. The rest goes to `left`.
fn in_front(lines: &Lines, s: &Draft, of: &Beside, left: &mut Vec<Draft>) -> Ring {
    let mut ring = s.ring.clone();
    for (line, forward) in &of.others {
        let off = lines.clip(&ring, *line, !forward);
        if lines.width(&off) > T_ON {
            left.push(s.over(off, None));
        }
        ring = lines.clip(&ring, *line, *forward);
    }
    ring
}

/// How a narrow place goes to the columns on either side of it, when it does not all go to the near one.
enum Share {
    Far,
    /// below this plane to the near one, above it to the far one
    Both(Plane),
}

/// Shares the place `ring` out between the column `near` and the one opposite.
///
/// The top surface is continuous across it, so somewhere in it the planes of the two are equally high, and there they are
/// made to meet. So it is on the underside. Where the crease of the top and that of the underside are not above one
/// another, which is why most of these places are there, the two columns meet in a plane through both. When both creases
/// are between the same two slopes they are parallel, and the roof stays exactly what it was. Otherwise it changes by
/// some fraction of the width times the slope, less than a millimetre or two.
fn shared(lines: &Lines, ring: &Ring, near: &Beside, far: &Beside) -> Option<Share> {
    let (a, b) = (
        lines.along(near.side.0, near.side.1)?,
        lines.along(far.side.0, far.side.1)?,
    );
    let along = |q: V2| a.along(q);
    let from = ring
        .iter()
        .map(|c| along(c.at))
        .fold(f64::INFINITY, f64::min);
    let to = ring
        .iter()
        .map(|c| along(c.at))
        .fold(f64::NEG_INFINITY, f64::max);
    if to - from <= T_IN {
        return None;
    }
    let across = a.d.perp();
    // The two ends of the place: a point on the near side, and how far it is from there to the far side.
    let ends = [from, to].map(|t| {
        let q = a.p + a.d * t;
        (q, (-b.dist(q) / b.d.cross(across)).max(0.0))
    });
    // How far along that way the two columns are equally high; None where they are so everywhere.
    let crease = |face: Face, (q, width): (V2, f64)| {
        let gap = |q: V2| match face {
            Face::Under => near.of.under.under(q) - far.of.under.under(q),
            Face::Top => near.of.top.top(q) - far.of.top.top(q),
        };
        let (g, h) = (gap(q), gap(q + across * width));
        if g.abs().max(h.abs()) <= FP_BOUND {
            None
        } else if (g < 0.0) != (h < 0.0) {
            Some(width * (g / (g - h)))
        } else if g.abs() < h.abs() {
            Some(0.0)
        } else {
            Some(width)
        }
    };
    let [top, under] = [Face::Top, Face::Under].map(|f| ends.map(|e| crease(f, e)));
    let at = |own: [Option<f64>; 2], other: [Option<f64>; 2], i: usize| -> f64 {
        let get = |of: [Option<f64>; 2]| of.get(i).copied().flatten();
        let width = ends.get(i).map_or(0.0, |e| e.1);
        get(own).or(get(other)).unwrap_or(width)
    };
    let tops = [at(top, under, 0), at(top, under, 1)];
    let unders = [at(under, top, 0), at(under, top, 1)];
    let all = || tops.iter().zip(&ends).chain(unders.iter().zip(&ends));
    if all().all(|(d, (_, width))| width - d <= T_ON) {
        return None;
    }
    if all().all(|(d, _)| *d <= T_ON) {
        return Some(Share::Far);
    }
    let points = |d: [f64; 2], z: &dyn Fn(V2) -> f64| {
        let [(p, _), (q, _)] = ends;
        let [e, f] = d;
        [p + across * e, q + across * f].map(|q| q.with_z(z(q)))
    };
    let [p, q] = points(tops, &|q| near.of.top.top(q));
    let [r, s] = points(unders, &|q| near.of.under.under(q));
    let n = ((q - p) + (s - r)).cross((p + q) - (r + s)).normalized()?;
    let n = if n.xy().dot(across) < 0.0 { -n } else { n };
    Some(Share::Both(Plane::through((p + q + r + s) * 0.25, n)))
}

/// How much of the side from `a` to `b` a ring on the other side of its line shares.
fn border(lines: &Lines, a: &Corner, b: &Corner, ring: &Ring) -> Option<f64> {
    let l = lines.along(a.line, a.forward)?;
    let (c, d) = ring_pairs(ring).find(|(c, _)| (c.line, c.forward) == (a.line, !a.forward))?;
    let from = l.along(a.at).max(l.along(d.at));
    let to = l.along(b.at).min(l.along(c.at));
    Some(to - from)
}

/// How far from the line of a side its ends may be once it has the line of the side across from it: with the lattice step
/// that a corner is snapped by, well within `T_VTX`.
const TOUCH: f64 = 3.0 * T_ON;

/// Gives the sides of two columns that touch one line. Being within `T_ON` of a line does not carry over from side to side,
/// so two that lie against one another can each have another line; and a film between two columns, no wider than `T_ON`, is
/// nobody's. The faces there would not cancel, and the roof would have a cut through it a few micrometres wide.
fn in_touch(lines: &Lines, all: &mut [Draft]) {
    for _ in 0..ROUNDS {
        let mut changed = false;
        for i in 0..all.len() {
            for j in i + 1..all.len() {
                let Some(pair) = all.get(i).zip(all.get(j)) else {
                    continue;
                };
                for (at, side, to) in one_line(lines, &pair.0.ring, &pair.1.ring) {
                    let of = if at == 0 { i } else { j };
                    let corner = all.get_mut(of).and_then(|d| d.ring.get_mut(side));
                    if let Some(c) = corner {
                        (c.line, c.forward) = to;
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    for d in all {
        d.ring = clean(on_their_lines(lines, &d.ring));
    }
}

/// The sides of two rings that touch and have two lines: which ring, which side, and the line it is to have.
fn one_line(lines: &Lines, p: &Ring, q: &Ring) -> Vec<(usize, usize, (usize, bool))> {
    let mut out = Vec::new();
    for (i, (a, b)) in ring_pairs(p).enumerate() {
        let Some(l) = Line::through(a.at, b.at) else {
            continue;
        };
        for (j, (c, d)) in ring_pairs(q).enumerate() {
            if a.line == c.line {
                continue;
            }
            let Some(m) = Line::through(c.at, d.at).filter(|m| m.d.dot(l.d) < -0.5) else {
                continue;
            };
            let (from, to) = (l.along(d.at).max(0.0), l.along(c.at).min(l.along(b.at)));
            let apart = |t: f64| m.dist(l.p + l.d * t).abs();
            if to - from <= T_IN || apart(from).max(apart(to)) > TOUCH {
                continue;
            }
            // The line of the longer one if it will do, since they are numbered by length.
            let near = |line: usize, (e, f): (V2, V2)| {
                let l = lines.along(line, true);
                l.is_some_and(|l| l.dist(e).abs().max(l.dist(f).abs()) <= TOUCH)
            };
            let first = (1, j, (a.line, !a.forward));
            let second = (0, i, (c.line, !c.forward));
            let (of_a, of_c) = (near(a.line, (c.at, d.at)), near(c.line, (a.at, b.at)));
            match (of_a, of_c) {
                (true, true) => out.push(if a.line < c.line { first } else { second }),
                (true, false) => out.push(first),
                (false, true) => out.push(second),
                (false, false) => {}
            }
        }
    }
    out
}

/// The ring with every corner where its two sides meet, unless that is further away than a side may be from its line.
fn on_their_lines(lines: &Lines, ring: &Ring) -> Ring {
    let before = ring.iter().cycle().skip(ring.len().saturating_sub(1));
    ring.iter()
        .zip(before)
        .map(|(c, p)| {
            let own = lines.along(c.line, c.forward);
            let meet = own.and_then(|l| l.meet(&lines.along(p.line, p.forward)?));
            let at = meet
                .filter(|q| (*q - c.at).length() <= T_VTX)
                .unwrap_or(c.at);
            Corner { at, ..*c }
        })
        .collect()
}

fn finished(lines: &Lines, d: &Draft) -> Column {
    let upright = |c: &Corner| {
        let l = lines.along(c.line, true)?;
        let p = Plane::through(l.p.with_z(0.0), l.right().with_z(0.0));
        Some(if c.forward { p } else { p.flipped() })
    };
    Column {
        plan: d.ring.iter().map(|c| c.at).collect(),
        sides: d.ring.iter().filter_map(upright).collect(),
        part: d.part,
        top: d.top,
        under: d.under,
        cut: d.cut,
        home: d.home,
    }
}

#[cfg(test)]
mod tests {
    use super::super::layout::{assemble, RoofMember};
    use super::super::plan2::signed_area;
    use super::super::shapes::{OutlineEdge, Pitch, RoofShape, RoofSpec};
    use super::*;
    use crate::ids::InstId;

    fn parts(outline: &[(f64, f64)]) -> Vec<RoofPart> {
        let edges = outline
            .iter()
            .map(|p| OutlineEdge::new(None, V2::new(p.0, p.1), 3.0));
        let spec = RoofSpec {
            pitch: Some(Pitch::Slope(0.75)),
            overhang: Some(0.3),
            ..RoofSpec::new(RoofShape::Hip)
        };
        let m = RoofMember::new(InstId(1), "r", edges.collect(), spec);
        assemble(&[m]).unwrap().layout.parts
    }

    const L: [(f64, f64); 6] = [
        (0.0, 0.0),
        (9.0, 0.0),
        (9.0, 5.0),
        (4.0, 5.0),
        (4.0, 8.0),
        (0.0, 8.0),
    ];

    /// The L with its long wall bent out by this much at the middle.
    fn bent(by: f64) -> Vec<(f64, f64)> {
        let mut o = L.to_vec();
        o.insert(1, (4.5, -by));
        o
    }

    fn area(c: &Column) -> f64 {
        signed_area(&c.plan)
    }

    #[test]
    fn the_columns_of_a_hip_fill_its_eaves() {
        // 9.6 × 5.6 and 4.6 × 3 more.
        let all = columns(&parts(&L));
        let sum: f64 = all.iter().map(area).sum();
        assert!((sum - (9.6 * 5.6 + 4.6 * 3.0)).abs() < 1e-6, "{sum}");
        for c in &all {
            assert!(area(c) > 0.0 && c.plan.len() == c.sides.len());
            // Every corner is on the two planes that meet there, and inside the others.
            for (i, q) in c.plan.iter().enumerate() {
                let off = |k: usize| c.sides[k % c.sides.len()].distance(q.with_z(0.0));
                assert!(off(i).abs() <= T_ON && off(i + c.sides.len() - 1).abs() <= T_ON);
                assert!((0..c.sides.len()).all(|k| off(k) <= T_ON));
            }
        }
    }

    #[test]
    fn neighbours_have_the_same_upright_plane() {
        for by in [0.0, 1e-5, 2e-4, 5e-3] {
            let all = columns(&parts(&bent(by)));
            let sides = |c: &Column| -> Vec<(V2, V2, Plane)> {
                let next = c.plan.iter().cycle().skip(1);
                let ends = c.plan.iter().zip(next).zip(&c.sides);
                ends.map(|((a, b), p)| (*a, *b, *p)).collect()
            };
            for (i, c) in all.iter().enumerate() {
                for (a, b, p) in sides(c) {
                    for (e, f, q) in all.iter().skip(i + 1).flat_map(sides) {
                        let (d, len) = ((b - a) * (1.0 / (b - a).length()), (b - a).length());
                        let common = d.dot(e - a).min(len) - d.dot(f - a).max(0.0);
                        let off = (e - a).cross(d).abs().max((f - a).cross(d).abs());
                        if p.n.dot(q.n) < -0.999_999 && common > 1e-3 && off < 1e-6 {
                            assert_eq!(p, q.flipped(), "bent by {by}: from {a:?} to {b:?}");
                        }
                    }
                }
            }
        }
    }

    /// Two mansards of one plate over one another at half a right angle: among their creases are some that run together.
    fn crossing() -> Vec<RoofPart> {
        let over = |i: u128, at: V2, w: f64, d: f64, turn: f64| {
            let (sin, cos) = turn.sin_cos();
            let corners = [(-w, -d), (w, -d), (w, d), (-w, d)];
            let edge = |(x, y): (f64, f64)| {
                let q = V2::new(x * cos - y * sin, x * sin + y * cos) * 0.5;
                OutlineEdge::new(None, at + q, 3.0)
            };
            let spec = RoofSpec::new(RoofShape::Mansard);
            RoofMember::new(InstId(i), "r", corners.map(edge).to_vec(), spec)
        };
        let main = over(1, V2::ZERO, 7.963393424516158, 7.638709439514227, 0.0);
        let mut second = over(
            2,
            V2::new(2.6260353783287567, 0.47791461158993),
            7.072472340280646,
            7.448026201271464,
            0.3,
        );
        let turn = std::f64::consts::FRAC_PI_4;
        let mut third = over(
            3,
            V2::new(-3.3984687661411095, -3.0237567133581846),
            10.196912209182925,
            4.281919198114925,
            turn,
        );
        second.joins = Some(InstId(1));
        third.joins = Some(InstId(1));
        assemble(&[main, second, third]).unwrap().layout.parts
    }

    #[test]
    fn a_narrow_column_has_the_planes_of_one_beside_it() {
        let parts = crossing();
        let all = columns(&parts);
        let shared: Vec<&Column> = all.iter().filter(|c| c.cut.is_some()).collect();
        assert!(!shared.is_empty());
        for c in &shared {
            let home = &all[c.home];
            assert_eq!((c.part, c.top, c.under), (home.part, home.top, home.under));
            assert_eq!(home.cut, None);
            // The other half goes to the other side of the same plane.
            let other = |o: &&Column| o.plan == c.plan && o.home != c.home;
            let theirs = all.iter().find(other).and_then(|o| o.cut);
            assert_eq!(theirs, c.cut.map(|p| p.flipped()));
        }
        // What is shared is there twice, half to each, and the rest once: together they are the plan of the roof.
        let whole: f64 = all.iter().filter(|c| c.cut.is_none()).map(area).sum();
        let twice: f64 = shared.iter().map(|c| area(c)).sum();
        let faces = partition(&parts, Face::Top);
        let want: f64 = faces
            .iter()
            .flat_map(|t| &t.0.plan)
            .map(|p| signed_area(p))
            .sum();
        assert!(
            (whole + twice / 2.0 - want).abs() < 1e-4,
            "{whole} {twice} {want}"
        );
        assert!(twice / 2.0 < NARROW * 10.0, "{twice}");
    }

    #[test]
    fn what_goes_with_a_column_is_beside_it_and_no_wide_one_goes_with_another() {
        for parts in [crossing(), parts(&bent(4e-4)), parts(&L)] {
            for (i, c) in columns(&parts).iter().enumerate() {
                let l = |a: &V2, b: &V2| Line::through(*a, *b).unwrap();
                let width = ring_pairs(&c.plan)
                    .map(|(a, b)| c.plan.iter().map(|q| l(a, b).dist(*q)).fold(0.0, f64::max))
                    .fold(f64::INFINITY, f64::min);
                assert!(
                    c.home == i || width < NARROW + T_VTX,
                    "{i} {} {width}",
                    c.home
                );
            }
        }
    }
}
