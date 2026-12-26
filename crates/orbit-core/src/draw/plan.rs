//! Work package: Drawings. Implements the plan conventions (13.5): which kinds are drawn as their symbols and where, what
//! is drawn dashed over the cut, the cross of an opening in the floor, and the wall line and the slopes of a roof plan. The
//! symbols of the built-in kinds are in `symbol.rs`. Spaces on plans (13.6) are still to come.
//!
//! What stands for what (13.5, "symbols replace both the cut and the projection"):
//!
//! - On the plan of a level the instances that belong to its storey are drawn as their symbols (4.1). In a roof or a site
//!   plan, which are of no storey, an instance is when nothing is over the middle of it.
//! - The symbol of a defined kind stands for everything in the definition; that of a built-in kind for its own cells and
//!   for those of its parts that have no symbol of their own. So a stair's guard is still drawn beside the stair.
//! - The solids a symbol stands for are not drawn, but still hide what is under them: a skylight is no hole in the roof.

use std::collections::{BTreeMap, BTreeSet};

use orbit_base::draw::{Pen, Prim2, TextAnchor, TextPart};
use orbit_base::units::{format_area, format_elev, format_length, format_slope, UnitPolicy};

use crate::draw::hlr::{scene, Look, Role, Scene};
use crate::draw::poly2::{area, Area, Extent};
use crate::draw::source::{DrawInst, DrawModel};
use crate::draw::stroke::Stroke;
use crate::draw::symbol::{arrow, paper, TEXT_MM};
use crate::draw::view::{detail, View, ViewDef, ViewError, ViewKind};
use crate::ids::{InstId, KindRef};
use crate::kernel::poly::pairs;
use crate::kernel::{Region2, Solid};
use crate::kinds::ViewCx;
use crate::num::{Frame, Plane, Rect2, TOL, T_ON, V2, V3};
use crate::value::Path2;

/// An instance drawn as its symbol.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub inst: InstId,
    /// Every instance that has a cell the symbol stands for.
    pub parts: BTreeSet<InstId>,
    /// In view coordinates, inside the extent, and with its text formatted.
    pub prims: Vec<Prim2>,
    // The corners of what the symbol covers.
    pub lo: V2,
    pub hi: V2,
}

fn is_plan(kind: &ViewKind) -> bool {
    matches!(
        kind,
        ViewKind::Plan { .. } | ViewKind::RoofPlan | ViewKind::SitePlan
    )
}

/// The plan's own level.
fn level_of(kind: &ViewKind) -> Option<InstId> {
    match kind {
        ViewKind::Plan { level, .. } => Some(*level),
        _ => None,
    }
}

/// How the cells of an instance and its parts lie.
struct Reach {
    all: Rect2,
    low: f64,
    high: f64,
    crosses: bool,
}

/// By instance, the parts of each included.
fn reaches(model: &DrawModel, view: &View) -> BTreeMap<InstId, Reach> {
    let mut out: BTreeMap<InstId, Reach> = BTreeMap::new();
    for c in model.bodies.iter().flat_map(|b| &b.cells) {
        if !view.shown.contains(&c.tag.inst) {
            continue;
        }
        let (low, high) = c.extent(V3::Z);
        // The rule of a cut (5.3): what stands on the plane is cut by it, and what only reaches up to it is not.
        let crosses = |p: Plane| high > p.d + T_ON && low <= p.d + T_ON;
        let crosses = view.projection.cut.is_some_and(crosses);
        let plan = Rect2::from_points(c.verts.iter().map(|v| v.to_v3().xy()));
        for (id, _) in model.lineage(c.tag.inst) {
            let r = out.entry(id).or_insert(Reach {
                all: Rect2::EMPTY,
                low,
                high,
                crosses,
            });
            r.all = r.all.union(&plan);
            r.low = r.low.min(low);
            r.high = r.high.max(high);
            r.crosses |= crosses;
        }
    }
    out
}

/// `view.state` of 13.5: "`cut` when any of its cells crosses the plane, `below` or `above` when all lie on one side". One
/// with cells on both sides and none across is cut between them.
fn state(cut: Option<f64>, reach: Option<&Reach>, foot: f64) -> &'static str {
    let Some(z) = cut else { return "below" };
    let (low, high, crosses) = reach.map_or((foot, foot, false), |r| (r.low, r.high, r.crosses));
    if !crosses && high <= z + T_ON {
        "below"
    } else if !crosses && low > z + T_ON {
        "above"
    } else {
        "cut"
    }
}

/// The symbols of a view, in the order of their instances. None but a plan has any.
pub(crate) fn symbols(
    model: &DrawModel,
    def: &ViewDef,
    view: &View,
    units: &UnitPolicy,
) -> Result<Vec<Placed>, ViewError> {
    let Some(source) = model.symbols.filter(|_| is_plan(&def.kind)) else {
        return Ok(Vec::new());
    };
    let reach = reaches(model, view);
    let level = level_of(&def.kind);
    let from_above = match level {
        Some(_) => None,
        None => Some(scene(model, view, &BTreeSet::new(), |i| {
            is_drawn(model, def, i)
        })?),
    };
    let cut = view.projection.cut.map(|p| p.d);

    let mut found: BTreeMap<InstId, (Frame, Vec<Prim2>)> = BTreeMap::new();
    for (inst, about) in &model.insts {
        let is_shown = match reach.get(inst) {
            Some(_) => true,
            // A kind that is only a mark (9.4) builds no cells, and is shown or not by itself.
            None => !model.is_hidden(*inst) && model.selects(&def.show, *inst),
        };
        if !is_shown || !is_drawn(model, def, *inst) {
            continue;
        }
        let Some(frame) = source.frame(*inst) else {
            continue;
        };
        let here = match (level, &from_above) {
            (Some(l), _) => about.storeys.contains(&l),
            (None, Some(scene)) => {
                let r = reach.get(inst);
                let top = r.map_or(frame.origin, |r| r.all.center().with_z(r.high));
                let own = |i: InstId| model.lineage(i).any(|(id, _)| id == *inst);
                !scene.covers(top, |p| !own(p.inst))
            }
            (None, None) => false,
        };
        if !here {
            continue;
        }
        let cx = ViewCx {
            kind: def.kind.name().into(),
            scale: view.scale,
            detail: detail(view.scale).into(),
            state: state(cut, reach.get(inst), frame.origin.z).into(),
            level,
            cut,
        };
        if let Some(symbol) = source.symbol(*inst, &cx) {
            found.insert(*inst, (frame, symbol.prims));
        }
    }

    let is_defined = |i: &DrawInst| matches!(i.kind, KindRef::Defined(_));
    let mut parts: BTreeMap<InstId, BTreeSet<InstId>> = BTreeMap::new();
    for inst in &view.shown {
        let mut owner = None;
        for (id, about) in model.lineage(*inst) {
            if found.contains_key(&id) && (owner.is_none() || is_defined(about)) {
                owner = Some(id);
            }
        }
        if let Some(owner) = owner {
            parts.entry(owner).or_default().insert(*inst);
        }
    }
    let mut out = Vec::new();
    for (inst, (frame, prims)) in &found {
        let mut above = model.lineage(*inst).skip(1);
        if above.any(|(id, about)| found.contains_key(&id) && is_defined(about)) {
            continue;
        }
        let place = Place::new(view, frame, *inst);
        let prims: Vec<Prim2> = prims.iter().flat_map(|p| place.prim(p, units)).collect();
        let bounds = prims
            .iter()
            .fold(Rect2::EMPTY, |all, p| all.union(&bounds(p)));
        if bounds.is_empty() {
            // Out of the frame, or nothing at this scale. What it stands for is still not drawn.
            let at = view.project(frame.origin);
            let parts = parts.remove(inst).unwrap_or_default();
            out.push(Placed {
                inst: *inst,
                parts,
                prims: Vec::new(),
                lo: at,
                hi: at,
            });
            continue;
        }
        out.push(Placed {
            inst: *inst,
            parts: parts.remove(inst).unwrap_or_default(),
            prims,
            lo: bounds.min,
            hi: bounds.max,
        });
    }
    Ok(out)
}

/// Whether a view of this kind draws an instance at all. A roof plan is of the building: the site is the site plan's (13.2).
pub(crate) fn is_drawn(model: &DrawModel, def: &ViewDef, inst: InstId) -> bool {
    def.kind != ViewKind::RoofPlan || !model.is_site(inst)
}

/// The points that bound a primitive, whichever way one measures. Of a text, a dimension and a mark, which have a size on
/// paper, only where they are.
pub(crate) fn points(p: &Prim2) -> Vec<V2> {
    match p {
        Prim2::Line { a, b, .. } | Prim2::Dim { a, b, .. } => vec![*a, *b],
        Prim2::Polyline { pts, .. } => pts.clone(),
        Prim2::Region { outer, .. } => outer.clone(),
        Prim2::Arc { c, r, from, to, .. } => arc_points(*c, *r, *from, *to),
        Prim2::Text { at, .. } | Prim2::Mark { at, .. } => vec![*at],
    }
}

fn bounds(p: &Prim2) -> Rect2 {
    Rect2::from_points(points(p))
}

/// Points along an arc: its ends and every 5 degrees or less.
fn arc_points(c: V2, r: f64, from: f64, to: f64) -> Vec<V2> {
    let sweep = to - from;
    if !(sweep.is_finite() && r.is_finite()) {
        return Vec::new();
    }
    let turns = sweep.abs().min(std::f64::consts::TAU);
    let steps = (turns / 5.0f64.to_radians() - 1.0e-9).ceil().max(1.0) as u32;
    (0..=steps)
        .map(|i| from + sweep * f64::from(i) / f64::from(steps))
        .map(|t| c + V2::new(libm::cos(t), libm::sin(t)) * r)
        .collect()
}

/// Where a symbol goes on the drawing.
struct Place<'a> {
    view: &'a View,
    origin: V2,
    // where the symbol's axes point
    x: V2,
    y: V2,
    src: InstId,
}

impl Place<'_> {
    fn new<'a>(view: &'a View, frame: &Frame, src: InstId) -> Place<'a> {
        let flat = |v: V3| V2::new(v.dot(view.projection.x), v.dot(view.projection.y));
        Place {
            view,
            origin: view.project(frame.origin),
            x: flat(frame.x),
            y: flat(frame.y),
            src,
        }
    }

    fn vector(&self, v: V2) -> V2 {
        self.x * v.x + self.y * v.y
    }

    fn point(&self, p: V2) -> V2 {
        self.origin + self.vector(p)
    }

    fn points(&self, pts: &[V2]) -> Vec<V2> {
        pts.iter().map(|p| self.point(*p)).collect()
    }

    /// Whether a circle stays one: up the slope of a roof it does not.
    fn is_rigid(&self) -> bool {
        let unit = |v: V2| (v.dot(v) - 1.0).abs() < 1.0e-9;
        unit(self.x) && unit(self.y) && self.x.dot(self.y).abs() < 1.0e-9
    }

    fn line(&self, pts: &[V2], closed: bool, pen: Pen) -> Vec<Prim2> {
        let src = self.src;
        let clipped = self.view.extent.clip_line(pts, closed).into_iter();
        clipped
            .map(|(pts, closed)| match (pts.as_slice(), closed) {
                ([a, b], false) => Prim2::Line {
                    a: *a,
                    b: *b,
                    pen,
                    src,
                },
                _ => Prim2::Polyline {
                    pts,
                    closed,
                    pen,
                    src,
                },
            })
            .collect()
    }

    /// One primitive of a symbol where it belongs, less what is outside the extent. A symbol has no dimensions and no marks.
    fn prim(&self, p: &Prim2, units: &UnitPolicy) -> Vec<Prim2> {
        let src = self.src;
        match p {
            Prim2::Line { a, b, pen, .. } => {
                self.line(&[self.point(*a), self.point(*b)], false, *pen)
            }
            Prim2::Polyline {
                pts, closed, pen, ..
            } => self.line(&self.points(pts), *closed, *pen),
            Prim2::Arc {
                c,
                r,
                from,
                to,
                pen,
                ..
            } => {
                let pts = self.points(&arc_points(*c, *r, *from, *to));
                let clipped = self.line(&pts, false, *pen);
                let is_whole = pts.iter().all(|p| self.view.extent.holds(*p));
                if !(self.is_rigid() && is_whole) {
                    return clipped;
                }
                let turn = libm::atan2(self.x.y, self.x.x);
                // A mirror runs an arc the other way round, so its end comes first.
                let (from, to) = if self.x.cross(self.y) > 0.0 {
                    (turn + from, turn + to)
                } else {
                    (turn - to, turn - from)
                };
                vec![Prim2::Arc {
                    c: self.point(*c),
                    r: *r,
                    from,
                    to,
                    pen: *pen,
                    src,
                }]
            }
            Prim2::Region {
                outer,
                holes,
                hatch,
                ..
            } => {
                let ring = |r: &[V2], sign: f64| {
                    let mut r = self.points(r);
                    if area(&r) * sign < 0.0 {
                        r.reverse();
                    }
                    r
                };
                let whole = Area {
                    outer: ring(outer, 1.0),
                    holes: holes.iter().map(|h| ring(h, -1.0)).collect(),
                };
                let region = |a: Area| Prim2::Region {
                    outer: a.outer,
                    holes: a.holes,
                    hatch: *hatch,
                    src,
                    poche: None,
                };
                self.view
                    .extent
                    .clip(&whole)
                    .into_iter()
                    .map(region)
                    .collect()
            }
            Prim2::Text {
                at,
                parts,
                height_mm,
                anchor,
                angle,
                ..
            } => {
                let at = self.point(*at);
                let (angle, turned) =
                    readable(self.vector(V2::new(libm::cos(*angle), libm::sin(*angle))));
                let anchor = match (anchor, turned) {
                    (TextAnchor::Start, true) => TextAnchor::End,
                    (TextAnchor::End, true) => TextAnchor::Start,
                    (a, _) => *a,
                };
                let text = Prim2::Text {
                    at,
                    parts: parts.iter().map(|p| formatted(p, units)).collect(),
                    height_mm: *height_mm,
                    anchor,
                    angle,
                    src,
                };
                let inside = self.view.extent.holds(at);
                inside.then_some(text).into_iter().collect()
            }
            Prim2::Dim { .. } | Prim2::Mark { .. } => Vec::new(),
        }
    }
}

/// The angle of a text that runs in a direction, so that it reads from below or from the right, and whether it had to be
/// turned round for that.
pub(crate) fn readable(along: V2) -> (f64, bool) {
    let level = along.x.abs() <= 1.0e-6 * along.length();
    let turned = if level { along.y < 0.0 } else { along.x < 0.0 };
    let u = if turned { -along } else { along } + V2::ZERO;
    let angle = if level {
        std::f64::consts::FRAC_PI_2
    } else {
        libm::atan2(u.y, u.x)
    };
    (angle, turned)
}

/// "All of it is formatted in exactly one place, when a drawing is made for a unit policy" (13.1).
pub(crate) fn formatted(part: &TextPart, units: &UnitPolicy) -> TextPart {
    TextPart::Lit(match part {
        TextPart::Lit(s) => s.clone(),
        TextPart::Length(x) => format_length(*x, units),
        TextPart::Area(x) => format_area(*x, units),
        TextPart::Elev(x) => format_elev(*x, units),
        TextPart::Slope(x) => format_slope(*x, units),
    })
}

/// What is over the cut of a plan, dashed: "the kinds flagged `plan_above` between the cut and the next storey level (the
/// top of the model, for the highest)". Section 13.2.
///
/// It is what one sees looking up from the cut with nothing but those kinds there: the edge of the slab overhead with its
/// wells and openings, the eaves, the ridge and the valleys inside a roof, and a beam under the slab, which looking down
/// would be hidden by it.
pub(crate) fn above(
    model: &DrawModel,
    view: &View,
    symbols: &BTreeSet<InstId>,
    frame: &Rect2,
) -> Result<Vec<Stroke>, ViewError> {
    let Some(cut) = view.projection.cut.filter(|p| p.n == V3::Z) else {
        return Ok(Vec::new());
    };
    let look = Look {
        toward: -V3::Z,
        near: Some(cut.flipped()),
        near_site: Some(cut.flipped()),
        depth: view.above.map(|z| z - cut.d),
        ..Look::of(view)
    };
    if look.depth.is_some_and(|d| d <= 0.0) {
        return Ok(Vec::new());
    }
    let is_over = |i: InstId| model.lineage(i).any(|(_, about)| about.plan_above);
    let scene = Scene::new(model, look, view.see_through, |i| {
        let is_seen = view.shown.contains(&i) && !symbols.contains(&i) && is_over(i);
        is_seen.then_some(Role::Seen)
    })?;
    let mut strokes = scene.strokes(frame);
    strokes.iter_mut().for_each(|s| s.pen = Pen::Above);
    Ok(strokes)
}

/// "An opening in this level's own floor is outlined with a cross" (13.5). Its edges are drawn as those of the slab; this is
/// the cross, corner to corner of the rectangle round it, as far as it is in the opening.
pub(crate) fn crosses(model: &DrawModel, def: &ViewDef, view: &View) -> Vec<Prim2> {
    let Some(level) = level_of(&def.kind) else {
        return Vec::new();
    };
    let is_here = |host: InstId| {
        let own = |i: &DrawInst| i.storeys.contains(&level);
        model.insts.get(&host).is_some_and(own)
            && !model.is_hidden(host)
            && model.selects(&def.show, host)
    };
    let mut out = Vec::new();
    for o in model.floor_openings.iter().filter(|o| is_here(o.host)) {
        let outline: Vec<V2> = o
            .outline
            .iter()
            .map(|p| view.project(p.with_z(0.0)))
            .collect();
        let longest = pairs(&outline).max_by(|(a, b), (c, d)| {
            let (l, m) = ((*b - *a).length(), (*d - *c).length());
            // Equal to the eye is equal, and then the first one counts.
            if (l - m).abs() <= TOL {
                std::cmp::Ordering::Greater
            } else {
                l.total_cmp(&m)
            }
        });
        let Some(u) = longest.and_then(|(a, b)| (b - a).normalized()) else {
            continue;
        };
        let v = u.perp();
        let round = Rect2::from_points(outline.iter().map(|p| V2::new(u.dot(*p), v.dot(*p))));
        let at = |x: f64, y: f64| u * x + v * y;
        let (lo, hi) = (round.min, round.max);
        let path = Path2 {
            pts: outline,
            closed: true,
            ..Path2::default()
        };
        let Ok(inside) = Extent::of_path(&path) else {
            continue;
        };
        for line in [
            [at(lo.x, lo.y), at(hi.x, hi.y)],
            [at(lo.x, hi.y), at(hi.x, lo.y)],
        ] {
            let in_view = inside
                .clip_line(&line, false)
                .into_iter()
                .flat_map(|(pts, _)| view.extent.clip_line(&pts, false));
            out.extend(in_view.filter_map(|(pts, _)| {
                Some(Prim2::Line {
                    a: *pts.first()?,
                    b: *pts.last()?,
                    pen: Pen::Fine,
                    src: o.inst,
                })
            }));
        }
    }
    out
}

/// The classes of what makes the walls of a storey.
fn is_wall(model: &DrawModel, inst: InstId) -> bool {
    let of = |i: &DrawInst| matches!(&*i.class, "wall" | "glazing");
    model.insts.get(&inst).is_some_and(of)
}

/// "Wall line below dashed" of a roof plan (13.2): the outside of the walls of each storey, where a roof or a floor is over
/// it. It is taken from the walls as they were before anything was cut from them, so it runs on past doors and windows; and
/// with what they stand round filled in, so walls inside are not in it.
pub(crate) fn wall_line(model: &DrawModel, view: &View, scene: &Scene) -> Vec<Stroke> {
    let mut out = Vec::new();
    for level in model.levels.iter().filter(|l| l.storey) {
        let z = level.elev + level.cut;
        let plane = Plane { n: V3::Z, d: z };
        let mut walls = Region2::default();
        let mut src: Option<InstId> = None;
        for body in model.bodies {
            let cells: Vec<_> = body
                .shell
                .iter()
                .filter(|c| view.shown.contains(&c.tag.inst) && is_wall(model, c.tag.inst))
                .cloned()
                .collect();
            let of = Solid { cells }.section(&plane);
            if !of.pieces.is_empty() {
                src = src.into_iter().chain([body.id]).min();
                walls = walls.union(&of);
            }
        }
        let Some(src) = src else { continue };
        let filled = walls
            .outline()
            .into_iter()
            .map(|p| Path2 {
                holes: Vec::new(),
                ..p
            })
            .filter_map(|p| Region2::from_path(&p).ok())
            .fold(Region2::default(), |all, r| all.union(&r));
        for path in filled.outline() {
            for (a, b) in pairs(&path.pts) {
                let hidden = scene.hidden(a.with_z(z), b.with_z(z), |p| {
                    !p.site && !is_wall(model, p.inst)
                });
                let strokes = hidden.into_iter();
                out.extend(strokes.map(|(a, b)| Stroke::new(a, b, Pen::Hidden, src)));
            }
        }
    }
    out
}

/// The arrow on a slope, on paper.
const SLOPE_ARROW_MM: f64 = 10.0;

/// "Slope arrows with pitch" of a roof plan (13.2): one on each slope that is large enough for it, pointing down.
pub(crate) fn slopes(
    model: &DrawModel,
    view: &View,
    scene: &Scene,
    units: &UnitPolicy,
) -> Vec<Prim2> {
    let is_roof = |i: InstId| model.insts.get(&i).is_some_and(|i| &*i.class == "roof");
    let mm = |x: f64| paper(x, view.scale);
    let mut out = Vec::new();
    let mut bodies: Vec<_> = model.bodies.iter().collect();
    bodies.sort_by_key(|b| b.id);
    for body in bodies {
        let mut found: Vec<(V2, V2, f64)> = Vec::new();
        for face in body.skin.faces() {
            // The area in plan and the middle of each piece.
            let mut parts: Vec<(f64, V3)> = Vec::new();
            let mut normal = V3::Z;
            for p in face.iter().filter_map(|i| body.skin.pieces.get(*i)) {
                let inst = body.cells.get(p.source.0 as usize).map(|c| c.tag.inst);
                let is_seen = inst.is_some_and(|i| view.shown.contains(&i) && is_roof(i));
                let pts: Vec<V3> = p
                    .ring
                    .iter()
                    .filter_map(|v| body.skin.verts.get(*v as usize))
                    .map(|v| v.to_v3())
                    .collect();
                let Some(o) = pts.first().copied().filter(|_| is_seen) else {
                    continue;
                };
                normal = p.normal;
                for (a, b) in pairs(&pts) {
                    let size = (a - o).cross(b - o).z / 2.0;
                    parts.push((size, (o + a + b) / 3.0));
                }
            }
            let run = normal.xy().length();
            // A fascia is no slope, and a flat roof has none.
            if normal.z < 0.1 || run < 0.01 * normal.z {
                continue;
            }
            let size: f64 = parts.iter().map(|(s, _)| s).sum();
            if size < mm(SLOPE_ARROW_MM) * mm(SLOPE_ARROW_MM) {
                continue;
            }
            let sum = parts.iter().fold(V3::ZERO, |all, (s, m)| all + *m * *s);
            let middle = sum / size;
            if scene.covers(middle, |_| true) {
                continue;
            }
            let toward = V3::new(normal.x, normal.y, 0.0) / run;
            let p = &view.projection;
            let down = V2::new(toward.dot(p.x), toward.dot(p.y));
            found.push((view.project(middle), down, run / normal.z));
        }
        found.sort_by(|a, b| (a.0.x.total_cmp(&b.0.x)).then(a.0.y.total_cmp(&b.0.y)));
        for (at, down, slope) in found {
            let half = down * (mm(SLOPE_ARROW_MM) / 2.0);
            if ![at - half, at + half].iter().all(|p| view.extent.holds(*p)) {
                continue;
            }
            out.extend(arrow(
                &[at - half, at + half],
                view.scale,
                Pen::Fine,
                body.id,
            ));
            let (angle, turned) = readable(down);
            let up = if turned { -down.perp() } else { down.perp() };
            out.push(Prim2::Text {
                at: at + up * mm(1.5),
                parts: vec![formatted(&TextPart::Slope(slope), units)],
                height_mm: TEXT_MM,
                anchor: TextAnchor::Middle,
                angle,
                src: body.id,
            });
        }
    }
    out
}
