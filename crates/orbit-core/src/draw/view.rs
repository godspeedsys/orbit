//! Work package: Drawings. Implements views, their frames, extents and scales, and `Model::drawing` (13.1, 13.2, 8.5).
//!
//! A `ViewDef` is a view as it is written; `View::resolve` works out from it and the model where every model point goes on
//! the drawing, what plane cuts, how far the drawing reaches and which instances are in it. Conventions:
//!
//! - The frame of a view is that of 5.2 for the plane whose normal points to the viewer: x to the viewer's right, and y up,
//!   or to plan north when one looks down.
//! - In a plan the view's coordinates are the model's x and y; in an elevation y is the elevation and x is measured from
//!   the model's origin; in a section y is the elevation and x is measured from the left end of the section line. A stated
//!   `extent` is read in these coordinates.

use std::collections::{BTreeMap, BTreeSet};

use orbit_base::draw::{Drawing, Projection};
use orbit_base::units::{UnitPolicy, UnitSystem};

use crate::draw::poly2::Extent;
use crate::draw::source::{DrawInst, DrawLevel, DrawModel};
use crate::draw::stroke::{drawn, merged, strokes_of, Stroke};
use crate::draw::{hlr, plan, section};
use crate::eval::Model;
use crate::ids::{InstId, KindRef, Sym};
use crate::kernel::poly::{clip_ring, plane_axes};
use crate::kernel::{Cell, PathError, SkinError};
use crate::num::{Aabb, Plane, Rect2, MIN_FEATURE, T_VTX, V2, V3};
use crate::value::{Path2, Selector};

/// How much an automatic extent is grown on every side (13.2).
pub const EXTENT_MARGIN: f64 = 2.0;

/// A view as the document has it, or as `default_views` makes it. A value that is not written is None.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewDef {
    pub inst: InstId,
    pub name: Sym,
    pub kind: ViewKind,
    /// Paper over real: 1:50 is 0.02 (2.2).
    pub scale: Option<f64>,
    /// A closed path in the view's coordinates; None is `auto`.
    pub extent: Option<Path2>,
    pub show: Selector,
    pub see_through: bool,
    /// `dims: auto`; false is `none` (13.7). Of a plan only.
    pub dims: bool,
    /// None: by the document's module.
    pub measure: Option<Measure>,
}

/// What an opening is dimensioned to (13.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Measure {
    /// the jambs of its void
    Edges,
    Centres,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ViewKind {
    Plan {
        level: InstId,
        /// The height of the cut above the level; None: the level's.
        cut: Option<f64>,
        /// How far below the cut one sees; None: everything.
        depth: Option<f64>,
    },
    RoofPlan,
    SitePlan,
    Elevation {
        /// The direction one looks in: `facing north` shows the south side.
        facing: V2,
        site: ElevationSite,
    },
    Section {
        from: V2,
        to: V2,
        /// The side one looks to. The view is square to the line, so of the two directions square to it the nearer is
        /// meant.
        facing: V2,
        /// How far beyond the line one sees; None: everything.
        depth: Option<f64>,
        /// `site: cut`; false is `none`.
        site: bool,
    },
}

/// What an elevation shows of the site (13.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ElevationSite {
    /// The ground line where the building begins, and what lies beyond.
    #[default]
    Profile,
    /// All of it, as solids.
    Full,
    None,
}

/// Why a view cannot be drawn.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ViewError {
    #[error("the plan is of a level that the model does not have")]
    Level(InstId),
    #[error("the view looks in no direction")]
    Direction,
    #[error("the section line is no longer than the smallest feature a solid may have")]
    Line,
    #[error("the section looks along its own line, and has to look to one side of it")]
    AlongLine,
    #[error("a scale is a positive ratio of paper to real size")]
    Scale,
    #[error("the depth of a view is a positive length")]
    Depth,
    #[error("the cut of a plan is at a height that is no number")]
    Cut,
    #[error("the extent of the view: {0}")]
    Extent(PathError),
    /// `E-INTERNAL`: the skin of one material's part of a body.
    #[error("a body that is cut has no skin: {error}")]
    Skin { body: InstId, error: SkinError },
}

/// A view with everything resolved that depends on the model.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub projection: Projection,
    pub scale: f64,
    pub extent: Extent,
    /// The far limit: nothing further than this beyond the cut plane is seen.
    pub depth: Option<f64>,
    /// Plans: the elevation up to which what is over the cut is drawn dashed, the next storey level. None: the top of the
    /// model.
    pub above: Option<f64>,
    /// Elevations with `site: profile`: the plane through the nearest point of the building, its normal to the viewer. Site
    /// in front of it is left out, and its section is the ground line.
    pub profile: Option<Plane>,
    pub see_through: bool,
    /// The instances that built some cell and are in the view, and those that `show`, `hidden` or the view's `site` leave
    /// out.
    pub shown: BTreeSet<InstId>,
    pub omitted: Vec<InstId>,
}

impl ViewKind {
    /// The kind of block that makes such a view (8.5).
    pub fn name(&self) -> &'static str {
        match self {
            ViewKind::Plan { .. } => "plan",
            ViewKind::RoofPlan => "roof_plan",
            ViewKind::SitePlan => "site_plan",
            ViewKind::Elevation { .. } => "elevation",
            ViewKind::Section { .. } => "section",
        }
    }
}

impl ViewDef {
    /// A view with nothing written but what it is of.
    pub fn new(inst: InstId, name: &str, kind: ViewKind) -> ViewDef {
        ViewDef {
            inst,
            name: name.into(),
            kind,
            scale: None,
            extent: None,
            show: Selector::All,
            see_through: false,
            dims: true,
            measure: None,
        }
    }
}

/// The normal to the viewer of a view that looks along `facing`.
fn toward_viewer(facing: V2) -> Result<V3, ViewError> {
    let d = facing.normalized().ok_or(ViewError::Direction)?;
    // Adding zero takes the sign off a zero, so that no axis of a drawing prints as -0.
    Ok((-d).with_z(0.0) + V3::ZERO)
}

/// The origin and the cut of a view, and the normal to the viewer.
struct Stand {
    origin: V3,
    normal: V3,
    cut: Option<Plane>,
    depth: Option<f64>,
    above: Option<f64>,
}

impl ViewKind {
    fn stand(&self, model: &DrawModel) -> Result<Stand, ViewError> {
        let flat = Stand {
            origin: V3::ZERO,
            normal: V3::Z,
            cut: None,
            depth: None,
            above: None,
        };
        let far = |depth: &Option<f64>| match depth {
            Some(d) if !(d.is_finite() && *d > 0.0) => Err(ViewError::Depth),
            d => Ok(*d),
        };
        match self {
            ViewKind::RoofPlan | ViewKind::SitePlan => Ok(flat),
            ViewKind::Plan { level, cut, depth } => {
                let of = model.levels.iter().find(|l| l.inst == *level);
                let of = of.ok_or(ViewError::Level(*level))?;
                let z = of.elev + cut.unwrap_or(of.cut);
                if !z.is_finite() {
                    return Err(ViewError::Cut);
                }
                Ok(Stand {
                    origin: V3::new(0.0, 0.0, z),
                    cut: Some(Plane { n: V3::Z, d: z }),
                    depth: far(depth)?,
                    above: next_storey(&model.levels, of),
                    ..flat
                })
            }
            ViewKind::Elevation { facing, .. } => Ok(Stand {
                normal: toward_viewer(*facing)?,
                ..flat
            }),
            ViewKind::Section {
                from,
                to,
                facing,
                depth,
                ..
            } => {
                let facing = facing.normalized().ok_or(ViewError::Direction)?;
                let line = *to - *from;
                let along = line.normalized().filter(|_| line.length() >= MIN_FEATURE);
                let across = along.ok_or(ViewError::Line)?.perp();
                let side = across.dot(facing);
                if side.abs() < 1.0e-6 {
                    return Err(ViewError::AlongLine);
                }
                let normal = toward_viewer(if side > 0.0 { across } else { -across })?;
                let (x, _) = plane_axes(normal);
                let left = if x.xy().dot(line) > 0.0 { *from } else { *to };
                let origin = left.with_z(0.0);
                Ok(Stand {
                    origin,
                    normal,
                    cut: Some(Plane::through(origin, normal)),
                    depth: far(depth)?,
                    above: None,
                })
            }
        }
    }
}

/// The elevation of the next storey level above one, if there is any (4.1).
fn next_storey(levels: &[DrawLevel], of: &DrawLevel) -> Option<f64> {
    levels
        .iter()
        .filter(|l| l.storey && l.elev > of.elev)
        .map(|l| l.elev)
        .min_by(f64::total_cmp)
}

impl View {
    pub fn resolve(
        model: &DrawModel,
        def: &ViewDef,
        units: &UnitPolicy,
    ) -> Result<View, ViewError> {
        let stand = def.kind.stand(model)?;
        let (x, y) = plane_axes(stand.normal);
        let mut projection = Projection {
            origin: stand.origin,
            x,
            y: y + V3::ZERO,
            cut: stand.cut,
            extent: Vec::new(),
        };
        let scale = def.scale.unwrap_or(default_scale(units.primary.system));
        if !(scale.is_finite() && scale > 0.0) {
            return Err(ViewError::Scale);
        }

        let no_site = matches!(
            def.kind,
            ViewKind::Section { site: false, .. }
                | ViewKind::Elevation {
                    site: ElevationSite::None,
                    ..
                }
        );
        let built: BTreeSet<InstId> = model
            .bodies
            .iter()
            .flat_map(|b| &b.cells)
            .map(|c| c.tag.inst)
            .collect();
        let (shown, omitted): (BTreeSet<InstId>, BTreeSet<InstId>) =
            built.into_iter().partition(|i| {
                let site = no_site && model.is_site(*i);
                !site && !model.is_hidden(*i) && model.selects(&def.show, *i)
            });

        let building = |c: &Cell| shown.contains(&c.tag.inst) && !model.is_site(c.tag.inst);
        let extent = match &def.extent {
            Some(path) => Extent::of_path(path).map_err(ViewError::Extent)?,
            None => {
                let seen = |of: &dyn Fn(&Cell) -> bool| bounds(model, &projection, stand.depth, of);
                let lots = model.lots.iter().flat_map(|(_, outline)| outline);
                let lot = Rect2::from_points(lots.map(|p| project(&projection, p.with_z(0.0))));
                let of = match def.kind {
                    ViewKind::SitePlan => lot,
                    _ => seen(&building),
                };
                // A view of no building is a view of what there is.
                let of = if of.is_empty() {
                    seen(&|c| shown.contains(&c.tag.inst))
                } else {
                    of
                };
                let margin = V2::new(EXTENT_MARGIN, EXTENT_MARGIN);
                Extent::rect(&Rect2 {
                    min: of.min - margin,
                    max: of.max + margin,
                })
            }
        };
        projection.extent = extent.path.clone();

        let profile = match def.kind {
            ViewKind::Elevation {
                site: ElevationSite::Profile,
                ..
            } => {
                let cells = model.bodies.iter().flat_map(|b| &b.cells);
                let near = cells.filter(|c| building(c));
                near.map(|c| c.extent(stand.normal).1)
                    .max_by(f64::total_cmp)
                    .map(|d| Plane { n: stand.normal, d })
            }
            _ => None,
        };
        Ok(View {
            projection,
            scale,
            extent,
            depth: stand.depth,
            above: stand.above,
            profile,
            see_through: def.see_through,
            shown,
            omitted: omitted.into_iter().collect(),
        })
    }

    /// Where a model point is on the drawing.
    pub fn project(&self, p: V3) -> V2 {
        project(&self.projection, p)
    }
}

fn project(by: &Projection, p: V3) -> V2 {
    let v = p - by.origin;
    V2::new(v.dot(by.x), v.dot(by.y))
}

/// The points in view coordinates whose hull is a cell as the view sees it: in a section, the part beyond the plane, down
/// to the view's depth. A plan shows what is over its cut as well, so there a cell counts whole, and the plans of all levels
/// have one frame.
pub(crate) fn seen_points(by: &Projection, depth: Option<f64>, c: &Cell) -> Vec<V2> {
    let corner = |p: V3| project(by, p);
    let Some(plane) = by.cut.filter(|p| p.n.z == 0.0) else {
        return c.verts.iter().map(|v| corner(v.to_v3())).collect();
    };
    let beyond = |f| {
        let ring: Vec<V3> = c.ring(f).map(|v| v.to_v3()).collect();
        let ring = clip_ring(&ring, |p| plane.distance(p) - T_VTX);
        match depth {
            Some(d) => clip_ring(&ring, |p| -plane.distance(p) - d),
            None => ring,
        }
    };
    c.faces.iter().flat_map(beyond).map(corner).collect()
}

/// The bounds of some cells in view coordinates, as the view sees them.
fn bounds(
    model: &DrawModel,
    by: &Projection,
    depth: Option<f64>,
    of: &dyn Fn(&Cell) -> bool,
) -> Rect2 {
    let cells = model.bodies.iter().flat_map(|b| &b.cells);
    let points = cells
        .filter(|c| of(c))
        .flat_map(|c| seen_points(by, depth, c));
    Rect2::from_points(points)
}

/// The five pairs of scales that have a neighbour in the other system (13.8), metric then imperial, largest first: 1:20 and
/// 1/2", 1:50 and 1/4", 1:100 and 1/8" to the foot, 1:200 and 1 in to 20 ft, 1:500 and 1 in to 40 ft.
pub const SCALES: [(f64, f64); 5] = [
    (1.0 / 20.0, 1.0 / 24.0),
    (1.0 / 50.0, 1.0 / 48.0),
    (1.0 / 100.0, 1.0 / 96.0),
    (1.0 / 200.0, 1.0 / 240.0),
    (1.0 / 500.0, 1.0 / 480.0),
];

fn of_system((metric, imperial): (f64, f64), system: UnitSystem) -> f64 {
    match system {
        UnitSystem::Metric => metric,
        UnitSystem::Imperial => imperial,
    }
}

/// The scales a view that states none may be drawn at, the first one first: "at 1:50 (`1/4"`), stepping to 1:100, 1:200
/// and 1:500 (their imperial neighbours in an imperial document)". Section 13.8.
pub fn default_scales(system: UnitSystem) -> impl Iterator<Item = f64> {
    SCALES
        .into_iter()
        .skip(1)
        .map(move |pair| of_system(pair, system))
}

fn default_scale(system: UnitSystem) -> f64 {
    default_scales(system).next().unwrap_or(1.0 / 50.0)
}

/// The first default scale at which an extent fits the room there is on a sheet, in millimetres. None when it does not fit
/// at the smallest. Section 13.8.
pub fn scale_to_fit(size: V2, room_mm: V2, system: UnitSystem) -> Option<f64> {
    let fits = |s: &f64| size.x * 1000.0 * s <= room_mm.x && size.y * 1000.0 * s <= room_mm.y;
    default_scales(system).find(fits)
}

/// A scale in the notation of the other unit system: its neighbour, or itself when it has none. Section 13.8.
pub fn scale_in(scale: f64, system: UnitSystem) -> f64 {
    let same = |a: f64| (a / scale - 1.0).abs() < 1.0e-9;
    SCALES
        .into_iter()
        .find(|(metric, imperial)| same(*metric) || same(*imperial))
        .map_or(scale, |pair| of_system(pair, system))
}

/// `view.detail`: "`fine` at 1:25 and larger, `coarse` below 1:100, `medium` between". Section 13.5.
pub fn detail(scale: f64) -> &'static str {
    // 1:25 may be computed from two lengths.
    let at_least = |ratio: f64| scale * ratio >= 1.0 - 1.0e-9;
    if at_least(25.0) {
        "fine"
    } else if at_least(100.0) {
        "medium"
    } else {
        "coarse"
    }
}

/// The views a document has without writing any (8.5), in the order they are drawn. `id` gives a default view its instance,
/// by name.
pub fn default_views(model: &DrawModel, id: impl Fn(&str) -> InstId) -> Vec<ViewDef> {
    let def = |name: &str, kind: ViewKind| ViewDef::new(id(name), name, kind);
    let mut storeys: Vec<&DrawLevel> = model.levels.iter().filter(|l| l.storey).collect();
    storeys.sort_by(|a, b| a.elev.total_cmp(&b.elev).then(a.name.cmp(&b.name)));
    let mut out: Vec<ViewDef> = storeys
        .iter()
        .map(|l| {
            let kind = ViewKind::Plan {
                level: l.inst,
                cut: None,
                depth: None,
            };
            def(&format!("plan_{}", l.name), kind)
        })
        .collect();
    out.push(def("roof_plan", ViewKind::RoofPlan));
    let (north, west) = (V2::new(0.0, 1.0), V2::new(-1.0, 0.0));
    for (side, facing) in [
        ("south", north),
        ("east", west),
        ("north", -north),
        ("west", -west),
    ] {
        let site = ElevationSite::default();
        let kind = ViewKind::Elevation { facing, site };
        out.push(def(&format!("elevation_{side}"), kind));
    }
    let cells = || model.bodies.iter().flat_map(|b| &b.cells);
    let over = |of: &dyn Fn(&&Cell) -> bool| {
        cells()
            .filter(|c| of(c) && !model.is_hidden(c.tag.inst))
            .fold(Aabb::EMPTY, |all, c| all.union(&c.aabb()))
    };
    let building = over(&|c| !model.is_site(c.tag.inst));
    let all = if building.is_empty() {
        over(&|_| true)
    } else {
        building
    };
    if !all.is_empty() {
        let (lo, hi, mid) = (all.min.xy(), all.max.xy(), all.center().xy());
        let section = |from, to, facing| ViewKind::Section {
            from,
            to,
            facing,
            depth: None,
            site: true,
        };
        let along_x = section(V2::new(lo.x, mid.y), V2::new(hi.x, mid.y), north);
        let along_y = section(V2::new(mid.x, lo.y), V2::new(mid.x, hi.y), west);
        out.push(def("section_a", along_x));
        out.push(def("section_b", along_y));
    }
    let terrain = |i: &DrawInst| matches!(&i.kind, KindRef::Builtin(k) if &**k == "terrain");
    if !model.lots.is_empty() || model.insts.values().any(terrain) {
        out.push(def("site_plan", ViewKind::SitePlan));
    }
    out
}

/// The default views with the declared ones: "a declared view with one of those names replaces that default; any other
/// declared view is added to the set". Section 8.5.
pub fn view_set(defaults: Vec<ViewDef>, declared: Vec<ViewDef>) -> Vec<ViewDef> {
    let mut added = Vec::new();
    let mut replaced: BTreeMap<Sym, ViewDef> = BTreeMap::new();
    for d in declared {
        if defaults.iter().any(|v| v.name == d.name) {
            replaced.insert(d.name.clone(), d);
        } else {
            added.push(d);
        }
    }
    let set = defaults
        .into_iter()
        .map(|v| replaced.remove(&v.name).unwrap_or(v));
    set.chain(added).collect()
}

/// One view of a model as the drawing IR, but for its dimensions, tags, marks and title. In the order they are drawn: what
/// is cut, regions first and then their outlines; what is seen, from the heaviest pen to the lightest, with what is over a
/// plan dashed; and the symbols.
pub fn draw(model: &DrawModel, def: &ViewDef, units: &UnitPolicy) -> Result<Drawing, ViewError> {
    let view = View::resolve(model, def, units)?;
    let placed = plan::symbols(model, def, &view, units)?;
    let replaced: BTreeSet<InstId> = placed.iter().flat_map(|p| p.parts.clone()).collect();
    let mut prims = section::draw(model, &view, &replaced)?;

    let mut marks = plan::crosses(model, def, &view);
    let frame = Rect2::from_points(view.extent.path.iter().copied());
    let scene = hlr::scene(model, &view, &replaced, |i| plan::is_drawn(model, def, i))?;
    let mut strokes = scene.strokes(&frame);
    strokes.extend(plan::above(model, &view, &replaced, &frame)?);
    if matches!(def.kind, ViewKind::RoofPlan | ViewKind::SitePlan) {
        strokes.extend(plan::wall_line(model, &view, &scene));
        marks.extend(plan::slopes(model, &view, &scene, units));
    }
    let mut symbols = Vec::new();
    for p in placed {
        let others = p.parts.into_iter().filter(|i| *i != p.inst);
        symbols.extend(
            std::iter::once(p.inst)
                .chain(others)
                .map(|i| (i, p.lo, p.hi)),
        );
        marks.extend(p.prims);
    }
    let fixed: Vec<Stroke> = strokes_of(&prims)
        .into_iter()
        .chain(strokes_of(&marks))
        .collect();
    prims.extend(drawn(merged(strokes, &fixed), &view.extent));
    prims.extend(marks);
    Ok(Drawing {
        view: def.inst,
        name: def.name.clone(),
        kind: def.kind.name().into(),
        scale: view.scale,
        units: *units,
        projection: view.projection,
        prims,
        symbols,
        omitted: view.omitted,
    })
}

impl Model {
    /// One view as the drawing IR, with its text formatted for a unit policy. Section 13.2.
    pub fn drawing(&self, view: InstId, units: &UnitPolicy) -> Drawing {
        todo!("Drawings: Model::drawing: fill a DrawModel and a ViewDef from the evaluated model and call draw")
    }
}
