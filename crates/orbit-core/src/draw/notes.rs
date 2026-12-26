//! Work package: Drawings. What is written on a view beside its lines (13.5): the tags of doors and windows, the names of
//! rooms, the marks of sections on plans, elevation marks, and the title with its bar scale. `annotated` makes the finished
//! drawing: the lines of `view::draw`, these, and the dimensions of `dims`.
//!
//! A tag goes to the nearest place beside its opening that is clear of what is drawn already; the sizes here are of paper.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{FRAC_PI_4, TAU};

use orbit_base::bundle::CellAddr;
use orbit_base::draw::{Drawing, Feature, Hatch, Pen, Prim2, TextAnchor, TextPart};
use orbit_base::units::{format_area, format_elev, UnitPolicy, UnitSystem};

use crate::draw::plan::points;
use crate::draw::poly2::Area;
use crate::draw::source::{DrawModel, DrawRoof};
use crate::draw::svg::{dims_on_paper, text_width_mm, TEXT_MM};
use crate::draw::symbol::paper;
use crate::draw::view::{draw, seen_points, View, ViewDef, ViewError, ViewKind};
use crate::draw::{author, dims, ground};
use crate::ids::{InstId, Sym};
use crate::kernel::poly::pairs;
use crate::num::{Rect2, T_IN, V2, V3};
use crate::units::round_int;

const HEADING_MM: f64 = 3.5;
/// The circle of a tag; a wider mark makes it larger.
const TAG_MM: f64 = 3.0;
/// From a wall to the middle of its tag, at the nearest.
const TAG_AWAY_MM: f64 = 4.5;
/// Between a drawing and what is written beyond it.
const CLEAR_MM: f64 = 4.0;
/// The longest a bar scale is drawn.
const BAR_MM: f64 = 60.0;
const BAR_PARTS: u32 = 4;

/// A view as it goes on a sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct Annotated {
    pub drawing: Drawing,
    /// `W-DIM-UNLOCATED`: what the dimensions of a plan could not locate.
    pub unlocated: Vec<InstId>,
    /// The author's dimensions of this view that it cannot show.
    pub undrawn: Vec<InstId>,
}

/// A view with all that is written on it. `set` holds the views of the whole set: a plan is marked with the sections that
/// cross it.
pub fn annotated(
    model: &DrawModel,
    def: &ViewDef,
    set: &[ViewDef],
    marks: &BTreeMap<InstId, Sym>,
    units: &UnitPolicy,
) -> Result<Annotated, ViewError> {
    let mut drawing = draw(model, def, units)?;
    let view = View::resolve(model, def, units)?;
    let ground = ground::line(model, def, &view, &drawing.prims);
    drawing.prims.extend(ground);
    let dims = dims::chains(model, def, &view, &drawing, units);
    let plan = drawing.prims.len();
    drawing.prims.extend(dims.prims);
    let (own, undrawn) = author::runs(model, def, &view);
    let own = author::draw(model, &view, &drawing, &own, units);
    drawing.prims.extend(own);
    drawing.prims.extend(ground::lots(model, def, &view, units));
    let heights = elevations(model, def, &view, &drawing, units);
    drawing.prims.extend(heights);
    let labels = spaces(model, def, &view, (&drawing, plan), units);
    drawing.prims.extend(labels);
    let tags = tags(model, &view, &drawing, marks);
    drawing.prims.extend(tags);
    drawing
        .prims
        .extend(view_marks(model, def, &view, &drawing, set, units));
    let name = title(model, def);
    drawing.prims.extend(under(def, &drawing, &name, units));
    Ok(Annotated {
        drawing,
        unlocated: dims.unlocated,
        undrawn,
    })
}

// ---- Paper ----

/// What a drawing covers on paper, in millimetres from where its extent's lower left corner stands: what the writers draw,
/// their texts and dimensions included.
pub fn paper_box(drawing: &Drawing) -> Rect2 {
    let corner = Rect2::from_points(drawing.projection.extent.iter().copied());
    let corner = if corner.is_empty() {
        V2::ZERO
    } else {
        corner.min
    };
    let mm = 1000.0 * drawing.scale;
    let mut all = covered_by(&drawing.prims, |p| (p - corner) * mm);
    let mut add = |pts: &mut dyn Iterator<Item = V2>| all = all.union(&Rect2::from_points(pts));
    for d in dims_on_paper(drawing, V2::ZERO) {
        let width = text_width_mm(&d.text, TEXT_MM);
        add(&mut d.lines.iter().chain(&d.ticks).flatten().copied());
        add(&mut d.leader.iter().flatten().copied());
        add(&mut text_box(d.at - d.reading * (width / 2.0), d.reading, width, TEXT_MM).into_iter());
    }
    all
}

/// What primitives cover on paper, but for their dimensions, given where on it a point of the view is.
fn covered_by(prims: &[Prim2], on: impl Fn(V2) -> V2) -> Rect2 {
    let mut all = Rect2::EMPTY;
    let mut add = |pts: &mut dyn Iterator<Item = V2>| all = all.union(&Rect2::from_points(pts));
    for p in prims {
        match p {
            Prim2::Dim { .. } => {}
            Prim2::Text {
                at,
                parts,
                height_mm,
                anchor,
                angle,
                ..
            } => {
                let along = V2::new(libm::cos(*angle), libm::sin(*angle));
                let width = text_width_mm(&literal(parts), *height_mm);
                let from = match anchor {
                    TextAnchor::Start => 0.0,
                    TextAnchor::Middle => -width / 2.0,
                    TextAnchor::End => -width,
                };
                add(&mut text_box(on(*at) + along * from, along, width, *height_mm).into_iter());
            }
            Prim2::Mark {
                at, value, label, ..
            } => {
                // As the writer draws it: the triangle, the line under the text and the text.
                let width = text_width_mm(&format!("{label} {}", value.text), TEXT_MM);
                let (lo, hi) = (V2::new(-3.0, 0.0), V2::new(4.0 + width, 2.0 + TEXT_MM));
                add(&mut [on(*at) + lo, on(*at) + hi].into_iter());
            }
            p => add(&mut points(p).into_iter().map(&on)),
        }
    }
    all
}

fn text_box(from: V2, along: V2, width: f64, height: f64) -> [V2; 4] {
    let (x, y) = (along * width, along.perp() * height);
    [from, from + x, from + x + y, from + y]
}

fn literal(parts: &[TextPart]) -> String {
    let text = parts.iter().map(|p| match p {
        TextPart::Lit(s) => s.as_str(),
        _ => "",
    });
    text.collect()
}

/// From paper, as `paper_box` measures it, to the view.
struct Sheetward {
    corner: V2,
    scale: f64,
}

impl Sheetward {
    fn of(drawing: &Drawing) -> Sheetward {
        let bounds = Rect2::from_points(drawing.projection.extent.iter().copied());
        Sheetward {
            corner: if bounds.is_empty() {
                V2::ZERO
            } else {
                bounds.min
            },
            scale: drawing.scale,
        }
    }

    fn view(&self, mm: V2) -> V2 {
        self.corner + V2::new(paper(mm.x, self.scale), paper(mm.y, self.scale))
    }
}

fn text(at: V2, words: &str, height_mm: f64, anchor: TextAnchor, src: InstId) -> Prim2 {
    Prim2::Text {
        at,
        parts: vec![TextPart::Lit(words.to_owned())],
        height_mm,
        anchor,
        angle: 0.0,
        src,
    }
}

// ---- Tags ----

/// The lines of primitives, in view coordinates, a text as one line through its middle.
fn strokes<'a>(prims: impl Iterator<Item = &'a Prim2>, scale: f64) -> Vec<(V2, V2)> {
    let mut out: Vec<(V2, V2)> = Vec::new();
    for p in prims {
        let open = |pts: &[V2]| pairs(pts).take(pts.len().saturating_sub(1)).collect();
        let found: Vec<(V2, V2)> = match p {
            Prim2::Line { a, b, .. } => vec![(*a, *b)],
            Prim2::Polyline {
                pts, closed: true, ..
            } => pairs(pts).collect(),
            Prim2::Polyline { pts, .. } => open(pts),
            Prim2::Arc { .. } => open(&points(p)),
            Prim2::Text {
                at,
                parts,
                height_mm,
                anchor: TextAnchor::Middle,
                angle,
                ..
            } => {
                let along = V2::new(libm::cos(*angle), libm::sin(*angle));
                let half = along * (paper(text_width_mm(&literal(parts), *height_mm), scale) / 2.0);
                let middle = *at + along.perp() * (paper(*height_mm, scale) / 2.0);
                vec![(middle - half, middle + half)]
            }
            _ => Vec::new(),
        };
        out.extend(found);
    }
    out
}

/// Every line of a drawing on which a tag would not be read, in view coordinates.
fn lines(drawing: &Drawing) -> Vec<(V2, V2)> {
    let mut out = strokes(drawing.prims.iter(), drawing.scale);
    let place = Sheetward::of(drawing);
    for d in dims_on_paper(drawing, V2::ZERO) {
        let mm = d.lines.iter().map(|[a, b]| (*a, *b));
        let half = d.reading * (text_width_mm(&d.text, TEXT_MM) / 2.0);
        let middle = d.at + d.reading.perp() * (TEXT_MM / 2.0);
        let mm = mm.chain([(middle - half, middle + half)]);
        out.extend(mm.map(|(a, b)| (place.view(a), place.view(b))));
    }
    out
}

fn distance(p: V2, (a, b): (V2, V2)) -> f64 {
    let d = b - a;
    let l = d.dot(d);
    let t = if l > 0.0 {
        ((p - a).dot(d) / l).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p - a - d * t).length()
}

/// "Each door, window, skylight and glazing run carries its mark in a tag beside its symbol." Section 13.5.
fn tags(
    model: &DrawModel,
    view: &View,
    drawing: &Drawing,
    marks: &BTreeMap<InstId, Sym>,
) -> Vec<Prim2> {
    let mm = |x: f64| paper(x, view.scale);
    let mut taken = lines(drawing);
    let mut out = Vec::new();
    let mut done: BTreeSet<InstId> = BTreeSet::new();
    for (inst, lo, hi) in &drawing.symbols {
        let Some(mark) = marks.get(inst).filter(|_| done.insert(*inst)) else {
            continue;
        };
        let radius = mm(TAG_MM.max(text_width_mm(mark, TEXT_MM) / 2.0 + 0.8));
        // The middle of each side it may stand at, and the way out from there.
        let opening = model.openings.iter().find(|o| o.inst == *inst);
        let places = match opening {
            Some(o) => {
                let (x, y) = (o.frame.x.xy(), o.frame.y.xy());
                let middle = o.frame.origin.xy() + x * (o.width / 2.0);
                // What leaves the wall on one side is the way the door opens: the tag is on the other.
                let drawn = drawing.prims.iter().filter(|p| src_of(p) == Some(*inst));
                let deep = drawn
                    .flat_map(points)
                    .map(|p| y.dot(p - middle))
                    .fold(0.0, f64::max);
                let out = (middle, -y);
                let inside = (middle + y * o.depth, y);
                if deep > o.depth + T_IN {
                    [out, inside]
                } else {
                    [inside, out]
                }
            }
            None => {
                let (middle, up) = ((*lo + *hi) * 0.5, V2::new(0.0, 1.0));
                let half = up * ((hi.y - lo.y) / 2.0);
                [(middle - half, -up), (middle + half, up)]
            }
        };
        let steps = (0..6).flat_map(|i| {
            places.into_iter().flat_map(move |(from, away)| {
                [0.0, 1.0, -1.0, 2.0, -2.0].map(move |j| {
                    let across = mm(4.0 * j);
                    from + away * mm(TAG_AWAY_MM + 2.0 * f64::from(i)) + away.perp() * across
                })
            })
        });
        let is_clear = |p: &V2| taken.iter().all(|l| distance(*p, *l) >= radius + mm(0.5));
        let mut steps = steps.peekable();
        let first = steps.peek().copied();
        let Some(at) = steps.find(is_clear).or(first) else {
            continue;
        };
        if !view.extent.holds(at) {
            continue;
        }
        let ring = Prim2::Arc {
            c: at,
            r: radius,
            from: 0.0,
            to: TAU,
            pen: Pen::Fine,
            src: *inst,
        };
        taken.extend(pairs(&points(&ring)));
        out.push(ring);
        let base = at - V2::new(0.0, mm(TEXT_MM / 2.0));
        out.push(text(base, mark, TEXT_MM, TextAnchor::Middle, *inst));
    }
    out
}

fn src_of(p: &Prim2) -> Option<InstId> {
    match p {
        Prim2::Line { src, .. } | Prim2::Polyline { src, .. } | Prim2::Arc { src, .. } => {
            Some(*src)
        }
        _ => None,
    }
}

/// Whether a line runs into a box.
fn enters((a, b): (V2, V2), r: &Rect2) -> bool {
    let d = b - a;
    let (mut from, mut to) = (0.0f64, 1.0f64);
    for (p, d, lo, hi) in [(a.x, d.x, r.min.x, r.max.x), (a.y, d.y, r.min.y, r.max.y)] {
        if d == 0.0 {
            if p < lo || p > hi {
                return false;
            }
        } else {
            let (s, t) = ((lo - p) / d, (hi - p) / d);
            (from, to) = (from.max(s.min(t)), to.min(s.max(t)));
        }
    }
    from <= to
}

fn meet((a, b): (V2, V2), (c, d): (V2, V2)) -> bool {
    let side = |p: V2, q: V2, r: V2| (q - p).perp().dot(r - p);
    side(a, b, c) * side(a, b, d) <= 0.0 && side(c, d, a) * side(c, d, b) <= 0.0
}

/// "Rooms carry their name and area" (13.5, 13.6): at the seed, or at the nearest place in the room where no line runs
/// through them. `dimensioned` is the drawing with its dimensions, of which the first `plan` primitives are the plan.
fn spaces(
    model: &DrawModel,
    def: &ViewDef,
    view: &View,
    (dimensioned, plan): (&Drawing, usize),
    units: &UnitPolicy,
) -> Vec<Prim2> {
    let ViewKind::Plan { level, .. } = def.kind else {
        return Vec::new();
    };
    let mm = |x: f64| paper(x, view.scale);
    let walls = strokes(dimensioned.prims.iter().take(plan), view.scale);
    let mut taken = lines(dimensioned);
    let mut out = Vec::new();
    for s in &model.spaces {
        let is_shown = s.level == level
            && !model.is_hidden(s.inst)
            && model.selects(&def.show, s.inst)
            && view.extent.holds(s.at);
        if !is_shown {
            continue;
        }
        let area = format_area(s.area, units);
        let half = text_width_mm(&s.label, HEADING_MM).max(text_width_mm(&area, TEXT_MM)) / 2.0;
        let covers = |at: V2| Rect2 {
            min: at - V2::new(mm(half + 1.0), mm(TEXT_MM + 3.0)),
            max: at + V2::new(mm(half + 1.0), mm(HEADING_MM + 1.0)),
        };
        let mut places: Vec<(i32, i32)> = (-10..=10)
            .flat_map(|x| (-10..=10).map(move |y| (x, y)))
            .collect();
        places.sort_by_key(|(x, y)| (x * x + y * y, *x, *y));
        let found = places
            .iter()
            .map(|(x, y)| s.at + V2::new(mm(2.0 * f64::from(*x)), mm(2.0 * f64::from(*y))))
            .find(|at| {
                let is_there = *at == s.at || !walls.iter().any(|l| meet(*l, (s.at, *at)));
                is_there && !taken.iter().any(|l| enters(*l, &covers(*at)))
            });
        let at = found.unwrap_or(s.at);
        let covered = covers(at);
        taken.push((covered.min, covered.max));
        let under = at - V2::new(0.0, mm(TEXT_MM + 2.0));
        let middle = TextAnchor::Middle;
        out.push(text(at, &s.label, HEADING_MM, middle, s.inst));
        out.push(text(under, &area, TEXT_MM, middle, s.inst));
    }
    out
}

/// The bounds of a view's extent.
fn frame_of(view: &View) -> Rect2 {
    Rect2::from_points(view.extent.path.iter().copied())
}

// ---- Heights ----

/// "Elevations and sections carry a `Mark` for each level, each plate and each ridge, with name and elevation." They stand
/// in a column to the right of the building, and one that would run into the one below it in a second column. A view with
/// an extent of its own has them beside what it shows of the building, and only those of the heights and roofs in it (13.2);
/// an automatic extent is that of the building, and leaves out no level that lies further off.
fn elevations(
    model: &DrawModel,
    def: &ViewDef,
    view: &View,
    drawing: &Drawing,
    units: &UnitPolicy,
) -> Vec<Prim2> {
    if !matches!(
        def.kind,
        ViewKind::Elevation { .. } | ViewKind::Section { .. }
    ) {
        return Vec::new();
    }
    let single = UnitPolicy {
        secondary: None,
        ..*units
    };
    let cells = model.bodies.iter().flat_map(|b| &b.cells);
    let (mut right, mut seen) = (f64::NEG_INFINITY, BTreeSet::new());
    for c in cells.filter(|c| view.shown.contains(&c.tag.inst) && !model.is_site(c.tag.inst)) {
        let points = seen_points(&view.projection, view.depth, c);
        let outer = dims::hull(points.iter().map(|p| [p.x, p.y]).collect());
        let shadow = Area {
            outer: outer.into_iter().map(|[x, y]| V2::new(x, y)).collect(),
            holes: Vec::new(),
        };
        for p in view.extent.clip(&shadow).iter().flat_map(|a| &a.outer) {
            right = right.max(p.x);
            seen.insert(c.tag.inst);
        }
    }
    // Clear of the author's dimensions beside it.
    let place = Sheetward::of(drawing);
    for d in dims_on_paper(drawing, V2::ZERO) {
        for p in d.lines.iter().flatten() {
            right = right.max(place.view(*p).x);
        }
    }
    if !right.is_finite() {
        return Vec::new();
    }
    let mut heights: Vec<(f64, u8, String, Option<Feature>)> = Vec::new();
    for (i, l) in model.levels.iter().enumerate() {
        let of = Feature::Datum(i as u32);
        heights.push((l.elev, 0, sentence(&l.name), Some(of)));
    }
    let is_detail = def.extent.is_some();
    let is_marked =
        |r: &&DrawRoof| view.shown.contains(&r.inst) && (!is_detail || seen.contains(&r.inst));
    for r in model.roofs.iter().filter(is_marked) {
        heights.push((r.plate, 1, "Plate".to_owned(), None));
        heights.extend(r.ridge.map(|z| (z, 2, "Ridge".to_owned(), None)));
    }
    let height = |z: f64| view.project(V3::new(0.0, 0.0, z)).y;
    let frame = frame_of(view);
    let of_frame = frame.min.y - T_IN..=frame.max.y + T_IN;
    heights.retain(|h| !is_detail || of_frame.contains(&height(h.0)));
    heights.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    // Two roofs may have one plate.
    heights.dedup_by(|b, a| a.2 == b.2 && (a.0 - b.0).abs() <= T_IN);

    let mm = |x: f64| paper(x, view.scale);
    // The top of the last mark in each column, and how wide the column is.
    let mut columns: Vec<(f64, f64)> = Vec::new();
    let mut placed = Vec::new();
    for (z, _, label, of) in heights {
        let y = height(z);
        let words = format!("{label} {}", format_elev(z, &single));
        let width = mm(text_width_mm(&words, TEXT_MM) + 8.0);
        let free = columns.iter().position(|(top, _)| *top <= y);
        let column = free.unwrap_or_else(|| {
            columns.push((y, 0.0));
            columns.len() - 1
        });
        if let Some(c) = columns.get_mut(column) {
            *c = (y + mm(TEXT_MM + 2.0), c.1.max(width));
        }
        placed.push((z, y, label, of, column));
    }
    placed
        .into_iter()
        .map(|(z, y, label, of, column)| {
            let before: f64 = columns.iter().take(column).map(|c| c.1).sum();
            let at = V2::new(right + mm(8.0) + before, y);
            let p = &view.projection;
            let here = p.origin + p.x * at.x + p.y * at.y;
            let of = of.or_else(|| vertex_at(model, view, z));
            let of = of.unwrap_or(Feature::Nominal(here, def.inst));
            let mut value = dims::printed(single.primary.quanta(z), &single.primary);
            value.text = format_elev(z, &single);
            Prim2::Mark {
                at,
                of,
                value,
                label,
                src: def.inst,
            }
        })
        .collect()
}

/// A corner of the building at a height.
fn vertex_at(model: &DrawModel, view: &View, z: f64) -> Option<Feature> {
    for (b, body) in model.bodies.iter().enumerate() {
        for (c, cell) in body.cells.iter().enumerate() {
            if !view.shown.contains(&cell.tag.inst) || model.is_site(cell.tag.inst) {
                continue;
            }
            let found = cell
                .verts
                .iter()
                .position(|v| (v.to_v3().z - z).abs() <= T_IN);
            if let Some(v) = found {
                return Some(Feature::Vertex(
                    CellAddr::Body(b as u32, c as u32),
                    v as u16,
                ));
            }
        }
    }
    None
}

// ---- Sections on plans ----

/// "Each section and elevation that crosses or faces a plan is marked on it with its name", clear of all that is drawn: a
/// section at each end of its line, by a stroke of the line, an arrow the way it looks and its letter; an elevation on the
/// side it looks at, by an arrow and the bearing it is titled by.
///
/// A section crosses a plan where the part of its plane that it draws, its line "carried on to the view's extent at both
/// ends" (13.2), runs through the extent of the plan; an elevation faces one when some of the plan's extent is in front of
/// its own.
fn view_marks(
    model: &DrawModel,
    def: &ViewDef,
    view: &View,
    drawing: &Drawing,
    set: &[ViewDef],
    units: &UnitPolicy,
) -> Vec<Prim2> {
    if !matches!(def.kind, ViewKind::Plan { .. }) {
        return Vec::new();
    }
    let mm = |x: f64| paper(x, view.scale);
    let place = Sheetward::of(drawing);
    let covered = paper_box(drawing);
    if covered.is_empty() {
        return Vec::new();
    }
    let mut covered = Rect2 {
        min: place.view(covered.min - V2::new(2.0, 2.0)),
        max: place.view(covered.max + V2::new(2.0, 2.0)),
    };
    if def.extent.is_some() {
        // A room without a line in it is still the building, which a section does not end in.
        let cells = model.bodies.iter().flat_map(|b| &b.cells);
        let building = cells
            .filter(|c| view.shown.contains(&c.tag.inst) && !model.is_site(c.tag.inst))
            .flat_map(|c| seen_points(&view.projection, None, c));
        let (all, frame) = (Rect2::from_points(building), frame_of(view));
        let part = Rect2 {
            min: V2::new(all.min.x.max(frame.min.x), all.min.y.max(frame.min.y)),
            max: V2::new(all.max.x.min(frame.max.x), all.max.y.min(frame.max.y)),
        };
        if !part.is_empty() {
            covered = covered.union(&part);
        }
    }
    let mut out: Vec<Prim2> = Vec::new();
    let mut written: Vec<Rect2> = Vec::new();
    let mut faced: Vec<(&str, V2)> = Vec::new();
    let on_paper = |p: V2| p * (1000.0 * view.scale);
    let apart = |a: &Rect2, b: &Rect2| {
        let gap = 2.0;
        let beside = a.max.x + gap < b.min.x || b.max.x + gap < a.min.x;
        beside || a.max.y + gap < b.min.y || b.max.y + gap < a.min.y
    };
    // Puts a mark on the way out of all that is drawn, and beyond the marks that are there already: two views may be cut
    // along one line.
    let mut put = |start: V2, u: V2, mark: &dyn Fn(V2) -> Vec<Prim2>| {
        let from = leaves(start, u, &covered);
        let tries = (0..100).map(|i| mark(start + u * (from + mm(2.0 * f64::from(i)))));
        let mut tries = tries.map(|prims| (covered_by(&prims, on_paper), prims));
        let is_clear = |(b, _): &(Rect2, Vec<Prim2>)| written.iter().all(|w| apart(w, b));
        if let Some((covers, prims)) = tries.find(is_clear) {
            written.push(covers);
            out.extend(prims);
        }
    };
    let arrow = |tip: V2, look: V2, src: InstId| {
        let wing = |side: f64| tip - look * mm(2.0) + look.perp() * (side * mm(1.0));
        Prim2::Region {
            outer: vec![tip, wing(1.0), wing(-1.0)],
            holes: Vec::new(),
            hatch: Hatch::Solid,
            src,
            poche: None,
        }
    };
    for s in set {
        // One that cannot be drawn is reported where it is.
        let Ok(of) = View::resolve(model, s, units) else {
            continue;
        };
        let frame = frame_of(&of);
        if frame.is_empty() {
            continue;
        }
        let (origin, right) = (of.projection.origin.xy(), of.projection.x.xy());
        let look = -of.projection.x.cross(of.projection.y).xy();
        match &s.kind {
            ViewKind::Elevation { .. } => {
                let across = view.extent.path.iter().map(|p| right.dot(*p - origin));
                let (lo, hi) = across.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
                    (lo.min(x), hi.max(x))
                });
                if lo >= frame.max.x - T_IN || hi <= frame.min.x + T_IN {
                    continue;
                }
                let name = bearing(look, model.document.north);
                // The mark says no more than this, so that a detail of an elevation has the one of the whole.
                let is_same = |(n, l): &(&str, V2)| *n == name && (*l - look).length() <= T_IN;
                if faced.iter().any(is_same) {
                    continue;
                }
                faced.push((name, look));
                // Beside the middle, where a section would be marked.
                let start = (covered.min + covered.max) * 0.5 + look.perp() * mm(20.0);
                put(start, -look, &|at| {
                    let tip = at - look * mm(1.0);
                    // The box of the name begins behind the arrow, whichever way that is.
                    let (w, h) = (text_width_mm(name, TEXT_MM) / 2.0, TEXT_MM / 2.0);
                    let away = 3.0 + w * look.x.abs() + h * look.y.abs();
                    let base = tip - look * mm(away) - V2::new(0.0, mm(h));
                    vec![
                        arrow(tip, look, s.inst),
                        text(base, name, TEXT_MM, TextAnchor::Middle, s.inst),
                    ]
                });
            }
            ViewKind::Section { .. } => {
                let line = [origin + right * frame.min.x, origin + right * frame.max.x];
                let inside = view.extent.clip_line(&line, false);
                let ends = inside.iter().flat_map(|(pts, _)| pts);
                let along = ends.map(|p| right.dot(*p - origin));
                let (lo, hi) = along.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
                    (lo.min(x), hi.max(x))
                });
                if hi <= lo {
                    continue;
                }
                let middle = origin + right * ((lo + hi) / 2.0);
                let letter = s.name.strip_prefix("section_").unwrap_or(&s.name);
                let letter = sentence(letter);
                for u in [-right, right] {
                    put(middle, u, &|inner| {
                        let outer = inner + u * mm(6.0);
                        let tip = outer + look * mm(4.0);
                        let line = |a, b| Prim2::Line {
                            a,
                            b,
                            pen: Pen::Outline,
                            src: s.inst,
                        };
                        let base = outer - look * mm(3.0) - V2::new(0.0, mm(HEADING_MM / 2.0));
                        vec![
                            line(inner, outer),
                            line(outer, tip),
                            arrow(tip, look, s.inst),
                            text(base, &letter, HEADING_MM, TextAnchor::Middle, s.inst),
                        ]
                    });
                }
            }
            _ => {}
        }
    }
    out
}

/// How far a line runs on from a point to be past a box: to where it leaves it, or, when it does not go through it, to
/// where all of it is behind.
fn leaves(start: V2, u: V2, r: &Rect2) -> f64 {
    let corners = [
        r.min,
        r.max,
        V2::new(r.min.x, r.max.y),
        V2::new(r.max.x, r.min.y),
    ];
    let past = corners.map(|c| u.dot(c - start));
    let (lo, hi) = past
        .iter()
        .fold((0.0f64, 0.0f64), |(lo, hi), t| (lo.min(*t), hi.max(*t)));
    if !enters((start + u * lo, start + u * hi), r) {
        return hi;
    }
    let axis = |p: f64, d: f64, lo: f64, hi: f64| match d {
        d if d > 1.0e-9 => (hi - p) / d,
        d if d < -1.0e-9 => (lo - p) / d,
        _ => f64::INFINITY,
    };
    let x = axis(start.x, u.x, r.min.x, r.max.x);
    let y = axis(start.y, u.y, r.min.y, r.max.y);
    x.min(y).max(0.0)
}

// ---- The title ----

/// A name as words: `plan_ground` is "Plan ground", `section_a` "Section A".
pub(crate) fn sentence(name: &str) -> String {
    let words = name.split(['_', ' ']).filter(|w| !w.is_empty());
    let words = words.enumerate().map(|(i, w)| {
        let mut letters = w.chars();
        match letters.next() {
            Some(c) if i == 0 || letters.as_str().is_empty() => {
                c.to_uppercase().chain(letters).collect()
            }
            _ => w.to_owned(),
        }
    });
    words.collect::<Vec<String>>().join(" ")
}

/// The side an elevation shows, by its true bearing: "the view direction turned by `document.north`, to the nearest of
/// eight". `north` is counter-clockwise from the top of the sheet.
fn bearing(facing: V2, north: f64) -> &'static str {
    let side = -facing;
    // Clockwise from true north.
    let angle = libm::atan2(side.x, side.y) + north;
    match round_int(angle / FRAC_PI_4).rem_euclid(8) {
        0 => "North",
        1 => "North-east",
        2 => "East",
        3 => "South-east",
        4 => "South",
        5 => "South-west",
        6 => "West",
        _ => "North-west",
    }
}

/// The title of a view: its name in words; the plan of a level by the name it has without a declaration is the level's, and
/// "an elevation is titled by its true bearing, whatever the block is called". Section 13.5.
pub fn title(model: &DrawModel, def: &ViewDef) -> String {
    match &def.kind {
        ViewKind::Elevation { facing, .. } => {
            format!("{} elevation", bearing(*facing, model.document.north))
        }
        ViewKind::Plan { level, .. } => {
            let level = model.name_of(*level);
            if *def.name == *format!("plan_{level}") {
                format!("{} plan", sentence(&level))
            } else {
                sentence(&def.name)
            }
        }
        _ => sentence(&def.name),
    }
}

/// A scale in the notation of a unit system: `1:50`, or `1/4" = 1'-0"` (13.8). An imperial scale that is no whole number of
/// sixty-fourths to the foot is given in inches to feet, and any other as its ratio.
pub fn scale_text(scale: f64, system: UnitSystem) -> String {
    let ratio = 1.0 / scale;
    let whole = |x: f64| {
        let n = round_int(x);
        ((x - n as f64).abs() <= 1.0e-6 * x.abs().max(1.0) && n > 0).then_some(n)
    };
    if system == UnitSystem::Imperial {
        if let Some(n) = whole(12.0 / ratio * 64.0) {
            let shift = n.trailing_zeros().min(6);
            let (n, den) = (n >> shift, 64 >> shift);
            let inches = match (n / den, n % den) {
                (0, part) => format!("{part}/{den}"),
                (i, 0) => i.to_string(),
                (i, part) => format!("{i} {part}/{den}"),
            };
            return format!("{inches}\" = 1'-0\"");
        }
        if let Some(feet) = whole(ratio / 12.0) {
            return format!("1\" = {feet}'-0\"");
        }
    }
    format!("1:{}", crate::draw::schedule::trimmed(ratio, 2))
}

/// The bar scale of a drawing scale: the length of one of its four parts in metres, and the numbers at its start, middle and
/// end.
fn bar(scale: f64, system: UnitSystem) -> (f64, [String; 3]) {
    let (unit, steps): (f64, &[f64]) = match system {
        UnitSystem::Metric => (
            1.0,
            &[0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 25.0, 50.0, 100.0],
        ),
        UnitSystem::Imperial => (
            0.3048,
            &[0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0],
        ),
    };
    let fits = |s: &&f64| **s * unit * f64::from(BAR_PARTS) * 1000.0 * scale <= BAR_MM;
    let step = steps.iter().rev().find(fits).or(steps.first());
    let step = step.copied().unwrap_or(1.0);
    let number = |n: f64| crate::draw::schedule::trimmed(n * step, 2);
    let end = match system {
        UnitSystem::Metric => format!("{} m", number(4.0)),
        UnitSystem::Imperial => format!("{}'", number(4.0)),
    };
    (step * unit, ["0".to_owned(), number(2.0), end])
}

/// "Each view is titled beneath with its name, its scale and a bar scale."
fn under(def: &ViewDef, drawing: &Drawing, name: &str, units: &UnitPolicy) -> Vec<Prim2> {
    let covered = paper_box(drawing);
    let place = Sheetward::of(drawing);
    let src = def.inst;
    let from = if covered.is_empty() {
        V2::ZERO
    } else {
        V2::new(covered.min.x, covered.min.y - CLEAR_MM)
    };
    let system = units.primary.system;
    let at = |x: f64, y: f64| place.view(from + V2::new(x, y));
    let scale = format!("Scale {}", scale_text(drawing.scale, system));
    let width = text_width_mm(name, HEADING_MM).max(text_width_mm(&scale, TEXT_MM));
    let mut out = vec![
        text(
            at(0.0, -HEADING_MM),
            name,
            HEADING_MM,
            TextAnchor::Start,
            src,
        ),
        Prim2::Line {
            a: at(0.0, -HEADING_MM - 1.5),
            b: at(width, -HEADING_MM - 1.5),
            pen: Pen::Outline,
            src,
        },
        text(
            at(0.0, -HEADING_MM - 5.5),
            &scale,
            TEXT_MM,
            TextAnchor::Start,
            src,
        ),
    ];
    let (part, numbers) = bar(drawing.scale, system);
    let (x, low, high) = (width + 8.0, -HEADING_MM - 5.5, -HEADING_MM - 4.0);
    let step = part * 1000.0 * drawing.scale;
    for i in 0..BAR_PARTS {
        let (a, b) = (x + step * f64::from(i), x + step * f64::from(i + 1));
        let ring = vec![at(a, low), at(b, low), at(b, high), at(a, high)];
        if i % 2 == 0 {
            out.push(Prim2::Region {
                outer: ring.clone(),
                holes: Vec::new(),
                hatch: Hatch::Solid,
                src,
                poche: None,
            });
        }
        out.push(Prim2::Polyline {
            pts: ring,
            closed: true,
            pen: Pen::Fine,
            src,
        });
    }
    for (i, n) in numbers.iter().enumerate() {
        let above = at(x + step * 2.0 * i as f64, high + 1.0);
        out.push(text(above, n, TEXT_MM, TextAnchor::Middle, src));
    }
    out
}
