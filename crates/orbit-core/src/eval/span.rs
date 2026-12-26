//! Work package: foundation. The paths that blocks follow (4.2, 4.3): `along PATH`, and `from A to B` between points and
//! faces, with the face kept at the end it cuts.

use std::sync::Arc;

use crate::diag::codes;
use crate::eval::funcs::{reversed, ring_area};
use crate::eval::place::{AnchorRef, Local, Placement, Within};
use crate::eval::param::metres;
use crate::eval::run::Run;
use crate::eval::{Eval, Query};
use crate::ids::{InstId, Sym};
use crate::kinds::EdgeFaces;
use crate::num::{Frame, MIN_FEATURE, TOL, V2, V3};
use crate::types::Type;
use crate::value::{FacePos, Path2, Value};

/// One end of a span, in the context frame.
enum End {
    At(V2),
    Face { name: AnchorRef, frame: Frame, width: f64 },
}

impl End {
    fn name(&self) -> Option<AnchorRef> {
        match self {
            End::At(_) => None,
            End::Face { name, .. } => Some(name.clone()),
        }
    }
}

/// The foot of the perpendicular from a point on a face, and how far along the face it is.
fn foot(p: V2, face: &Frame) -> (V2, f64) {
    let from = p.with_z(0.0) - face.origin;
    let q = p.with_z(0.0) - face.z * from.dot(face.z);
    ((q).xy(), from.dot(face.x))
}

impl Run<'_> {
    /// The kind spans two elevations: a stair, whose `from` is a height.
    pub fn rises(&self, inst: InstId) -> Eval<bool> {
        Ok(matches!(self.type_of(inst, "from")?, Some(Type::Height | Type::Elev)))
    }

    /// The kind spans two points or faces.
    fn spans(&self, inst: InstId) -> Eval<bool> {
        Ok(matches!(self.type_of(inst, "from")?, Some(Type::Point | Type::Anchor(_))))
    }

    /// The path that a block follows, as it is written in its context frame, with the points of the world taken into that
    /// frame; None for a block that follows none. Counter-clockwise when it is closed.
    pub fn path_in_context(&self, inst: InstId) -> Eval<Option<Arc<Path2>>> {
        let along = match self.param_if(inst, "along")? {
            Some(Value::Path(p)) => Some(p),
            _ => None,
        };
        if !self.spans(inst)? {
            return along.map(|p| self.localised(&p, &|| self.context_frame(inst)).map(Arc::new)).transpose();
        }
        let ends = (self.param_if(inst, "from")?, self.param_if(inst, "to")?);
        match (along, ends) {
            (None, (None, None)) => Ok(None),
            (Some(p), (None, None)) => {
                if self.param_if(inst, "at")?.is_some() {
                    return Err(self.no_at(inst));
                }
                Ok(Some(Arc::new(self.localised(&p, &|| self.context_frame(inst))?)))
            }
            (Some(_), _) => {
                let message = "`along` and `from … to` both give the path: keep one".into();
                Err(self.field_diag(inst, "along", codes::E_PARAM_BOTH, message))
            }
            (None, (Some(a), Some(b))) => {
                let (a, b) = (self.end_of(inst, "from", a)?, self.end_of(inst, "to", b)?);
                self.span(inst, &a, &b).map(|p| Some(Arc::new(p)))
            }
            (None, (Some(_), None)) => {
                Err(self.field_diag(inst, "from", codes::E_TYPE, "`from` needs a `to`".into()))
            }
            (None, (None, Some(_))) => {
                Err(self.field_diag(inst, "to", codes::E_TYPE, "`to` needs a `from`".into()))
            }
        }
    }

    /// "On these `at` is only the position on a `from` face" (4.2).
    fn no_at(&self, inst: InstId) -> crate::eval::Blocked {
        let message = "this follows a path: `at` is only for a position on the face that it runs `from`";
        self.field_diag(inst, "at", codes::E_RELATION, message.into())
    }

    /// A path with every vertex in one frame. Vertices that are points already are moved into it from the world.
    pub fn localised(&self, p: &Path2, frame: &dyn Fn() -> Eval<Frame>) -> Eval<Path2> {
        let mut q = p.clone();
        q.fixed.resize(q.pts.len(), false);
        q.labels.resize(q.pts.len(), None);
        if q.fixed.iter().any(|f| *f) {
            let frame = frame()?;
            let local = |v: V2| frame.local_point(v.with_z(0.0)).xy();
            let all = q.fixed.iter().all(|f| *f);
            for (v, _) in q.pts.iter_mut().zip(&q.fixed).filter(|(_, f)| **f) {
                *v = local(*v);
            }
            if all {
                q.holes.iter_mut().flatten().for_each(|v| *v = local(*v));
            }
        }
        let world = !q.fixed.is_empty() && q.fixed.iter().all(|f| *f);
        q.fixed.iter_mut().for_each(|f| *f = false);
        // A path of the world has its outside on the right there. Seen in a mirror that is the left.
        if world && !q.closed && frame()?.is_reflection() {
            q = reversed(&q);
        }
        if q.closed && ring_area(&q.pts) < 0.0 {
            q = reversed(&q);
        }
        Ok(q)
    }

    /// A path that gives a block its own shape, in its own frame (4.2).
    pub fn own_outline(&self, inst: InstId, name: &str) -> Eval<Option<Arc<Path2>>> {
        match self.param_if(inst, name)? {
            Some(Value::Path(p)) => {
                Ok(Some(Arc::new(self.localised(&p, &|| self.plan_frame(inst))?)))
            }
            _ => Ok(None),
        }
    }

    /// The path that a block follows, in its own frame: it begins at the origin.
    pub fn own_path(&self, inst: InstId) -> Eval<Option<Arc<Path2>>> {
        let Some(p) = self.path_in_context(inst)? else { return Ok(None) };
        let mut q = (*p).clone();
        let first = q.pts.first().copied().unwrap_or(V2::ZERO);
        q.pts.iter_mut().for_each(|v| *v = *v - first);
        Ok(Some(Arc::new(q)))
    }

    /// The default of `BlockKind::edges`: a path without thickness, or a closed `outline` or `profile`.
    pub fn standard_edges(&self, inst: InstId) -> Eval<Option<EdgeFaces>> {
        if self.lean(inst)?.is_some() || self.param_if(inst, "in")?.is_some() {
            return Ok(None);
        }
        if let Some(path) = self.own_path(inst)? {
            return Ok(Some(EdgeFaces::of_outline(path)));
        }
        for name in ["outline", "profile"] {
            if let Some(path) = self.own_outline(inst, name)?.filter(|p| p.closed) {
                return Ok(Some(EdgeFaces::of_outline(path)));
            }
        }
        Ok(None)
    }

    /// The placement of a block that follows a path: "its own frame is the context frame moved to the first point of its
    /// path" (4.2).
    pub fn along(&self, inst: InstId, within: Within, support: Option<InstId>, path: Arc<Path2>) -> Eval<Local> {
        self.no_heading(inst, "a block that follows a path has the direction of the path")?;
        let first = path.pts.first().copied().unwrap_or(V2::ZERO);
        let frame = Frame { origin: first.with_z(0.0), ..Frame::WORLD };
        let last = path.pts.last().copied().unwrap_or(first);
        let how = if self.has_param(inst, "along")? {
            Placement::Path { support, path }
        } else {
            Placement::Span { a: first.with_z(0.0), b: last.with_z(0.0) }
        };
        Ok(Local { frame, within, how })
    }

    fn end_of(&self, inst: InstId, key: &str, v: Value) -> Eval<End> {
        match v {
            Value::Vec(p, _) => Ok(End::At(p.xy())),
            Value::Point(p) => Ok(End::At(self.context_frame(inst)?.local_point(p).xy())),
            Value::Anchor(name) => {
                let plan = self.face_plan(&name)?;
                if plan.own.z.z.abs() > 1e-9 {
                    let message = format!("`{key}` takes an upright face, and `{}` leans", self.face_name(&name));
                    return Err(self.field_diag(inst, key, codes::E_RELATION, message));
                }
                let frame = self.face_in_context(inst, &name)?;
                Ok(End::Face { name, frame, width: plan.width })
            }
            _ => Err(self.field_diag(inst, key, codes::E_TYPE, format!("`{key}` takes a point or a face here"))),
        }
    }

    /// A face as its owner's name and its own.
    pub fn face_name(&self, r: &AnchorRef) -> String {
        format!("{}.{}", self.path_of(r.owner), r.name)
    }

    /// A face in the context frame of a block. Between two blocks of one group the group's place is not read, so that a
    /// partition counts in the group's extent.
    fn face_in_context(&self, inst: InstId, name: &AnchorRef) -> Eval<Frame> {
        let plan = self.face_plan(name)?;
        if let (Some(group), true) = (self.parent_of(inst), plan.standard && self.support(inst)?.is_none()) {
            if self.param_if(inst, "datum")?.is_none() {
                if let Some(f) = self.frame_within(name.owner, group)? {
                    return Ok(f.compose(&plan.own));
                }
            }
        }
        let world = self.face_for(inst, name, &plan)?;
        let context = self.context_frame(inst)?;
        let turn = |v: V3| context.local_vector(v);
        Ok(Frame { origin: context.local_point(world.origin), x: turn(world.x), y: turn(world.y), z: turn(world.z) })
    }

    /// From the middle of a block's thickness, which `at` places, to the line that it follows: `justify` says on which side
    /// of the line the body lies (4.6).
    fn off_line(&self, inst: InstId, frame: &Frame, far: &Frame, thick: f64) -> Eval<V3> {
        let onto = match self.param_if(inst, "justify")? {
            Some(Value::Word(w)) if matches!(&*w, "left" | "outside") => -0.5,
            Some(Value::Word(w)) if matches!(&*w, "right" | "inside") => 0.5,
            _ => return Ok(V3::ZERO),
        };
        // The way runs out of the first face, or back through it when the other lies behind.
        let ahead = (far.origin - frame.origin).dot(far.z) * frame.z.dot(far.z) >= 0.0;
        let along = if ahead { frame.z } else { -frame.z };
        Ok(along.xy().perp().with_z(0.0) * (onto * thick))
    }

    fn span(&self, inst: InstId, a: &End, b: &End) -> Eval<Path2> {
        let on = |u: f64, width: f64| u >= -TOL && u <= width + TOL;
        let miss = |key: &str, message: String| self.field_diag(inst, key, codes::E_SPAN_MISS, message);
        let at = self.param_if(inst, "at")?;
        let to_face = |p: V2, key: &str, name: &AnchorRef, frame: &Frame, width: f64| {
            let (q, u) = foot(p, frame);
            if on(u, width) {
                return Ok(q);
            }
            let message = format!("square from its other end this misses `{}`", self.face_name(name));
            Err(miss(key, message))
        };
        let (p, q) = match (a, b) {
            (End::Face { name, frame, width }, End::Face { name: other, frame: far, width: wide }) => {
                let pos = match at {
                    None => Arc::new(FacePos::Center),
                    Some(Value::Pos(p)) => p,
                    Some(_) => return Err(self.no_at(inst)),
                };
                let plan = self.face_plan(name)?;
                let thick = match self.length_if(inst, "thickness")? {
                    Some(t) => t,
                    None => self.length_if(inst, "width")?.unwrap_or(0.0),
                };
                let world = || self.face_for(inst, name, &plan);
                let spot = self.spot(&pos, &plan, thick, &world, &|c, m| self.field_diag(inst, "at", c, m))?;
                if !on(spot.u, *width) {
                    let message = format!("this starts beside `{}`, which is {} wide", self.face_name(name), metres(*width));
                    return Err(miss("at", message));
                }
                let start = frame.origin + frame.x * spot.u + self.off_line(inst, frame, far, thick)?;
                let toward = frame.z.dot(far.z);
                let t = (far.origin - start).dot(far.z) / toward;
                let end = start + frame.z * t;
                // A face that runs along the way is never met.
                if toward.abs() < 1e-9 || !on((end - far.origin).dot(far.x), *wide) {
                    let message = format!(
                        "square from `{}` this does not reach `{}`",
                        self.face_name(name),
                        self.face_name(other)
                    );
                    return Err(miss("to", message));
                }
                (start.xy(), end.xy())
            }
            (End::At(_), _) if at.is_some() => return Err(self.no_at(inst)),
            (_, End::At(_)) if at.is_some() => {
                let message = "the point at the other end already says where on the face this starts: leave `at` out";
                return Err(self.field_diag(inst, "at", codes::E_PARAM_BOTH, message.into()));
            }
            (End::At(p), End::At(q)) => (*p, *q),
            (End::At(p), End::Face { name, frame, width }) => (*p, to_face(*p, "to", name, frame, *width)?),
            (End::Face { name, frame, width }, End::At(q)) => (to_face(*q, "from", name, frame, *width)?, *q),
        };
        if (q - p).length() < MIN_FEATURE {
            return Err(self.field_diag(inst, "to", codes::E_PATH, "this ends where it starts".into()));
        }
        Ok(Path2 {
            pts: vec![p, q],
            closed: false,
            fixed: vec![false; 2],
            labels: vec![None::<Sym>; 2],
            holes: Vec::new(),
            ends: [a.name(), b.name()],
        })
    }

    /// The path of a block in the world, from its place.
    pub fn world_line(&self, inst: InstId) -> Eval<Option<Arc<Path2>>> {
        let Some(p) = self.path_in_context(inst)? else { return Ok(None) };
        let frame = self.get::<Frame>(Query::PlanPlaced(inst))?;
        let first = p.pts.first().copied().unwrap_or(V2::ZERO);
        let mut q = (*p).clone();
        q.pts.iter_mut().for_each(|v| *v = *v - first);
        Ok(Some(Arc::new(crate::eval::param::world_path(&q, &frame))))
    }
}
