//! Work package: Verification. Contact patches, the covers a certificate states, and C2: declared relations are real
//! (12.2, 12.3).
//!
//! A contact is a polygon within `TOL` of a face of each of two cells and inside both faces. The rows of the bundle are
//! checked against exactly that, and what they are worth is the part of the polygon that lies in both faces, not the area
//! they state. The checker can also measure a contact itself ([`touch`]): that is what tells a relation that is not real
//! from one the prover forgot to show.

use std::collections::{BTreeMap, BTreeSet};

use orbit_base::bundle::*;
use orbit_base::ids::InstId;
use orbit_base::num::{Plane, A_MIN, RES, TOL, T_IN, V2, V3};

use crate::bounds::Fail;
use crate::cells::{faces, least_overlap, mm, Cell3};
use crate::clip::{ring_is_convex, Convex};
use crate::index::Index;
use crate::planes::{within, Basis};
use crate::sweep::{pairs, Pair};

/// Two faces are back to back when their normals are opposite to within about 2.5 degrees. The distance test alone would
/// let the edge of a block that rests on a slope pass for a face.
const BACK_TO_BACK: f64 = -0.999;

/// Where two cells touch.
#[derive(Clone, Debug)]
pub struct Patch {
    pub a: CellAddr,
    pub b: CellAddr,
    /// the corners of the part that lies in both faces, counter-clockwise seen from outside `a`
    pub corners: Vec<V3>,
    pub area: f64,
    perimeter: f64,
}

impl Patch {
    /// Whether the patch is a surface and not a line: wider, on average, than `TOL`. Two blocks that touch along an edge
    /// only have a "contact" as wide as the tolerance and as long as the edge, which can exceed `A_MIN`.
    pub fn is_surface(&self) -> bool {
        2.0 * self.area > TOL * self.perimeter
    }

    /// Whether the patch alone makes a contact.
    pub fn holds(&self) -> bool {
        self.is_surface() && enough(self.area, self.perimeter)
    }
}

/// `area >= A_MIN` in the design's favour (12.5): less the strip the snap of the corners is worth, but never by more than a
/// tenth, or a long thin patch would need no area at all.
fn enough(area: f64, perimeter: f64) -> bool {
    area >= A_MIN - (perimeter * T_IN).min(0.1 * A_MIN)
}

struct Side {
    plane: Plane,
    basis: Basis,
    shape: Convex,
}

fn side(plane: Plane, corners: &[V3]) -> Option<Side> {
    let basis = Basis::of(plane.n, *corners.first()?);
    Some(Side {
        plane,
        shape: Convex::hull(corners.iter().map(|p| basis.project(*p))),
        basis,
    })
}

/// The part of `shape`, given in the basis of `a`, that lies in both faces, if it is within `TOL` of the plane of each.
fn common(shape: &Convex, a: &Side, b: &[V3], b_plane: &Plane) -> Option<Convex> {
    let other = Convex::hull(b.iter().map(|p| a.basis.project(*p)));
    let both = shape.intersect(&a.shape).intersect(&other);
    let near = |p: &V2| {
        let q = a.basis.lift(*p);
        within(a.plane.distance(q).abs(), TOL) && within(b_plane.distance(q).abs(), TOL)
    };
    (!both.is_flat() && both.corners().iter().all(near)).then_some(both)
}

fn patch(a: CellAddr, b: CellAddr, side: &Side, shape: &Convex) -> Patch {
    Patch {
        a,
        b,
        corners: shape
            .corners()
            .iter()
            .map(|p| side.basis.lift(*p))
            .collect(),
        area: shape.area(),
        perimeter: shape.perimeter(),
    }
}

/// The largest contact between two cells, measured from their faces.
pub fn touch(ix: &Index, a: CellAddr, b: CellAddr) -> Option<Patch> {
    let (ra, ga, rb, gb) = (ix.row(a)?, ix.cell(a)?, ix.row(b)?, ix.cell(b)?);
    let others: Vec<(Plane, Vec<V3>)> = faces(rb, gb).collect();
    let mut best: Option<Patch> = None;
    for (p, corners) in faces(ra, ga) {
        for (q, across) in &others {
            if p.n.dot(q.n) > BACK_TO_BACK {
                continue;
            }
            let Some(s) = side(p, &corners) else { continue };
            if let Some(both) = common(&s.shape, &s, across, q) {
                if best.as_ref().map_or(0.0, |b| b.area) < both.area() {
                    best = Some(patch(a, b, &s, &both));
                }
            }
        }
    }
    best
}

/// A row of the bundle's contact table, or what is wrong with it.
fn check_row(ix: &Index, row: &ContactRow) -> Result<Patch, String> {
    let (CellAddr::Body(..), CellAddr::Body(..)) = (row.a, row.b) else {
        return Err("a contact is between two final cells".into());
    };
    let geometry = |c| Some((ix.row(c)?, ix.cell(c)?));
    let (Some((ra, ga)), Some((rb, gb))) = (geometry(row.a), geometry(row.b)) else {
        return Err("it names a cell that does not exist".into());
    };
    if row.a == row.b || row.polygon.len() < 3 {
        return Err("it is not a polygon between two cells".into());
    }
    let points: Vec<V3> = row.polygon.iter().map(|p| p.to_v3()).collect();
    let basis = Basis::of(row.plane.n, points.first().copied().unwrap_or_default());
    let flat: Vec<V2> = points.iter().map(|p| basis.project(*p)).collect();
    if !points
        .iter()
        .all(|p| within(row.plane.distance(*p).abs(), TOL))
        || !ring_is_convex(&flat, T_IN)
    {
        return Err("its polygon is not convex and counter-clockwise in its plane".into());
    }
    // The faces of a cell that hold the polygon.
    let holding = |cell: &CellRow, geo: &Cell3| -> Vec<(Plane, Vec<V3>)> {
        faces(cell, geo)
            .filter(|(p, corners)| {
                p.n.dot(row.plane.n).abs() >= -BACK_TO_BACK
                    && side(*p, corners).is_some_and(|s| {
                        points.iter().all(|q| {
                            within(p.distance(*q).abs(), TOL)
                                && s.shape.contains(s.basis.project(*q), T_IN)
                        })
                    })
            })
            .collect()
    };
    let (on_a, on_b) = (holding(ra, ga), holding(rb, gb));
    if on_a.is_empty() || on_b.is_empty() {
        return Err("its polygon is not in a face of each cell".into());
    }
    for (p, corners) in &on_a {
        for (q, across) in on_b.iter().filter(|(q, _)| p.n.dot(q.n) <= BACK_TO_BACK) {
            let Some(s) = side(*p, corners) else { continue };
            let stated = Convex::hull(points.iter().map(|v| s.basis.project(*v)));
            if let Some(both) = common(&stated, &s, across, q) {
                return Ok(patch(row.a, row.b, &s, &both));
            }
        }
    }
    Err("the two faces it lies in are not back to back".into())
}

/// The bundle's contact table, checked.
pub struct Table {
    rows: Vec<Result<Patch, String>>,
}

impl Table {
    pub fn new(ix: &Index) -> Table {
        Table {
            rows: ix
                .bundle
                .contacts
                .iter()
                .map(|r| check_row(ix, r))
                .collect(),
        }
    }

    pub fn get(&self, row: u32) -> Option<&Result<Patch, String>> {
        self.rows.get(row as usize)
    }

    pub fn valid(&self) -> impl Iterator<Item = &Patch> {
        self.rows.iter().filter_map(|r| r.as_ref().ok())
    }

    /// Whether every row an obligation's certificates name is a contact, for a class that is decided without them.
    pub fn names_only_contacts(
        &self,
        ix: &Index,
        class: ObligationClass,
        subjects: &[InstId],
    ) -> Result<(), Fail> {
        self.stated(ix, class, subjects, &BTreeSet::new(), &BTreeSet::new())
            .map(|_| ())
    }

    /// The contacts an obligation's certificates name between a cell of `from` and a cell of `to`, one for each pair of
    /// cells: two convex cells touch in one polygon, so a second row for the pair would count the same surface twice. A
    /// named row that is not a contact spoils the certificate.
    pub fn stated(
        &self,
        ix: &Index,
        class: ObligationClass,
        subjects: &[InstId],
        from: &BTreeSet<CellAddr>,
        to: &BTreeSet<CellAddr>,
    ) -> Result<Vec<Patch>, Fail> {
        let mut out: BTreeMap<(CellAddr, CellAddr), Patch> = BTreeMap::new();
        for c in ix.certificates(class, subjects) {
            let Certificate::Contact(rows) = c else {
                continue;
            };
            for r in rows {
                match self.get(*r) {
                    Some(Ok(p)) => {
                        let across = (from.contains(&p.a) && to.contains(&p.b))
                            || (from.contains(&p.b) && to.contains(&p.a));
                        let key = (p.a.min(p.b), p.a.max(p.b));
                        if across && out.get(&key).map_or(0.0, |q| q.area) < p.area {
                            out.insert(key, p.clone());
                        }
                    }
                    Some(Err(why)) => {
                        return Err(Fail::Undecided(format!("contact {r} rejected: {why}")))
                    }
                    None => return Err(Fail::Undecided(format!("there is no contact {r}"))),
                }
            }
        }
        Ok(out.into_values().collect())
    }
}

/// Every contact between a cell of one set and a cell of the other, measured.
pub fn measured(ix: &Index, from: &BTreeSet<CellAddr>, to: &BTreeSet<CellAddr>) -> Vec<Patch> {
    let list: Vec<CellAddr> = from.iter().chain(to).copied().collect();
    let boxes: Vec<_> = list
        .iter()
        .filter_map(|a| ix.cell(*a).map(|c| c.bounds))
        .collect();
    pairs(&boxes)
        .into_iter()
        .filter(|Pair { a, b, .. }| (*a < from.len()) != (*b < from.len()))
        .filter_map(|Pair { a, b, .. }| touch(ix, *list.get(a)?, *list.get(b)?))
        .collect()
}

/// A cover a certificate states (12.1): every piece is convex and inside the surface it names. H1, F1 and F2 are decided
/// without one, so all that is asked of a stated cover is that it is true.
pub fn covers_are_true(
    ix: &Index,
    class: ObligationClass,
    subjects: &[InstId],
) -> Result<(), Fail> {
    for c in ix.certificates(class, subjects) {
        let Certificate::Cover(rows) = c else {
            continue;
        };
        for (surface, pieces) in rows {
            let found = match surface {
                Surface::Face(FaceAddr(cell, face)) => {
                    ix.row(*cell).zip(ix.cell(*cell)).and_then(|(row, geo)| {
                        let (plane, ring) = row.faces.get(usize::from(*face))?;
                        let corners: Vec<V3> = ring
                            .iter()
                            .filter_map(|i| geo.pts.get(usize::from(*i)).copied())
                            .collect();
                        Some((*row.planes.get(usize::from(*plane))?, corners))
                    })
                }
                Surface::Skin(body, piece) => ix.bundle.bodies.get(*body as usize).and_then(|b| {
                    let s = b.skin.get(*piece as usize)?;
                    let corners: Vec<V3> = s
                        .ring
                        .iter()
                        .filter_map(|i| b.skin_verts.get(*i as usize))
                        .map(|v| v.to_v3())
                        .collect();
                    Some((Plane::through(*corners.first()?, s.normal), corners))
                }),
            };
            let Some(s) = found.and_then(|(plane, corners)| side(plane, &corners)) else {
                return Err(Fail::Undecided(format!(
                    "a cover names no surface: {surface:?}"
                )));
            };
            for piece in pieces {
                let points: Vec<V3> = piece.iter().map(|p| p.to_v3()).collect();
                let flat: Vec<V2> = points.iter().map(|p| s.basis.project(*p)).collect();
                let ok = flat.len() >= 3
                    && points
                        .iter()
                        .all(|p| within(s.plane.distance(*p).abs(), TOL))
                    && ring_is_convex(&flat, T_IN)
                    && flat.iter().all(|p| s.shape.contains(*p, T_IN));
                if !ok {
                    return Err(Fail::Undecided(format!(
                        "a piece of a stated cover is not a convex part of {surface:?}"
                    )));
                }
            }
        }
    }
    Ok(())
}

/// The addresses of the final cells of an instance.
pub fn cells_of(ix: &Index, inst: InstId) -> BTreeSet<CellAddr> {
    ix.cells_of(inst).iter().map(|(a, _, _)| *a).collect()
}

fn body_of(a: CellAddr) -> Option<u32> {
    match a {
        CellAddr::Body(b, _) => Some(b),
        _ => None,
    }
}

/// How far apart two sets of cells are, along the best direction found for the nearest pair; negative when they overlap.
fn distance(ix: &Index, from: &BTreeSet<CellAddr>, to: &BTreeSet<CellAddr>) -> f64 {
    let mut candidates: Vec<(i64, CellAddr, CellAddr)> = Vec::new();
    for a in from {
        for b in to {
            if let (Some(p), Some(q)) = (ix.cell(*a), ix.cell(*b)) {
                candidates.push((p.bounds.gap(&q.bounds), *a, *b));
            }
        }
    }
    candidates.sort_unstable();
    let mut best = f64::INFINITY;
    for (gap, a, b) in candidates {
        if gap as f64 * RES >= best {
            break;
        }
        best = best.min(gap_between(ix, a, b));
    }
    best
}

fn gap_between(ix: &Index, a: CellAddr, b: CellAddr) -> f64 {
    match (ix.row(a), ix.cell(a), ix.row(b), ix.cell(b)) {
        (Some(ra), Some(ga), Some(rb), Some(gb)) => -least_overlap((ra, ga), (rb, gb)).0,
        _ => f64::NAN,
    }
}

/// C2 for one relation whose subject has cells.
pub fn relation_is_real(ix: &Index, table: &Table, r: &RelationRow) -> Result<String, Fail> {
    let word = format!("{:?}", r.kind).to_lowercase();
    let (subject, object) = (ix.name(r.subject), ix.name(r.object));
    let from = cells_of(ix, r.subject);
    let to: BTreeSet<CellAddr> = cells_of(ix, r.object).difference(&from).copied().collect();
    if to.is_empty() {
        // `on ground`: a level is a height and has nothing to touch.
        return if ix.kind(r.object).is_some_and(|k| !k.physical) {
            Ok(format!("{object} is no solid: no contact is owed"))
        } else {
            Err(Fail::Refuted(format!(
                "{subject} is declared `{word}` {object}, which has no cells"
            )))
        };
    }
    if r.clear > TOL {
        return is_clear(ix, r, &from, &to);
    }
    let same_body = |p: &Patch| body_of(p.a) == body_of(p.b);
    let worth = |list: &[Patch]| -> bool {
        let solid: Vec<&Patch> = list.iter().filter(|p| p.is_surface()).collect();
        enough(
            solid.iter().map(|p| p.area).sum(),
            solid.iter().map(|p| p.perimeter).sum(),
        )
    };
    let mut shown = table.stated(ix, ObligationClass::C2, &[r.subject, r.object], &from, &to)?;
    shown.retain(|p| !same_body(p));
    if worth(&shown) {
        let area: f64 = shown.iter().map(|p| p.area).sum();
        return Ok(format!("`{word}`: {:.1} cm² of contact", area * 1.0e4));
    }
    let found = measured(ix, &from, &to);
    // Members of one body share faces, which need no row of the contact table.
    let shared: Vec<Patch> = found.iter().filter(|p| same_body(p)).cloned().collect();
    if worth(&shared) {
        return Ok(format!("`{word}`: the two share faces of one body"));
    }
    if worth(&found) {
        return Err(Fail::Undecided(format!(
            "{subject} touches {object}, but no certificate shows the contact"
        )));
    }
    let apart = distance(ix, &from, &to);
    Err(Fail::Refuted(if apart > TOL {
        format!(
            "{subject} is declared `{word}` {object} but is {} clear of it",
            mm(apart)
        )
    } else {
        format!("{subject} is declared `{word}` {object} but touches it along less than 0.25 cm²")
    }))
}

/// A relation with `clear`: the passing block lies inside the hole made for it, that far from every cell of the other.
fn is_clear(
    ix: &Index,
    r: &RelationRow,
    from: &BTreeSet<CellAddr>,
    to: &BTreeSet<CellAddr>,
) -> Result<String, Fail> {
    let (subject, object) = (ix.name(r.subject), ix.name(r.object));
    let same = |a: InstId, b: InstId| ix.is_within(a, b) || ix.is_within(b, a);
    let cut = ix.bundle.claims.iter().any(|c| {
        !c.removed.is_empty()
            && ((same(c.claimant, r.subject) && same(c.target, r.object))
                || (same(c.claimant, r.object) && same(c.target, r.subject)))
    });
    if !cut {
        return Err(Fail::Refuted(format!(
            "{subject} and {object} are declared to pass with a clearance, but neither lost anything to the other"
        )));
    }
    for a in from {
        for b in to {
            let (Some(p), Some(q)) = (ix.cell(*a), ix.cell(*b)) else {
                continue;
            };
            if p.bounds.gap(&q.bounds) as f64 * RES >= r.clear {
                continue;
            }
            let gap = gap_between(ix, *a, *b);
            if !(gap >= r.clear - TOL) {
                return Err(Fail::Refuted(format!(
                    "{subject} is {} from {object}, and {} is declared",
                    mm(gap),
                    mm(r.clear)
                )));
            }
        }
    }
    Ok(format!("clear by {}", mm(r.clear)))
}
