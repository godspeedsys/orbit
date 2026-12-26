//! Work package: foundation. The state that resolution and type checking share, and what a reference means step by step
//! (2.4, 3.1).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

use crate::diag::{codes, Diag, Fix, Severity};
use crate::doc::{keys, Document, Op, Record, RecordKind};
use crate::expr::{Expr, ExprSrc, KindRef, RefPath, RefRoot, Step};
use crate::ids::{Loc, RecordId, Sym};
use crate::kinds::{AnchorClass, Catalog};
use crate::lang::expr::funcs;
use crate::lang::expr::names::{arguments, constant, is_function, nearest, text_of, Names};
use crate::lang::expr::parse::{error, relation, RESERVED};
use crate::lang::expr::schema::{resolved, Expected};
use crate::lang::expr::text::{pieces, spell_id, splice};
use crate::types::Type;

/// How deep one question may lead to others, through `let`s, parameters and paths, and how deep it may go into their
/// expressions. What lies deeper is taken as unknown, so that no document can exhaust the stack.
const MAX_QUERIES: usize = 48;
const MAX_DEPTH: u32 = 480;
/// The largest type that is kept, in parts. Each of `let b = (a, a)`, `let c = (b, b)`, … is twice the one before.
const MAX_TYPE: usize = 1000;
/// With how many different types of arguments one function is looked at.
const MAX_CALLS: usize = 64;

/// The type of a call, and the first mistake that these arguments make in the function.
pub(crate) type Called = (Option<Type>, Option<Diag>);

/// The static checks of 3.1 over one document and catalogue. One checker can answer for every record: what it finds out
/// about names and types it keeps.
pub struct Checker<'d> {
    pub(crate) names: Names<'d>,
    pub(crate) cat: &'d Catalog,
    /// Text as an author writes it: a declared name comes before a built-in one. In stored text it is the other way
    /// round, because there a name that stands for a record is an id (2.4).
    pub(crate) fresh: bool,
    types: RefCell<BTreeMap<RecordId, Option<Type>>>,
    /// What each `let` function gives for the types it was called with.
    calls: RefCell<BTreeMap<RecordId, Vec<(Vec<Option<Type>>, Called)>>>,
    busy: RefCell<BTreeSet<(RecordId, Sym)>>,
    depth: Cell<u32>,
}

/// The expression being checked: where it stands, the names bound inside it, and what was found.
pub(crate) struct Cx {
    pub at: Loc,
    /// Where bare names are looked up.
    pub scope: Option<RecordId>,
    pub locals: Vec<(Sym, Option<Type>)>,
    pub diags: Vec<Diag>,
    /// The types are being checked. Otherwise names are being resolved, and mistakes in members are left for later.
    pub typing: bool,
    /// How many operands are being looked at only to learn their type.
    pub peeking: u32,
    /// Inside a record whose keys are not declared, where a word may be anything.
    pub open: bool,
}

/// What a reference means so far.
#[derive(Clone, Debug, Default)]
pub(crate) struct At {
    /// None: not known, or reported already.
    pub ty: Option<Type>,
    /// The block or group it is.
    pub block: Option<RecordId>,
    /// The block stands in this many loops, of which this many must be indexed from here (3.1 rule 1).
    pub loops: usize,
    pub need: usize,
    pub given: usize,
    /// `host` and `parent`: the record whose own `host` and `parent` they lead to.
    pub outer: Option<RecordId>,
    /// `host`: the members of the face come first.
    pub face: bool,
    /// Members of it cannot be known, and none is a mistake.
    pub open: bool,
}

impl At {
    pub fn of(ty: Type) -> At {
        At {
            ty: Some(ty),
            ..At::default()
        }
    }

    /// The type of the whole reference: a block from outside its loops is a list of its instances.
    pub fn whole(&self) -> Option<Type> {
        let lists = self.need.saturating_sub(self.given);
        (0..lists).fold(self.ty.clone(), |t, _| t.map(|t| Type::List(Box::new(t))))
    }
}

pub(crate) fn diag(code: &'static str, message: String) -> Diag {
    let severity = match code.as_bytes().first() {
        Some(b'W') => Severity::Warning,
        Some(b'N') => Severity::Note,
        _ => Severity::Error,
    };
    Diag {
        severity,
        ..error(code, message)
    }
}

/// The type has no more than `MAX_TYPE` parts.
fn small(t: &Type) -> bool {
    let mut rest = vec![t];
    let mut parts = 0;
    while let Some(t) = rest.pop() {
        parts += 1;
        if parts > MAX_TYPE {
            return false;
        }
        match t {
            Type::List(t) | Type::Or(t, _) => rest.push(t),
            Type::Tuple(v) => rest.extend(v),
            Type::Record(v) => rest.extend(v.iter().map(|(_, t)| t)),
            _ => {}
        }
    }
    true
}

pub(crate) fn quoted(names: &[Sym]) -> String {
    let names: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
    names.join(", ")
}

impl Cx {
    fn new(record: RecordId, key: &str, scope: Option<RecordId>) -> Cx {
        Cx {
            at: Loc {
                record,
                field: Some(key.into()),
                tokens: None,
            },
            scope,
            locals: Vec::new(),
            diags: Vec::new(),
            typing: false,
            peeking: 0,
            open: false,
        }
    }

    pub fn key(&self) -> &str {
        self.at.field.as_deref().unwrap_or("")
    }

    pub fn loc(&self, tokens: (u32, u32)) -> Loc {
        // A tree that was built and not read has no tokens.
        let tokens = Some(tokens).filter(|(a, b)| a < b);
        Loc {
            tokens,
            ..self.at.clone()
        }
    }

    pub fn report(
        &mut self,
        code: &'static str,
        e: &Expr,
        message: String,
        fixes: impl IntoIterator<Item = Fix>,
    ) {
        let mut d = diag(code, message);
        d.at = Some(self.loc(e.tokens));
        d.fixes = fixes.into_iter().collect();
        self.diags.push(d);
    }
}

pub(crate) fn set_field(id: RecordId, field: &str, value: Option<String>) -> Op {
    Op::SetField {
        id,
        field: field.into(),
        value: value.map(|v| ExprSrc(v.into())),
    }
}

impl<'d> Checker<'d> {
    /// A checker for stored text, as the engine reads it.
    pub fn new(doc: &'d Document, cat: &'d Catalog) -> Checker<'d> {
        Checker {
            names: Names::new(doc),
            cat,
            fresh: false,
            types: RefCell::default(),
            calls: RefCell::default(),
            busy: RefCell::default(),
            depth: Cell::new(0),
        }
    }

    /// A checker for text as an author writes it, whose names have not been resolved yet.
    pub(crate) fn fresh(doc: &'d Document, cat: &'d Catalog) -> Checker<'d> {
        Checker {
            fresh: true,
            ..Checker::new(doc, cat)
        }
    }

    /// The place of a field. The value of a function sees its arguments.
    pub(crate) fn cx(&self, record: RecordId, key: &str, typing: bool) -> Cx {
        let mut cx = Cx::new(record, key, self.names.scope_of(record));
        cx.typing = typing;
        let function = self.names.get(record).filter(|r| is_function(r));
        if let Some(r) = function.filter(|_| key == keys::VALUE) {
            cx.locals = arguments(r).into_iter().map(|a| (a, None)).collect();
        }
        cx
    }

    // ---- Limits ----

    /// Answers a question about a record once, and leaves one that depends on itself, or lies too deep, unanswered. The
    /// engine reports the cycle (3.5).
    pub(crate) fn guarded<T>(
        &self,
        id: RecordId,
        what: &str,
        f: impl FnOnce() -> Option<T>,
    ) -> Option<T> {
        let key = (id, Sym::from(what));
        {
            let mut busy = self.busy.borrow_mut();
            if busy.len() >= MAX_QUERIES || !busy.insert(key.clone()) {
                return None;
            }
        }
        let out = f();
        self.busy.borrow_mut().remove(&key);
        out
    }

    pub(crate) fn memo(
        &self,
        id: RecordId,
        f: impl FnOnce(&Checker<'d>) -> Option<Type>,
    ) -> Option<Type> {
        if let Some(t) = self.types.borrow().get(&id) {
            return t.clone();
        }
        let ty = self.guarded(id, "type", || f(self)).filter(small);
        self.types.borrow_mut().insert(id, ty.clone());
        ty
    }

    /// The call of a function with arguments of these types, looked at once.
    pub(crate) fn called(
        &self,
        id: RecordId,
        types: Vec<Option<Type>>,
        f: impl FnOnce(&[Option<Type>]) -> Called,
    ) -> Option<Called> {
        if let Some(known) = self.calls.borrow().get(&id) {
            if let Some((_, out)) = known.iter().find(|(t, _)| *t == types) {
                return Some(out.clone());
            }
            if known.len() >= MAX_CALLS {
                return None;
            }
        }
        // A function calls no function that calls it (3.3), so this ends; `guarded` holds it when one does.
        let (ty, bad) = self.guarded(id, "call", || Some(f(&types)))?;
        let out = (ty.filter(small), bad);
        let mut calls = self.calls.borrow_mut();
        calls.entry(id).or_default().push((types, out.clone()));
        Some(out)
    }

    /// Goes one level deeper into an expression.
    pub(crate) fn deeper<T>(&self, f: impl FnOnce() -> T) -> Option<T> {
        let depth = self.depth.get();
        if depth >= MAX_DEPTH {
            return None;
        }
        self.depth.set(depth + 1);
        let out = f();
        self.depth.set(depth);
        Some(out)
    }

    // ---- Fields ----

    /// The type that names in a field are read with.
    pub(crate) fn want(&self, record: RecordId, key: &str) -> Option<Type> {
        match self.expected(self.names.get(record)?, key) {
            Expected::Is(t) => Some(t),
            _ => None,
        }
    }

    pub(crate) fn resolved_quietly(&self, e: &Expr, record: RecordId, key: &str) -> Expr {
        let resolved = self.guarded(record, key, || {
            let mut cx = self.cx(record, key, false);
            Some(self.res(&mut cx, e, self.want(record, key).as_ref()))
        });
        resolved.unwrap_or_else(|| e.clone())
    }

    /// The type of the value of a stored field, by itself.
    pub(crate) fn field_type(&self, record: RecordId, key: &str) -> Option<Type> {
        let e = self.field_expr(record, key)?;
        self.guarded(record, &format!("{key} type"), || {
            let mut cx = self.cx(record, key, true);
            self.infer(&mut cx, &e)
        })
    }

    /// The type of a `let` that is a value.
    pub(crate) fn let_type(&self, id: RecordId) -> Option<Type> {
        self.memo(id, |c| c.field_type(id, keys::VALUE))
    }

    // ---- References ----

    /// What a record is where it is named from the place of `cx`.
    pub(crate) fn record_at(&self, cx: &Cx, id: RecordId) -> At {
        let Some(r) = self.names.get(id) else {
            return At {
                open: true,
                ..At::default()
            };
        };
        match &r.kind {
            RecordKind::Block(_) | RecordKind::Group => {
                let loops = self.names.loops(id);
                // The loops further out that the referrer stands in too take its own iteration.
                let round: BTreeSet<RecordId> = self
                    .names
                    .outward(cx.scope)
                    .filter(|r| r.kind == RecordKind::For)
                    .map(|r| r.id)
                    .collect();
                let shared = loops.iter().rev().take_while(|l| round.contains(l)).count();
                let ty = match self.kind_of(r) {
                    Some(KindRef::Builtin(k)) if &*k == "level" => Type::Level,
                    Some(KindRef::Builtin(k)) if &*k == "material" => Type::Material,
                    kind => Type::Block(kind),
                };
                At {
                    ty: Some(ty),
                    block: Some(id),
                    loops: loops.len(),
                    need: loops.len() - shared,
                    ..At::default()
                }
            }
            RecordKind::Let if !is_function(r) => At {
                ty: self.let_type(id),
                ..At::default()
            },
            RecordKind::Param => At {
                ty: self.param_type(id).as_ref().map(resolved),
                ..At::default()
            },
            RecordKind::For => At {
                ty: self.element(r),
                ..At::default()
            },
            RecordKind::Section(word) => match &**word {
                "anchor" => At::of(Type::Anchor(AnchorClass::Point)),
                _ => At::default(),
            },
            _ => At::default(),
        }
    }

    /// The type of a loop variable.
    fn element(&self, r: &Record) -> Option<Type> {
        self.memo(r.id, |c| match c.field_type(r.id, keys::IN)? {
            Type::Range => Some(Type::Int),
            Type::List(t) => Some(*t),
            _ => None,
        })
    }

    /// Reads a reference: names become ids, and each step is looked up in what the steps before it mean.
    pub(crate) fn path(&self, cx: &mut Cx, e: &Expr, path: &RefPath) -> (RefPath, At) {
        let mut root = path.root.clone();
        let mut at = match &path.root {
            RefRoot::Record(id) => {
                let at = self.record_at(cx, *id);
                if cx.typing && self.in_loops_afar(cx, *id) {
                    self.too_few(cx, e, &at);
                    let unknown = At {
                        open: true,
                        ..At::default()
                    };
                    return (path.clone(), unknown);
                }
                at
            }
            RefRoot::Local(name) => self.local(cx, name),
            RefRoot::SelfBlock => self.own(cx, e),
            RefRoot::Host => self.host(cx, Some(cx.at.record), e),
            RefRoot::Parent => self.parent(cx, Some(cx.at.record), e),
            RefRoot::View => self.view(cx, e),
            RefRoot::Missing(name) => {
                let found = self.meaning(cx, name);
                match found {
                    Some(RefRoot::Record(id)) => {
                        root = RefRoot::Record(id);
                        self.late(cx, e, name, id);
                        self.record_at(cx, id)
                    }
                    Some(local) => {
                        root = local;
                        self.local(cx, name)
                    }
                    None => {
                        if !cx.typing {
                            self.unknown(cx, e, name, None);
                        }
                        At {
                            open: true,
                            ..At::default()
                        }
                    }
                }
            }
        };
        let view = path.root == RefRoot::View;
        let mut steps = Vec::with_capacity(path.steps.len());
        for step in &path.steps {
            let (step, next) = match step {
                Step::Index(i) => {
                    let i = self.index(cx, i);
                    (Step::Index(Box::new(i)), self.indexed(cx, e, at))
                }
                Step::Child(id) => {
                    if cx.typing && at.given < at.need {
                        self.too_few(cx, e, &at);
                    }
                    (step.clone(), self.record_at(cx, *id))
                }
                Step::Member(name) => {
                    let (next, child) = if view {
                        (self.view_at(cx, e, name), None)
                    } else {
                        self.member(cx, e, at, name)
                    };
                    let step = child.map_or_else(|| step.clone(), Step::Child);
                    (step, next)
                }
            };
            at = next;
            steps.push(step);
        }
        (RefPath { root, steps }, at)
    }

    fn local(&self, cx: &Cx, name: &str) -> At {
        let ty = cx.locals.iter().rev().find(|(n, _)| &**n == name);
        At {
            ty: ty.and_then(|(_, t)| t.clone()),
            ..At::default()
        }
    }

    /// What a bare name means at a place: a name bound in the expression, or a record. None for a built-in name, and for
    /// one that means nothing.
    pub(crate) fn meaning(&self, cx: &Cx, name: &str) -> Option<RefRoot> {
        if cx.locals.iter().any(|(n, _)| &**n == name) {
            return Some(RefRoot::Local(name.into()));
        }
        if !self.fresh && constant(name) {
            return None;
        }
        self.names.lookup(cx.scope, name).map(RefRoot::Record)
    }

    /// "When the target has since arrived the value evaluates normally with the note `N-NAME-LATE` and a fix that rewrites
    /// the field to the id" (2.4).
    pub(crate) fn late(&self, cx: &mut Cx, e: &Expr, name: &str, id: RecordId) {
        if self.fresh || cx.typing || cx.peeking > 0 {
            return;
        }
        let fixes = self.name_fix(
            cx,
            e,
            name,
            &spell_id(id),
            format!("refer to `{name}` by its id"),
        );
        let message = format!(
            "`{name}` had no target when this was written; it means the one that has arrived since"
        );
        cx.report(codes::N_NAME_LATE, e, message, fixes);
    }

    /// `self`: the block whose field this is; in the body of a definition or a group, the instance (rule 2).
    fn own(&self, cx: &mut Cx, e: &Expr) -> At {
        let record = self.names.get(cx.at.record);
        if let Some(kind) = record.and_then(|r| self.kind_of(r)) {
            let block = record.filter(|r| !matches!(r.kind, RecordKind::Defaults(_)));
            return At {
                ty: Some(Type::Block(Some(kind))),
                block: block.map(|r| r.id),
                ..At::default()
            };
        }
        self.enclosing(cx, Some(cx.at.record), e, "self")
    }

    /// The group or definition round a record.
    fn enclosing(&self, cx: &mut Cx, from: Option<RecordId>, e: &Expr, word: &str) -> At {
        let own = |r: &&Record| matches!(r.kind, RecordKind::Group | RecordKind::Define);
        let holder = self.names.outward(from).find(own);
        let Some(r) = holder else {
            if cx.typing {
                let message = format!("`{word}` means nothing here: no group or definition stands round this statement");
                cx.report(codes::E_NAME_UNKNOWN, e, message, None);
            }
            return At {
                open: true,
                ..At::default()
            };
        };
        let kind = match r.kind {
            RecordKind::Define => KindRef::Defined(r.id),
            _ => KindRef::Builtin("group".into()),
        };
        At {
            ty: Some(Type::Block(Some(kind))),
            block: Some(r.id),
            outer: Some(r.id),
            ..At::default()
        }
    }

    /// `parent`: "the enclosing group, defined instance or generating block" (rule 2).
    fn parent(&self, cx: &mut Cx, of: Option<RecordId>, e: &Expr) -> At {
        let from = of.and_then(|id| self.names.get(id)).and_then(|r| r.parent);
        self.enclosing(cx, from, e, "parent")
    }

    /// `host`: "the host of the nearest hosted block, starting at the block whose field or default is being evaluated and
    /// going outward through its parents" (rule 2).
    fn host(&self, cx: &mut Cx, of: Option<RecordId>, e: &Expr) -> At {
        let unknown = At {
            face: true,
            open: true,
            ty: Some(Type::Anchor(AnchorClass::Face)),
            ..At::default()
        };
        for r in self.names.outward(of) {
            let outer = r.parent;
            match &r.kind {
                RecordKind::Define if text_of(r, keys::HOST).is_some() => {
                    return At { outer, ..unknown };
                }
                RecordKind::Block(_) if text_of(r, "in").is_some() => {
                    let block = self.field_expr(r.id, "in").and_then(|e| match e.node {
                        crate::expr::Node::Ref(p) => match p.root {
                            RefRoot::Record(id) => Some(id),
                            _ => None,
                        },
                        _ => None,
                    });
                    let known = block.filter(|b| {
                        let r = self.names.get(*b);
                        r.is_some_and(|r| matches!(r.kind, RecordKind::Block(_)))
                    });
                    return At {
                        open: known.is_none(),
                        block: known,
                        outer,
                        ..unknown
                    };
                }
                // Whether the block that receives a default is hosted is known only there (4.8).
                RecordKind::Defaults(_) => return unknown,
                RecordKind::Block(k) if self.traits(k).is_none_or(|t| t.hosted) => return unknown,
                _ => {}
            }
        }
        if cx.typing {
            let message =
                "`host` means nothing here: neither this block nor one round it is placed `in` a face";
            cx.report(codes::E_NAME_HOST, e, message.into(), None);
        }
        At {
            open: true,
            ..At::default()
        }
    }

    fn view(&self, cx: &mut Cx, e: &Expr) -> At {
        let symbol = |r: &Record| matches!(&r.kind, RecordKind::Section(w) if &**w == "symbol");
        let inside = self.names.outward(Some(cx.at.record)).any(symbol);
        if !inside && cx.typing {
            let message = "`view` exists only inside a `symbol` section";
            cx.report(codes::E_NAME_UNKNOWN, e, message.into(), None);
        }
        At::default()
    }

    fn view_at(&self, cx: &mut Cx, e: &Expr, name: &str) -> At {
        let ty = funcs::view_member(name);
        if ty.is_none() && cx.typing {
            let message = format!(
                "`view` has no value `{name}`; it has `kind`, `scale`, `detail`, `state` and `cut`"
            );
            cx.report(codes::E_NAME_UNKNOWN, e, message, None);
        }
        At {
            ty,
            ..At::default()
        }
    }

    fn index(&self, cx: &mut Cx, i: &Expr) -> Expr {
        if cx.typing {
            self.check(cx, i, &Type::Int);
            return i.clone();
        }
        self.res(cx, i, Some(&Type::Int))
    }

    /// `p[i]`: one iteration of a block in a loop, or one item of a list.
    fn indexed(&self, cx: &mut Cx, e: &Expr, at: At) -> At {
        if at.block.is_some() && at.given < at.loops {
            return At {
                given: at.given + 1,
                ..at
            };
        }
        match at.ty {
            Some(Type::List(t)) => At::of(*t),
            None => At {
                open: true,
                ..At::default()
            },
            Some(t) => {
                if cx.typing {
                    let message = match at.block {
                        Some(_) if at.loops > 0 => format!(
                            "this has more indices than the block has loops round it, which is {}",
                            at.loops
                        ),
                        _ => format!(
                            "{} is no list: only a list, and a block made by a `for`, has an index",
                            self.say(&t)
                        ),
                    };
                    cx.report(codes::E_TYPE, e, message, None);
                }
                At {
                    open: true,
                    ..At::default()
                }
            }
        }
    }

    /// The groups round a record that the place of `cx` is not in, the outermost first.
    fn groups_afar(&self, cx: &Cx, id: RecordId) -> Vec<RecordId> {
        let round: BTreeSet<RecordId> = self.names.outward(cx.scope).map(|r| r.id).collect();
        let parent = |id| self.names.body_of(self.names.get(id)?.parent);
        let groups = std::iter::successors(parent(id), |id| parent(*id));
        let groups = groups.take_while(|id| self.is_group(*id) && !round.contains(id));
        let mut out: Vec<RecordId> = groups.collect();
        out.reverse();
        out
    }

    /// The record stands in a group that a loop makes several of, seen from here: which one is meant takes an index of the
    /// group, `g[0].w`.
    fn in_loops_afar(&self, cx: &Cx, id: RecordId) -> bool {
        let groups = self.groups_afar(cx, id);
        groups.iter().any(|g| self.record_at(cx, *g).need > 0)
    }

    /// Too few indices for where the referrer stands (rule 1).
    pub(crate) fn too_few(&self, cx: &mut Cx, e: &Expr, at: &At) {
        let Some(id) = at.block else {
            return;
        };
        let name = |id: RecordId| {
            let name = self.names.get(id).and_then(|r| r.name.clone());
            name.unwrap_or_else(|| "it".into())
        };
        let mut way = self.groups_afar(cx, id);
        way.push(id);
        let mut loops: Vec<Sym> = Vec::new();
        let mut path: Vec<String> = Vec::new();
        for id in way {
            let need = self.record_at(cx, id).need;
            path.push(format!("{}{}", name(id), "[…]".repeat(need)));
            let own = self.names.loops(id);
            let own = own.iter().rev().filter(|_| need > 0);
            let own = own.filter_map(|l| text_of(self.names.get(*l)?, keys::VAR));
            loops.extend(own.map(Sym::from));
        }
        let message = format!(
            "`{}` stands inside the loops over {}, so from here it is a list: write `{}`",
            name(id),
            quoted(&loops),
            path.join(".")
        );
        cx.report(codes::E_REF_INDEX, e, message, None);
    }

    /// `a.name`, and the record it is when it is one.
    pub(crate) fn member(
        &self,
        cx: &mut Cx,
        e: &Expr,
        at: At,
        name: &str,
    ) -> (At, Option<RecordId>) {
        let unknown = At {
            open: true,
            ..At::default()
        };
        if at.given < at.need {
            if cx.typing {
                self.too_few(cx, e, &at);
            }
            // The member is looked up all the same, so that its name becomes an id.
            let at = At {
                given: at.need,
                ..at
            };
            let typing = std::mem::replace(&mut cx.typing, false);
            let (_, child) = self.member(cx, e, at, name);
            cx.typing = typing;
            return (unknown, child);
        }
        if at.outer.is_some() && name == "host" {
            return (self.host(cx, at.outer, e), None);
        }
        if at.outer.is_some() && name == "parent" {
            return (self.parent(cx, at.outer, e), None);
        }
        if at.face {
            if let Some(t) = funcs::anchor_member(AnchorClass::Face, name) {
                return (At::of(t), None);
            }
        }
        let Some(ty) = at.ty.clone() else {
            return (unknown, None);
        };
        let candidates = match (&ty, at.block) {
            (Type::Block(None), None) => return (unknown, None),
            (Type::Block(Some(kind)), block) => match self.block_member(cx, kind, block, name) {
                Ok(found) => return found,
                Err(c) if c.is_empty() => return (unknown, None),
                Err(c) => c,
            },
            (Type::Level, _) | (Type::Material, _) => {
                let kind = if ty == Type::Level {
                    "level"
                } else {
                    "material"
                };
                let kind = KindRef::Builtin(kind.into());
                match self.block_member(cx, &kind, at.block, name) {
                    Ok(found) => return found,
                    Err(c) if c.is_empty() => return (unknown, None),
                    Err(c) => c,
                }
            }
            (Type::Anchor(class), block) => {
                if let Some(t) = funcs::anchor_member(*class, name) {
                    return (At::of(t), None);
                }
                // `host.name`: the values of the host block behind those of its face.
                let kind = block
                    .and_then(|b| self.names.get(b))
                    .and_then(|r| self.kind_of(r));
                match kind.map(|k| self.block_member(cx, &k, block, name)) {
                    Some(Ok(found)) => return found,
                    Some(Err(c)) => c,
                    None if at.open => return (unknown, None),
                    None => Vec::new(),
                }
            }
            (Type::Point | Type::Vec, _) if matches!(name, "x" | "y" | "z") => {
                return (At::of(Type::Length), None)
            }
            (Type::Path, _) => match funcs::path_member(name) {
                Some(t) => return (At::of(t), None),
                None if funcs::method(name).is_some_and(|(a, _)| a.is_empty()) => {
                    return (At::of(Type::Path), None)
                }
                None => Vec::new(),
            },
            (Type::Record(fields), _) => {
                if fields.is_empty() {
                    return (unknown, None);
                }
                match fields.iter().find(|(k, _)| &**k == name) {
                    Some((_, t)) => return (At::of(t.clone()), None),
                    None => fields.iter().map(|(k, _)| k.clone()).collect(),
                }
            }
            _ => Vec::new(),
        };
        if cx.typing {
            self.no_member(cx, e, &ty, &at, name, &candidates);
        }
        (unknown, None)
    }

    fn no_member(&self, cx: &mut Cx, e: &Expr, ty: &Type, at: &At, name: &str, candidates: &[Sym]) {
        let block = matches!(
            ty,
            Type::Block(_) | Type::Level | Type::Anchor(_) | Type::Material
        );
        let what = match at.block.and_then(|b| self.names.get(b)) {
            Some(r) if r.name.is_some() => format!("`{}`", r.name.as_deref().unwrap_or("")),
            _ => self.say(ty),
        };
        let message = if candidates.is_empty() {
            format!("{what} has no member `{name}`")
        } else {
            format!("{what} has no `{name}`; it has {}", quoted(candidates))
        };
        let near = nearest(name, candidates.iter().map(|c| &**c));
        let last = near
            .iter()
            .filter_map(|n| self.member_fix(cx, e, name, n))
            .collect::<Vec<_>>();
        let code = if block {
            codes::E_ANCHOR
        } else {
            codes::E_TYPE
        };
        cx.report(code, e, message, last);
    }

    // ---- Fixes ----

    /// The stored text of the field of `cx`, when `e` is part of it.
    pub(crate) fn source(&self, cx: &Cx) -> Option<&'d str> {
        text_of(self.names.get(cx.at.record)?, cx.key())
    }

    /// The fix that writes `new` in place of the tokens of `e`.
    pub(crate) fn rewrite(&self, cx: &Cx, e: &Expr, new: &str, title: String) -> Option<Fix> {
        let (from, to) = e.tokens;
        if from >= to || cx.peeking > 0 {
            return None;
        }
        let text = splice(self.source(cx)?, from as usize, to as usize, new)?;
        Some(Fix {
            title,
            ops: vec![set_field(cx.at.record, cx.key(), Some(text))],
        })
    }

    /// The fix that writes `new` for the first word of `e`, which is `name`.
    pub(crate) fn name_fix(
        &self,
        cx: &Cx,
        e: &Expr,
        name: &str,
        new: &str,
        title: String,
    ) -> Option<Fix> {
        self.word_fix(cx, e, name, new, title, false)
    }

    fn member_fix(&self, cx: &Cx, e: &Expr, name: &str, new: &str) -> Option<Fix> {
        self.word_fix(cx, e, name, new, format!("write `{new}`"), true)
    }

    fn word_fix(
        &self,
        cx: &Cx,
        e: &Expr,
        name: &str,
        new: &str,
        title: String,
        last: bool,
    ) -> Option<Fix> {
        let source = self.source(cx).filter(|_| cx.peeking == 0)?;
        let (from, to) = (e.tokens.0 as usize, e.tokens.1 as usize);
        let words: Vec<usize> = pieces(source)
            .iter()
            .enumerate()
            .skip(from)
            .take(to.saturating_sub(from))
            .filter(|(_, p)| p.text == name)
            .map(|(i, _)| i)
            .collect();
        let at = *if last { words.last() } else { words.first() }?;
        let text = splice(source, at, at + 1, new)?;
        Some(Fix {
            title,
            ops: vec![set_field(cx.at.record, cx.key(), Some(text))],
        })
    }

    /// `E-NAME-UNKNOWN`, or `E-NAME-SELF` when the block has a parameter of that name (rules 2 and 6). `words` are those
    /// the place admits.
    pub(crate) fn unknown(&self, cx: &mut Cx, e: &Expr, name: &str, words: Option<&[Sym]>) {
        let own = self
            .names
            .get(cx.at.record)
            .and_then(|r| Some((r, self.kind_of(r)?)));
        if let Some((_, kind)) = own {
            let params = self.param_names(&kind);
            if params.iter().any(|p| &**p == name) || self.param(&kind, name).is_some() {
                let new = format!("self.{name}");
                let fix = self.name_fix(cx, e, name, &new, format!("write `{new}`"));
                let message = format!(
                    "`{name}` is a parameter of this block, and a bare name never means one: write `{new}`"
                );
                cx.report(codes::E_NAME_SELF, e, message, fix);
                return;
            }
        }
        let words = words.unwrap_or(&[]);
        // The words of the place come first, then what is named here. Nothing is made from itself.
        let mut visible = self.names.visible(cx.scope);
        visible.retain(|(_, id)| *id != cx.at.record);
        let known = words.iter().chain(visible.iter().map(|(n, _)| n));
        let mut fixes: Vec<Fix> = Vec::new();
        for near in nearest(name, known.map(|n| &**n)) {
            let named = visible.iter().find(|(n, _)| **n == *near);
            let id = named.filter(|_| !words.iter().any(|w| **w == *near));
            let new = id.map_or_else(|| near.clone(), |(_, id)| spell_id(*id));
            fixes.extend(self.name_fix(cx, e, name, &new, format!("write `{near}`")));
        }
        let message = if words.is_empty() {
            let reserved = if RESERVED.contains(&name) || relation(name).is_some() {
                ", which is a word of the grammar"
            } else {
                ""
            };
            format!("nothing here is named `{name}`{reserved}")
        } else {
            format!(
                "`{name}` is none of {}, and nothing here has that name",
                quoted(words)
            )
        };
        cx.report(codes::E_NAME_UNKNOWN, e, message, fixes);
    }
}
