//! Work package: foundation. Runs queries: the memo table of 3.4 with verification and early cutoff, the detection of
//! cycles, the limit on the depth of a chain (3.3), and the boundary at which a panic is caught (3.5).
//!
//! What a query reads is recorded while it runs. So every function that a query calls gets what it needs from another
//! query, [`Run::get`], and never from the document or from a value kept beside the memo table.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::Arc;

use serde::Serialize;

use crate::diag::{codes, Diag, DiagId, Fix};
use crate::doc::Document;
use crate::eval::memo::{AnyArc, Entry, Id, Memo, Touched};
use crate::eval::nodes::Node;
use crate::eval::{Anchor, Blocked, Cx, Eval, Fingerprint, Limits, Local, Query};
use crate::ids::{InstId, Loc, RecordId, Sym};
use crate::kernel::{ConvexRegion, Region2};
use crate::kinds::{Catalog, EdgeFaces, OutputGroup, PlanMember, Presentation, Symbol2};
use crate::lang::expr::checker::{diag, Checker};
use crate::num::Rect2;
use crate::value::Value;

/// How many queries may be open one inside the other on the stack of the thread. A chain that is longer is taken up again
/// from there with an empty stack; it is longer than any document may have, unless it turns out to be a cycle.
const OPEN_MAX: usize = 1024;

/// What a query gave. Without a fingerprint of its own (a kind's typed layout, which only the kind can read) it counts
/// as changed when something it read has changed.
pub(crate) struct Out {
    value: AnyArc,
    print: Option<u128>,
}

impl Out {
    /// A value that does not serialise, with the fingerprint of what stands for it.
    pub fn with_print(value: AnyArc, print: &impl Serialize) -> Out {
        Out { value, print: Some(print.fingerprint()) }
    }
}

pub(crate) fn out<T: Serialize + Send + Sync + 'static>(value: T) -> Out {
    let print = Some(value.fingerprint());
    Out { value: Arc::new(value), print }
}

/// `out`, for a value that is shared already.
pub(crate) fn shared<T: Serialize + Send + Sync + 'static>(value: Arc<T>) -> Out {
    let print = Some(value.fingerprint());
    Out { value, print }
}

pub(crate) fn opaque(value: AnyArc) -> Out {
    Out { value, print: None }
}

/// What a demand yields.
struct Got {
    value: Result<AnyArc, Blocked>,
    print: u128,
    depth: u32,
}

impl Entry {
    fn got(&self) -> Got {
        Got { value: self.value.clone(), print: self.print, depth: self.depth }
    }
}

/// A query that is running, or whose reads are being verified.
struct Frame {
    id: Id,
    query: Arc<Query>,
    deps: Vec<(Id, u128)>,
    diags: Vec<Diag>,
    /// why what it read is blocked
    causes: Vec<DiagId>,
    depth: u32,
}

struct Ring {
    diag: Diag,
    home: Arc<Query>,
}

/// How the reads of an entry turned out.
enum Verdict {
    /// All as they were, with the depth they have now.
    Holds(u32),
    Changed,
}

/// One revision being evaluated.
pub(crate) struct Run<'e> {
    pub doc: &'e Document,
    pub cat: &'e Catalog,
    pub limits: &'e Limits,
    /// for the records whose types depend on few others; see `check.rs`
    pub checker: Checker<'e>,
    /// "The root is the hash of the `DocId`" (2.6).
    pub root: InstId,
    memo: RefCell<Memo>,
    pub nodes: RefCell<BTreeMap<InstId, Arc<Node>>>,
    pub labels: RefCell<Option<Rc<BTreeMap<RecordId, String>>>>,
    /// The queries that run now. Those, and the ones of `above` before them, are marked open in the memo table.
    stack: RefCell<Vec<Frame>>,
    /// The chain that led to the query being taken up with an empty stack.
    above: RefCell<Vec<Id>>,
    /// The query at which the stack was full.
    full: Cell<Option<Id>>,
    rings: RefCell<BTreeMap<Id, Rc<Ring>>>,
    ran: RefCell<Vec<Arc<Query>>>,
    open_max: Cell<usize>,
}

/// What a read yields while the stack is being emptied. Nothing that saw it is kept.
const NOTHING: Blocked = Blocked { cause: DiagId(0) };

impl<'e> Run<'e> {
    pub fn new(
        doc: &'e Document,
        cat: &'e Catalog,
        limits: &'e Limits,
        memo: Memo,
        nodes: BTreeMap<InstId, Arc<Node>>,
    ) -> Run<'e> {
        Run {
            doc,
            cat,
            limits,
            checker: Checker::new(doc, cat),
            root: Node::root(doc.id),
            memo: RefCell::new(memo),
            nodes: RefCell::new(nodes),
            labels: RefCell::default(),
            stack: RefCell::default(),
            above: RefCell::default(),
            full: Cell::default(),
            rings: RefCell::default(),
            ran: RefCell::default(),
            open_max: Cell::new(OPEN_MAX),
        }
    }

    /// For a thread whose stack could not be made large.
    pub fn with_small_stack(self) -> Run<'e> {
        self.open_max.set(48);
        self
    }

    /// Takes the table on to the document as it is now: reads the inputs again that the edits may have changed. This is the
    /// comparison by fingerprint of 3.4.
    pub fn advance(&self, touched: &Touched) {
        let stale = self.memo.borrow().stale(touched);
        let mut changed = Vec::new();
        for (id, q) in stale {
            let old = self.memo.borrow().entry(id).map(|e| e.print);
            if let Some(old) = old {
                if self.keep_input(id, &q).print != old {
                    changed.push(id);
                }
            }
        }
        self.memo.borrow_mut().suspect(changed);
    }

    /// Asks for a query with nothing running, and gives its number with its value.
    pub fn root_of(&self, q: &Query) -> (Id, Eval<AnyArc>) {
        let id = self.memo.borrow_mut().id(q);
        (id, self.demand_from_root(id).value)
    }

    /// What ran, in the order it did.
    pub fn ran(&self) -> Vec<String> {
        self.ran.borrow().iter().map(|q| self.compact(q)).collect()
    }

    /// The names of all that a query has read, directly or through others.
    pub fn reads_of(&self, name: &str) -> Option<BTreeSet<String>> {
        let all: Vec<Query> = self.memo.borrow().queries().cloned().collect();
        let q = all.iter().find(|q| self.compact(q) == name)?;
        let id = self.memo.borrow_mut().id(q);
        let found = self.memo.borrow().reached(id);
        Some(found.iter().map(|q| self.compact(q)).collect())
    }

    /// The memo table and the places that are known.
    pub fn finish(self) -> (Memo, BTreeMap<InstId, Arc<Node>>) {
        (self.memo.into_inner(), self.nodes.into_inner())
    }

    // ---- Reading ----

    /// The value of a query, read by the one that runs now.
    pub fn get<T: Any + Send + Sync>(&self, q: Query) -> Eval<Arc<T>> {
        let name = q.name();
        let value = self.read(q)?;
        value
            .downcast::<T>()
            .map_err(|_| self.internal(format!("`{name}` holds a value of another type than was asked for")))
    }

    pub fn read(&self, q: Query) -> Eval<AnyArc> {
        let Some(reader) = self.current() else {
            // Nothing runs: a root is being asked for.
            let id = self.memo.borrow_mut().id(&q);
            return self.demand_from_root(id).value;
        };
        if let Some(cause) = self.ring_now() {
            return Err(Blocked { cause });
        }
        if !reader.may_read(&q) || self.is_closed(&reader, &q) {
            return Err(self.forbidden(&reader, &q));
        }
        let id = self.memo.borrow_mut().id(&q);
        let Some(got) = self.demand(id) else {
            return Err(NOTHING);
        };
        if let Some(frame) = self.stack.borrow_mut().last_mut() {
            frame.deps.push((id, got.print));
            frame.depth = frame.depth.max(got.depth);
            if let Err(b) = &got.value {
                frame.causes.push(b.cause);
            }
        }
        match self.ring_now() {
            Some(cause) => Err(Blocked { cause }),
            None => got.value,
        }
    }

    /// The query that runs now.
    pub fn current(&self) -> Option<Arc<Query>> {
        self.stack.borrow().last().map(|f| f.query.clone())
    }

    /// The value of a query that is known at this revision.
    pub fn known<T: Any + Send + Sync>(&self, q: &Query) -> Option<Eval<Arc<T>>> {
        let memo = self.memo.borrow();
        let entry = memo.find(q)?;
        match &entry.value {
            Ok(v) => v.clone().downcast::<T>().ok().map(Ok),
            Err(b) => Some(Err(*b)),
        }
    }

    // ---- Diagnostics ----

    /// Keeps a diagnostic with the running query. One without a subject or a place gets those of the query.
    pub fn emit(&self, mut d: Diag) -> Blocked {
        let query = self.current();
        if let Some(q) = &query {
            let inst = q.inst().and_then(|i| self.block_of(i));
            d.subject = d.subject.or(inst);
            if d.at.is_none() {
                let record = q.record().or(inst.and_then(|i| self.record_of(i)));
                d.at = record.map(|record| Loc { record, field: None, tokens: None });
            }
        }
        let cause = d.id();
        if let Some(frame) = self.stack.borrow_mut().last_mut() {
            frame.diags.push(d);
        }
        Blocked { cause }
    }

    pub fn fail(&self, code: &'static str, message: String) -> Blocked {
        self.emit(diag(code, message))
    }

    /// Blocked by a diagnostic that another query keeps although its own value is there: `Check` does.
    pub fn because(&self, cause: DiagId) -> Blocked {
        if let Some(frame) = self.stack.borrow_mut().last_mut() {
            frame.causes.push(cause);
        }
        Blocked { cause }
    }

    /// Adds to a diagnostic that the running query has just emitted.
    pub fn amend(&self, blocked: Blocked, change: impl FnOnce(&mut Diag)) {
        if let Some(frame) = self.stack.borrow_mut().last_mut() {
            if let Some(d) = frame.diags.iter_mut().rev().find(|d| d.id() == blocked.cause) {
                change(d);
            }
        }
    }

    /// Adds a fix to the diagnostic that the running query emitted last.
    pub fn amend_last(&self, fix: Fix) {
        if let Some(d) = self.stack.borrow_mut().last_mut().and_then(|f| f.diags.last_mut()) {
            d.fixes.push(fix);
        }
    }

    /// Evaluates without keeping what goes wrong: for a value that is only shown.
    pub fn quiet<T>(&self, f: impl FnOnce() -> Eval<T>) -> Option<T> {
        let count = |s: &Self| s.stack.borrow().last().map_or(0, |f| f.diags.len());
        let before = count(self);
        let found = f().ok();
        if let Some(frame) = self.stack.borrow_mut().last_mut() {
            frame.diags.truncate(before);
        }
        found
    }

    pub fn internal(&self, message: String) -> Blocked {
        self.fail(codes::E_INTERNAL, message)
    }

    /// "Stage 5 outputs are readable only by `require` and by annotation kinds" (3.2), and by the block they are of.
    fn is_closed(&self, reader: &Query, q: &Query) -> bool {
        let Query::Output(of, _, 5) = q else { return false };
        let annotates = |i| self.schema_said(i).is_some_and(|s| s.flags.annotation);
        !matches!(reader, Query::Require(..)) && reader.inst().is_some_and(|i| i != *of && !annotates(i))
    }

    /// A query that reads what its stage may not read (3.2). A solid has a code of its own: its reader must wait for
    /// stage 5 (2.7).
    fn forbidden(&self, reader: &Query, q: &Query) -> Blocked {
        let (by, what) = (self.describe(reader), self.describe(q));
        if matches!(q, Query::Solid(_) | Query::Body(_)) {
            let stage = reader.stage();
            let message = format!(
                "{by}, of stage {stage}, reads {what}: a final solid can be read from stage 5 on"
            );
            return self.fail(codes::E_STAGE, message);
        }
        if matches!(q, Query::Output(_, _, 5)) {
            let message = format!("{by} reads {what}, which is known last: only a `require` or an annotation can");
            return self.fail(codes::E_STAGE, message);
        }
        self.internal(format!(
            "{by}, of stage {}, reads {what}, of stage {}, which the order of evaluation does not allow",
            reader.stage(),
            q.stage()
        ))
    }

    // ---- Demanding ----

    /// Demands a query with nothing running. A chain too long for the stack is evaluated from its far end.
    fn demand_from_root(&self, id: Id) -> Got {
        let mut work: Vec<(Id, usize)> = vec![(id, 0)];
        while let Some((next, above)) = work.last().copied() {
            match (self.demand(next), self.full.take()) {
                (Some(got), None) => {
                    work.pop();
                    let keep = work.last().map_or(0, |(_, n)| *n).min(above);
                    let mut chain = self.above.borrow_mut();
                    let keep = keep.min(chain.len());
                    let mut memo = self.memo.borrow_mut();
                    chain.split_off(keep).into_iter().for_each(|id| memo.set_open(id, false));
                    if work.is_empty() {
                        return got;
                    }
                }
                (_, Some(deep)) => {
                    let above = self.above.borrow().len();
                    work.push((deep, above));
                }
                (None, None) => break,
            }
        }
        Got { value: Err(NOTHING), print: 0, depth: 0 }
    }

    /// The entry of a query, brought up to this revision. None while the stack is being emptied.
    fn demand(&self, id: Id) -> Option<Got> {
        if self.full.get().is_some() {
            return None;
        }
        let (query, open) = {
            let memo = self.memo.borrow();
            if let Some(e) = memo.sound(id) {
                return Some(e.got());
            }
            (memo.query(id)?, memo.is_open(id))
        };
        if query.is_input() {
            return Some(self.keep_input(id, &query));
        }
        if open {
            return Some(self.close_ring(id));
        }
        if self.stack.borrow().len() >= self.open_max.get() {
            // The queries open now stay known as the chain above, so that a cycle longer than the stack is found.
            self.above.borrow_mut().extend(self.stack.borrow().iter().map(|f| f.id));
            self.full.set(Some(id));
            return None;
        }
        self.memo.borrow_mut().set_open(id, true);
        self.stack.borrow_mut().push(Frame {
            id,
            query: query.clone(),
            deps: Vec::new(),
            diags: Vec::new(),
            causes: Vec::new(),
            depth: 0,
        });
        let verdict = self.verify(id);
        let result = match verdict {
            Verdict::Holds(_) => None,
            Verdict::Changed => {
                // A query on a cycle does not run: it has read what it would have read until the cycle closed.
                if self.ring_cause(id).is_none() {
                    if let Some(frame) = self.stack.borrow_mut().last_mut() {
                        frame.deps.clear();
                    }
                }
                Some(self.run_caught(id, &query))
            }
        };
        let frame = self.stack.borrow_mut().pop()?;
        if self.full.get().is_some() {
            // It stays open, as part of the chain above.
            return None;
        }
        if let (Verdict::Holds(depth), None) = (&verdict, &result) {
            let mut memo = self.memo.borrow_mut();
            memo.set_open(id, false);
            memo.clear(id);
            let e = memo.entry_mut(id)?;
            e.depth = *depth;
            return Some(e.got());
        }
        let entry = self.entry(&query, frame, result.unwrap_or(Err(Failure::Blocked(NOTHING))));
        let got = entry.got();
        let mut memo = self.memo.borrow_mut();
        memo.set_open(id, false);
        memo.keep(id, entry);
        Some(got)
    }

    /// Demands what the entry read, in the order it did. As long as all is as it was, the query would read the same next;
    /// so nothing is demanded here that a run would not demand.
    fn verify(&self, id: Id) -> Verdict {
        let old = {
            let memo = self.memo.borrow();
            let entry = memo.entry(id).filter(|e| !e.volatile);
            entry.map(|e| (e.deps.clone(), e.value.is_err()))
        };
        let Some((deps, blocked)) = old.filter(|_| self.ring_cause(id).is_none()) else {
            return Verdict::Changed;
        };
        let mut depth = 0;
        for (dep, print) in deps.iter() {
            let Some(got) = self.demand(*dep) else {
                return Verdict::Changed;
            };
            if let Some(frame) = self.stack.borrow_mut().last_mut() {
                frame.deps.push((*dep, got.print));
            }
            if got.print != *print || self.ring_cause(id).is_some() {
                return Verdict::Changed;
            }
            depth = depth.max(got.depth);
        }
        let depth = if blocked { 0 } else { depth + 1 };
        if depth > self.limits.chain {
            return Verdict::Changed;
        }
        Verdict::Holds(depth)
    }

    /// Runs a query, unless it turned out to lie on a cycle, and catches what a kind's method lets go wrong (3.5).
    fn run_caught(&self, id: Id, q: &Arc<Query>) -> Result<Out, Failure> {
        if self.full.get().is_some() || self.ring_cause(id).is_some() {
            return Err(Failure::Blocked(NOTHING));
        }
        self.ran.borrow_mut().push(q.clone());
        let depth = self.stack.borrow().len();
        match catch_unwind(AssertUnwindSafe(|| self.compute(q))) {
            Ok(done) => done.map_err(Failure::Blocked),
            Err(payload) => {
                // Every query inside this one has caught its own, so its frame is the last.
                self.stack.borrow_mut().truncate(depth);
                let said = payload.downcast_ref::<&str>().map(|s| s.to_string());
                let said = said.or_else(|| payload.downcast_ref::<String>().cloned());
                Err(Failure::Panic(said.unwrap_or_else(|| "it gave no message".into())))
            }
        }
    }

    /// Makes the memo entry of a query that ran.
    fn entry(&self, q: &Query, mut frame: Frame, result: Result<Out, Failure>) -> Entry {
        let ring = self.rings.borrow().get(&frame.id).cloned();
        let mut volatile = ring.is_some();
        let mut home = None;
        let mut print = None;
        let mut value = match result {
            _ if ring.is_some() => Err(NOTHING),
            Ok(done) => {
                print = done.print;
                Ok(done.value)
            }
            Err(Failure::Blocked(b)) => Err(b),
            Err(Failure::Panic(said)) => {
                volatile = true;
                let what = self.describe(q);
                let kind = q.inst().and_then(|i| self.kind_said(i));
                let of = kind.map_or_else(String::new, |k| format!(" of the kind `{k}`"));
                frame.diags.clear();
                let d = diag(codes::E_INTERNAL, format!("the program failed in {what}{of}: {said}"));
                Err(self.beside(q, &mut frame, d))
            }
        };
        if let Some(ring) = ring {
            // The diagnostic stands with every query of the cycle, because which of them the roots reach is not known. It
            // has one id, so it is reported once.
            frame.diags = vec![ring.diag.clone()];
            home = Some(ring.home.clone());
            value = Err(Blocked { cause: ring.diag.id() });
        } else if let Err(b) = &value {
            let own = frame.diags.iter().any(|d| d.id() == b.cause);
            if !own && !frame.causes.contains(&b.cause) {
                let what = self.describe(q);
                let d = diag(codes::E_INTERNAL, format!("{what} is blocked and does not say why"));
                value = Err(self.beside(q, &mut frame, d));
            }
        }
        let mut depth = if value.is_ok() { frame.depth + 1 } else { 0 };
        if depth > self.limits.chain {
            depth = 0;
            volatile = true;
            let what = self.describe(q);
            let message = format!(
                "{what} depends on a chain of more than {} other values: shorten the chain",
                self.limits.chain
            );
            value = Err(self.beside(q, &mut frame, diag(codes::E_DEPTH, message)));
        }
        let mut seen = BTreeSet::new();
        frame.deps.retain(|(d, _)| seen.insert(*d));
        let of_value = match (&value, print) {
            (Ok(_), Some(p)) => p,
            (Ok(_), None) => {
                let read: Vec<u128> = frame.deps.iter().map(|(_, p)| *p).collect();
                read.fingerprint()
            }
            (Err(b), _) => ("blocked", b.cause).fingerprint(),
        };
        Entry {
            print: (value.is_ok(), of_value, &frame.diags).fingerprint(),
            value,
            diags: frame.diags,
            deps: frame.deps.into(),
            depth,
            volatile,
            home,
        }
    }

    /// `emit`, for a query whose frame is no longer on the stack.
    fn beside(&self, q: &Query, frame: &mut Frame, mut d: Diag) -> Blocked {
        d.subject = q.inst().and_then(|i| self.block_of(i));
        let record = q.record().or(d.subject.and_then(|i| self.record_of(i)));
        d.at = record.map(|record| Loc { record, field: None, tokens: None });
        let cause = d.id();
        frame.diags.push(d);
        Blocked { cause }
    }

    /// Runs a query. What each computes is in the file of its subject.
    fn compute(&self, q: &Query) -> Eval<Out> {
        let solvers = &self.cat.solvers;
        let with = |i: InstId| Ok::<_, Blocked>((self.behaviour(i)?, Cx::new(self, i)));
        match q {
            q if q.is_input() => Ok(self.input(q)),
            Query::Check(r) => self.check(*r),
            Query::Definition(r) => self.read_definition(*r),
            Query::Source(r, key) => self.source(*r, key),
            Query::Instances(i) => self.instances_in(*i),
            Query::Control(i, r) => self.eval_control(*i, *r),
            Query::Expand(i) => self.expand(*i),
            Query::Find(sought) => self.find(sought),
            Query::Param(i, name) => self.param_value(*i, name),
            Query::ParamPart(i, name, part) => self.param_part(*i, name, usize::from(*part)),
            Query::Let(i, r) => self.declared(*i, *r),
            Query::Settings => self.read_settings(),
            Query::Output(i, group, _) => {
                let (kind, mut cx) = with(*i)?;
                kind.outputs(&mut cx, OutputGroup(*group)).map(out::<Vec<(Sym, Value)>>)
            }
            Query::PlanExtent(i) => {
                let (kind, mut cx) = with(*i)?;
                kind.plan_extent(&mut cx).map(out::<Rect2>)
            }
            Query::Layout(i) => {
                let (kind, mut cx) = with(*i)?;
                kind.layout(&mut cx).map(opaque)
            }
            Query::Vertical(i) => {
                let (kind, mut cx) = with(*i)?;
                kind.vertical(&mut cx).map(out::<(f64, Option<f64>)>)
            }
            Query::Context(i) => self.read_context(*i).map(out),
            Query::PlanLocal(i) => {
                let (kind, mut cx) = with(*i)?;
                kind.place(&mut cx).map(out::<Local>)
            }
            Query::PlanPlaced(i) => self.read_plan_frame(*i).map(out),
            Query::Local(i) => self.read_local(*i).map(out),
            Query::Placed(i) => self.read_placed(*i).map(out),
            Query::Anchor(i, name) => {
                let (kind, mut cx) = with(*i)?;
                kind.anchor(&mut cx, name).map(out::<Anchor>)
            }
            Query::Anchors(i) => {
                let (kind, mut cx) = with(*i)?;
                kind.anchors(&mut cx).map(out::<Vec<Sym>>)
            }
            Query::Edges(i) => {
                let (kind, mut cx) = with(*i)?;
                kind.edges(&mut cx).map(|e| out::<Option<Arc<EdgeFaces>>>(e.map(Arc::new)))
            }
            Query::Footprint(i) => {
                let (kind, mut cx) = with(*i)?;
                kind.footprint(&mut cx).map(shared::<Region2>)
            }
            Query::Member(i) => {
                let (kind, mut cx) = with(*i)?;
                kind.member(&mut cx).map(|m| out::<Option<Arc<PlanMember>>>(m.map(Arc::new)))
            }
            Query::Soffit(cover, under) => {
                let over = self.footprint(*under)?;
                let (kind, mut cx) = with(*cover)?;
                kind.soffit(&mut cx, &over).map(out::<Option<(f64, f64)>>)
            }
            Query::SoffitSeg(cover, under, seg) => self.read_soffit_seg(*cover, *under, *seg).map(out),
            Query::PlanBounds(i) => self.read_plan_bounds(*i).map(out),
            Query::Resting(i) => self.read_resting(*i).map(out),
            Query::Overhead(i) => self.read_overhead(*i).map(out),
            Query::Crossed(i) => self.read_crossed(*i).map(out),
            Query::Caps(i) => self.read_caps(*i).map(out),
            Query::Top(i) => self.read_top(*i).map(out),
            Query::TopSeg(i, seg) => self.read_top_seg(*i, *seg).map(out),
            Query::LevelPlan(i) => solvers.plan.level_plan(&mut Cx::new(self, *i), *i).map(out),
            Query::Rooms(i) => solvers.plan.rooms(&mut Cx::new(self, *i), *i).map(out),
            Query::RoofLayout(i) => solvers.roofs.layout(&mut Cx::new(self, *i), *i).map(out),
            Query::Joints(i) => solvers.joints.joints(&mut Cx::new(self, *i), *i).map(out),
            Query::Targets(i) => {
                let (kind, mut cx) = with(*i)?;
                kind.targets(&mut cx).map(out::<Vec<InstId>>)
            }
            Query::BodyOf(i) => self.read_body_of(*i).map(out),
            Query::Bonds => self.read_bonds().map(out),
            Query::Claimants => self.claimants(),
            Query::ClaimantsOf(i) => self.claimants_of(*i),
            Query::Envelope(i) => self.envelope(*i),
            Query::Cover(i) => {
                let (kind, mut cx) = with(*i)?;
                kind.cover(&mut cx).map(out::<Vec<ConvexRegion>>)
            }
            Query::Shell(i) => self.read_shell(*i).map(out),
            Query::Claims(i) => {
                let (kind, mut cx) = with(*i)?;
                let all = kind.claims(&mut cx)?;
                self.admit(*i, &all)?;
                Ok(out(all))
            }
            Query::Solid(i) => self.solid(*i),
            Query::Body(i) => self.body(*i),
            Query::Present(i) => {
                let (kind, mut cx) = with(*i)?;
                kind.present(&mut cx).map(out::<Presentation>)
            }
            Query::Symbol(i, view) => {
                let (kind, mut cx) = with(*i)?;
                kind.symbol(&mut cx, &view.view()).map(out::<Option<Symbol2>>)
            }
            Query::Require(i, r) => self.require(*i, *r),
            Query::Owed(i) => self.bound_to(*i).map(out),
            q => Err(self.internal(format!("nothing computes {}", self.describe(q)))),
        }
    }

    // ---- Cycles ----

    fn ring_cause(&self, id: Id) -> Option<DiagId> {
        self.rings.borrow().get(&id).map(|r| r.diag.id())
    }

    /// `ring_cause` of the query that runs now.
    fn ring_now(&self) -> Option<DiagId> {
        let id = self.stack.borrow().last().map(|f| f.id)?;
        self.ring_cause(id)
    }

    /// The query is open already: it depends on itself. Every query from it to the one that runs now is on the cycle, and
    /// none of them reads anything more.
    ///
    /// Up to here each of them has read what it always reads first, so where the evaluation came in makes no difference to
    /// which cycle is found.
    fn close_ring(&self, id: Id) -> Got {
        let mut ring: Vec<Id> = self.above.borrow().clone();
        ring.extend(self.stack.borrow().iter().map(|f| f.id));
        let from = ring.iter().position(|x| *x == id).unwrap_or(0);
        ring.drain(..from);
        let mut queries: Vec<Arc<Query>> = {
            let memo = self.memo.borrow();
            ring.iter().filter_map(|id| memo.query(*id)).collect()
        };
        // "a canonical rotation (smallest query key first)" (3.5)
        let first = queries.iter().enumerate().min_by_key(|(_, x)| x.key()).map_or(0, |(i, _)| i);
        queries.rotate_left(first);
        let Some(home) = queries.first().cloned() else {
            return Got { value: Err(NOTHING), print: 0, depth: 0 };
        };
        let known = Rc::new(Ring { diag: self.cycle_diag(&queries), home });
        let mut rings = self.rings.borrow_mut();
        for member in ring {
            rings.entry(member).or_insert_with(|| known.clone());
        }
        Got { value: Err(Blocked { cause: known.diag.id() }), print: 0, depth: 0 }
    }

    /// `E-CYCLE` as names: `up.at → up.run → up.at`. The steps between two values of an author, such as the frames of a
    /// block, are not printed.
    fn cycle_diag(&self, ring: &[Arc<Query>]) -> Diag {
        let mut names: Vec<String> = ring.iter().filter_map(|q| self.value_name(q)).collect();
        if names.is_empty() {
            names = ring.iter().map(|q| self.place_name(q).unwrap_or_else(|| self.describe(q))).collect();
        }
        names.dedup();
        if names.len() > 1 && names.first() == names.last() {
            names.pop();
        }
        const SHOWN: usize = 12;
        let more = names.len().saturating_sub(SHOWN);
        names.truncate(SHOWN);
        if more > 0 {
            names.push(format!("… {more} more"));
        }
        names.extend(names.first().cloned());
        let mut d = diag(
            codes::E_CYCLE,
            format!("this value depends on itself: {}", names.join(" → ")),
        );
        self.explain_ring(ring, &mut d);
        let place = ring.iter().find_map(|q| Some((q, self.place_of(q)?)));
        let place = place.or_else(|| ring.iter().find_map(|q| Some((q, self.placing_field(q)?))));
        d.at = place.as_ref().map(|(_, at)| at.clone());
        d.subject = place.and_then(|(q, _)| self.block_of(q.inst()?));
        d
    }

    /// What the author can do about a cycle: a value that the engine works out is stated instead (3.2).
    fn explain_ring(&self, ring: &[Arc<Query>], d: &mut Diag) {
        if ring.iter().any(|q| matches!(**q, Query::LevelPlan(_))) {
            d.message += ": the outline of a floor is worked out from the walls round it; state its `outline`";
            return;
        }
        // Each reads the one after it. A top that is stated reads the `Vertical` of its block and nothing else.
        for (q, next) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            let i = match **q {
                Query::TopSeg(i, _) => i,
                Query::Top(i) if !matches!(**next, Query::Vertical(_)) => i,
                _ => continue,
            };
            let Some(name) = self.schema_said(i).and_then(|s| s.auto_top) else { continue };
            let (path, said) = (self.path_of(i), self.said_key(&name));
            d.message += &format!(": the top of `{path}` follows what is above it; state its `{said}`");
            d.fixes.extend(self.stated_top(i, Some(&name), 2.7));
            return;
        }
    }

    // ---- Inputs ----

    fn keep_input(&self, id: Id, q: &Query) -> Got {
        let done = self.input(q);
        let entry = Entry {
            print: done.print.unwrap_or(0),
            value: Ok(done.value),
            diags: Vec::new(),
            deps: Arc::new([]),
            depth: 0,
            volatile: false,
            home: None,
        };
        let got = entry.got();
        self.memo.borrow_mut().keep(id, entry);
        got
    }

    // ---- What the roots reach ----

    /// The diagnostics of the entries that the roots lead to, each with the query it is sorted under. What an edit made
    /// unreachable is not part of the model.
    pub fn reach(&self, roots: &[Id]) -> Vec<Reached> {
        let (told, dropped) = self.memo.borrow_mut().told(roots);
        let found = {
            let memo = self.memo.borrow();
            let one = |id: Id| {
                let e = memo.entry(id)?;
                let chain = self.chain_links(&memo, e);
                Some(Reached { home: e.home.clone().or(memo.query(id))?, diags: e.diags.clone(), chain })
            };
            told.into_iter().filter_map(one).collect()
        };
        if dropped {
            // A place that no entry is about belonged to something that is gone.
            let memo = self.memo.borrow();
            let used: BTreeSet<InstId> = memo.queries().filter_map(|q| q.inst()).collect();
            self.nodes.borrow_mut().retain(|id, _| used.contains(id));
        }
        found
    }

    /// For an entry that is too deep, its diagnostic and the blocks and records that the lower half of the chain under it is
    /// about. Several values may pass the limit on one chain, each by a way of its own through queries of the same blocks: the
    /// place of one, and the solid of the one below it. Two that share a link of that half are one mistake (3.5).
    fn chain_links(&self, memo: &Memo, e: &Entry) -> Option<(DiagId, BTreeSet<Link>)> {
        let cause = e.value.as_ref().err()?.cause;
        e.diags.iter().find(|d| d.code == codes::E_DEPTH && d.id() == cause)?;
        // The deepest of what an entry read, and of several the one it read first.
        let below = |e: &Entry| {
            let deps = e.deps.iter().filter_map(|(d, _)| Some((*d, memo.entry(*d)?.depth)));
            deps.fold(None, |best: Option<(Id, u32)>, d| if best.is_none_or(|b| d.1 > b.1) { Some(d) } else { best })
        };
        // A mistake of `let` functions that call too deep has the same code, and no chain.
        let mut at = below(e).filter(|(_, depth)| *depth >= self.limits.chain);
        at?;
        let mut links = BTreeSet::new();
        while let Some((id, depth)) = at {
            if let Some(q) = memo.query(id) {
                links.extend(q.inst().map(Link::Inst).or(q.record().map(Link::Record)));
            }
            at = memo.entry(id).and_then(below).filter(|(_, d)| *d >= self.limits.chain / 2 && *d < depth);
        }
        Some((cause, links))
    }
}

/// What a link of a chain of queries is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Link {
    Inst(InstId),
    Record(RecordId),
}

/// What an entry that the roots lead to has to say.
pub(crate) struct Reached {
    /// the query that it is sorted under
    pub home: Arc<Query>,
    pub diags: Vec<Diag>,
    /// the diagnostic of a chain that is too long, and the links by which it is known from another chain
    pub chain: Option<(DiagId, BTreeSet<Link>)>,
}

enum Failure {
    Blocked(Blocked),
    Panic(String),
}

/// A name for a message.
pub(crate) fn sym(s: &str) -> Sym {
    s.into()
}
