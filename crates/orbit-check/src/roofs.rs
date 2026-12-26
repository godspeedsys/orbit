//! Work package: Verification. Implements F1 to F3: a roof covers its footprint, is closed, and is borne (6.10,
//! 12.3).
//!
//! Along an outline edge everything is measured in the edge's own coordinates: `s` along it from `a`, `t` into the
//! footprint, `z` up.

use std::collections::{BTreeMap, BTreeSet};

use orbit_base::bundle::*;
use orbit_base::ids::InstId;
use orbit_base::num::{TOL, T_IN, V2, V3};

use crate::bounds::Fail;
use crate::cells::{faces, heights, plan, section, slice, Cell3};
use crate::clip::{around, extent, in_ring, leftover, spans, triangles, Convex};
use crate::contacts::{covers_are_true, measured, Table};
use crate::index::Index;
use crate::planes::{same_direction, within};
use crate::skin::Groups;

/// Where, inside an edge, the vertical section is taken in which a rake is closed.
const INSIDE: f64 = 0.005;

/// How much below the underside is looked at along a rake: an opening is at least this high.
const STRIP: f64 = 0.010;

/// What stands under an edge stands within this distance of it: the thickest wall, or the set-back of a glazing run.
const REACH: f64 = 1.0;

type Piece<'a> = (CellAddr, &'a CellRow, &'a Cell3);

fn no(why: String) -> Fail {
    Fail::Refuted(why)
}

fn rows<'a>(ix: &Index<'a>, main: InstId) -> Vec<&'a RoofRow> {
    let of = |r: &&RoofRow| r.members.first() == Some(&main);
    ix.bundle.roofs.iter().filter(of).collect()
}

/// The cells of the roof's members in the body its row names.
struct Roof<'a> {
    ix: &'a Index<'a>,
    row: &'a RoofRow,
    shell: Vec<&'a Cell3>,
    cells: Vec<Piece<'a>>,
    /// per member, its footprint in convex pieces
    footprints: Vec<Vec<Convex>>,
}

impl<'a> Roof<'a> {
    fn read(ix: &'a Index<'a>, row: &'a RoofRow) -> Result<Roof<'a>, Fail> {
        let of = |c: &CellRow| row.members.iter().any(|m| ix.is_within(c.inst, *m));
        let (Some(body), Some(geometry)) = (
            ix.bundle.bodies.get(row.body as usize),
            ix.bodies.get(row.body as usize),
        ) else {
            return Err(no("the roof's row names no body".into()));
        };
        let mut footprints = Vec::new();
        for ring in &row.footprints {
            footprints.push(
                triangles(ring)
                    .ok_or_else(|| no("a footprint of the roof is not a simple polygon".into()))?,
            );
        }
        if footprints.is_empty() {
            return Err(no("the roof's row states no footprint".into()));
        }
        Ok(Roof {
            ix,
            row,
            shell: body
                .shell
                .iter()
                .zip(&geometry.shell)
                .filter(|(r, _)| of(r))
                .map(|(_, c)| c)
                .collect(),
            cells: body
                .cells
                .iter()
                .zip(&geometry.cells)
                .enumerate()
                .filter(|(_, (r, _))| of(r))
                .map(|(k, (r, c))| (CellAddr::Body(row.body, k as u32), r, c))
                .collect(),
            footprints,
        })
    }

    fn addresses(&self) -> BTreeSet<CellAddr> {
        self.cells.iter().map(|(a, _, _)| *a).collect()
    }

    /// The claims that took something out of the roof.
    fn voids(&self) -> impl Iterator<Item = (usize, &'a ClaimRow)> + '_ {
        let cut = |c: &ClaimRow| {
            let removed = |m: &InstId| c.removed.iter().any(|r| self.ix.is_within(r.inst, *m));
            self.row.members.iter().any(removed)
        };
        let claims = self.ix.bundle.claims.iter().enumerate();
        claims.filter(move |(_, c)| cut(c))
    }

    /// Whether a plan point is in the union of the footprints, more than `T_IN` from its outline.
    fn is_inside(&self, p: V2) -> bool {
        let d = std::f64::consts::FRAC_1_SQRT_2;
        [
            (1., 0.),
            (d, d),
            (0., 1.),
            (-d, d),
            (-1., 0.),
            (-d, -d),
            (0., -1.),
            (d, -d),
        ]
        .iter()
        .all(|(x, y)| {
            let q = p + V2::new(*x, *y) * T_IN;
            self.row.footprints.iter().any(|ring| in_ring(ring, q))
        })
    }
}

/// The coordinates of one outline edge.
struct Edge<'a> {
    row: &'a RoofEdgeRow,
    a: V2,
    along: V2,
    inward: V2,
    length: f64,
}

impl<'a> Edge<'a> {
    fn read(roof: &Roof<'a>, row: &'a RoofEdgeRow) -> Result<Edge<'a>, Fail> {
        let bad = || no("an edge of the roof's row is no edge of its member's footprint".into());
        let along = (row.b - row.a).normalized().ok_or_else(bad)?;
        let ring = roof
            .row
            .footprints
            .get(row.member as usize)
            .ok_or_else(bad)?;
        // Which side the footprint is on is read off the footprint: the spec gives its winding nowhere.
        let middle = (row.a + row.b) * 0.5;
        let side = along.perp();
        let step = 0.001;
        let inward = match (
            in_ring(ring, middle + side * step),
            in_ring(ring, middle - side * step),
        ) {
            (true, false) => side,
            (false, true) => -side,
            _ => return Err(bad()),
        };
        Ok(Edge {
            row,
            a: row.a,
            along,
            inward,
            length: (row.b - row.a).length(),
        })
    }

    fn s(&self, p: V2) -> f64 {
        self.along.dot(p - self.a)
    }

    fn t(&self, p: V2) -> f64 {
        self.inward.dot(p - self.a)
    }

    /// In elevation, seen square to the edge: `(s, z)`, and `t` as the depth.
    fn elevation(&self, p: V3) -> V3 {
        V3::new(self.s(p.xy()), p.z, self.t(p.xy()))
    }

    fn name(&self) -> String {
        format!(
            "the {} edge ({:.3}, {:.3}) to ({:.3}, {:.3})",
            format!("{:?}", self.row.kind).to_lowercase(),
            self.row.a.x,
            self.row.a.y,
            self.row.b.x,
            self.row.b.y
        )
    }
}

fn band(shape: &Convex, s0: f64, s1: f64) -> Convex {
    shape
        .clip(V2::new(1.0, 0.0), s1)
        .clip(V2::new(-1.0, 0.0), -s0)
}

/// F1 for the roof rows whose first member is `main`.
pub fn cover(ix: &Index, main: InstId) -> Result<String, Fail> {
    covers_are_true(ix, ObligationClass::F1, &[main])?;
    let rows = rows(ix, main);
    if rows.is_empty() {
        return Err(no(format!("{} has no roof row", ix.name(main))));
    }
    let mut area = 0.0;
    for row in rows {
        let roof = Roof::read(ix, row)?;
        // `enclosed: false` waives the rakes and the abutments (6.10), and with them F2 as a whole (12.3). The third
        // part of F2 is not waived, so it is held here.
        if !row.enclosed {
            no_cliffs(&roof)?;
        }
        let shell: Vec<Convex> = roof.shell.iter().map(|c| plan(c)).collect();
        let mut built: Vec<Convex> = roof.cells.iter().map(|(_, _, c)| plan(c)).collect();
        for (i, claim) in roof.voids() {
            answered(ix, claim)?;
            built.extend(ix.removed.get(i).into_iter().flatten().map(plan));
        }
        for part in roof.footprints.iter().flatten() {
            area += part.area();
            for (covers, what) in [
                (&shell, "no part of the roof was built over"),
                (&built, "a hole that no void claims is over"),
            ] {
                if !part.is_covered(covers) {
                    let open = leftover(part, covers);
                    let widest = open.iter().max_by(|a, b| a.area().total_cmp(&b.area()));
                    let at = widest.map(Convex::middle).unwrap_or_default();
                    let size: f64 = open.iter().map(Convex::area).sum();
                    return Err(no(format!(
                        "{what} ({:.3}, {:.3}) and {size:.4} m² of the footprint",
                        at.x, at.y
                    )));
                }
            }
        }
    }
    Ok(format!("{area:.2} m² of footprint covered"))
}

/// "Every such void belongs to a guest that satisfies H1 or a contact obligation of its own": those are obligations by
/// themselves; what is asked here is that the claimant owes one.
fn answered(ix: &Index, claim: &ClaimRow) -> Result<(), Fail> {
    let same = |a: InstId, b: InstId| ix.is_within(a, b) || ix.is_within(b, a);
    let (c, t) = (claim.claimant, claim.target);
    let related = ix.bundle.relations.iter().any(|r| {
        (same(r.subject, c) && same(r.object, t)) || (same(r.subject, t) && same(r.object, c))
    });
    let roofed = ix
        .bundle
        .roofs
        .iter()
        .flat_map(|r| &r.members)
        .any(|m| same(*m, c));
    if claim.face.is_some() || related || roofed {
        return Ok(());
    }
    Err(no(format!(
        "{} cut a hole in the roof and owes neither hosting nor contact for it",
        ix.name(c)
    )))
}

/// F2 for the roof rows whose first member is `main`.
pub fn closed(ix: &Index, table: &Table, main: InstId) -> Result<String, Fail> {
    covers_are_true(ix, ObligationClass::F2, &[main])?;
    table.names_only_contacts(ix, ObligationClass::F2, &[main])?;
    let rows = rows(ix, main);
    if rows.is_empty() {
        return Err(no(format!("{} has no roof row", ix.name(main))));
    }
    let (mut rakes, mut abutments) = (0usize, 0usize);
    for row in rows {
        let roof = Roof::read(ix, row)?;
        for e in &row.edges {
            match e.kind {
                EdgeKind::Gable | EdgeKind::High => {
                    rake(&roof, &Edge::read(&roof, e)?)?;
                    rakes += 1;
                }
                EdgeKind::Abut => {
                    abutment(&roof, &Edge::read(&roof, e)?)?;
                    abutments += 1;
                }
                EdgeKind::Eave | EdgeKind::Open => {}
            }
        }
        no_cliffs(&roof)?;
    }
    Ok(format!(
        "{rakes} rakes and {abutments} abutments closed, no cliffs"
    ))
}

/// A rake is closed where nothing is open directly below the underside: in elevation, the strip below it is covered by
/// what stands there. A wall or a glazing run stands under the edge; a mass may stand on either side of it.
fn rake(roof: &Roof, edge: &Edge) -> Result<(), Fail> {
    let ix = roof.ix;
    let listed = || edge.row.over.iter().chain(&edge.row.abuts);
    if let Err(at) = spans(
        edge.length,
        listed().map(|(a, b, _)| (*a, *b)).collect(),
        TOL,
    ) {
        return Err(no(format!(
            "{} is open: nothing is listed under it from {at:.3} m on",
            edge.name()
        )));
    }
    let inside = |p: V3| {
        let q = edge.elevation(p);
        V3::new(q.x, q.y, q.z - INSIDE)
    };
    let roofing: Vec<Convex> = roof
        .cells
        .iter()
        .map(|(_, row, cell)| section(row, cell, inside))
        .filter(|s| !s.is_flat())
        .collect();
    let mut strips: Vec<Convex> = Vec::new();
    for (i, shape) in roofing.iter().enumerate() {
        for (a, b) in around(shape.corners()) {
            // Counter-clockwise, the lower side runs to the right.
            if b.x - a.x <= T_IN {
                continue;
            }
            let down = V2::new(0.0, -STRIP);
            let mut below = vec![Convex::hull([a, b, a + down, b + down])];
            for (_, other) in roofing.iter().enumerate().filter(|(j, _)| *j != i) {
                below = below.iter().flat_map(|p| p.minus(other)).collect();
            }
            strips.extend(below);
        }
    }
    if let Err(at) = spans(
        edge.length,
        strips.iter().map(|s| s.extent(V2::new(1.0, 0.0))).collect(),
        TOL,
    ) {
        return Err(no(format!(
            "there is no roof over {} at {at:.3} m",
            edge.name()
        )));
    }
    let under = edge.row.over.iter().map(|r| (r, -TOL));
    let beside = edge.row.abuts.iter().map(|r| (r, -REACH));
    for ((s0, s1, member), from) in under.chain(beside) {
        let shadows: Vec<Convex> = ix
            .cells_of(*member)
            .iter()
            .map(|(_, row, cell)| slice(row, cell, |p| edge.elevation(p), from, REACH))
            .filter(|s| !s.is_flat())
            .collect();
        for strip in &strips {
            let part = band(strip, s0.max(0.0), s1.min(edge.length));
            if !part.is_covered(&shadows) {
                let open = leftover(&part, &shadows);
                let widest = open.iter().max_by(|a, b| a.area().total_cmp(&b.area()));
                let at = widest.map(Convex::middle).unwrap_or_default();
                return Err(no(format!(
                    "{} is open between {} and the roof at {:.3} m along it, {:.3} m up",
                    edge.name(),
                    ix.name(*member),
                    at.x,
                    at.y
                )));
            }
        }
    }
    Ok(())
}

/// Faces of cells on the vertical plane of an edge, looking along `side` times its inward direction, in elevation.
fn on_plane<'b>(
    edge: &Edge,
    cells: impl Iterator<Item = (&'b CellRow, &'b Cell3)>,
    side: f64,
) -> Vec<Convex> {
    let n = edge.inward.with_z(0.0) * side;
    cells
        .flat_map(|(row, cell)| faces(row, cell).collect::<Vec<_>>())
        .filter(|(p, corners)| {
            (p.n - n).length() <= 1.0e-6
                && corners.iter().all(|c| within(edge.t(c.xy()).abs(), TOL))
        })
        .map(|(_, corners)| {
            Convex::hull(corners.iter().map(|p| edge.elevation(*p)).map(|p| p.xy()))
        })
        .collect()
}

fn abutment(roof: &Roof, edge: &Edge) -> Result<(), Fail> {
    let own = || roof.cells.iter().map(|(_, r, c)| (*r, *c));
    let behind = on_plane(edge, own(), 1.0);
    let mut ends: Vec<Convex> = Vec::new();
    for face in on_plane(edge, own(), -1.0) {
        let mut open = vec![band(&face, 0.0, edge.length)];
        for b in &behind {
            open = open.iter().flat_map(|p| p.minus(b)).collect();
        }
        ends.extend(open);
    }
    if let Err(at) = spans(
        edge.length,
        ends.iter().map(|s| s.extent(V2::new(1.0, 0.0))).collect(),
        TOL,
    ) {
        return Err(no(format!(
            "the roof does not end on the plane of {} at {at:.3} m along it",
            edge.name()
        )));
    }
    let mut against = Vec::new();
    for (_, _, member) in &edge.row.abuts {
        let cells = roof.ix.cells_of(*member);
        against.extend(on_plane(edge, cells.iter().map(|(_, r, c)| (*r, *c)), 1.0));
    }
    for end in ends {
        if !end.is_covered(&against) {
            let open = leftover(&end, &against);
            let widest = open.iter().max_by(|a, b| a.area().total_cmp(&b.area()));
            let at = widest.map(Convex::middle).unwrap_or_default();
            return Err(no(format!(
                "the end of the roof on {} is not covered by what it abuts at {:.3} m along it, {:.3} m up",
                edge.name(),
                at.x,
                at.y
            )));
        }
    }
    Ok(())
}

/// No vertical piece of the skin inside the footprints joins the top surface to the underside, unless it is the side of a
/// void that is claimed or stands against a wall.
fn no_cliffs(roof: &Roof) -> Result<(), Fail> {
    let ix = roof.ix;
    let Some(body) = ix.bundle.bodies.get(roof.row.body as usize) else {
        return Err(no("the roof's row names no body".into()));
    };
    let mine: BTreeSet<usize> = roof
        .cells
        .iter()
        .filter_map(|(a, _, _)| match a {
            CellAddr::Body(_, k) => Some(*k as usize),
            _ => None,
        })
        .collect();
    let point = |i: u32| body.skin_verts.get(i as usize).map(|v| v.to_v3());
    let mut runs: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
    for (i, piece) in body.skin.iter().enumerate() {
        for e in around(&piece.ring) {
            runs.entry(e).or_default().push(i);
        }
    }
    let upright = |s: &SkinRow| s.normal.z.abs() <= 1.0e-6;
    let mut groups = Groups((0..body.skin.len()).collect());
    // Per piece: the edges at which it meets a piece that faces up over it, and one that faces down under it.
    let mut above: Vec<Vec<(V2, V2)>> = vec![Vec::new(); body.skin.len()];
    let mut below: Vec<Vec<(V2, V2)>> = vec![Vec::new(); body.skin.len()];
    for (i, piece) in body.skin.iter().enumerate() {
        if !upright(piece) || !mine.contains(&(piece.source.0 as usize)) {
            continue;
        }
        for (a, b) in around(&piece.ring) {
            let (Some(p), Some(q)) = (point(a), point(b)) else {
                continue;
            };
            // Counter-clockwise about the normal, the piece is to the left of each of its edges.
            let left = piece.normal.cross(q - p).z;
            for j in runs.get(&(b, a)).into_iter().flatten() {
                let Some(other) = body.skin.get(*j) else {
                    continue;
                };
                if same_direction(other.normal, piece.normal) {
                    groups.join(i, *j);
                } else if left < 0.0 && other.normal.z > 1.0e-6 {
                    if let Some(list) = above.get_mut(i) {
                        list.push((p.xy(), q.xy()));
                    }
                } else if left > 0.0 && other.normal.z < -1.0e-6 {
                    if let Some(list) = below.get_mut(i) {
                        list.push((p.xy(), q.xy()));
                    }
                }
            }
        }
    }
    let mut cliffs: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, piece) in body.skin.iter().enumerate() {
        if upright(piece) && mine.contains(&(piece.source.0 as usize)) {
            cliffs.entry(groups.root(i)).or_default().push(i);
        }
    }
    for members in cliffs.values() {
        let Some(first) = members.first().and_then(|i| body.skin.get(*i)) else {
            continue;
        };
        let Some(origin) = first.ring.first().and_then(|i| point(*i)) else {
            continue;
        };
        let side = first.normal.xy().perp();
        let s = |p: V2| side.dot(p - origin.xy());
        let ranges = |of: &[Vec<(V2, V2)>]| -> Vec<(f64, f64)> {
            members
                .iter()
                .filter_map(|i| of.get(*i))
                .flatten()
                .map(|(p, q)| (s(*p).min(s(*q)), s(*p).max(s(*q))))
                .collect()
        };
        for (a0, a1) in ranges(&above) {
            for (b0, b1) in ranges(&below) {
                let (s0, s1) = (a0.max(b0), a1.min(b1));
                let Some((s0, s1)) = inside_part(roof, origin.xy(), side, s0, s1) else {
                    continue;
                };
                if excused(roof, first.normal, origin, (s0, s1), members, body) {
                    continue;
                }
                let at = origin.xy() + side * (0.5 * (s0 + s1));
                return Err(no(format!(
                    "a vertical face inside the footprint joins the top of the roof to its underside at ({:.3}, {:.3}): a cliff {:.3} m long",
                    at.x,
                    at.y,
                    s1 - s0
                )));
            }
        }
    }
    Ok(())
}

/// The longest part of a plan segment that lies inside the footprints, if there is one.
fn inside_part(roof: &Roof, origin: V2, side: V2, s0: f64, s1: f64) -> Option<(f64, f64)> {
    let mut cuts = vec![s0, s1];
    for ring in &roof.row.footprints {
        for (p, q) in around(ring) {
            let (dp, dq) = (side.cross(p - origin), side.cross(q - origin));
            if dp * dq < 0.0 {
                cuts.push(side.dot(p + (q - p) * (dp / (dp - dq)) - origin));
            }
            cuts.push(side.dot(p - origin));
        }
    }
    cuts.retain(|c| *c >= s0 && *c <= s1);
    cuts.sort_by(f64::total_cmp);
    cuts.iter()
        .zip(cuts.iter().skip(1))
        .filter(|(a, b)| *b - *a > T_IN && roof.is_inside(origin + side * (0.5 * (*a + *b))))
        .map(|(a, b)| (*a, *b))
        .max_by(|p, q| (p.1 - p.0).total_cmp(&(q.1 - q.0)))
}

/// Whether the part of a vertical face is the side of a claimed void, or stands against the faces of wall cells.
fn excused(
    roof: &Roof,
    normal: V3,
    origin: V3,
    (s0, s1): (f64, f64),
    members: &[usize],
    body: &BodyRow,
) -> bool {
    let ix = roof.ix;
    let side = normal.xy().perp();
    let flat = |p: &V3| V2::new(side.dot((*p - origin).xy()), p.z - origin.z);
    let facing = |row: &CellRow, cell: &Cell3| -> Vec<Convex> {
        faces(row, cell)
            .filter(|(p, corners)| {
                (p.n + normal).length() <= 1.0e-6
                    && corners
                        .iter()
                        .all(|c| within(normal.dot(*c - origin).abs(), TOL))
            })
            .map(|(_, corners)| Convex::hull(corners.iter().map(flat)))
            .collect()
    };
    let mut covers = Vec::new();
    for (i, claim) in roof.voids() {
        for (row, cell) in claim
            .removed
            .iter()
            .zip(ix.removed.get(i).into_iter().flatten())
        {
            covers.extend(facing(row, cell));
        }
    }
    for (b, geometry) in ix.bundle.bodies.iter().zip(&ix.bodies) {
        for (row, cell) in b.cells.iter().zip(&geometry.cells) {
            if ix.class(row.inst) == "wall" {
                covers.extend(facing(row, cell));
            }
        }
    }
    members.iter().filter_map(|i| body.skin.get(*i)).all(|p| {
        let ring: Vec<V3> = p
            .ring
            .iter()
            .filter_map(|i| body.skin_verts.get(*i as usize))
            .map(|v| v.to_v3())
            .collect();
        band(&Convex::hull(ring.iter().map(flat)), s0, s1).is_covered(&covers)
    })
}

/// A member's top along a sub-range of an edge: plan polygons, each with the factor from its plan area to its own.
fn top(
    ix: &Index,
    edge: &Edge,
    member: InstId,
    (s0, s1): (f64, f64),
) -> Vec<(CellAddr, Convex, f64)> {
    let all = ix.cells_of(member);
    // A wall is one block with a run on every side: what stands under this edge is the run along it, not the ends of
    // the runs that leave it at its corners.
    let mut deep: BTreeMap<(InstId, u16), (f64, f64)> = BTreeMap::new();
    for (_, row, cell) in &all {
        let range = extent(
            edge.inward,
            &cell.pts.iter().map(|p| p.xy() - edge.a).collect::<Vec<_>>(),
        );
        let d = deep.entry((row.inst, row.part)).or_insert(range);
        *d = (d.0.min(range.0), d.1.max(range.1));
    }
    let near = |row: &CellRow| {
        deep.get(&(row.inst, row.part))
            .is_some_and(|(a, b)| *a >= -TOL && *b <= REACH)
    };
    let along = |shape: &Convex| {
        let base = edge.along.dot(edge.a);
        shape
            .clip(edge.along, base + s1)
            .clip(-edge.along, -(base + s0))
    };
    let some_near = all.iter().any(|(_, row, _)| near(row));
    let mut out = Vec::new();
    for (at, row, cell) in &all {
        if some_near && !near(row) {
            continue;
        }
        for (plane, corners) in faces(row, cell).filter(|(p, _)| p.n.z > 1.0e-6) {
            let mut face = along(&Convex::hull(corners.iter().map(|p| p.xy())));
            if !some_near {
                let base = edge.inward.dot(edge.a);
                face = face
                    .clip(edge.inward, base + REACH)
                    .clip(-edge.inward, -(base - TOL));
            }
            let mut open = vec![face];
            for (other, r, c) in &all {
                if other == at || c.bounds.hi[2] <= cell.bounds.lo[2] {
                    continue;
                }
                let shadow = plan(c);
                let both = shadow.intersect(&Convex::hull(corners.iter().map(|p| p.xy())));
                if both.is_flat() {
                    continue;
                }
                let here = both.middle();
                let (low, high) = heights(r, here);
                let z = crate::planes::height_at(&plane, here).unwrap_or(f64::INFINITY);
                if 0.5 * (low + high) > z {
                    open = open.iter().flat_map(|p| p.minus(&shadow)).collect();
                }
            }
            out.extend(
                open.into_iter()
                    .filter(|p| !p.is_flat())
                    .map(|p| (*at, p, 1.0 / plane.n.z)),
            );
        }
    }
    out
}

/// F3 for one member under the roof rows whose first member is `main`.
pub fn bears(ix: &Index, table: &Table, under: InstId, main: InstId) -> Result<String, Fail> {
    let mut found = None;
    let mut least = f64::INFINITY;
    for row in rows(ix, main) {
        let roof = Roof::read(ix, row)?;
        let cells = roof.addresses();
        let own = crate::contacts::cells_of(ix, under);
        let shown = table.stated(ix, ObligationClass::F3, &[under, main], &own, &cells)?;
        let mut all = None;
        for e in &row.edges {
            for (s0, s1, _) in e.over.iter().filter(|(_, _, m)| *m == under) {
                let edge = Edge::read(&roof, e)?;
                let range = (s0.max(0.0), s1.min(edge.length));
                let top = top(ix, &edge, under, range);
                let whole: f64 = top.iter().map(|(_, p, k)| p.area() * k).sum();
                if whole <= 0.0 {
                    return Err(no(format!(
                        "{} has no top under {} from {s0:.3} m to {s1:.3} m",
                        ix.name(under),
                        edge.name()
                    )));
                }
                let slack: f64 = top.iter().map(|(_, p, k)| p.perimeter() * k * T_IN).sum();
                let borne = |list: &[crate::contacts::Patch]| -> f64 {
                    let mut sum = 0.0;
                    for c in list.iter().filter(|c| c.is_surface()) {
                        let shadow = Convex::hull(c.corners.iter().map(|p| p.xy()));
                        let on = top.iter().filter(|(at, _, _)| *at == c.a || *at == c.b);
                        sum += on
                            .map(|(_, p, k)| p.intersect(&shadow).area() * k)
                            .sum::<f64>();
                    }
                    sum
                };
                let needed = 0.5 * whole - slack;
                let area = borne(&shown);
                if area < needed {
                    let list = all.get_or_insert_with(|| measured(ix, &own, &cells));
                    let truly = borne(list);
                    if truly >= needed {
                        found.get_or_insert(format!(
                            "{} bears the roof along {}, but no certificate shows the contact",
                            ix.name(under),
                            edge.name()
                        ));
                        continue;
                    }
                    return Err(no(format!(
                        "{} bears the roof along {} from {s0:.3} m to {s1:.3} m on {truly:.4} m² of a top of {whole:.4} m², less than half",
                        ix.name(under),
                        edge.name()
                    )));
                }
                least = least.min(area / whole);
            }
        }
    }
    match found {
        Some(why) => Err(Fail::Undecided(why)),
        None => Ok(format!(
            "bears on at least {:.0}% of its top",
            100.0 * least
        )),
    }
}
