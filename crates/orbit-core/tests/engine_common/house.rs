//! Kinds that stand for those of a house until their packages register the real ones: just enough of each to show the engine
//! what it has to place, to top out and to keep apart. They follow the read sets of 3.2 as the real ones must.

use std::any::Any;
use std::sync::{Arc, OnceLock};

use orbit_core::diag::codes;
use orbit_core::draw::{Pen, Prim2};
use orbit_core::eval::{Anchor, Cx, Eval, Filter, HostForm, Local};
use orbit_core::ids::{InstId, KindRef, Sym};
use orbit_core::kernel::{Cell, ConvexRegion, Region2, Solid};
use orbit_core::kinds::{
    AnchorClass, AnchorName, AnchorSpec, BlockKind, CapMode, Catalog, ChildSpec, Covers, DefaultSpec, EdgeFaces, EdgeKind,
    Envelope, JointBand, KindSchema, LevelPlan, MemberSeg, OutputGroup, Part, PlanMember, PlanRole, PlanSolver, Rooms, RoofEdge,
    RoofFace, RoofLayout, RoofPart, RoofSolver, StubPlanSolver, StubRoofSolver, Symbol2, ViewCx,
};
use orbit_core::lang::parse_expr;
use orbit_core::num::{from_lattice, Frame, Plane, Rect2, V2, V3};
use orbit_core::types::Type;
use orbit_core::value::{Path2, Value};

use super::toys::{fresh, length, output, param, schema, word, words};

pub fn house() -> &'static Arc<Catalog> {
    static CAT: OnceLock<Arc<Catalog>> = OnceLock::new();
    CAT.get_or_init(|| furnished(Arc::new(Sheds)))
}

/// The same house with a catalogue that has no roof solver yet.
pub fn unroofed() -> &'static Arc<Catalog> {
    static CAT: OnceLock<Arc<Catalog>> = OnceLock::new();
    CAT.get_or_init(|| furnished(Arc::new(StubRoofSolver)))
}

fn furnished(roofs: Arc<dyn RoofSolver>) -> Arc<Catalog> {
    let mut cat = fresh();
    let kinds: Vec<Arc<dyn BlockKind>> = vec![
        Arc::new(Wall(wall("wall", "wall", "top", CapMode::Trim))),
        Arc::new(Wall(wall("glazing", "glazing", "head", CapMode::Resolve))),
        Arc::new(Column(column())),
        Arc::new(Floor(floor())),
        Arc::new(Roof(roof())),
        Arc::new(Window(window("window"))),
        Arc::new(Window(window("door"))),
        Arc::new(Window(window("opening"))),
        Arc::new(Stair(stair())),
        Arc::new(Beam(beam())),
        Arc::new(Survey(survey())),
        Arc::new(Fence(fence())),
        Arc::new(Ground(ground("terrain"))),
        Arc::new(Ground(ground("water"))),
        Arc::new(Camera(camera())),
        Arc::new(Lantern(lantern())),
    ];
    for k in kinds {
        cat.kinds.insert(k.schema().name.clone(), k);
    }
    cat.solvers.plan = Arc::new(Around);
    cat.solvers.roofs = roofs;
    Arc::new(cat)
}

fn or_auto(t: Type) -> Type {
    Type::Or(Box::new(t), vec!["auto".into()])
}

fn unset(name: &str, t: Type) -> orbit_core::kinds::ParamSpec {
    param(name, t, DefaultSpec::Auto)
}

fn auto(name: &str, t: Type) -> orbit_core::kinds::ParamSpec {
    param(name, or_auto(t), word("auto"))
}

fn faces(names: &[AnchorName]) -> Vec<AnchorSpec> {
    names.iter().map(|n| AnchorSpec { name: n.clone(), class: AnchorClass::Face, doc: "".into() }).collect()
}

fn fixed(name: &str, class: AnchorClass) -> AnchorSpec {
    AnchorSpec { name: AnchorName::Fixed(name.into()), class, doc: "".into() }
}

fn anchor_or(cx: &mut Cx, name: &str) -> Eval<Anchor> {
    match cx.standard_anchor(name)? {
        Some(a) => Ok(a),
        None => Err(cx.block(codes::E_ANCHOR, format!("no {name}"))),
    }
}

fn prism(cx: &mut Cx, pts: Vec<V2>, z: (f64, f64)) -> Eval<Part> {
    let path = Path2 { pts, closed: true, ..Path2::default() };
    let solid = Solid::prism(&path, z.0, z.1).unwrap();
    Ok(Part { solid, material: cx.material("body")?, role: "body".into(), piece: 0 })
}

fn corners(p: &[[i64; 2]]) -> Vec<V2> {
    p.iter().map(|p| V2::new(from_lattice(p[0]), from_lattice(p[1]))).collect()
}

fn region(pts: Vec<V2>) -> Region2 {
    Region2::from_path(&Path2 { pts, closed: true, ..Path2::default() }).unwrap()
}

macro_rules! common {
    () => {
        fn schema(&self) -> &KindSchema {
            &self.0
        }
        fn anchors(&self, cx: &mut Cx) -> Eval<Vec<Sym>> {
            let mut all = cx.standard_anchors()?;
            all.extend(self.0.anchors.iter().filter_map(|a| match &a.name {
                // The walls' `left` and `right` are among the standard ones when they are there.
                AnchorName::Fixed(n) if !matches!(&**n, "left" | "right") => Some(n.clone()),
                _ => None,
            }));
            Ok(all)
        }
    };
}

// ---- wall and glazing ----

/// `first` is the top of its first edge.
struct Wall(KindSchema);

fn wall(name: &str, class: &str, top: &str, under: CapMode) -> KindSchema {
    let mut s = schema(
        name,
        vec![
            unset("along", Type::Path),
            unset("from", Type::Point),
            unset("to", Type::Point),
            unset("within", Type::Path),
            param("thickness", Type::Length, length(0.2)),
            // The side of its line that it lies on.
            param("justify", words(&["left", "center", "right"]), word("left")),
            unset("height", Type::Length),
            auto(top, Type::Height),
            unset("first", Type::Height),
        ],
    );
    s.class = class.into();
    s.flags.plan = PlanRole::Encloses;
    s.auto_top = Some(top.into());
    s.under = under;
    s.anchors = faces(&[
        AnchorName::PerEdge,
        AnchorName::PerEdgeInside,
        AnchorName::Fixed("left".into()),
        AnchorName::Fixed("right".into()),
    ]);
    s
}

impl Wall {
    fn sides(cx: &mut Cx) -> Eval<(f64, f64)> {
        let t = cx.param::<f64>("thickness")?;
        Ok(match &*cx.param::<Sym>("justify")? {
            "left" => (t, 0.0),
            "right" => (0.0, t),
            _ => (t / 2.0, t / 2.0),
        })
    }

    fn strips(&self, cx: &mut Cx) -> Eval<Vec<MemberSeg>> {
        let me = cx.inst();
        let Some(e) = cx.edges_of(me)? else { return Ok(vec![]) };
        let frame = cx.plan_frame_of(me)?;
        let on = |p: V3| frame.point(p).xy();
        let n = if e.path.closed { e.path.pts.len() } else { e.path.pts.len() - 1 };
        let mut all = vec![];
        for i in 0..n {
            let (a, b) = (e.path.pts[i], e.path.pts[(i + 1) % e.path.pts.len()]);
            let d = (b - a).normalized().unwrap();
            // Square at every end: the corners of these walls overlap.
            let side = |p: V2, off: f64| on((p + d.perp() * off).with_z(0.0));
            let strip = vec![side(a, -e.right[i]), side(b, -e.right[i]), side(b, e.left[i]), side(a, e.left[i])];
            let top = match cx.param_opt::<Value>("first")? {
                Some(Value::Elev(z)) if i == 0 => Some(z),
                Some(Value::Length(h)) if i == 0 => Some(cx.base_of(me)? + h),
                _ => None,
            };
            all.push(MemberSeg {
                label: e.path.labels[i].clone(),
                a: on(a.with_z(0.0)),
                b: on(b.with_z(0.0)),
                left: e.left[i],
                right: e.right[i],
                top,
                strip,
            });
        }
        Ok(all)
    }
}

impl BlockKind for Wall {
    common!();
    fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Ok(vec![])
    }
    fn plan_extent(&self, cx: &mut Cx) -> Eval<Rect2> {
        let (l, r) = Wall::sides(cx)?;
        let Some(p) = cx.own_path()? else { return Ok(Rect2::EMPTY) };
        let n = if p.closed { p.pts.len() } else { p.pts.len() - 1 };
        let mut pts = vec![];
        for i in 0..n {
            let (a, b) = (p.pts[i], p.pts[(i + 1) % p.pts.len()]);
            let out = (b - a).normalized().unwrap().perp();
            pts.extend([a + out * l, a - out * r, b + out * l, b - out * r]);
        }
        Ok(Rect2::from_points(pts))
    }
    fn vertical(&self, cx: &mut Cx) -> Eval<(f64, Option<f64>)> {
        // `head` of a glazing is what `top` is of a wall.
        let (base, top) = cx.standard_vertical()?;
        let head = if &*self.0.name == "glazing" { cx.param_opt::<Value>("head")? } else { None };
        Ok(match head {
            Some(Value::Elev(z)) => (base, Some(z)),
            Some(Value::Length(h)) => (base, Some(base + h)),
            _ => (base, top),
        })
    }
    fn edges(&self, cx: &mut Cx) -> Eval<Option<EdgeFaces>> {
        let Some(path) = cx.own_path()? else { return Ok(None) };
        let n = path.pts.len();
        let (left, right) = Wall::sides(cx)?;
        let host = if &*self.0.name == "glazing" {
            // Mullions every metre.
            let d = (path.pts[1] - path.pts[0]).length();
            let bays = (0..=d.floor() as i64).map(|i| i as f64).collect();
            vec![HostForm::Framed { bays, depth: left + right, mullion: 0.05 }]
        } else {
            vec![]
        };
        Ok(Some(EdgeFaces { path, left: vec![left; n], right: vec![right; n], host }))
    }
    fn footprint(&self, cx: &mut Cx) -> Eval<Arc<Region2>> {
        let strips = self.strips_flat(cx)?;
        Ok(Arc::new(strips.into_iter().fold(Region2::default(), |all, s| all.union(&region(s)))))
    }
    fn member(&self, cx: &mut Cx) -> Eval<Option<PlanMember>> {
        let inst = cx.inst();
        let segs = self.strips(cx)?;
        let level = cx.level_under(inst)?;
        let (base, top) = cx.vertical_of(inst)?;
        Ok(Some(PlanMember { inst, role: PlanRole::Encloses, level, base, top, segs, mass: vec![] }))
    }
    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        anchor_or(cx, name)
    }
    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> {
        let me = cx.inst();
        let joints = cx.joints()?;
        let mut parts = vec![];
        for (i, strip) in self.mitred(cx)?.into_iter().enumerate() {
            let bands = &joints.segs[i];
            assert_eq!(bands.last().unwrap().z1, cx.top_of_seg(me, i as u32)?);
            let mut solid = Solid::default();
            let mut part = prism(cx, strip.clone(), (bands[0].z0, bands[0].z1))?;
            for b in bands {
                let mut band = prism(cx, strip.clone(), (b.z0, b.z1))?.solid;
                for (gap, _) in &b.gaps {
                    band = band.subtract_region(gap).0;
                }
                for (end, _) in b.start.iter().chain(&b.end) {
                    band = band.clip(&ConvexRegion { planes: vec![*end] });
                }
                solid.cells.extend(band.cells);
            }
            part.solid = solid;
            parts.push(Part { piece: i as u16, ..part });
        }
        Ok(Envelope { parts })
    }
}

impl Wall {
    /// The strips with their corners cut on the bisector, so that the segments of a path do not share any volume.
    fn mitred(&self, cx: &mut Cx) -> Eval<Vec<Vec<V2>>> {
        let me = cx.inst();
        let Some(e) = cx.edges_of(me)? else { return Ok(vec![]) };
        let frame = cx.plan_frame_of(me)?;
        let (pts, len) = (&e.path.pts, e.path.pts.len());
        let n = if e.path.closed { len } else { len - 1 };
        let out = |i: usize| (pts[(i + 1) % len] - pts[i % len]).normalized().unwrap().perp();
        // How far a point one metre to the left of both lines is from their corner.
        let corner = |i: usize| {
            let (before, after) = if e.path.closed { (i + len - 1, i) } else { (i.max(1) - 1, i.min(n - 1)) };
            let (a, b) = (out(before), out(after));
            (a + b) / (1.0 + a.dot(b))
        };
        let on = |i: usize, off: f64| frame.point((pts[i % len] + corner(i % len) * off).with_z(0.0)).xy();
        Ok((0..n).map(|i| vec![on(i, -e.right[i]), on(i + 1, -e.right[i]), on(i + 1, e.left[i]), on(i, e.left[i])]).collect())
    }

    /// The strips alone: a footprint reads no height, and so not `first`.
    fn strips_flat(&self, cx: &mut Cx) -> Eval<Vec<Vec<V2>>> {
        let me = cx.inst();
        let Some(e) = cx.edges_of(me)? else { return Ok(vec![]) };
        let frame = cx.plan_frame_of(me)?;
        let n = if e.path.closed { e.path.pts.len() } else { e.path.pts.len() - 1 };
        let one = |i: usize| {
            let (a, b) = (e.path.pts[i], e.path.pts[(i + 1) % e.path.pts.len()]);
            let out = (b - a).normalized().unwrap().perp();
            let on = |p: V2| frame.point(p.with_z(0.0)).xy();
            vec![on(a - out * e.right[i]), on(b - out * e.right[i]), on(b + out * e.left[i]), on(a + out * e.left[i])]
        };
        Ok((0..n).map(one).collect())
    }
}

// ---- column ----

/// A square one, 30 cm wide, with its middle at its origin.
struct Column(KindSchema);

fn column() -> KindSchema {
    let mut s = schema("column", vec![unset("height", Type::Length), auto("top", Type::Height)]);
    s.class = "object".into();
    s.auto_top = Some("top".into());
    s
}

impl BlockKind for Column {
    common!();
    fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Ok(vec![])
    }
    fn plan_extent(&self, _: &mut Cx) -> Eval<Rect2> {
        Ok(Rect2 { min: V2::new(-0.15, -0.15), max: V2::new(0.15, 0.15) })
    }
    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        anchor_or(cx, name)
    }
    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> {
        let me = cx.inst();
        let z = (cx.base_of(me)?, cx.top_of(me)?);
        let foot = cx.footprint_of(me)?;
        Ok(Envelope { parts: vec![prism(cx, corners(&foot.pieces[0]), z)?] })
    }
}

// ---- floor ----

/// Its top is at its level. Without an `outline` it covers the walls of the level below its underside.
struct Floor(KindSchema);

fn floor() -> KindSchema {
    let mut s = schema("floor", vec![auto("outline", Type::Path), param("thickness", Type::Length, length(0.25))]);
    s.class = "floor".into();
    s.flags.covers = Covers::All;
    s.outputs = vec![output("plan", Type::Path, 0, 2)];
    s
}

impl Floor {
    fn plan(&self, cx: &mut Cx) -> Eval<Arc<Path2>> {
        if let Some(p) = cx.param_opt::<Arc<Path2>>("outline")? {
            return Ok(p);
        }
        let me = cx.inst();
        let level = cx.level_under(me)?.unwrap();
        match cx.level_plan(level)?.floors.iter().find(|(i, _)| *i == me) {
            Some((_, p)) => Ok(p.clone()),
            None => Err(cx.block(codes::E_FLOOR_OUTLINE, "no walls round this floor".into())),
        }
    }
}

impl BlockKind for Floor {
    common!();
    fn outputs(&self, cx: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Ok(vec![("plan".into(), Value::Path(self.plan(cx)?))])
    }
    fn plan_extent(&self, cx: &mut Cx) -> Eval<Rect2> {
        match cx.own_outline("outline")? {
            Some(p) => Ok(Rect2::from_points(p.pts.iter().copied())),
            None => Ok(Rect2::from_points(self.plan(cx)?.pts.iter().copied())),
        }
    }
    fn vertical(&self, cx: &mut Cx) -> Eval<(f64, Option<f64>)> {
        let top = cx.standing()?;
        Ok((top - cx.param::<f64>("thickness")?, Some(top)))
    }
    fn footprint(&self, cx: &mut Cx) -> Eval<Arc<Region2>> {
        Ok(Arc::new(Region2::from_path(&*self.plan(cx)?).unwrap()))
    }
    fn soffit(&self, cx: &mut Cx, over: &Region2) -> Eval<Option<(f64, f64)>> {
        Ok(cx.standard_soffit(over)?.map(|(base, _)| (base, base)))
    }
    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        anchor_or(cx, name)
    }
    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> {
        let me = cx.inst();
        let z = (cx.base_of(me)?, cx.top_of(me)?);
        let foot = cx.footprint_of(me)?;
        Ok(Envelope { parts: vec![prism(cx, corners(&foot.pieces[0]), z)?] })
    }
}

/// The floor of a level without an outline of its own is the rectangle round the enclosing members that stand on it or below it: it
/// reads their footprints and what they state of their height, and nothing that is resolved.
struct Around;

impl PlanSolver for Around {
    fn level_plan(&self, cx: &mut Cx, level: InstId) -> Eval<LevelPlan> {
        let mut plan = LevelPlan { level, regions: vec![], floors: vec![], free_edges: vec![], interior: vec![] };
        let at = cx.base_of(level)?;
        let mut round = vec![];
        for m in cx.instances(&Filter { flag: Some("encloses".into()), ..Filter::default() })?.iter() {
            if cx.vertical_of(*m)?.0 < at + 1e-3 {
                let foot = cx.footprint_of(*m)?;
                round.extend(foot.pieces.iter().flat_map(|p| corners(p)));
            }
        }
        let floors = Filter { kind: Some(KindRef::Builtin("floor".into())), ..Filter::default() };
        for f in cx.instances(&floors)?.iter() {
            if cx.level_under(*f)? != Some(level) {
                continue;
            }
            let given = cx.param_of::<Arc<Path2>>(*f, "outline")?;
            let r = Rect2::from_points(round.iter().copied());
            let pts = vec![r.min, V2::new(r.max.x, r.min.y), r.max, V2::new(r.min.x, r.max.y)];
            let own = Path2 { pts, closed: true, fixed: vec![true; 4], labels: vec![None; 4], ..Path2::default() };
            if given.is_some() || !r.is_empty() {
                plan.floors.push((*f, given.unwrap_or(Arc::new(own))));
            }
        }
        Ok(plan)
    }
    fn rooms(&self, cx: &mut Cx, level: InstId) -> Eval<Rooms> {
        StubPlanSolver.rooms(cx, level)
    }
}

// ---- roof ----

/// `flat`, or `shed`: it rises by `rise` per metre along +x from its low edge.
struct Roof(KindSchema);

fn roof() -> KindSchema {
    let on = Type::List(Box::new(Type::Block(None)));
    let mut s = schema(
        "roof",
        vec![
            unset("on", on),
            unset("joins", Type::Block(None)),
            unset("outline", Type::Path),
            param("shape", words(&["flat", "shed"]), word("flat")),
            param("rise", Type::Number, DefaultSpec::Value(Value::Number(0.5))),
            param("thickness", Type::Length, length(0.3)),
        ],
    );
    s.class = "roof".into();
    s.anchors = vec![fixed("slope", AnchorClass::Face)];
    s.flags.covers = Covers::All;
    s
}

impl Roof {
    /// A joined roof has only its own outline: there is no assembly here.
    fn over(&self, cx: &mut Cx) -> Eval<Region2> {
        if let Some(p) = cx.param_opt::<Arc<Path2>>("outline")? {
            return Ok(Region2::from_path(&p).unwrap());
        }
        let me = cx.inst();
        Ok(Region2::from_path(&cx.roof_layout(me)?.outline).unwrap())
    }
    fn plate(&self, cx: &mut Cx) -> Eval<f64> {
        let me = cx.inst();
        let mut z = f64::NEG_INFINITY;
        for b in cx.param_of::<Vec<InstId>>(me, "on")?.unwrap_or_default() {
            z = z.max(cx.top_of(b)?);
        }
        if z.is_finite() { Ok(z) } else { cx.standing() }
    }
}

impl BlockKind for Roof {
    common!();
    fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Ok(vec![])
    }
    fn plan_extent(&self, cx: &mut Cx) -> Eval<Rect2> {
        let over = self.over(cx)?;
        Ok(Rect2::from_points(over.pieces.iter().flat_map(|p| corners(p))))
    }
    fn place(&self, cx: &mut Cx) -> Eval<Local> {
        let mut local = cx.standard_placement()?;
        local.frame = Frame::WORLD;
        Ok(local)
    }
    fn vertical(&self, cx: &mut Cx) -> Eval<(f64, Option<f64>)> {
        let plate = self.plate(cx)?;
        Ok((plate, Some(plate + cx.param::<f64>("thickness")?)))
    }
    fn footprint(&self, cx: &mut Cx) -> Eval<Arc<Region2>> {
        Ok(Arc::new(self.over(cx)?))
    }
    fn soffit(&self, cx: &mut Cx, over: &Region2) -> Eval<Option<(f64, f64)>> {
        let own = self.over(cx)?;
        let both = own.intersect(over);
        if both.area() <= 1e-4 {
            return Ok(None);
        }
        let plate = self.plate(cx)?;
        if &*cx.param::<Sym>("shape")? == "flat" {
            return Ok(Some((plate, plate)));
        }
        let rise = cx.param::<f64>("rise")?;
        let low = Rect2::from_points(own.pieces.iter().flat_map(|p| corners(p))).min.x;
        let r = Rect2::from_points(both.pieces.iter().flat_map(|p| corners(p)));
        Ok(Some((plate + rise * (r.min.x - low), plate + rise * (r.max.x - low))))
    }
    /// `slope` is the upper plane of a shed: its left end is the north one for someone who looks at it from above, and up
    /// the face is +x.
    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        if name != "slope" {
            return anchor_or(cx, name);
        }
        let me = cx.inst();
        let r = cx.plan_extent_of(me)?;
        let (rise, thick) = (cx.param::<f64>("rise")?, cx.param::<f64>("thickness")?);
        let l = (1.0 + rise * rise).sqrt();
        let frame = Frame {
            origin: V3::new(r.min.x, r.max.y, self.plate(cx)? + thick),
            x: -V3::Y,
            y: V3::new(1.0 / l, 0.0, rise / l),
            z: V3::new(-rise / l, 0.0, 1.0 / l),
        };
        let extent = V2::new(r.size().y, r.size().x * l);
        // Its thickness is along the normal, and its underside lies that much farther up the slope.
        let host = HostForm::Sloped { thickness: thick / l, lean: thick / l * rise };
        Ok(Anchor { name: name.into(), class: AnchorClass::Face, owner: me, frame, extent, host })
    }
    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> {
        let me = cx.inst();
        let over = self.over(cx)?;
        let ring = corners(&over.pieces[0]);
        if &*cx.param::<Sym>("shape")? == "flat" {
            let z = (cx.base_of(me)?, cx.top_of(me)?);
            return Ok(Envelope { parts: vec![prism(cx, ring, z)?] });
        }
        // A slab between two slopes, as thick as it is measured upright, less what the other members of its assembly take:
        // `Net_k = (Body_k \ ⋃ Under_j) \ ⋃ Body_j` (6.5).
        let layout = cx.roof_layout(me)?;
        let low = |p: &RoofPart| Rect2::from_points(p.footprint.iter().copied()).min.x;
        let between = |p: &RoofPart| {
            let s = p.edges[0].pitch;
            let (at, up) = (V3::new(low(p), 0.0, p.edges[0].plate), V3::new(-s, 0.0, 1.0).normalized().unwrap());
            let raised = V3::new(0.0, 0.0, p.thickness * (1.0 + s * s).sqrt());
            (Plane::through(at, -up), Plane::through(at + raised, up))
        };
        let own = layout.parts.iter().position(|p| p.roof == me).unwrap();
        let part = &layout.parts[own];
        let (under, top) = between(part);
        let mut solid = Solid { cells: vec![Cell::between(&part.footprint, &under, &top).unwrap()] };
        for (j, p) in layout.parts.iter().enumerate().filter(|(j, _)| *j != own) {
            let (under, top) = between(p);
            let mut planes = upright(&p.footprint);
            planes.push(if j < own { top } else { under.flipped() });
            solid = solid.subtract_region(&ConvexRegion { planes }).0;
        }
        Ok(Envelope { parts: vec![Part { solid, material: cx.material("body")?, role: "body".into(), piece: 0 }] })
    }
    /// "The region `z <= U` over the union of extended footprints" (6.6): this member's share of it, which the others' does not
    /// shorten.
    fn cover(&self, cx: &mut Cx) -> Eval<Vec<ConvexRegion>> {
        let me = cx.inst();
        if &*cx.param::<Sym>("shape")? == "flat" {
            return cx.standard_cover();
        }
        let layout = cx.roof_layout(me)?;
        let part = layout.parts.iter().find(|p| p.roof == me).unwrap();
        let low = Rect2::from_points(part.footprint.iter().copied()).min.x;
        let up = V3::new(-part.edges[0].pitch, 0.0, 1.0).normalized().unwrap();
        let mut planes = upright(&part.footprint);
        planes.push(Plane::through(V3::new(low, 0.0, part.edges[0].plate), up));
        Ok(vec![ConvexRegion { planes }])
    }
}

/// The planes that stand on the sides of a ring that turns counter-clockwise.
fn upright(ring: &[V2]) -> Vec<Plane> {
    let next = ring.iter().cycle().skip(1);
    let side = |(a, b): (&V2, &V2)| Plane::through(a.with_z(0.0), -(*b - *a).normalized().unwrap().perp().with_z(0.0));
    ring.iter().zip(next).map(side).collect()
}

/// The roofs of this file: a part for each member of an assembly, all of them rising along +x from their west side. A roof
/// that joins another needs an `outline`.
struct Sheds;

fn under(on: &[Value], length: f64) -> Vec<(f64, f64, InstId)> {
    let block = |v: &Value| if let Value::Block(b) = v { Some((0.0, length, *b)) } else { None };
    on.iter().filter_map(block).collect()
}

impl RoofSolver for Sheds {
    fn layout(&self, cx: &mut Cx, roof: InstId) -> Eval<RoofLayout> {
        let main = cx.param_of::<InstId>(roof, "joins")?.unwrap_or(roof);
        let mut members = vec![main];
        for r in cx.instances(&Filter { kind: Some(KindRef::Builtin("roof".into())), ..Filter::default() })?.iter() {
            if cx.param_of::<InstId>(*r, "joins")? == Some(main) {
                members.push(*r);
            }
        }
        let mut all: Option<RoofLayout> = None;
        let mut whole = Region2::default();
        for (m, i) in members.iter().zip(0u32..) {
            let mut one = if *m == main { StubRoofSolver.layout(cx, main)? } else { all.clone().unwrap() };
            let plate = one.plate;
            let part = &mut one.parts[0];
            if let Some(p) = cx.param_of::<Arc<Path2>>(*m, "outline")? {
                part.footprint = p.pts.clone();
            }
            whole = whole.union(&region(part.footprint.clone()));
            let flat = &*cx.param_of::<Sym>(*m, "shape")?.unwrap() == "flat";
            let s = if flat { 0.0 } else { cx.param_of::<f64>(*m, "rise")?.unwrap() };
            let tall = cx.param_of::<f64>(*m, "thickness")?.unwrap();
            part.roof = *m;
            part.thickness = tall / (1.0 + s * s).sqrt();
            let n = part.footprint.len();
            let at = |k: usize| part.footprint[k % n];
            let x0 = part.footprint.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
            // What it is on stands beneath the whole of that edge, as far as this solver knows.
            let on = match cx.param_of::<Value>(*m, "on")? {
                Some(Value::List(v)) => v,
                one => one.into_iter().collect(),
            };
            // The side that it rises from is its first edge.
            let west = (0..n).find(|k| at(*k).x == x0 && at(k + 1).x == x0).unwrap_or(0);
            let edge = |k: usize| RoofEdge {
                kind: if k == 0 { EdgeKind::Eave } else { EdgeKind::Gable },
                label: None,
                a: at(west + k),
                b: at(west + k + 1),
                plate,
                pitch: s,
                upper: None,
                overhang: 0.0,
                over: match k {
                    0 => under(&on, (at(west + 1) - at(west)).length()),
                    _ => vec![],
                },
            };
            part.edges = (0..n).map(edge).collect();
            let plane = Plane::through(V3::new(x0, 0.0, plate + tall), V3::new(-s, 0.0, 1.0).normalized().unwrap());
            one.faces = vec![RoofFace { part: i, edge: Some(0), plane, plan: vec![part.footprint.clone()], ..one.faces[0].clone() }];
            match &mut all {
                None => all = Some(one),
                Some(l) => {
                    l.members.push(*m);
                    l.parts.extend(one.parts.into_iter().take(1));
                    l.faces.extend(one.faces);
                }
            }
        }
        let mut layout = all.unwrap();
        let r = Rect2::from_points(whole.pieces.iter().flat_map(|p| corners(p)));
        let pts = if members.len() == 1 {
            layout.parts[0].footprint.clone()
        } else {
            vec![r.min, V2::new(r.max.x, r.min.y), r.max, V2::new(r.min.x, r.max.y)]
        };
        let n = pts.len();
        layout.outline = Arc::new(Path2 { pts, closed: true, fixed: vec![true; n], labels: vec![None; n], ..Path2::default() });
        Ok(layout)
    }
}

// ---- window ----

/// 10 cm deep, with the parameters of its class, in a hole that goes through its host.
struct Window(KindSchema);

fn window(name: &str) -> KindSchema {
    let mut s = schema(
        name,
        vec![unset("in", Type::Anchor(AnchorClass::Face))],
    );
    s.class = name.into();
    s
}

impl BlockKind for Window {
    common!();
    fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Ok(vec![])
    }
    fn plan_extent(&self, cx: &mut Cx) -> Eval<Rect2> {
        Ok(Rect2 { min: V2::ZERO, max: V2::new(cx.param::<f64>("width")?, 0.1) })
    }
    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        anchor_or(cx, name)
    }
    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> {
        let me = cx.inst();
        if &*self.0.name == "opening" {
            // A hole and nothing in it.
            return Ok(Envelope { parts: vec![] });
        }
        let frame = cx.placed_of(me)?.frame;
        let r = cx.plan_extent_of(me)?;
        let h = cx.own_height()?;
        let pts = vec![r.min, V2::new(r.max.x, r.min.y), r.max, V2::new(r.min.x, r.max.y)];
        let path = Path2 { pts, closed: true, ..Path2::default() };
        let solid = Solid::prism_in(&frame, &path, 0.0, h, None).unwrap();
        let material = cx.material("body")?;
        Ok(Envelope { parts: vec![Part { solid, material, role: "body".into(), piece: 0 }] })
    }
    /// Where the cut meets it a line across the hole, and its middle too where the view is fine.
    fn symbol(&self, cx: &mut Cx, view: &ViewCx) -> Eval<Option<Symbol2>> {
        let me = cx.inst();
        if &*view.state != "cut" {
            return Ok(None);
        }
        let w = cx.plan_extent_of(me)?.size().x;
        let line = |a: V2, b: V2| Prim2::Line { a, b, pen: Pen::Fine, src: me };
        let mut prims = vec![line(V2::ZERO, V2::new(w, 0.0))];
        if &*view.detail == "fine" {
            prims.push(line(V2::new(w / 2.0, 0.0), V2::new(w / 2.0, 0.1)));
        }
        Ok(Some(Symbol2 { prims }))
    }
}

// ---- stair ----

/// It goes 30 cm forward for every 20 cm up, 1 m wide. `at` is its foot, or with `pin: top` the end of its run.
struct Stair(KindSchema);

fn stair() -> KindSchema {
    let mut s = schema(
        "stair",
        vec![
            param("from", Type::Height, DefaultSpec::Required),
            param("to", Type::Height, DefaultSpec::Required),
            param("pin", words(&["foot", "top"]), word("foot")),
        ],
    );
    s.class = "stair".into();
    s.anchors = vec![fixed("foot", AnchorClass::Point)];
    s
}

struct Run(f64);

impl BlockKind for Stair {
    common!();
    fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Ok(vec![])
    }
    fn layout(&self, cx: &mut Cx) -> Eval<Arc<dyn Any + Send + Sync>> {
        let me = cx.inst();
        let (from, to) = cx.vertical_of(me)?;
        Ok(Arc::new(Run((to.unwrap() - from) / 0.2 * 0.3)))
    }
    fn plan_extent(&self, cx: &mut Cx) -> Eval<Rect2> {
        let me = cx.inst();
        let run = cx.layout_of::<Run>(me)?.0;
        Ok(Rect2 { min: V2::new(-0.5, 0.0), max: V2::new(0.5, run) })
    }
    fn place(&self, cx: &mut Cx) -> Eval<Local> {
        let me = cx.inst();
        let mut local = cx.standard_placement()?;
        if &*cx.param::<Sym>("pin")? == "top" {
            let run = cx.layout_of::<Run>(me)?.0;
            local.frame.origin = local.frame.point(V3::new(0.0, -run, 0.0));
        }
        Ok(local)
    }
    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        if name != "foot" {
            return anchor_or(cx, name);
        }
        let owner = cx.inst();
        let frame = cx.placed_of(owner)?.frame;
        let (class, host) = (AnchorClass::Point, HostForm::None);
        Ok(Anchor { name: name.into(), class, owner, frame, extent: V2::ZERO, host })
    }
    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> {
        let me = cx.inst();
        let z = (cx.base_of(me)?, cx.top_of(me)?);
        let foot = cx.footprint_of(me)?;
        Ok(Envelope { parts: vec![prism(cx, corners(&foot.pieces[0]), z)?] })
    }
}

// ---- survey ----

/// Has no solid, and asks for everything of stage 2 that a kind may ask of another block.
struct Survey(KindSchema);

fn survey() -> KindSchema {
    let blocks = |name: &str| unset(name, Type::List(Box::new(Type::Block(None))));
    schema("survey", vec![blocks("of"), blocks("levels")])
}

impl BlockKind for Survey {
    common!();
    fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Ok(vec![])
    }
    fn plan_extent(&self, _: &mut Cx) -> Eval<Rect2> {
        Ok(Rect2 { min: V2::ZERO, max: V2::new(1.0, 1.0) })
    }
    fn vertical(&self, _: &mut Cx) -> Eval<(f64, Option<f64>)> {
        Ok((0.0, Some(1.0)))
    }
    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        anchor_or(cx, name)
    }
    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> {
        for b in cx.param_opt::<Vec<InstId>>("of")?.unwrap_or_default() {
            cx.plan_extent_of(b)?;
            cx.footprint_of(b)?;
            cx.member_of(b)?;
            cx.placed_of(b)?;
            cx.top_of(b)?;
        }
        for l in cx.param_opt::<Vec<InstId>>("levels")?.unwrap_or_default() {
            cx.level_plan(l)?;
            cx.rooms(l)?;
        }
        Ok(Envelope::default())
    }
}

// ---- beam ----

/// Follows no path that it could be `along`: it spans. Its width lies on both sides of the line.
struct Beam(KindSchema);

fn beam() -> KindSchema {
    schema(
        "beam",
        vec![
            unset("from", Type::Point),
            unset("to", Type::Point),
            param("width", Type::Length, length(0.1)),
            param("height", Type::Length, length(0.2)),
            // How far each end runs on.
            param("bear", Type::Length, length(0.0)),
        ],
    )
}

impl Beam {
    /// Its line and how it runs on, in the frame of the path.
    fn ends(cx: &mut Cx, p: &Path2) -> Eval<[V2; 2]> {
        let on = (p.pts[1] - p.pts[0]).normalized().unwrap() * cx.param::<f64>("bear")?;
        Ok([p.pts[0] - on, p.pts[1] + on])
    }
}

impl BlockKind for Beam {
    common!();
    fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Ok(vec![])
    }
    fn plan_extent(&self, cx: &mut Cx) -> Eval<Rect2> {
        let half = cx.param::<f64>("width")? / 2.0;
        let Some(p) = cx.own_path()? else { return Ok(Rect2::EMPTY) };
        let out = (p.pts[1] - p.pts[0]).normalized().unwrap().perp() * half;
        Ok(Rect2::from_points(Beam::ends(cx, &p)?.iter().flat_map(|q| [*q + out, *q - out])))
    }
    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        anchor_or(cx, name)
    }
    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> {
        let me = cx.inst();
        let half = cx.param::<f64>("width")? / 2.0;
        let z = (cx.base_of(me)?, cx.top_of(me)?);
        let p = cx.world_path()?.unwrap();
        let out = (p.pts[1] - p.pts[0]).normalized().unwrap().perp() * half;
        let [a, b] = Beam::ends(cx, &p)?;
        let strip = vec![a - out, b - out, b + out, a + out];
        Ok(Envelope { parts: vec![prism(cx, strip, z)?] })
    }
}

// ---- fence ----

/// Posts of 5 cm by 5 cm along a path, one at each end of an edge and one every metre between: thin members, a run for each
/// edge.
struct Fence(KindSchema);

fn fence() -> KindSchema {
    let mut s = schema("fence", vec![unset("along", Type::Path), param("height", Type::Length, length(1.0))]);
    s.class = "railing".into();
    s.flags.gross = true;
    s
}

impl BlockKind for Fence {
    common!();
    fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Ok(vec![])
    }
    fn plan_extent(&self, cx: &mut Cx) -> Eval<Rect2> {
        let d = V2::new(0.05, 0.05);
        Ok(cx.own_path()?.map_or(Rect2::EMPTY, |p| Rect2::from_points(p.pts.iter().flat_map(|q| [*q - d, *q + d]))))
    }
    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        anchor_or(cx, name)
    }
    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> {
        let me = cx.inst();
        let z = (cx.base_of(me)?, cx.top_of(me)?);
        let p = cx.world_path()?.unwrap();
        let mut parts = vec![];
        for (i, w) in p.pts.windows(2).enumerate() {
            let along = (w[1] - w[0]).normalized().unwrap() * 0.05;
            let n = ((w[1] - w[0]).length() + 1e-9).floor() as usize;
            // The post at a corner is that of the edge before.
            for k in i.min(1)..=n {
                // The last one ends where the edge does.
                let at = if k == n { w[1] - along } else { w[0] + along * (20.0 * k as f64) };
                let side = along.perp();
                parts.push(Part { piece: i as u16, ..prism(cx, vec![at, at + along, at + along + side, at + side], z)? });
            }
        }
        Ok(Envelope { parts })
    }
}

// ---- terrain and water ----

/// A mass under an outline, from `base` up to `top`.
struct Ground(KindSchema);

fn ground(name: &str) -> KindSchema {
    let required = |name: &str, t: Type| param(name, t, DefaultSpec::Required);
    let mut s = schema(name, vec![required("outline", Type::Path), required("top", Type::Elev), required("base", Type::Elev)]);
    s.class = "site".into();
    s.flags.site = true;
    s
}

impl BlockKind for Ground {
    common!();
    fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Ok(vec![])
    }
    fn plan_extent(&self, cx: &mut Cx) -> Eval<Rect2> {
        Ok(Rect2::from_points(cx.own_outline("outline")?.unwrap().pts.iter().copied()))
    }
    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        anchor_or(cx, name)
    }
    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> {
        let me = cx.inst();
        let z = (cx.base_of(me)?, cx.top_of(me)?);
        let foot = cx.footprint_of(me)?;
        Ok(Envelope { parts: vec![prism(cx, corners(&foot.pieces[0]), z)?] })
    }
}

// ---- camera ----

struct Camera(KindSchema);

fn camera() -> KindSchema {
    let words = words(&["north", "south", "east", "west"]);
    let mut s = schema(
        "camera",
        vec![unset("eye", Type::Point), unset("target", Type::Point), unset("facing", words), unset("distance", Type::Length)],
    );
    s.class = "annotation".into();
    s.flags.physical = false;
    s.flags.annotation = true;
    s.roles = vec![];
    s
}

impl BlockKind for Camera {
    common!();
    fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Ok(vec![])
    }
    fn plan_extent(&self, _: &mut Cx) -> Eval<Rect2> {
        Ok(Rect2::EMPTY)
    }
    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        anchor_or(cx, name)
    }
    fn envelope(&self, _: &mut Cx) -> Eval<Envelope> {
        Ok(Envelope::default())
    }
}

// ---- lantern ----

/// As a dormer does, it generates the walls that it covers: a ring of 4 m by 3 m, 3 m high as they are written, under a slab
/// 20 cm thick whose underside rises from 2.5 m by `rise` per metre along +x.
struct Lantern(KindSchema);

fn lantern() -> KindSchema {
    let opt = param("automatic_walls", words(&["all", "none"]), word("all"));
    let mut s = schema("lantern", vec![param("rise", Type::Number, DefaultSpec::Value(Value::Number(0.5))), opt]);
    s.flags.covers = Covers::Children;
    s.generates = vec![("walls".into(), KindRef::Builtin("wall".into()))];
    s
}

impl Lantern {
    fn low(cx: &mut Cx, x: f64) -> Eval<f64> {
        let me = cx.inst();
        Ok(cx.base_of(me)? + cx.param::<f64>("rise")? * x)
    }
}

impl BlockKind for Lantern {
    common!();
    fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Ok(vec![])
    }
    fn plan_extent(&self, _: &mut Cx) -> Eval<Rect2> {
        Ok(Rect2 { min: V2::ZERO, max: V2::new(4.0, 3.0) })
    }
    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        anchor_or(cx, name)
    }
    fn vertical(&self, cx: &mut Cx) -> Eval<(f64, Option<f64>)> {
        Ok((2.5, Some(2.5 + 4.0 * cx.param::<f64>("rise")? + 0.2)))
    }
    fn expand(&self, cx: &mut Cx) -> Eval<Vec<ChildSpec>> {
        let how = cx.param_of::<Sym>(cx.inst(), "automatic_walls")?.map_or("all".to_string(), |w| w.to_string());
        let fields = [("along", "rect(4m, 3m)"), ("height", "3m"), ("base", "0m"), ("automatic", &how)];
        let fields = fields.into_iter().map(|(k, v)| (Sym::from(k), parse_expr(v).0)).collect();
        Ok(vec![ChildSpec { key: "walls".into(), kind: KindRef::Builtin("wall".into()), fields }])
    }
    fn soffit(&self, cx: &mut Cx, over: &Region2) -> Eval<Option<(f64, f64)>> {
        let me = cx.inst();
        let own = cx.footprint_of(me)?;
        let both = own.intersect(over);
        if both.area() <= 1e-4 {
            return Ok(None);
        }
        let x = |r: &Region2| Rect2::from_points(r.pieces.iter().flat_map(|p| corners(p)));
        let (from, r) = (x(&own).min.x, x(&both));
        Ok(Some((Lantern::low(cx, r.min.x - from)?, Lantern::low(cx, r.max.x - from)?)))
    }
    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> {
        let me = cx.inst();
        let foot = cx.footprint_of(me)?;
        let ring = corners(&foot.pieces[0]);
        let x0 = Rect2::from_points(ring.iter().copied()).min.x;
        let rise = cx.param::<f64>("rise")?;
        let up = V3::new(-rise, 0.0, 1.0).normalized().unwrap();
        let at = V3::new(x0, 0.0, Lantern::low(cx, 0.0)?);
        let slab = vec![Plane::through(at, -up), Plane::through(at + V3::new(0.0, 0.0, 0.2), up)];
        let z = (cx.base_of(me)?, cx.top_of(me)?);
        let mut part = prism(cx, ring, z)?;
        part.solid = part.solid.clip(&ConvexRegion { planes: slab });
        Ok(Envelope { parts: vec![part] })
    }
}

// ---- joints ----

/// Joints that this file's walls are cut by when a test wants more than square ends: every segment in two bands that meet
/// 1 m over its base, the lower with a gap from x = 2 m to x = 2.5 m, and the upper cut back at its start to x = 1 m.
pub struct Bands;

impl orbit_core::kinds::JointSolver for Bands {
    fn joints(&self, cx: &mut Cx, member: InstId) -> Eval<orbit_core::kinds::MemberJoints> {
        let count = cx.member_of(member)?.map_or(0, |m| m.segs.len());
        let z0 = cx.base_of(member)?;
        let at = |x: f64, n: V3| Plane::through(V3::new(x, 0.0, 0.0), n);
        let gap = ConvexRegion { planes: vec![at(2.0, -V3::X), at(2.5, V3::X)] };
        let mut segs = vec![];
        for i in 0..count {
            let z1 = cx.top_of_seg(member, i as u32)?;
            segs.push(vec![
                JointBand { z0, z1: z0 + 1.0, start: None, end: None, gaps: vec![(gap.clone(), member)] },
                JointBand { z0: z0 + 1.0, z1, start: Some((at(1.0, -V3::X), member)), end: None, gaps: vec![] },
            ]);
        }
        Ok(orbit_core::kinds::MemberJoints { inst: member, segs })
    }
}

/// The house with those joints.
pub fn jointed() -> &'static Arc<Catalog> {
    static CAT: OnceLock<Arc<Catalog>> = OnceLock::new();
    CAT.get_or_init(|| {
        let mut cat = Arc::try_unwrap(furnished(Arc::new(Sheds))).ok().unwrap();
        cat.solvers.joints = Arc::new(Bands);
        Arc::new(cat)
    })
}
