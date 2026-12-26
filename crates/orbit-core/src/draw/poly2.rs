//! Work package: Drawings. Outlines in the view plane: loops of `f64` points, outer ones counter-clockwise and holes
//! clockwise, as `Skin::cut` gives them. What a drawing does to them is little: it leaves out the vertices that are no
//! corners, finds which hole is in which outline, and clips to the extent of the view.

use crate::kernel::poly::pairs;
use crate::kernel::{PathError, Region2};
use crate::num::{from_lattice, Rect2, T_IN, T_ON, V2};
use crate::value::Path2;

/// The area of a ring, positive when it runs counter-clockwise.
pub(crate) fn area(ring: &[V2]) -> f64 {
    let Some(&o) = ring.first() else { return 0.0 };
    pairs(ring).map(|(a, b)| (a - o).cross(b - o)).sum::<f64>() / 2.0
}

fn off_segment(p: V2, a: V2, b: V2) -> f64 {
    let along = b - a;
    let l = along.dot(along);
    let t = if l > 0.0 {
        ((p - a).dot(along) / l).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p - a - along * t).length()
}

/// The corners of a line or a closed ring: a vertex goes when the line that is left passes within `T_IN` of it, the
/// in-plane tolerance of 5.2. A cut through a wall of many cells has a vertex wherever two of them meet; the corners are
/// the same however the wall is divided. A ring that is no wider than that has none, and comes back empty.
///
/// A ring starts at its first corner from the left, the lower one first.
pub(crate) fn corners(pts: &[V2], closed: bool) -> Vec<V2> {
    let mut ring: Vec<V2> = Vec::with_capacity(pts.len());
    for &p in pts {
        if ring.last().is_none_or(|q| (p - *q).length() > T_ON) {
            ring.push(p);
        }
    }
    if !closed {
        return straightened(&ring);
    }
    while let [first, .., last] = ring.as_slice() {
        if (*first - *last).length() > T_ON {
            break;
        }
        ring.pop();
    }
    // The vertex farthest from any point is a corner, however many others lie on the edges beside it.
    let Some(&from) = ring.first() else {
        return ring;
    };
    let far = |p: &V2| (*p - from).length();
    let start = (0..ring.len())
        .zip(&ring)
        .max_by(|(_, p), (_, q)| far(p).total_cmp(&far(q)))
        .map_or(0, |(i, _)| i);
    ring.rotate_left(start);
    ring.extend(ring.first().copied());
    let mut ring = straightened(&ring);
    ring.pop();
    if ring.len() < 3 {
        return Vec::new();
    }
    let first = (0..ring.len())
        .zip(&ring)
        .min_by(|(_, p), (_, q)| p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y)))
        .map_or(0, |(i, _)| i);
    ring.rotate_left(first);
    ring
}

/// An open line without the vertices within `T_IN` of what is left.
fn straightened(line: &[V2]) -> Vec<V2> {
    let mut out: Vec<V2> = Vec::with_capacity(line.len());
    // What was dropped since the last vertex kept: along a gentle curve every vertex is near the line between its
    // neighbours, but the curve is no line.
    let mut dropped: Vec<V2> = Vec::new();
    for (i, &p) in line.iter().enumerate() {
        let (Some(&last), Some(&next)) = (out.last(), line.get(i + 1)) else {
            out.push(p);
            dropped.clear();
            continue;
        };
        dropped.push(p);
        if dropped.iter().any(|q| off_segment(*q, last, next) > T_IN) {
            out.push(p);
            dropped.clear();
        }
    }
    out
}

/// Whether a point is inside a ring or within `reach` of it.
pub(crate) fn holds(ring: &[V2], p: V2, reach: f64) -> bool {
    let mut inside = false;
    for (a, b) in pairs(ring) {
        if off_segment(p, a, b) <= reach {
            return true;
        }
        if (a.y > p.y) != (b.y > p.y) && ((b - a).cross(p - a) > 0.0) == (b.y > a.y) {
            inside = !inside;
        }
    }
    inside
}

/// An outline with the holes in it.
#[derive(Clone, Debug, PartialEq, Default)]
pub(crate) struct Area {
    pub outer: Vec<V2>,
    pub holes: Vec<Vec<V2>>,
}

/// Loops as outlines with their holes: a hole belongs to the smallest outline around it. A clockwise loop in no outline
/// bounds nothing and is left out.
pub(crate) fn nested(loops: Vec<Vec<V2>>) -> Vec<Area> {
    let (outer, inner): (Vec<_>, Vec<_>) = loops.into_iter().partition(|r| area(r) > 0.0);
    let mut out: Vec<(f64, Area)> = outer
        .into_iter()
        .map(|outer| {
            let holes = Vec::new();
            (area(&outer), Area { outer, holes })
        })
        .collect();
    for hole in inner {
        let size = -area(&hole);
        let home = out
            .iter_mut()
            .filter(|(a, o)| *a > size && hole.iter().all(|p| holds(&o.outer, *p, T_IN)))
            .min_by(|(a, _), (b, _)| a.total_cmp(b));
        if let Some((_, o)) = home {
            o.holes.push(hole);
        }
    }
    out.into_iter().map(|(_, a)| a).collect()
}

/// Where the edge from `a` to `b` crosses a line, given how far each end is beyond it.
fn crossing(a: V2, b: V2, da: f64, db: f64) -> V2 {
    a + (b - a) * (da / (da - db))
}

/// The part of a region where `n·p <= d`, as loops again. The boundary is cut where it crosses the line and closed along
/// it, so a region cut in two gives two loops, and a hole that the line runs through becomes a bay.
pub(crate) fn clip_loops(loops: Vec<Vec<V2>>, n: V2, d: f64) -> Vec<Vec<V2>> {
    let beyond = |p: V2| n.dot(p) - d;
    let mut out = Vec::new();
    // Runs of the boundary inside, each from where it comes in to where it goes out.
    let mut runs: Vec<Vec<V2>> = Vec::new();
    for ring in loops {
        if ring.iter().all(|p| beyond(*p) <= T_IN) {
            out.push(ring);
            continue;
        }
        let Some(start) = ring.iter().position(|p| beyond(*p) > 0.0) else {
            continue;
        };
        let mut run: Vec<V2> = Vec::new();
        for (a, b) in pairs(&ring).skip(start).chain(pairs(&ring).take(start)) {
            let (da, db) = (beyond(a), beyond(b));
            match (da > 0.0, db > 0.0) {
                (true, false) => run = vec![crossing(a, b, da, db), b],
                (false, false) => run.push(b),
                (false, true) => {
                    run.push(crossing(a, b, da, db));
                    runs.push(std::mem::take(&mut run));
                }
                (true, true) => {}
            }
        }
    }

    // Along the line, with the inside on the left, the region lies between where its boundary goes out and where it next
    // comes in.
    let along = n.perp();
    let mut ends: Vec<(f64, bool, usize)> = Vec::new();
    for (i, run) in runs.iter().enumerate() {
        if let (Some(first), Some(last)) = (run.first(), run.last()) {
            ends.push((along.dot(*last), false, i));
            ends.push((along.dot(*first), true, i));
        }
    }
    ends.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut next: Vec<Option<usize>> = vec![None; runs.len()];
    let (mut gone, mut come): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
    for (_, comes_in, i) in ends {
        let (from, to) = if comes_in {
            (gone.pop(), Some(i))
        } else {
            // Two ends at one place may stand in the wrong order: then the other one is already here.
            (Some(i), come.pop())
        };
        match (from, to) {
            (Some(from), Some(to)) => {
                if let Some(slot) = next.get_mut(from) {
                    *slot = Some(to);
                }
            }
            (Some(from), None) => gone.push(from),
            (None, Some(to)) => come.push(to),
            (None, None) => {}
        }
    }
    let mut taken = vec![false; runs.len()];
    for first in 0..runs.len() {
        let mut ring = Vec::new();
        let mut here = Some(first);
        while let Some(i) = here {
            match taken.get_mut(i) {
                Some(slot) if !*slot => *slot = true,
                _ => break,
            }
            ring.extend(runs.get(i).into_iter().flatten().copied());
            here = next.get(i).copied().flatten();
        }
        out.push(ring);
    }
    out.retain(|r| r.len() > 2);
    out
}

/// The frame of a view, outside which nothing is drawn (13.2): a closed path in view coordinates, and the convex polygons
/// it divides into. A view of nothing has an empty one, and nothing is inside it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Extent {
    pub path: Vec<V2>,
    pub(crate) convex: Vec<Vec<V2>>,
}

impl Extent {
    pub fn rect(r: &Rect2) -> Extent {
        if r.is_empty() {
            return Extent::default();
        }
        let path = vec![
            r.min,
            V2::new(r.max.x, r.min.y),
            r.max,
            V2::new(r.min.x, r.max.y),
        ];
        Extent {
            convex: vec![path.clone()],
            path,
        }
    }

    /// A closed path in view coordinates.
    pub(crate) fn of_path(path: &Path2) -> Result<Extent, PathError> {
        let path = path.normalise()?;
        let region = Region2::from_path(&path)?;
        let point = |[x, y]: &[i64; 2]| V2::new(from_lattice(*x), from_lattice(*y));
        let rings = region.pieces.iter();
        Ok(Extent {
            convex: rings.map(|r| r.iter().map(point).collect()).collect(),
            path: path.pts,
        })
    }

    /// Whether a point is inside or on the frame.
    pub(crate) fn holds(&self, p: V2) -> bool {
        self.convex
            .iter()
            .any(|ring| Extent::sides(ring).all(|(n, d)| n.dot(p) - d <= T_IN))
    }

    /// The sides of each convex polygon as (outward normal, offset).
    fn sides(ring: &[V2]) -> impl Iterator<Item = (V2, f64)> + '_ {
        pairs(ring).filter_map(|(a, b)| {
            let n = -(b - a).normalized()?.perp();
            Some((n, n.dot(a)))
        })
    }

    /// The part of a region inside: areas, with their corners. Where the extent is not convex, a region that crosses one of
    /// the lines it is divided along is in two parts there, which a hatch runs across unseen.
    pub(crate) fn clip(&self, region: &Area) -> Vec<Area> {
        let whole = || {
            let mut loops = vec![region.outer.clone()];
            loops.extend(region.holes.iter().cloned());
            loops
        };
        self.convex
            .iter()
            .flat_map(|ring| {
                let loops =
                    Extent::sides(ring).fold(whole(), |loops, (n, d)| clip_loops(loops, n, d));
                let loops = loops.iter().map(|r| corners(r, true));
                nested(loops.filter(|r| !r.is_empty()).collect())
            })
            .collect()
    }

    /// The parts of a line inside, each with whether it is the whole closed line.
    pub(crate) fn clip_line(&self, pts: &[V2], closed: bool) -> Vec<(Vec<V2>, bool)> {
        let steps: Vec<(V2, V2)> = pairs(pts)
            .take(if closed {
                pts.len()
            } else {
                pts.len().saturating_sub(1)
            })
            .collect();
        let mut out: Vec<Vec<V2>> = Vec::new();
        let mut clean = true;
        for (a, b) in steps {
            let length = (b - a).length();
            let mut inside: Vec<(f64, f64)> = self
                .convex
                .iter()
                .filter_map(|ring| {
                    let (mut from, mut to) = (0.0f64, length);
                    for (n, d) in Extent::sides(ring) {
                        let (da, db) = (n.dot(a) - d, n.dot(b) - d);
                        if da > T_IN && db > T_IN {
                            return None;
                        }
                        // An edge along the frame, or that ends on it, is inside.
                        if da > T_IN {
                            from = from.max(length * da / (da - db));
                        } else if db > T_IN {
                            to = to.min(length * da / (da - db));
                        }
                    }
                    (to > from).then_some((from, to))
                })
                .collect();
            inside.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.total_cmp(&q.1)));
            let mut runs: Vec<(f64, f64)> = Vec::new();
            for (from, to) in inside {
                match runs.last_mut() {
                    Some(last) if from <= last.1 + T_IN => last.1 = last.1.max(to),
                    _ => runs.push((from, to)),
                }
            }
            clean &= runs == [(0.0, length)];
            let at = |t: f64| {
                if t <= 0.0 {
                    a
                } else if t >= length {
                    b
                } else {
                    a + (b - a) * (t / length)
                }
            };
            for (from, to) in runs {
                match out.last_mut() {
                    Some(line) if from <= 0.0 && line.last() == Some(&a) => line.push(at(to)),
                    _ => out.push(vec![at(from), at(to)]),
                }
            }
        }
        if closed && clean {
            return vec![(pts.to_vec(), true)];
        }
        // A closed line may be cut anywhere but where it happens to start.
        if closed && out.len() > 1 {
            let start = out.first().and_then(|l| l.first()).copied();
            if out.last().and_then(|l| l.last()).copied() == start {
                if let Some(mut last) = out.pop() {
                    if let Some(first) = out.first_mut() {
                        last.extend(first.iter().skip(1).copied());
                        *first = last;
                    }
                }
            }
        }
        out.into_iter()
            .map(|l| corners(&l, false))
            .filter(|l| l.len() > 1)
            .map(|l| (l, false))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::num::RES;
    use proptest::prelude::*;

    fn v(x: f64, y: f64) -> V2 {
        V2::new(x, y)
    }

    fn ring(pts: &[(f64, f64)]) -> Vec<V2> {
        pts.iter().map(|&(x, y)| v(x, y)).collect()
    }

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<V2> {
        ring(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)])
    }

    fn reversed(mut r: Vec<V2>) -> Vec<V2> {
        r.reverse();
        r
    }

    fn total(loops: &[Vec<V2>]) -> f64 {
        loops.iter().map(|r| area(r)).sum()
    }

    #[test]
    fn a_ring_is_left_with_its_corners_wherever_it_starts() {
        // A 4 x 1 rectangle with a vertex in the middle of a side, one 20 steps off another side, and one twice.
        let r = ring(&[
            (2.0, 0.0),
            (4.0, 0.0),
            (4.0, 0.0),
            (4.0, 1.0),
            (3.0, 1.0 + 20.0 * RES),
            (0.0, 1.0),
            (0.0, 0.0),
        ]);
        for k in 0..r.len() {
            let mut turned = r.clone();
            turned.rotate_left(k);
            assert_eq!(corners(&turned, true), rect(0.0, 0.0, 4.0, 1.0), "from {k}");
        }
        // 40 steps off is a corner.
        let r = ring(&[
            (0.0, 0.0),
            (4.0, 0.0),
            (4.0, 1.0),
            (3.0, 1.0 + 40.0 * RES),
            (0.0, 1.0),
        ]);
        assert_eq!(corners(&r, true), r);
        // An open line keeps its ends.
        let l = ring(&[(0.0, 0.0), (1.0, 0.0), (2.0, 0.0), (2.0, 1.0)]);
        assert_eq!(
            corners(&l, false),
            ring(&[(0.0, 0.0), (2.0, 0.0), (2.0, 1.0)])
        );
    }

    #[test]
    fn a_strip_without_a_width_has_no_corners() {
        assert_eq!(corners(&rect(0.0, 0.0, 5.0, 20.0 * RES), true), Vec::new());
        assert_eq!(corners(&[], true), Vec::new());
        assert_eq!(corners(&ring(&[(1.0, 1.0)]), true), Vec::new());
        assert_eq!(corners(&rect(0.0, 0.0, 5.0, 40.0 * RES), true).len(), 4);
    }

    #[test]
    fn a_gentle_curve_is_not_a_line() {
        // An arc of 10 m radius over 1 m, in steps of 5 mm: each vertex is 0.3 micrometres off the line between its
        // neighbours, and the middle one 12.5 mm off the line between the ends.
        let pts: Vec<V2> = (0..=200)
            .map(|i| f64::from(i) * 0.005 - 0.5)
            .map(|x| v(x, (100.0 - x * x).sqrt()))
            .collect();
        let line = corners(&pts, false);
        assert!(line.len() > 10 && line.len() < pts.len(), "{}", line.len());
        for p in &pts {
            let off = line.windows(2).map(|w| off_segment(*p, w[0], w[1]));
            assert!(off.fold(f64::INFINITY, f64::min) <= T_IN);
        }
    }

    #[test]
    fn a_hole_belongs_to_the_smallest_outline_round_it() {
        // An island in the courtyard of a block, with a well in it.
        let loops = vec![
            rect(4.0, 4.0, 6.0, 6.0),
            reversed(rect(4.5, 4.5, 5.0, 5.0)),
            rect(0.0, 0.0, 10.0, 10.0),
            reversed(rect(2.0, 2.0, 8.0, 8.0)),
            // In nothing.
            reversed(rect(20.0, 0.0, 21.0, 1.0)),
        ];
        let areas = nested(loops.clone());
        assert_eq!(areas.len(), 2);
        assert_eq!(
            (&areas[0].outer, &areas[0].holes),
            (&loops[0], &vec![loops[1].clone()])
        );
        assert_eq!(
            (&areas[1].outer, &areas[1].holes),
            (&loops[2], &vec![loops[3].clone()])
        );
    }

    #[test]
    fn a_line_through_a_hole_makes_it_a_bay() {
        let frame = vec![
            rect(0.0, 0.0, 10.0, 10.0),
            reversed(rect(3.0, 3.0, 7.0, 7.0)),
        ];
        let half = clip_loops(frame.clone(), v(1.0, 0.0), 5.0);
        // One C-shaped loop with the bay in its side.
        assert_eq!((half.len(), total(&half)), (1, 50.0 - 8.0));
        assert_eq!(corners(&half[0], true).len(), 8);
        // Clear of the hole, along its side, and clear of everything.
        assert_eq!(clip_loops(frame.clone(), v(1.0, 0.0), 8.0).len(), 2);
        assert_eq!(total(&clip_loops(frame.clone(), v(1.0, 0.0), 3.0)), 30.0);
        assert_eq!(clip_loops(frame.clone(), v(1.0, 0.0), 10.0), frame);
        assert!(clip_loops(frame, v(1.0, 0.0), -1.0).is_empty());
    }

    #[test]
    fn a_region_cut_in_two_is_two_loops() {
        // A U, cut above its base.
        let u = ring(&[
            (0.0, 0.0),
            (3.0, 0.0),
            (3.0, 3.0),
            (2.0, 3.0),
            (2.0, 1.0),
            (1.0, 1.0),
            (1.0, 3.0),
            (0.0, 3.0),
        ]);
        let arms = clip_loops(vec![u.clone()], v(0.0, -1.0), -2.0);
        assert_eq!((arms.len(), total(&arms)), (2, 2.0));
        assert!(arms.iter().all(|r| area(r) == 1.0));
        // Exactly along the base's top the arms come apart too.
        let arms = clip_loops(vec![u], v(0.0, -1.0), -1.0);
        assert_eq!(total(&arms), 4.0);
    }

    #[test]
    fn a_line_is_cut_where_it_leaves_the_extent() {
        let e = Extent::rect(&Rect2 {
            min: v(0.0, 0.0),
            max: v(4.0, 4.0),
        });
        let inside = rect(1.0, 1.0, 2.0, 2.0);
        assert_eq!(e.clip_line(&inside, true), vec![(inside, true)]);
        // On the frame itself is inside.
        let edge = rect(0.0, 0.0, 4.0, 4.0);
        assert_eq!(e.clip_line(&edge, true), vec![(edge, true)]);
        // A square over the right side is a line of three sides, though it starts in the middle of it.
        let over = ring(&[(3.0, 3.0), (3.0, 1.0), (6.0, 1.0), (6.0, 3.0)]);
        let cut = e.clip_line(&over, true);
        assert_eq!(
            cut,
            vec![(
                ring(&[(4.0, 3.0), (3.0, 3.0), (3.0, 1.0), (4.0, 1.0)]),
                false
            )]
        );
        // Right across, and past.
        let across = ring(&[(-1.0, 2.0), (5.0, 2.0)]);
        assert_eq!(
            e.clip_line(&across, false),
            vec![(ring(&[(0.0, 2.0), (4.0, 2.0)]), false)]
        );
        assert!(e
            .clip_line(&ring(&[(5.0, 0.0), (5.0, 9.0)]), false)
            .is_empty());
        assert!(Extent::default().clip_line(&across, false).is_empty());
        let nothing = Extent::rect(&Rect2::EMPTY);
        assert_eq!(nothing, Extent::default());
    }

    proptest! {
        /// The two sides of a line hold the whole of a region between them. The region is a star round a point, with a
        /// smaller star as its hole.
        #[test]
        fn the_two_sides_of_a_line_make_up_the_region(
            radii in prop::collection::vec(1.0..5.0f64, 5..14),
            angle in 0.0..std::f64::consts::TAU,
            d in -5.0..5.0f64,
        ) {
            let star = |k: f64| -> Vec<V2> {
                let step = std::f64::consts::TAU / radii.len() as f64;
                radii.iter().enumerate().map(|(i, r)| {
                    let (s, c) = (step * i as f64).sin_cos();
                    v(c, s) * (r * k)
                }).collect()
            };
            let region = vec![star(1.0), reversed(star(0.4))];
            let n = v(angle.cos(), angle.sin());
            let (below, above) = (clip_loops(region.clone(), n, d), clip_loops(region.clone(), -n, -d));
            prop_assert!((total(&below) + total(&above) - total(&region)).abs() < 1e-3);
            for (side, sign) in [(&below, 1.0), (&above, -1.0)] {
                prop_assert!(side.iter().flatten().all(|p| sign * (n.dot(*p) - d) <= T_IN));
            }
        }
    }
}
