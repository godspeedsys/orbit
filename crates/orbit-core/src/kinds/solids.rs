//! Work package: Floors, plan, solids, site. Implements `box`, `extrude` and `solid` (8.3).

use std::any::Any;
use std::sync::Arc;

use crate::diag::codes;
use crate::eval::{Anchor, Cx, Eval};
use crate::ids::{InstId, Sym};
use crate::kernel::{Region2, ShapeError, Solid};
use crate::kinds::base::{extent_anchors, no_anchor, one_of, or_auto, param, schema};
use crate::kinds::{
    AnchorClass, AnchorName, AnchorSpec, BlockKind, CapMode, Catalog, EdgeFaces, Envelope, KindFlags, KindSchema,
    OutputGroup, ParamSpec, Part, PlanMember, PlanRole, RoleSpec,
};
use crate::num::{from_lattice, Aabb, Frame, Rect2, V2, V3, WORLD_MAX};
use crate::types::Type;
use crate::value::{Path2, ShapeExpr, Value};

/// Adds what this file defines to the catalogue (15.2).
pub fn register(cat: &mut Catalog) {
    cat.kinds.insert("extrude".into(), Arc::new(Extrude { schema: extrude() }));
    cat.kinds.insert("solid".into(), Arc::new(SolidKind { schema: solid() }));
    let mut s = schema(
        "box",
        "object",
        vec![
            param("size", Type::Vec, "across, depth and up; or across and depth, with `height` or `top`")
                .required()
                .within(Value::Length(0.001), Value::Length(WORLD_MAX)),
            param("origin", one_of(&["corner", "center"]), "the low corner, or the centre of the base").or_word("corner"),
            tilt(),
            roll(),
        ],
    );
    generic(&mut s);
    cat.kinds.insert("box".into(), Arc::new(BoxKind { schema: s }));
}

fn tilt() -> ParamSpec {
    param("tilt", Type::Angle, "about its own x axis, raising the front").or(Value::Angle(0.0))
}

fn roll() -> ParamSpec {
    param("roll", Type::Angle, "about its own y axis").or(Value::Angle(0.0))
}

/// What the three kinds share: "their one role is `body`".
fn generic(s: &mut KindSchema) {
    s.flags = KindFlags { physical: true, ..KindFlags::default() };
    s.anchors = extent_anchors();
    s.roles = vec![RoleSpec { name: "body".into(), primary: true }];
}

fn extrude() -> KindSchema {
    let long = |name, doc| param(name, Type::Length, doc).within(Value::Length(0.001), Value::Length(WORLD_MAX));
    let mut s = schema(
        "extrude",
        "object",
        vec![
            param("profile", Type::Path, "the closed outline that is extruded, in the block's own frame").required(),
            param("axis", one_of(&["up", "across", "forward"]), "the way it is extruded").or_word("up"),
            long("height", "how high it is, with `axis: up`"),
            param("top", or_auto(Type::Height), "where it ends, with `axis: up`; auto: under what is above it").or_word("auto"),
            long("length", "how long it is, with `axis: across` or `axis: forward`"),
            param("plan", one_of(&["none", "divider", "encloses"]), "whether it bounds rooms, or closes floors and roofs too")
                .or_word("none"),
            tilt(),
            roll(),
        ],
    );
    generic(&mut s);
    let edge = |name| AnchorSpec { name, class: AnchorClass::Face, doc: "a side, by the label of its edge".into() };
    s.anchors.push(edge(AnchorName::PerEdge));
    s.auto_top = Some("top".into());
    s
}

fn solid() -> KindSchema {
    let shape = param("shape", Type::Shape, "what it is made of, in the block's own frame").required();
    let mut s = schema("solid", "object", vec![shape, tilt(), roll()]);
    generic(&mut s);
    s.under = CapMode::Resolve;
    s
}

/// The vertical extent of a block whose own shape says how far it reaches below and above its z = 0: the vertical position
/// comes from `on` (z = 0 at the support's top) or from `under` (the highest point at the underside above).
fn hung(cx: &mut Cx, low: f64, high: f64) -> Eval<(f64, Option<f64>)> {
    for name in ["height", "top"] {
        if cx.param_opt::<Value>(name)?.is_some() {
            let message = format!("the height of this is that of its own shape: leave `{name}` out");
            return Err(cx.block(codes::E_PARAM_BOTH, message));
        }
    }
    // "The bottom, when it is not the support's top."
    if cx.param_opt::<Value>("base")?.is_some() {
        let base = cx.standing()?;
        return Ok((base, Some(base + high - low)));
    }
    let under = cx.param_opt::<Vec<InstId>>("under")?.unwrap_or_default();
    if under.is_empty() || cx.param_opt::<Value>("on")?.is_some() {
        let zero = cx.standing()?;
        return Ok((zero + low, Some(zero + high)));
    }
    let mut top = f64::INFINITY;
    for cover in under {
        top = top.min(cx.underside_of(cover)?);
    }
    Ok((top - (high - low), Some(top)))
}

struct Extrude {
    schema: KindSchema,
}

impl Extrude {
    /// The profile in its own two axes, counter-clockwise.
    fn profile(&self, cx: &mut Cx) -> Eval<Arc<Path2>> {
        let written = cx.param_raw::<Arc<Path2>>("profile")?;
        if !written.closed {
            return Err(cx.block(codes::E_PATH, "the `profile` of an `extrude` is a closed path".into()));
        }
        if &*cx.param::<Sym>("axis")? != "up" && written.fixed.iter().any(|f| *f) {
            let message = "this profile stands upright: its points are tuples, along and up, and not places in plan".into();
            return Err(cx.block(codes::E_TYPE, message));
        }
        match cx.own_outline("profile")? {
            Some(p) => Ok(p),
            None => Err(cx.block(codes::E_PATH, "an `extrude` needs a `profile`".into())),
        }
    }

    fn length(&self, cx: &mut Cx) -> Eval<f64> {
        match cx.param_opt::<f64>("length")? {
            Some(l) => Ok(l),
            None => Err(cx.block(codes::E_TYPE, "this has no length: give it a `length`".into())),
        }
    }

    fn is_upright(&self, cx: &mut Cx) -> Eval<bool> {
        Ok(&*cx.param::<Sym>("axis")? == "up")
    }
}

impl BlockKind for Extrude {
    fn schema(&self) -> &KindSchema {
        &self.schema
    }

    fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Ok(Vec::new())
    }

    fn plan_extent(&self, cx: &mut Cx) -> Eval<Rect2> {
        let r = Rect2::from_points(self.profile(cx)?.pts.iter().copied());
        Ok(match &*cx.param::<Sym>("axis")? {
            "across" => {
                let half = self.length(cx)? / 2.0;
                Rect2 { min: V2::new(-half, r.min.x), max: V2::new(half, r.max.x) }
            }
            "forward" => Rect2 { min: V2::new(r.min.x, 0.0), max: V2::new(r.max.x, self.length(cx)?) },
            _ => r,
        })
    }

    fn vertical(&self, cx: &mut Cx) -> Eval<(f64, Option<f64>)> {
        if self.is_upright(cx)? {
            if cx.param_opt::<Value>("length")?.is_some() {
                let message = "`length` is for `axis: across` and `axis: forward`: this one has a `height` or a `top`".into();
                return Err(cx.block(codes::E_PARAM_BOTH, message));
            }
            return cx.standard_vertical();
        }
        let r = Rect2::from_points(self.profile(cx)?.pts.iter().copied());
        hung(cx, r.min.y, r.max.y)
    }

    fn edges(&self, cx: &mut Cx) -> Eval<Option<EdgeFaces>> {
        // Of a profile that stands upright, the edges are not those of the plan.
        if self.is_upright(cx)? { cx.standard_edges() } else { Ok(None) }
    }

    fn anchors(&self, cx: &mut Cx) -> Eval<Vec<Sym>> {
        cx.standard_anchors()
    }

    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        match cx.standard_anchor(name)? {
            Some(a) => Ok(a),
            None => Err(no_anchor(cx, &self.schema, name)),
        }
    }

    fn footprint(&self, cx: &mut Cx) -> Eval<Arc<Region2>> {
        let leans = cx.param::<f64>("tilt")? != 0.0 || cx.param::<f64>("roll")? != 0.0;
        if leans || !self.is_upright(cx)? {
            return cx.standard_footprint();
        }
        let me = cx.inst();
        let frame = cx.plan_frame_of(me)?;
        let path = self.profile(cx)?;
        let on = |v: &mut V2| *v = frame.point(v.with_z(0.0)).xy();
        let mut placed = (*path).clone();
        placed.pts.iter_mut().chain(placed.holes.iter_mut().flatten()).for_each(on);
        Region2::from_path(&placed)
            .map(Arc::new)
            .map_err(|e| cx.block(codes::E_PATH, format!("this has no plan: {e}")))
    }

    /// "It publishes a `PlanMember` from its footprint."
    fn member(&self, cx: &mut Cx) -> Eval<Option<PlanMember>> {
        let inst = cx.inst();
        let role = cx.plan_role_of(inst)?;
        if role == PlanRole::None {
            return Ok(None);
        }
        let corner = |p: &[i64; 2]| V2::new(from_lattice(p[0]), from_lattice(p[1]));
        let mass = cx.footprint_of(inst)?.pieces.iter().map(|p| p.iter().map(corner).collect()).collect();
        let level = cx.level_under(inst)?;
        let (base, top) = cx.vertical_of(inst)?;
        Ok(Some(PlanMember { inst, role, level, base, top, segs: Vec::new(), mass }))
    }

    /// "Trim with `axis: up`, Resolve otherwise."
    fn cap_mode(&self, cx: &mut Cx) -> Eval<CapMode> {
        Ok(if self.is_upright(cx)? { CapMode::Trim } else { CapMode::Resolve })
    }

    fn soffit(&self, cx: &mut Cx, over: &Region2) -> Eval<Option<(f64, f64)>> {
        if self.is_upright(cx)? { flat_soffit(cx, over) } else { cx.standard_soffit(over) }
    }

    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> {
        let me = cx.inst();
        let own = cx.placed_of(me)?.frame;
        let path = self.profile(cx)?;
        let low = path.pts.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
        // The own frame stands at the lowest point of the block.
        let sunk = V3::new(0.0, 0.0, -low);
        let (local, from, to) = match &*cx.param::<Sym>("axis")? {
            "across" => {
                let half = self.length(cx)? / 2.0;
                (Frame { origin: sunk, x: V3::Y, y: V3::Z, z: V3::X }, -half, half)
            }
            // Drawn across and up, so its own third axis points to the back.
            "forward" => (Frame { origin: sunk, x: V3::X, y: V3::Z, z: -V3::Y }, -self.length(cx)?, 0.0),
            _ => (Frame::WORLD, 0.0, cx.top_of(me)? - cx.base_of(me)?),
        };
        let solid = Solid::prism_in(&own.compose(&local), &path, from, to, None)
            .map_err(|e| cx.block(codes::E_PATH, format!("this extrusion cannot be built: {e}")))?;
        made(cx, solid)
    }
}

/// The underside of an upright prism: level, at its base, wherever it is over a region.
fn flat_soffit(cx: &mut Cx, over: &Region2) -> Eval<Option<(f64, f64)>> {
    let me = cx.inst();
    let found = cx.standard_soffit(over)?;
    let leans = cx.param::<f64>("tilt")? != 0.0 || cx.param::<f64>("roll")? != 0.0;
    if leans || cx.placed_of(me)?.frame.z.z < 1.0 {
        return Ok(found);
    }
    Ok(found.map(|(base, _)| (base, base)))
}

fn made(cx: &mut Cx, solid: Solid) -> Eval<Envelope> {
    let material = cx.material("body")?;
    Ok(Envelope { parts: vec![Part { solid, material, role: "body".into(), piece: 0 }] })
}

struct SolidKind {
    schema: KindSchema,
}

/// The bounds of a shape in the block's own frame.
struct Bounds(Aabb);

impl SolidKind {
    fn build(&self, cx: &mut Cx, frame: &Frame) -> Eval<Solid> {
        let shape = cx.param_raw::<Arc<ShapeExpr>>("shape")?;
        Solid::from_shape(&shape, frame).map_err(|e| {
            let code = match &e {
                ShapeError::Path(_) | ShapeError::Empty => codes::E_PATH,
                ShapeError::Thin => codes::E_THIN,
                _ => codes::E_RANGE,
            };
            cx.block(code, format!("this solid cannot be built: {e}"))
        })
    }

    fn bounds(&self, cx: &mut Cx) -> Eval<Aabb> {
        let me = cx.inst();
        Ok(cx.layout_of::<Bounds>(me)?.0)
    }
}

impl BlockKind for SolidKind {
    fn schema(&self) -> &KindSchema {
        &self.schema
    }

    fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Ok(Vec::new())
    }

    /// The bounds are asked for by the extent and by the height, and take the whole shape to find.
    fn layout(&self, cx: &mut Cx) -> Eval<Arc<dyn Any + Send + Sync>> {
        Ok(Arc::new(Bounds(self.build(cx, &Frame::WORLD)?.aabb())))
    }

    fn plan_extent(&self, cx: &mut Cx) -> Eval<Rect2> {
        let b = self.bounds(cx)?;
        Ok(Rect2 { min: b.min.xy(), max: b.max.xy() })
    }

    fn vertical(&self, cx: &mut Cx) -> Eval<(f64, Option<f64>)> {
        let b = self.bounds(cx)?;
        hung(cx, b.min.z, b.max.z)
    }

    fn anchors(&self, cx: &mut Cx) -> Eval<Vec<Sym>> {
        cx.standard_anchors()
    }

    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        match cx.standard_anchor(name)? {
            Some(a) => Ok(a),
            None => Err(no_anchor(cx, &self.schema, name)),
        }
    }

    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> {
        let me = cx.inst();
        let low = self.bounds(cx)?.min.z;
        let sunk = Frame { origin: V3::new(0.0, 0.0, -low), ..Frame::WORLD };
        let frame = cx.placed_of(me)?.frame.compose(&sunk);
        let solid = self.build(cx, &frame)?;
        made(cx, solid)
    }
}

struct BoxKind {
    schema: KindSchema,
}

impl BlockKind for BoxKind {
    fn schema(&self) -> &KindSchema {
        &self.schema
    }

    fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Ok(Vec::new())
    }

    /// "It reads the plan components of a size written as a tuple and never the up component" (3.2).
    fn plan_extent(&self, cx: &mut Cx) -> Eval<Rect2> {
        let size = V2::new(cx.param_part("size", 0)?, cx.param_part("size", 1)?);
        let low = match &*cx.param::<Sym>("origin")? {
            "center" => size * -0.5,
            _ => V2::ZERO,
        };
        Ok(Rect2 { min: low, max: low + size })
    }

    fn vertical(&self, cx: &mut Cx) -> Eval<(f64, Option<f64>)> {
        let sized = cx.param_part::<Option<f64>>("size", 2)?.is_some();
        for other in ["height", "top"] {
            if sized && cx.param_opt::<Value>(other)?.is_some() {
                let message = format!("`size` has a height already: give it two parts, or leave `{other}` out");
                return Err(cx.block(codes::E_PARAM_BOTH, message));
            }
        }
        cx.standard_vertical()
    }

    fn anchors(&self, cx: &mut Cx) -> Eval<Vec<Sym>> {
        cx.standard_anchors()
    }

    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        match cx.standard_anchor(name)? {
            Some(a) => Ok(a),
            None => Err(no_anchor(cx, &self.schema, name)),
        }
    }

    fn soffit(&self, cx: &mut Cx, over: &Region2) -> Eval<Option<(f64, f64)>> {
        flat_soffit(cx, over)
    }

    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> {
        let me = cx.inst();
        let r = cx.plan_extent_of(me)?;
        let height = cx.top_of(me)? - cx.base_of(me)?;
        let frame = cx.placed_of(me)?.frame;
        let path = Path2 {
            pts: vec![r.min, V2::new(r.max.x, r.min.y), r.max, V2::new(r.min.x, r.max.y)],
            closed: true,
            ..Path2::default()
        };
        let solid = Solid::prism_in(&frame, &path, 0.0, height, None)
            .map_err(|e| cx.block(codes::E_PATH, format!("this box cannot be built: {e}")))?;
        made(cx, solid)
    }
}
