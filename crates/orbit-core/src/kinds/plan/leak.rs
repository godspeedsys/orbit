//! Work package: Floors, plan, solids, site. Where a place leaks: the gap in the walls round a point that the outside
//! reaches (4.7 rule 5, 13.6).
//!
//! Every wall is a node, and the shortest way from each corner of a wall to another wall is a gap that could be closed.
//! Closing gaps from the narrowest up, the first that completes a chain round the point is the leak: with it the walls
//! would enclose the point, and without it nothing narrower does. A chain goes round the point when it crosses a ray from
//! it an odd number of times.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::strips::{area, common, holds, middle, nearest, sides};
use crate::num::{MIN_FEATURE, T_IN, V2};

/// The way the ray looks: a direction that no wall is likely to have.
const RAY: V2 = V2 {
    x: 0.540_302_305_868_139_8,
    y: 0.841_470_984_807_896_5,
};

/// A way between two walls, from the middle of the one to the middle of the other.
struct Link {
    ends: (usize, usize),
    way: [V2; 4],
    width: f64,
}

/// The walls and the ways between them, the closest first.
pub(super) struct Web {
    rings: Vec<Vec<V2>>,
    links: Vec<Link>,
}

impl Web {
    /// `rings` are convex; two points are a line. Gaps wider than `widest` are not looked at.
    pub fn new(rings: Vec<Vec<V2>>, widest: f64) -> Web {
        let mut links = Vec::new();
        for (i, a) in rings.iter().enumerate() {
            for (j, b) in rings.iter().enumerate().skip(i + 1) {
                let (ma, mb) = (middle(a), middle(b));
                let mut add = |p: V2, q: V2| {
                    let width = (q - p).length();
                    if width <= widest {
                        links.push(Link {
                            ends: (i, j),
                            way: [ma, p, q, mb],
                            width,
                        });
                    }
                };
                if let Some(p) = meeting(a, b) {
                    add(p, p);
                    continue;
                }
                for p in a {
                    if let Some(q) = closest(*p, b) {
                        add(*p, q);
                    }
                }
                for q in b {
                    if let Some(p) = closest(*q, a) {
                        add(p, *q);
                    }
                }
            }
        }
        links.sort_by(|a, b| a.width.total_cmp(&b.width));
        Web { rings, links }
    }

    /// The gaps of the chain that would enclose a point, the nearest to it first. Empty when it is enclosed already, when
    /// it is in a wall, or when no chain goes round it.
    pub fn gaps_round(&self, point: V2) -> Vec<(V2, V2)> {
        if self.rings.iter().any(|r| holds(r, point, 0.0)) {
            return Vec::new();
        }
        let mut nodes = Parity::new(self.rings.len());
        let mut taken: Vec<&Link> = Vec::new();
        for link in &self.links {
            let odd = link
                .way
                .iter()
                .zip(link.way.iter().skip(1))
                .filter(|(p, q)| crosses(point, **p, **q))
                .count()
                % 2
                == 1;
            match nodes.join(link.ends.0, link.ends.1, odd) {
                Joined::New => taken.push(link),
                Joined::Even => {}
                Joined::Odd => {
                    let mut gaps: Vec<(V2, V2)> = path(&taken, link.ends)
                        .into_iter()
                        .chain([link])
                        .filter(|l| l.width > MIN_FEATURE)
                        .map(|l| {
                            let [_, p, q, _] = l.way;
                            (p, q)
                        })
                        .collect();
                    let far = |(p, q): &(V2, V2)| (nearest(point, *p, *q) - point).length();
                    gaps.sort_by(|a, b| far(a).total_cmp(&far(b)));
                    return gaps;
                }
            }
        }
        Vec::new()
    }
}

/// A point that two convex polygons, or a polygon and a line, have in common.
fn meeting(a: &[V2], b: &[V2]) -> Option<V2> {
    let (a, b) = if a.len() < b.len() { (b, a) } else { (a, b) };
    // What is clipped may be a line; what clips has an inside, unless both are lines.
    if area(a) > 0.0 {
        let part = common(b, a, 0.0);
        return (!part.is_empty()).then(|| middle(&part));
    }
    let [(p, q), (r, s)] = [sides(a).next()?, sides(b).next()?];
    let turn = (q - p).cross(s - r);
    let t = (r - p).cross(s - r) / turn;
    let u = (r - p).cross(q - p) / turn;
    let inside = |v: f64| (0.0..=1.0).contains(&v);
    (turn != 0.0 && inside(t) && inside(u)).then(|| p + (q - p) * t)
}

/// The point on the edges of a ring that is nearest to `p`.
fn closest(p: V2, ring: &[V2]) -> Option<V2> {
    sides(ring)
        .map(|(a, b)| nearest(p, a, b))
        .min_by(|a, b| (*a - p).length().total_cmp(&(*b - p).length()))
}

/// Whether the ray from `o` crosses a segment. A point on the ray's line counts as on its right, so a chain through it is
/// counted once.
fn crosses(o: V2, p: V2, q: V2) -> bool {
    let (sp, sq) = (RAY.cross(p - o), RAY.cross(q - o));
    if (sp > 0.0) == (sq > 0.0) {
        return false;
    }
    let at = p + (q - p) * (sp / (sp - sq));
    RAY.dot(at - o) > 0.0
}

/// The links between two nodes of a forest.
fn path<'a>(links: &[&'a Link], (from, to): (usize, usize)) -> Vec<&'a Link> {
    let mut next: BTreeMap<usize, Vec<(usize, &'a Link)>> = BTreeMap::new();
    for l in links {
        next.entry(l.ends.0).or_default().push((l.ends.1, l));
        next.entry(l.ends.1).or_default().push((l.ends.0, l));
    }
    let mut back: BTreeMap<usize, (usize, &'a Link)> = BTreeMap::new();
    let mut seen = BTreeSet::from([from]);
    let mut open = VecDeque::from([from]);
    while let Some(i) = open.pop_front() {
        for (j, l) in next.get(&i).into_iter().flatten() {
            if seen.insert(*j) {
                back.insert(*j, (i, l));
                open.push_back(*j);
            }
        }
    }
    let mut out = Vec::new();
    let mut at = to;
    while let Some((before, l)) = back.get(&at) {
        out.push(*l);
        at = *before;
    }
    out
}

enum Joined {
    New,
    Even,
    Odd,
}

/// Sets of nodes, each node with the parity of the way to the root of its set.
struct Parity {
    up: Vec<(usize, bool)>,
}

impl Parity {
    fn new(n: usize) -> Parity {
        Parity {
            up: (0..n).map(|i| (i, false)).collect(),
        }
    }

    fn root(&mut self, i: usize) -> (usize, bool) {
        let (mut at, mut odd) = (i, false);
        while let Some((up, o)) = self.up.get(at).copied().filter(|(up, _)| *up != at) {
            odd ^= o;
            at = up;
        }
        if let Some(p) = self.up.get_mut(i) {
            *p = (at, odd);
        }
        (at, odd)
    }

    fn join(&mut self, a: usize, b: usize, odd: bool) -> Joined {
        let ((ra, oa), (rb, ob)) = (self.root(a), self.root(b));
        let round = oa ^ ob ^ odd;
        if ra != rb {
            if let Some(p) = self.up.get_mut(ra) {
                *p = (rb, round);
            }
            Joined::New
        } else if round {
            Joined::Odd
        } else {
            Joined::Even
        }
    }
}

/// Whether two gaps are the same one.
pub(super) fn same(a: &(V2, V2), b: &(V2, V2)) -> bool {
    let near = |p: V2, q: V2| (p - q).length() <= T_IN;
    (near(a.0, b.0) && near(a.1, b.1)) || (near(a.0, b.1) && near(a.1, b.0))
}
