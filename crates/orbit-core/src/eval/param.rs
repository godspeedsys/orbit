//! Work package: foundation. The value of a parameter (stage 1): the field of the block, else a `defaults`, else the
//! default of the catalogue (4.8), within the ranges of its schema (2.3); the `let`, `param` and `require` statements; the
//! settings of the `document` block (8.1); and `B.name` as the language reads it (3.1 rule 4).

use std::cell::Cell;
use std::sync::Arc;

use serde::Serialize;

use crate::diag::{codes, Diag, Fix};
use crate::doc::{keys, Op, RecordKind};
use crate::eval::faces::is_index;
use crate::eval::funcs::{builtin_material, is_zero, reversed, Ev};
use crate::eval::nodes::Node;
use crate::eval::query::BodyRef;
use crate::eval::run::{out, Out, Run};
use crate::eval::{AnchorRef, Blocked, Eval, Query};
use crate::expr::{Expr, ExprSrc, KindRef, Node as E, RefPath, RefRoot, UnOp};
use crate::ids::{InstId, Loc, MaterialId, RecordId, Sym};
use crate::kinds::{DefaultSpec, ParamSpec, ViewCx};
use crate::lang::expr::checker::{diag, quoted};
use crate::lang::expr::names::text_of;
use crate::lang::expr::parse::parse_expr;
use crate::lang::expr::resolve::plain;
use crate::lang::expr::text::{children, expr_text};
use crate::num::{Frame, V2, V3};
use crate::types::Type;
use crate::units::{
    format_area, format_elev, format_length, format_slope, message_metres, LengthFormat, SlopeFormat, UnitPolicy,
    UnitSystem,
};
use crate::value::{Path2, Spelling, TextPart, Value};

/// How far beyond a bound a value may lie for the last bit of its arithmetic.
const SLACK: f64 = 1e-9;

/// The word for a parameter that is not set and that no table gives a value.
const AUTO: &str = "auto";

/// What the `document` block settles for all others (8.1).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Settings {
    pub document: Option<InstId>,
    pub imperial_module: bool,
    pub units: UnitPolicy,
    pub rules: Sym,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { document: None, imperial_module: false, units: policy(false, None, None), rules: "irc".into() }
    }
}

const INCH: f64 = 0.0254;

/// The unit policy of a system with its default rounding: "1 mm when `units` is metric; 1/16 in when imperial" (8.1).
fn policy(imperial: bool, round: Option<f64>, metric_m: Option<bool>) -> UnitPolicy {
    let format = |imperial: bool, round: Option<f64>| {
        let mm = round.filter(|_| !imperial).map_or(1.0, |r| (r * 1000.0).round());
        let den = round.filter(|r| imperial && *r > 0.0).map_or(16.0, |r| (INCH / r).round());
        LengthFormat {
            system: if imperial { UnitSystem::Imperial } else { UnitSystem::Metric },
            metric_m: metric_m.unwrap_or(false),
            round_mm: mm,
            inch_den: den.clamp(1.0, 64.0) as u32,
            feet_zero: true,
        }
    };
    UnitPolicy { primary: format(imperial, round), secondary: None, slope: SlopeFormat::Ratio12 }
}

pub(crate) fn auto() -> Value {
    Value::Word(AUTO.into())
}

pub(crate) fn is_auto(v: &Value) -> bool {
    matches!(v, Value::Word(w) if &**w == AUTO)
}

/// The fields that say what a block is are read in its own frame (4.2); points elsewhere, in its context frame.
pub(crate) fn own_frame_field(name: &str) -> bool {
    matches!(name, "outline" | "holes" | "profile" | "shape")
}

/// A value in a message, with the unit policy of the document.
pub(crate) fn printed(v: &Value, units: &UnitPolicy) -> String {
    match v {
        Value::Length(x) => format_length(*x, units),
        Value::Elev(x) => format_elev(*x, units),
        Value::Area(x) => format_area(*x, units),
        Value::Slope(x) => format_slope(*x, units),
        Value::Angle(x) => format!("{}deg", crate::units::round_step(x.to_degrees(), 1e-6)),
        Value::Percent(x) => format!("{}%", crate::units::round_step(x * 100.0, 1e-6)),
        Value::Int(x) => x.to_string(),
        Value::Number(x) => x.to_string(),
        Value::Bool(x) => x.to_string(),
        Value::Word(w) => w.to_string(),
        Value::Scale(x) if *x > 0.0 => format!("1:{}", crate::units::round_step(1.0 / x, 1e-6)),
        Value::Ratio(a, b) => format!("{a}:{b}"),
        Value::Text(t) => text_line(t, units),
        Value::Vec(v, n) => {
            let parts = [v.x, v.y, v.z].into_iter().take(usize::from(*n));
            let parts: Vec<String> = parts.map(|x| format_length(x, units)).collect();
            format!("({})", parts.join(", "))
        }
        Value::Tuple(v) | Value::List(v) => {
            let parts: Vec<String> = v.iter().map(|v| printed(v, units)).collect();
            format!("({})", parts.join(", "))
        }
        _ => "a value".into(),
    }
}

/// A text with its quantities formatted.
pub(crate) fn text_line(t: &[TextPart], units: &UnitPolicy) -> String {
    let piece = |p: &TextPart| match p {
        TextPart::Lit(s) => s.clone(),
        TextPart::Length(x) => format_length(*x, units),
        TextPart::Area(x) => format_area(*x, units),
        TextPart::Elev(x) => format_elev(*x, units),
        TextPart::Slope(x) => format_slope(*x, units),
    };
    t.iter().map(piece).collect()
}

/// The numbers of a value that a range bounds.
fn magnitudes(v: &Value) -> Vec<f64> {
    match v {
        Value::Int(x) => vec![*x as f64],
        Value::Number(x) | Value::Percent(x) | Value::Length(x) | Value::Area(x) | Value::Elev(x) | Value::Angle(x)
        | Value::Slope(x) | Value::Scale(x) => vec![*x],
        Value::Ratio(a, b) if *b != 0.0 => vec![a / b],
        Value::Vec(v, n) => [v.x, v.y, v.z].into_iter().take(usize::from(*n)).collect(),
        Value::Tuple(v) | Value::List(v) => v.iter().flat_map(magnitudes).collect(),
        _ => Vec::new(),
    }
}

/// Whether a value lies outside a range. A tuple does when one of its numbers does; a single bound holds for all of them.
fn outside(v: &Value, (lo, hi): &(Value, Value)) -> bool {
    let (v, lo, hi) = (magnitudes(v), magnitudes(lo), magnitudes(hi));
    let bound = |b: &[f64], i: usize| b.get(i).or(if b.len() == 1 { b.first() } else { None }).copied();
    v.iter().enumerate().any(|(i, x)| {
        bound(&lo, i).is_some_and(|b| *x < b - SLACK) || bound(&hi, i).is_some_and(|b| *x > b + SLACK)
    })
}

/// Two values as a list of choices compares them.
fn chosen(a: &Value, b: &Value) -> bool {
    let (x, y) = (magnitudes(a), magnitudes(b));
    if x.is_empty() || y.is_empty() {
        return a == b;
    }
    x.len() == y.len() && x.iter().zip(&y).all(|(x, y)| (x - y).abs() <= SLACK)
}

/// The limits of a parameter, from its schema or from the statement that declares it.
struct Limits<'a> {
    hard: Option<&'a (Value, Value)>,
    soft: Option<&'a (Value, Value)>,
    choices: Option<&'a [Value]>,
    any: bool,
}

/// A path as another frame sees it: as-written vertices are placed by it, fixed ones stay. "A path that passed through a
/// mirror is also reversed, so its outside is still on the right of travel" (4.2).
pub(crate) fn world_path(p: &Path2, frame: &Frame) -> Path2 {
    let mut q = p.clone();
    q.fixed.resize(p.pts.len(), false);
    let written = q.fixed.iter().any(|f| !f);
    let holes_written = written || p.pts.is_empty();
    for (v, fixed) in q.pts.iter_mut().zip(q.fixed.iter_mut()) {
        if !*fixed {
            *v = frame.point(v.with_z(0.0)).xy();
            *fixed = true;
        }
    }
    if holes_written {
        for v in q.holes.iter_mut().flatten() {
            *v = frame.point(v.with_z(0.0)).xy();
        }
    }
    if written && frame.is_reflection() {
        q = reversed(&q);
    }
    q
}

const NO_CATALOG: &str = "this document does not say which version of the catalogue it was made with";
const NO_MODULE: &str = "this document does not say whether sizes that are left out are metric or imperial";

impl Run<'_> {
    // ---- Expressions of fields ----

    fn evaluate(&self, e: &Expr, at: Arc<Node>, me: Option<InstId>, loc: Loc, want: Option<&Type>) -> Eval<Value> {
        let work = Cell::new(0);
        Ev::new(self, at, me, loc, &work).value(e, want)
    }

    /// `field_value`, where `view` has a meaning when there is one: in a `symbol` section.
    pub fn value_in(
        &self,
        at: InstId,
        me: Option<InstId>,
        r: RecordId,
        key: &str,
        view: Option<&ViewCx>,
    ) -> Eval<Option<Value>> {
        let Some(e) = self.source_of(r, key)? else {
            return Ok(None);
        };
        let loc = Loc { record: r, field: Some(key.into()), tokens: None };
        let work = Cell::new(0);
        Ev::new(self, self.at(at)?, me, loc, &work).drawn_for(view).value(&e, None).map(Some)
    }

    fn source_of(&self, r: RecordId, key: &str) -> Eval<Option<Expr>> {
        Ok((*self.get::<Option<Expr>>(Query::Source(r, key.into()))?).clone())
    }

    /// The value of a field of a statement that is no block, at a place.
    pub fn field_value(&self, at: InstId, me: Option<InstId>, r: RecordId, key: &str) -> Eval<Option<Value>> {
        self.value_in(at, me, r, key, None)
    }

    // ---- Parameters ----

    /// The type and the row of the table for a parameter of an instance; None when its kind has none of that name.
    fn spec(&self, inst: InstId, name: &str) -> Eval<Option<(Type, Option<ParamSpec>)>> {
        let kind = self.kind_of(inst)?;
        let defined = match &kind {
            // What the checker looks at in the document is read with it.
            KindRef::Defined(def) => Some(self.definition(*def)?),
            KindRef::Builtin(_) => None,
        };
        let Some(ty) = self.checker.param(&kind, name) else {
            return Ok(None);
        };
        if defined.as_ref().is_some_and(|k| k.param(name).is_some()) {
            return Ok(Some((ty, None)));
        }
        // "A position, or a position on the face named by `in`, `against` or a `from` face" (4.2).
        let ty = if name == "at" && *plain(&ty) == Type::Point && self.on_face(inst)? { Type::Pos } else { ty };
        let schema = match (&kind, &defined) {
            (KindRef::Builtin(k), _) => self.cat.kinds.get(k).map(|k| k.schema()),
            (_, defined) => defined.as_ref().map(|k| &k.schema),
        };
        let own = schema.and_then(|s| s.params.iter().find(|p| &*p.name == name));
        let class = schema.and_then(|s| self.cat.class_params.get(&s.class));
        let class = class.and_then(|c| c.params.iter().find(|p| &*p.name == name));
        Ok(Some((ty, own.or(class).cloned())))
    }

    /// The type of a parameter, without the words it also admits.
    pub fn type_of(&self, inst: InstId, name: &str) -> Eval<Option<Type>> {
        Ok(self.spec(inst, name)?.map(|(t, _)| plain(&t).clone()))
    }

    /// Whether the author, the generator or a `defaults` block gives the parameter, and not its default.
    pub fn is_given(&self, inst: InstId, name: &str) -> Eval<bool> {
        Ok(self.has_param(inst, name)? && self.given(inst, name)?.is_some())
    }

    pub fn has_param(&self, inst: InstId, name: &str) -> Eval<bool> {
        Ok(self.spec(inst, name)?.is_some())
    }

    /// The expression that gives a parameter its value, and where it stands: the block's own field, a field its generator
    /// gave, or the nearest `defaults` (4.8).
    fn given(&self, inst: InstId, name: &str) -> Eval<Option<(Expr, Loc, Arc<Node>)>> {
        if let Some(p) = self.own_param(inst, name)? {
            // "Its id, spelled": the name is there only until the reference is settled (2.4).
            let key = p.id.spelled();
            if let Some(found) = self.given_as(inst, &key)? {
                return Ok(Some(found));
            }
            return p.name.map_or(Ok(None), |name| self.given_as(inst, &name));
        }
        self.given_as(inst, name)
    }

    fn given_as(&self, inst: InstId, name: &str) -> Eval<Option<(Expr, Loc, Arc<Node>)>> {
        let node = self.at(inst)?;
        let owner = self.record_of(inst).unwrap_or(RecordId::NIL);
        let loc = |record| Loc { record, field: Some(name.into()), tokens: None };
        if let Some(r) = self.own_record(inst) {
            if let Some(e) = self.source_of(r, name)? {
                return Ok(Some((e, loc(r), node)));
            }
        } else if let Some(e) = self.child_field(inst, name)? {
            // What a generator writes is read where the generating block stands.
            let from = node.parent().cloned().unwrap_or_else(|| node.clone());
            return Ok(Some((e, Loc { field: None, ..loc(owner) }, from)));
        }
        let kind = self.kind_of(inst)?;
        let around = node.parent().cloned();
        for place in around.iter().flat_map(|n| n.outward()) {
            let Some(body) = self.body_at(place)? else { continue };
            // "Within one body the later `defaults` for a kind wins, parameter by parameter."
            for r in self.get::<Vec<RecordId>>(Query::Defaults(body, kind.clone()))?.iter().rev() {
                if let Some(e) = self.source_of(*r, name)? {
                    return Ok(Some((e, loc(*r), node)));
                }
            }
            // It stops at the boundary of a definition (4.8).
            if place.is_block() && self.defined_by(place.id)?.is_some() {
                break;
            }
        }
        Ok(None)
    }

    /// The query `Param(inst, name)`: "one parameter value as written or defaulted; `auto` stays `auto`".
    pub fn param_value(&self, inst: InstId, name: &str) -> Eval<Out> {
        if let Some(p) = self.own_param(inst, name)? {
            let key = p.id.spelled();
            if key != name {
                return Ok(out((*self.get::<Value>(Query::Param(inst, key.as_str().into()))?).clone()));
            }
            return self.declared_param(inst, p.id, &key);
        }
        let Some((ty, spec)) = self.spec(inst, name)? else {
            let kind = self.kind_said(inst).unwrap_or_else(|| "this".into());
            return Err(self.internal(format!("the kind `{kind}` has no parameter `{name}`")));
        };
        let (value, loc) = match self.given(inst, name)? {
            Some((e, loc, at)) => (self.evaluate(&e, at, Some(inst), loc.clone(), Some(&ty))?, Some(loc)),
            None => (self.default_value(inst, name, &ty, spec.as_ref())?, None),
        };
        if let (Some(s), false) = (&spec, is_auto(&value)) {
            let limits = Limits {
                hard: s.hard.as_ref(),
                soft: s.soft.as_ref(),
                choices: s.choices.as_deref(),
                any: s.any,
            };
            self.within(&value, name, loc, &limits)?;
        }
        Ok(out(value))
    }

    /// A `param` of a definition at one of its blocks: what the block sets, else its default, which is evaluated in the body.
    fn declared_param(&self, inst: InstId, r: RecordId, key: &str) -> Eval<Out> {
        self.no_mistake(r, Some(keys::TYPE))?;
        let ty = self.checked(r)?.ty.clone();
        let place = self.at(inst)?;
        let (value, loc) = match self.given(inst, key)? {
            Some((e, loc, at)) => (self.evaluate(&e, at, Some(inst), loc.clone(), ty.as_ref())?, loc),
            None => {
                let Some(e) = self.source_of(r, keys::DEFAULT)? else {
                    let (what, name) = (self.kind_said(inst).unwrap_or_else(|| "block".into()), self.label(r));
                    let message = format!("this `{what}` needs `{name}`: it has no default");
                    return Err(self.fail(codes::E_TYPE, message));
                };
                let loc = Loc { record: r, field: Some(keys::DEFAULT.into()), tokens: None };
                (self.evaluate(&e, place.clone(), None, loc.clone(), ty.as_ref())?, loc)
            }
        };
        if !is_auto(&value) {
            self.within_declared(&value, &place, r, ty.as_ref(), loc)?;
        }
        Ok(out(value))
    }

    fn default_value(&self, inst: InstId, name: &str, ty: &Type, spec: Option<&ParamSpec>) -> Eval<Value> {
        match spec.map(|s| &s.default) {
            None | Some(DefaultSpec::Auto) => Ok(auto()),
            Some(DefaultSpec::Value(v)) => Ok(v.clone()),
            Some(DefaultSpec::Module { metric, imperial }) => {
                let settings = self.settings()?;
                Ok(if settings.imperial_module { imperial.clone() } else { metric.clone() })
            }
            Some(DefaultSpec::Expr(text)) => {
                let (e, problems) = parse_expr(text);
                if let Some(d) = problems.first() {
                    return Err(self.internal(format!("the default of `{name}` cannot be read: {}", d.message)));
                }
                let e = built_in_names(&e, Some(ty));
                let record = self.record_of(inst).unwrap_or(RecordId::NIL);
                self.evaluate(&e, self.at(inst)?, Some(inst), Loc { record, field: None, tokens: None }, Some(ty))
            }
            Some(DefaultSpec::Required) => {
                let kind = self.kind_said(inst).unwrap_or_else(|| "block".into());
                Err(self.fail(codes::E_TYPE, format!("this `{kind}` needs `{name}`: it has no default")))
            }
        }
    }

    /// `E-RANGE` for a value outside the hard range, `W-RANGE-UNUSUAL` outside the soft one (3.5); "never clamped".
    fn within(&self, v: &Value, name: &str, loc: Option<Loc>, limits: &Limits) -> Eval<()> {
        let placed = |mut d: Diag| {
            d.at = loc.clone();
            self.emit(d)
        };
        // A query's messages must not depend on the settings, or every range would be read again with them: they are in
        // metres, as the other messages of the engine.
        let u = policy(false, None, Some(true));
        let printed = |v: &Value| match v {
            Value::Length(_) | Value::Elev(_) => format!("{} m", printed(v, &u)),
            _ => printed(v, &u),
        };
        let range = |(lo, hi): &(Value, Value)| format!("from {} to {}", printed(lo), printed(hi));
        if let Some(hard) = limits.hard.filter(|r| outside(v, r)) {
            let message = format!("`{name}` has to be {}, and is {}", range(hard), printed(v));
            return Err(placed(diag(codes::E_RANGE, message)));
        }
        if let Some(choices) = limits.choices {
            if !choices.iter().any(|c| chosen(c, v)) {
                let list: Vec<Sym> = choices.iter().map(|c| printed(c).into()).collect();
                let message = format!("`{name}` is one of {}, and is {} here", quoted(&list), printed(v));
                if !limits.any {
                    return Err(placed(diag(codes::E_RANGE, message)));
                }
                placed(diag(codes::W_RANGE_UNUSUAL, message));
            }
        }
        if let Some(soft) = limits.soft.filter(|r| outside(v, r)) {
            let message = format!("`{name}` is usually {}, and is {}", range(soft), printed(v));
            placed(diag(codes::W_RANGE_UNUSUAL, message));
        }
        Ok(())
    }

    /// The parameter as another block or a kind's method reads it; None while it is `auto` or not set.
    pub fn param(&self, inst: InstId, name: &str) -> Eval<Option<Value>> {
        let v = self.get::<Value>(Query::Param(inst, name.into()))?;
        Ok(Some((*v).clone()).filter(|v| !is_auto(v)))
    }

    /// The same, None also for a parameter that the kind does not have.
    pub fn param_if(&self, inst: InstId, name: &str) -> Eval<Option<Value>> {
        if self.has_param(inst, name)? {
            self.param(inst, name)
        } else {
            Ok(None)
        }
    }

    pub fn length_if(&self, inst: InstId, name: &str) -> Eval<Option<f64>> {
        Ok(match self.param_if(inst, name)? {
            Some(Value::Length(x) | Value::Elev(x) | Value::Angle(x)) => Some(x),
            _ => None,
        })
    }

    /// "It reads the plan components of a size written as a tuple and never the up component" (3.2).
    pub fn param_part(&self, inst: InstId, name: &str, i: usize) -> Eval<Out> {
        if let Some((ty, spec)) = self.spec(inst, name)? {
            if let Some((e, loc, at)) = self.given(inst, name)? {
                if let E::Tuple(parts) = &e.node {
                    let ty = match plain(&ty) {
                        Type::Tuple(t) => t.get(i).cloned(),
                        _ => Some(Type::Length),
                    };
                    let Some(e) = parts.get(i) else { return Ok(out(auto())) };
                    let v = self.evaluate(e, at, Some(inst), loc, ty.as_ref())?;
                    // A part that the parameter may not have is a mistake of the whole, which says so once.
                    if spec.as_ref().and_then(|s| s.hard.as_ref()).is_some_and(|r| outside(&v, r)) {
                        self.param(inst, name)?;
                    }
                    return Ok(out(v));
                }
            }
        }
        let part = match self.param(inst, name)? {
            Some(Value::Vec(v, n)) if i < usize::from(n) => [v.x, v.y, v.z].get(i).map(|x| Value::Length(*x)),
            Some(Value::Tuple(v) | Value::List(v)) => v.get(i).cloned(),
            _ => None,
        };
        Ok(out(part.unwrap_or_else(auto)))
    }

    /// A parameter with its points and paths in the world: what `Cx::param` gives a kind (2.2, 4.2).
    pub fn world_value(&self, inst: InstId, name: &str, v: Value) -> Eval<Value> {
        let needs = match &v {
            Value::Vec(..) => matches!(self.spec(inst, name)?, Some((t, _)) if *plain(&t) == Type::Point),
            Value::Path(p) => p.fixed.len() < p.pts.len() || p.fixed.iter().any(|f| !f),
            Value::List(v) => v.iter().any(|v| matches!(v, Value::Path(_) | Value::Vec(..))),
            _ => false,
        };
        if !needs {
            return Ok(v);
        }
        let frame = if own_frame_field(name) { self.plan_frame(inst)? } else { self.context_frame(inst)? };
        Ok(match v {
            // Two coordinates are a position in plan, whose elevation the block takes from elsewhere.
            Value::Vec(v, 3) => {
                let z = if own_frame_field(name) { self.base(inst)? } else { self.context_z(inst)? };
                Value::Point(frame.point(v) + V3::new(0.0, 0.0, z))
            }
            Value::Vec(v, _) => Value::Point(frame.point(v)),
            Value::Path(p) => Value::Path(Arc::new(world_path(&p, &frame))),
            Value::List(v) => {
                let one = |v: &Value| self.world_value(inst, name, v.clone());
                Value::List(v.iter().map(one).collect::<Eval<Vec<_>>>()?.into())
            }
            v => v,
        })
    }

    // ---- let, param and require ----

    /// The value of a `let` or of a `param` of the file, at the place whose body declares it.
    pub fn declared(&self, at: InstId, r: RecordId) -> Eval<Out> {
        let is_param = self.kind_input(r)? == Some(RecordKind::Param);
        if !is_param {
            return match self.field_value(at, None, r, keys::VALUE)? {
                Some(v) => Ok(out(v)),
                None => Err(self.fail(codes::E_TYPE, "this has no value".into())),
            };
        }
        if self.at(at)?.is_block() && self.defined_by(at)?.is_some() {
            return self.resolved(at, r);
        }
        self.no_mistake(r, Some(keys::TYPE))?;
        let ty = self.checked(r)?.ty.clone();
        let Some(e) = self.source_of(r, keys::DEFAULT)? else {
            return Err(self.fail(codes::E_TYPE, "this parameter has no value: give it a default".into()));
        };
        let loc = Loc { record: r, field: Some(keys::DEFAULT.into()), tokens: None };
        let place = self.at(at)?;
        let v = self.evaluate(&e, place.clone(), None, loc.clone(), ty.as_ref())?;
        if !is_auto(&v) {
            self.within_declared(&v, &place, r, ty.as_ref(), loc)?;
        }
        Ok(out(v))
    }

    /// The limits that a `param` statement states, for a value that was given at `given`.
    fn within_declared(&self, v: &Value, place: &Arc<Node>, r: RecordId, ty: Option<&Type>, given: Loc) -> Eval<()> {
        let checked = self.checked(r)?;
        let loc = |key: &str| Loc { record: r, field: Some(key.into()), tokens: None };
        let bounds = match &checked.bounds {
            Some((a, b)) => Some((
                self.evaluate(a, place.clone(), None, loc(keys::TYPE), ty)?,
                self.evaluate(b, place.clone(), None, loc(keys::TYPE), ty)?,
            )),
            None => None,
        };
        let soft = match self.source_of(r, keys::SOFT)? {
            Some(e) => match self.evaluate(&e, place.clone(), None, loc(keys::SOFT), None)? {
                Value::Tuple(v) | Value::List(v) => match &*v {
                    [a, b] => Some((a.clone(), b.clone())),
                    _ => None,
                },
                Value::Vec(v, 2) => Some((Value::Length(v.x), Value::Length(v.y))),
                _ => None,
            },
            None => None,
        };
        let list = ty.map(|t| Type::List(Box::new(t.clone())));
        let choices = match self.source_of(r, keys::CHOICES)? {
            Some(e) => match self.evaluate(&e, place.clone(), None, loc(keys::CHOICES), list.as_ref())? {
                Value::List(v) => Some(v),
                _ => None,
            },
            None => None,
        };
        let any = matches!(self.field_value(place.id, None, r, keys::ANY)?, Some(Value::Bool(true)));
        let limits = Limits { hard: bounds.as_ref(), soft: soft.as_ref(), choices: choices.as_deref(), any };
        self.within(v, &self.label(r), Some(given), &limits)
    }

    /// "Produces `E-REQUIRE` with the message and the values of the names in the expression" (3.5).
    pub fn require(&self, at: InstId, r: RecordId) -> Eval<Out> {
        let Some(e) = self.source_of(r, keys::COND)? else {
            return Err(self.fail(codes::E_TYPE, "a `require` needs a condition".into()));
        };
        let place = self.at(at)?;
        let loc = Loc { record: r, field: Some(keys::COND.into()), tokens: None };
        let held = match self.evaluate(&e, place.clone(), None, loc.clone(), Some(&Type::Bool))? {
            Value::Bool(b) => b,
            _ => return Err(self.internal("a condition is neither true nor false".into())),
        };
        if held {
            return Ok(out(true));
        }
        let units = self.settings()?.units;
        let said = match self.field_value(at, None, r, keys::MESSAGE)? {
            Some(Value::Text(t)) => text_line(&t, &units),
            _ => "a requirement is not met".into(),
        };
        let mut names: Vec<&Expr> = Vec::new();
        named(&e, &mut names);
        let mut d = diag(codes::E_REQUIRE, said);
        let mut seen = Vec::new();
        for n in names {
            let text = self.readable(n);
            // A name whose value cannot be shown alone, such as the variable inside a comprehension, is left out.
            let Some(v) = self.quiet(|| self.evaluate(n, place.clone(), None, loc.clone(), None)) else { continue };
            let value = printed(&v, &units);
            if value != "a value" && !seen.contains(&text) {
                d.notes.push((Some(Loc { tokens: Some(n.tokens), ..loc.clone() }), format!("`{text}` is {value}")));
                seen.push(text);
            }
        }
        d.at = Some(loc);
        self.emit(d);
        Ok(out(false))
    }

    /// The source of an expression with names in place of ids.
    fn readable(&self, e: &Expr) -> String {
        let mut text = expr_text(e);
        let mut ids = Vec::new();
        ids_in(e, &mut ids);
        for id in ids {
            text = text.replace(&id.spelled(), &self.label(id));
        }
        text
    }

    // ---- The document block ----

    pub fn settings(&self) -> Eval<Settings> {
        Ok((*self.get::<Settings>(Query::Settings)?).clone())
    }

    /// "One per file; a second is `W-DOCUMENT-DUP` and is ignored" (8.1).
    pub fn read_settings(&self) -> Eval<Out> {
        let is_document = |k: &RecordKind| matches!(k, RecordKind::Block(KindRef::Builtin(k)) if &**k == "document");
        let mut found: Vec<RecordId> = Vec::new();
        for r in self.get::<Vec<RecordId>>(Query::Children(BodyRef::File))?.iter() {
            if self.kind_input(*r)?.as_ref().is_some_and(is_document) {
                found.push(*r);
            }
        }
        if !self.cat.kinds.contains_key("document") {
            return Ok(out(Settings::default()));
        }
        let Some(first) = found.first().copied() else {
            self.unpinned()?;
            return Ok(out(Settings::default()));
        };
        for r in found.iter().skip(1) {
            let mut d = diag(codes::W_DOCUMENT_DUP, "there is a `document` already, and this one is ignored".into());
            d.at = Some(Loc { record: *r, field: None, tokens: None });
            d.notes.push((Some(Loc { record: first, field: None, tokens: None }), "this one counts".into()));
            d.fixes.push(Fix { title: "remove it".into(), ops: vec![Op::Delete { id: *r }] });
            self.emit(d);
        }
        let inst = self.step_to(self.root, first)?;
        let pin = |code, key: &str, value: String, message: &str| {
            let mut d = diag(code, message.into());
            d.at = Some(Loc { record: first, field: None, tokens: None });
            let op = Op::SetField { id: first, field: key.into(), value: Some(ExprSrc(value.as_str().into())) };
            d.fixes.push(Fix { title: format!("write `{key}: {value}`"), ops: vec![op] });
            self.emit(d);
        };
        if self.field(first, "catalog")?.is_none() {
            pin(codes::W_CATALOG_UNPINNED, "catalog", self.cat.version.to_string(), NO_CATALOG);
        }
        if self.field(first, "module")?.is_none() {
            pin(codes::W_MODULE_UNPINNED, "module", self.fitting_module()?.into(), NO_MODULE);
        }
        let word = |name: &str| -> Eval<Option<Sym>> {
            // A mistake in how numbers are printed stops no geometry; one in `module` does.
            let found = self.param_if(inst, name);
            Ok(match if name == "module" { found? } else { found.unwrap_or(None) } {
                Some(Value::Word(w)) => Some(w),
                _ => None,
            })
        };
        let yes = |name: &str| -> Eval<Option<bool>> {
            Ok(match self.param_if(inst, name).unwrap_or(None) {
                Some(Value::Bool(b)) => Some(b),
                _ => None,
            })
        };
        let is = |w: Option<Sym>, x: &str| w.as_deref() == Some(x);
        let imperial = is(word("units")?, "imperial");
        let in_metres = is(word("length_unit")?, "m");
        let mut units = policy(imperial, self.length_if(inst, "round").unwrap_or(None), Some(in_metres));
        if yes("dual")? == Some(true) {
            let other = policy(!imperial, self.length_if(inst, "round_secondary").unwrap_or(None), Some(in_metres));
            units.secondary = Some(other.primary);
        }
        let zero = yes("feet_zero")?.unwrap_or(true);
        units.primary.feet_zero = zero;
        if let Some(s) = units.secondary.as_mut() {
            s.feet_zero = zero;
        }
        units.slope = match word("slope")?.as_deref() {
            Some("degrees") => SlopeFormat::Degrees,
            Some("percent") => SlopeFormat::Percent,
            _ => SlopeFormat::Ratio12,
        };
        Ok(out(Settings {
            document: Some(inst),
            imperial_module: is(word("module")?, "imperial"),
            units,
            rules: word("rules")?.unwrap_or_else(|| "irc".into()),
        }))
    }

    /// "`module: metric`, or `module: imperial` when every length literal in the file is in feet and inches" (4.8).
    fn fitting_module(&self) -> Eval<&'static str> {
        Ok(if *self.get::<bool>(Query::Imperial)? { "imperial" } else { "metric" })
    }

    /// A file without a `document` block has neither `catalog` nor `module`. The fix writes the block, with both: the two
    /// warnings make the same record, so that taking both fixes makes it once. A file with nothing in it takes nothing from a
    /// catalogue.
    fn unpinned(&self) -> Eval<()> {
        let all = self.get::<Vec<RecordId>>(Query::Children(BodyRef::File))?;
        let Some(first) = all.first().copied() else { return Ok(()) };
        let (catalog, module) = (self.cat.version.to_string(), self.fitting_module()?);
        let id = self.new_id(&[b"document"])?;
        for (code, message) in [(codes::W_CATALOG_UNPINNED, NO_CATALOG), (codes::W_MODULE_UNPINNED, NO_MODULE)] {
            let mut d = diag(code, message.into());
            d.at = Some(Loc { record: first, field: None, tokens: None });
            let value = |v: &str| ExprSrc(v.into());
            d.fixes.push(Fix {
                title: format!("write `document {{ catalog: {catalog}, module: {module} }}`"),
                ops: vec![Op::Insert {
                    id,
                    parent: None,
                    after: None,
                    kind: RecordKind::Block(KindRef::Builtin("document".into())),
                    name: None,
                    fields: [("catalog".into(), value(&catalog)), ("module".into(), value(module))].into(),
                    note: None,
                }],
            });
            self.emit(d);
        }
        Ok(())
    }

    /// Whether "every length literal in the file is in feet and inches" (4.8): there is one, and none is metric.
    pub fn all_imperial(&self) -> bool {
        fn lengths(e: &Expr, imperial: &mut bool, metric: &mut bool) {
            if let E::Len(l) = &e.node {
                match l.spelling {
                    Spelling::M | Spelling::Cm | Spelling::Mm => *metric = true,
                    _ => *imperial = true,
                }
            }
            children(e).into_iter().for_each(|c| lengths(c, imperial, metric));
        }
        let (mut imperial, mut metric) = (false, false);
        for id in crate::lang::check::live(self.doc) {
            let Some(r) = self.doc.records.get(&id) else { continue };
            for key in r.fields.keys() {
                if let Some(text) = text_of(r, key) {
                    lengths(&parse_expr(text).0, &mut imperial, &mut metric);
                }
            }
        }
        imperial && !metric
    }

    // ---- `B.name` (3.1 rule 4) ----

    /// `B.name` "exactly as the language reads it": the resolved value, then an anchor, then a named child.
    pub fn member_value(
        &self,
        b: InstId,
        name: &str,
        fail: &dyn Fn(&'static str, String) -> Blocked,
    ) -> Eval<Value> {
        if let Some(p) = self.own_param(b, name)? {
            return self.seen_outside(b, p.id);
        }
        if let Some(v) = self.block_value(b, name)? {
            return self.world_value(b, name, v);
        }
        if self.anchor_names(b)?.iter().any(|n| &**n == name) {
            // An edge without a label is listed by its number, and still it is better named.
            if is_index(name) {
                self.implied_anchor(b, name, fail)?;
            }
            return Ok(Value::Anchor(AnchorRef { owner: b, name: name.into() }));
        }
        if self.implied_anchor(b, name, fail)? {
            return Ok(Value::Anchor(AnchorRef { owner: b, name: name.into() }));
        }
        for child in self.children_of(b)?.iter() {
            let node = self.at(*child)?;
            if matches!(node.step(), Some(crate::doc::PathStep::Child(k)) if &**k == name) {
                return Ok(Value::Block(*child));
            }
        }
        let known: Vec<Sym> = self.anchor_names(b)?.to_vec();
        let has = if known.is_empty() { String::new() } else { format!("; its anchors are {}", quoted(&known)) };
        Err(fail(codes::E_ANCHOR, format!("`{}` has no `{name}`{has}", self.path_of(b))))
    }

    /// The value as it was written, before its frame is applied: for what is measured of a path in itself.
    pub fn raw_value(&self, b: InstId, name: &str) -> Eval<Value> {
        match self.block_value(b, name)? {
            Some(v) => Ok(v),
            None => self.member_value(b, name, &|code, message| self.fail(code, message)),
        }
    }

    fn block_value(&self, b: InstId, name: &str) -> Eval<Option<Value>> {
        if let Some(p) = self.own_param(b, name)? {
            return Ok(Some((*self.get::<Value>(Query::Let(b, p.id))?).clone()));
        }
        let kind = self.behaviour(b)?;
        let schema = kind.schema();
        if let Some(o) = schema.outputs.iter().find(|o| &*o.name == name) {
            let all = self.get::<Vec<(Sym, Value)>>(Query::Output(b, o.group.0, o.stage))?;
            return match all.iter().find(|(n, _)| &**n == name) {
                Some((_, v)) => Ok(Some(v.clone())),
                None => Err(self.internal(format!("the kind `{}` did not compute its `{name}`", schema.name))),
            };
        }
        let group = self.is_composed(b)?;
        let extent = schema.flags.physical || group;
        // The size of a hosted block is that of its hole, whatever its blocks take up of it (8.6).
        let hosted = self.defined_kind(b)?.is_some_and(|k| k.hosted);
        match name {
            "base" if extent => return Ok(Some(Value::Elev(self.base(b)?))),
            "top" if extent => return Ok(Some(Value::Elev(self.top(b)?))),
            "height" if extent => return Ok(Some(Value::Length(self.own_height(b)?))),
            "mirrored" if extent => return Ok(Some(Value::Bool(self.plan_frame(b)?.is_reflection()))),
            "bounds" if extent => {
                let r = self.extent(b)?;
                let corners = [r.min, V2::new(r.max.x, r.min.y), r.max, V2::new(r.min.x, r.max.y)];
                let labels = ["south", "east", "north", "west"].map(|l| Some(Sym::from(l)));
                let path = Path2 {
                    pts: corners.to_vec(),
                    closed: true,
                    fixed: vec![false; 4],
                    labels: labels.to_vec(),
                    ..Path2::default()
                };
                let own = world_path(&path, &self.plan_frame(b)?);
                return Ok(Some(Value::Path(Arc::new(own))));
            }
            "rough_width" if hosted => return Ok(Some(Value::Length(self.guest(b)?.0))),
            "rough_height" if hosted => return Ok(Some(Value::Length(self.top(b)? - self.base(b)?))),
            "sill" if hosted => return Ok(Some(Value::Elev(self.base(b)?))),
            "head" if hosted => return Ok(Some(Value::Elev(self.top(b)?))),
            "width" | "depth" if group && !(hosted && self.has_param(b, name)?) => {
                let size = self.extent(b)?.size();
                return Ok(Some(Value::Length(if name == "width" { size.x } else { size.y })));
            }
            _ => {}
        }
        if !self.has_param(b, name)? {
            return Ok(None);
        }
        // "The resolved value of a `Height` parameter, as read by other blocks, is always the `Elev`" (2.2).
        match self.param(b, name)? {
            Some(Value::Length(h)) if matches!(self.spec(b, name)?, Some((t, _)) if *plain(&t) == Type::Height) => {
                let datum = if self.is_kind(b, "level")? { 0.0 } else { self.base(b)? };
                Ok(Some(Value::Elev(datum + h)))
            }
            Some(v) => Ok(Some(v)),
            None => {
                let what = self.path_of(b);
                Err(self.fail(codes::E_REF_ABSENT, format!("`{what}` does not set `{name}`, and it has no value")))
            }
        }
    }

    /// A level's elevation: "its height above the project datum" (4.1).
    pub fn level_elev(&self, level: InstId) -> Eval<f64> {
        match self.param(level, "at")? {
            Some(Value::Elev(z) | Value::Length(z)) => Ok(z),
            _ => Err(self.internal("a level has no elevation".into())),
        }
    }

    /// The name of a block as a value, `text(b)`: read as an input. A block without a name is called by its kind.
    pub fn text_name(&self, b: InstId) -> Eval<String> {
        if let Some(r) = self.own_record(b) {
            if let Some(n) = &*self.get::<Option<Sym>>(Query::Name(r))? {
                return Ok(n.to_string());
            }
        }
        Ok(match self.kind_of(b)? {
            KindRef::Builtin(k) => k.to_string(),
            KindRef::Defined(d) => {
                let name = (*self.get::<Option<Sym>>(Query::Name(d))?).clone();
                name.map_or_else(String::new, |n| n.to_string())
            }
        })
    }

    // ---- Materials (4.8) ----

    /// The material of a role: what a definition round the block is given for it (9.4), then `materials` by role, then `material` for a primary role, then the table of 8.1.
    pub fn material(&self, inst: InstId, role: &str) -> Eval<MaterialId> {
        let own = self.own_material(inst, role)?;
        if self.schema(inst)?.roles.iter().any(|r| r.primary && &*r.name == role) {
            if let Some(m) = self.imposed(inst, own)? {
                return Ok(m);
            }
        }
        Ok(own)
    }

    fn own_material(&self, inst: InstId, role: &str) -> Eval<MaterialId> {
        if let Some(Value::Record(by_role)) = self.param_if(inst, "materials")? {
            if let Some(Value::Material(m)) = by_role.get(role) {
                return Ok(*m);
            }
        }
        let schema = self.schema(inst)?;
        let primary = schema.roles.iter().any(|r| r.primary && &*r.name == role);
        if primary {
            if let Some(Value::Material(m)) = self.param_if(inst, "material")? {
                return Ok(m);
            }
        }
        Ok(builtin_material(crate::kinds::base::default_material(&schema.name, role)))
    }
}

/// The names in an expression, as whole references, in the order they stand.
fn named<'e>(e: &'e Expr, found: &mut Vec<&'e Expr>) {
    if matches!(e.node, E::Ref(_)) {
        found.push(e);
        return;
    }
    if !matches!(e.node, E::Comp { .. }) {
        children(e).into_iter().for_each(|c| named(c, found));
    }
}

fn ids_in(e: &Expr, found: &mut Vec<RecordId>) {
    if let E::Ref(RefPath { root: RefRoot::Record(id), .. }) = &e.node {
        found.push(*id);
    }
    children(e).into_iter().for_each(|c| ids_in(c, found));
}

/// The default of a schema is evaluated hygienically: built-ins, `self`, `host`, `parent` only (2.3): a bare name in it is
/// a word, never something of the document.
fn built_in_names(e: &Expr, want: Option<&Type>) -> Expr {
    let node = match &e.node {
        E::Ref(RefPath { root: RefRoot::Missing(w), steps }) if steps.is_empty() => E::Lit(Value::Word(w.clone())),
        E::Unary(op, a) => E::Unary(*op, Box::new(built_in_names(a, None))),
        E::Binary(op, a, b) => {
            E::Binary(*op, Box::new(built_in_names(a, None)), Box::new(built_in_names(b, None)))
        }
        E::If(c, a, b) => E::If(
            Box::new(built_in_names(c, None)),
            Box::new(built_in_names(a, want)),
            Box::new(built_in_names(b, want)),
        ),
        E::Tuple(v) => E::Tuple(v.iter().map(|x| built_in_names(x, None)).collect()),
        E::List(v) => E::List(v.iter().map(|x| built_in_names(x, None)).collect()),
        E::Call { callee, args } => E::Call {
            callee: callee.clone(),
            args: args.iter().map(|(l, a)| (l.clone(), built_in_names(a, None))).collect(),
        },
        E::Method { recv, name, args } => E::Method {
            recv: Box::new(built_in_names(recv, None)),
            name: name.clone(),
            args: args.iter().map(|(l, a)| (l.clone(), built_in_names(a, None))).collect(),
        },
        node => node.clone(),
    };
    Expr { node, tokens: e.tokens }
}

/// `at (2m, 3m, 1m)` as it is written: the third coordinate says nothing (4.2).
pub(crate) fn written_z(e: &Expr) -> bool {
    match &e.node {
        E::Tuple(v) => match v.get(2).map(|z| &z.node) {
            Some(E::Lit(v)) => !is_zero(v),
            Some(E::Unary(UnOp::Neg, _) | E::Len(_)) | Some(_) => true,
            None => false,
        },
        _ => false,
    }
}

/// A length for the engine's own messages.
pub(crate) fn metres(x: f64) -> String {
    message_metres(x, 3)
}
