//! Work package: foundation. Implements the evaluation context `Cx` of 2.7, through which a kind reads everything. The
//! staging rule of 3.2 is enforced where every read passes, in `Run::read`.

use std::any::Any;
use std::sync::Arc;

use crate::diag::{Diag, Fix};
use crate::doc::Op;
use crate::eval::body::Carved;
use crate::eval::param::is_auto;
use crate::eval::run::Run;
use crate::eval::{Anchor, AnchorRef, Blocked, Eval, Filter, Local, Placed, Query, Statement};
use crate::expr::ExprSrc;
use crate::ids::{InstId, KindRef, MaterialId, RecordId, Sym};
use crate::kernel::{ConvexRegion, Region2};
use crate::kinds::{CapMode, Claim, EdgeFaces, LevelPlan, MemberJoints, Part, PlanMember, PlanRole, RoofLayout, Rooms, ViewCx};
use crate::num::{Frame, Plane, Rect2, A_MIN, V2, V3};
use crate::value::{FacePos, Path2, Selector, ShapeExpr, TextPart, Value};

pub trait FromValue: Sized {
    fn from_value(v: &Value) -> Option<Self>;
}

macro_rules! from_value {
    ($($t:ty: $($p:pat => $v:expr),+;)+) => {$(
        impl FromValue for $t {
            fn from_value(v: &Value) -> Option<$t> {
                match v {
                    $($p => Some($v),)+
                    _ => None,
                }
            }
        }
    )+};
}

from_value! {
    f64:
        Value::Length(x) | Value::Elev(x) | Value::Number(x) | Value::Angle(x) | Value::Slope(x) | Value::Percent(x)
        | Value::Area(x) | Value::Scale(x) => *x,
        Value::Int(x) => *x as f64;
    i64: Value::Int(x) => *x;
    bool: Value::Bool(x) => *x;
    Sym: Value::Word(w) | Value::Asset(w) => w.clone();
    V2: Value::Vec(v, _) | Value::Point(v) => v.xy();
    V3: Value::Vec(v, _) | Value::Point(v) => *v;
    [u8; 4]: Value::Color(c) => *c;
    InstId: Value::Block(b) => *b;
    AnchorRef: Value::Anchor(a) => a.clone();
    MaterialId: Value::Material(m) => *m;
    Plane: Value::Plane(p) => *p;
    Arc<Path2>: Value::Path(p) => p.clone();
    Arc<ShapeExpr>: Value::Shape(s) => s.clone();
    Arc<FacePos>: Value::Pos(p) => p.clone();
    Arc<Selector>: Value::Selector(s) => s.clone();
    Arc<[TextPart]>: Value::Text(t) => t.clone();
}

impl FromValue for Value {
    fn from_value(v: &Value) -> Option<Value> {
        Some(v.clone())
    }
}

/// `auto`, and a parameter that is not set, is None.
impl<T: FromValue> FromValue for Option<T> {
    fn from_value(v: &Value) -> Option<Option<T>> {
        if is_auto(v) {
            Some(None)
        } else {
            T::from_value(v).map(Some)
        }
    }
}

impl<T: FromValue> FromValue for Vec<T> {
    fn from_value(v: &Value) -> Option<Vec<T>> {
        match v {
            Value::List(v) | Value::Tuple(v) => v.iter().map(T::from_value).collect(),
            _ => None,
        }
    }
}

pub struct Cx<'e> {
    run: &'e Run<'e>,
    inst: InstId,
}

impl<'e> Cx<'e> {
    pub(crate) fn new(run: &'e Run<'e>, inst: InstId) -> Cx<'e> {
        Cx { run, inst }
    }

    /// The subject of the running query; in a solver: the level, the assembly's main roof, or the member asked about.
    /// Section 2.7.
    pub fn inst(&self) -> InstId {
        self.inst
    }
}

impl Cx<'_> {
    /// An own parameter, resolved; points and paths are in the world. Section 2.7.
    pub fn param<T: FromValue>(&mut self, name: &str) -> Eval<T> {
        let i = self.inst;
        let v = self.run.get::<Value>(Query::Param(i, name.into()))?;
        let v = self.run.world_value(i, name, (*v).clone())?;
        self.typed(name, &v)
    }

    /// One component of a tuple written as a tuple (3.2). Section 2.7.
    pub fn param_part<T: FromValue>(&mut self, name: &str, i: usize) -> Eval<T> {
        let i = u8::try_from(i).unwrap_or(u8::MAX);
        let v = self.run.get::<Value>(Query::ParamPart(self.inst, name.into(), i))?;
        self.typed(name, &v)
    }

    /// Another block's parameter as written or defaulted: `auto` and unset give None. Stage 1. Section 2.7.
    pub fn param_of<T: FromValue>(&mut self, of: InstId, name: &str) -> Eval<Option<T>> {
        match self.run.param(of, name)? {
            Some(v) => {
                let v = self.run.world_value(of, name, v)?;
                self.typed(name, &v).map(Some)
            }
            None => Ok(None),
        }
    }

    /// Another block's value: `of.name` exactly as the language reads it (3.1 rule 4). Section 2.7.
    pub fn value_of(&mut self, of: InstId, name: &str) -> Eval<Value> {
        self.run.member_value(of, name, &|code, message| self.run.fail(code, message))
    }

    /// Another block's own typed layout: what its kind's `layout` returned. Section 2.7.
    pub fn layout_of<T: Any + Send + Sync>(&mut self, of: InstId) -> Eval<Arc<T>> {
        self.run.get::<T>(Query::Layout(of))
    }

    /// Another block's nominal plan rectangle in its own frame, which never reads a height (3.2). Section 2.7.
    pub fn plan_extent_of(&mut self, of: InstId) -> Eval<Rect2> {
        self.run.extent(of)
    }

    /// The plan half only of another block's placement: origin and heading, base 0. Section 2.7.
    pub fn plan_of(&mut self, of: InstId) -> Eval<Arc<Local>> {
        self.run.plan_local(of)
    }

    /// Another block's own frame in its context: the plan half composed with `Vertical` (3.2). Section 2.7.
    pub fn local_of(&mut self, of: InstId) -> Eval<Arc<Local>> {
        self.run.get::<Local>(Query::Local(of))
    }

    /// Another block's own frame in the world, with its context (2.5). Section 2.7.
    pub fn placed_of(&mut self, of: InstId) -> Eval<Arc<Placed>> {
        self.run.placed(of)
    }

    /// One nominal anchor of another block, by name. Section 2.7.
    pub fn anchor_of(&mut self, of: InstId, name: &str) -> Eval<Arc<Anchor>> {
        self.run.anchor(of, name)
    }

    /// The names of another block's anchors. Section 2.7.
    pub fn anchors_of(&mut self, of: InstId) -> Eval<Arc<[Sym]>> {
        Ok(self.run.anchor_names(of)?.as_slice().into())
    }

    /// The child instances of another block: the statements of its body and what its kind generates. Section 2.7.
    pub fn children_of(&mut self, of: InstId) -> Eval<Arc<[InstId]>> {
        Ok(self.run.children_of(of)?.as_slice().into())
    }

    /// Every instance a filter admits. It never runs an unrelated `expand` (3.2). Section 2.7.
    pub fn instances(&mut self, filter: &Filter) -> Eval<Arc<[InstId]>> {
        Ok(self.run.instances(filter)?.into())
    }

    /// Another block's nominal footprint in the world. Plan only: it reads no height. Section 2.7.
    pub fn footprint_of(&mut self, of: InstId) -> Eval<Arc<Region2>> {
        self.run.footprint(of)
    }

    /// What a wall-like block is in plan, or None for a block that is no plan member. Section 2.7.
    pub fn member_of(&mut self, of: InstId) -> Eval<Option<Arc<PlanMember>>> {
        let found = self.run.get::<Option<Arc<PlanMember>>>(Query::Member(of))?;
        Ok((*found).clone())
    }

    /// The base elevation; never reads `of`'s plan position. Section 2.7.
    pub fn base_of(&mut self, of: InstId) -> Eval<f64> {
        self.run.base(of)
    }

    /// The resolved top elevation (4.5). Section 2.7.
    pub fn top_of(&mut self, of: InstId) -> Eval<f64> {
        self.run.top(of)
    }

    /// The members of the body `of` belongs to (3.2). Section 2.7.
    pub fn body_of(&mut self, of: InstId) -> Eval<Arc<[InstId]>> {
        Ok(self.run.get::<Vec<InstId>>(Query::BodyOf(of))?.as_slice().into())
    }

    /// The lowest and highest elevation of `cover`'s underside over `under`'s footprint, or None when it does not
    /// lie over it. Section 2.7.
    pub fn soffit_of(&mut self, cover: InstId, under: InstId) -> Eval<Option<(f64, f64)>> {
        Ok(*self.run.get::<Option<(f64, f64)>>(Query::Soffit(cover, under))?)
    }

    /// The floors of a level and what encloses them, from the plan solver (4.7). Section 2.7.
    pub fn level_plan(&mut self, level: InstId) -> Eval<Arc<LevelPlan>> {
        self.run.get::<LevelPlan>(Query::LevelPlan(level))
    }

    /// The rooms of a level, from the plan solver (4.7). Section 2.7.
    pub fn rooms(&mut self, level: InstId) -> Eval<Arc<Rooms>> {
        self.run.get::<Rooms>(Query::Rooms(level))
    }

    /// The layout of a roof assembly, asked for by any member of it, or of a dormer. Section 2.7.
    pub fn roof_layout(&mut self, roof: InstId) -> Eval<Arc<RoofLayout>> {
        self.run.get::<RoofLayout>(Query::RoofLayout(roof))
    }

    /// Stage 3: this instance's own joints (4.6). Section 2.7.
    pub fn joints(&mut self) -> Eval<Arc<MemberJoints>> {
        self.run.get::<MemberJoints>(Query::Joints(self.inst))
    }

    /// Stage 3: own shell, for `claims`. Section 2.7.
    pub fn shell(&mut self) -> Eval<Arc<Vec<Part>>> {
        self.run.get::<Vec<Part>>(Query::Shell(self.inst))
    }

    /// Another block's final solid. Stage 5 only: any earlier call is blocked with `E-STAGE`. Section 2.7.
    pub fn solid_of(&mut self, of: InstId) -> Eval<Arc<Vec<Part>>> {
        Ok(self.run.get::<Carved>(Query::Solid(of))?.parts.clone())
    }

    /// The default of `BlockKind::place`: resolves the standard relation clauses (4.2, 4.3). Section 2.7.
    pub fn standard_placement(&mut self) -> Eval<Local> {
        self.run.standard_placement(self.inst)
    }

    /// The default of `BlockKind::vertical`: reads `on`, `base`, `from … to`, `height`, `top`, `size`. Section 2.7.
    pub fn standard_vertical(&mut self) -> Eval<(f64, Option<f64>)> {
        self.run.standard_vertical(self.inst)
    }

    /// The default of `BlockKind::footprint`: the plan extent, placed. Section 2.7.
    pub fn standard_footprint(&mut self) -> Eval<Arc<Region2>> {
        self.run.standard_footprint(self.inst).map(Arc::new)
    }

    /// The default of `BlockKind::cap_mode`: the schema's. Section 2.7.
    pub fn standard_cap_mode(&mut self) -> Eval<CapMode> {
        Ok(self.run.schema(self.inst)?.under)
    }

    /// The default of `BlockKind::soffit`: (base, top) of the nominal extent where the footprints overlap. Section
    /// 2.7.
    pub fn standard_soffit(&mut self, over: &Region2) -> Eval<Option<(f64, f64)>> {
        let own = self.run.footprint(self.inst)?;
        if own.intersect(over).area() <= A_MIN {
            return Ok(None);
        }
        Ok(Some((self.run.base(self.inst)?, self.run.top(self.inst)?)))
    }

    /// The default of `BlockKind::targets`: a superset of the blocks this one may claim on, from parameters,
    /// footprints and elevations. Section 2.7.
    pub fn standard_targets(&mut self) -> Eval<Vec<InstId>> {
        self.run.standard_targets(self.inst)
    }

    /// The default of `BlockKind::cover`: the region under each envelope cell. Section 2.7.
    pub fn standard_cover(&mut self) -> Eval<Vec<ConvexRegion>> {
        self.run.standard_cover(self.inst)
    }

    /// The default of `BlockKind::claims`: hosted voids, support cuts and declared or automatic passages (4.4,
    /// 4.5). Section 2.7.
    pub fn standard_claims(&mut self) -> Eval<Vec<Claim>> {
        self.run.standard_claims(self.inst)
    }

    /// Emits a diagnostic, which is stored with the memo entry of the running query (3.4). Section 2.7.
    pub fn diag(&mut self, d: Diag) {
        self.run.emit(d);
    }

    // ---- Beside the interface of 2.7 ----

    /// Emits a diagnostic and gives the `Blocked` that a method returns for it.
    pub fn fail(&mut self, d: Diag) -> Blocked {
        self.run.emit(d)
    }

    /// `fail`, with a code and a message, at the block itself.
    pub fn block(&mut self, code: &'static str, message: String) -> Blocked {
        self.run.fail(code, message)
    }

    /// `block`, at one of the block's own fields.
    pub fn fail_at(&mut self, param: &str, code: &'static str, message: String) -> Blocked {
        self.run.field_diag(self.inst, param, code, message)
    }

    /// Emits a warning (`W-…`) or a note (`N-…`), at one of the block's own fields when it is about one. The method goes on.
    pub fn remark(&mut self, param: Option<&str>, code: &'static str, message: String) {
        let _ = match param {
            Some(p) => self.run.field_diag(self.inst, p, code, message),
            None => self.run.fail(code, message),
        };
    }

    /// Adds a fix to the diagnostic that this method emitted last: the parameter set to an expression, or taken out. It has no
    /// effect for a generated block, which has no text that a fix could change.
    pub fn offer(&mut self, title: String, param: &str, value: Option<&str>) {
        let Some(id) = self.run.own_record(self.inst) else { return };
        let value = value.map(|v| ExprSrc(v.into()));
        self.run.amend_last(Fix { title, ops: vec![Op::SetField { id, field: param.into(), value }] });
    }

    /// The kind of another block, and its class.
    pub fn kind_of(&mut self, of: InstId) -> Eval<KindRef> {
        self.run.kind_of(of)
    }

    pub fn class_of(&mut self, of: InstId) -> Eval<Sym> {
        Ok(self.run.schema(of)?.class)
    }

    /// `param`, None while the parameter is `auto` or not set, or when the kind has none of that name.
    pub fn param_opt<T: FromValue>(&mut self, name: &str) -> Eval<Option<T>> {
        match self.run.has_param(self.inst, name)? {
            true => self.param::<Option<T>>(name),
            false => Ok(None),
        }
    }

    /// `param` with the vertices of paths and the points as they are written: in the frame of 4.2 that the field is read
    /// in. A kind builds in its own frame with this, and maps the result through `Placed.frame`.
    pub fn param_raw<T: FromValue>(&mut self, name: &str) -> Eval<T> {
        let v = self.run.get::<Value>(Query::Param(self.inst, name.into()))?;
        self.typed(name, &v)
    }

    /// The material of one of this block's roles (4.8).
    pub fn material(&mut self, role: &str) -> Eval<MaterialId> {
        self.run.material(self.inst, role)
    }

    /// One of the standard anchors (4.3): of the extent, or of an edge; None for another name.
    pub fn standard_anchor(&mut self, name: &str) -> Eval<Option<Anchor>> {
        self.run.standard_anchor(self.inst, name)
    }

    /// The names of those anchors.
    pub fn standard_anchors(&mut self) -> Eval<Vec<Sym>> {
        self.run.standard_anchor_names(self.inst)
    }

    /// The default of `BlockKind::edges`: the path the block follows, without thickness, or its closed `outline` or
    /// `profile`.
    pub fn standard_edges(&mut self) -> Eval<Option<EdgeFaces>> {
        self.run.standard_edges(self.inst)
    }

    /// The plan edges of a block and the faces along them, in its own frame (4.3).
    pub fn edges_of(&mut self, of: InstId) -> Eval<Option<Arc<EdgeFaces>>> {
        self.run.edges_of(of)
    }

    // ---- For what a definition says in its sections (9.4) ----

    /// The definition that this block is an instance of; None for a block of a built-in kind.
    pub fn definition(&mut self) -> Eval<Option<Arc<crate::kinds::defined::DefinedKind>>> {
        self.run.defined_kind(self.inst)
    }

    /// The statements in a section of this block's definition (`DefinedKind::sections`), those of its loops and conditions at
    /// the places that these make. In a `symbol`, `view` is what `view.detail` and the others mean.
    pub fn statements(&mut self, section: RecordId, view: Option<&ViewCx>) -> Eval<Vec<Statement>> {
        self.run.section(self.inst, section, view)
    }

    /// The value of a field of such a statement; None when it is not written. It is evaluated in the body of the definition,
    /// so that points and paths are in this block's own frame as they stand. `at` is the place of the statement, and for the
    /// fields of a section itself, or of the definition, this block.
    pub fn field_at(&mut self, at: InstId, record: RecordId, key: &str, view: Option<&ViewCx>) -> Eval<Option<Value>> {
        self.run.value_in(at, None, record, key, view)
    }

    /// The vertical extent of an instance of a definition.
    pub(crate) fn defined_vertical(&mut self, kind: &crate::kinds::defined::DefinedKind) -> Eval<(f64, Option<f64>)> {
        self.run.defined_vertical(self.inst, kind)
    }

    /// How far this block reaches along its own z. For most blocks that is its top less its base; one that is `in` a roof
    /// plane is longer than it rises, and one `in` a floor lies in it and rises not at all.
    pub fn own_height(&mut self) -> Eval<f64> {
        self.run.own_height(self.inst)
    }

    /// The path that this block follows, `along` it or `from … to`, in its own frame: it begins at the origin. A face at an
    /// end stays in `Path2.ends` (4.3).
    pub fn own_path(&mut self) -> Eval<Option<Arc<Path2>>> {
        self.run.own_path(self.inst)
    }

    /// The same path in the world, its outside on the right of travel also where a mirror has turned it over (4.2).
    pub fn world_path(&mut self) -> Eval<Option<Arc<Path2>>> {
        self.run.world_line(self.inst)
    }

    /// A path that gives this block its shape (`outline`, `profile`), in its own frame and counter-clockwise.
    pub fn own_outline(&mut self, name: &str) -> Eval<Option<Arc<Path2>>> {
        self.run.own_outline(self.inst, name)
    }

    /// The plan half of `placed_of(of).frame`: the own frame in the world, at elevation 0. It reads no height.
    pub fn plan_frame_of(&mut self, of: InstId) -> Eval<Frame> {
        self.run.plan_frame(of)
    }

    /// The nominal top of one segment of a path kind, by its place in the path; the top of any other block (4.5 rule 2).
    pub fn top_of_seg(&mut self, of: InstId, seg: u32) -> Eval<f64> {
        self.run.top_of_seg(of, seg)
    }

    /// The nominal vertical extent as it is stated: the base, and the top unless it is `auto`.
    pub fn vertical_of(&mut self, of: InstId) -> Eval<(f64, Option<f64>)> {
        self.run.vertical(of)
    }

    /// Where this block would stand by its `on` and `base`: what `standard_vertical` starts from.
    pub fn standing(&mut self) -> Eval<f64> {
        self.run.standing_base(self.inst)
    }

    /// The elevation of the underside of a cover, for a block that hangs from it. It reads this block's place only where the
    /// underside may differ from place to place.
    pub fn underside_of(&mut self, cover: InstId) -> Eval<f64> {
        self.run.underside(cover, self.inst)
    }

    /// What a block is in plan: its kind's role, or what its own `plan` says (8.3).
    pub fn plan_role_of(&mut self, of: InstId) -> Eval<PlanRole> {
        self.run.plan_role(of)
    }

    /// The level that a block stands on, directly or through what it stands on.
    pub fn level_under(&mut self, of: InstId) -> Eval<Option<InstId>> {
        self.run.level_under(of)
    }

    /// The storey levels with their elevations, from the lowest up (4.1).
    pub fn storey_levels(&mut self) -> Eval<Vec<(f64, InstId)>> {
        self.run.storey_levels()
    }

    /// The next storey level above an elevation.
    pub fn next_storey(&mut self, above: f64) -> Eval<Option<(f64, InstId)>> {
        self.run.next_storey(above)
    }

    /// The plan extent and the vertical extent of a group, from those of its children (4.3).
    pub fn children_extent(&mut self) -> Eval<Rect2> {
        self.run.union_extent(self.inst)
    }

    pub fn children_vertical(&mut self) -> Eval<(f64, Option<f64>)> {
        self.run.union_vertical(self.inst)
    }

    fn typed<T: FromValue>(&self, name: &str, v: &Value) -> Eval<T> {
        T::from_value(v).ok_or_else(|| {
            let message = format!("the value of `{name}` is not of the type that its kind reads");
            self.run.internal(message)
        })
    }
}
