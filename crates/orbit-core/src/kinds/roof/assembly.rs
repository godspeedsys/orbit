//! Work package: Roof. Implements the assembly of parts into one body, and the cliff check (6.5): the analytic half, on
//! plan polygons and planes. `cells.rs` makes the solids of it, in the way told here.
//!
//! # What the layout gives
//!
//! `RoofLayout.parts` are finished parts in the world: footprints extended into their hosts (6.4), every edge split where
//! the outline of the union leaves it, `ring` only on the outline, `runout` beyond the open edges that bear a plane. Their
//! order is the priority order of 6.5: the main roof's parts, then the joined roofs in document order. A roof may have
//! several parts (the pieces of 6.3), so an index `k` below is a part, and its tag is `parts[k].roof`.
//!
//! # From the layout to cells
//!
//! For each part `k`, `tiles(&parts[k])` is its extended footprint `F⁺` as **disjoint** convex polygons, counter-clockwise.
//! `ring` and `runout` as stored may overlap each other and the footprint; use `tiles`, never the raw pieces.
//!
//! The formula of 6.5, `Net(k) = Body(k) \ ⋃ over j>k of Under(j) \ ⋃ over j<k of TopVol(j)`, says that over every plan
//! point the assembly is the one stretch `[U, Tt]`: from the highest underside to the highest top. So it is built from the
//! plan and not by cutting parts with parts, which fails where two planes are nearly one:
//!
//! 1. `partition(parts, face)` is the plan as convex polygons on which one plane of one part is the top, or the underside.
//! 2. `columns::columns` lays the two over one another: convex polygons with one plane above and one below, none so
//!    narrow that no cell could be made of it.
//! 3. `cells::assembly_cells` makes one cell of each, and gives an earlier member roof what lies below its own top, as
//!    the third term of the formula does. The cells are tagged `CellTag { inst: parts[k].roof, part: 0, role: "shell",
//!    index }`, with `index` counting through the member's cells. The envelope of a member roof is its cells among them;
//!    the engine concatenates the members into the body. It never unites or subtracts them.
//!
//! `part::shell_at(&parts, q)` is `(U, Tt)` in closed form. So the tests of `cells.rs`: on a vertical line through `q` the
//! cells fill exactly `[U, Tt]`, and the upward skin of the body projects onto the polygons of `RoofLayout.faces`, its
//! area being `layout::sloped_area`. Heights within `TOL` across two cells are the same height; the kernel's weld closes
//! what rounding leaves.
//!
//! - **Planes.** Columns side by side have the same upright plane to the last bit, and those under one slope the same top.
//!   Slope planes come from `Slope::top_plane` and `under_plane`.
//! - **Cover (6.6).** `Cover = ⋃ over k, P of under_region(&parts[k], P)`. It has no floor either. The regions overlap,
//!   which the formula of 4.5 allows.
//! - **`Yield` claims of a host on a dormer (6.7).** On the dormer's roof and on each of its walls the host claims
//!   `top_region(&parts[k], P)` for the tiles of the host layout that reach it, bounded below by a floor under the claim's
//!   target, since a claim's region must be bounded (5.1).
//! - **The `Room` claim of a dormer.** One region: the side planes of `RoofLayout.attic` and the underside planes of the
//!   dormer's one part, bounded below by a floor under the host's lowest underside over the polygon.
//! - **The proof row (12.1).** `RoofRow.extended` is `tiles`; `RoofEdgeRow.planes` are `under_plane` and `top_plane` of the
//!   slope of the edge's line; `over` goes to `abuts` for an `abut` edge and to `over` for the others.
//! - **Nothing to decide.** The cliffs, the steps and the abutments have been checked when a layout exists. A cell
//!   builder that finds a vertical face from the top to the underside inside the outline has a bug, and F2 will say so.

use super::part::{RoofError, Slope, Surfaces};
use super::plan2::{
    clip, contains, convex_pieces, covered_outside, half_planes, intersect, is_piece, merged, peel,
    ranges_inside, ring_pairs, sides, signed_area, split_range, subtract, uncovered, union,
    without_straight, HalfPlane, Line, Range,
};
use super::profile::{common, Face, Profile, Run};
use crate::diag::codes;
use crate::kernel::ConvexRegion;
use crate::kinds::{Catalog, EdgeKind, RoofEdge, RoofPart};
use crate::num::{Plane, Rect2, FP_BOUND, TOL, T_IN, T_ON, V2};

/// Adds what this file defines to the catalogue (15.2). An assembly is not a kind, so there is nothing to add.
pub fn register(cat: &mut Catalog) {}

// ---- One part as regions ----

/// The extended footprint `F⁺` of a part as disjoint convex polygons, counter-clockwise: the footprint, then what the ring
/// and the run-out strips add to it.
pub fn tiles(part: &RoofPart) -> Vec<Vec<V2>> {
    let mut out = convex_pieces(&part.footprint);
    for p in part.beyond() {
        let more = uncovered(p, &out);
        out.extend(more);
    }
    // What is peeled may have a corner twice, a rounding error apart, and a cell cannot stand on such a side.
    out.into_iter().map(without_straight).collect()
}

/// `TopVol` over one tile: everything below the part's top surface.
pub fn top_region(part: &RoofPart, tile: &[V2]) -> ConvexRegion {
    region(part, tile, Slope::top_plane)
}

/// `closure(Under)` over one tile: everything up to the part's underside.
pub fn under_region(part: &RoofPart, tile: &[V2]) -> ConvexRegion {
    region(part, tile, Slope::under_plane)
}

fn region(part: &RoofPart, tile: &[V2], plane: impl Fn(&Slope) -> Plane) -> ConvexRegion {
    let sides = sides(tile).map(|l| Plane::through(l.p.with_z(0.0), l.right().with_z(0.0)));
    ConvexRegion {
        planes: sides
            .chain(part.surfaces().slopes.iter().map(plane))
            .collect(),
    }
}

// ---- The parts of an assembly ----

/// Makes finished parts of parts that know nothing of each other: splits their edges where the outline of the union
/// leaves them, makes the rings anew, and adds the run-out strips (6.5).
pub fn combine(parts: Vec<RoofPart>) -> Vec<RoofPart> {
    if parts.len() < 2 {
        return parts;
    }
    let borders: Vec<Vec<V2>> = parts.iter().map(border_of).collect();
    let split: Vec<(RoofPart, Vec<Vec<V2>>)> = parts
        .iter()
        .enumerate()
        .map(|(k, p)| {
            let others: Vec<&Vec<V2>> = others(&borders, k).collect();
            let edges = p
                .edges
                .iter()
                .flat_map(|e| split_edge(e, &others))
                .collect();
            RoofPart::with_open_corners(p.roof, edges, p.thickness)
        })
        .collect();
    let plain: Vec<Vec<Vec<V2>>> = split.iter().map(|(p, _)| tiles(p)).collect();
    split
        .iter()
        .enumerate()
        .map(|(k, (p, at_open))| {
            let mut own = plain.get(k).cloned().unwrap_or_default();
            // A corner piece at an `open` edge covers the strips of the part beyond, and goes no further than they do. Left
            // whole it would end where the two eaves meet, and at the tip of a piece a few millimetres wide, which a wall
            // slightly out of line gives, that is any number of metres away from the building.
            let corners = over_others(at_open.iter().map(Vec::as_slice), k, &plain, &own);
            own.extend(corners.iter().cloned());
            let strips = run_out_strips(p);
            RoofPart {
                ring: p.ring.iter().cloned().chain(corners).collect(),
                runout: over_others(strips.iter().map(|s| s.as_slice()), k, &plain, &own),
                ..p.clone()
            }
        })
        .collect()
}

/// The footprint with a corner at every end of an edge. The footprint itself leaves out those within `T_ON` of a straight
/// line, and that is too coarse where the edges of two parts cross at a small angle: the crossing would be one place on one
/// edge and another on the other.
fn border_of(p: &RoofPart) -> Vec<V2> {
    p.edges.iter().map(|e| e.a).collect()
}

fn others<T>(of_parts: &[T], k: usize) -> impl Iterator<Item = &T> {
    of_parts
        .iter()
        .enumerate()
        .filter(move |(j, _)| *j != k)
        .map(|(_, p)| p)
}

/// The stretches of an edge that lie on the outline keep its kind. The others are `open`: they keep the plane, and the
/// overhang only to size a corner piece at the outline.
fn split_edge(e: &RoofEdge, others: &[&Vec<V2>]) -> Vec<RoofEdge> {
    if e.kind == EdgeKind::Open {
        return vec![e.clone()];
    }
    let stretches = covered_outside(e.a, e.b, others.iter().copied());
    let Some(line) = Line::through(e.a, e.b).filter(|_| stretches.iter().any(|s| s.2)) else {
        return vec![e.clone()];
    };
    let last = stretches.len().saturating_sub(1);
    stretches
        .iter()
        .enumerate()
        .map(|(i, (from, to, covered))| RoofEdge {
            kind: if *covered { EdgeKind::Open } else { e.kind },
            // The ends stay the points they were, so that neighbours still share them.
            a: if i == 0 { e.a } else { line.p + line.d * *from },
            b: if i == last {
                e.b
            } else {
                line.p + line.d * *to
            },
            over: e
                .over
                .iter()
                .map(|(f, t, m)| (f.max(*from) - from, t.min(*to) - from, *m))
                .filter(|(f, t, _)| t - f > T_IN)
                .collect(),
            ..e.clone()
        })
        .collect()
}

/// The run-out strips of a part: beyond every `open` edge that bears a plane, `T·√(1 + s²) / s` deep, where another part
/// has roof. They are disjoint from each other and from the rest of the part.
fn run_out_strips(p: &RoofPart) -> Vec<[V2; 4]> {
    let open = p.edges.iter().filter(|e| e.kind == EdgeKind::Open);
    open.filter_map(|e| {
        let line = Line::through(e.a, e.b).filter(|_| e.bears_plane())?;
        let beyond = line.right() * (p.thickness * super::part::steepness(e.pitch) / e.pitch);
        Some([e.a, e.a + beyond, e.b + beyond, e.b])
    })
    .collect()
}

/// What of convex `pieces` of part `k` lies over the other parts and not yet in `own`, as disjoint convex polygons.
fn over_others<'a>(
    pieces: impl Iterator<Item = &'a [V2]>,
    k: usize,
    tiles: &[Vec<Vec<V2>>],
    own: &[Vec<V2>],
) -> Vec<Vec<V2>> {
    let mut out: Vec<Vec<V2>> = Vec::new();
    for whole in pieces {
        for tile in others_tiles(tiles, k) {
            let piece = intersect(whole, tile);
            if piece.is_empty() {
                continue;
            }
            let new = out
                .iter()
                .fold(uncovered(&piece, own), |left, o| subtract(left, o));
            out.extend(new);
        }
    }
    merged(out)
}

fn others_tiles(tiles: &[Vec<Vec<V2>>], k: usize) -> impl Iterator<Item = &Vec<V2>> {
    tiles
        .iter()
        .enumerate()
        .filter(move |(j, _)| *j != k)
        .flat_map(|(_, t)| t)
}

// ---- The shell along a line ----

/// Parts with what is read from them again and again.
pub(super) struct Shells<'a> {
    parts: &'a [RoofPart],
    surfaces: Vec<Surfaces>,
}

impl<'a> Shells<'a> {
    pub fn new(parts: &'a [RoofPart]) -> Shells<'a> {
        Shells {
            parts,
            surfaces: parts.iter().map(RoofPart::surfaces).collect(),
        }
    }

    /// `U` and `Tt` along a line, as they are just beside it: `left` of it when positive. With `ring` false only the
    /// footprints count.
    pub fn beside(&self, line: &Line, left: f64, ring: bool) -> [Profile; 2] {
        let mut out = [Profile::default(), Profile::default()];
        for (k, (p, s)) in self.parts.iter().zip(&self.surfaces).enumerate() {
            let ranges = std::iter::once(&p.footprint)
                .chain(p.beyond().filter(|_| ring))
                .flat_map(|poly| ranges_inside(poly, line, left))
                .collect();
            let mut own = [Profile::default(), Profile::default()];
            for r in union(ranges) {
                for (o, face) in own.iter_mut().zip([Face::Under, Face::Top]) {
                    o.extend(Profile::of(s, face, k, line, r));
                }
            }
            for (o, mine) in out.iter_mut().zip(&own) {
                *o = o.higher(mine);
            }
        }
        out
    }

    /// Where the line, moved `left`, runs inside the union of the footprints.
    pub fn footprint_ranges(&self, line: &Line, left: f64) -> Vec<Range> {
        union(
            self.parts
                .iter()
                .flat_map(|p| ranges_inside(&p.footprint, line, left))
                .collect(),
        )
    }
}

// ---- The cliff check ----

/// A stretch of a line inside the outline on which the roof changes height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seam {
    pub a: V2,
    pub b: V2,
    /// the part whose underside (a cliff) or top (a step) is the higher one, by index
    pub upper: usize,
    /// the part whose top lies below it
    pub lower: usize,
    /// the greatest difference in height, and where
    pub gap: f64,
    pub at: V2,
}

/// What the cliff check found: the stretches along which there is a way into the attic, and those along which the top
/// surface only steps, within the solid (6.5).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seams {
    pub cliffs: Vec<Seam>,
    pub steps: Vec<Seam>,
}

/// Tests the roof along every line inside the union of the footprints on which the set of parts changes. On either side
/// the roof occupies an interval, and the two must share a height, within `TOL`, at every point. Both ends of both
/// intervals are piecewise linear, so the test is exact.
pub fn seams(parts: &[RoofPart]) -> Seams {
    let mut out = Seams::default();
    if parts.len() < 2 {
        return out;
    }
    let shells = Shells::new(parts);
    for line in boundary_lines(parts) {
        let (left, right) = (
            shells.footprint_ranges(&line, T_IN),
            shells.footprint_ranges(&line, -T_IN),
        );
        let inside: Vec<Range> = overlaps(&left, &right)
            .into_iter()
            .map(|(a, b)| (a + T_IN, b - T_IN))
            .filter(|(a, b)| b > a)
            .collect();
        if inside.is_empty() {
            continue;
        }
        let [ul, tl] = shells.beside(&line, T_IN, true);
        let [ur, tr] = shells.beside(&line, -T_IN, true);
        let (mut cliffs, mut steps) = (Stretches::on(line), Stretches::on(line));
        for (from, to, runs) in common([&ul, &tl, &ur, &tr]) {
            let [Some(ul), Some(tl), Some(ur), Some(tr)] = runs else {
                continue;
            };
            for (a, b) in &inside {
                let (from, to) = (from.max(*a), to.min(*b));
                if to <= from {
                    continue;
                }
                let open: Vec<Range> = [
                    cliffs.add(from, to, &ul, &tr),
                    cliffs.add(from, to, &ur, &tl),
                ]
                .into_iter()
                .flatten()
                .collect();
                for (from, to, cliff) in split_range((from, to), &union(open)) {
                    if !cliff {
                        steps.add(from, to, &tl, &tr);
                        steps.add(from, to, &tr, &tl);
                    }
                }
            }
        }
        // Where three boundaries cross, what is found is no longer than rounding: a point, and no way into anything.
        let long = |s: &Seam| (s.b - s.a).length() > T_IN;
        out.cliffs.extend(cliffs.found.into_iter().filter(long));
        out.steps.extend(steps.found.into_iter().filter(long));
    }
    out
}

/// The lines that bound any piece of any part, each once.
fn boundary_lines(parts: &[RoofPart]) -> Vec<Line> {
    let mut sides: Vec<(V2, V2)> = parts
        .iter()
        .flat_map(|p| std::iter::once(&p.footprint).chain(p.beyond()))
        .flat_map(|poly| ring_pairs(poly).map(|(a, b)| (*a, *b)))
        .collect();
    // The direction of a long side is the more certain one. The sort is stable, so the order is that of the parts.
    sides.sort_by(|p, q| (q.1 - q.0).length().total_cmp(&(p.1 - p.0).length()));
    let mut out: Vec<Line> = Vec::new();
    for (a, b) in sides {
        let known = |l: &Line| l.dist(a).abs() <= T_ON && l.dist(b).abs() <= T_ON;
        if !out.iter().any(known) {
            out.extend(Line::through(a, b));
        }
    }
    out
}

fn overlaps(a: &[Range], b: &[Range]) -> Vec<Range> {
    a.iter()
        .flat_map(|p| b.iter().map(|q| (p.0.max(q.0), p.1.min(q.1))))
        .filter(|(f, t)| t > f)
        .collect()
}

/// Collects the stretches of one line on which one height lies above another.
struct Stretches {
    line: Line,
    found: Vec<Seam>,
}

impl Stretches {
    fn on(line: Line) -> Stretches {
        Stretches {
            line,
            found: Vec::new(),
        }
    }

    /// Adds the part of `from` to `to` on which `high` is above `low` by more than `TOL`, and returns it.
    fn add(&mut self, from: f64, to: f64, high: &Run, low: &Run) -> Option<Range> {
        let gap = |s: f64| high.at(s) - low.at(s);
        let (g0, g1) = (gap(from), gap(to));
        if g0.max(g1) <= TOL {
            return None;
        }
        let cross = from + (to - from) * ((g0 - TOL) / (g0 - g1));
        let (from, to) = match (g0 > TOL, g1 > TOL) {
            (true, false) => (from, cross),
            (false, true) => (cross, to),
            _ => (from, to),
        };
        let point = |s: f64| self.line.p + self.line.d * s;
        let (at, most) = if g0 >= g1 { (from, g0) } else { (to, g1) };
        let new = Seam {
            a: point(from),
            b: point(to),
            upper: high.part,
            lower: low.part,
            gap: most,
            at: point(at),
        };
        match self.found.last_mut() {
            Some(s)
                if (s.upper, s.lower) == (new.upper, new.lower)
                    && (s.b - new.a).length() <= 2.0 * T_IN =>
            {
                s.b = new.b;
                if new.gap > s.gap {
                    (s.gap, s.at) = (new.gap, new.at);
                }
            }
            _ => self.found.push(new),
        }
        Some((from, to))
    }
}

// ---- The surfaces as trimmed by assembly ----

/// Where one plane of one part is the roof's top surface, or its underside, in plan.
#[derive(Clone, Debug, PartialEq)]
pub struct Trim {
    pub part: usize,
    /// an index into the part's `Surfaces::slopes`
    pub slope: usize,
    /// disjoint convex polygons
    pub plan: Vec<Vec<V2>>,
}

/// The top surface as trimmed by assembly, one entry per (part, plane) that shows (2.7). A residue narrower than `T_IN` is
/// not a piece of it (5.2).
pub fn trimmed_top(parts: &[RoofPart]) -> Vec<Trim> {
    trimmed(parts, Face::Top)
}

/// The underside as trimmed by assembly.
pub fn trimmed_under(parts: &[RoofPart]) -> Vec<Trim> {
    trimmed(parts, Face::Under)
}

/// The maximum over the parts of the minimum over their planes, as plan polygons. Where a plane of part `j` lies above
/// plane `i` of part `k` for every plane of `j`, `j` is higher than `k`: that is a convex polygon for each tile of `j`,
/// and what it leaves of `k` is found by peeling. Of equal heights the earlier part has the surface.
fn trimmed(parts: &[RoofPart], face: Face) -> Vec<Trim> {
    partition(parts, face)
        .into_iter()
        .filter_map(|(mut t, _)| {
            // Where an equal plane of an earlier part has the surface, rounding may leave a hair of this one.
            t.plan.retain(|p| is_piece(p));
            (!t.plan.is_empty()).then_some(t)
        })
        .collect()
}

/// The same with every residue, however narrow, so that the polygons fill the extended footprint, and with the plane
/// itself. Of planes that are equal but for rounding all have the first.
pub(super) fn partition(parts: &[RoofPart], face: Face) -> Vec<(Trim, Slope)> {
    let tiles: Vec<Vec<(Rect2, Vec<V2>)>> = parts
        .iter()
        .map(|p| tiles(p).into_iter().map(|t| (bounds(&t), t)).collect())
        .collect();
    let surfaces = one_of_each(parts, face, &tiles);
    let mut out = Vec::new();
    for (k, (own, s)) in tiles.iter().zip(&surfaces).enumerate() {
        let mut plans: Vec<Vec<Vec<V2>>> = vec![Vec::new(); s.slopes.len()];
        for (_, tile) in own {
            for (i, plane) in s.slopes.iter().enumerate() {
                if s.slopes.iter().take(i).any(|m| m == plane) {
                    continue;
                }
                let region = above(s, plane, face).fold(tile.clone(), |r, f| clip(&r, f));
                if region.is_empty() {
                    continue;
                }
                let around = bounds(&region);
                let mut left = vec![region];
                for (j, (theirs, o)) in tiles.iter().zip(&surfaces).enumerate() {
                    // A later part that has the plane too is never above it.
                    if j == k || (j > k && o.slopes.contains(plane)) {
                        continue;
                    }
                    for (_, t) in theirs.iter().filter(|(r, _)| meet(r, &around)) {
                        let sides: Vec<HalfPlane> =
                            half_planes(t).chain(above(o, plane, face)).collect();
                        let hole = sides.iter().fold(t.clone(), |h, f| clip(&h, f));
                        left = peel(left, &hole, &sides);
                    }
                }
                if let Some(plan) = plans.get_mut(i) {
                    plan.extend(left);
                }
            }
        }
        for (slope, (plan, plane)) in plans.into_iter().zip(&s.slopes).enumerate() {
            let plan = merged(plan);
            if !plan.is_empty() {
                let trim = Trim {
                    part: k,
                    slope,
                    plan,
                };
                out.push((trim, *plane));
            }
        }
    }
    out
}

/// Where every other plane of a part lies above `plane`, as the sides of that region.
fn above<'a>(s: &'a Surfaces, plane: &'a Slope, face: Face) -> impl Iterator<Item = HalfPlane<'a>> {
    s.slopes
        .iter()
        .filter(move |m| *m != plane)
        .map(move |m| Box::new(move |q| face.of(m, q) - face.of(plane, q)) as HalfPlane)
}

/// The surfaces of the parts, with one plane for all that are equal but for rounding: the first of them. Comparisons can
/// then be exact, and so agree with each other. If each had a tolerance of its own, of three planes a hair apart every one
/// could give way to another, and nobody would have the surface.
fn one_of_each(parts: &[RoofPart], face: Face, tiles: &[Vec<(Rect2, Vec<V2>)>]) -> Vec<Surfaces> {
    let all = tiles
        .iter()
        .flatten()
        .fold(Rect2::EMPTY, |r, (t, _)| r.union(t));
    let corners = [
        all.min,
        V2::new(all.max.x, all.min.y),
        all.max,
        V2::new(all.min.x, all.max.y),
    ];
    let mut known: Vec<Slope> = Vec::new();
    let mut surfaces: Vec<Surfaces> = parts.iter().map(RoofPart::surfaces).collect();
    for s in surfaces.iter_mut().flat_map(|s| &mut s.slopes) {
        let equal = |k: &&Slope| {
            corners
                .iter()
                .all(|q| (face.of(k, *q) - face.of(s, *q)).abs() <= FP_BOUND)
        };
        match known.iter().find(equal) {
            Some(k) => *s = *k,
            None => known.push(*s),
        }
    }
    surfaces
}

pub(super) fn bounds(poly: &[V2]) -> Rect2 {
    Rect2::from_points(poly.iter().copied())
}

/// Whether two plan boxes have area in common.
pub(super) fn meet(a: &Rect2, b: &Rect2) -> bool {
    a.min.x < b.max.x && b.min.x < a.max.x && a.min.y < b.max.y && b.min.y < a.max.y
}

// ---- The outline ----

/// The outline of the union of the footprints: closed loops of edges, the outer one first. Where two parts have an edge
/// in one place, the one that is not `open` is taken, then the earlier part's. One wall line may come as several edges, a
/// rake of one part and an eave of the next: [`join_straight`] makes one of them.
pub fn outline(parts: &[RoofPart]) -> Result<Vec<Vec<RoofEdge>>, RoofError> {
    let borders: Vec<Vec<V2>> = parts.iter().map(border_of).collect();
    let mut free: Vec<RoofEdge> = Vec::new();
    for open in [false, true] {
        for (k, p) in parts.iter().enumerate() {
            for e in p
                .edges
                .iter()
                .filter(|e| (e.kind == EdgeKind::Open) == open)
            {
                let Some(line) = Line::through(e.a, e.b) else {
                    continue;
                };
                // Covered by a part beyond it, or already taken from another part.
                let taken = free.iter().filter_map(|f| line.shared(f.a, f.b));
                let gone = others(&borders, k)
                    .flat_map(|o| ranges_inside(o, &line, -T_IN))
                    .chain(taken)
                    .collect();
                let whole = (0.0, (e.b - e.a).length());
                for (from, to, covered) in split_range(whole, &union(gone)) {
                    if !covered && to - from > T_IN {
                        free.push(RoofEdge {
                            a: if from == whole.0 {
                                e.a
                            } else {
                                line.p + line.d * from
                            },
                            b: if to == whole.1 {
                                e.b
                            } else {
                                line.p + line.d * to
                            },
                            over: Vec::new(),
                            ..e.clone()
                        });
                    }
                }
            }
        }
    }
    let mut loops: Vec<Vec<RoofEdge>> = Vec::new();
    while !free.is_empty() {
        let mut chain = vec![free.remove(0)];
        while let Some(end) = chain.last().map(|e| e.b) {
            let gap = |q: V2| (q - end).length();
            if chain.first().is_some_and(|f| gap(f.a) <= 4.0 * T_IN) {
                break;
            }
            let next = (0..free.len())
                .filter_map(|i| free.get(i).map(|e| (i, gap(e.a))))
                .min_by(|p, q| p.1.total_cmp(&q.1))
                .filter(|(_, d)| *d <= 4.0 * T_IN);
            match next {
                Some((i, _)) => chain.push(free.remove(i)),
                None => {
                    return Err(RoofError::new(
                        codes::E_INTERNAL,
                        format!(
                            "the outline of the roof does not close at ({:.4}, {:.4})",
                            end.x, end.y
                        ),
                    ))
                }
            }
        }
        loops.push(chain);
    }
    let area = |l: &Vec<RoofEdge>| signed_area(&l.iter().map(|e| e.a).collect::<Vec<_>>());
    loops.sort_by(|p, q| area(q).total_cmp(&area(p)));
    Ok(loops)
}

/// Joins edges in line that carry the same label or none, as `Path2::normalise` does (5.3).
pub(super) fn join_straight(chain: Vec<RoofEdge>) -> Vec<RoofEdge> {
    let mut out: Vec<RoofEdge> = Vec::new();
    let same = |e: &RoofEdge, f: &RoofEdge| {
        let line = Line::through(e.a, e.b);
        e.label == f.label
            && line.is_some_and(|l| l.dist(f.b).abs() <= T_ON && l.d.dot(f.b - f.a) > 0.0)
    };
    for e in chain {
        match out.last_mut() {
            Some(l) if same(l, &e) => l.b = e.b,
            _ => out.push(e),
        }
    }
    // The loop may have been entered in the middle of a side.
    if out.len() > 3 && matches!((out.last(), out.first()), (Some(l), Some(f)) if same(l, f)) {
        let first = out.remove(0);
        if let Some(l) = out.last_mut() {
            l.b = first.b;
        }
    }
    out
}

/// Whether two parts have plan area in common, more than the rounding of a shared side.
pub(super) fn overlap(a: &RoofPart, b: &RoofPart) -> bool {
    let (p, q) = (convex_pieces(&a.footprint), convex_pieces(&b.footprint));
    p.iter()
        .any(|x| q.iter().any(|y| is_piece(&intersect(x, y))))
}

// ---- What lies across a border ----

/// What a plane of the roof ends at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Border {
    /// the roof itself ends: an eave, a rake or an abutment
    Edge,
    Ridge,
    Hip,
    Valley,
    /// the shell beyond is higher or lower
    Step,
    /// something else is there: a dormer, another void, the head of a wall
    Taken,
}

impl std::fmt::Display for Border {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Border::Edge => "the edge of the roof",
            Border::Ridge => "a ridge",
            Border::Hip => "a hip",
            Border::Valley => "a valley",
            Border::Step => "a step in the roof",
            Border::Taken => "a wall, a dormer or another opening",
        })
    }
}

/// What a plane's border is at the plan point `q`, going from the plane in the unit direction `out`.
pub(super) fn border(parts: &[RoofPart], face: Face, plane: &Slope, q: V2, out: V2) -> Border {
    let beyond = q + out * (4.0 * T_IN);
    let mut next: Option<(f64, Slope)> = None;
    for p in parts {
        if !(contains(&p.footprint, beyond) || p.beyond().any(|r| contains(r, beyond))) {
            continue;
        }
        let lowest = p
            .surfaces()
            .slopes
            .into_iter()
            .map(|s| (face.of(&s, beyond), s))
            .reduce(|a, b| if b.0 < a.0 { b } else { a });
        next = match (next, lowest) {
            (Some(n), Some(l)) if l.0 <= n.0 => Some(n),
            (n, None) => n,
            (_, l) => l,
        };
    }
    let Some((z, other)) = next else {
        return Border::Edge;
    };
    // The plane that governs beyond may rise as steeply as one in 1000 from here and still meet at `q`.
    let steepest = plane.pitch.max(other.pitch);
    if (face.of(&other, q) - face.of(plane, q)).abs() > TOL + steepest * 8.0 * T_IN {
        return Border::Step;
    }
    if z > face.of(plane, beyond) + FP_BOUND {
        return Border::Valley;
    }
    let crease = (plane.gradient() - other.gradient()).perp().normalized();
    match crease {
        Some(d) if plane.gradient().dot(d).abs() <= 1e-6 => Border::Ridge,
        Some(_) => Border::Hip,
        // The same plane goes on: something was taken out of it.
        None => Border::Taken,
    }
}
