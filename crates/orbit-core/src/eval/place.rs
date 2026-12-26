//! Work package: foundation. Implements the placement types of 2.5, and standard placement: context and own frames, `on`,
//! `in`, `against`, `at`, headings (4.2, 4.3), extents, footprints and the anchors of a rectangular extent. The faces along
//! edges and the positions on a face are in `faces.rs`, paths and spans in `span.rs`.
//!
//! Of mirrors (I1, 15.4) there is what a frame does by itself: a guest whose host is under the same mirrors is placed in the
//! reflected face, `Run::face_for`. Parameters flagged `handed` are not swapped yet.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub use orbit_base::bundle::HostForm;

use crate::diag::{codes, Fix};
use crate::doc::Op;
use crate::eval::faces::{side_face, FacePlan, Spot, CORNERS, SIDES};
use crate::eval::funcs::{compass_turn, turned_frame};
use crate::eval::param::{world_path, written_z};
use crate::eval::run::Run;
use crate::eval::{Blocked, Eval, Query};
use crate::expr::{Expr, ExprSrc, Node};
use crate::ids::{InstId, Loc, Sym};
use crate::kernel::Region2;
use crate::kinds::AnchorClass;
use crate::lang::expr::checker::diag;
use crate::lang::expr::names::text_of;
use crate::num::{Frame, Rect2, T_IN, T_ON, V2, V3, WORLD_MAX};
use crate::value::{FacePos, Path2, Value};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Local {
    /// the own frame expressed in the context frame
    pub frame: Frame,
    pub within: Within,
    pub how: Placement,
}

/// whose frame `Local.frame` is expressed in
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum Within {
    World,
    Block(InstId),
    Face(AnchorRef),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Placed {
    /// the own frame in the world: +x right, +y forward, +z up; a reflection when mirrored
    pub frame: Frame,
    /// the frame the block's tuples and local paths were read in
    pub context: Frame,
    /// an odd number of the mirrors above this instance are in effect (4.2)
    pub mirrored: bool,
    pub how: Placement,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum Placement {
    /// on a level or a block's top, `at`, `facing`
    Free { support: Option<InstId> },
    /// back or side to a face
    Against { face: AnchorRef, side: Side },
    /// in a face, with a void: the void's middle along the face, and how far above the face's base line the block's base is.
    /// `v` is an elevation, so it is 0 in what `PlanLocal` gives
    Hosted { face: AnchorRef, u: f64, v: f64 },
    /// walls, glazing, railings, parapets; the path is in the world in a `Placed`, in the context frame in a `Local`
    Path {
        support: Option<InstId>,
        path: Arc<Path2>,
    },
    /// beams; the points are in the world in a `Placed`, in the context frame in a `Local`, at the block's base
    Span { a: V3, b: V3 },
    /// stairs
    Rise { from: f64, to: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Side {
    Back,
    Left,
    Right,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Anchor {
    pub name: Sym,
    pub class: AnchorClass,
    pub owner: InstId,
    /// face frame: x left to right seen from outside, y up the face, z out
    pub frame: Frame,
    /// nominal face size along x and y, for positioning; edge length in x; zero for points
    pub extent: V2,
    /// what a void in this face is bounded by (4.4)
    pub host: HostForm,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct AnchorRef {
    pub owner: InstId,
    pub name: Sym,
}

/// What a block's position is read in (4.2): the frame in plan, in the world, and whose it is.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Context {
    pub frame: Frame,
    pub within: Within,
    /// the block that it stands on, which gives its elevation; not a level
    pub support: Option<InstId>,
    /// the frame is that of a face that is not upright, elevation and all: the block's place on it gives its height
    pub sloped: bool,
}

/// The same face frame seen from its other end.
pub(crate) fn turned_over(f: Frame, width: f64) -> Frame {
    Frame { origin: f.origin + f.x * width, x: -f.x, ..f }
}

pub(crate) fn upright(f: &Frame) -> bool {
    f.z.z.abs() < 1e-9
}

/// Makes a right-handed face frame of one that a mirror turned over: "anchors of a mirrored block are ordinary
/// right-handed face frames, computed from the reflected geometry" (4.2). Seen from outside, its other end is the left.
fn righted(f: Frame, width: f64) -> Frame {
    if f.is_reflection() {
        turned_over(f, width)
    } else {
        f
    }
}

fn in_world(p: V3) -> bool {
    [p.x, p.y, p.z].iter().all(|c| c.abs() <= WORLD_MAX)
}

impl Run<'_> {
    // ---- Frames ----

    /// The query `Context(inst)`: the table of 4.2, in plan.
    pub fn read_context(&self, inst: InstId) -> Eval<Context> {
        if let Some(r) = self.own_record(inst).filter(|_| matches!(self.is_kind(inst, "group"), Ok(true))) {
            self.no_mistake(r, None)?;
        }
        let (within, support) = self.surroundings(inst)?;
        let mut sloped = false;
        let frame = match &within {
            Within::Block(b) => self.plan_frame(*b)?,
            Within::Face(f) => {
                let plan = self.face_plan(f)?;
                sloped = !upright(&plan.own);
                self.face_for(inst, f, &plan)?
            }
            Within::World => Frame::WORLD,
        };
        Ok(Context { frame, within, support, sloped })
    }

    /// Whose frame the context is, and what the block stands on. Where that frame lies is not read: a block keeps its place
    /// in a group that moves, and the extent of a group can be known before its place.
    fn surroundings(&self, inst: InstId) -> Eval<(Within, Option<InstId>)> {
        let support = self.support(inst)?;
        for key in ["in", "against"] {
            let Some(face) = self.face_named(inst, key)? else { continue };
            if self.param_if(inst, "datum")?.is_some() {
                let message = format!("`datum` has no effect on a block that is placed `{key}` a face: leave it out");
                return Err(self.field_diag(inst, "datum", codes::E_RELATION, message));
            }
            return Ok((Within::Face(face), support));
        }
        if let Some(face) = self.face_under(inst)? {
            return Ok((Within::Face(face), None));
        }
        let datum = match self.param_if(inst, "datum")? {
            Some(Value::Block(b)) => Some(b),
            _ => support,
        };
        // "The own frame of the enclosing `group` or defined instance, else the world."
        let block = datum.or_else(|| self.parent_of(inst));
        Ok((block.map_or(Within::World, Within::Block), support))
    }

    /// The block named by `on`, when it is not a level. "On the top of block X": its `top_face` is another way to say it.
    pub fn support(&self, inst: InstId) -> Eval<Option<InstId>> {
        let on = match self.param_if(inst, "on")? {
            Some(Value::Block(b)) => b,
            Some(Value::Anchor(a)) if &*a.name == "top_face" => a.owner,
            _ => return Ok(None),
        };
        Ok(Some(on).filter(|_| !matches!(self.is_kind(on, "level"), Ok(true))))
    }

    /// Every block named by `on`: a roof stands on several (6.3).
    pub fn supports(&self, inst: InstId) -> Eval<Vec<InstId>> {
        let one = |v: &Value| match v {
            Value::Block(b) => Some(*b),
            Value::Anchor(a) => Some(a.owner),
            _ => None,
        };
        let named: Vec<InstId> = match self.param_if(inst, "on")? {
            Some(Value::List(v)) => v.iter().filter_map(one).collect(),
            Some(v) => one(&v).into_iter().collect(),
            None => Vec::new(),
        };
        Ok(named.into_iter().filter(|b| !matches!(self.is_kind(*b, "level"), Ok(true))).collect())
    }

    /// The face that a clause names. "A block may be named in place of a face only when it has a single segment: its
    /// right-of-travel face is meant … Otherwise `E-ANCHOR` lists the faces" (4.2).
    pub fn face_named(&self, inst: InstId, key: &str) -> Eval<Option<AnchorRef>> {
        match self.param_if(inst, key)? {
            Some(Value::Anchor(a)) => Ok(Some(a)),
            // "`opening in deck at (…)`" (8.3): of a floor it is the top.
            Some(Value::Block(b)) if key == "in" && &*self.schema(b)?.class == "floor" => {
                Ok(Some(AnchorRef { owner: b, name: "top_face".into() }))
            }
            Some(Value::Block(b)) => {
                let edges = self.edges_of(b)?.filter(|e| !e.path.closed && e.path.pts.len() == 2);
                match edges.filter(|_| key == "in") {
                    Some(_) => Ok(Some(AnchorRef { owner: b, name: "right".into() })),
                    None => Err(self.wants_face(inst, key, b)?),
                }
            }
            _ => Ok(None),
        }
    }

    /// The face that a block stands on, when `on` names one that is not simply the top of a block.
    fn face_under(&self, inst: InstId) -> Eval<Option<AnchorRef>> {
        let face = match self.param_if(inst, "on")? {
            Some(Value::Anchor(a)) if &*a.name != "top_face" => a,
            _ => return Ok(None),
        };
        // "It is accepted for generic solids": the kinds that can lean.
        if !self.has_param(inst, "tilt")? {
            let kind = self.kind_said(inst).unwrap_or_else(|| "block".into());
            let message = format!("a `{kind}` stands plumb: only a `box`, an `extrude` or a `solid` can stand on a face");
            return Err(self.field_diag(inst, "on", codes::E_RELATION, message));
        }
        if self.face_plan(&face)?.own.z.z < 1e-9 {
            let name = format!("{}.{}", self.path_of(face.owner), face.name);
            let message = format!("nothing stands on `{name}`, which does not look up: `against` puts a block beside it");
            return Err(self.field_diag(inst, "on", codes::E_RELATION, message));
        }
        Ok(Some(face))
    }

    /// Whether the block is placed by a position on a face, so that its `at` is a `Pos` (4.3).
    pub fn on_face(&self, inst: InstId) -> Eval<bool> {
        for key in ["in", "against"] {
            if self.param_if(inst, key)?.is_some() {
                return Ok(true);
            }
        }
        for key in ["on", "from"] {
            if matches!(self.param_if(inst, key)?, Some(Value::Anchor(_))) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The mirrors above a block that are in effect, outermost last.
    fn mirrors(&self, inst: InstId) -> Eval<Vec<InstId>> {
        self.mirrors_from(self.parent_of(inst))
    }

    /// The mirrors of a block and of those above it.
    pub fn mirrors_from(&self, block: Option<InstId>) -> Eval<Vec<InstId>> {
        let mut found = Vec::new();
        let mut at = block;
        while let Some(g) = at {
            if matches!(self.param_if(g, "mirror")?, Some(Value::Word(w)) if &*w != "none") {
                found.push(g);
            }
            at = self.parent_of(g);
        }
        Ok(found)
    }

    /// An upright face in the world, in plan, as a block that is placed by it reads it. "Compare the mirrors above the guest
    /// with the mirrors above the host" (4.2 rule 3): under the same ones, the guest stays in the reflected face, where every
    /// position is the mirror image of what it was.
    pub fn face_for(&self, guest: InstId, face: &AnchorRef, plan: &FacePlan) -> Eval<Frame> {
        self.face_under_mirrors(&self.mirrors(guest)?, face, plan)
    }

    /// The same for what stands under the given mirrors.
    pub fn face_under_mirrors(&self, ours: &[InstId], face: &AnchorRef, plan: &FacePlan) -> Eval<Frame> {
        let its = self.mirrors(face.owner)?;
        if ours.iter().any(|g| !its.contains(g)) {
            let name = self.path_of(face.owner);
            let message = format!("this is mirrored and `{name}` is not: put both inside the mirrored group, or both outside");
            return Err(self.fail(codes::E_MIRROR_HOST, message));
        }
        let mut frame = self.plan_frame(face.owner)?.compose(&plan.own);
        if ours != its {
            frame = righted(frame, plan.width);
        }
        // Up a slope is a direction in plan too, so such a face keeps its height.
        if upright(&plan.own) {
            frame.origin.z = 0.0;
        }
        Ok(frame)
    }

    /// The same for what is not a guest: an ordinary frame.
    pub fn face_in_world(&self, face: &AnchorRef) -> Eval<(Frame, FacePlan)> {
        let plan = self.face_plan(face)?;
        let mut frame = righted(self.plan_frame(face.owner)?.compose(&plan.own), plan.width);
        frame.origin.z = 0.0;
        Ok((frame, plan))
    }

    /// "The base line of the host face (the face frame's y = 0)" (4.4).
    pub fn base_line(&self, face: &AnchorRef) -> Eval<f64> {
        if self.face_plan(face)?.standard {
            self.base(face.owner)
        } else {
            Ok(self.anchor(face.owner, &face.name)?.frame.origin.z)
        }
    }

    pub fn context(&self, inst: InstId) -> Eval<Arc<Context>> {
        self.get::<Context>(Query::Context(inst))
    }

    pub fn context_frame(&self, inst: InstId) -> Eval<Frame> {
        Ok(self.context(inst)?.frame)
    }

    /// The elevation of the context frame's origin.
    pub fn context_z(&self, inst: InstId) -> Eval<f64> {
        let cx = self.context(inst)?;
        match (&cx.within, cx.support) {
            (Within::World, _) => Ok(0.0),
            (Within::Block(b), Some(s)) if *b == s => self.top(s),
            (Within::Block(g), None) => self.base(*g),
            // `datum: B` is "in plan only": heights are measured from the block's own base.
            (Within::Block(_), Some(_)) => self.base(inst),
            (Within::Face(_), _) if cx.sloped => Ok(cx.frame.origin.z),
            (Within::Face(f), _) => self.base_line(f),
        }
    }

    pub fn plan_local(&self, inst: InstId) -> Eval<Arc<Local>> {
        self.get::<Local>(Query::PlanLocal(inst))
    }

    /// The own frame in the world, in plan: heading and mirror, at elevation 0.
    pub fn plan_frame(&self, inst: InstId) -> Eval<Frame> {
        Ok(*self.get::<Frame>(Query::PlanPlaced(inst))?)
    }

    pub fn read_plan_frame(&self, inst: InstId) -> Eval<Frame> {
        let local = self.plan_local(inst)?;
        let free = matches!(local.how, Placement::Free { .. });
        if let (Some(on), None) = (self.context(inst)?.support.filter(|_| free), self.param_if(inst, "at")?) {
            self.check_middle(on)?;
        }
        let context = self.context(inst)?;
        let mut frame = context.frame.compose(&local.frame);
        // On a slope the place is what gives the height.
        if !context.sloped {
            frame.origin.z = 0.0;
        }
        if !in_world(frame.origin) {
            let message = format!("this lies more than {WORLD_MAX} m from the origin of the document");
            return Err(self.fail(codes::E_RANGE, message));
        }
        Ok(frame)
    }

    /// The tilt and the roll of a generic solid (8.3).
    pub fn lean(&self, inst: InstId) -> Eval<Option<(f64, f64)>> {
        let tilt = self.length_if(inst, "tilt")?.unwrap_or(0.0);
        let roll = self.length_if(inst, "roll")?.unwrap_or(0.0);
        Ok((tilt != 0.0 || roll != 0.0).then_some((tilt, roll)))
    }

    /// `Local`: `PlanLocal` composed with `Vertical` (3.2). The tilt and the roll come after the heading.
    pub fn read_local(&self, inst: InstId) -> Eval<Local> {
        let plan = self.plan_local(inst)?;
        let mut local = (*plan).clone();
        let context = self.context(inst)?;
        if !context.sloped {
            let up = self.base(inst)? - self.context_z(inst)?;
            match context.within {
                // Up a face is its y.
                Within::Face(_) => local.frame.origin.y = up,
                _ => local.frame.origin.z = up,
            }
            match &mut local.how {
                Placement::Hosted { v, .. } => *v = up,
                Placement::Span { a, b } => (a.z, b.z) = (up, up),
                _ => {}
            }
        }
        if let Some((tilt, roll)) = self.lean(inst)? {
            local.frame = local.frame.compose(&turned_frame(V3::ZERO, 0.0, tilt, roll));
        }
        if matches!(local.how, Placement::Free { .. }) && self.rises(inst)? {
            if let (from, Some(to)) = self.vertical(inst)? {
                local.how = Placement::Rise { from, to };
            }
        }
        Ok(local)
    }

    pub fn read_placed(&self, inst: InstId) -> Eval<Placed> {
        // What has no place in plan has none.
        self.plan_frame(inst)?;
        let local = self.get::<Local>(Query::Local(inst))?;
        let read = self.context(inst)?;
        let mut context = read.frame;
        if !read.sloped {
            context.origin.z = self.context_z(inst)?;
        }
        let frame = self.world_frame(inst)?;
        if !in_world(frame.origin) {
            let message = format!("this lies more than {WORLD_MAX} m from the origin of the document");
            return Err(self.fail(codes::E_RANGE, message));
        }
        let how = match &local.how {
            Placement::Path { support, path } => {
                Placement::Path { support: *support, path: Arc::new(world_path(path, &context)) }
            }
            Placement::Span { a, b } => Placement::Span { a: context.point(*a), b: context.point(*b) },
            how => how.clone(),
        };
        Ok(Placed { frame, context, mirrored: frame.is_reflection(), how })
    }

    /// The own frame in the world. It never reads where the group round the block stands in height, which is a matter of the
    /// blocks in the group: the anchors of a block are made from this, and may give another block of the group its height.
    pub fn world_frame(&self, inst: InstId) -> Eval<Frame> {
        let mut frame = self.plan_frame(inst)?;
        if !self.context(inst)?.sloped {
            frame.origin.z = self.base(inst)?;
        }
        Ok(match self.lean(inst)? {
            Some((tilt, roll)) => frame.compose(&turned_frame(V3::ZERO, 0.0, tilt, roll)),
            None => frame,
        })
    }

    /// The nominal height of a face. That of an upright one is a matter of heights alone.
    pub fn face_height(&self, face: &AnchorRef) -> Eval<f64> {
        if self.face_plan(face)?.standard {
            Ok(self.top(face.owner)? - self.base(face.owner)?)
        } else {
            Ok(self.anchor(face.owner, &face.name)?.extent.y)
        }
    }

    pub fn placed(&self, inst: InstId) -> Eval<Arc<Placed>> {
        self.get::<Placed>(Query::Placed(inst))
    }

    /// The axes along which an offset from one of a block's anchors is read: in plan, unless it has a height too.
    pub fn own_axes(&self, inst: InstId, solid: bool) -> Eval<Frame> {
        if self.is_kind(inst, "level")? {
            return Ok(Frame::WORLD);
        }
        if solid || self.lean(inst)?.is_some() {
            Ok(self.world_frame(inst)?)
        } else {
            self.plan_frame(inst)
        }
    }

    // ---- Standard placement (4.2, 4.3) ----

    /// Where the block is in its context, in plan: `at`, or centred on what it stands on, turned by `facing` or `rotated`,
    /// and for a group reflected by `mirror`.
    pub fn standard_placement(&self, inst: InstId) -> Eval<Local> {
        let (within, support) = self.surroundings(inst)?;
        if let Within::Face(face) = &within {
            return if self.param_if(inst, "in")?.is_some() {
                self.hosted(inst, face)
            } else if self.param_if(inst, "against")?.is_some() {
                self.against(inst, face)
            } else {
                self.on_slope(inst, face)
            };
        }
        if let Some(path) = self.path_in_context(inst)? {
            return self.along(inst, within, support, path);
        }
        let at = self.param_if(inst, "at")?;
        let origin = match &at {
            Some(Value::Vec(v, _)) => Some(v.xy()),
            Some(Value::Point(p)) => Some(self.context_frame(inst)?.local_point(*p).xy()),
            // `on B.top_face`: a position on that face, whose corner is the low corner of the extent.
            Some(Value::Pos(pos)) if support.is_some() => match support {
                Some(on) => Some(self.on_top(inst, on, pos)?),
                None => None,
            },
            None => None,
            Some(_) => {
                let message = "`at` takes a point here, and this is a position on a face".into();
                return Err(self.field_diag(inst, "at", codes::E_TYPE, message));
            }
        };
        let turn = self.heading(inst, origin)?;
        let mut frame = turned_frame(V3::ZERO, turn, 0.0, 0.0);
        self.reflect(inst, &mut frame)?;
        let origin = match (origin, support) {
            (Some(p), _) => p,
            (None, Some(on)) => self.centred(inst, on, &within, &frame)?,
            (None, None) => V2::ZERO,
        };
        self.check_at(inst, &within, support, origin)?;
        frame.origin = origin.with_z(0.0);
        Ok(Local { frame, within, how: Placement::Free { support } })
    }

    /// "Reflects everything inside across the plane x = 0 (or y = 0) of that frame" (4.2).
    fn reflect(&self, inst: InstId, frame: &mut Frame) -> Eval<()> {
        match self.param_if(inst, "mirror")? {
            Some(Value::Word(w)) if &*w == "x" => frame.x = -frame.x,
            Some(Value::Word(w)) if &*w == "y" => frame.y = -frame.y,
            _ => {}
        }
        Ok(())
    }

    fn on_top(&self, inst: InstId, on: InstId, pos: &FacePos) -> Eval<V2> {
        let r = self.extent(on)?;
        let own = Frame { origin: r.min.with_z(0.0), ..Frame::WORLD };
        let size = r.size();
        let face = FacePlan { own, width: size.x, from_right: false, host: HostForm::None, standard: true };
        let world = || Ok(self.plan_frame(on)?.compose(&own));
        let spot = self.spot(pos, &face, 0.0, &world, &|c, m| self.field_diag(inst, "at", c, m))?;
        Ok(r.min + V2::new(spot.u, spot.v.map_or(size.y / 2.0, |v| v.of(size.y))))
    }

    /// The position that `at` gives on a face, `center` when it is left out.
    fn position(&self, inst: InstId) -> Eval<Arc<FacePos>> {
        match self.param_if(inst, "at")? {
            Some(Value::Pos(p)) => Ok(p),
            None => Ok(Arc::new(FacePos::Center)),
            // The default of the classes that are hosted (8.6).
            Some(Value::Word(w)) if &*w == "center" => Ok(Arc::new(FacePos::Center)),
            Some(_) => {
                let message = "`at` takes a position on the face here: a length from its left end, `center`, `left(d)`, …";
                Err(self.field_diag(inst, "at", codes::E_TYPE, message.into()))
            }
        }
    }

    fn spot_of(&self, inst: InstId, face: &FacePlan, w: f64) -> Eval<Spot> {
        let world = || self.context_frame(inst);
        self.spot(&*self.position(inst)?, face, w, &world, &|c, m| self.field_diag(inst, "at", c, m))
    }

    pub fn no_heading(&self, inst: InstId, why: &str) -> Eval<()> {
        for key in ["facing", "rotated"] {
            if self.length_if(inst, key)?.is_some_and(|a| a != 0.0) || self.is_given(inst, key)? {
                let message = format!("{why}: leave `{key}` out");
                return Err(self.field_diag(inst, key, codes::E_PARAM_BOTH, message));
            }
        }
        Ok(())
    }

    fn sized(&self, inst: InstId) -> Eval<Rect2> {
        let own = self.extent(inst)?;
        if own.is_empty() {
            let message = "this has no extent to be placed by: give it an `at` that is a point".into();
            return Err(self.fail(codes::E_ON_NOWHERE, message));
        }
        Ok(own)
    }

    /// "`against F` puts a free-standing block's back flush with a vertical face" (4.3), or the side that `side` names. The
    /// frame is that of the face: x along it, y up, z out.
    fn against(&self, inst: InstId, name: &AnchorRef) -> Eval<Local> {
        let face = self.face_plan(name)?;
        if !upright(&face.own) {
            let message = format!("`against` takes an upright face, and `{}.{}` leans", self.path_of(name.owner), name.name);
            return Err(self.field_diag(inst, "against", codes::E_RELATION, message));
        }
        self.no_heading(inst, "`against` turns the block already")?;
        let side = match self.param_if(inst, "side")? {
            Some(Value::Word(w)) if &*w == "left" => Side::Left,
            Some(Value::Word(w)) if &*w == "right" => Side::Right,
            _ => Side::Back,
        };
        // Each keeps its own +z up the face, and x × y = z.
        let (x, y) = match side {
            Side::Back => (-V3::X, V3::Z),
            Side::Left => (V3::Z, V3::X),
            Side::Right => (-V3::Z, -V3::X),
        };
        let mut frame = Frame { origin: V3::ZERO, x, y, z: V3::Y };
        self.reflect(inst, &mut frame)?;
        let own = self.sized(inst)?;
        let corner = |x: f64, y: f64| frame.vector(V3::new(x, y, 0.0));
        let ends = [corner(own.min.x, own.min.y), corner(own.max.x, own.max.y)];
        let along = (ends.iter().map(|p| p.x).fold(f64::INFINITY, f64::min), ends.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max));
        let back = ends.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
        let u = self.spot_of(inst, &face, along.1 - along.0)?.u;
        frame.origin = V3::new(u - (along.0 + along.1) / 2.0, 0.0, -back);
        Ok(Local { frame, within: Within::Face(name.clone()), how: Placement::Against { face: name.clone(), side } })
    }

    /// `in F`: "the host's face frame moved to the unit's bottom-left corner and labelled like every own frame: x along the
    /// face, y into the host, z up the face" (9.4). The hole itself is a claim.
    fn hosted(&self, inst: InstId, name: &AnchorRef) -> Eval<Local> {
        let face = self.face_plan(name)?;
        self.no_heading(inst, "a block in a face looks the way the face does")?;
        let (w, middle) = self.guest(inst)?;
        let spot = self.spot_of(inst, &face, w)?;
        let mut frame = Frame { origin: V3::ZERO, x: V3::X, y: -V3::Z, z: V3::Y };
        // A block of a definition can be turned over in its hole, end for end. "`hinge: right` on an instance mirrors the unit
        // within its void, and `swing: out` turns it to the host's other face; both are applied by the engine" (8.6).
        let defined = self.defined_kind(inst)?;
        let word = |key: &str, word: &str| -> Eval<bool> {
            Ok(defined.is_some() && matches!(self.param_if(inst, key)?, Some(Value::Word(w)) if &*w == word))
        };
        if defined.as_ref().is_some_and(|k| &*k.schema.class == "door") {
            if word("hinge", "right")? {
                frame.x = -frame.x;
            }
            if word("swing", "out")? {
                if let HostForm::Slab { thickness: d } | HostForm::Sloped { thickness: d, .. } | HostForm::Framed { depth: d, .. } = face.host {
                    frame.y = -frame.y;
                    frame.origin.z = -d;
                }
            }
        }
        match self.param_if(inst, "mirror")? {
            Some(Value::Word(w)) if &*w == "x" => frame.x = -frame.x,
            Some(Value::Word(w)) if &*w == "y" => {
                let message = "`mirror: y` would put this on the far side of its host: a block in a face is mirrored along it, `x`";
                return Err(self.field_diag(inst, "mirror", codes::E_RELATION, message.into()));
            }
            _ => {}
        }
        frame.origin.x = spot.u - middle * frame.x.x;
        if !upright(&face.own) {
            // Up a slope is a direction in plan too, so the position alone says where the block is.
            let up = self.anchor(name.owner, &name.name)?.extent.y;
            let own = self.length_up(inst, name)?;
            frame.origin.y = spot.v.map_or(up / 2.0, |v| v.of(up)) - own / 2.0;
            // "In a floor or roof face, `at` is a point in the host's frame" (8.3).
            if &*name.name == "top_face" && &*self.schema(inst)?.class == "opening" {
                if let FacePos::Uv(u, v, false) = &*self.position(inst)? {
                    if let FacePos::At(u) = **u {
                        frame.origin.x = u - face.own.origin.x - middle * frame.x.x;
                        frame.origin.y = v - face.own.origin.y - own / 2.0;
                    }
                }
            }
        }
        let how = Placement::Hosted { face: name.clone(), u: spot.u, v: frame.origin.y };
        Ok(Local { frame, within: Within::Face(name.clone()), how })
    }

    /// How far a block that is `in` a face that leans or lies flat reaches up that face; 0 for one with a `profile`, which is
    /// placed by the origin of that.
    pub fn length_up(&self, inst: InstId, face: &AnchorRef) -> Eval<f64> {
        if self.param_if(inst, "profile")?.is_some() {
            return Ok(0.0);
        }
        match self.param_if(inst, "height")? {
            Some(Value::Word(w)) if &*w == "full" => Ok(self.anchor(face.owner, &face.name)?.extent.y),
            _ => Ok(self.length_if(inst, "height")?.unwrap_or(0.0)),
        }
    }

    /// How far a block reaches along its own z: the difference of its elevations, but for one in a face that is not upright.
    pub fn own_height(&self, inst: InstId) -> Eval<f64> {
        if let Some(face) = self.face_named(inst, "in")? {
            if !upright(&self.face_plan(&face)?.own) {
                return self.length_up(inst, &face);
            }
        }
        Ok(self.top(inst)? - self.base(inst)?)
    }

    /// The width of a hosted block's void, and where its middle is in the block's own frame. "An `opening` with a written
    /// `profile` is placed by the profile's origin" (4.4).
    pub fn guest(&self, inst: InstId) -> Eval<(f64, f64)> {
        if self.param_if(inst, "profile")?.is_some() {
            return Ok((0.0, 0.0));
        }
        // "The default is `rect(width, height)`", from the block's origin (9.4).
        if self.defined_by(inst)?.is_some() {
            if let Some(w) = self.length_if(inst, "width")? {
                return Ok((w, w / 2.0));
            }
        }
        let own = self.sized(inst)?;
        let rough = self.schema(inst)?.outputs.iter().any(|o| &*o.name == "rough_width");
        let w = match self.raw_if(inst, "rough_width", rough)? {
            Some(Value::Length(w)) => w,
            _ => own.size().x,
        };
        Ok((w, own.center().x))
    }

    fn raw_if(&self, inst: InstId, name: &str, has: bool) -> Eval<Option<Value>> {
        has.then(|| self.raw_value(inst, name)).transpose()
    }

    /// "Its origin at the face position, its base in the plane" (4.2), its +y up the slope. A position without a second part
    /// is half way up.
    fn on_slope(&self, inst: InstId, name: &AnchorRef) -> Eval<Local> {
        let face = self.face_plan(name)?;
        let spot = self.spot_of(inst, &face, 0.0)?;
        let up = self.anchor(name.owner, &name.name)?.extent.y;
        let at = V2::new(spot.u, spot.v.map_or(up / 2.0, |v| v.of(up)));
        let frame = turned_frame(at.with_z(0.0), self.heading(inst, Some(at))?, 0.0, 0.0);
        let how = Placement::Free { support: Some(name.owner) };
        Ok(Local { frame, within: Within::Face(name.clone()), how })
    }

    fn heading(&self, inst: InstId, at: Option<V2>) -> Eval<f64> {
        let facing = self.param_if(inst, "facing")?;
        let rotated = self.length_if(inst, "rotated")?;
        let toward = |p: V2| {
            let d = p - at.unwrap_or(V2::ZERO);
            if at.is_none() || d.length() < T_ON {
                let message = "`toward` needs a point away from this block, which needs an `at`".into();
                return Err(self.field_diag(inst, "facing", codes::E_RANGE, message));
            }
            Ok(libm::atan2(-d.x, d.y))
        };
        match (facing, rotated) {
            (Some(_), Some(_)) => {
                let message = "`facing` and `rotated` both give the direction: keep one".into();
                Err(self.field_diag(inst, "facing", codes::E_PARAM_BOTH, message))
            }
            (None, a) => Ok(a.unwrap_or(0.0)),
            (Some(Value::Word(w)), None) => Ok(compass_turn(&w).unwrap_or(0.0)),
            (Some(Value::Angle(a)), None) => Ok(a),
            (Some(Value::Point(p)), None) => toward(self.context_frame(inst)?.local_point(p).xy()),
            (Some(Value::Vec(v, _)), None) => toward(v.xy()),
            (Some(_), None) => {
                let message = "`facing` takes a direction".into();
                Err(self.field_diag(inst, "facing", codes::E_TYPE, message))
            }
        }
    }

    /// "A block `on B` with no `at` is centred on `B`'s plan bounds" (4.2): the origin, in the context, that puts the middle
    /// of this block there.
    fn centred(&self, inst: InstId, on: InstId, within: &Within, turned: &Frame) -> Eval<V2> {
        let below = self.extent(on)?;
        if below.is_empty() {
            let name = self.path_of(on);
            return Err(self.fail(codes::E_ON_NOWHERE, format!("`{name}` has no extent to be centred on")));
        }
        let middle = below.center().with_z(0.0);
        let own = self.extent(inst)?;
        if own.is_empty() {
            return Err(self.fail(codes::E_ON_NOWHERE, "this has no extent to be centred by: give it an `at`".into()));
        }
        let middle = match within {
            Within::Block(b) if *b == on => middle,
            _ => self.context_frame(inst)?.local_point(self.plan_frame(on)?.point(middle)),
        };
        Ok((middle - turned.vector(own.center().with_z(0.0))).xy())
    }

    /// When that centre does not lie on `B`'s footprint it is `E-ON-NOWHERE`. A footprint lies in the world, so this is
    /// asked when the block has its place there.
    fn check_middle(&self, on: InstId) -> Eval<()> {
        let middle = self.plan_frame(on)?.point(self.extent(on)?.center().with_z(0.0));
        if self.footprint(on)?.contains(middle.xy()) {
            return Ok(());
        }
        let name = self.path_of(on);
        Err(self.fail(codes::E_ON_NOWHERE, format!("the middle of `{name}` is not on it, so this needs an `at`")))
    }

    /// `W-AT-Z` and `W-ON-OUTSIDE` (4.2), for an `at` that is written as a tuple.
    fn check_at(&self, inst: InstId, within: &Within, support: Option<InstId>, origin: V2) -> Eval<()> {
        let Some(r) = self.own_record(inst) else { return Ok(()) };
        let source = self.get::<Option<Expr>>(Query::Source(r, "at".into()))?;
        let Some(e) = source.as_ref().as_ref() else { return Ok(()) };
        let at = Loc { record: r, field: Some("at".into()), tokens: Some(e.tokens) };
        if written_z(e) {
            let message = "the height in this `at` is not used: the block takes its elevation from `on` or `base`";
            let mut d = diag(codes::W_AT_Z, message.into());
            d.at = Some(at.clone());
            self.emit(d);
        }
        let (Some(on), Node::Tuple(_)) = (support, &e.node) else { return Ok(()) };
        if *within != Within::Block(on) || self.is_kind(on, "group")? {
            return Ok(());
        }
        let bounds = self.extent(on)?;
        let beyond = |p: V2| {
            let out = |x: f64, a: f64, b: f64| x < a - T_IN || x > b + T_IN;
            out(p.x, bounds.min.x, bounds.max.x) || out(p.y, bounds.min.y, bounds.max.y)
        };
        if !beyond(origin) || !beyond(V2::ZERO) {
            return Ok(());
        }
        let name = self.path_of(on);
        let message = format!(
            "this lies outside `{name}`: a tuple is measured from the origin of `{name}`, which lies outside it too"
        );
        let mut d = diag(codes::W_ON_OUTSIDE, message);
        let text = self.doc.records.get(&r).and_then(|r| text_of(r, "at"));
        if let (Some(text), Some(on)) = (text, self.own_record(on)) {
            let value = format!("{}.sw + {text}", on.spelled());
            d.fixes.push(Fix {
                title: format!("measure from the corner of `{name}`"),
                ops: vec![Op::SetField { id: r, field: "at".into(), value: Some(ExprSrc(value.as_str().into())) }],
            });
        }
        d.at = Some(at);
        self.emit(d);
        Ok(())
    }

    /// A diagnostic at the field of a block.
    pub fn field_diag(&self, inst: InstId, key: &str, code: &'static str, message: String) -> Blocked {
        match self.own_record(inst) {
            Some(r) => self.at_field(r, key, code, message),
            None => self.fail(code, message),
        }
    }

    // ---- Extents ----

    pub fn extent(&self, inst: InstId) -> Eval<Rect2> {
        Ok(*self.get::<Rect2>(Query::PlanExtent(inst))?)
    }

    /// The extent of a group: the union of its children's plan extents, each carried through the child's `Local` frame. A
    /// child that is placed by a world point or relative to a block outside the instance is left out (4.3).
    pub fn union_extent(&self, group: InstId) -> Eval<Rect2> {
        let mut all = Rect2::EMPTY;
        for child in self.children_of(group)?.iter() {
            if !self.is_placed(*child)? {
                continue;
            }
            let Some(frame) = self.frame_within(*child, group)? else { continue };
            let own = self.extent(*child)?;
            if own.is_empty() {
                continue;
            }
            let corners = [own.min, V2::new(own.max.x, own.min.y), own.max, V2::new(own.min.x, own.max.y)];
            all = all.union(&Rect2::from_points(corners.map(|p| frame.point(p.with_z(0.0)).xy())));
        }
        Ok(all)
    }

    /// The own frame of a block in that of a group round it, in plan, from the plan halves of the blocks between them; None
    /// when its place depends on something outside the group, or on where the group is.
    pub fn frame_within(&self, inst: InstId, group: InstId) -> Eval<Option<Frame>> {
        let mut at = inst;
        let mut whole = Frame::WORLD;
        for _ in 0..=self.limits.chain {
            if at == group {
                return Ok(Some(whole));
            }
            if !self.is_inside(at, group) || self.by_point(at)? {
                return Ok(None);
            }
            // What stands on a slope, or against a face that only its kind knows, is left out: such a face is known in the
            // world.
            let mut face = None;
            for key in ["in", "against"] {
                if face.is_none() {
                    face = self.face_named(at, key)?;
                }
            }
            let known = match &face {
                Some(f) => self.flat_face(f)?.is_some(),
                None => !matches!(self.param_if(at, "on")?, Some(Value::Anchor(a)) if &*a.name != "top_face"),
            };
            if !known {
                return Ok(None);
            }
            let local = self.plan_local(at)?;
            whole = local.frame.compose(&whole);
            at = match &local.within {
                Within::World => return Ok(None),
                Within::Block(b) => *b,
                Within::Face(f) => {
                    let Some(face) = self.flat_face(f)? else { return Ok(None) };
                    whole = face.own.compose(&whole);
                    f.owner
                }
            };
        }
        Ok(None)
    }

    /// A block with a place of its own: a physical one, a group or an instance of a definition.
    pub fn is_placed(&self, inst: InstId) -> Eval<bool> {
        Ok(self.is_composed(inst)? || self.behaviour(inst).is_ok_and(|k| k.schema().flags.physical))
    }

    pub fn is_inside(&self, inst: InstId, group: InstId) -> bool {
        self.node(inst).is_some_and(|n| n.outward().skip(1).any(|n| n.id == group))
    }

    /// Whether a position in the world decides the block's place, as the checker sees it: to evaluate it could ask for the
    /// very frame that the extent is wanted for.
    fn by_point(&self, inst: InstId) -> Eval<bool> {
        match self.own_record(inst) {
            Some(r) => Ok(!self.checked(r)?.world.is_empty()),
            None => Ok(false),
        }
    }

    pub fn footprint(&self, inst: InstId) -> Eval<Arc<Region2>> {
        self.get::<Region2>(Query::Footprint(inst))
    }

    /// "Default: the plan extent, placed."
    pub fn standard_footprint(&self, inst: InstId) -> Eval<Region2> {
        let r = self.extent(inst)?;
        let frame = self.plan_frame(inst)?;
        if r.is_empty() {
            return Ok(Region2::default());
        }
        let mut pts = [r.min, V2::new(r.max.x, r.min.y), r.max, V2::new(r.min.x, r.max.y)]
            .map(|p| frame.point(p.with_z(0.0)).xy())
            .to_vec();
        if frame.is_reflection() {
            pts.reverse();
        }
        let path = Path2 { pts, closed: true, ..Path2::default() };
        Region2::from_path(&path).map_err(|e| self.fail(codes::E_PATH, format!("this has no plan: {e}")))
    }

    // ---- Anchors (4.3) ----

    pub fn anchor(&self, inst: InstId, name: &str) -> Eval<Arc<Anchor>> {
        self.get::<Anchor>(Query::Anchor(inst, name.into()))
    }

    pub fn anchor_names(&self, inst: InstId) -> Eval<Arc<Vec<Sym>>> {
        self.get::<Vec<Sym>>(Query::Anchors(inst))
    }

    /// One of the standard anchors (4.3): of an edge, or on the nominal extent; None for a name that is none of them.
    pub fn standard_anchor(&self, inst: InstId, name: &str) -> Eval<Option<Anchor>> {
        if let Some(a) = self.edge_anchor(inst, name)? {
            return Ok(Some(a));
        }
        if SIDES.contains(&name) && self.edges_of(inst)?.is_some_and(|e| !e.path.closed) {
            return Ok(None);
        }
        let class = if SIDES.contains(&name) || matches!(name, "top_face" | "bottom_face") {
            AnchorClass::Face
        } else if CORNERS.contains(&name) {
            AnchorClass::Point
        } else {
            return Ok(None);
        };
        let r = self.extent(inst)?;
        if r.is_empty() {
            return Err(self.fail(codes::E_ANCHOR, format!("`{}` has no extent, and so no anchors", self.path_of(inst))));
        }
        let own = self.world_frame(inst)?;
        let make = |origin: V3, x: V3, y: V3, z: V3, extent: V2, host| {
            let local = Frame { origin, x, y, z };
            let frame = righted(own.compose(&local), extent.x);
            Ok(Some(Anchor { name: name.into(), class, owner: inst, frame, extent, host }))
        };
        if class == AnchorClass::Point {
            let p = match name {
                "sw" => r.min,
                "se" => V2::new(r.max.x, r.min.y),
                "ne" => r.max,
                "nw" => V2::new(r.min.x, r.max.y),
                _ => r.center(),
            };
            return make(p.with_z(0.0), V3::X, V3::Y, V3::Z, V2::ZERO, HostForm::None);
        }
        let size = r.size();
        let h = self.top(inst)? - self.base(inst)?;
        let slab = |thickness| HostForm::Slab { thickness };
        let (x, y, z) = (V3::X, V3::Y, V3::Z);
        // Seen from outside: x from left to right, y up the face, z out toward the viewer.
        match name {
            "top_face" => make(r.min.with_z(h), x, y, z, size, slab(h)),
            "bottom_face" => make(V3::new(r.min.x, r.max.y, 0.0), x, -y, -z, size, slab(h)),
            _ => {
                let (f, width, deep) = side_face(&r, name);
                make(f.origin, f.x, f.y, f.z, V2::new(width, h), slab(deep))
            }
        }
    }
}
