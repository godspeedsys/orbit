//! Work package: foundation. Boundaries as chains of directed edges between numbered vertices, which is how the skin (5.4)
//! and the outline of a plane region (5.3) are closed by construction. An edge is split at the vertices that lie on it,
//! and how depends on its two ends alone, so an edge and its reverse always split alike; edges that are walked both ways
//! cancel; and what is left, whose vertices are entered as often as they are left, falls into loops.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use crate::kernel::path::off_segment;
use crate::kernel::poly::pairs;
use crate::kernel::tol::{T_LIE, T_ON, T_VTX};
use crate::num::{Aabb, P3i, V2, V3};

/// The vertices on each edge that was asked about.
type OnEdges = BTreeMap<(u32, u32), Rc<[u32]>>;

/// Numbered vertices that can be asked which of them lie on an edge.
pub(crate) struct Points {
    at: Vec<P3i>,
    /// the first `placed` vertices, arranged so that every subtree is a slice with its root in the middle
    tree: Vec<Leaf>,
    placed: usize,
    /// the vertices on an edge between two of them, by its ends, the smaller first; in order from the smaller
    on: RefCell<OnEdges>,
    /// vertices put on an edge by `force`
    forced: BTreeSet<(u32, u32, u32)>,
}

#[derive(Clone, Copy)]
struct Leaf {
    at: V3,
    id: u32,
    /// the box of the subtree whose root this is
    all: Aabb,
}

/// An edge no longer than this is not split. The parts of a longer one, whose ends are `T_ON` or more apart along it and
/// at most `T_LIE` to either side, are all shorter than the whole, so splitting the parts in turn comes to an end.
const SHORT: f64 = 4.0 * T_LIE;

/// The same for vertices that are up to `T_VTX` to either side.
const SHORT_FORCED: f64 = 6.0 * T_VTX;

/// The most vertices looked through one by one before the tree is made anew.
const LOOSE: usize = 32;

fn along(v: V3, axis: usize) -> f64 {
    match axis {
        0 => v.x,
        1 => v.y,
        _ => v.z,
    }
}

/// Arranges a slice as a tree: split at the middle along its longest side, and so on down.
fn plant(part: &mut [Leaf]) -> Aabb {
    let all = Aabb::from_points(part.iter().map(|l| l.at));
    let size = all.size();
    let axis = (0..3)
        .max_by(|i, j| along(size, *i).total_cmp(&along(size, *j)))
        .unwrap_or(0);
    part.sort_unstable_by(|a, b| {
        along(a.at, axis)
            .total_cmp(&along(b.at, axis))
            .then(a.id.cmp(&b.id))
    });
    let mid = part.len() / 2;
    if let Some(root) = part.get_mut(mid) {
        root.all = all;
        let (before, after) = part.split_at_mut(mid);
        plant(before);
        if let Some((_, after)) = after.split_first_mut() {
            plant(after);
        }
    }
    all
}

/// Whether the segment from `p` along `d` passes through a box.
fn passes(p: V3, d: V3, b: &Aabb) -> bool {
    let (mut from, mut to) = (0.0f64, 1.0f64);
    for axis in 0..3 {
        let (o, v) = (along(p, axis), along(d, axis));
        let (lo, hi) = (along(b.min, axis), along(b.max, axis));
        if v == 0.0 {
            if o < lo || o > hi {
                return false;
            }
        } else {
            let (s, t) = ((lo - o) / v, (hi - o) / v);
            from = from.max(s.min(t));
            to = to.min(s.max(t));
        }
    }
    from <= to
}

impl Points {
    pub fn new(at: Vec<P3i>) -> Points {
        let mut points = Points {
            at,
            tree: Vec::new(),
            placed: 0,
            on: RefCell::default(),
            forced: BTreeSet::new(),
        };
        points.replant();
        points
    }

    fn replant(&mut self) {
        self.tree = self
            .at
            .iter()
            .zip(0u32..)
            .map(|(p, id)| Leaf {
                at: p.to_v3(),
                id,
                all: Aabb::EMPTY,
            })
            .collect();
        self.placed = self.tree.len();
        plant(&mut self.tree);
    }

    /// Every vertex within `radius` of the segment from `p` along `d`, and some a little further, in no order.
    fn about(&self, p: V3, d: V3, radius: f64) -> Vec<(u32, V3)> {
        let mut out: Vec<(u32, V3)> = (0u32..)
            .zip(&self.at)
            .skip(self.placed)
            .map(|(i, v)| (i, v.to_v3()))
            .collect();
        let mut open: Vec<&[Leaf]> = vec![&self.tree];
        while let Some(part) = open.pop() {
            let (before, rest) = part.split_at(part.len() / 2);
            let Some((root, after)) = rest.split_first() else {
                continue;
            };
            if passes(p, d, &root.all.grown(radius)) {
                out.push((root.id, root.at));
                open.extend([before, after]);
            }
        }
        out
    }

    pub fn at(&self, i: u32) -> P3i {
        self.at.get(i as usize).copied().unwrap_or_default()
    }

    pub fn into_verts(self) -> Vec<P3i> {
        self.at
    }

    /// The vertex nearest to `p` within `radius`, or a new one there. Edges that were asked about before a new vertex came
    /// must be asked about again, so this forgets them.
    pub fn near_or_new(&mut self, p: P3i, radius: f64) -> u32 {
        let v = p.to_v3();
        let found = self
            .about(v, V3::ZERO, radius)
            .into_iter()
            .map(|(i, w)| ((w - v).length(), i))
            .filter(|(gap, _)| *gap <= radius)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        if let Some((_, i)) = found {
            return i;
        }
        let i = self.at.len() as u32;
        self.at.push(p);
        if self.at.len() > self.placed + LOOSE {
            self.replant();
        }
        self.on.get_mut().clear();
        i
    }

    /// Puts vertices on edges they are close to, though not as close as the test asks: where rings in one plane cross by a
    /// few lattice steps, every ring that has the edge must turn at the vertex for them to run along one another. Whether
    /// any is new.
    pub fn force(&mut self, rings: &[Vec<u32>], at: impl Fn(u32) -> V2) -> bool {
        let before = self.forced.len();
        for (a, b) in rings.iter().flat_map(|r| pairs(r)) {
            let (p, q) = (at(a.min(b)), at(a.max(b)));
            let length = (q - p).length();
            if length <= SHORT_FORCED {
                continue;
            }
            for &v in rings.iter().flatten().filter(|v| **v != a && **v != b) {
                let d = at(v) - p;
                let t = d.dot(q - p) / length;
                let inside = t > T_ON && t < length - T_ON;
                if inside && (d - (q - p) * (t / length)).length() <= T_VTX {
                    self.forced.insert((a.min(b), a.max(b), v));
                }
            }
        }
        self.on.get_mut().clear();
        self.forced.len() > before
    }

    /// The vertices on the edge between two others, in order from `a`; `a < b`. This is the test of 5.2, "within `T_IN` of
    /// the segment's line, measured in 3D, and more than `T_IN` inside both ends along it", but with `T_LIE` and `T_ON`
    /// for the two distances: a body may have a true step of a few lattice steps, beside which `T_IN` is wide.
    fn on_edge(&self, a: u32, b: u32) -> Rc<[u32]> {
        if let Some(found) = self.on.borrow().get(&(a, b)) {
            return found.clone();
        }
        let (p, q) = (self.at(a).to_v3(), self.at(b).to_v3());
        let length = (q - p).length();
        let mut on: Vec<(f64, u32)> = Vec::new();
        if let Some(along) = (q - p).normalized().filter(|_| length > SHORT) {
            for (i, v) in self.about(p, q - p, T_LIE) {
                let v = v - p;
                let t = along.dot(v);
                let inside = t > T_ON && t < length - T_ON;
                if inside && (v - along * t).length() <= T_LIE {
                    on.push((t, i));
                }
            }
        }
        if length > SHORT_FORCED {
            let along = (q - p) / length;
            let forced = self.forced.range((a, b, 0)..=(a, b, u32::MAX));
            on.extend(forced.map(|(_, _, i)| (along.dot(self.at(*i).to_v3() - p), *i)));
        }
        on.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        // Of two side by side the edge takes one; if the other is on a part of it, it splits that.
        let mut last = f64::NEG_INFINITY;
        on.retain(|(t, _)| {
            let apart = *t > last + T_ON;
            if apart {
                last = *t;
            }
            apart
        });
        let on: Rc<[u32]> = on.into_iter().map(|(_, i)| i).collect();
        self.on.borrow_mut().insert((a, b), on.clone());
        on
    }

    /// Appends the vertices of the edge from `a` to `b`, split at every vertex on it, without `b` itself. The parts are
    /// split in turn, since a part runs through a vertex a little off the whole edge's line.
    fn walk(&self, a: u32, b: u32, out: &mut Vec<u32>) {
        let on = self.on_edge(a.min(b), a.max(b));
        if on.is_empty() {
            out.push(a);
            return;
        }
        let mut from = a;
        let mut step = |to: u32| {
            self.walk(from, to, out);
            from = to;
        };
        if a < b {
            on.iter().copied().for_each(&mut step);
        } else {
            on.iter().rev().copied().for_each(&mut step);
        }
        step(b);
    }

    /// A ring with each edge split at the vertices on it.
    pub fn conform(&self, ring: &[u32]) -> Vec<u32> {
        let mut out = Vec::with_capacity(ring.len());
        for (a, b) in pairs(ring).filter(|(a, b)| a != b) {
            self.walk(a, b, &mut out);
        }
        out
    }
}

/// Directed edges with their number; an edge and its reverse cancel.
#[derive(Default)]
pub(crate) struct Chain {
    /// how often the edge from the smaller to the larger vertex is walked, less how often the other way
    net: BTreeMap<(u32, u32), i32>,
}

impl Chain {
    /// Adds the edges of a ring, `times` over; a negative number adds the ring the other way round.
    pub fn add(&mut self, ring: &[u32], times: i32) {
        for (a, b) in pairs(ring) {
            self.add_edges(a, b, times);
        }
    }

    pub fn add_edge(&mut self, from: u32, to: u32) {
        self.add_edges(from, to, 1);
    }

    fn add_edges(&mut self, a: u32, b: u32, times: i32) {
        if a != b {
            *self.net.entry((a.min(b), a.max(b))).or_default() +=
                if a < b { times } else { -times };
        }
    }

    /// The closed loops that the edges left over fall into. Where several meet at a vertex, each turns so as to keep next to
    /// the region on its left, so regions that touch at a vertex have a loop each and no loop crosses another.
    pub fn loops(&self, at: impl Fn(u32) -> V2) -> Vec<Vec<u32>> {
        // For each vertex, where one can go from it and how often.
        let mut next: BTreeMap<u32, BTreeMap<u32, u32>> = BTreeMap::new();
        for (&(a, b), &n) in self.net.iter().filter(|(_, n)| **n != 0) {
            let (from, to) = if n > 0 { (a, b) } else { (b, a) };
            next.entry(from).or_default().insert(to, n.unsigned_abs());
        }
        let mut out = Vec::new();
        while let Some((&first, second)) = next
            .iter()
            .find_map(|(a, to)| Some((a, *to.keys().next()?)))
        {
            let mut ring = vec![first];
            let (mut before, mut here) = (first, second);
            loop {
                let back = at(before) - at(here);
                // The turn from the way back, clockwise, up to a whole one for going back itself.
                let turn = |to: u32| {
                    let d = at(to) - at(here);
                    let cw = libm::atan2(-back.cross(d), back.dot(d));
                    if cw > 0.0 {
                        cw
                    } else {
                        cw + std::f64::consts::TAU
                    }
                };
                let Some(to) = next.get(&here).and_then(|ways| {
                    ways.keys()
                        .copied()
                        .min_by(|a, b| turn(*a).total_cmp(&turn(*b)).then(a.cmp(b)))
                }) else {
                    // Only a chain that is not closed runs out of ways.
                    break;
                };
                take(&mut next, here, to);
                ring.push(here);
                if (here, to) == (first, second) {
                    // Back on the edge it began with.
                    ring.pop();
                    break;
                }
                (before, here) = (here, to);
            }
            if ring.len() > 1 {
                out.push(ring);
            } else {
                take(&mut next, first, second);
            }
        }
        out
    }
}

fn take(next: &mut BTreeMap<u32, BTreeMap<u32, u32>>, from: u32, to: u32) {
    if let Some(ways) = next.get_mut(&from) {
        match ways.get_mut(&to) {
            Some(n) if *n > 1 => *n -= 1,
            _ => {
                ways.remove(&to);
            }
        }
        if ways.is_empty() {
            next.remove(&from);
        }
    }
}

/// Cuts a loop that comes back to a vertex into loops that do not. A loop that comes within `T_LIE` of one is cut there
/// too, by an edge that both parts walk, one each way: where an edge took one of two vertices that lie side by side and its
/// neighbour took the other, the loop runs out along the one and back along the other.
pub(crate) fn unpinched(ring: Vec<u32>, at: impl Fn(u32) -> V2) -> Vec<Vec<u32>> {
    let gap = |v: u32, w: u32| (at(v) - at(w)).length();
    let mut out = Vec::new();
    let mut open: Vec<u32> = Vec::new();
    for v in ring {
        if let Some(i) = open.iter().position(|w| *w == v) {
            out.push(open.split_off(i));
        } else {
            let runs_out = |i: usize, w: u32| {
                gap(v, w) <= T_LIE && open.iter().skip(i + 1).any(|x| gap(*x, w) > SHORT)
            };
            let beside = open.iter().enumerate().find(|(i, w)| runs_out(*i, **w));
            if let Some(i) = beside.map(|(i, _)| i) {
                let mut part = open.split_off(i);
                open.extend(part.first());
                part.push(v);
                out.push(part);
            }
        }
        open.push(v);
    }
    out.push(open);
    out.retain(|r| r.len() > 2);
    out
}

/// Twice the signed area of a ring of plane points, measured from its first point.
pub(crate) fn twice_area(ring: &[V2]) -> f64 {
    let Some(&o) = ring.first() else { return 0.0 };
    pairs(ring).map(|(a, b)| (a - o).cross(b - o)).sum()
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

/// Loops sorted into outlines, each counter-clockwise with the clockwise loops that are its holes, and the clockwise loops
/// that are in none of them.
pub(crate) struct Nested {
    pub outlines: Vec<(Vec<u32>, Vec<Vec<u32>>)>,
    pub strays: Vec<Vec<u32>>,
}

pub(crate) fn nest(loops: Vec<Vec<u32>>, at: impl Fn(u32) -> V2) -> Nested {
    let flat = |r: &[u32]| r.iter().map(|v| at(*v)).collect::<Vec<V2>>();
    let mut outlines = Vec::new();
    let mut inner = Vec::new();
    for ring in loops {
        let points = flat(&ring);
        let area = twice_area(&points);
        if area > 0.0 {
            outlines.push((ring, Vec::new(), points, area));
        } else {
            inner.push((ring, points, area));
        }
    }
    let mut strays = Vec::new();
    for (ring, points, area) in inner {
        let home = outlines
            .iter_mut()
            .filter(|(_, _, outer, a)| *a > -area && points.iter().all(|p| holds(outer, *p, T_LIE)))
            .min_by(|a, b| a.3.total_cmp(&b.3));
        match home {
            Some((_, holes, _, _)) => holes.push(ring),
            None => strays.push(ring),
        }
    }
    Nested {
        outlines: outlines.into_iter().map(|(r, h, _, _)| (r, h)).collect(),
        strays,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Points of a plan at whole metres.
    fn plan(at: &[(i64, i64)]) -> Points {
        Points::new(at.iter().map(|(x, y)| P3i([x << 20, y << 20, 0])).collect())
    }

    fn flat(p: &Points) -> impl Fn(u32) -> V2 + '_ {
        |i| p.at(i).to_v3().xy()
    }

    #[test]
    fn an_edge_and_its_reverse_split_alike() {
        let mut at: Vec<P3i> = [[0, 0, 0], [1 << 20, 0, 0], [0, 1 << 20, 0]]
            .map(P3i)
            .to_vec();
        // On the first edge to within 5 steps, in no order; and off it by 6, and too near an end.
        at.extend(
            [
                [700_000, 5, 0],
                [300_000, -3, 4],
                [500_000, 6, 0],
                [3, 0, 0],
            ]
            .map(P3i),
        );
        let p = Points::new(at);
        assert_eq!(p.conform(&[0, 1, 2]), vec![0, 4, 3, 1, 2]);
        assert_eq!(p.conform(&[2, 1, 0]), vec![2, 1, 3, 4, 0]);
    }

    #[test]
    fn a_part_of_an_edge_is_split_at_what_lies_on_the_part() {
        // The second is on the first edge, 5 steps to one side; the third is 7 to that side, off the edge, but on the
        // part that runs to the second.
        let at = [[0, 0, 0], [900_000, 0, 0], [450_000, 5, 0], [440_000, 7, 0]].map(P3i);
        let p = Points::new(at.to_vec());
        assert_eq!(*p.on_edge(0, 1), [2]);
        assert_eq!(p.conform(&[0, 1]), vec![0, 3, 2, 1, 2, 3]);
    }

    #[test]
    fn a_vertex_beside_an_edge_is_put_on_it_by_force() {
        // 16 steps off the edge, and 40.
        let at = [
            [0, 0, 0],
            [900_000, 0, 0],
            [450_000, 16, 0],
            [300_000, 40, 0],
        ]
        .map(P3i);
        let mut p = Points::new(at.to_vec());
        assert_eq!(p.conform(&[0, 1]), vec![0, 1]);
        let flat = |i: u32| at[i as usize].to_v3().xy();
        assert!(p.force(&[vec![0, 1, 2], vec![3, 2, 1]], flat));
        assert_eq!(p.conform(&[0, 1]), vec![0, 2, 1, 2], "in both directions");
        assert!(!p.force(&[vec![0, 1, 2]], flat), "nothing new");
    }

    #[test]
    fn a_loop_is_cut_where_it_comes_back_along_itself() {
        // Out along the bottom, and back 4 steps above to beside the start.
        let far = 1 << 20;
        let at = [
            [0, 0, 0],
            [far, 0, 0],
            [far, 4, 0],
            [0, 4, 0],
            [0, far, 0],
            [-far, 0, 0],
        ]
        .map(P3i);
        let flat = |i: u32| at[i as usize].to_v3().xy();
        let parts = unpinched((0..6).collect(), flat);
        assert_eq!(parts.len(), 2, "{parts:?}");
        // The cut is walked both ways, so the parts sum to the loop.
        let mut c = Chain::default();
        c.add(&[0, 1, 2, 3, 4, 5], -1);
        parts.iter().for_each(|r| c.add(r, 1));
        assert!(c.loops(flat).is_empty());
    }

    #[test]
    fn a_new_vertex_is_one_only_where_there_is_none() {
        let mut p = plan(&[(0, 0), (2, 0)]);
        assert_eq!(p.conform(&[0, 1]).len(), 2);
        assert_eq!(p.near_or_new(P3i([5, -5, 5]), T_VTX), 0);
        assert_eq!(p.near_or_new(P3i([1 << 20, 0, 0]), T_VTX), 2);
        assert_eq!(
            p.conform(&[0, 1]),
            vec![0, 2, 1, 2],
            "the edge was asked about again"
        );
        assert_eq!(p.into_verts().len(), 3);
    }

    #[test]
    fn what_is_walked_both_ways_cancels() {
        // Two squares side by side.
        let p = plan(&[(0, 0), (1, 0), (2, 0), (0, 1), (1, 1), (2, 1)]);
        let mut c = Chain::default();
        c.add(&[0, 1, 4, 3], 1);
        c.add(&[1, 2, 5, 4], 1);
        assert_eq!(c.loops(flat(&p)), vec![vec![0, 1, 2, 5, 4, 3]]);
        c.add(&[0, 1, 2, 5, 4, 3], -1);
        assert!(c.loops(flat(&p)).is_empty());
    }

    #[test]
    fn loops_keep_to_their_own_region_where_they_touch() {
        // Two squares that meet at (1, 1).
        let p = plan(&[(0, 0), (1, 0), (1, 1), (0, 1), (2, 1), (2, 2), (1, 2)]);
        let mut c = Chain::default();
        c.add(&[0, 1, 2, 3], 1);
        c.add(&[2, 4, 5, 6], 1);
        let mut loops = c.loops(flat(&p));
        loops.sort();
        assert_eq!(loops, vec![vec![0, 1, 2, 3], vec![2, 4, 5, 6]]);
        // The same ring twice.
        c.add(&[0, 1, 2, 3], 1);
        assert_eq!(c.loops(flat(&p)).len(), 3);
    }

    #[test]
    fn holes_find_the_outline_they_are_in() {
        let p = plan(&[
            (0, 0),
            (9, 0),
            (9, 9),
            (0, 9), // an outline
            (1, 1),
            (1, 8),
            (8, 8),
            (8, 1), // its hole
            (2, 2),
            (5, 2),
            (5, 5),
            (2, 5), // an island in the hole
            (3, 3),
            (3, 4),
            (4, 4),
            (4, 3), // and the island's hole
            (20, 0),
            (20, 1),
            (21, 0), // and one in nothing
        ]);
        let rings: Vec<Vec<u32>> = [0..4, 4..8, 8..12, 12..16, 16..19u32]
            .map(Iterator::collect)
            .to_vec();
        let n = nest(rings.clone(), flat(&p));
        assert_eq!(
            n.outlines,
            vec![
                (rings[0].clone(), vec![rings[1].clone()]),
                (rings[2].clone(), vec![rings[3].clone()]),
            ]
        );
        assert_eq!(n.strays, vec![rings[4].clone()]);
        assert_eq!(
            unpinched(vec![0, 1, 2, 4, 5, 2, 3], flat(&p)),
            vec![vec![2, 4, 5], vec![0, 1, 2, 3]]
        );
    }
}
