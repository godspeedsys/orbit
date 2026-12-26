//! Work package: foundation. Evaluates checked expressions (2.2, 2.4, 3.1): references, arithmetic with units, and every
//! built-in function, method and constant of 9.3.
//!
//! The types have been checked by `Check` before an expression comes here. What the checker cannot know, such as an index
//! out of range or the type of a value inside an open record, is reported from here, once, and blocks the reader.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, TAU};
use std::sync::Arc;

use crate::diag::{codes, Fix};
use crate::doc::{keys, Op, PathStep, RecordKind};
use crate::eval::faces::is_taken;
use crate::eval::nodes::{Control, Found, Node as Place};
use crate::eval::param::metres;
use crate::eval::run::Run;
use crate::eval::{AnchorRef, Blocked, Eval, Query};
use crate::expr::{BinOp, Callee, Expr, ExprSrc, Node, RefPath, RefRoot, Step, UnOp};
use crate::ids::{InstId, KindRef, Loc, MaterialId, RecordId, Sym};
use crate::kinds::{AnchorClass, AnchorName, ViewCx};
use crate::lang::expr::checker::diag;
use crate::lang::expr::names::{arguments, text_of, MATERIALS};
use crate::lang::expr::parse::{parse_expr, INDEX_METHOD};
use crate::lang::expr::schema::COMPASS;
use crate::lang::expr::text::expr_text;
use crate::num::{Frame, Plane, Rect2, RES, T_IN, V2, V3};
use crate::types::Type;
use crate::units::{ceil_int, ceil_step, floor_int, floor_step, message_metres, mod_step, round_int, round_step};
use crate::value::{FacePos, Path2, Selector, ShapeExpr, TextPart, Value};

/// How many facets a circle has unless it says (9.3).
const FACETS: i64 = 24;
/// More facets than this are a mistake in the number.
const FACETS_MAX: i64 = 1024;
/// How many steps one expression may take. Comprehensions nest, so the limit on one loop does not bound the time.
const WORK_MAX: u64 = 4_000_000;
/// `let` functions cannot call themselves; this only bounds the depth of the program's own stack.
const CALLS_MAX: u32 = 64;

/// The id of a built-in material: "the hash of its name" (2.1).
pub(crate) fn builtin_material(name: &str) -> MaterialId {
    MaterialId(crate::eval::query::hash128(format!("orbit material {name}").as_bytes()))
}

/// Two texts as one. Literal parts that meet become one part, so that a text has one form.
fn joined(a: &[TextPart], b: &[TextPart]) -> Vec<TextPart> {
    let mut all = a.to_vec();
    let mut rest = b.iter();
    if let (Some(TextPart::Lit(end)), Some(TextPart::Lit(start))) = (all.last_mut(), b.first()) {
        end.push_str(start);
        rest.next();
    }
    all.extend(rest.cloned());
    all
}

/// A name in the expression itself: the variable of a comprehension or the argument of a function.
#[derive(Clone)]
struct Local {
    name: Sym,
    value: Value,
    ordinal: Option<i64>,
}

/// Where an expression stands.
pub(crate) struct Ev<'r, 'e> {
    run: &'r Run<'e>,
    /// the place whose names it sees
    at: Arc<Place>,
    /// the block whose field it is in
    me: Option<InstId>,
    loc: Loc,
    locals: Vec<Local>,
    calls: u32,
    work: &'r Cell<u64>,
    /// what a `symbol` section is drawn for
    view: Option<&'r ViewCx>,
}

/// A quantity as its dimension and its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dim {
    Int,
    Number,
    Percent,
    Length,
    Area,
    Elev,
    Angle,
    Slope,
    Scale,
}

fn measure(v: &Value) -> Option<(Dim, f64)> {
    Some(match v {
        Value::Int(x) => (Dim::Int, *x as f64),
        Value::Number(x) => (Dim::Number, *x),
        Value::Percent(x) => (Dim::Percent, *x),
        Value::Length(x) => (Dim::Length, *x),
        Value::Area(x) => (Dim::Area, *x),
        Value::Elev(x) => (Dim::Elev, *x),
        Value::Angle(x) => (Dim::Angle, *x),
        Value::Slope(x) => (Dim::Slope, *x),
        Value::Scale(x) => (Dim::Scale, *x),
        _ => return None,
    })
}

fn quantity(d: Dim, x: f64) -> Value {
    match d {
        Dim::Int if x.fract() == 0.0 && x.abs() < 9.0e15 => Value::Int(x as i64),
        Dim::Int | Dim::Number => Value::Number(x),
        Dim::Percent => Value::Percent(x),
        Dim::Length => Value::Length(x),
        Dim::Area => Value::Area(x),
        Dim::Elev => Value::Elev(x),
        Dim::Angle => Value::Angle(x),
        Dim::Slope => Value::Slope(x),
        Dim::Scale => Value::Scale(x),
    }
}

/// A bare number that is zero: a bare `0` is a `Length` wherever a `Length` is expected (2.2).
pub(crate) fn is_zero(v: &Value) -> bool {
    match v {
        Value::Int(0) => true,
        Value::Number(x) => *x == 0.0,
        _ => false,
    }
}

/// "Two are equal when they differ by less than half of `RES`" (2.2).
fn same_length(a: f64, b: f64) -> bool {
    (a - b).abs() < RES / 2.0
}

/// The text of a value that has only literal pieces.
pub(crate) fn literal_text(parts: &[TextPart]) -> Option<String> {
    let piece = |p: &TextPart| match p {
        TextPart::Lit(s) => Some(s.clone()),
        _ => None,
    };
    parts.iter().map(piece).collect()
}

/// The sine and cosine of an angle; exact at the quarter turns, so that a square turned by 90 degrees stays one.
pub(crate) fn sin_cos(a: f64) -> (f64, f64) {
    let quarters = a / std::f64::consts::FRAC_PI_2;
    if (quarters - quarters.round()).abs() < 1e-12 && quarters.abs() < 1e6 {
        return match (quarters.round() as i64).rem_euclid(4) {
            0 => (0.0, 1.0),
            1 => (1.0, 0.0),
            2 => (0.0, -1.0),
            _ => (-1.0, 0.0),
        };
    }
    (libm::sin(a), libm::cos(a))
}

/// The turn that takes north to a compass word: `facing west` is `rotated 90deg` (4.2).
pub(crate) fn compass_turn(word: &str) -> Option<f64> {
    let i = COMPASS.iter().position(|w| *w == word)?;
    Some((i as f64 - 2.0) * FRAC_PI_4)
}

/// A frame at a place, turned about the vertical, then tilted about its own x (raising the front) and rolled about its own
/// y (4.2).
pub(crate) fn turned_frame(origin: V3, heading: f64, tilt: f64, roll: f64) -> Frame {
    let (s, c) = sin_cos(heading);
    let turn = Frame { origin, x: V3::new(c, s, 0.0), y: V3::new(-s, c, 0.0), z: V3::Z };
    let (s, c) = sin_cos(tilt);
    let tilted = turn.compose(&Frame { origin: V3::ZERO, x: V3::X, y: V3::new(0.0, c, s), z: V3::new(0.0, -s, c) });
    let (s, c) = sin_cos(roll);
    tilted.compose(&Frame { origin: V3::ZERO, x: V3::new(c, 0.0, -s), y: V3::Y, z: V3::new(s, 0.0, c) })
}

/// One vertex on its way into a path.
struct Vertex {
    p: V2,
    fixed: bool,
    label: Option<Sym>,
    face: Option<AnchorRef>,
}

impl Vertex {
    fn at(x: f64, y: f64) -> Vertex {
        Vertex { p: V2::new(x, y), fixed: false, label: None, face: None }
    }
    fn named(self, label: &str) -> Vertex {
        Vertex { label: Some(label.into()), ..self }
    }
}

fn path_of(v: Vec<Vertex>, closed: bool) -> Path2 {
    let end = |v: Option<&Vertex>| v.and_then(|v| v.face.clone());
    Path2 {
        closed,
        ends: [end(v.first()), end(v.last())],
        fixed: v.iter().map(|v| v.fixed).collect(),
        labels: v.iter().map(|v| v.label.clone()).collect(),
        pts: v.iter().map(|v| v.p).collect(),
        holes: Vec::new(),
    }
}

/// The edges of a path: from, to, and the index of the vertex they start at.
pub(crate) fn edges(p: &Path2) -> Vec<(V2, V2, usize)> {
    let n = p.pts.len();
    let count = if p.closed { n } else { n.saturating_sub(1) };
    let ends = p.pts.iter().cycle().skip(1);
    p.pts.iter().zip(ends).take(count).enumerate().map(|(i, (a, b))| (*a, *b, i)).collect()
}

pub(crate) fn ring_area(pts: &[V2]) -> f64 {
    let next = pts.iter().cycle().skip(1);
    pts.iter().zip(next).map(|(a, b)| a.cross(*b)).sum::<f64>() / 2.0
}

fn clean_path(p: &Path2) -> Path2 {
    let mut p = p.clone();
    p.fixed.resize(p.pts.len(), false);
    p.labels.resize(p.pts.len(), None);
    p
}

impl<'r, 'e> Ev<'r, 'e> {
    pub fn new(run: &'r Run<'e>, at: Arc<Place>, me: Option<InstId>, loc: Loc, work: &'r Cell<u64>) -> Ev<'r, 'e> {
        Ev { run, at, me, loc, locals: Vec::new(), calls: 0, work, view: None }
    }

    /// The same, with a meaning for `view`.
    pub fn drawn_for(self, view: Option<&'r ViewCx>) -> Ev<'r, 'e> {
        Ev { view, ..self }
    }

    fn fail(&self, e: &Expr, code: &'static str, message: String) -> Blocked {
        let mut d = diag(code, message);
        d.at = Some(Loc { tokens: Some(e.tokens), ..self.loc.clone() });
        self.run.emit(d)
    }

    fn range<T>(&self, e: &Expr, message: &str) -> Eval<T> {
        Err(self.fail(e, codes::E_RANGE, message.into()))
    }

    /// What the checker lets through because it cannot know the type.
    fn mismatch(&self, e: &Expr, what: &str) -> Blocked {
        self.fail(e, codes::E_TYPE, format!("this takes {what}"))
    }

    // ---- Values ----

    /// The value of an expression, as the type that its place wants.
    pub fn value(&mut self, e: &Expr, want: Option<&Type>) -> Eval<Value> {
        let v = self.eval(e, want)?;
        match want {
            Some(t) => self.fit(e, v, t),
            None => Ok(v),
        }
    }

    fn fit(&self, e: &Expr, v: Value, t: &Type) -> Eval<Value> {
        match self.coerce(v, t)? {
            Some(v) => Ok(v),
            None => Err(self.mismatch(e, &format!("{}, and has another value here", self.run.checker.say(t)))),
        }
    }

    /// The conversions of 2.2. None when the value is not of the type.
    fn coerce(&self, v: Value, t: &Type) -> Eval<Option<Value>> {
        use Value as V;
        let zero = is_zero(&v);
        Ok(Some(match (t, v) {
            (Type::Or(_, words), V::Word(w)) if words.contains(&w) => V::Word(w),
            (Type::Or(t, _), v) => return self.coerce(v, t),
            (Type::Number, V::Int(x)) => V::Number(x as f64),
            (Type::Length | Type::Height, _) if zero => V::Length(0.0),
            (Type::Elev, _) if zero => V::Elev(0.0),
            (Type::Angle, _) if zero => V::Angle(0.0),
            (Type::Area, _) if zero => V::Area(0.0),
            (Type::Percent, _) if zero => V::Percent(0.0),
            (Type::Pos, _) if zero => V::Pos(Arc::new(FacePos::At(0.0))),
            (Type::Elev | Type::Height, V::Block(b)) if self.run.is_kind(b, "level")? => {
                V::Elev(self.run.level_elev(b)?)
            }
            (Type::Height, v @ (V::Elev(_) | V::Length(_))) => v,
            (Type::Slope, V::Ratio(a, b)) if b != 0.0 => V::Slope(a / b),
            (Type::Slope, V::Angle(a)) => {
                let (s, c) = sin_cos(a);
                if c.abs() < 1e-12 {
                    return Ok(None);
                }
                V::Slope(s / c)
            }
            (Type::Scale, V::Ratio(a, b)) if b != 0.0 => V::Scale(a / b),
            (Type::Dir, V::Anchor(a)) => V::Point(self.run.anchor(a.owner, &a.name)?.frame.origin),
            (Type::Dir, v @ (V::Word(_) | V::Angle(_) | V::Point(_) | V::Vec(..))) => v,
            (Type::Point, V::Anchor(a)) => {
                let found = self.run.anchor(a.owner, &a.name)?;
                match found.class {
                    AnchorClass::Point => V::Point(found.frame.origin),
                    _ => V::Anchor(a),
                }
            }
            (Type::Point, v @ (V::Point(_) | V::Vec(..))) => v,
            (Type::Pos, V::Length(d)) => V::Pos(Arc::new(FacePos::At(d))),
            (Type::Pos, V::Vec(p, _)) => {
                V::Pos(Arc::new(FacePos::Uv(Arc::new(FacePos::At(p.x)), p.y, false)))
            }
            (Type::Pos, V::Tuple(v)) => {
                let [u, h] = &*v else { return Ok(None) };
                let Some(V::Pos(u)) = self.coerce(u.clone(), &Type::Pos)? else { return Ok(None) };
                let (h, share) = match h {
                    V::Length(h) => (*h, false),
                    V::Percent(h) => (*h, true),
                    h if is_zero(h) => (0.0, false),
                    _ => return Ok(None),
                };
                V::Pos(Arc::new(FacePos::Uv(u, h, share)))
            }
            (Type::Enum(words), V::Word(w)) if words.contains(&w) => V::Word(w),
            (Type::Label, v @ V::Word(_)) => v,
            (Type::Material, V::Block(b)) if self.run.is_kind(b, "material")? => V::Material(MaterialId(b.0)),
            (Type::Level, V::Block(b)) if self.run.is_kind(b, "level")? => V::Block(b),
            (Type::Block(_), v @ (V::Block(_) | V::Anchor(_) | V::Material(_))) => v,
            (Type::Anchor(_), v @ (V::Anchor(_) | V::Block(_))) => v,
            (Type::Selector, V::Block(b)) => V::Selector(Arc::new(Selector::Block(b))),
            (Type::Asset, V::Text(t)) => match literal_text(&t) {
                Some(t) => V::Asset(t.into()),
                None => return Ok(None),
            },
            (Type::List(t), V::List(v)) => {
                let mut out = Vec::with_capacity(v.len());
                for x in v.iter() {
                    match self.coerce(x.clone(), t)? {
                        Some(x) => out.push(x),
                        None => return Ok(None),
                    }
                }
                V::List(out.into())
            }
            (Type::List(t), v) => match self.coerce(v, t)? {
                Some(v) => V::List(Arc::new([v])),
                None => return Ok(None),
            },
            (Type::Tuple(t), V::Tuple(v)) if t.len() == v.len() => {
                let mut out = Vec::with_capacity(v.len());
                for (x, t) in v.iter().zip(t) {
                    match self.coerce(x.clone(), t)? {
                        Some(x) => out.push(x),
                        None => return Ok(None),
                    }
                }
                V::Tuple(out.into())
            }
            (Type::Tuple(t), V::Vec(p, n)) if t.len() == usize::from(n) => {
                let parts = [p.x, p.y, p.z].into_iter().take(t.len()).map(V::Length);
                return self.coerce(V::Tuple(parts.collect()), t_ref(t, &Type::Tuple(t.clone())));
            }
            (Type::Record(known), V::Record(v)) => {
                let mut out = BTreeMap::new();
                for (k, x) in v.iter() {
                    let x = match known.iter().find(|(n, _)| n == k) {
                        Some((_, t)) => match self.coerce(x.clone(), t)? {
                            Some(x) => x,
                            None => return Ok(None),
                        },
                        None => x.clone(),
                    };
                    out.insert(k.clone(), x);
                }
                V::Record(Arc::new(out))
            }
            (Type::Number, v @ V::Number(_))
            | (Type::Int, v @ V::Int(_))
            | (Type::Bool, v @ V::Bool(_))
            | (Type::Text, v @ V::Text(_))
            | (Type::Color, v @ V::Color(_))
            | (Type::Percent, v @ V::Percent(_))
            | (Type::Ratio, v @ V::Ratio(..))
            | (Type::Length, v @ V::Length(_))
            | (Type::Area, v @ V::Area(_))
            | (Type::Elev, v @ V::Elev(_))
            | (Type::Angle, v @ V::Angle(_))
            | (Type::Slope, v @ V::Slope(_))
            | (Type::Scale, v @ V::Scale(_))
            | (Type::Vec, v @ V::Vec(..))
            | (Type::Path, v @ V::Path(_))
            | (Type::Plane, v @ V::Plane(_))
            | (Type::Shape, v @ V::Shape(_))
            | (Type::Pos, v @ V::Pos(_))
            | (Type::Asset, v @ V::Asset(_))
            | (Type::Material, v @ V::Material(_))
            | (Type::Selector, v @ V::Selector(_))
            | (Type::Range, v @ V::Range(..)) => v,
            _ => return Ok(None),
        }))
    }

    fn length(&mut self, e: &Expr) -> Eval<f64> {
        match self.value(e, Some(&Type::Length))? {
            Value::Length(x) => Ok(x),
            _ => Err(self.mismatch(e, "a length")),
        }
    }

    fn int(&mut self, e: &Expr) -> Eval<i64> {
        match self.eval(e, Some(&Type::Int))? {
            Value::Int(x) => Ok(x),
            _ => Err(self.mismatch(e, "a whole number")),
        }
    }

    fn angle(&mut self, e: &Expr) -> Eval<f64> {
        match self.value(e, Some(&Type::Angle))? {
            Value::Angle(x) => Ok(x),
            _ => Err(self.mismatch(e, "an angle")),
        }
    }

    fn condition(&mut self, e: &Expr) -> Eval<bool> {
        match self.eval(e, Some(&Type::Bool))? {
            Value::Bool(b) => Ok(b),
            _ => Err(self.mismatch(e, "true or false")),
        }
    }

    fn path(&mut self, e: &Expr) -> Eval<Arc<Path2>> {
        match self.eval(e, Some(&Type::Path))? {
            Value::Path(p) => Ok(p),
            _ => Err(self.mismatch(e, "a path")),
        }
    }

    fn shape(&mut self, e: &Expr) -> Eval<Arc<ShapeExpr>> {
        match self.eval(e, Some(&Type::Shape))? {
            Value::Shape(s) => Ok(s),
            _ => Err(self.mismatch(e, "a shape")),
        }
    }

    /// The frame in which the offsets and coordinates of this expression are read (2.2).
    fn context(&self) -> Eval<Frame> {
        match self.me {
            Some(i) => self.run.context_frame(i),
            None => {
                let around = self.run.block_of(self.at.id);
                around.map_or(Ok(Frame::WORLD), |g| self.run.plan_frame(g))
            }
        }
    }

    /// The elevation of that frame's origin, read only where a z is asked for.
    fn context_z(&self) -> Eval<f64> {
        match self.me {
            Some(i) => self.run.context_z(i),
            None => match self.run.block_of(self.at.id) {
                Some(g) => self.run.base(g),
                None => Ok(0.0),
            },
        }
    }

    /// A point or an offset as it stands: (coordinates, whether it is a position in the world, its components).
    fn place(&mut self, e: &Expr) -> Eval<(V3, bool, u8)> {
        match self.value(e, Some(&Type::Point))? {
            Value::Point(p) => Ok((p, true, 3)),
            Value::Vec(v, n) => Ok((v, false, n)),
            Value::Anchor(a) => {
                let face = self.run.anchor(a.owner, &a.name)?;
                Ok((face.frame.origin, true, 3))
            }
            _ => Err(self.mismatch(e, "a point")),
        }
    }

    /// Two points in one frame: as written when both are, else in the world.
    fn two_places(&mut self, a: &Expr, b: &Expr) -> Eval<(V3, V3, bool, u8)> {
        let (p, pw, n) = self.place(a)?;
        let (q, qw, m) = self.place(b)?;
        if pw == qw {
            return Ok((p, q, pw, n.max(m)));
        }
        let frame = self.context()?;
        let world = |p: V3, is: bool| if is { p } else { frame.point(p) };
        Ok((world(p, pw), world(q, qw), true, 3))
    }

    fn finite(&self, e: &Expr, v: Value) -> Eval<Value> {
        let ok = match &v {
            Value::Vec(p, _) | Value::Point(p) => p.x.is_finite() && p.y.is_finite() && p.z.is_finite(),
            v => measure(v).is_none_or(|(_, x)| x.is_finite()),
        };
        if ok {
            Ok(v)
        } else {
            self.range(e, "this has no finite value")
        }
    }

    // ---- Expressions ----

    fn eval(&mut self, e: &Expr, want: Option<&Type>) -> Eval<Value> {
        self.work.set(self.work.get() + 1);
        if self.work.get() > WORK_MAX {
            let message = "this expression takes too many steps: its loops are too long".into();
            return Err(self.fail(e, codes::E_INSTANCE_LIMIT, message));
        }
        let inner = want.map(crate::lang::expr::resolve::plain);
        match &e.node {
            Node::Lit(Value::Word(w)) => Ok(word(w, want)),
            Node::Lit(v) => Ok(v.clone()),
            Node::Len(l) => Ok(Value::Length(l.metres())),
            Node::Invalid(_) => {
                let message = "this text is no expression of the language".into();
                Err(self.fail(e, codes::E_EXPR_STORED, message))
            }
            Node::Ref(p) => self.reference(e, p),
            Node::Unary(op, a) => {
                let v = self.eval(a, None)?;
                self.unary(e, *op, v)
            }
            Node::Binary(op @ (BinOp::And | BinOp::Or), a, b) => self.logic(e, *op, a, b),
            Node::Binary(op, a, b) if is_comparison(*op) => {
                let (x, y) = (self.eval(a, None)?, self.eval(b, None)?);
                self.compare(e, *op, x, y).map(Value::Bool)
            }
            Node::Binary(..) => self.chain(e, inner),
            Node::Range(a, b) => Ok(Value::Range(self.int(a)?, self.int(b)?)),
            Node::Call { callee: Callee::Builtin(name), args } => {
                let v = self.call(e, name, args)?;
                self.finite(e, v)
            }
            Node::Call { callee: Callee::Let(id), args } => self.call_let(e, *id, args),
            Node::Method { recv, name, args } => self.method(e, recv, name, args),
            Node::If(c, a, b) => {
                let arm = if self.condition(c)? { a } else { b };
                self.eval(arm, want)
            }
            Node::Tuple(v) => self.tuple(v, inner),
            Node::List(v) => {
                let item = item_type(inner);
                let items: Eval<Vec<Value>> = v.iter().map(|x| self.value(x, item)).collect();
                Ok(Value::List(alike(items?).into()))
            }
            Node::Record(v) => {
                let known = match inner {
                    Some(Type::Record(f)) => f.as_slice(),
                    _ => &[],
                };
                let mut out = BTreeMap::new();
                for (k, x) in v {
                    let t = known.iter().find(|(n, _)| n == k).map(|(_, t)| t);
                    out.insert(k.clone(), self.value(x, t)?);
                }
                Ok(Value::Record(Arc::new(out)))
            }
            Node::Comp { body, var, over, filter } => {
                let items = self.items(over)?;
                let item = item_type(inner);
                let mut out = Vec::new();
                for (i, value) in items.into_iter().enumerate() {
                    self.locals.push(Local { name: var.clone(), value, ordinal: Some(i as i64) });
                    let found = (|| {
                        let kept = filter.as_ref().map_or(Ok(true), |f| self.condition(f))?;
                        if kept { self.value(body, item).map(Some) } else { Ok(None) }
                    })();
                    self.locals.pop();
                    out.extend(found?);
                }
                Ok(Value::List(alike(out).into()))
            }
        }
    }

    /// What a loop runs over. A range that is too long is found before its items are made.
    fn items(&mut self, over: &Expr) -> Eval<Vec<Value>> {
        let most = self.run.limits.iterations;
        let too_long = |s: &Self, n: u64| {
            let message = format!("this loop runs {n} times, and a loop may run {most} times at most");
            s.fail(over, codes::E_INSTANCE_LIMIT, message)
        };
        match self.eval(over, None)? {
            Value::Range(a, b) => {
                let n = if b > a { b.abs_diff(a) } else { 0 };
                if n > most as u64 {
                    return Err(too_long(self, n));
                }
                Ok((a..b).map(Value::Int).collect())
            }
            Value::List(v) if v.len() > most => Err(too_long(self, v.len() as u64)),
            Value::List(v) => Ok(v.to_vec()),
            _ => Err(self.mismatch(over, "a range or a list")),
        }
    }

    fn tuple(&mut self, v: &[Expr], want: Option<&Type>) -> Eval<Value> {
        let types = match want {
            Some(Type::Tuple(t)) if t.len() == v.len() => t.as_slice(),
            _ => &[],
        };
        let mut out = Vec::with_capacity(v.len());
        for (i, x) in v.iter().enumerate() {
            let t = match want {
                Some(t @ Type::Pos) if i == 0 => Some(t),
                _ => types.get(i),
            };
            out.push(self.value(x, t)?);
        }
        if want == Some(&Type::Pos) {
            return Ok(Value::Tuple(out.into()));
        }
        let long = |v: &Value| match v {
            Value::Length(x) => Some(*x),
            v if is_zero(v) => Some(0.0),
            _ => None,
        };
        // "A tuple of two or three lengths is a `Vec`" (2.2).
        let lengths: Option<Vec<f64>> = out.iter().map(long).collect();
        match lengths.as_deref() {
            Some([x, y]) if types.is_empty() => Ok(Value::Vec(V3::new(*x, *y, 0.0), 2)),
            Some([x, y, z]) if types.is_empty() => Ok(Value::Vec(V3::new(*x, *y, *z), 3)),
            _ => Ok(Value::Tuple(out.into())),
        }
    }

    // ---- Operators ----

    fn unary(&mut self, e: &Expr, op: UnOp, v: Value) -> Eval<Value> {
        match (op, v) {
            (UnOp::Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
            (UnOp::Not, v) => {
                let s = self.selector(e, v)?;
                Ok(Value::Selector(Arc::new(Selector::Not(s))))
            }
            (UnOp::Neg, Value::Int(x)) => match x.checked_neg() {
                Some(x) => Ok(Value::Int(x)),
                None => self.range(e, "this whole number is too large"),
            },
            (UnOp::Neg, Value::Vec(v, n)) => Ok(Value::Vec(-v, n)),
            (UnOp::Neg, v) => match measure(&v) {
                Some((d, x)) if d != Dim::Elev => Ok(quantity(d, -x)),
                _ => Err(self.mismatch(e, "a number or a quantity after `-`")),
            },
        }
    }

    fn selector(&self, e: &Expr, v: Value) -> Eval<Arc<Selector>> {
        match self.coerce(v, &Type::Selector)? {
            Some(Value::Selector(s)) => Ok(s),
            _ => Err(self.mismatch(e, "true or false, or a selection of blocks")),
        }
    }

    fn logic(&mut self, e: &Expr, op: BinOp, a: &Expr, b: &Expr) -> Eval<Value> {
        let x = self.eval(a, None)?;
        if let Value::Bool(x) = x {
            // The second operand is read only when it decides.
            if x == (op == BinOp::Or) {
                return Ok(Value::Bool(x));
            }
            return match self.eval(b, None)? {
                Value::Bool(y) => Ok(Value::Bool(y)),
                _ => Err(self.mismatch(b, "true or false")),
            };
        }
        let x = self.selector(a, x)?;
        let y = self.eval(b, None)?;
        let y = self.selector(b, y)?;
        let _ = e;
        Ok(Value::Selector(Arc::new(if op == BinOp::And { Selector::And(x, y) } else { Selector::Or(x, y) })))
    }

    /// The value a block has in arithmetic: a level is its elevation.
    fn worth(&self, v: Value) -> Eval<Value> {
        match v {
            Value::Block(b) if self.run.is_kind(b, "level")? => Ok(Value::Elev(self.run.level_elev(b)?)),
            v => Ok(v),
        }
    }

    /// `a + b + c`: a long sum leans to the left, and is walked here and not by recursion.
    fn chain(&mut self, e: &Expr, want: Option<&Type>) -> Eval<Value> {
        let mut spine: Vec<(&Expr, BinOp, &Expr)> = Vec::new();
        let mut first = e;
        while let Node::Binary(op, a, b) = &first.node {
            if is_comparison(*op) || matches!(op, BinOp::And | BinOp::Or) {
                break;
            }
            spine.push((first, *op, b));
            first = a;
        }
        let pos = want.filter(|t| **t == Type::Pos);
        let mut out = self.eval(first, pos)?;
        for (e, op, b) in spine.into_iter().rev() {
            let right = self.eval(b, None)?;
            out = self.arithmetic(e, op, out, right)?;
            out = self.finite(e, out)?;
        }
        Ok(out)
    }

    fn arithmetic(&mut self, e: &Expr, op: BinOp, a: Value, b: Value) -> Eval<Value> {
        let (a, b) = (self.worth(a)?, self.worth(b)?);
        match op {
            BinOp::Add | BinOp::Sub => self.sum(e, op == BinOp::Add, a, b),
            BinOp::Mul => self.product(e, a, b),
            BinOp::Div => self.quotient(e, a, b),
            _ => match (a, b) {
                (Value::Shape(a), Value::Shape(b)) => Ok(Value::Shape(Arc::new(ShapeExpr::Inter(vec![a, b])))),
                _ => Err(self.mismatch(e, "two shapes")),
            },
        }
    }

    fn sum(&mut self, e: &Expr, plus: bool, a: Value, b: Value) -> Eval<Value> {
        use Value as V;
        let sign = if plus { 1.0 } else { -1.0 };
        let what = "two values that can be added";
        // `anchor + Vec`: the offset read along the own axes of the block that owns the anchor (2.2, rule 2).
        if let (V::Anchor(r), V::Vec(v, n)) = (&a, &b) {
            let from = self.run.anchor(r.owner, &r.name)?.frame.origin;
            let axes = self.run.own_axes(r.owner, *n > 2)?;
            return Ok(V::Point(from + axes.vector(*v) * sign));
        }
        let point = |s: &Self, v: V| match v {
            V::Anchor(r) => Ok::<V, Blocked>(V::Point(s.run.anchor(r.owner, &r.name)?.frame.origin)),
            v => Ok(v),
        };
        let (a, b) = (point(self, a)?, point(self, b)?);
        // A bare zero beside a quantity has its dimension.
        let zeroed = |x: V, other: &V| match measure(other) {
            Some((Dim::Elev, _)) if is_zero(&x) => V::Length(0.0),
            Some((d, _)) if is_zero(&x) && !matches!(d, Dim::Int | Dim::Number) => quantity(d, 0.0),
            None if is_zero(&x) && matches!(other, V::Pos(_)) => V::Length(0.0),
            _ => x,
        };
        let (a, b) = (zeroed(a.clone(), &b), zeroed(b, &a));
        Ok(match (a, b) {
            (V::Int(x), V::Int(y)) => {
                let sum = if plus { x.checked_add(y) } else { x.checked_sub(y) };
                match sum {
                    Some(n) => V::Int(n),
                    None => return self.range(e, "this whole number is too large"),
                }
            }
            (V::Point(p), V::Vec(v, _)) => V::Point(p + self.context()?.vector(v) * sign),
            (V::Point(p), V::Point(q)) if !plus => V::Vec(self.context()?.local_vector(p - q), 3),
            (V::Vec(v, n), V::Vec(w, m)) => V::Vec(v + w * sign, n.max(m)),
            (V::Pos(p), V::Length(d)) => V::Pos(Arc::new(FacePos::Offset(p, d * sign))),
            (V::Shape(a), V::Shape(b)) if plus => V::Shape(Arc::new(ShapeExpr::Union(vec![a, b]))),
            (V::Shape(a), V::Shape(b)) => V::Shape(Arc::new(ShapeExpr::Diff(a, b))),
            (V::Path(a), V::Path(b)) if plus => V::Path(Arc::new(self.join(e, &a, &b)?)),
            (V::Text(a), V::Text(b)) if plus => V::Text(joined(&a, &b).into()),
            (a, b) => {
                let (Some((d, x)), Some((f, y))) = (measure(&a), measure(&b)) else {
                    return Err(self.mismatch(e, what));
                };
                let number = |d| matches!(d, Dim::Int | Dim::Number);
                let out = match (d, f) {
                    (d, f) if number(d) && number(f) => Dim::Number,
                    (Dim::Elev, Dim::Elev) if !plus => Dim::Length,
                    (Dim::Elev, Dim::Length) => Dim::Elev,
                    (Dim::Length, Dim::Elev) if plus => Dim::Elev,
                    (d, f) if d == f && !matches!(d, Dim::Elev | Dim::Scale) => d,
                    _ => return Err(self.mismatch(e, what)),
                };
                quantity(out, x + y * sign)
            }
        })
    }

    fn product(&mut self, e: &Expr, a: Value, b: Value) -> Eval<Value> {
        let bad = |s: &Self| Err(s.mismatch(e, "two values that can be multiplied"));
        match (&a, &b) {
            (Value::Int(x), Value::Int(y)) => {
                return match x.checked_mul(*y) {
                    Some(n) => Ok(Value::Int(n)),
                    None => self.range(e, "this whole number is too large"),
                };
            }
            (Value::Vec(v, n), k) | (k, Value::Vec(v, n)) => {
                return match measure(k) {
                    Some((Dim::Int | Dim::Number | Dim::Percent, k)) => Ok(Value::Vec(*v * k, *n)),
                    _ => bad(self),
                };
            }
            _ => {}
        }
        let (Some((d, x)), Some((f, y))) = (measure(&a), measure(&b)) else {
            return bad(self);
        };
        let number = |d| matches!(d, Dim::Int | Dim::Number);
        let scaled = |d| matches!(d, Dim::Length | Dim::Area | Dim::Angle | Dim::Percent | Dim::Slope);
        let out = match (d, f) {
            (d, f) if number(d) && number(f) => Dim::Number,
            (Dim::Slope, Dim::Length) | (Dim::Length, Dim::Slope) => Dim::Length,
            (Dim::Length, Dim::Length) => Dim::Area,
            (Dim::Percent, n) | (n, Dim::Percent) if number(n) => Dim::Number,
            (n, t) | (t, n) if number(n) && scaled(t) => t,
            (Dim::Percent, t) | (t, Dim::Percent) if scaled(t) => t,
            _ => return bad(self),
        };
        Ok(quantity(out, x * y))
    }

    fn quotient(&mut self, e: &Expr, a: Value, b: Value) -> Eval<Value> {
        let bad = |s: &Self| Err(s.mismatch(e, "two values that can be divided"));
        let Some((f, y)) = measure(&b) else {
            return bad(self);
        };
        if y == 0.0 {
            return self.range(e, "this divides by zero");
        }
        let number = |d| matches!(d, Dim::Int | Dim::Number);
        if let Value::Vec(v, n) = &a {
            return if number(f) || f == Dim::Percent { Ok(Value::Vec(*v / y, *n)) } else { bad(self) };
        }
        let Some((d, x)) = measure(&a) else {
            return bad(self);
        };
        let scaled = |d| matches!(d, Dim::Length | Dim::Area | Dim::Angle | Dim::Percent | Dim::Slope);
        let out = match (d, f) {
            (d, f) if number(d) && number(f) => Dim::Number,
            (t, n) if number(n) && scaled(t) => t,
            (d, f) if d == f && scaled(d) => Dim::Number,
            (Dim::Area, Dim::Length) | (Dim::Length, Dim::Slope) => Dim::Length,
            (t, Dim::Percent) if scaled(t) => t,
            (n, Dim::Percent) if number(n) => Dim::Number,
            _ => return bad(self),
        };
        Ok(quantity(out, x / y))
    }

    /// Text is compared where it is only literal: how a quantity in it prints is not known here.
    fn plain<'t>(&self, e: &Expr, t: &'t [TextPart]) -> Eval<String> {
        literal_text(t).ok_or_else(|| {
            let message = "this text holds a quantity, whose spelling depends on the drawing: compare the quantity itself";
            self.fail(e, codes::E_TEXT_UNITS, message.into())
        })
    }

    fn compare(&mut self, e: &Expr, op: BinOp, a: Value, b: Value) -> Eval<bool> {
        use Value as V;
        let (a, b) = match (&a, &b) {
            // Two levels are the same block or not; a level and an elevation are two elevations.
            (V::Block(_), V::Block(_)) if matches!(op, BinOp::Eq | BinOp::Ne) => (a, b),
            _ => (self.worth(a)?, self.worth(b)?),
        };
        let numbers = match (measure(&a), measure(&b)) {
            (Some((d, x)), Some((f, y))) => {
                let long = |d| matches!(d, Dim::Length | Dim::Elev);
                let number = |d| matches!(d, Dim::Int | Dim::Number);
                let alike = d == f || number(d) && number(f) || is_zero(&a) || is_zero(&b);
                if !alike {
                    return Err(self.mismatch(e, "two values of one dimension"));
                }
                Some((x, y, if long(d) || long(f) { same_length(x, y) } else { x == y }))
            }
            _ => None,
        };
        if let Some((x, y, same)) = numbers {
            return Ok(match op {
                BinOp::Eq => same,
                BinOp::Ne => !same,
                BinOp::Lt => x < y && !same,
                BinOp::Le => x < y || same,
                BinOp::Gt => x > y && !same,
                _ => x > y || same,
            });
        }
        let same = match (&a, &b) {
            (V::Text(x), V::Text(y)) => self.plain(e, x)? == self.plain(e, y)?,
            (V::Ratio(a, b), V::Slope(s) | V::Scale(s)) | (V::Slope(s) | V::Scale(s), V::Ratio(a, b)) => a / b == *s,
            (V::Ratio(a, b), V::Ratio(c, d)) => a * d == c * b,
            (V::Point(_) | V::Anchor(_), V::Point(_) | V::Anchor(_)) if a != b => {
                let at = |v: &V| match v {
                    V::Anchor(r) => self.run.anchor(r.owner, &r.name).map(|a| a.frame.origin),
                    V::Point(p) => Ok(*p),
                    _ => Ok(V3::ZERO),
                };
                let d = at(&a)? - at(&b)?;
                [d.x, d.y, d.z].iter().all(|x| x.abs() < RES / 2.0)
            }
            (V::Vec(p, n), V::Vec(q, m)) => {
                let d = *p - *q;
                n == m && [d.x, d.y, d.z].iter().all(|x| x.abs() < RES / 2.0)
            }
            _ => a == b,
        };
        match op {
            BinOp::Eq => Ok(same),
            BinOp::Ne => Ok(!same),
            _ => Err(self.mismatch(e, "two values that have an order")),
        }
    }

    // ---- References ----

    fn reference(&mut self, e: &Expr, p: &RefPath) -> Eval<Value> {
        let mut steps = p.steps.as_slice();
        let mut value = match &p.root {
            RefRoot::Local(name) => {
                let found = self.locals.iter().rev().find(|l| l.name == *name);
                match found {
                    Some(l) => l.value.clone(),
                    None => return Err(self.run.internal(format!("the variable `{name}` has no value"))),
                }
            }
            // In the body of a definition or a group, the instance (3.1 rule 2).
            RefRoot::SelfBlock => match self.me.or_else(|| self.run.block_of(self.at.id)) {
                Some(i) => Value::Block(i),
                None => return Err(self.fail(e, codes::E_NAME_SELF, "there is no block here to be `self`".into())),
            },
            RefRoot::Parent => {
                let from = self.me.unwrap_or(self.at.id);
                let up = if self.me.is_some() { self.run.parent_of(from) } else { self.run.block_of(from) };
                Value::Block(self.stands_in(e, up)?)
            }
            RefRoot::Host => {
                let (v, used) = self.host(e, self.me.unwrap_or(self.at.id), steps)?;
                steps = steps.get(used..).unwrap_or(&[]);
                v
            }
            RefRoot::View => {
                let (v, used) = self.view(e, steps)?;
                steps = steps.get(used..).unwrap_or(&[]);
                v
            }
            RefRoot::Missing(name) => {
                return Err(self.fail(e, codes::E_NAME_UNKNOWN, format!("there is nothing named `{name}`")));
            }
            RefRoot::Record(id) => {
                let (v, used) = self.record(e, &self.at.clone(), *id, steps)?;
                steps = steps.get(used..).unwrap_or(&[]);
                v
            }
        };
        while let Some((step, rest)) = steps.split_first() {
            steps = rest;
            value = match step {
                Step::Index(i) => {
                    let i = self.int(i)?;
                    self.item(e, &value, i)?
                }
                Step::Child(id) => {
                    let Value::Block(b) = value else { return Err(self.mismatch(e, "a block before a name")) };
                    let (v, used) = self.child(e, b, *id, steps)?;
                    steps = steps.get(used..).unwrap_or(&[]);
                    v
                }
                Step::Member(name) => {
                    match (&value, &**name) {
                        // Where the checker lets these stand after a block, they mean what stands round it.
                        (Value::Block(b), "host") => {
                            let (v, used) = self.host(e, *b, steps)?;
                            steps = steps.get(used..).unwrap_or(&[]);
                            value = v;
                            continue;
                        }
                        (Value::Block(b), "parent") => {
                            value = Value::Block(self.stands_in(e, self.run.parent_of(*b))?);
                            continue;
                        }
                        _ => {}
                    }
                    // `up.tread[3]` is one anchor.
                    if let (Value::Block(b), Some((Step::Index(i), after))) = (&value, rest.split_first()) {
                        if self.has_indexed(*b, name)? {
                            let i = self.int(i)?;
                            steps = after;
                            value = Value::Anchor(AnchorRef { owner: *b, name: format!("{name}[{i}]").into() });
                            continue;
                        }
                    }
                    // The width of a path is that of what was written, before its block turns it.
                    let of_path = matches!(rest.first(), Some(Step::Member(n))
                        if matches!(&**n, "width" | "depth" | "length" | "area"));
                    match &value {
                        Value::Block(b) if of_path => self.run.raw_value(*b, name)?,
                        _ => self.member(e, &value, name)?,
                    }
                }
            };
        }
        Ok(value)
    }

    fn stands_in(&self, e: &Expr, up: Option<InstId>) -> Eval<InstId> {
        up.ok_or_else(|| {
            let message = "nothing stands round this block to be its `parent`".into();
            self.fail(e, codes::E_NAME_UNKNOWN, message)
        })
    }

    /// `host`: the face that the nearest block outward is placed in, or a value of that face, or behind those one of the block
    /// that has it (3.1 rule 2); and how many of the steps after it that took.
    fn host(&self, e: &Expr, from: InstId, steps: &[Step]) -> Eval<(Value, usize)> {
        let Some((guest, face)) = self.run.host_of(from)? else {
            let message = "`host` means nothing here: neither this block nor one round it is placed `in` a face".into();
            return Err(self.fail(e, codes::E_NAME_HOST, message));
        };
        let Some(Step::Member(name)) = steps.first() else { return Ok((Value::Anchor(face), 0)) };
        // What a guest is placed in, and what it stands in, are two things.
        match &**name {
            "parent" => return Ok((Value::Block(self.stands_in(e, self.run.parent_of(guest))?), 1)),
            "host" => {
                let up = self.stands_in(e, self.run.parent_of(guest))?;
                let (v, used) = self.host(e, up, steps.get(1..).unwrap_or(&[]))?;
                return Ok((v, used + 1));
            }
            "start" | "end" | "inside" => return Ok((Value::Anchor(face), 0)),
            _ => {}
        }
        if let Some(v) = self.run.of_host(&face, name)? {
            return Ok((v, 1));
        }
        let v = self.run.member_value(face.owner, name, &|code, message| self.fail(e, code, message))?;
        Ok((v, 1))
    }

    /// `view.detail`: exists only inside a `symbol` section (9.4).
    fn view(&self, e: &Expr, steps: &[Step]) -> Eval<(Value, usize)> {
        let (Some(view), Some(Step::Member(name))) = (self.view, steps.first()) else {
            let message = "`view` exists only inside a `symbol` section".into();
            return Err(self.fail(e, codes::E_NAME_UNKNOWN, message));
        };
        let v = match &**name {
            "kind" => Value::Word(view.kind.clone()),
            "detail" => Value::Word(view.detail.clone()),
            "state" => Value::Word(view.state.clone()),
            "scale" => Value::Scale(view.scale),
            "cut" => match view.cut {
                Some(z) => Value::Elev(z),
                None => {
                    let message = "this view is not cut, so `view.cut` has no value".into();
                    return Err(self.fail(e, codes::E_REF_ABSENT, message));
                }
            },
            _ => return Err(self.fail(e, codes::E_NAME_UNKNOWN, format!("a view has no `{name}`"))),
        };
        Ok((v, 1))
    }

    /// `w1.pane`, `row.post[2]`, `w1.depth`: what stands in a group or in the body of a definition, by its record.
    fn child(&mut self, e: &Expr, of: InstId, id: RecordId, steps: &[Step]) -> Eval<(Value, usize)> {
        let place = self.run.at(of)?;
        let value = matches!(self.run.kind_input(id)?, Some(RecordKind::Let | RecordKind::Param));
        if !value {
            return self.record(e, &place, id, steps);
        }
        if self.run.declared_in(&place, id)?.is_none_or(|home| home.id != of) {
            let message = format!("`{}` has no such value", self.run.path_of(of));
            return Err(self.fail(e, codes::E_REF_DANGLING, message));
        }
        Ok((self.run.seen_outside(of, id)?, 0))
    }

    /// What a record means at a place, and how many of the steps after it say which of its instances.
    fn record(&mut self, e: &Expr, from: &Arc<Place>, id: RecordId, steps: &[Step]) -> Eval<(Value, usize)> {
        let gone = |s: &Self| {
            let message = "this names something that is no longer there".into();
            s.fail(e, codes::E_REF_DANGLING, message)
        };
        match self.run.kind_input(id)? {
            None => Err(gone(self)),
            Some(RecordKind::Let | RecordKind::Param) => match self.run.declared_in(from, id)? {
                // A `let` in a `symbol` may depend on the view, which no query knows of.
                Some(home) if self.view.is_some() && self.run.in_section(id)? => {
                    let view = self.view;
                    match self.run.value_in(home.id, None, id, keys::VALUE, view)? {
                        Some(v) => Ok((v, 0)),
                        None => Err(self.fail(e, codes::E_TYPE, "this has no value".into())),
                    }
                }
                Some(home) => {
                    let v = self.run.get::<Value>(Query::Let(home.id, id))?;
                    Ok(((*v).clone(), 0))
                }
                None => {
                    let message = "this stands in a body that this place is not in: name it through a block of it".into();
                    Err(self.fail(e, codes::E_REF_DANGLING, message))
                }
            },
            Some(RecordKind::For) => {
                let (home, i) = self.iteration(e, id)?;
                match &*self.run.control(home, id)? {
                    Control::Loop(items) => match usize::try_from(i).ok().and_then(|i| items.get(i)) {
                        Some(v) => Ok((v.clone(), 0)),
                        None => Err(self.run.internal("an iteration has no value".into())),
                    },
                    Control::Arm(_) => Err(self.run.internal("a loop has no range".into())),
                }
            }
            Some(RecordKind::Block(_) | RecordKind::Group) => {
                let mut given = Vec::new();
                for s in steps {
                    match s {
                        Step::Index(i) => given.push(self.int(i)?),
                        _ => break,
                    }
                }
                let fail = |code, message| self.fail(e, code, message);
                let (found, used) = self.run.locate(from, id, &given, &fail)?;
                Ok((listed(found), used))
            }
            Some(_) => Err(self.mismatch(e, "a name that has a value")),
        }
    }

    /// The place of the loop, and the ordinal of the iteration that this stands in.
    fn iteration(&self, e: &Expr, id: RecordId) -> Eval<(InstId, i64)> {
        let found = self.at.outward().find_map(|n| match (&n.up, n.step()) {
            (Some((up, _)), Some(PathStep::Iter(r, i))) if *r == id => Some((up.id, *i)),
            _ => None,
        });
        found.ok_or_else(|| self.mismatch(e, "the variable of a loop that stands round it"))
    }

    fn has_indexed(&self, b: InstId, name: &str) -> Eval<bool> {
        let schema = self.run.schema(b)?;
        Ok(schema.anchors.iter().any(|a| matches!(&a.name, AnchorName::Indexed(n) if &**n == name)))
    }

    fn item(&self, e: &Expr, v: &Value, i: i64) -> Eval<Value> {
        let Value::List(items) = v else {
            return Err(self.mismatch(e, "a list before an index"));
        };
        let found = usize::try_from(i).ok().and_then(|i| items.get(i));
        found.cloned().ok_or_else(|| {
            let message = format!("there is no number {i}: the list has {}, counted from 0", items.len());
            self.fail(e, codes::E_REF_ABSENT, message)
        })
    }

    fn member(&mut self, e: &Expr, v: &Value, name: &str) -> Eval<Value> {
        match v {
            Value::Block(b) => self.run.member_value(*b, name, &|code, message| self.fail(e, code, message)),
            Value::Anchor(r) => {
                // The other side of a face, its ends and its width are a matter of plan: no height may be read for them.
                if let Some(v) = self.run.flat_member(r, name)? {
                    return Ok(v);
                }
                let a = self.run.anchor(r.owner, &r.name)?;
                let part = |s: &str| Value::Anchor(AnchorRef { owner: r.owner, name: format!("{}.{s}", r.name).into() });
                match (a.class, name) {
                    (AnchorClass::Point, "x" | "y" | "z") => self.coordinate(a.frame.origin, name),
                    (AnchorClass::Face, "inside") | (AnchorClass::Face | AnchorClass::Edge, "start" | "end") => {
                        Ok(part(name))
                    }
                    (AnchorClass::Edge, "length") | (AnchorClass::Face, "width") => Ok(Value::Length(a.extent.x)),
                    (AnchorClass::Face, "height") => Ok(Value::Length(a.extent.y)),
                    (AnchorClass::Face, "base") => Ok(Value::Elev(a.frame.origin.z)),
                    (AnchorClass::Face, "top") => {
                        Ok(Value::Elev(a.frame.origin.z + a.frame.y.z * a.extent.y))
                    }
                    (AnchorClass::Face, "thickness") => match a.host {
                        crate::eval::HostForm::Slab { thickness } | crate::eval::HostForm::Sloped { thickness, .. } => {
                            Ok(Value::Length(thickness))
                        }
                        crate::eval::HostForm::Framed { depth, .. } => Ok(Value::Length(depth)),
                        crate::eval::HostForm::None => Err(self.mismatch(e, "a face that hosts, to have a thickness")),
                    },
                    _ => Err(self.mismatch(e, "a value that has such a member")),
                }
            }
            Value::Point(p) => self.coordinate(*p, name),
            Value::Vec(p, _) => match name {
                "x" => Ok(Value::Length(p.x)),
                "y" => Ok(Value::Length(p.y)),
                "z" => Ok(Value::Length(p.z)),
                _ => Err(self.mismatch(e, "a value that has such a member")),
            },
            Value::Path(p) => self.path_value(e, p, name),
            Value::Record(r) => match r.get(name) {
                Some(v) => Ok(v.clone()),
                None => Err(self.fail(e, codes::E_NAME_UNKNOWN, format!("this has no entry `{name}`"))),
            },
            _ => Err(self.mismatch(e, "a value that has such a member")),
        }
    }

    /// "`p.x`, `p.y` and `p.z` are a point's coordinates in that same frame" (2.2).
    fn coordinate(&self, p: V3, name: &str) -> Eval<Value> {
        if name == "z" {
            return Ok(Value::Length(p.z - self.context_z()?));
        }
        let p = self.context()?.local_point(p);
        Ok(Value::Length(if name == "x" { p.x } else { p.y }))
    }

    // ---- Calls ----

    fn call_let(&mut self, e: &Expr, id: RecordId, args: &[(Option<Sym>, Expr)]) -> Eval<Value> {
        let given: Eval<Vec<Value>> = args.iter().map(|(_, a)| self.eval(a, None)).collect();
        let given = given?;
        if self.calls >= CALLS_MAX {
            let message = format!("functions are called more than {CALLS_MAX} deep here");
            return Err(self.fail(e, codes::E_DEPTH, message));
        }
        let body = self.run.get::<Option<Expr>>(Query::Source(id, keys::VALUE.into()))?;
        // Its argument names are a field of the record, which the checker reads too.
        self.run.field(id, keys::ARGS)?;
        let names = self.run.doc.records.get(&id).map(arguments).unwrap_or_default();
        let home = self.run.declared_in(&self.at, id)?;
        let (Some(body), Some(at)) = (&*body, home) else {
            return Err(self.fail(e, codes::E_REF_DANGLING, "this function has no body".into()));
        };
        let mut inside = Ev {
            run: self.run,
            at,
            me: self.me,
            loc: Loc { record: id, field: Some(keys::VALUE.into()), tokens: None },
            locals: names
                .into_iter()
                .zip(given)
                .map(|(name, value)| Local { name, value, ordinal: None })
                .collect(),
            calls: self.calls + 1,
            work: self.work,
            view: self.view,
        };
        inside.eval(body, None)
    }

    fn call(&mut self, e: &Expr, name: &str, args: &[(Option<Sym>, Expr)]) -> Eval<Value> {
        if matches!(name, "poly" | "polyline") {
            return self.poly(e, name == "poly", args).map(|p| Value::Path(Arc::new(p)));
        }
        let plain: Vec<&Expr> = args.iter().filter(|(l, _)| l.is_none()).map(|(_, a)| a).collect();
        let label = |l: &str| args.iter().find(|(n, _)| n.as_deref() == Some(l)).map(|(_, a)| a);
        let path = |v: Vec<Vertex>, closed| Ok(Value::Path(Arc::new(path_of(v, closed))));
        let pos = |p| Ok(Value::Pos(Arc::new(p)));
        let shape = |s| Ok::<Value, Blocked>(Value::Shape(Arc::new(s)));
        match (name, plain.as_slice()) {
            // Numbers
            ("sin", [a]) => Ok(Value::Number(sin_cos(self.angle(a)?).0)),
            ("cos", [a]) => Ok(Value::Number(sin_cos(self.angle(a)?).1)),
            ("tan", [a]) | ("slope", [a]) => {
                let (s, c) = sin_cos(self.angle(a)?);
                if c.abs() < 1e-12 {
                    return self.range(e, "the tangent of a right angle has no value");
                }
                Ok(if name == "tan" { Value::Number(s / c) } else { Value::Slope(s / c) })
            }
            ("angle", [a]) => match self.value(a, Some(&Type::Slope))? {
                Value::Slope(s) => Ok(Value::Angle(libm::atan(s))),
                _ => Err(self.mismatch(a, "a slope")),
            },
            ("atan2", [a, b]) => {
                let (_, v) = self.alike(e, &[a, b])?;
                let [y, x] = v.as_slice() else { return Err(self.mismatch(e, "two values")) };
                Ok(Value::Angle(libm::atan2(*y, *x)))
            }
            ("min" | "max", v) => {
                let (d, v) = self.alike(e, v)?;
                let pick = if name == "min" { f64::min } else { f64::max };
                Ok(quantity(d, v.into_iter().reduce(pick).unwrap_or(0.0)))
            }
            ("abs", v) => {
                let (d, v) = self.alike(e, v)?;
                Ok(quantity(d, v.first().copied().unwrap_or(0.0).abs()))
            }
            ("clamp", v) => {
                let (d, v) = self.alike(e, v)?;
                let [x, lo, hi] = v.as_slice() else { return Err(self.mismatch(e, "three values")) };
                if lo > hi {
                    return self.range(e, "the lower bound is above the upper one");
                }
                Ok(quantity(d, x.max(*lo).min(*hi)))
            }
            ("lerp", [a, b, t]) => {
                let (d, v) = self.alike(e, &[a, b])?;
                let [x, y] = v.as_slice() else { return Err(self.mismatch(e, "two values")) };
                let t = match measure(&self.eval(t, None)?) {
                    Some((Dim::Int | Dim::Number | Dim::Percent, t)) => t,
                    _ => return Err(self.mismatch(t, "a number")),
                };
                let d = if d == Dim::Int { Dim::Number } else { d };
                // Exact at both ends.
                Ok(quantity(d, x * (1.0 - t) + y * t))
            }
            ("mod", v) => {
                let (d, v) = self.alike(e, v)?;
                let [x, step] = v.as_slice() else { return Err(self.mismatch(e, "two values")) };
                if *step == 0.0 {
                    return self.range(e, "this divides by zero");
                }
                Ok(quantity(d, mod_step(*x, *step)))
            }
            ("floor" | "ceil" | "round", [a]) => {
                let Some((Dim::Int | Dim::Number, x)) = measure(&self.eval(a, None)?) else {
                    return Err(self.mismatch(a, "a number"));
                };
                if !x.is_finite() || x.abs() > 9.0e15 {
                    return self.range(e, "this whole number is too large");
                }
                Ok(Value::Int(match name {
                    "floor" => floor_int(x),
                    "ceil" => ceil_int(x),
                    _ => round_int(x),
                }))
            }
            ("floor" | "ceil" | "round", v) => {
                let (d, v) = self.alike(e, v)?;
                let [x, step] = v.as_slice() else { return Err(self.mismatch(e, "two values")) };
                if *step <= 0.0 {
                    return self.range(e, "the step has to be more than zero");
                }
                Ok(quantity(d, match name {
                    "floor" => floor_step(*x, *step),
                    "ceil" => ceil_step(*x, *step),
                    _ => round_step(*x, *step),
                }))
            }
            ("sqrt", [a]) => {
                let (d, x) = match measure(&self.eval(a, None)?) {
                    Some((Dim::Area, x)) => (Dim::Length, x),
                    Some((Dim::Int | Dim::Number, x)) => (Dim::Number, x),
                    _ => return Err(self.mismatch(a, "a number or an area")),
                };
                if x < 0.0 {
                    return self.range(e, "a negative number has no square root");
                }
                Ok(quantity(d, x.sqrt()))
            }
            ("sum", [a]) => {
                let Value::List(v) = self.eval(a, None)? else { return Err(self.mismatch(a, "a list")) };
                let mut out = v.first().cloned().unwrap_or(Value::Int(0));
                for x in v.iter().skip(1) {
                    out = self.sum(e, true, out, x.clone())?;
                }
                Ok(out)
            }
            ("len", [a]) => match self.eval(a, None)? {
                Value::List(v) => Ok(Value::Int(v.len() as i64)),
                _ => Err(self.mismatch(a, "a list")),
            },
            ("index", [a]) => self.ordinal(a),
            // Paths
            ("rect", [w, d]) => {
                let (w, d) = (self.length(w)?, self.length(d)?);
                self.positive(e, &[w, d])?;
                let (at, fixed) = match label("at") {
                    Some(p) => {
                        let (p, fixed, _) = self.place(p)?;
                        (p.xy(), fixed)
                    }
                    None => (V2::ZERO, false),
                };
                let axes = if fixed { self.context()? } else { Frame::WORLD };
                let corner = |x: f64, y: f64, l: &str| {
                    let v = at + axes.vector(V3::new(x, y, 0.0)).xy();
                    Vertex { fixed, ..Vertex::at(v.x, v.y).named(l) }
                };
                path(vec![corner(0.0, 0.0, "south"), corner(w, 0.0, "east"), corner(w, d, "north"), corner(0.0, d, "west")], true)
            }
            ("ell", [w, d, nw, nd]) => {
                let v: Eval<Vec<f64>> = [w, d, nw, nd].iter().map(|x| self.length(x)).collect();
                let v = v?;
                self.positive(e, &v)?;
                let corner = match label("corner") {
                    Some(c) => match self.eval(c, Some(&crate::lang::expr::schema::words(&["ne", "nw", "se", "sw"])))? {
                        Value::Word(w) => w,
                        _ => return Err(self.mismatch(c, "a corner")),
                    },
                    None => "ne".into(),
                };
                let [w, d, nw, nd] = v.as_slice() else { return Err(self.mismatch(e, "four lengths")) };
                if nw >= w || nd >= d {
                    return self.range(e, "the notch is as large as the whole");
                }
                path(ell(*w, *d, *nw, *nd, &corner), true)
            }
            ("circle", [r]) => {
                let (r, n) = (self.length(r)?, self.facets(label("facets"), FACETS)?);
                self.positive(e, &[r])?;
                path(polygon(n, r), true)
            }
            ("regular", [n, r]) => {
                let (n, r) = (self.facets(Some(n), FACETS)?, self.length(r)?);
                self.positive(e, &[r])?;
                path(polygon(n, r), true)
            }
            ("arc", [c, r]) => {
                let (c, fixed, _) = self.place(c)?;
                let r = self.length(r)?;
                self.positive(e, &[r])?;
                let from = label("from").map_or(Ok(0.0), |a| self.angle(a))?;
                let to = label("to").map_or(Ok(TAU), |a| self.angle(a))?;
                let share = ((to - from).abs() / TAU * FACETS as f64 - 1e-9).ceil().max(1.0);
                let n = match label("facets") {
                    Some(n) => self.count(n, 1)?,
                    None => share.min(FACETS_MAX as f64) as i64,
                };
                if from == to {
                    return self.range(e, "the arc has no length");
                }
                let axes = if fixed { self.context()? } else { Frame::WORLD };
                let vertex = |i: i64| {
                    let (s, co) = sin_cos(from + (to - from) * i as f64 / n as f64);
                    let p = c.xy() + axes.vector(V3::new(r * co, r * s, 0.0)).xy();
                    Vertex { fixed, ..Vertex::at(p.x, p.y) }
                };
                path((0..=n).map(vertex).collect(), false)
            }
            ("wing", [face, at, w, d]) => {
                let turn = label("angle").map_or(Ok(FRAC_PI_2), |a| self.angle(a))?;
                let (points, mirrored) = self.wing(e, face, at, [w, d], turn)?;
                let p = path_of(points, false);
                Ok(Value::Path(Arc::new(if mirrored { reversed(&p) } else { p })))
            }
            // Positions on a face
            ("left", [d]) => pos(FacePos::Left(self.length(d)?)),
            ("right", [d]) => pos(FacePos::Right(self.length(d)?)),
            ("start", [d]) => pos(FacePos::Start(self.length(d)?)),
            ("end", [d]) => pos(FacePos::End(self.length(d)?)),
            ("from", [p, d]) => {
                let p = self.world_place(p)?;
                pos(FacePos::From(p, self.length(d)?))
            }
            ("spread", [i, n]) => {
                let (i, n) = (self.int(i)?, self.count(n, 1)?);
                match (u32::try_from(i), u32::try_from(n)) {
                    (Ok(i), Ok(n)) if i < n => pos(FacePos::Spread(i, n)),
                    _ => self.range(e, &format!("there is no place {i} among {n}, counted from 0")),
                }
            }
            ("bay", [i]) => {
                let n = self.int(i)?;
                match u32::try_from(n) {
                    Ok(n) => pos(FacePos::Bay(n)),
                    Err(_) => self.range(e, "bays are counted from 0"),
                }
            }
            // Points and directions
            ("world", [x, y, z @ ..]) => {
                let z = z.first().map_or(Ok(0.0), |z| self.length(z))?;
                Ok(Value::Point(V3::new(self.length(x)?, self.length(y)?, z)))
            }
            ("mid", [p, q]) => {
                let (p, q, world, n) = self.two_places(p, q)?;
                let m = (p + q) * 0.5;
                Ok(if world { Value::Point(m) } else { Value::Vec(m, n) })
            }
            ("dist", [p, q]) => {
                let (p, q, ..) = self.two_places(p, q)?;
                Ok(Value::Length((p - q).length()))
            }
            ("point_on", [on, d]) => {
                let v = self.eval(on, None)?;
                let d = self.length(d)?;
                self.point_on(e, &v, d)
            }
            ("foot", [p, on]) => {
                let v = self.eval(on, None)?;
                self.foot(p, on, &v)
            }
            ("toward", [p]) => self.value(p, Some(&Type::Dir)),
            ("polar", [d, a]) => {
                let (d, (s, c)) = (self.length(d)?, sin_cos(self.angle(a)?));
                Ok(Value::Vec(V3::new(d * c, d * s, 0.0), 2))
            }
            // Shapes
            ("box", [w, d, h]) => {
                let size = V3::new(self.length(w)?, self.length(d)?, self.length(h)?);
                self.placed(e, ShapeExpr::Box { size }, &label)
            }
            ("cylinder", [r, h]) => {
                let (r, h) = (self.length(r)?, self.length(h)?);
                let facets = self.facets(label("facets"), FACETS)? as u32;
                self.placed(e, ShapeExpr::Cylinder { r, h, facets }, &label)
            }
            ("prism", [p, h]) => {
                let (path, h) = (self.path(p)?, self.length(h)?);
                self.placed(e, ShapeExpr::Prism { path, h }, &label)
            }
            ("cut", [s, p]) => {
                let s = self.shape(s)?;
                match self.eval(p, Some(&Type::Plane))? {
                    Value::Plane(p) => self.placed(e, ShapeExpr::Cut(s, p), &label),
                    _ => Err(self.mismatch(p, "a plane")),
                }
            }
            ("union" | "inter", [list]) => {
                let Value::List(v) = self.eval(list, None)? else { return Err(self.mismatch(list, "a list")) };
                let one = |v: &Value| match v {
                    Value::Shape(s) => Ok(s.clone()),
                    _ => Err(self.mismatch(list, "a list of shapes")),
                };
                let v: Vec<Arc<ShapeExpr>> = v.iter().map(one).collect::<Eval<_>>()?;
                let s = if name == "union" { ShapeExpr::Union(v) } else { ShapeExpr::Inter(v) };
                self.placed(e, s, &label)
            }
            // Planes and scales
            ("plane", [p, n]) => {
                let (p, ..) = self.place(p)?;
                let normal = self.normal(n)?;
                Ok(Value::Plane(Plane::through(p, normal)))
            }
            ("plane3", [p, q, r]) => {
                let (p, q, r) = (self.place(p)?.0, self.place(q)?.0, self.place(r)?.0);
                match (q - p).cross(r - p).normalized() {
                    Some(n) if (q - p).cross(r - p).length() > RES * RES => Ok(Value::Plane(Plane::through(p, n))),
                    _ => self.range(e, "the three points lie on one line"),
                }
            }
            ("scale", [paper, real]) => {
                let (a, b) = (self.length(paper)?, self.length(real)?);
                if a <= 0.0 || b <= 0.0 {
                    return self.range(e, "the lengths of a scale have to be more than zero");
                }
                Ok(Value::Scale(a / b))
            }
            ("asset", [a]) => self.value(a, Some(&Type::Asset)),
            // Selectors
            ("tag", [a]) => match self.eval(a, None)? {
                Value::Text(t) => {
                    let t = self.plain(a, &t)?;
                    Ok(Value::Selector(Arc::new(Selector::Tag(t.into()))))
                }
                _ => Err(self.mismatch(a, "a text")),
            },
            ("storey", [a]) => match self.eval(a, None)? {
                Value::Block(b) => Ok(Value::Selector(Arc::new(Selector::Storey(b)))),
                _ => Err(self.mismatch(a, "a level")),
            },
            ("kind" | "class", [a]) => {
                let s = match &a.node {
                    Node::Lit(Value::Word(w)) if name == "class" => Selector::Class(w.clone()),
                    Node::Lit(Value::Word(w)) => Selector::Kind(KindRef::Builtin(w.clone())),
                    Node::Ref(RefPath { root: RefRoot::Record(id), .. }) => Selector::Kind(KindRef::Defined(*id)),
                    _ => return Err(self.mismatch(a, "the name of a kind")),
                };
                Ok(Value::Selector(Arc::new(s)))
            }
            ("text", [a]) => {
                let v = self.eval(a, None)?;
                Ok(Value::Text(self.text(a, v)?.into()))
            }
            _ => {
                let _ = shape;
                Err(self.mismatch(e, &format!("other arguments for `{name}`")))
            }
        }
    }

    /// Several values as one dimension, a bare zero taking that of the others.
    fn alike(&mut self, e: &Expr, args: &[&Expr]) -> Eval<(Dim, Vec<f64>)> {
        let mut out = Vec::with_capacity(args.len());
        let mut dim: Option<Dim> = None;
        for a in args {
            let v = self.eval(a, None)?;
            let v = self.worth(v)?;
            let Some((d, x)) = measure(&v) else {
                return Err(self.mismatch(a, "a number or a quantity"));
            };
            let number = |d| matches!(d, Dim::Int | Dim::Number);
            dim = Some(match dim {
                None => d,
                Some(was) if was == d => d,
                Some(was) if number(was) && number(d) => Dim::Number,
                Some(was) if is_zero(&v) => was,
                Some(was) if number(was) && out.iter().all(|x| *x == 0.0) => d,
                Some(_) => return Err(self.mismatch(e, "values of one dimension")),
            });
            out.push(x);
        }
        Ok((dim.unwrap_or(Dim::Number), out))
    }

    fn ordinal(&self, a: &Expr) -> Eval<Value> {
        let Node::Ref(p) = &a.node else {
            return Err(self.mismatch(a, "the variable of a loop"));
        };
        let i = match &p.root {
            RefRoot::Local(name) => self.locals.iter().rev().find(|l| l.name == *name).and_then(|l| l.ordinal),
            RefRoot::Record(id) => Some(self.iteration(a, *id)?.1),
            _ => None,
        };
        i.map(Value::Int).ok_or_else(|| self.mismatch(a, "the variable of a loop that stands round it"))
    }

    fn positive(&self, e: &Expr, v: &[f64]) -> Eval<()> {
        if v.iter().all(|x| *x > 0.0) {
            return Ok(());
        }
        Err(self.fail(e, codes::E_PATH, "the lengths of a path have to be more than zero".into()))
    }

    fn count(&mut self, e: &Expr, least: i64) -> Eval<i64> {
        let n = self.int(e)?;
        if n < least || n > FACETS_MAX {
            return self.range(e, &format!("this has to be from {least} to {FACETS_MAX}, and is {n}"));
        }
        Ok(n)
    }

    fn facets(&mut self, e: Option<&Expr>, default: i64) -> Eval<i64> {
        e.map_or(Ok(default), |e| self.count(e, 3))
    }

    /// A point in the world.
    fn world_place(&mut self, e: &Expr) -> Eval<V3> {
        let (p, world, _) = self.place(e)?;
        Ok(if world { p } else { self.context()?.point(p) })
    }

    /// `at:`, `facing:` or `rotated:`, `tilt:` and `roll:` on a constructor of a shape.
    fn placed<'a>(
        &mut self,
        e: &Expr,
        s: ShapeExpr,
        label: &dyn Fn(&str) -> Option<&'a Expr>,
    ) -> Eval<Value> {
        let names = ["at", "facing", "rotated", "tilt", "roll"];
        if names.iter().all(|n| label(n).is_none()) {
            return Ok(Value::Shape(Arc::new(s)));
        }
        let at = match label("at") {
            Some(a) => match self.place(a)? {
                (p, false, _) => p,
                _ => return Err(self.mismatch(a, "an offset: a shape is placed in its own frame")),
            },
            None => V3::ZERO,
        };
        let heading = match (label("facing"), label("rotated")) {
            (Some(_), Some(_)) => {
                let message = "`facing` and `rotated` both give the heading".into();
                return Err(self.fail(e, codes::E_PARAM_BOTH, message));
            }
            (Some(d), None) => match self.value(d, Some(&Type::Dir))? {
                Value::Word(w) => compass_turn(&w).unwrap_or(0.0),
                Value::Vec(p, _) => {
                    let d = p - at;
                    libm::atan2(-d.x, d.y)
                }
                _ => return Err(self.mismatch(d, "a direction in the shape's own frame")),
            },
            (None, Some(a)) => self.angle(a)?,
            (None, None) => 0.0,
        };
        let tilt = label("tilt").map_or(Ok(0.0), |a| self.angle(a))?;
        let roll = label("roll").map_or(Ok(0.0), |a| self.angle(a))?;
        Ok(Value::Shape(Arc::new(ShapeExpr::Placed(turned_frame(at, heading, tilt, roll), Arc::new(s)))))
    }

    fn normal(&mut self, e: &Expr) -> Eval<V3> {
        let v = match self.eval(e, Some(&Type::Dir))? {
            Value::Word(w) => {
                let (s, c) = sin_cos(compass_turn(&w).unwrap_or(0.0));
                V3::new(-s, c, 0.0)
            }
            Value::Vec(v, _) => v,
            Value::Tuple(t) => {
                let v: Option<Vec<f64>> = t
                    .iter()
                    .map(|x| match measure(x) {
                        Some((Dim::Int | Dim::Number, x)) => Some(x),
                        _ => None,
                    })
                    .collect();
                match v.as_deref() {
                    Some([x, y, z]) => V3::new(*x, *y, *z),
                    _ => return Err(self.mismatch(e, "a direction")),
                }
            }
            _ => return Err(self.mismatch(e, "a direction")),
        };
        match v.normalized() {
            Some(n) => Ok(n),
            None => self.range(e, "a normal of no length has no direction"),
        }
    }

    fn text(&self, e: &Expr, v: Value) -> Eval<Vec<TextPart>> {
        let lit = |s: String| Ok(vec![TextPart::Lit(s)]);
        // No spelling of a number depends on the machine: these are Rust's shortest forms.
        match self.worth(v)? {
            Value::Text(t) => Ok(t.to_vec()),
            Value::Length(x) => Ok(vec![TextPart::Length(x)]),
            Value::Area(x) => Ok(vec![TextPart::Area(x)]),
            Value::Elev(x) => Ok(vec![TextPart::Elev(x)]),
            Value::Slope(x) => Ok(vec![TextPart::Slope(x)]),
            Value::Int(x) => lit(x.to_string()),
            Value::Number(x) => lit(x.to_string()),
            Value::Percent(x) => lit(format!("{}%", round_step(x * 100.0, 1e-9))),
            Value::Ratio(a, b) => lit(format!("{a}:{b}")),
            Value::Scale(x) if x > 0.0 => lit(format!("1:{}", round_step(1.0 / x, 1e-6))),
            Value::Angle(x) => lit(format!("{}°", round_step(x.to_degrees(), 1e-9))),
            Value::Bool(b) => lit(b.to_string()),
            Value::Word(w) => lit(w.to_string()),
            Value::Block(b) => lit(self.run.text_name(b)?),
            _ => Err(self.mismatch(e, "a value that has a text")),
        }
    }

    // ---- Paths ----

    fn poly(&mut self, e: &Expr, closed: bool, args: &[(Option<Sym>, Expr)]) -> Eval<Path2> {
        let mut given: Vec<(Option<Sym>, Value)> = Vec::new();
        if let [(None, one)] = args {
            match self.eval(one, Some(&Type::List(Box::new(Type::Point))))? {
                Value::List(v) => given.extend(v.iter().map(|v| (None, v.clone()))),
                _ => return Err(self.mismatch(one, "a list of points")),
            }
        } else {
            for (l, a) in args {
                if let Some(l) = l.as_ref().filter(|l| is_taken(l)) {
                    return Err(self.taken_label(l, a));
                }
                given.push((l.clone(), self.value(a, Some(&Type::Point))?));
            }
        }
        let least = if closed { 3 } else { 2 };
        if given.len() < least {
            return Err(self.fail(e, codes::E_PATH, format!("this path needs at least {least} points")));
        }
        let mut out: Vec<Vertex> = Vec::with_capacity(given.len());
        for (label, v) in &given {
            let (p, fixed, face) = match self.coerce(v.clone(), &Type::Point)? {
                Some(Value::Vec(p, _)) => (p.xy(), false, None),
                Some(Value::Point(p)) => (p.xy(), true, None),
                Some(Value::Anchor(a)) => (V2::ZERO, true, Some(a)),
                _ => return Err(self.mismatch(e, "points")),
            };
            out.push(Vertex { p, fixed, label: label.clone(), face });
        }
        // An end given as a face lies at the foot of the perpendicular from the vertex next to it (4.3).
        let last = out.len() - 1;
        for i in 0..out.len() {
            let Some(face) = out.get(i).and_then(|v| v.face.clone()) else { continue };
            if closed || i != 0 && i != last {
                let message = "only the first and the last point of an open path can be a face".into();
                return Err(self.fail(e, codes::E_PATH, message));
            }
            let beside = out.get(if i == 0 { 1 } else { last - 1 });
            let Some((p, fixed)) = beside.filter(|v| v.face.is_none()).map(|v| (v.p, v.fixed)) else {
                return Err(self.fail(e, codes::E_PATH, "a path cannot run from a face to a face".into()));
            };
            let p = if fixed { p.with_z(0.0) } else { self.context()?.point(p.with_z(0.0)) };
            // Where the face runs, and not how high it is.
            let (frame, _) = self.run.face_in_world(&face)?;
            if frame.z.z.abs() > 1e-9 {
                return Err(self.mismatch(e, "points, or an upright face at an end"));
            }
            let off = (p - frame.origin).dot(frame.z);
            if let Some(v) = out.get_mut(i) {
                v.p = (p - frame.z * off).xy();
            }
        }
        self.in_world(path_of(out, closed))
    }

    /// An edge label that is the name of an anchor (4.3). Its fix is another label, in this place and no other: what refers to
    /// the edge has been read as the anchor of that name.
    fn taken_label(&self, label: &Sym, point: &Expr) -> Blocked {
        let message = format!("`{label}` cannot be the label of an edge: it is the name of an anchor");
        // The label and its colon stand before the point.
        let tokens = Some((point.tokens.0.saturating_sub(2), point.tokens.1));
        let mut d = diag(codes::E_ANCHOR, message);
        d.at = Some(Loc { tokens, ..self.loc.clone() });
        let source = self.loc.field.as_ref().and_then(|key| {
            let text = text_of(self.run.doc.records.get(&self.loc.record)?, key)?;
            Some((key.clone(), parse_expr(text)))
        });
        if let Some((field, (mut whole, problems))) = source {
            if problems.is_empty() && rename_label(&mut whole, point.tokens, &format!("{label}_edge").into()) {
                d.fixes.push(Fix {
                    title: format!("call the edge `{label}_edge`"),
                    ops: vec![Op::SetField {
                        id: self.loc.record,
                        field,
                        value: Some(ExprSrc(expr_text(&whole).as_str().into())),
                    }],
                });
            }
        }
        self.run.emit(d)
    }

    /// The mirrors that this expression stands under.
    fn mirrors(&self) -> Eval<Vec<InstId>> {
        self.run.mirrors_from(match self.me {
            Some(i) => self.run.parent_of(i),
            None => self.run.block_of(self.at.id),
        })
    }

    /// A path that is made of points of the world, by the rule of all such paths: its outside is on the right of travel. Under
    /// a mirror the order in which its points are written has it on the left.
    fn in_world(&self, p: Path2) -> Eval<Path2> {
        let world = !p.fixed.is_empty() && p.fixed.iter().all(|f| *f);
        Ok(if world && self.mirrors()?.len() % 2 == 1 { reversed(&p) } else { p })
    }

    /// An open three-segment path that leaves a host face at the position `at`, projects `depth` and returns (4.6). `near`
    /// is at the left end, so the outside of the path is the outside of the wing; in a mirror it is the other way round, which
    /// comes with the points.
    fn wing(&mut self, e: &Expr, face: &Expr, at: &Expr, size: [&Expr; 2], turn: f64) -> Eval<(Vec<Vertex>, bool)> {
        let Value::Anchor(name) = self.value(face, Some(&Type::Anchor(AnchorClass::Face)))? else {
            return Err(self.mismatch(face, "a face"));
        };
        let Value::Pos(pos) = self.value(at, Some(&Type::Pos))? else {
            return Err(self.mismatch(at, "a position on the face"));
        };
        let [w, d] = [self.length(size[0])?, self.length(size[1])?];
        // In a mirrored group with its host, the left end is the image of what was the left end (4.2 rule 3).
        let plan = self.run.face_plan(&name)?;
        let frame = self.run.face_under_mirrors(&self.mirrors()?, &name, &plan)?;
        if frame.z.z.abs() > 1e-9 {
            return Err(self.mismatch(face, "an upright face"));
        }
        let (s, c) = sin_cos(turn);
        if w <= 0.0 || d <= 0.0 || s <= 1e-6 {
            return self.range(e, "a wing has a width and a depth, and sides that leave the face");
        }
        let in_by = d * c / s;
        let outer = w - 2.0 * in_by;
        if outer <= 0.0 {
            let message = format!("at this angle the sides of the wing meet {} before its outer edge", metres(-outer));
            return self.range(e, &message);
        }
        let from = self.run.spot(&pos, &plan, w, &|| Ok(frame), &|code, m| self.fail(at, code, m))?.u - w / 2.0;
        let vertex = |u: f64, out: f64, label: Option<&str>, face: Option<AnchorRef>| {
            let p = (frame.origin + frame.x * (from + u) + frame.z * out).xy();
            Vertex { p, fixed: true, label: label.map(Sym::from), face }
        };
        let points = vec![
            vertex(0.0, 0.0, Some("near"), Some(name.clone())),
            vertex(in_by, d, Some("outer"), None),
            vertex(w - in_by, d, Some("far"), None),
            vertex(w, 0.0, None, Some(name)),
        ];
        Ok((points, frame.is_reflection()))
    }

    fn join(&self, e: &Expr, a: &Path2, b: &Path2) -> Eval<Path2> {
        let (a, b) = (clean_path(a), clean_path(b));
        let bad = |m: &str| Err(self.fail(e, codes::E_PATH, m.into()));
        if a.closed || b.closed {
            return bad("only open paths can be joined");
        }
        let (Some(p), Some(q)) = (a.pts.last(), b.pts.first()) else {
            return bad("a path without points cannot be joined");
        };
        if a.fixed.last() != b.fixed.first() || (*p - *q).length() > T_IN {
            return bad("the second path does not start where the first one ends");
        }
        let keep = a.pts.len() - 1;
        let chain = |x: &[V2], y: &[V2]| x.iter().take(keep).chain(y).copied().collect();
        let [start, _] = a.ends.clone();
        let [_, end] = b.ends.clone();
        Ok(Path2 {
            pts: chain(&a.pts, &b.pts),
            closed: false,
            fixed: a.fixed.iter().take(keep).chain(&b.fixed).copied().collect(),
            labels: a.labels.iter().take(keep).chain(&b.labels).cloned().collect(),
            holes: Vec::new(),
            ends: [start, end],
        })
    }

    /// A vertex as a value: fixed ones are points, the others offsets still to be read by the field that takes them.
    fn vertex(p: V2, fixed: bool) -> Value {
        if fixed {
            Value::Point(p.with_z(0.0))
        } else {
            Value::Vec(p.with_z(0.0), 2)
        }
    }

    /// Whether the vertices of a path are world positions; an error when some are and some are not.
    fn unmixed(&self, e: &Expr, p: &Path2) -> Eval<bool> {
        let fixed = p.fixed.iter().filter(|f| **f).count();
        if fixed > 0 && fixed < p.pts.len() {
            let message = "this path mixes points as written with points of other blocks, which stand in other frames";
            return Err(self.fail(e, codes::E_PATH_MIXED, message.into()));
        }
        Ok(fixed > 0)
    }

    fn path_value(&self, e: &Expr, p: &Path2, name: &str) -> Eval<Value> {
        let p = &clean_path(p);
        if matches!(name, "length" | "area" | "width" | "depth" | "center") {
            self.unmixed(e, p)?;
        }
        let bounds = || Rect2::from_points(p.pts.iter().copied());
        Ok(match name {
            "length" => Value::Length(edges(p).iter().map(|(a, b, _)| (*b - *a).length()).sum()),
            "area" if !p.closed => {
                return Err(self.fail(e, codes::E_PATH, "an open path has no area".into()));
            }
            "area" => {
                let holes: f64 = p.holes.iter().map(|h| ring_area(h).abs()).sum();
                Value::Area(ring_area(&p.pts).abs() - holes)
            }
            "width" => Value::Length(bounds().size().x),
            "depth" => Value::Length(bounds().size().y),
            "center" => Self::vertex(bounds().center(), self.unmixed(e, p)?),
            "start" | "end" => {
                let i = if name == "start" || p.closed { 0 } else { p.pts.len().saturating_sub(1) };
                match (p.pts.get(i), p.fixed.get(i)) {
                    (Some(v), Some(f)) => Self::vertex(*v, *f),
                    _ => return Err(self.fail(e, codes::E_PATH, "this path has no points".into())),
                }
            }
            "points" => {
                let all = p.pts.iter().zip(&p.fixed);
                Value::List(all.map(|(v, f)| Self::vertex(*v, *f)).collect())
            }
            _ => return Err(self.mismatch(e, "a value that a path has")),
        })
    }

    fn point_on(&self, e: &Expr, on: &Value, d: f64) -> Eval<Value> {
        let beyond = |length: f64| {
            let message = format!(
                "{} is not on it: it is {} long",
                message_metres(d, 3),
                message_metres(length, 3)
            );
            self.fail(e, codes::E_RANGE, message)
        };
        match on {
            Value::Path(p) => {
                let p = clean_path(p);
                let fixed = self.unmixed(e, &p)?;
                let mut left = d;
                let all = edges(&p);
                let length: f64 = all.iter().map(|(a, b, _)| (*b - *a).length()).sum();
                if d < -RES || d > length + RES || all.is_empty() {
                    return Err(beyond(length));
                }
                let last = all.len() - 1;
                for (i, (a, b, _)) in all.iter().enumerate() {
                    let l = (*b - *a).length();
                    if (left <= l || i == last) && l > 0.0 {
                        return Ok(Self::vertex(*a + (*b - *a) * (left / l).clamp(0.0, 1.0), fixed));
                    }
                    left -= l;
                }
                Err(beyond(length))
            }
            Value::Anchor(r) => {
                let a = self.run.anchor(r.owner, &r.name)?;
                if a.class == AnchorClass::Point {
                    return Err(self.mismatch(e, "a path or an edge"));
                }
                if d < -RES || d > a.extent.x + RES {
                    return Err(beyond(a.extent.x));
                }
                Ok(Value::Point(a.frame.origin + a.frame.x * d))
            }
            _ => Err(self.mismatch(e, "a path or an edge")),
        }
    }

    fn foot(&mut self, p: &Expr, on: &Expr, target: &Value) -> Eval<Value> {
        match target {
            Value::Anchor(r) => {
                let a = self.run.anchor(r.owner, &r.name)?;
                let q = self.world_place(p)?;
                let from = q - a.frame.origin;
                match a.class {
                    AnchorClass::Face => Ok(Value::Point(q - a.frame.z * from.dot(a.frame.z))),
                    AnchorClass::Edge => Ok(Value::Point(a.frame.origin + a.frame.x * from.dot(a.frame.x))),
                    AnchorClass::Point => Err(self.mismatch(on, "a face, an edge or a path")),
                }
            }
            Value::Path(path) => {
                let path = clean_path(path);
                let fixed = self.unmixed(on, &path)?;
                let (q, world, _) = self.place(p)?;
                let q = match (fixed, world) {
                    (true, false) => self.context()?.point(q),
                    (false, true) => self.context()?.local_point(q),
                    _ => q,
                }
                .xy();
                let near = edges(&path).into_iter().map(|(a, b, _)| {
                    let ab = b - a;
                    let t = if ab.dot(ab) > 0.0 { ((q - a).dot(ab) / ab.dot(ab)).clamp(0.0, 1.0) } else { 0.0 };
                    a + ab * t
                });
                // The first of several that are equally near.
                let best = near.reduce(|x, y| if (y - q).length() < (x - q).length() { y } else { x });
                match best {
                    Some(v) => Ok(Self::vertex(v, fixed)),
                    None => Err(self.fail(on, codes::E_PATH, "this path has no edges".into())),
                }
            }
            _ => Err(self.mismatch(on, "a face, an edge or a path")),
        }
    }

    fn method(&mut self, e: &Expr, recv: &Expr, name: &str, args: &[(Option<Sym>, Expr)]) -> Eval<Value> {
        let v = self.eval(recv, None)?;
        let plain: Vec<&Expr> = args.iter().filter(|(l, _)| l.is_none()).map(|(_, a)| a).collect();
        match (&v, name, plain.as_slice()) {
            (_, INDEX_METHOD, [i]) => {
                let i = self.int(i)?;
                self.item(e, &v, i)
            }
            (Value::Block(b), "at", [x, y, z @ ..]) => {
                let (x, y) = (self.length(x)?, self.length(y)?);
                let own = self.run.plan_frame(*b)?;
                let p = own.point(V3::new(x, y, 0.0));
                match z.first() {
                    // Measured from the origin along the block's own axes, a tilt included.
                    Some(z) => {
                        let z = self.length(z)?;
                        Ok(Value::Point(self.run.world_frame(*b)?.point(V3::new(x, y, z))))
                    }
                    None => Ok(Value::Point(p.xy().with_z(self.run.base(*b)?))),
                }
            }
            (Value::Path(p), _, _) if crate::lang::expr::funcs::method(name).is_some() || name == "edges" => {
                let p = clean_path(p);
                self.path_method(e, &p, name, &plain, args).map(|p| Value::Path(Arc::new(p)))
            }
            (v, name, []) => {
                let v = v.clone();
                self.member(e, &v, name)
            }
            _ => Err(self.mismatch(e, &format!("a value that has the method `{name}`"))),
        }
    }

    fn label(&mut self, e: &Expr) -> Eval<Sym> {
        match self.eval(e, Some(&Type::Label))? {
            Value::Word(w) => Ok(w),
            _ => Err(self.mismatch(e, "an edge label")),
        }
    }

    /// The edge of a path that a label names (4.3).
    fn edge_named(&self, e: &Expr, p: &Path2, label: &str) -> Eval<usize> {
        let all = edges(p);
        let named: Vec<usize> = all
            .iter()
            .filter(|(_, _, i)| p.labels.get(*i).and_then(|l| l.as_deref()) == Some(label))
            .map(|(_, _, i)| *i)
            .collect();
        if let [one] = named.as_slice() {
            return Ok(*one);
        }
        if named.is_empty() {
            let index = label.strip_prefix('e').and_then(|n| n.parse::<usize>().ok()).filter(|i| *i < all.len());
            if let Some(i) = index {
                let mut d = diag(
                    codes::W_EDGE_INDEX,
                    format!("`{label}` counts edges, and changes when a point is added: name the edge"),
                );
                d.at = Some(Loc { tokens: Some(e.tokens), ..self.loc.clone() });
                self.run.emit(d);
                return Ok(i);
            }
        }
        let known: Vec<String> = p.labels.iter().flatten().map(|l| format!("`{l}`")).collect();
        let has = if known.is_empty() { "its edges have no labels".into() } else { format!("it has {}", known.join(", ")) };
        let message = format!("this path has not one edge `{label}`: {has}");
        Err(self.fail(e, codes::E_ANCHOR, message))
    }

    /// The vertices from one to the next `count` edges on.
    fn sub_path(p: &Path2, first: usize, count: usize) -> Path2 {
        let n = p.pts.len().max(1);
        let at: Vec<usize> = (0..=count).map(|k| (first + k) % n).collect();
        let last = at.len() - 1;
        let pick = |k: usize, i: &usize| (k < last).then(|| p.labels.get(*i).cloned().flatten()).flatten();
        let end = |i: Option<&usize>, own: usize, at: usize| {
            let same = !p.closed && i == Some(&at);
            p.ends.get(own).cloned().flatten().filter(|_| same)
        };
        Path2 {
            pts: at.iter().filter_map(|i| p.pts.get(*i).copied()).collect(),
            closed: false,
            fixed: at.iter().filter_map(|i| p.fixed.get(*i).copied()).collect(),
            labels: at.iter().enumerate().map(|(k, i)| pick(k, i)).collect(),
            holes: Vec::new(),
            ends: [end(at.first(), 0, 0), end(at.last(), 1, n - 1)],
        }
    }

    fn path_method(
        &mut self,
        e: &Expr,
        p: &Path2,
        name: &str,
        plain: &[&Expr],
        args: &[(Option<Sym>, Expr)],
    ) -> Eval<Path2> {
        let moved = |f: &dyn Fn(V2) -> V2| Path2 {
            pts: p.pts.iter().map(|v| f(*v)).collect(),
            holes: p.holes.iter().map(|h| h.iter().map(|v| f(*v)).collect()).collect(),
            ends: [None, None],
            ..p.clone()
        };
        match (name, plain) {
            ("edges", labels) => {
                let mut at = Vec::new();
                for l in labels {
                    let word = self.label(l)?;
                    at.push(self.edge_named(l, p, &word)?);
                }
                let n = p.pts.len().max(1);
                let follows = at.windows(2).all(|w| matches!(w, [a, b] if (a + 1) % n == *b));
                let count = edges(p).len();
                match at.first() {
                    Some(first) if follows && at.len() <= count => Ok(Self::sub_path(p, *first, at.len())),
                    _ => Err(self.fail(e, codes::E_PATH, "these edges do not follow one another".into())),
                }
            }
            ("edge", [l]) => {
                let word = self.label(l)?;
                let i = self.edge_named(l, p, &word)?;
                let mut out = Self::sub_path(p, i, 1);
                let given = |s: &str| args.iter().find(|(n, _)| n.as_deref() == Some(s)).map(|(_, a)| a);
                let (from, to) = (given("from"), given("to"));
                if from.is_none() && to.is_none() {
                    return Ok(out);
                }
                self.unmixed(e, &out)?;
                let (Some(a), Some(b)) = (out.pts.first().copied(), out.pts.last().copied()) else {
                    return Err(self.fail(e, codes::E_PATH, "this path has no points".into()));
                };
                let length = (b - a).length();
                let u = from.map_or(Ok(0.0), |x| self.length(x))?;
                let v = to.map_or(Ok(length), |x| self.length(x))?;
                if u < -RES || v > length + RES || v <= u {
                    let message = format!(
                        "there is no part from {} to {} of an edge {} long",
                        message_metres(u, 3),
                        message_metres(v, 3),
                        message_metres(length, 3)
                    );
                    return Err(self.fail(e, codes::E_RANGE, message));
                }
                let dir = (b - a) / length;
                let [start, end] = out.ends.clone();
                out.ends = [start.filter(|_| u <= RES), end.filter(|_| v >= length - RES)];
                out.pts = vec![a + dir * u.max(0.0), a + dir * v.min(length)];
                Ok(out)
            }
            ("offset" | "inset", [d]) => {
                self.unmixed(e, p)?;
                let d = self.length(d)?;
                // The kernel's offset is to the left of travel, and "the outside" is on the right.
                let left = if name == "offset" { -d } else { d };
                let bare = Path2 { ends: [None, None], ..p.clone() };
                bare.offset(left).map_err(|x| self.fail(e, codes::E_PATH, format!("this path cannot be offset: {x}")))
            }
            ("moved", [v]) => {
                let fixed = self.unmixed(e, p)?;
                let Value::Vec(v, _) = self.value(v, Some(&Type::Vec))? else {
                    return Err(self.mismatch(v, "an offset"));
                };
                let v = if fixed { self.context()?.vector(v) } else { v }.xy();
                Ok(moved(&|p| p + v))
            }
            ("turned", [a]) => {
                let fixed = self.unmixed(e, p)?;
                let (s, c) = sin_cos(self.angle(a)?);
                // About the origin of the frame it is read in.
                let o = if fixed { self.context()?.origin.xy() } else { V2::ZERO };
                Ok(moved(&|p| {
                    let q = p - o;
                    o + V2::new(q.x * c - q.y * s, q.x * s + q.y * c)
                }))
            }
            ("mirrored", [axis]) => {
                if self.unmixed(e, p)? {
                    let message = "a path of points in the world has no frame to be mirrored in".into();
                    return Err(self.fail(e, codes::E_PATH_MIXED, message));
                }
                let Value::Word(axis) = self.eval(axis, Some(&crate::lang::expr::schema::words(&["x", "y"])))? else {
                    return Err(self.mismatch(axis, "`x` or `y`"));
                };
                // `x` reflects across the plane x = 0 (4.2). The outside stays on the right of travel.
                let flip = |v: V2| if &*axis == "x" { V2::new(-v.x, v.y) } else { V2::new(v.x, -v.y) };
                Ok(reversed(&moved(&flip)))
            }
            ("reversed", []) => Ok(reversed(p)),
            ("closed", []) => {
                let mut out = p.clone();
                out.ends = [None, None];
                if let (false, Some(a), Some(b)) = (p.closed, p.pts.first(), p.pts.last()) {
                    if p.pts.len() > 3 && p.fixed.first() == p.fixed.last() && (*a - *b).length() <= T_IN {
                        out.pts.pop();
                        out.fixed.pop();
                        out.labels.pop();
                    }
                }
                out.closed = true;
                if out.pts.len() < 3 {
                    return Err(self.fail(e, codes::E_PATH, "a closed path needs at least 3 points".into()));
                }
                Ok(out)
            }
            ("with_holes", [list]) => {
                if !p.closed {
                    return Err(self.fail(e, codes::E_PATH, "an open path has no inside for a hole".into()));
                }
                let fixed = self.unmixed(e, p)?;
                let Value::List(v) = self.value(list, Some(&Type::List(Box::new(Type::Path))))? else {
                    return Err(self.mismatch(list, "a list of paths"));
                };
                let mut out = p.clone();
                for h in v.iter() {
                    let Value::Path(h) = h else { return Err(self.mismatch(list, "a list of paths")) };
                    let h = clean_path(h);
                    if !h.closed || !h.holes.is_empty() {
                        return Err(self.fail(list, codes::E_PATH, "a hole is a closed path without holes".into()));
                    }
                    if self.unmixed(list, &h)? != fixed {
                        let message = "a hole and its outline stand in one frame".into();
                        return Err(self.fail(list, codes::E_PATH_MIXED, message));
                    }
                    let mut ring = h.pts.clone();
                    if ring_area(&ring) > 0.0 {
                        ring.reverse();
                    }
                    out.holes.push(ring);
                }
                Ok(out)
            }
            _ => Err(self.mismatch(e, &format!("other arguments for `{name}`"))),
        }
    }
}

/// `t` itself; it only gives the borrow in `coerce` a name.
fn t_ref<'t>(_: &[Type], t: &'t Type) -> &'t Type {
    t
}

fn is_comparison(op: BinOp) -> bool {
    matches!(op, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge)
}

fn item_type(t: Option<&Type>) -> Option<&Type> {
    match t {
        Some(Type::List(t)) => Some(t),
        _ => None,
    }
}

/// The items of a list have one type: a bare zero among lengths is a length.
fn alike(mut v: Vec<Value>) -> Vec<Value> {
    let dim = v.iter().filter(|x| !is_zero(x)).find_map(|x| measure(x).map(|(d, _)| d));
    if let Some(d) = dim {
        for x in v.iter_mut() {
            match (d, &*x) {
                (Dim::Int, _) => {}
                (Dim::Number, Value::Int(n)) => *x = Value::Number(*n as f64),
                (d, y) if is_zero(y) => *x = quantity(d, 0.0),
                _ => {}
            }
        }
    }
    v
}

/// "Typed words win" (3.1 rule 3); a word that its place does not want is a constant of the language.
fn word(w: &Sym, want: Option<&Type>) -> Value {
    use crate::lang::expr::resolve::{plain, words_of, Words};
    let inner = want.map(plain);
    let typed = match want.map(words_of) {
        Some(Words::Open) => true,
        Some(Words::Closed(list)) => list.contains(w),
        _ => false,
    };
    match &**w {
        "center" if !typed || inner == Some(&Type::Pos) => Value::Pos(Arc::new(FacePos::Center)),
        "all" if !typed => Value::Selector(Arc::new(Selector::All)),
        w if !typed && MATERIALS.contains(&w) => Value::Material(builtin_material(w)),
        _ => Value::Word(w.clone()),
    }
}

fn listed(found: Found) -> Value {
    match found {
        Found::One(i) => Value::Block(i),
        Found::List(v) => Value::List(v.into_iter().map(listed).collect()),
    }
}

/// `circle` and `regular`: "the first vertex on +x, edges `f0`, `f1`, …".
fn polygon(n: i64, r: f64) -> Vec<Vertex> {
    let vertex = |i: i64| {
        let (s, c) = sin_cos(TAU * i as f64 / n as f64);
        Vertex::at(r * c, r * s).named(&format!("f{i}"))
    };
    (0..n).map(vertex).collect()
}

/// "Outer edges keep their compass labels; the two notch edges are `notch_south`, `notch_west` and so on, by the way they
/// face" (9.3).
fn ell(w: f64, d: f64, nw: f64, nd: f64, corner: &str) -> Vec<Vertex> {
    let v = |x: f64, y: f64, l: &str| Vertex::at(x, y).named(l);
    match corner {
        "nw" => vec![
            v(0.0, 0.0, "south"),
            v(w, 0.0, "east"),
            v(w, d, "north"),
            v(nw, d, "notch_west"),
            v(nw, d - nd, "notch_north"),
            v(0.0, d - nd, "west"),
        ],
        "se" => vec![
            v(0.0, 0.0, "south"),
            v(w - nw, 0.0, "notch_east"),
            v(w - nw, nd, "notch_south"),
            v(w, nd, "east"),
            v(w, d, "north"),
            v(0.0, d, "west"),
        ],
        "sw" => vec![
            v(nw, 0.0, "south"),
            v(w, 0.0, "east"),
            v(w, d, "north"),
            v(0.0, d, "west"),
            v(0.0, nd, "notch_south"),
            v(nw, nd, "notch_west"),
        ],
        _ => vec![
            v(0.0, 0.0, "south"),
            v(w, 0.0, "east"),
            v(w, d - nd, "notch_north"),
            v(w - nw, d - nd, "notch_east"),
            v(w - nw, d, "north"),
            v(0.0, d, "west"),
        ],
    }
}

/// Gives the argument of a call that stands at some tokens another label.
fn rename_label(e: &mut Expr, at: (u32, u32), to: &Sym) -> bool {
    let each = |all: Vec<&mut Expr>| all.into_iter().any(|x| rename_label(x, at, to));
    match &mut e.node {
        Node::Call { args, .. } | Node::Method { args, .. } if args.iter().any(|(l, a)| l.is_some() && a.tokens == at) => {
            for (l, _) in args.iter_mut().filter(|(_, a)| a.tokens == at) {
                *l = Some(to.clone());
            }
            true
        }
        Node::Call { args, .. } => each(args.iter_mut().map(|(_, a)| a).collect()),
        Node::Method { recv, args, .. } => {
            let mut all: Vec<&mut Expr> = vec![recv];
            all.extend(args.iter_mut().map(|(_, a)| a));
            each(all)
        }
        Node::Unary(_, a) => each(vec![a]),
        Node::Binary(_, a, b) | Node::Range(a, b) => each(vec![a, b]),
        Node::If(a, b, c) => each(vec![a, b, c]),
        Node::Tuple(v) | Node::List(v) => each(v.iter_mut().collect()),
        Node::Record(v) => each(v.iter_mut().map(|(_, a)| a).collect()),
        Node::Comp { body, over, filter, .. } => {
            let mut all: Vec<&mut Expr> = vec![body, over];
            all.extend(filter.iter_mut().map(|f| &mut **f));
            each(all)
        }
        Node::Lit(_) | Node::Len(_) | Node::Ref(_) | Node::Invalid(_) => false,
    }
}

/// A path walked the other way, its labels staying with their edges. A closed path keeps its first vertex.
pub(crate) fn reversed(p: &Path2) -> Path2 {
    let p = clean_path(p);
    let mut out = p.clone();
    out.pts.reverse();
    out.fixed.reverse();
    out.labels.reverse();
    if p.closed {
        // Now p[n-1] … p[0]; an edge starts where it ended before.
        out.pts.rotate_right(1);
        out.fixed.rotate_right(1);
    } else if !out.labels.is_empty() {
        out.labels.rotate_left(1);
    }
    out.holes.iter_mut().for_each(|h| h.reverse());
    out.ends.reverse();
    out
}
