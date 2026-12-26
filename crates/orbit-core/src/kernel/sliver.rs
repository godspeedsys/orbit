//! Work package: foundation. Implements the sliver rule of 5.3: partition, absorb, drop; and the search for the parallel
//! cuts that make slivers, which is what `W-NEAR-ALIGNED` reports.
//!
//! The operations of `solid.rs` return thin pieces in place, so that what they return tiles what they were given. A body,
//! or a block's own shape, is put through `settle` once, when nothing more will be cut from it. Settling after each cut
//! would make the result depend on the order of the cuts: a strip that is dropped after the first might be part of
//! something thicker, or gone, after the second.

use serde::{Deserialize, Serialize};

use crate::kernel::cell::world_clipped;
use crate::kernel::check;
use crate::kernel::poly::{pairs, ring_area, ring_width};
use crate::kernel::tol::{MIN_FEATURE, PARALLEL, T_IN, T_LIE, T_ON, T_VTX};
use crate::kernel::{Cell, FaceOrigin};
use crate::num::{Aabb, P3i, Plane, V3};

/// "A piece left by step 2's splitting of `N` that is itself a sliver is treated by the same rule, to a depth of 8."
const DEPTH: u32 = 8;

/// The cells of a body after the sliver rule: none of `cells` is thinner than `MIN_FEATURE`, and the two together fill what
/// the cells given did.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Settled {
    pub cells: Vec<Cell>,
    /// what no neighbour could take: to be kept in the body's `dropped` list and reported as `N-SLIVER`
    pub dropped: Vec<Cell>,
}

impl Settled {
    /// The volume that was dropped, in cubic metres.
    pub fn dropped_volume(&self) -> f64 {
        self.dropped.iter().map(Cell::volume).sum()
    }
}

/// Whether two planes are one by the test for coplanar faces of 5.2, seen from opposite sides.
pub(crate) fn back_to_back(p: &Plane, q: &Plane) -> bool {
    (p.n + q.n).length() <= PARALLEL && (p.d + q.d).abs() <= T_ON
}

/// Whether two planes are one by the test for coplanar faces of 5.2, seen from the same side.
pub(crate) fn same_plane(p: &Plane, q: &Plane) -> bool {
    back_to_back(p, &q.flipped())
}

fn face_ring(cell: &Cell, plane: usize) -> Option<Vec<V3>> {
    let face = cell.faces.iter().find(|f| usize::from(f.plane) == plane)?;
    Some(cell.ring(face).map(|v| v.to_v3()).collect())
}

/// The part of a cell inside planes, and the pieces outside them.
fn carve<'a>(
    cell: &Cell,
    by: impl IntoIterator<Item = (&'a Plane, FaceOrigin)>,
) -> Option<(Cell, Vec<Cell>)> {
    let mut rest = cell.clone();
    let mut outside = Vec::new();
    for (plane, origin) in by {
        let (inside, beyond) = rest.split_with(plane, &origin);
        outside.extend(beyond);
        rest = inside?;
    }
    Some((rest, outside))
}

/// The planes of a cell other than one, with the origins of their faces.
fn others(cell: &Cell, but: usize) -> impl Iterator<Item = (&Plane, FaceOrigin)> {
    cell.sides()
        .filter(move |(f, _)| usize::from(f.plane) != but)
        .map(|(f, p)| (p, f.origin.clone()))
}

/// What becomes of a sliver and a neighbour that takes a part of it.
struct Taken {
    joined: Cell,
    /// what the neighbour had to be split off to stay convex
    beside: Vec<Cell>,
    /// the parts of the sliver that are not behind the neighbour's face
    rest: Vec<Cell>,
    /// the volume that was taken, in cubic metres
    volume: f64,
}

impl Taken {
    /// The volume of the thin pieces that are left of the neighbour.
    fn left_thin(&self) -> f64 {
        let thin = self.beside.iter().filter(|c| c.is_sliver());
        thin.map(Cell::volume).sum()
    }
}

/// Lets `n`, whose face on plane `j` lies against the face of `s` on plane `i`, take the part `P` of `s` in front of it:
/// the part inside all the other planes of `n`, which is step 1 of the rule and the second and third conditions of step 2
/// in one. The part of `n` behind `P` and `P` itself are then bounded sideways by the same planes, and the cell of the
/// planes of both, without the common one, is exactly their union.
fn take(s: &Cell, i: usize, n: &Cell, j: usize) -> Option<Taken> {
    // Most neighbours of a neighbour touch only its corner: one look at the vertices saves the cuts.
    let beyond = |(q, _): (&Plane, FaceOrigin)| s.extent(q.n).0 >= q.d - T_ON;
    if others(n, j).any(beyond) {
        return None;
    }
    let (p, rest) = carve(s, others(n, j))?;
    let common = *s.planes.get(i)?;
    let at = p.planes.iter().position(|q| *q == common)?;
    if ring_width(&face_ring(&p, at)?, common.n) <= T_ON {
        return None;
    }

    // Cutting `n` along a side of `P` can leave a strip of `n` as thin as the sliver was, when `n` ends just beyond. The
    // cut may lean instead: through the same edge, away from `P`, so that what it leaves of `n` widens with depth.
    let mut behind = n.clone();
    let mut beside = Vec::new();
    for (side, origin) in others(&p, at) {
        let straight = behind.split_with(side, &origin);
        let leaning = match &straight.1 {
            Some(strip) if strip.is_sliver() => {
                let sum = side.n + common.n;
                let length = sum.length();
                (length > 0.1)
                    .then(|| Plane {
                        n: sum / length,
                        d: (side.d + common.d) / length,
                    })
                    .map(|c| behind.split_with(&c, &FaceOrigin::CUT))
                    .filter(|(a, b)| {
                        [a, b]
                            .iter()
                            .all(|c| c.as_ref().is_some_and(|c| !c.is_sliver()))
                    })
            }
            _ => None,
        };
        let (inside, beyond) = leaning.unwrap_or(straight);
        beside.extend(beyond);
        behind = inside?;
    }

    let j = behind
        .planes
        .iter()
        .position(|q| back_to_back(q, &common))?;
    let planes = others(&behind, j)
        .chain(others(&p, at))
        .map(|(q, origin)| (*q, origin));
    let joined = world_clipped(planes)?.stamped(&n.tag, n.parent);
    let joined = with_vertices_of(joined, &[n, s, &behind, &p]);
    let volume = p.volume();
    // The union has the extent and the volume of its two parts, or a plane has gone missing between them.
    let (room, whole) = (behind.aabb().union(&p.aabb()).grown(T_VTX), joined.aabb());
    let sound = room.union(&whole) == room
        && (joined.volume() - behind.volume() - volume).abs()
            <= (behind.surface_area() + p.surface_area()) * T_ON
        && check::k1(&joined).is_ok();
    sound.then_some(Taken {
        joined,
        beside,
        rest,
        volume,
    })
}

/// The cell with each vertex moved to the nearest vertex of the cells it was made from, a few lattice steps away: a vertex
/// that a neighbour shares stays the point it was (5.2 rule 2).
fn with_vertices_of(cell: Cell, from: &[&Cell]) -> Cell {
    let given: Vec<P3i> = from.iter().flat_map(|c| c.verts.iter().copied()).collect();
    let mut verts: Vec<P3i> = Vec::with_capacity(cell.verts.len());
    for v in &cell.verts {
        let gap = |p: &P3i| (p.to_v3() - v.to_v3()).length();
        let near = given
            .iter()
            .filter(|p| gap(p) <= T_VTX / 2.0 && !verts.contains(p))
            .min_by(|a, b| gap(a).total_cmp(&gap(b)).then(a.cmp(b)));
        verts.push(near.copied().unwrap_or(*v));
    }
    let moved = Cell {
        verts,
        ..cell.clone()
    };
    if check::k1(&moved).is_ok() {
        moved
    } else {
        cell
    }
}

/// The planes of a sliver in the order in which neighbours are looked for across them: the two broad faces first, and of
/// those the one made last, "the plane of the cut that made the sliver"; then the others by area.
fn across(s: &Cell) -> Vec<usize> {
    let mut faces: Vec<(usize, f64)> = s
        .sides()
        .map(|(f, p)| {
            let ring: Vec<V3> = s.ring(f).map(|v| v.to_v3()).collect();
            (usize::from(f.plane), ring_area(&ring, p.n))
        })
        .collect();
    faces.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.0.cmp(&a.0)));
    if let [a, b, ..] = faces.as_mut_slice() {
        if a.0 < b.0 && b.1 > 0.5 * a.1 {
            std::mem::swap(a, b);
        }
    }
    faces.into_iter().map(|(i, _)| i).collect()
}

/// The neighbour that is best to take a sliver, and what it makes of the two: one that is not left with a thin strip of its
/// own if there is one, and of those the one that takes the most.
fn absorb(s: &Cell, depth: u32, cells: &[Cell]) -> Option<(usize, Taken)> {
    let reach = s.aabb().grown(T_ON);
    let near: Vec<(usize, &Cell)> = cells
        .iter()
        .enumerate()
        .filter(|(_, n)| n.parent == s.parent && *n != s && reach.overlaps(&n.aabb()))
        .collect();
    across(s).into_iter().find_map(|i| {
        let common = s.planes.get(i)?;
        let mut best: Option<(usize, Taken)> = None;
        for (k, n) in &near {
            let touching = n.planes.iter().position(|q| back_to_back(q, common));
            let Some(taken) = touching.and_then(|j| take(s, i, n, j)) else {
                continue;
            };
            let left = taken.left_thin();
            let allowed = if taken.joined.is_sliver() {
                // Two slivers that make a thicker one: it stays one of those to settle.
                n.is_sliver() && taken.beside.is_empty() && taken.rest.is_empty()
            } else {
                // Past the depth, only where what is still to settle gets less by half each time, which ends too.
                depth < DEPTH || left < taken.volume / 2.0
            };
            let better = |(_, b): &(usize, Taken)| {
                (left == 0.0, taken.volume) > (b.left_thin() == 0.0, b.volume)
            };
            if allowed && best.as_ref().is_none_or(better) {
                best = Some((*k, taken));
            }
        }
        best
    })
}

/// Applies the sliver rule of 5.3 to the cells of a body: a piece thinner than `MIN_FEATURE` goes to the cells of the same
/// `parent` that lie against it, as far as they reach, and what is left of it is dropped. Cells of different parents never
/// join. A body without slivers comes back as it was.
pub fn settle(cells: Vec<Cell>) -> Settled {
    let (thin, whole): (Vec<Cell>, Vec<Cell>) = cells.into_iter().partition(Cell::is_sliver);
    let (mut films, thin): (Vec<Cell>, Vec<Cell>) = thin.into_iter().partition(is_film);
    let mut work = Settling {
        whole,
        waiting: Vec::new(),
        changed: Vec::new(),
    };
    work.sort_out(whole_strips(thin), 0);
    loop {
        // Cutting neighbours can leave films too.
        work.waiting.retain(|s| {
            let film = is_film(&s.cell);
            films.extend(film.then(|| s.cell.clone()));
            !film
        });
        if !(work.absorb_all() || work.join_two() || work.rework()) {
            break;
        }
    }
    let whole = work.whole;
    let mut dropped: Vec<Cell> = Vec::new();
    for s in work.waiting {
        // One a step or two thicker than a film may have been joined across all the same.
        if s.cell.width() <= 2.0 * T_LIE {
            dropped.extend(bare(s.cell, whole.iter(), 0.0));
        } else {
            dropped.push(s.cell);
        }
    }
    // Generous, half of what K1 allows a vertex: a film is as thick as the tolerance itself, and its own vertices are a step
    // or two further out.
    for f in films {
        dropped.extend(bare(f, whole.iter().chain(&dropped), T_VTX / 2.0));
    }
    Settled {
        cells: whole,
        dropped,
    }
}

/// A piece that no cell has taken yet.
struct Waiting {
    cell: Cell,
    depth: u32,
    /// for each of the three steps, how much of `Settling::changed` there was when it last found nothing to do with the piece
    tried: [Option<usize>; 3],
}

const ABSORB: usize = 0;
const JOIN: usize = 1;
const REWORK: usize = 2;

/// The sliver rule at work.
struct Settling {
    /// the cells thick enough to keep
    whole: Vec<Cell>,
    waiting: Vec<Waiting>,
    /// where cells and pieces have come, gone or changed: a step that found nothing for a piece would find nothing again
    /// until something changes near it
    changed: Vec<Aabb>,
}

impl Settling {
    /// The pieces that are thick enough go to the whole cells, the others to those to settle.
    fn sort_out(&mut self, pieces: Vec<Cell>, depth: u32) {
        for cell in pieces {
            self.changed.push(cell.aabb());
            if cell.is_sliver() {
                self.waiting.push(Waiting {
                    cell,
                    depth,
                    tried: [None; 3],
                });
            } else {
                self.whole.push(cell);
            }
        }
    }

    /// Takes the pieces with these numbers off those that wait.
    fn remove(&mut self, gone: &[usize]) {
        let mut i = 0..;
        self.waiting.retain(|s| {
            let stays = i.next().is_some_and(|i| !gone.contains(&i));
            if !stays {
                self.changed.push(s.cell.aabb());
            }
            stays
        });
    }

    /// Whether a step has already failed on a piece with all that is within a box as it is now.
    fn is_vain(&self, s: &Waiting, step: usize, about: &Aabb) -> bool {
        let tried = s.tried.get(step).copied().flatten();
        tried.is_some_and(|n| self.changed.iter().skip(n).all(|b| !b.overlaps(about)))
    }

    /// Notes that a step has found nothing to do with a piece.
    fn failed(&mut self, at: usize, step: usize) {
        let now = self.changed.len();
        let tried = self.waiting.get_mut(at).and_then(|s| s.tried.get_mut(step));
        if let Some(tried) = tried {
            *tried = Some(now);
        }
    }

    /// Gives each piece in turn to the neighbour that is best to take it. Whether one took any.
    fn absorb_all(&mut self) -> bool {
        // The largest first: a small one may then find a neighbour that has grown to meet it.
        self.waiting.sort_by(|a, b| {
            let larger = b.cell.volume6().cmp(&a.cell.volume6());
            larger.then_with(|| a.cell.verts.cmp(&b.cell.verts))
        });
        let mut found = false;
        let mut taken_up = Vec::new();
        for at in 0..self.waiting.len() {
            let Some(s) = self.waiting.get(at) else { break };
            if self.is_vain(s, ABSORB, &s.cell.aabb().grown(T_ON)) {
                continue;
            }
            let depth = s.depth;
            let Some((k, taken)) = absorb(&s.cell, depth, &self.whole) else {
                self.failed(at, ABSORB);
                continue;
            };
            found = true;
            taken_up.push(at);
            if let Some(n) = self.whole.get_mut(k) {
                self.changed.extend([n.aabb(), taken.joined.aabb()]);
                *n = taken.joined;
            }
            self.sort_out(taken.beside, depth + 1);
            self.sort_out(taken.rest, depth);
        }
        self.remove(&taken_up);
        found
    }

    /// Joins two slivers that lie against one another. The boundary between them is an artefact of the cuts like any other,
    /// and together they may be thick enough to keep. Whether it did.
    fn join_two(&mut self) -> bool {
        let thin: Vec<Cell> = self.waiting.iter().map(|s| s.cell.clone()).collect();
        for at in 0..thin.len() {
            let Some(s) = self.waiting.get(at) else { break };
            if s.depth >= DEPTH || self.is_vain(s, JOIN, &s.cell.aabb().grown(T_ON)) {
                continue;
            }
            let depth = s.depth;
            let Some((k, taken)) = absorb(&s.cell, depth, &thin) else {
                self.failed(at, JOIN);
                continue;
            };
            self.remove(&[at, k]);
            self.sort_out(
                [vec![taken.joined], taken.beside, taken.rest].concat(),
                depth + 1,
            );
            return true;
        }
        false
    }

    /// Finds a place for one piece, or a part of it, that no neighbour can take as the neighbours are divided now. Whether it
    /// did.
    ///
    /// Where two small steps meet, the rod between them is as thin as either: a neighbour that takes it must be split along
    /// the rod's sides, and the part behind the rod and the rod together are a sheet as thin as the rod was. That sheet is
    /// "a piece left by step 2's splitting of `N` that is itself a sliver", and another neighbour may have a face as large as
    /// the sheet. So the neighbours are divided and joined on trial, and the trial counts only if nothing of them is left
    /// thin. What the first neighbour does not reach of the piece waits for its own turn; it gets less each time.
    fn rework(&mut self) -> bool {
        let thin: Vec<Cell> = self.waiting.iter().map(|s| s.cell.clone()).collect();
        for (at, s) in thin.iter().enumerate() {
            // The cells against the piece, and all those against them.
            let of_parent = |c: &Cell, b: &Aabb| c.parent == s.parent && b.overlaps(&c.aabb());
            let about = s.aabb().grown(T_ON);
            let against = self.whole.iter().filter(|c| of_parent(c, &about));
            let reach = against.fold(about, |b, c| b.union(&c.aabb())).grown(T_ON);
            let Some(w) = self.waiting.get(at) else { break };
            if thin_ways(s) < 2 || self.is_vain(w, REWORK, &reach) {
                continue;
            }
            let depth = w.depth;
            let (near, far): (Vec<Cell>, Vec<Cell>) = self
                .whole
                .iter()
                .cloned()
                .partition(|c| of_parent(c, &reach));
            let mut trials = TRIALS;
            let first = joins(s, &near, &thin, &mut trials);
            let found = (0..=REWORKS).find_map(|n| {
                first.iter().find_map(|(k, taken)| {
                    let (next, left) = after(*k, taken, &near, &[]);
                    Some((*k, &taken.rest, place(left, &next, n, &mut trials)?))
                })
            });
            let Some((k, rest, cells)) = found else {
                self.failed(at, REWORK);
                continue;
            };
            self.changed.push(reach);
            self.whole = [far, cells].concat();
            // A neighbour that was itself waiting is a part of the cells now.
            match k.checked_sub(near.len()) {
                Some(taker) => self.remove(&[at, taker]),
                None => self.remove(&[at]),
            }
            self.sort_out(rest.clone(), depth);
            return true;
        }
        false
    }
}

/// Whether two opposite faces of a cell are in one plane by the test for coplanar faces. What lies on the one side of such
/// a cell and what lies on the other are then neighbours, and join across it as though it were not there.
fn is_film(s: &Cell) -> bool {
    s.planes
        .iter()
        .enumerate()
        .any(|(i, p)| s.planes.iter().skip(i + 1).any(|q| back_to_back(p, q)))
}

/// The parts of a film that are not in a cell of the same parent, nor within `reach` of it.
fn bare<'a>(film: Cell, cells: impl Iterator<Item = &'a Cell>, reach: f64) -> Vec<Cell> {
    let about = film.aabb().grown(T_ON);
    let mut left = vec![film];
    for n in cells.filter(|n| about.overlaps(&n.aabb())) {
        left = left
            .into_iter()
            .flat_map(|f| {
                if f.parent != n.parent {
                    return vec![f];
                }
                let wider = |p: &Plane| Plane {
                    d: p.d + reach,
                    ..*p
                };
                let sides: Vec<(Plane, FaceOrigin)> = n
                    .sides()
                    .map(|(g, p)| (wider(p), g.origin.clone()))
                    .collect();
                match carve(&f, sides.iter().map(|(p, o)| (p, o.clone()))) {
                    Some((_, outside)) => outside,
                    None => vec![f],
                }
            })
            .collect();
    }
    left
}

/// Puts slivers together that are parts of one strip, or lie side by side, when they may be slivers no more. Cuts across a
/// strip divide it, and a neighbour that took one part would have to be divided the same way to take the next.
fn whole_strips(mut thin: Vec<Cell>) -> Vec<Cell> {
    let mut out: Vec<Cell> = Vec::with_capacity(thin.len());
    while let Some(mut s) = thin.pop() {
        while let Some((k, joined)) = thin.iter().enumerate().find_map(|(k, n)| {
            let taken = merged(&s, n)?;
            Some((k, taken))
        }) {
            thin.remove(k);
            s = joined;
        }
        out.push(s);
    }
    out
}

/// The union of two cells of one parent, where it is a cell.
fn merged(s: &Cell, n: &Cell) -> Option<Cell> {
    if s.parent != n.parent || !s.aabb().grown(T_ON).overlaps(&n.aabb()) {
        return None;
    }
    s.planes.iter().enumerate().find_map(|(i, p)| {
        let j = n.planes.iter().position(|q| back_to_back(q, p))?;
        let taken = take(s, i, n, j)?;
        (taken.rest.is_empty() && taken.beside.is_empty()).then_some(taken.joined)
    })
}

/// How many joins may follow one another to make room for a piece thin in more than one direction, after the first, and how
/// many may be tried in all for one piece. A rod where two steps meet needs one or two; the rest is for partitions.
const REWORKS: usize = 5;
const TRIALS: u32 = 400;

/// In how many directions square to one another a cell is thin: one for a sheet, two for a rod, three for a crumb.
fn thin_ways(s: &Cell) -> usize {
    let mut ways: Vec<V3> = Vec::new();
    for (_, p) in s.sides() {
        let (lo, hi) = s.extent(p.n);
        let square = ways.iter().fold(p.n, |n, w| n - *w * n.dot(*w));
        if hi - lo < MIN_FEATURE && square.length() > 0.1 {
            ways.extend(square.normalized());
        }
    }
    ways.len()
}

/// The ways to join a thin piece, or a part of it, to a cell or to another thin piece so that what comes of the two is thin
/// in fewer directions, with the number of the other in `cells` and then `thin`. Those that leave the least that is thin
/// come first, and of those the ones that take the most.
fn joins(s: &Cell, cells: &[Cell], thin: &[Cell], trials: &mut u32) -> Vec<(usize, Taken)> {
    let ways = thin_ways(s);
    let reach = s.aabb().grown(T_ON);
    let all = cells.iter().chain(thin).enumerate();
    let near: Vec<(usize, &Cell)> = all
        .filter(|(_, n)| n.parent == s.parent && *n != s && reach.overlaps(&n.aabb()))
        .collect();
    let mut out: Vec<(usize, usize, Taken)> = Vec::new();
    for i in across(s) {
        let Some(common) = s.planes.get(i) else {
            continue;
        };
        for (k, n) in &near {
            let Some(j) = n.planes.iter().position(|q| back_to_back(q, common)) else {
                continue;
            };
            if *trials == 0 {
                break;
            }
            *trials -= 1;
            let Some(taken) = take(s, i, n, j) else {
                continue;
            };
            // A sheet that is taken across its edge stays a sheet with the same two broad faces: nothing is gained.
            let left = thin_ways(&taken.joined);
            if left < ways {
                let others = taken.rest.iter().chain(&taken.beside).map(thin_ways);
                out.push((left + others.sum::<usize>(), *k, taken));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0).then(b.2.volume.total_cmp(&a.2.volume)));
    out.into_iter().map(|(_, k, taken)| (k, taken)).collect()
}

/// The cells and the thin pieces after a join with number `k` of them, but for what the join left of the piece itself.
fn after(k: usize, taken: &Taken, cells: &[Cell], thin: &[Cell]) -> (Vec<Cell>, Vec<Cell>) {
    let without = |of: &[Cell], from: usize| -> Vec<Cell> {
        let others = of.iter().zip(from..).filter(|(_, l)| *l != k);
        others.map(|(c, _)| c.clone()).collect()
    };
    let (mut cells, mut thin) = (without(cells, 0), without(thin, cells.len()));
    for c in taken.beside.iter().chain([&taken.joined]) {
        let to = if c.is_sliver() { &mut thin } else { &mut cells };
        to.push(c.clone());
    }
    (cells, thin)
}

/// The cells with the thin pieces joined to them, none of them thin, or None if there is no way in `count` joins.
fn place(mut thin: Vec<Cell>, cells: &[Cell], count: usize, trials: &mut u32) -> Option<Vec<Cell>> {
    let Some(s) = thin.pop() else {
        return Some(cells.to_vec());
    };
    // Each join settles one piece at best.
    let count = count.checked_sub(1).filter(|n| *n >= thin.len())?;
    joins(&s, cells, &thin, trials)
        .into_iter()
        .find_map(|(k, taken)| {
            let (next, mut left) = after(k, &taken, cells, &thin);
            left.extend(taken.rest);
            place(left, &next, count, trials)
        })
}

/// Two parallel faces of two holes that are nearly but not quite in one plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NearAligned {
    /// the plane of the first hole, and of the second
    pub planes: (usize, usize),
    /// how far the second lies from the first along the first one's normal, in metres
    pub offset: f64,
}

/// "Two parallel cut planes in one target between `T_ON` and `MIN_FEATURE` apart, with overlapping extents": the finding
/// behind `W-NEAR-ALIGNED`. `a` and `b` are convex parts of two voids. Two of their faces count when both planes pass
/// through the target cell, and the faces lie side by side in it: a door's jamb and the jamb of a window above it share the
/// depth of the wall and no height, so an overlap along one edge of either face is enough.
pub fn near_aligned(target: &Cell, a: &Cell, b: &Cell) -> Vec<NearAligned> {
    let mut out = Vec::new();
    let cuts = |p: &Plane| {
        let (lo, hi) = target.extent(p.n);
        lo < p.d - T_ON && p.d + T_ON < hi
    };
    let reach = target.aabb();
    if !reach.overlaps(&a.aabb()) || !reach.overlaps(&b.aabb()) {
        return out;
    }
    for (i, p) in a.planes.iter().enumerate().filter(|(_, p)| cuts(p)) {
        for (j, q) in b.planes.iter().enumerate().filter(|(_, q)| cuts(q)) {
            let offset = if (p.n - q.n).length() <= PARALLEL {
                q.d - p.d
            } else if (p.n + q.n).length() <= PARALLEL {
                -q.d - p.d
            } else {
                continue;
            };
            if offset.abs() <= T_ON || offset.abs() >= MIN_FEATURE {
                continue;
            }
            let (Some(fa), Some(fb)) = (face_ring(a, i), face_ring(b, j)) else {
                continue;
            };
            let share = |axis: V3| {
                let span = |r: &[V3]| {
                    r.iter()
                        .map(|v| axis.dot(*v))
                        .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), s| {
                            (l.min(s), h.max(s))
                        })
                };
                let ((la, ha), (lb, hb), (lt, ht)) = (span(&fa), span(&fb), target.extent(axis));
                ha.min(hb).min(ht) - la.max(lb).max(lt) > T_IN
            };
            let mut along = pairs(&fa)
                .chain(pairs(&fb))
                .filter_map(|(a, b)| (b - a).normalized());
            if along.any(share) {
                out.push(NearAligned {
                    planes: (i, j),
                    offset,
                });
            }
        }
    }
    out
}

impl Cell {
    /// The least extent of the cell along the normal of one of its faces.
    pub fn width(&self) -> f64 {
        self.sides()
            .map(|(_, p)| {
                let (lo, hi) = self.extent(p.n);
                hi - lo
            })
            .fold(f64::INFINITY, f64::min)
    }

    /// Whether the cell is a sliver: "width below `MIN_FEATURE` along some plane normal of the cell". This is the flag
    /// that `Cell::split` returns a thin child with. Sections 5.2 and 5.3.
    pub fn is_sliver(&self) -> bool {
        self.width() < MIN_FEATURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::tol::RES;
    use crate::kernel::Solid;
    use crate::num::V2;
    use crate::value::Path2;

    /// The box up to `size` from the origin, cut from one a metre larger.
    fn boxed(size: [f64; 3]) -> Cell {
        let pts = [(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0)];
        let path = Path2 {
            pts: pts.map(|(x, y)| V2::new(x, y)).to_vec(),
            closed: true,
            ..Path2::default()
        };
        let whole = Solid::prism(&path, 0.0, 2.0).unwrap().cells.remove(0);
        let axes = [V3::X, V3::Y, V3::Z];
        axes.into_iter()
            .zip(size)
            .fold(whole, |c, (n, d)| c.split(&Plane { n, d }).0.unwrap())
    }

    #[test]
    fn a_piece_is_thin_in_one_two_or_three_ways() {
        let t = MIN_FEATURE / 2.0;
        for (size, ways) in [
            ([1.0, 1.0, 1.0], 0),
            ([1.0, 1.0, t], 1),
            ([t, 1.0, 1.0], 1),
            ([t, 1.0, t], 2),
            ([t, t, 4.0 * RES], 3),
            ([MIN_FEATURE, 1.0, t], 1),
        ] {
            assert_eq!(thin_ways(&boxed(size)), ways, "{size:?}");
        }
        // Three faces about one axis are two ways and no more; a chamfer does not make a sheet a rod.
        let slope =
            |x: f64, z: f64, d: f64| Plane::through(V3::new(d, 0.0, 0.0), V3::new(x, 0.0, z));
        let wedge = boxed([t, 1.0, t])
            .split(&slope(0.6, 0.8, t / 2.0))
            .0
            .unwrap();
        assert_eq!(thin_ways(&wedge), 2);
        let sheet = boxed([1.0, 1.0, t]).split(&slope(0.6, 0.8, 0.5)).0.unwrap();
        assert_eq!(thin_ways(&sheet), 1);
    }

    /// What found no neighbour is not looked at again until something near it changes, and then it is.
    #[test]
    fn a_step_is_repeated_only_after_a_change_nearby() {
        let mut work = Settling {
            whole: Vec::new(),
            waiting: Vec::new(),
            changed: Vec::new(),
        };
        let strip = boxed([1.0, 1.0, MIN_FEATURE / 2.0]);
        let about = strip.aabb().grown(T_ON);
        work.sort_out(vec![strip], 0);
        let vain = |w: &Settling, step| w.is_vain(&w.waiting[0], step, &about);
        assert!(!vain(&work, ABSORB));
        work.failed(0, ABSORB);
        assert!(vain(&work, ABSORB) && !vain(&work, JOIN));
        let far = V3::new(5.0, 5.0, 5.0);
        work.changed.push(Aabb::from_points([far, far + V3::X]));
        assert!(vain(&work, ABSORB));
        work.changed.push(about);
        assert!(!vain(&work, ABSORB));
    }
}
