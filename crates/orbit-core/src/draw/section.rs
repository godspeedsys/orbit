//! Work package: Drawings. Implements section cuts and poche (13.3), the hatches of 13.5 and the ground line of 13.2.
//!
//! Two things come of a cut, and they are kept apart. The **poche** is what D1 checks: for each body and each of its
//! materials the regions in which the plane meets it, whole, whatever lies beside them. The **outlines** are what one
//! reads: the boundary of all that is of one material, with no line where two building bodies of that material touch, and
//! with one line, not two, where different materials do.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::FRAC_PI_4;

use orbit_base::draw::{Hatch, Pen, Prim2};

use crate::draw::poly2::{area, corners, nested, Area};
use crate::draw::source::{DrawMaterial, DrawModel};
use crate::draw::view::{View, ViewError};
use crate::ids::{InstId, MaterialId, Sym};
use crate::kernel::poly::pairs;
use crate::kernel::{skin_with, Cell};
use crate::num::{Plane, TOL, T_SEP, T_VTX, V2};

/// One region of a body of one material on the plane of a view.
#[derive(Clone, Debug, PartialEq)]
pub struct Poche {
    pub body: InstId,
    pub material: MaterialId,
    pub site: bool,
    /// Counter-clockwise, in view coordinates.
    pub outer: Vec<V2>,
    /// Clockwise.
    pub holes: Vec<Vec<V2>>,
}

/// A line round what is cut. The cut material is on its left.
#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    pub pts: Vec<V2>,
    pub closed: bool,
    pub material: MaterialId,
    /// The body it is of; where it runs round several, the one with the least id.
    pub src: InstId,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Cut {
    pub poche: Vec<Poche>,
    pub outlines: Vec<Outline>,
}

impl Poche {
    /// The area in square metres, less the holes.
    pub fn area(&self) -> f64 {
        area(&self.outer) + self.holes.iter().map(|h| area(h)).sum::<f64>()
    }
}

/// The hatch that `material { hatch: … }` names (8.1), as 13.5 draws it. None for a word that names none.
pub fn hatch_named(word: &str) -> Option<Hatch> {
    let lines = |angle: f64, gap_mm: f64| Hatch::Lines { angle, gap_mm };
    Some(match word {
        "none" => Hatch::None,
        "concrete" => Hatch::Dots,
        "brick" | "timber" => lines(FRAC_PI_4, 1.5),
        "stone" | "rubble" => Hatch::Cross { gap_mm: 2.0 },
        "earth" => lines(FRAC_PI_4, 3.0),
        "steel" => Hatch::Solid,
        "insulation" => lines(0.0, 1.0),
        "water" => Hatch::Dashes { gap_mm: 2.0 },
        _ => return None,
    })
}

/// A material that is drawn as one line where it is cut: glass, "none: one line" in the table of 8.1.
fn is_one_line(m: &DrawMaterial) -> bool {
    m.transparent && m.hatch == Hatch::None
}

/// All of one body that is of one material, on the plane, before the view's extent clips it.
struct Part {
    body: InstId,
    site: bool,
    material: MaterialId,
    name: Sym,
    one_line: bool,
    areas: Vec<Area>,
}

/// The regions of every shown body on a plane, by body and material. `symbols` are the instances that this view draws as a
/// symbol, which are not cut (13.5).
///
/// The parts are in an order that does not depend on that of the statements in the document: building before site, then by
/// body, then by the name of the material.
fn parts(
    model: &DrawModel,
    view: &View,
    plane: &Plane,
    symbols: &BTreeSet<InstId>,
    of: impl Fn(InstId) -> bool,
) -> Result<Vec<Part>, ViewError> {
    let mut out = Vec::new();
    for (b, body) in model.bodies.iter().enumerate() {
        let is_cut = |c: &Cell| {
            let inst = c.tag.inst;
            view.shown.contains(&inst) && !symbols.contains(&inst) && of(inst)
        };
        let mut by: BTreeMap<(bool, MaterialId), Vec<&Cell>> = BTreeMap::new();
        for (c, cell) in body.cells.iter().enumerate().filter(|(_, c)| is_cut(c)) {
            let key = (model.is_site(cell.tag.inst), model.material_of(b, c));
            by.entry(key).or_default().push(cell);
        }
        for ((site, material), cells) in by {
            let crosses = cells.iter().any(|c| {
                let (lo, hi) = c.extent(plane.n);
                lo - T_VTX <= plane.d && plane.d <= hi + T_VTX
            });
            if !crosses {
                continue;
            }
            // "A body whose cells have more than one material is sectioned per material" (5.4).
            let loops = if cells.len() == body.cells.len() {
                body.skin.cut(plane)
            } else {
                let cells: Vec<Cell> = cells.into_iter().cloned().collect();
                skin_with(&cells, |_| material)
                    .map_err(|error| ViewError::Skin {
                        body: body.id,
                        error,
                    })?
                    .cut(plane)
            };
            // `Skin::cut` measures in the frame of the plane from the world's origin.
            let p = &view.projection;
            let origin = V2::new(p.x.dot(p.origin), p.y.dot(p.origin));
            let loops: Vec<Vec<V2>> = loops
                .into_iter()
                .map(|l| {
                    let pts: Vec<V2> = l.pts.iter().map(|q| *q - origin + V2::ZERO).collect();
                    corners(&pts, true)
                })
                .filter(|l| !l.is_empty())
                .collect();
            let mut areas = nested(loops);
            areas.sort_by(|a, b| in_order(a.outer.first(), b.outer.first()));
            if areas.is_empty() {
                continue;
            }
            let about = model.material(material);
            out.push(Part {
                body: body.id,
                site,
                material,
                one_line: is_one_line(&about),
                name: about.name,
                areas,
            });
        }
    }
    out.sort_by(|a, b| {
        let key = |p: &Part| (p.site, p.body, p.name.clone(), p.material);
        key(a).cmp(&key(b))
    });
    Ok(out)
}

fn in_order(a: Option<&V2>, b: Option<&V2>) -> std::cmp::Ordering {
    let key = |p: Option<&V2>| p.map_or((f64::INFINITY, f64::INFINITY), |p| (p.x, p.y));
    let ((ax, ay), (bx, by)) = (key(a), key(b));
    ax.total_cmp(&bx).then(ay.total_cmp(&by))
}

/// What the view's own plane cuts, inside the view's extent. Nothing for a view without a cut. Section 13.3.
pub fn cut(model: &DrawModel, view: &View, symbols: &BTreeSet<InstId>) -> Result<Cut, ViewError> {
    let Some(plane) = view.projection.cut else {
        return Ok(Cut::default());
    };
    let parts = parts(model, view, &plane, symbols, |_| true)?;
    let mut poche = Vec::new();
    for part in &parts {
        for a in part.areas.iter().flat_map(|a| view.extent.clip(a)) {
            poche.push(Poche {
                body: part.body,
                material: part.material,
                site: part.site,
                outer: a.outer,
                holes: a.holes,
            });
        }
    }
    let mut lines = outlines(&parts, edges_of(&parts));
    lines.extend(centre_lines(&parts));
    Ok(Cut {
        poche,
        outlines: clipped(view, lines),
    })
}

/// The ground line of an elevation: the section of the site by the plane where the building begins, without its bottom,
/// which is where the model ends and not the ground. The underside of a ledge, with ground below it, is ground. Section
/// 13.2.
pub fn ground_line(model: &DrawModel, view: &View) -> Result<Vec<Outline>, ViewError> {
    let Some(plane) = view.profile else {
        return Ok(Vec::new());
    };
    let parts = parts(model, view, &plane, &BTreeSet::new(), |i| model.is_site(i))?;
    let mut edges = edges_of(&parts);
    hide_bottom(&mut edges);
    Ok(clipped(view, outlines(&parts, edges)))
}

/// The cut of a view, or its ground line, as primitives: the regions first, then the lines over them.
pub fn draw(
    model: &DrawModel,
    view: &View,
    symbols: &BTreeSet<InstId>,
) -> Result<Vec<Prim2>, ViewError> {
    let cut = cut(model, view, symbols)?;
    let ground = ground_line(model, view)?;
    let regions = cut.poche.into_iter().map(|p| {
        let about = model.material(p.material);
        Prim2::Region {
            outer: p.outer,
            holes: p.holes,
            hatch: about.hatch,
            src: p.body,
            poche: Some(about.name),
        }
    });
    let lines = cut.outlines.into_iter().chain(ground);
    let lines = lines.map(|l| Prim2::Polyline {
        pts: l.pts,
        closed: l.closed,
        pen: Pen::Cut,
        src: l.src,
    });
    Ok(regions.chain(lines).collect())
}

/// The parts of the lines inside the view's extent. Where the extent cuts a body there is no line: the body goes on.
fn clipped(view: &View, lines: Vec<Outline>) -> Vec<Outline> {
    let mut out: Vec<Outline> = lines
        .into_iter()
        .flat_map(|line| {
            let inside = view.extent.clip_line(&line.pts, line.closed);
            inside.into_iter().map(move |(pts, closed)| Outline {
                pts,
                closed,
                ..line
            })
        })
        .collect();
    out.sort_by(|a, b| (a.src.cmp(&b.src)).then(in_order(a.pts.first(), b.pts.first())));
    out
}

/// Cut glass: one line down the middle of the pane. A piece that is no pane, with more than four corners, keeps its
/// outline.
fn centre_lines(parts: &[Part]) -> Vec<Outline> {
    let mut out = Vec::new();
    for part in parts.iter().filter(|p| p.one_line) {
        for a in &part.areas {
            let line = |pts: Vec<V2>, closed: bool| Outline {
                pts,
                closed,
                material: part.material,
                src: part.body,
            };
            match a.outer.as_slice() {
                [p, q, r, s] if a.holes.is_empty() => {
                    let mid = |a: &V2, b: &V2| (*a + *b) / 2.0;
                    let one = vec![mid(p, q), mid(r, s)];
                    let other = vec![mid(q, r), mid(s, p)];
                    let length = |l: &[V2]| pairs(l).next().map_or(0.0, |(a, b)| (b - a).length());
                    let longer = if length(&one) >= length(&other) {
                        one
                    } else {
                        other
                    };
                    out.push(line(corners(&longer, false), false));
                }
                _ => {
                    out.push(line(a.outer.clone(), true));
                    out.extend(a.holes.iter().map(|h| line(h.clone(), true)));
                }
            }
        }
    }
    out
}

/// One edge of a region, with the material on its left.
struct Edge {
    a: V2,
    b: V2,
    along: V2,
    length: f64,
    part: usize,
    /// the edge after it in its loop
    next: usize,
    /// where no line is drawn, as distances from `a`
    hidden: Vec<(f64, f64)>,
}

/// A stretch of an edge that is drawn.
struct Stretch {
    edge: usize,
    a: V2,
    b: V2,
    /// it begins, or ends, where the edge does
    whole: (bool, bool),
}

/// The boundary of every region that gets an outline.
fn edges_of(parts: &[Part]) -> Vec<Edge> {
    let mut edges: Vec<Edge> = Vec::new();
    for (p, part) in parts.iter().enumerate().filter(|(_, p)| !p.one_line) {
        for ring in part
            .areas
            .iter()
            .flat_map(|a| std::iter::once(&a.outer).chain(&a.holes))
        {
            let first = edges.len();
            for (i, (a, b)) in pairs(ring).enumerate() {
                edges.push(Edge {
                    a,
                    b,
                    along: (b - a).normalized().unwrap_or(V2::ZERO),
                    length: (b - a).length(),
                    part: p,
                    next: first + (i + 1) % ring.len(),
                    hidden: Vec::new(),
                });
            }
        }
    }
    edges
}

/// How far an edge has to lean to have an upper or a lower side: the end of a terrain may be a snap off upright.
const LEANS: f64 = 1.0e-3;

/// Hides the stretches of the undersides that have no ground below them.
fn hide_bottom(edges: &mut [Edge]) {
    // An edge runs with the ground on its left: an underside to the right, and a surface to the left.
    let mut tops: Vec<(f64, f64, V2, V2)> = edges
        .iter()
        .filter(|e| e.along.x < -LEANS)
        .map(|e| (e.b.x, e.a.x, e.a, e.along))
        .collect();
    tops.sort_by(|s, t| s.0.total_cmp(&t.0));
    let height = |a: V2, along: V2, x: f64| a.y + along.y * ((x - a.x) / along.x);
    for e in edges.iter_mut().filter(|e| e.along.x > LEANS) {
        // Regions do not overlap, so a surface is under the whole of a stretch or under none of it. One that touches the
        // underside is under it: the line between the two is drawn once, as `hide_shared` decides.
        let mut over: Vec<(f64, f64)> = tops
            .iter()
            .take_while(|(left, ..)| *left < e.b.x)
            .map(|(left, right, a, along)| (left.max(e.a.x), right.min(e.b.x), *a, *along))
            .filter(|(from, to, a, along)| {
                let x = (from + to) / 2.0;
                to > from && height(*a, *along, x) <= height(e.a, e.along, x) + TOL
            })
            .map(|(from, to, ..)| (from, to))
            .collect();
        over.sort_by(|s, t| s.0.total_cmp(&t.0));
        let mut x = e.a.x;
        for (from, to) in over.into_iter().chain([(e.b.x, e.b.x)]) {
            if from > x + TOL {
                let at = |x: f64| ((x - e.a.x) / e.along.x).clamp(0.0, e.length);
                e.hidden.push((at(x), at(from)));
            }
            x = x.max(to);
        }
    }
}

/// "The outline is drawn with the `Cut` pen, except where two regions of the same material from different building bodies
/// share an edge: there no line is drawn. Shared stretches are found as intervals along a common line, with points within
/// `TOL` of the line on it." Section 13.3. Where regions that keep their line share one, the first of them draws it.
fn outlines(parts: &[Part], mut edges: Vec<Edge>) -> Vec<Outline> {
    hide_shared(parts, &mut edges);

    // By material, so that a line runs on from one body into the next of the same.
    let mut groups: BTreeMap<(bool, Sym, MaterialId), Vec<usize>> = BTreeMap::new();
    for (i, e) in edges.iter().enumerate() {
        if let Some(p) = parts.get(e.part) {
            let key = (p.site, p.name.clone(), p.material);
            groups.entry(key).or_default().push(i);
        }
    }
    groups
        .into_iter()
        .flat_map(|((_, _, material), of)| joined(parts, &edges, &of, material))
        .collect()
}

/// Marks the stretches that lie against another region.
fn hide_shared(parts: &[Part], edges: &mut [Edge]) {
    // Edges that may touch overlap in x; in order of their left ends, those to look at follow one another.
    let mut order: Vec<(f64, f64, usize)> = edges
        .iter()
        .enumerate()
        .map(|(i, e)| (e.a.x.min(e.b.x) - TOL, e.a.x.max(e.b.x) + TOL, i))
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
    let mut found: Vec<(usize, (f64, f64))> = Vec::new();
    for (k, (_, right, i)) in order.iter().enumerate() {
        for (_, _, j) in order.iter().skip(k + 1).take_while(|(l, _, _)| l <= right) {
            let (Some(e), Some(f)) = (edges.get(*i), edges.get(*j)) else {
                continue;
            };
            let (Some(p), Some(q)) = (parts.get(e.part), parts.get(f.part)) else {
                continue;
            };
            if e.part == f.part {
                continue;
            }
            let (Some(on_e), Some(on_f)) = (shared(e, f), shared(f, e)) else {
                continue;
            };
            // Site bodies never merge with anything.
            let one = p.material == q.material && p.body != q.body && !p.site && !q.site;
            if one || e.part > f.part {
                found.push((*i, on_e));
            }
            if one || f.part > e.part {
                found.push((*j, on_f));
            }
        }
    }
    for (i, stretch) in found {
        if let Some(e) = edges.get_mut(i) {
            e.hidden.push(stretch);
        }
    }
}

/// The stretch of `e` that `f` runs along the other way, as distances from the start of `e`.
fn shared(e: &Edge, f: &Edge) -> Option<(f64, f64)> {
    if e.along.dot(f.along) >= 0.0 {
        return None;
    }
    let place = |p: V2| (e.along.dot(p - e.a), e.along.cross(p - e.a));
    // `f` goes the other way, so its end comes first.
    let ((t0, off0), (t1, off1)) = (place(f.b), place(f.a));
    // The part of `f` that is within `TOL` of the line.
    let within = |to: f64| {
        let (lo, hi) = ((-to - off0) / (off1 - off0), (to - off0) / (off1 - off0));
        (lo.min(hi).max(0.0), lo.max(hi).min(1.0))
    };
    let (u0, u1) = match (off0.abs() <= TOL, off1.abs() <= TOL) {
        (true, true) => (0.0, 1.0),
        (false, false) if (off0 > 0.0) == (off1 > 0.0) => return None,
        _ => within(TOL),
    };
    let at = |u: f64| t0 + (t1 - t0) * u;
    let (from, to) = (at(u0).max(0.0), at(u1).min(e.length));
    // A line that crosses this one is near it for a moment, and is not on it.
    let runs_along = e.along.cross(f.along).abs() * (to - from) <= TOL;
    (to > from && runs_along).then_some((from, to))
}

/// What is left of an edge.
fn drawn(edge: usize, e: &Edge) -> Vec<Stretch> {
    if e.length <= 0.0 {
        return Vec::new();
    }
    let at = |t: f64| {
        if t <= 0.0 {
            e.a
        } else if t >= e.length {
            e.b
        } else {
            e.a + e.along * t
        }
    };
    let mut hidden = e.hidden.clone();
    hidden.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut out = Vec::new();
    let mut from = 0.0;
    for (lo, hi) in hidden.into_iter().chain([(e.length, e.length)]) {
        // What is left between two shared stretches, or beside one, has to be more than they are out of line.
        let untouched = from == 0.0 && lo == e.length;
        if lo - from > TOL || (untouched && lo > from) {
            out.push(Stretch {
                edge,
                a: at(from),
                b: at(lo),
                whole: (from == 0.0, lo == e.length),
            });
        }
        from = hi.max(from);
    }
    out
}

/// The drawn stretches of one material as lines, closed where they close. A stretch goes on into the next edge of its loop;
/// where that is hidden, into the edge of the other body that begins there.
fn joined(parts: &[Part], edges: &[Edge], of: &[usize], material: MaterialId) -> Vec<Outline> {
    let mut pieces: Vec<Stretch> = Vec::new();
    // The stretch that begins where an edge does, by edge.
    let mut heads: BTreeMap<usize, usize> = BTreeMap::new();
    for i in of {
        for s in edges.get(*i).map(|e| drawn(*i, e)).unwrap_or_default() {
            if s.whole.0 {
                heads.insert(*i, pieces.len());
            }
            pieces.push(s);
        }
    }
    let mut next: Vec<Option<usize>> = pieces
        .iter()
        .map(|s| {
            let after = edges.get(s.edge).filter(|_| s.whole.1)?.next;
            heads.get(&after).copied()
        })
        .collect();
    let mut led: Vec<bool> = vec![false; pieces.len()];
    for to in next.iter().flatten() {
        if let Some(slot) = led.get_mut(*to) {
            *slot = true;
        }
    }
    let direction = |s: &Stretch| edges.get(s.edge).map_or(V2::ZERO, |e| e.along);
    for (s, slot) in pieces.iter().zip(next.iter_mut()) {
        if slot.is_some() {
            continue;
        }
        let back = -direction(s);
        // Of several that begin here, the first one clockwise from the way back keeps the material on the left.
        let turn = |t: &Stretch| {
            let d = direction(t);
            let cw = libm::atan2(-back.cross(d), back.dot(d));
            if cw > 0.0 {
                cw
            } else {
                cw + std::f64::consts::TAU
            }
        };
        let free = pieces.iter().enumerate().filter(|(j, t)| {
            !led.get(*j).copied().unwrap_or(true) && (t.a - s.b).length() <= T_SEP
        });
        let best = free
            .min_by(|(i, t), (j, u)| turn(t).total_cmp(&turn(u)).then(i.cmp(j)))
            .map(|(j, _)| j);
        if let Some(j) = best {
            *slot = Some(j);
            if let Some(taken) = led.get_mut(j) {
                *taken = true;
            }
        }
    }

    // Lines that begin somewhere first, then those that go round.
    let begins = (0..pieces.len()).filter(|i| !led.get(*i).copied().unwrap_or(false));
    let order: Vec<usize> = begins.chain(0..pieces.len()).collect();
    let mut taken = vec![false; pieces.len()];
    let mut out = Vec::new();
    for first in order {
        if taken.get(first).copied().unwrap_or(true) {
            continue;
        }
        let mut pts: Vec<V2> = Vec::new();
        let mut src: Option<InstId> = None;
        let mut here = Some(first);
        let mut closed = false;
        while let Some(i) = here {
            match taken.get_mut(i) {
                Some(slot) if !*slot => *slot = true,
                _ => {
                    closed = i == first;
                    break;
                }
            }
            if let Some(s) = pieces.get(i) {
                if pts.last().is_none_or(|p| (*p - s.a).length() > T_SEP) {
                    pts.push(s.a);
                }
                pts.push(s.b);
                let body = edges.get(s.edge).and_then(|e| parts.get(e.part));
                src = src.into_iter().chain(body.map(|p| p.body)).min();
            }
            here = next.get(i).copied().flatten();
        }
        if closed && pts.len() > 1 {
            pts.pop();
        }
        let pts = corners(&pts, closed);
        let length: f64 = pts
            .iter()
            .zip(pts.iter().skip(1))
            .map(|(a, b)| (*b - *a).length())
            .sum();
        // The specks left where three bodies meet are no lines.
        if length > T_SEP {
            out.push(Outline {
                pts,
                closed,
                material,
                src: src.unwrap_or_default(),
            });
        }
    }
    out
}
