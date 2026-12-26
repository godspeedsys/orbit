//! Work package: Drawings. Straight strokes in the view plane, and stretches along them. The last step of 13.4: "coincident
//! segments are merged (bodies in contact share edges), and the heavier pen wins".

use std::collections::BTreeMap;

use orbit_base::draw::{Pen, Prim2};
use rstar::primitives::{GeomWithData, Rectangle};
use rstar::{RTree, AABB};

use crate::draw::poly2::Extent;
use crate::ids::InstId;
use crate::kernel::poly::pairs;
use crate::kernel::weld::{find, join};
use crate::num::{Rect2, TOL, T_IN, T_SEP, V2};

/// A straight line of a drawing. It runs from its left end to its right, or upward where it is upright.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub a: V2,
    pub b: V2,
    pub pen: Pen,
    pub src: InstId,
}

/// Which of two pens on one line is seen: the lower. By the weights of 13.5, a line that is whole before one that is dashed.
pub(crate) fn rank(pen: Pen) -> u8 {
    match pen {
        Pen::Cut => 0,
        Pen::Outline => 1,
        Pen::Medium => 2,
        Pen::Fine => 3,
        Pen::Dim => 4,
        Pen::Hidden => 5,
        Pen::Above => 6,
        Pen::Center => 7,
        Pen::Hatch => 8,
    }
}

impl Stroke {
    pub(crate) fn new(a: V2, b: V2, pen: Pen, src: InstId) -> Stroke {
        let forward = if (b.x - a.x).abs() > T_IN {
            b.x > a.x
        } else {
            b.y >= a.y
        };
        let (a, b) = if forward { (a, b) } else { (b, a) };
        Stroke { a, b, pen, src }
    }

    pub fn length(&self) -> f64 {
        (self.b - self.a).length()
    }

    fn order(&self, o: &Stroke) -> std::cmp::Ordering {
        let key = |s: &Stroke| (rank(s.pen), s.src);
        let at = |p: V2, q: V2| p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y));
        key(self)
            .cmp(&key(o))
            .then(at(self.a, o.a))
            .then(at(self.b, o.b))
    }
}

/// The straight parts of some primitives, as strokes.
pub(crate) fn strokes_of(prims: &[Prim2]) -> Vec<Stroke> {
    let mut out = Vec::new();
    for p in prims {
        match p {
            Prim2::Line { a, b, pen, src } => out.push(Stroke::new(*a, *b, *pen, *src)),
            Prim2::Polyline {
                pts,
                closed,
                pen,
                src,
            } => {
                let n = pts.len();
                let steps = if *closed { n } else { n.saturating_sub(1) };
                let steps = pairs(pts).take(steps);
                out.extend(steps.map(|(a, b)| Stroke::new(a, b, *pen, *src)));
            }
            _ => {}
        }
    }
    out
}

// ---- Stretches ----

/// A set of stretches of a line, as distances from its start.
///
/// Where a line runs from one polygon into the next, the two stretches may miss one another by as much as the polygons do,
/// and by more where it crosses their joint at a slant. So each stretch is kept twice: as it is, and as it would be if the
/// polygon were `TOL` larger. The first says where a line ends; the second, whether a gap is one.
#[derive(Clone, Debug, Default)]
pub(crate) struct Stretches {
    exact: Vec<(f64, f64)>,
    grown: Vec<(f64, f64)>,
}

impl Stretches {
    pub fn add(&mut self, exact: Option<(f64, f64)>, grown: (f64, f64)) {
        self.exact.extend(exact);
        self.grown.push(grown);
    }

    pub fn extend(&mut self, o: &Stretches) {
        self.exact.extend(&o.exact);
        self.grown.extend(&o.grown);
    }

    /// What of `0..length` is in none of them.
    pub fn gaps(&self, length: f64) -> Vec<(f64, f64)> {
        let grown = union(self.grown.clone());
        let is_joint =
            |(lo, hi): &(f64, f64)| grown.iter().any(|(from, to)| from <= lo && hi <= to);
        gaps(&union(self.exact.clone()), length)
            .into_iter()
            .filter(|g| !is_joint(g))
            .collect()
    }
}

fn union(mut of: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    of.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut out: Vec<(f64, f64)> = Vec::with_capacity(of.len());
    for (from, to) in of {
        match out.last_mut() {
            Some(last) if from <= last.1 => last.1 = last.1.max(to),
            _ => out.push((from, to)),
        }
    }
    out
}

/// The complement of a sorted union.
fn gaps(of: &[(f64, f64)], length: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let mut from = 0.0f64;
    for (lo, hi) in of.iter().copied().chain([(length, length)]) {
        if lo.min(length) > from {
            out.push((from, lo.min(length)));
        }
        from = from.max(hi);
    }
    out
}

/// What of the first set is in the second as well. Both are sorted and disjoint, and so is the result.
pub(crate) fn common(a: &[(f64, f64)], b: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for (lo, hi) in a {
        for (from, to) in b {
            let (l, h) = (lo.max(*from), hi.min(*to));
            if h > l {
                out.push((l, h));
            }
        }
    }
    out
}

/// What of the first set is not in the second.
pub(crate) fn without(a: &[(f64, f64)], b: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for (lo, hi) in a {
        let inside: Vec<(f64, f64)> = b
            .iter()
            .filter(|(from, to)| to > lo && from < hi)
            .map(|(from, to)| ((from - lo).max(0.0), (to - lo).max(0.0)))
            .collect();
        out.extend(
            gaps(&inside, hi - lo)
                .into_iter()
                .map(|(l, h)| (lo + l, if h == hi - lo { *hi } else { lo + h })),
        );
    }
    out
}

/// The same without what is too short to draw: a gap or a stretch of no more than `T_SEP` goes to what is round it.
pub(crate) fn cleaned(of: Vec<(f64, f64)>, length: f64) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::with_capacity(of.len());
    for (from, to) in of {
        let from = if from <= T_SEP { 0.0 } else { from };
        let to = if to >= length - T_SEP { length } else { to };
        match out.last_mut() {
            Some(last) if from - last.1 <= T_SEP => last.1 = last.1.max(to),
            _ => out.push((from, to)),
        }
    }
    out.retain(|(from, to)| to - from > T_SEP);
    out
}

/// The point at a distance along a line of a known length.
pub(crate) fn along(a: V2, b: V2, length: f64, t: f64) -> V2 {
    if t <= 0.0 {
        a
    } else if t >= length {
        b
    } else {
        a + (b - a) * (t / length)
    }
}

// ---- Joining and merging ----

type Boxed = GeomWithData<Rectangle<[f64; 2]>, usize>;

/// Boxes in the view plane, by number.
pub(crate) struct Index(RTree<Boxed>);

impl Index {
    pub fn new(of: impl Iterator<Item = Rect2>) -> Index {
        let boxed = of.enumerate().filter(|(_, r)| !r.is_empty()).map(|(i, r)| {
            let corners = Rectangle::from_corners([r.min.x, r.min.y], [r.max.x, r.max.y]);
            GeomWithData::new(corners, i)
        });
        Index(RTree::bulk_load(boxed.collect()))
    }

    /// The numbers of the boxes within `TOL` of one, in order.
    pub fn near(&self, r: &Rect2) -> Vec<usize> {
        let (lo, hi) = (r.min, r.max);
        let around = AABB::from_corners([lo.x - TOL, lo.y - TOL], [hi.x + TOL, hi.y + TOL]);
        let found = self.0.locate_in_envelope_intersecting(&around);
        let mut out: Vec<usize> = found.map(|g| g.data).collect();
        out.sort_unstable();
        out
    }
}

fn off(p: V2, a: V2, u: V2) -> f64 {
    u.cross(p - a).abs()
}

/// Whether two strokes are parts of one line that touch.
fn touches(s: &Stroke, t: &Stroke) -> bool {
    let long = if s.length() >= t.length() { s } else { t };
    let Some(u) = (long.b - long.a).normalized() else {
        return false;
    };
    let place = |p: V2| u.dot(p - long.a);
    let span = |s: &Stroke| {
        let (a, b) = (place(s.a), place(s.b));
        (a.min(b), a.max(b))
    };
    let ((a, b), (c, d)) = (span(s), span(t));
    a.max(c) - b.min(d) <= T_SEP
        && [s.a, s.b, t.a, t.b]
            .iter()
            .all(|p| off(*p, long.a, u) <= 2.0 * TOL)
}

/// Strokes of one pen and one source that continue or overlap one another, as one each. How the cells of a wall divide it
/// does not show.
fn joined(strokes: Vec<Stroke>) -> Vec<Stroke> {
    let mut groups: BTreeMap<(u8, InstId), Vec<Stroke>> = BTreeMap::new();
    for s in strokes {
        groups.entry((rank(s.pen), s.src)).or_default().push(s);
    }
    let mut out = Vec::new();
    for group in groups.into_values() {
        let index = Index::new(group.iter().map(|s| Rect2::from_points([s.a, s.b])));
        let mut parent: Vec<usize> = (0..group.len()).collect();
        for (i, s) in group.iter().enumerate() {
            // Twice the reach of the index covers a gap of `T_SEP`.
            let reach = V2::new(T_SEP, T_SEP);
            let r = Rect2::from_points([s.a, s.b]);
            let r = Rect2 {
                min: r.min - reach,
                max: r.max + reach,
            };
            for j in index.near(&r).into_iter().filter(|j| *j > i) {
                if group.get(j).is_some_and(|t| touches(s, t)) {
                    join(&mut parent, i, j);
                }
            }
        }
        let mut lines: BTreeMap<usize, Vec<Stroke>> = BTreeMap::new();
        for (i, s) in group.iter().enumerate() {
            lines.entry(find(&mut parent, i)).or_default().push(*s);
        }
        for line in lines.into_values() {
            in_one(line, &mut out);
        }
    }
    out
}

/// Joins strokes that each touch another on its line. Along a curve of short strokes each is in line with the next, but the
/// first is not with the last; so a joined stroke never leaves an end it runs over by more than `TOL`.
fn in_one(line: Vec<Stroke>, out: &mut Vec<Stroke>) {
    let longest = line
        .iter()
        .max_by(|s, t| s.length().total_cmp(&t.length()).then(t.order(s)));
    let Some((u, o)) = longest.and_then(|s| Some(((s.b - s.a).normalized()?, s.a))) else {
        return;
    };
    let place = |p: V2| u.dot(p - o);
    let mut parts: Vec<(f64, f64, Stroke)> = line
        .into_iter()
        .map(|s| {
            let s = if place(s.a) <= place(s.b) {
                s
            } else {
                Stroke {
                    a: s.b,
                    b: s.a,
                    ..s
                }
            };
            (place(s.a), place(s.b), s)
        })
        .collect();
    parts.sort_by(|s, t| s.0.total_cmp(&t.0).then(s.1.total_cmp(&t.1)));
    let mut run: Option<(f64, Stroke)> = None;
    let mut over: Vec<V2> = Vec::new();
    for (from, to, s) in parts {
        if let Some((end, now)) = run.as_mut() {
            let b = if to > *end { s.b } else { now.b };
            over.extend([now.b, s.a, s.b]);
            let straight = (b - now.a)
                .normalized()
                .is_some_and(|u| over.iter().all(|p| off(*p, now.a, u) <= TOL));
            if from - *end <= T_SEP && straight {
                now.b = b;
                *end = end.max(to);
                continue;
            }
            out.push(Stroke::new(now.a, now.b, now.pen, now.src));
        }
        over.clear();
        run = Some((to, s));
    }
    if let Some((_, now)) = run {
        out.push(Stroke::new(now.a, now.b, now.pen, now.src));
    }
}

/// The stretch of `s` that `t` lies along, as distances from its start. Beside one another they are within `TOL` all the way:
/// a line that crosses this one, however flat, or leaves it from a common end, is near it for a moment and is not on it.
fn shared(s: &Stroke, t: &Stroke) -> Option<(f64, f64)> {
    let length = s.length();
    let u = (s.b - s.a).normalized()?;
    let place = |p: V2| (u.dot(p - s.a), u.cross(p - s.a));
    let (mut lo, mut hi) = (place(t.a), place(t.b));
    if lo.0 > hi.0 {
        std::mem::swap(&mut lo, &mut hi);
    }
    let (from, to) = (lo.0.max(0.0), hi.0.min(length));
    if to - from <= T_SEP.min(length / 2.0) {
        return None;
    }
    let beside = |at: f64| lo.1 + (hi.1 - lo.1) * ((at - lo.0) / (hi.0 - lo.0));
    (beside(from).abs() <= TOL && beside(to).abs() <= TOL).then_some((from, to))
}

/// The strokes of a drawing, each line drawn once: with the heaviest pen that anything draws it with, and of those for the
/// source with the least id. `fixed` is drawn as it is and only hides what it covers.
pub(crate) fn merged(strokes: Vec<Stroke>, fixed: &[Stroke]) -> Vec<Stroke> {
    let mut strokes = joined(strokes);
    strokes.sort_by(Stroke::order);
    let first = fixed.len();
    let all: Vec<Stroke> = fixed.iter().chain(&strokes).copied().collect();
    let index = Index::new(all.iter().map(|s| Rect2::from_points([s.a, s.b])));
    let mut out = Vec::with_capacity(strokes.len());
    for (i, s) in strokes.iter().enumerate() {
        let length = s.length();
        let r = Rect2::from_points([s.a, s.b]);
        let over = index.near(&r).into_iter().filter(|j| *j < first + i);
        let covered: Vec<(f64, f64)> = over
            .filter_map(|j| all.get(j))
            .filter(|t| rank(t.pen) <= rank(s.pen))
            .filter_map(|t| shared(s, t))
            .collect();
        for (from, to) in gaps(&union(covered), length) {
            if to - from > T_SEP {
                let at = |t: f64| along(s.a, s.b, length, t);
                out.push(Stroke::new(at(from), at(to), s.pen, s.src));
            }
        }
    }
    out
}

/// What of the strokes is inside the extent of a view, as primitives, in order: by weight, then by source, then from the
/// left.
pub(crate) fn drawn(strokes: Vec<Stroke>, extent: &Extent) -> Vec<Prim2> {
    let mut out: Vec<Stroke> = strokes
        .into_iter()
        .flat_map(|s| {
            let inside = extent.clip_line(&[s.a, s.b], false).into_iter();
            inside.filter_map(move |(pts, _)| {
                Some(Stroke::new(*pts.first()?, *pts.last()?, s.pen, s.src))
            })
        })
        .filter(|s| s.length() > T_SEP)
        .collect();
    out.sort_by(Stroke::order);
    out.into_iter()
        .map(|Stroke { a, b, pen, src }| Prim2::Line { a, b, pen, src })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::num::RES;
    use proptest::prelude::*;

    const A: InstId = InstId(1);
    const B: InstId = InstId(2);

    fn s(a: (f64, f64), b: (f64, f64), pen: Pen, src: InstId) -> Stroke {
        Stroke::new(V2::new(a.0, a.1), V2::new(b.0, b.1), pen, src)
    }

    #[test]
    fn a_stroke_runs_to_the_right_or_upward() {
        let expected = s((0.0, 0.0), (1.0, 0.5), Pen::Medium, A);
        assert_eq!(s((1.0, 0.5), (0.0, 0.0), Pen::Medium, A), expected);
        let up = s((2.0, 3.0), (2.0 + RES, 1.0), Pen::Medium, A);
        assert_eq!((up.a.y, up.b.y), (1.0, 3.0));
    }

    #[test]
    fn stretches_leave_gaps_but_not_joints() {
        let mut of = Stretches::default();
        // Two polygons that miss one another by 10 micrometres, where the line runs so flat to the joint that it takes
        // 2 mm to cross; and one far off.
        of.add(Some((1.0, 2.0)), (0.99, 2.01));
        of.add(Some((2.002, 3.0)), (1.992, 3.01));
        of.add(Some((3.5, 4.0)), (3.49, 4.0));
        assert_eq!(of.gaps(4.0), [(0.0, 1.0), (3.0, 3.5)]);
        // One that touches at a corner counts for the joint only.
        of.add(None, (3.0, 3.5));
        assert_eq!(of.gaps(4.0), [(0.0, 1.0)]);
        assert_eq!(Stretches::default().gaps(2.0), [(0.0, 2.0)]);
    }

    #[test]
    fn sets_of_stretches() {
        let a = [(0.0, 2.0), (3.0, 5.0)];
        let b = [(1.0, 3.5), (4.0, 4.5)];
        assert_eq!(common(&a, &b), [(1.0, 2.0), (3.0, 3.5), (4.0, 4.5)]);
        assert_eq!(without(&a, &b), [(0.0, 1.0), (3.5, 4.0), (4.5, 5.0)]);
        assert_eq!(without(&a, &[]), a);
        assert!(without(&a, &[(0.0, 9.0)]).is_empty());
        let short = T_SEP / 2.0;
        let of = vec![
            (short, 1.0),
            (1.0 + short, 2.0),
            (3.0, 3.0 + short),
            (4.0, 5.0 - short),
        ];
        assert_eq!(cleaned(of, 5.0), [(0.0, 2.0), (4.0, 5.0)]);
    }

    #[test]
    fn strokes_in_line_are_one() {
        let parts = vec![
            s((0.0, 0.0), (1.0, 0.0), Pen::Medium, A),
            s((2.0, 0.0), (1.0, 0.0), Pen::Medium, A),
            s((1.5, RES), (3.0, 0.0), Pen::Medium, A),
            // Not in line, not touching, not the same pen, not the same source.
            s((3.0, 0.0), (3.0, 1.0), Pen::Medium, A),
            s((3.1, 0.0), (4.0, 0.0), Pen::Medium, A),
            s((4.0, 0.0), (5.0, 0.0), Pen::Outline, A),
            s((5.0, 0.0), (6.0, 0.0), Pen::Outline, B),
        ];
        let mut got = joined(parts);
        got.sort_by(Stroke::order);
        assert_eq!(
            got,
            [
                s((4.0, 0.0), (5.0, 0.0), Pen::Outline, A),
                s((5.0, 0.0), (6.0, 0.0), Pen::Outline, B),
                s((0.0, 0.0), (3.0, 0.0), Pen::Medium, A),
                s((3.0, 0.0), (3.0, 1.0), Pen::Medium, A),
                s((3.1, 0.0), (4.0, 0.0), Pen::Medium, A),
            ]
        );
    }

    #[test]
    fn a_gentle_curve_of_strokes_is_not_one_line() {
        // An arc of 10 m radius over 1 m in steps of 5 mm: it is 12.5 mm off its chord.
        let at = |i: i32| {
            let x = f64::from(i) * 0.005 - 0.5;
            (x, (100.0 - x * x).sqrt())
        };
        let parts: Vec<Stroke> = (0..200)
            .map(|i| s(at(i), at(i + 1), Pen::Outline, A))
            .collect();
        let got = joined(parts);
        assert!(got.len() > 5 && got.len() < 200, "{}", got.len());
        let whole: f64 = got.iter().map(Stroke::length).sum();
        // The length of the arc, 20 asin(0.05).
        assert!((whole - 20.0 * 0.05f64.asin()).abs() < 1e-4);
    }

    #[test]
    fn the_heavier_pen_wins_where_strokes_coincide() {
        let cut = [s((1.0, 0.0), (2.0, 0.0), Pen::Cut, B)];
        let got = merged(
            vec![
                s((0.0, 0.0), (4.0, 0.0), Pen::Medium, A),
                s((3.0, RES), (6.0, RES), Pen::Outline, B),
                s((0.0, 0.0), (6.0, 0.0), Pen::Above, A),
                s((1.0, 0.0), (2.0, 0.0), Pen::Outline, A),
                // A line across takes nothing from it, at any slant.
                s((0.5, -1.0), (0.5, 1.0), Pen::Outline, A),
                s((0.0, -0.4), (1.0, 0.6), Pen::Outline, A),
            ],
            &cut,
        );
        let flat: Vec<Stroke> = got
            .into_iter()
            .filter(|s| (s.a.y - s.b.y).abs() < 1e-3)
            .collect();
        assert_eq!(
            flat,
            [
                s((3.0, RES), (6.0, RES), Pen::Outline, B),
                s((0.0, 0.0), (1.0, 0.0), Pen::Medium, A),
                s((2.0, 0.0), (3.0, 0.0), Pen::Medium, A),
            ]
        );
    }

    #[test]
    fn a_lighter_line_that_is_fixed_hides_nothing_heavier() {
        let fixed = [s((0.0, 0.0), (2.0, 0.0), Pen::Fine, B)];
        let line = s((0.0, 0.0), (2.0, 0.0), Pen::Medium, A);
        assert_eq!(merged(vec![line], &fixed), [line]);
        let dashed = s((0.0, 0.0), (2.0, 0.0), Pen::Hidden, A);
        assert!(merged(vec![dashed], &fixed).is_empty());
    }

    proptest! {
        /// Stretches of one line, in any direction, from two sources and with two pens: what is drawn covers what was
        /// given, no point twice, and each point with the heavier of the pens on it.
        #[test]
        fn a_line_is_drawn_once(
            parts in prop::collection::vec((0u8..40, 1u8..12, any::<bool>(), any::<bool>()), 1..12),
            angle in 0.0..std::f64::consts::TAU,
        ) {
            let u = V2::new(angle.cos(), angle.sin());
            let at = |k: u8| u * (f64::from(k) * 0.1) + V2::new(3.0, -2.0);
            let strokes: Vec<Stroke> = parts.iter().map(|&(from, n, heavy, own)| {
                let pen = if heavy { Pen::Outline } else { Pen::Medium };
                Stroke::new(at(from), at(from + n), pen, if own { A } else { B })
            }).collect();
            let got = merged(strokes, &[]);
            for k in 0..52u8 {
                let mid = (at(k) + at(k + 1)) / 2.0;
                let given = parts.iter().filter(|p| p.0 <= k && k < p.0 + p.1);
                let heaviest = given.map(|p| if p.2 { 1 } else { 2 }).min();
                let drawn: Vec<u8> = got.iter().filter(|s| {
                    let (a, b) = (u.dot(s.a - mid), u.dot(s.b - mid));
                    a.min(b) < 0.0 && a.max(b) > 0.0
                }).map(|s| rank(s.pen)).collect();
                prop_assert_eq!(drawn, heaviest.into_iter().collect::<Vec<u8>>());
            }
        }
    }
}
