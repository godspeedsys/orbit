//! Work package: foundation. The instances of a document (2.6): which places its statements stand at, the ranges of its
//! loops and the arms of its conditions (`Instances` of 3.2), what a reference means from a place (3.1 rule 1), and the
//! inputs of stage 0 that are read from the document.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use serde::Serialize;

use crate::diag::{codes, Diag};
use crate::doc::{keys, PathStep, Record, RecordKind};
use crate::eval::check::Checked;
use crate::eval::query::{hash128, BodyRef, Sought};
use crate::eval::run::{out, sym, Out, Run};
use crate::eval::{Blocked, Cx, Eval, Query};
use crate::expr::{Expr, Node as Term, RefRoot};
use crate::ids::{DocId, InstId, KindRef, Loc, RecordId, Sym};
use crate::kinds::{BlockKind, ChildSpec, Covers, KindSchema, PlanRole, ViewCx};
use crate::lang::expr::checker::diag;
use crate::lang::expr::names::text_of;
use crate::lang::expr::text::read_id;
use crate::value::Value;

/// Begins the mark of a record in a message. No text of a document holds this character: the lexer takes no controls.
const MARK: char = '\u{1}';

/// A bare name in a field of a generated block is a word (`automatic: none`, 6.7). A kind writes such a field without the
/// document's names, so there is nothing else for it to mean, and the resolver that settles it in a document never sees it.
fn read_words(e: &mut Expr) {
    match &mut e.node {
        Term::Ref(p) if p.steps.is_empty() => {
            if let RefRoot::Missing(word) = &p.root {
                e.node = Term::Lit(Value::Word(word.clone()));
            }
        }
        Term::Tuple(all) | Term::List(all) => all.iter_mut().for_each(read_words),
        Term::Record(all) => all.iter_mut().for_each(|(_, e)| read_words(e)),
        _ => {}
    }
}

/// A place in the tree of instances: a block or a group, one iteration of a loop, or the taken arm of a condition.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Node {
    pub id: InstId,
    /// None at the root
    pub up: Option<(Arc<Node>, PathStep)>,
    pub depth: u32,
}

impl Node {
    /// "The root is the hash of the `DocId`" (2.6).
    pub fn root(doc: DocId) -> InstId {
        InstId(hash128(&[&b"orbit root"[..], &doc.0.to_be_bytes()[..]].concat()))
    }

    /// "`InstId = hash(parent InstId, step)`" (2.6).
    fn below(self: &Arc<Node>, step: PathStep) -> Node {
        let mut bytes = b"orbit inst".to_vec();
        bytes.extend(self.id.0.to_be_bytes());
        match &step {
            PathStep::Record(r) => {
                bytes.push(0);
                bytes.extend(r.0.to_be_bytes());
            }
            PathStep::Iter(r, i) => {
                bytes.push(1);
                bytes.extend(r.0.to_be_bytes());
                bytes.extend(i.to_be_bytes());
            }
            PathStep::Arm(r, taken) => {
                bytes.push(2);
                bytes.extend(r.0.to_be_bytes());
                bytes.push(u8::from(*taken));
            }
            PathStep::Child(key) => {
                bytes.push(3);
                bytes.extend(key.as_bytes());
            }
        }
        Node { id: InstId(hash128(&bytes)), depth: self.depth + 1, up: Some((self.clone(), step)) }
    }

    pub fn step(&self) -> Option<&PathStep> {
        self.up.as_ref().map(|(_, step)| step)
    }

    pub fn parent(&self) -> Option<&Arc<Node>> {
        self.up.as_ref().map(|(p, _)| p)
    }

    /// Itself and what it stands in, inmost first.
    pub fn outward(self: &Arc<Node>) -> impl Iterator<Item = &Arc<Node>> {
        std::iter::successors(Some(self), |n| n.parent())
    }

    /// A block or a group, and not a place inside a statement.
    pub fn is_block(&self) -> bool {
        matches!(self.step(), Some(PathStep::Record(_) | PathStep::Child(_)))
    }

}

/// What a `for` or an `if` comes to at one place.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) enum Control {
    Loop(Vec<Value>),
    Arm(bool),
}

/// A record kind as an input: its canonical word.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct KindInput {
    pub kind: RecordKind,
    pub parent: Option<RecordId>,
}

/// Where a reference leads from a place.
pub(crate) enum Found {
    One(InstId),
    /// from outside the loops round it: an item per iteration
    List(Vec<Found>),
}

/// Whether each block of the kind says what it is in plan (8.3).
fn says_plan(schema: &KindSchema) -> bool {
    schema.params.iter().any(|p| &*p.name == "plan")
}

impl Run<'_> {
    // ---- Inputs ----

    fn live(&self, id: RecordId) -> Option<&Record> {
        self.doc.records.get(&id).filter(|r| !r.deleted)
    }

    /// The statements of a body, in order. Several `Else` children of one `If` read as one arm, in order (2.6).
    fn statements(&self, body: BodyRef) -> Vec<RecordId> {
        let below = |of: Option<RecordId>| self.doc.children(of).iter().copied().filter(|r| self.live(*r).is_some());
        let is_else = |r: &RecordId| self.live(*r).is_some_and(|r| r.kind == RecordKind::Else);
        match body {
            BodyRef::File => below(None).collect(),
            BodyRef::Of(r) => below(Some(r)).filter(|c| !is_else(c)).collect(),
            BodyRef::Else(r) => below(Some(r)).filter(is_else).flat_map(|e| below(Some(e))).collect(),
        }
    }

    pub fn input(&self, q: &Query) -> Out {
        match q {
            Query::Field(r, key) => {
                let text = self.live(*r).and_then(|r| text_of(r, key));
                out::<Option<Sym>>(text.map(sym))
            }
            Query::FieldNames(r) => {
                let fields = self.live(*r).map(|r| &r.fields).into_iter().flatten();
                out::<Vec<Sym>>(fields.filter(|(_, f)| f.value.is_some()).map(|(k, _)| k.clone()).collect())
            }
            Query::Name(r) => out::<Option<Sym>>(self.live(*r).and_then(|r| r.name.clone())),
            Query::KindOf(r) => {
                let found = self.live(*r);
                let text = found.map(|r| (r.kind.to_text(), r.parent));
                let value: Option<KindInput> =
                    found.map(|r| KindInput { kind: r.kind.clone(), parent: r.parent });
                self.printed(value, &text)
            }
            Query::Children(body) => out::<Vec<RecordId>>(self.statements(*body)),
            Query::Scope(scope) => {
                let table = self.checker.names.table(*scope);
                out::<BTreeMap<Sym, Vec<RecordId>>>((*table).clone())
            }
            Query::Defaults(body, kind) => {
                let all = self.statements(*body);
                let fits = |r: &RecordId| {
                    self.live(*r).is_some_and(|r| matches!(&r.kind, RecordKind::Defaults(k) if k == kind))
                };
                out::<Vec<RecordId>>(all.into_iter().filter(fits).collect())
            }
            Query::Contains(r) => {
                let all = self.doc.visible_subtree(*r);
                let kinds: BTreeSet<KindRef> = all
                    .iter()
                    .filter_map(|r| match &self.live(*r)?.kind {
                        RecordKind::Block(k) => Some(k.clone()),
                        RecordKind::Group => Some(KindRef::Builtin("group".into())),
                        _ => None,
                    })
                    .collect();
                out::<BTreeSet<KindRef>>(kinds)
            }
            Query::DefaultsReach(r) => out::<bool>(self.stops_at_boundary(*r)),
            Query::Imperial => out::<bool>(self.all_imperial()),
            Query::Known(r) => out::<bool>(self.doc.records.contains_key(r)),
            Query::Units => {
                let is_document = |r: &&Record| r.kind == RecordKind::Block(KindRef::Builtin("document".into()));
                let all = self.statements(BodyRef::File);
                let texts: Vec<Option<Sym>> = all
                    .into_iter()
                    .filter_map(|r| self.live(r))
                    .filter(is_document)
                    .map(|r| text_of(r, "units").map(sym))
                    .collect();
                out::<Vec<Option<Sym>>>(texts)
            }
            // `seq` counts every change, also one that says nothing new; a message that searches the document reads its
            // records.
            _ => {
                let records: Vec<&Record> = self.doc.records.values().collect();
                self.printed((), &(records, self.doc.order.iter().collect::<Vec<_>>()))
            }
        }
    }

    /// A value that does not serialise, with the fingerprint of what stands for it.
    fn printed<T: Send + Sync + 'static>(&self, value: T, print: &impl Serialize) -> Out {
        Out::with_print(Arc::new(value), print)
    }

    pub fn field(&self, r: RecordId, key: &str) -> Eval<Option<Sym>> {
        Ok((*self.get::<Option<Sym>>(Query::Field(r, key.into()))?).clone())
    }

    /// The id of a record that a fix makes. It follows from what the fix is about, so that two fixes that make the same record
    /// make it once; and it is of no record that was made and deleted, because such an id cannot be used again (10.2).
    pub fn new_id(&self, about: &[&[u8]]) -> Eval<RecordId> {
        let mut parts = about.to_vec();
        loop {
            let id = crate::lang::bare::derived(&parts);
            if !*self.get::<bool>(Query::Known(id))? {
                return Ok(id);
            }
            parts.push(b"again");
        }
    }

    /// A record's kind; None for one that is deleted or never arrived.
    pub fn kind_input(&self, r: RecordId) -> Eval<Option<RecordKind>> {
        let found = self.get::<Option<KindInput>>(Query::KindOf(r))?;
        Ok(found.as_ref().as_ref().map(|k| k.kind.clone()))
    }

    // ---- Places ----

    pub fn node(&self, id: InstId) -> Option<Arc<Node>> {
        if let Some(n) = self.nodes.borrow().get(&id) {
            return Some(n.clone());
        }
        (id == self.root).then(|| self.keep(Node { id, up: None, depth: 0 }))
    }

    /// The place, or a diagnostic that says the program asked for one that was never made.
    pub fn at(&self, id: InstId) -> Eval<Arc<Node>> {
        self.node(id).ok_or_else(|| self.internal("this names an instance that does not exist".into()))
    }

    fn keep(&self, node: Node) -> Arc<Node> {
        let id = node.id;
        self.nodes.borrow_mut().entry(id).or_insert_with(|| Arc::new(node)).clone()
    }

    fn step(&self, from: &Arc<Node>, step: PathStep) -> Arc<Node> {
        self.keep(from.below(step))
    }

    /// The nearest block or group at or round a place.
    pub fn block_of(&self, id: InstId) -> Option<InstId> {
        let node = self.node(id)?;
        let found = node.outward().find(|n| n.is_block()).map(|n| n.id);
        found
    }

    /// The nearest record at or round a place: a generated block has none, and the one that made it answers for it.
    pub fn record_of(&self, id: InstId) -> Option<RecordId> {
        let node = self.node(id)?;
        let found = node.outward().find_map(|n| match n.step()? {
            PathStep::Record(r) | PathStep::Iter(r, _) | PathStep::Arm(r, _) => Some(*r),
            PathStep::Child(_) => None,
        });
        found
    }

    /// The record that is the block, and not one that generated it.
    pub fn own_record(&self, id: InstId) -> Option<RecordId> {
        match self.node(id)?.step()? {
            PathStep::Record(r) => Some(*r),
            _ => None,
        }
    }

    /// The block, group or defined instance that a block stands in.
    pub fn parent_of(&self, id: InstId) -> Option<InstId> {
        let node = self.node(id)?;
        let found = node.parent()?.outward().find(|n| n.is_block()).map(|n| n.id);
        found
    }

    /// The kind of an instance.
    pub fn kind_of(&self, id: InstId) -> Eval<KindRef> {
        let node = self.at(id)?;
        match &node.up {
            Some((_, PathStep::Record(r))) => match self.kind_input(*r)? {
                Some(RecordKind::Block(k)) => Ok(k),
                Some(RecordKind::Group) => Ok(KindRef::Builtin("group".into())),
                _ => Err(self.internal("this instance is of no block".into())),
            },
            Some((parent, PathStep::Child(key))) => Ok(self.child_spec(parent.id, key)?.kind),
            _ => Err(self.internal("this place is no block".into())),
        }
    }

    fn child_spec(&self, parent: InstId, key: &str) -> Eval<ChildSpec> {
        let all = self.get::<Vec<ChildSpec>>(Query::Expand(parent))?;
        let found = all.iter().find(|c| &*c.key == key).cloned();
        found.ok_or_else(|| self.internal(format!("no child `{key}` was generated")))
    }

    /// The field of a generated block, which its generator gave as an expression.
    pub fn child_field(&self, id: InstId, key: &str) -> Eval<Option<Expr>> {
        let node = self.at(id)?;
        match &node.up {
            Some((parent, PathStep::Child(child))) => {
                Ok(self.child_spec(parent.id, child)?.fields.get(key).cloned())
            }
            _ => Ok(None),
        }
    }

    /// The body whose statements stand at a place: that of the file, of a group, of a definition for each of its instances, of
    /// an iteration or an arm. None in a block of a built-in kind.
    pub fn body_at(&self, node: &Node) -> Eval<Option<BodyRef>> {
        Ok(match &node.up {
            None => Some(BodyRef::File),
            Some((_, PathStep::Iter(r, _) | PathStep::Arm(r, true))) => Some(BodyRef::Of(*r)),
            Some((_, PathStep::Arm(r, false))) => Some(BodyRef::Else(*r)),
            Some((_, PathStep::Record(r))) => match self.kind_input(*r)? {
                Some(RecordKind::Group | RecordKind::Section(_)) => Some(BodyRef::Of(*r)),
                Some(RecordKind::Block(KindRef::Defined(def))) => Some(BodyRef::Of(def)),
                _ => None,
            },
            Some((parent, PathStep::Child(key))) => match self.child_spec(parent.id, key)?.kind {
                KindRef::Defined(def) => Some(BodyRef::Of(def)),
                KindRef::Builtin(_) => None,
            },
        })
    }

    /// The definition that a block is an instance of.
    pub fn defined_by(&self, id: InstId) -> Eval<Option<RecordId>> {
        Ok(match self.kind_of(id)? {
            KindRef::Defined(def) => Some(def),
            KindRef::Builtin(_) => None,
        })
    }

    /// A block that is made of others, a group or an instance of a definition: its extent is theirs (4.3).
    pub fn is_composed(&self, id: InstId) -> Eval<bool> {
        Ok(match self.kind_of(id)? {
            KindRef::Defined(_) => true,
            KindRef::Builtin(k) => &*k == "group",
        })
    }

    /// The implementation of an instance's kind. A mistake in the name of the kind has been reported by `Check`.
    pub fn behaviour(&self, id: InstId) -> Eval<Arc<dyn BlockKind>> {
        let kind = self.kind_of(id)?;
        match &kind {
            KindRef::Builtin(name) => {
                if let Some(k) = self.cat.kinds.get(name) {
                    return Ok(k.clone());
                }
                if let Some(r) = self.own_record(id) {
                    self.no_mistake(r, None)?;
                }
                Err(self.internal(format!("the catalogue has no kind `{name}`")))
            }
            KindRef::Defined(def) => {
                if let Some(r) = self.own_record(id) {
                    self.no_mistake(r, None)?;
                }
                Ok(self.definition(*def)?)
            }
        }
    }

    pub fn schema(&self, id: InstId) -> Eval<KindSchema> {
        Ok(self.behaviour(id)?.schema().clone())
    }

    pub fn is_kind(&self, id: InstId, kind: &str) -> Eval<bool> {
        Ok(matches!(self.kind_of(id)?, KindRef::Builtin(k) if &*k == kind))
    }

    /// The name of the kind for a message about a failure, read outside every query.
    pub fn kind_said(&self, id: InstId) -> Option<Sym> {
        let record = self.record_of(self.block_of(id)?)?;
        match &self.doc.records.get(&record)?.kind {
            RecordKind::Block(KindRef::Builtin(k)) => Some(k.clone()),
            RecordKind::Block(KindRef::Defined(d)) => Some(self.label(*d).into()),
            RecordKind::Group => Some("group".into()),
            _ => None,
        }
    }

    /// The schema of an instance's kind, read outside every query, for a message about what is known already.
    pub fn schema_said(&self, id: InstId) -> Option<KindSchema> {
        let kind = match self.node(id)?.up.as_ref()? {
            (_, PathStep::Record(r)) => match &self.doc.records.get(r)?.kind {
                RecordKind::Block(k) => k.clone(),
                _ => KindRef::Builtin("group".into()),
            },
            (parent, PathStep::Child(key)) => {
                let all = self.known::<Vec<ChildSpec>>(&Query::Expand(parent.id))?.ok()?;
                all.iter().find(|c| c.key == *key)?.kind.clone()
            }
            _ => return None,
        };
        match kind {
            KindRef::Builtin(k) => self.cat.kinds.get(&k).map(|k| k.schema().clone()),
            KindRef::Defined(d) => {
                self.known::<crate::kinds::defined::DefinedKind>(&Query::Definition(d))?.ok().map(|k| k.schema().clone())
            }
        }
    }

    // ---- Instances ----

    /// The blocks and groups directly in a place, those of its loops and conditions included, in document order, and the
    /// blocks that its kind generates.
    pub fn instances_in(&self, id: InstId) -> Eval<Out> {
        let node = self.at(id)?;
        let mut found: Vec<InstId> = Vec::new();
        if let Some(body) = self.body_at(&node)? {
            if let (true, BodyRef::Of(def)) = (node.is_block(), body) {
                self.expands(id, def)?;
            }
            for r in self.get::<Vec<RecordId>>(Query::Children(body))?.iter() {
                match self.kind_input(*r)? {
                    Some(RecordKind::Block(_) | RecordKind::Group) => {
                        self.enter(&node, PathStep::Record(*r), *r, &mut found)?;
                    }
                    Some(RecordKind::For) => match self.control(node.id, *r) {
                        Ok(c) => {
                            let Control::Loop(items) = &*c else { continue };
                            for i in 0..items.len() as i64 {
                                self.enter(&node, PathStep::Iter(*r, i), *r, &mut found)?;
                            }
                        }
                        // The mistake is reported where the range is; the loop makes nothing.
                        Err(_) => continue,
                    },
                    Some(RecordKind::If) => match self.control(node.id, *r) {
                        Ok(c) => {
                            let Control::Arm(taken) = &*c else { continue };
                            self.enter(&node, PathStep::Arm(*r, *taken), *r, &mut found)?;
                        }
                        Err(_) => continue,
                    },
                    _ => {}
                }
            }
        }
        if node.is_block() {
            for key in self.generated(id)? {
                let r = self.record_of(id).unwrap_or(RecordId::NIL);
                self.enter(&node, PathStep::Child(key), r, &mut found)?;
            }
        }
        Ok(out::<Vec<InstId>>(found))
    }

    /// Adds what one step from a place leads to: a block, or the blocks of an iteration or an arm.
    fn enter(&self, from: &Arc<Node>, step: PathStep, by: RecordId, found: &mut Vec<InstId>) -> Eval<()> {
        if from.depth >= self.limits.nesting {
            let mut d = diag(
                codes::E_DEPTH,
                format!("this stands more than {} statements deep", self.limits.nesting),
            );
            d.at = Some(Loc { record: by, field: None, tokens: None });
            self.emit(d);
            return Ok(());
        }
        let node = self.step(from, step);
        if node.is_block() {
            found.push(node.id);
        } else {
            found.extend(self.get::<Vec<InstId>>(Query::Instances(node.id))?.iter());
        }
        if found.len() > self.limits.instances {
            return Err(self.too_many(by));
        }
        Ok(())
    }

    /// `E-INSTANCE-LIMIT`, "naming the record that hit it" (3.3).
    pub fn too_many(&self, by: RecordId) -> Blocked {
        self.emit(self.limit_diag(by))
    }

    pub fn limit_diag(&self, by: RecordId) -> Diag {
        let mut d = diag(
            codes::E_INSTANCE_LIMIT,
            format!("the document has more than {} instances", self.limits.instances),
        );
        d.at = Some(Loc { record: by, field: None, tokens: None });
        d
    }

    /// The keys of the blocks that a block generates. A kind that lists none in its schema is not asked.
    fn generated(&self, id: InstId) -> Eval<Vec<Sym>> {
        let KindRef::Builtin(kind) = self.kind_of(id)? else {
            return Ok(Vec::new());
        };
        let lists = self.cat.kinds.get(&kind).is_some_and(|k| !k.schema().generates.is_empty());
        if !lists {
            return Ok(Vec::new());
        }
        // A block that cannot say what it generates is blocked by the same mistake; there is nothing below it.
        match self.get::<Vec<ChildSpec>>(Query::Expand(id)) {
            Ok(all) => Ok(all.iter().map(|c| c.key.clone()).collect()),
            Err(_) => Ok(Vec::new()),
        }
    }

    pub fn expand(&self, id: InstId) -> Eval<Out> {
        let kind = self.behaviour(id)?;
        let mut all = kind.expand(&mut Cx::new(self, id))?;
        all.iter_mut().flat_map(|c| c.fields.values_mut()).for_each(read_words);
        let mut seen = BTreeSet::new();
        for c in &all {
            let listed = kind.schema().generates.iter().any(|(key, k)| *key == c.key && *k == c.kind);
            if !listed || !seen.insert(c.key.clone()) {
                let name = &kind.schema().name;
                return Err(self.internal(format!(
                    "the kind `{name}` generates `{}`, which its schema does not list once",
                    c.key
                )));
            }
        }
        Ok(out::<Vec<ChildSpec>>(all))
    }

    pub fn control(&self, at: InstId, r: RecordId) -> Eval<Arc<Control>> {
        self.get::<Control>(Query::Control(at, r))
    }

    /// The range of a loop or the condition of an `if`, evaluated where the statement stands.
    pub fn eval_control(&self, at: InstId, r: RecordId) -> Eval<Out> {
        self.control_in(at, r, None).map(out)
    }

    /// The same, in a `symbol` section that is drawn for a view.
    pub fn control_in(&self, at: InstId, r: RecordId, view: Option<&ViewCx>) -> Eval<Control> {
        if self.kind_input(r)? == Some(RecordKind::If) {
            let taken = self.value_in(at, None, r, keys::COND, view)?;
            return match taken {
                Some(Value::Bool(b)) => Ok(Control::Arm(b)),
                _ => Err(self.at_field(r, keys::COND, codes::E_TYPE, "an `if` needs a condition".into())),
            };
        }
        let most = self.limits.iterations;
        let too_long = |n: u64| {
            let message = format!("this loop runs {n} times, and a loop may run {most} times at most");
            self.at_field(r, keys::IN, codes::E_INSTANCE_LIMIT, message)
        };
        let items = match self.value_in(at, None, r, keys::IN, view)? {
            Some(Value::Range(a, b)) => {
                let n = if b > a { b.abs_diff(a) } else { 0 };
                if n > most as u64 {
                    return Err(too_long(n));
                }
                (a..b).map(Value::Int).collect()
            }
            Some(Value::List(v)) if v.len() > most => return Err(too_long(v.len() as u64)),
            Some(Value::List(v)) => v.to_vec(),
            _ => {
                let message = "a `for` runs over a range or a list".into();
                return Err(self.at_field(r, keys::IN, codes::E_TYPE, message));
            }
        };
        Ok(Control::Loop(items))
    }

    pub fn at_field(&self, r: RecordId, key: &str, code: &'static str, message: String) -> Blocked {
        let mut d = diag(code, message);
        d.at = Some(Loc { record: r, field: Some(key.into()), tokens: None });
        self.emit(d)
    }

    // ---- References ----

    /// The instance of a record that is meant from a place (3.1 rule 1): "the instance that shares the longest
    /// instantiation-path prefix with the referrer". What stands in a definition is looked for in the nearest instance of it
    /// that the referrer is or stands in. The indices are for the inmost loops round the target. A block that
    /// does not exist because of a false condition or an index out of range is `E-REF-ABSENT`; `fail` places it. The number
    /// is that of the indices used: any more are for the list that the block may be.
    pub fn locate(
        &self,
        from: &Arc<Node>,
        target: RecordId,
        given: &[i64],
        fail: &dyn Fn(&'static str, String) -> Blocked,
    ) -> Eval<(Found, usize)> {
        // The statements round the target, outermost first, without the `else`s, which their `if`s stand for.
        let mut way: Vec<(RecordId, RecordKind, bool)> = Vec::new();
        let mut next = Some(target);
        let mut arm = true;
        let mut home = None;
        while let Some(r) = next {
            let found = self.get::<Option<KindInput>>(Query::KindOf(r))?;
            let Some(k) = found.as_ref().as_ref().filter(|_| way.len() <= self.doc.records.len()) else {
                return Err(fail(codes::E_REF_DANGLING, "this names something that is no longer there".into()));
            };
            if k.kind == RecordKind::Define {
                home = Some(r);
                break;
            }
            if k.kind == RecordKind::Else {
                arm = false;
            } else {
                way.push((r, k.kind.clone(), arm));
                arm = true;
            }
            next = k.parent;
        }
        way.reverse();
        // How far the referrer stands on that way.
        let mut own: Vec<&Arc<Node>> = Vec::new();
        let mut inside = home.is_none();
        for n in from.outward() {
            own.push(n);
            if home.is_some() && self.body_at(n)? == home.map(BodyRef::Of) {
                inside = true;
                break;
            }
        }
        if !inside {
            let message = "this stands in a definition: only through one of its blocks can it be named from here";
            return Err(fail(codes::E_REF_DANGLING, message.into()));
        }
        own.reverse();
        let mut shared = 0;
        let mut at = own.first().map_or_else(|| from.clone(), |n| (*n).clone());
        for (node, (r, _, arm)) in own.iter().skip(1).zip(&way) {
            let same = match node.step() {
                Some(PathStep::Record(x)) => x == r && *x != target,
                Some(PathStep::Iter(x, _)) => x == r,
                Some(PathStep::Arm(x, taken)) => x == r && taken == arm,
                _ => false,
            };
            if !same {
                break;
            }
            shared += 1;
            at = (*node).clone();
        }
        // The loops round the target inside its own body: those that indices can name.
        let body = way.iter().rposition(|(r, k, _)| *k == RecordKind::Group && *r != target).map_or(0, |i| i + 1);
        let loops: Vec<usize> = (body..way.len()).filter(|i| way.get(*i).is_some_and(|w| w.1 == RecordKind::For)).collect();
        let given = given.get(..loops.len()).unwrap_or(given);
        let indexed: BTreeMap<usize, i64> = loops.iter().rev().zip(given.iter().rev()).map(|(l, i)| (*l, *i)).collect();
        let start = indexed.keys().next().copied().unwrap_or(way.len()).min(shared);
        // Step back to before the first loop that has an index.
        for _ in start..shared {
            if let Some(p) = at.parent().cloned() {
                at = p;
            }
        }
        let found = self.descend(at, way.get(start..).unwrap_or(&[]), start, &indexed, fail)?;
        Ok((found, indexed.len()))
    }

    /// The place at or round `from` in whose body a `let`, a `param` or a loop variable is declared.
    pub fn declared_in(&self, from: &Arc<Node>, r: RecordId) -> Eval<Option<Arc<Node>>> {
        let found = self.get::<Option<KindInput>>(Query::KindOf(r))?;
        let Some(input) = &*found else {
            return Ok(None);
        };
        let body = match input.parent {
            None => BodyRef::File,
            Some(p) => match &*self.get::<Option<KindInput>>(Query::KindOf(p))? {
                Some(KindInput { kind: RecordKind::Else, parent: Some(of) }) => BodyRef::Else(*of),
                _ => BodyRef::Of(p),
            },
        };
        for n in from.outward() {
            if self.body_at(n)? == Some(body) {
                return Ok(Some(n.clone()));
            }
        }
        Ok(None)
    }

    fn descend(
        &self,
        at: Arc<Node>,
        way: &[(RecordId, RecordKind, bool)],
        place: usize,
        indexed: &BTreeMap<usize, i64>,
        fail: &dyn Fn(&'static str, String) -> Blocked,
    ) -> Eval<Found> {
        let Some(((r, kind, arm), rest)) = way.split_first() else {
            return Ok(Found::One(at.id));
        };
        match kind {
            RecordKind::Block(_) | RecordKind::Group => {
                let node = self.step(&at, PathStep::Record(*r));
                self.descend(node, rest, place + 1, indexed, fail)
            }
            RecordKind::If => match &*self.control(at.id, *r)? {
                Control::Arm(taken) if taken == arm => {
                    let node = self.step(&at, PathStep::Arm(*r, *arm));
                    self.descend(node, rest, place + 1, indexed, fail)
                }
                _ => {
                    let message = "this does not exist here: the condition round it is not met".into();
                    Err(fail(codes::E_REF_ABSENT, message))
                }
            },
            RecordKind::For => {
                let control = self.control(at.id, *r)?;
                let Control::Loop(items) = &*control else {
                    return Err(self.internal("a loop has no range".into()));
                };
                let n = items.len() as i64;
                let into = |i: i64| {
                    let node = self.step(&at, PathStep::Iter(*r, i));
                    self.descend(node, rest, place + 1, indexed, fail)
                };
                match indexed.get(&place) {
                    Some(i) if (0..n).contains(i) => into(*i),
                    Some(i) => Err(fail(
                        codes::E_REF_ABSENT,
                        format!("there is no number {i}: the loop makes {n}, counted from 0"),
                    )),
                    None => Ok(Found::List((0..n).map(into).collect::<Eval<_>>()?)),
                }
            }
            _ => Err(fail(codes::E_REF_DANGLING, "this stands in no body that is evaluated".into())),
        }
    }

    // ---- Finding other blocks (3.2) ----

    fn admits(&self, sought: &Sought, kind: &KindRef) -> bool {
        if sought.kind.as_ref().is_some_and(|k| k != kind) {
            return false;
        }
        let defined;
        let schema = match kind {
            KindRef::Builtin(name) => self.cat.kinds.get(name).map(|k| k.schema()),
            KindRef::Defined(def) => {
                defined = self.definition(*def).ok();
                defined.as_ref().map(|k| k.schema())
            }
        };
        let Some(schema) = schema else { return false };
        let flags = &schema.flags;
        let has = |flag: &str| match flag {
            "physical" => flags.physical,
            "site" => flags.site,
            "annotation" => flags.annotation,
            "may_be_empty" => flags.may_be_empty,
            "gross" => flags.gross,
            "plan_above" => flags.plan_above,
            "covers" => flags.covers != Covers::No,
            // A kind with the parameter `plan` leaves it to each block: `Run::instances` asks them.
            "encloses" => flags.plan == PlanRole::Encloses || says_plan(schema),
            "bounds" => flags.plan == PlanRole::Bounds || says_plan(schema),
            _ => false,
        };
        sought.class.as_ref().is_none_or(|c| *c == schema.class)
            && sought.flag.as_ref().is_none_or(|f| has(f))
    }

    /// Whether a block of this kind, or one that its kind can generate, is sought.
    fn leads_to(&self, sought: &Sought, kind: &KindRef, seen: &mut BTreeSet<KindRef>) -> bool {
        if self.admits(sought, kind) {
            return true;
        }
        if !seen.insert(kind.clone()) {
            return false;
        }
        match kind {
            KindRef::Builtin(name) => {
                let schema = self.cat.kinds.get(name).map(|k| k.schema());
                schema.is_some_and(|s| s.generates.iter().any(|(_, k)| self.leads_to(sought, k, seen)))
            }
            // "Of a definition that can produce one" (3.2).
            KindRef::Defined(def) => {
                let inside = self.get::<BTreeSet<KindRef>>(Query::Contains(*def));
                inside.is_ok_and(|all| all.iter().any(|k| self.leads_to(sought, k, seen)))
            }
        }
    }

    /// Every instance that is sought, in document order. Loops and conditions are run, and kinds asked what they generate,
    /// only where the source says that a sought block can come of it.
    pub fn find(&self, sought: &Sought) -> Eval<Out> {
        let mut found = Vec::new();
        let root = self.at(self.root)?;
        self.find_in(&root, sought, &mut found)?;
        Ok(out::<Vec<InstId>>(found))
    }

    fn find_in(&self, node: &Arc<Node>, sought: &Sought, found: &mut Vec<InstId>) -> Eval<()> {
        let Some(body) = self.body_at(node)?.filter(|_| node.depth < self.limits.nesting) else {
            return Ok(());
        };
        for r in self.get::<Vec<RecordId>>(Query::Children(body))?.iter() {
            let Some(kind) = self.kind_input(*r)? else { continue };
            let may = |kinds: &BTreeSet<KindRef>| {
                kinds.iter().any(|k| self.leads_to(sought, k, &mut BTreeSet::new()))
            };
            match kind {
                RecordKind::Block(k) => {
                    let inst = self.step(node, PathStep::Record(*r));
                    self.find_generated(&inst, &k, sought, found)?;
                }
                RecordKind::Group => {
                    let inst = self.step(node, PathStep::Record(*r));
                    if self.admits(sought, &KindRef::Builtin("group".into())) {
                        found.push(inst.id);
                    }
                    if may(&*self.get::<BTreeSet<KindRef>>(Query::Contains(*r))?) {
                        self.find_in(&inst, sought, found)?;
                    }
                }
                RecordKind::For | RecordKind::If => {
                    if !may(&*self.get::<BTreeSet<KindRef>>(Query::Contains(*r))?) {
                        continue;
                    }
                    match self.control(node.id, *r).as_deref() {
                        Ok(Control::Loop(items)) => {
                            for i in 0..items.len() as i64 {
                                self.find_in(&self.step(node, PathStep::Iter(*r, i)), sought, found)?;
                            }
                        }
                        Ok(Control::Arm(taken)) => {
                            self.find_in(&self.step(node, PathStep::Arm(*r, *taken)), sought, found)?;
                        }
                        Err(_) => {}
                    }
                }
                _ => {}
            }
            if found.len() > self.limits.instances {
                return Err(self.too_many(*r));
            }
        }
        Ok(())
    }

    fn find_generated(&self, inst: &Arc<Node>, kind: &KindRef, sought: &Sought, found: &mut Vec<InstId>) -> Eval<()> {
        if self.admits(sought, kind) {
            found.push(inst.id);
        }
        let name = match kind {
            KindRef::Builtin(name) => name,
            KindRef::Defined(def) => {
                let inside = self.get::<BTreeSet<KindRef>>(Query::Contains(*def))?;
                let below = inside.iter().any(|k| self.leads_to(sought, k, &mut BTreeSet::new()));
                // One that contains itself makes nothing.
                if below && self.expands(inst.id, *def).is_ok() {
                    self.find_in(inst, sought, found)?;
                }
                return Ok(());
            }
        };
        let Some(schema) = self.cat.kinds.get(name).map(|k| k.schema()) else {
            return Ok(());
        };
        let below = schema.generates.iter().any(|(_, k)| self.leads_to(sought, k, &mut BTreeSet::new()));
        if !below || inst.depth >= self.limits.nesting {
            return Ok(());
        }
        if let Ok(all) = self.get::<Vec<ChildSpec>>(Query::Expand(inst.id)) {
            for c in all.iter() {
                let child = self.step(inst, PathStep::Child(c.key.clone()));
                self.find_generated(&child, &c.kind, sought, found)?;
            }
        }
        Ok(())
    }

    // ---- Names for people, read outside every query ----

    /// What each statement is called in a printed path: its name, or `window#3` for "the third unnamed window of a body"
    /// (2.6).
    fn labels(&self) -> Rc<BTreeMap<RecordId, String>> {
        if let Some(known) = &*self.labels.borrow() {
            return known.clone();
        }
        let mut labels = BTreeMap::new();
        let mut counts: BTreeMap<(Option<RecordId>, Sym), u32> = BTreeMap::new();
        for id in crate::lang::check::live(self.doc) {
            let Some(r) = self.doc.records.get(&id) else { continue };
            let word: Sym = match &r.kind {
                RecordKind::Block(KindRef::Builtin(k)) => k.clone(),
                RecordKind::Block(KindRef::Defined(d)) => {
                    let name = self.doc.records.get(d).and_then(|r| r.name.clone());
                    name.unwrap_or_else(|| "defined".into())
                }
                other => other.to_text().split(':').next().unwrap_or("").into(),
            };
            let label = match &r.name {
                Some(n) => n.to_string(),
                None => {
                    let body = self.checker.names.body_of(r.parent);
                    let n = counts.entry((body, word.clone())).or_insert(0);
                    *n += 1;
                    format!("{word}#{n}")
                }
            };
            labels.insert(id, label);
        }
        let labels = Rc::new(labels);
        *self.labels.borrow_mut() = Some(labels.clone());
        labels
    }

    /// A record in a message. A query must not read a name only to say it, or a new name would run it again; so what
    /// stands here is a mark, and [`Run::spell`] puts the name in its place when the model is assembled.
    pub fn label(&self, r: RecordId) -> String {
        format!("{MARK}{:032x}", r.0)
    }

    /// A message with the names in it.
    pub fn spell(&self, text: &str) -> String {
        let mut parts = text.split(MARK);
        let mut out = parts.next().unwrap_or("").to_string();
        let labels = self.labels();
        for part in parts {
            let (id, rest) = part.split_at_checked(32).unwrap_or(("", part));
            let id = u128::from_str_radix(id, 16).map(RecordId);
            let label = id.ok().and_then(|id| labels.get(&id).cloned());
            out.push_str(label.as_deref().unwrap_or("something deleted"));
            out.push_str(rest);
        }
        out
    }

    /// The place that a statement leads to from another.
    pub fn step_to(&self, from: InstId, r: RecordId) -> Eval<InstId> {
        Ok(self.step(&self.at(from)?, PathStep::Record(r)).id)
    }

    /// The place inside one iteration of a loop, or in an arm of a condition.
    pub fn step_in(&self, from: InstId, step: PathStep) -> Eval<InstId> {
        Ok(self.step(&self.at(from)?, step).id)
    }

    pub fn children_of(&self, id: InstId) -> Eval<Arc<Vec<InstId>>> {
        self.get::<Vec<InstId>>(Query::Instances(id))
    }

    /// The printed path of an instance: `d1.front`, `row.post[2]`.
    pub fn path_of(&self, id: InstId) -> String {
        let Some(node) = self.node(id) else {
            return "an unknown instance".into();
        };
        let mut way: Vec<&Arc<Node>> = node.outward().collect();
        way.reverse();
        let mut path = String::new();
        let mut indices = String::new();
        for n in way {
            let word = match n.step() {
                Some(PathStep::Record(r)) => self.label(*r) + &std::mem::take(&mut indices),
                Some(PathStep::Child(key)) => key.to_string(),
                Some(PathStep::Iter(_, i)) => {
                    indices.push_str(&format!("[{i}]"));
                    continue;
                }
                _ => continue,
            };
            if !path.is_empty() {
                path.push('.');
            }
            path.push_str(&word);
        }
        path
    }

    /// The query in words: `` `Shell` of `tower.cap` ``.
    pub fn describe(&self, q: &Query) -> String {
        let of = self.subject(q);
        let arg = match q {
            Query::Field(_, k) | Query::Source(_, k) | Query::Param(_, k) | Query::Anchor(_, k) | Query::ParamPart(_, k, _) => {
                format!(".{}", self.said_key(k))
            }
            _ => String::new(),
        };
        if of.is_empty() {
            format!("`{}`", q.name())
        } else {
            format!("`{}` of `{of}{arg}`", q.name())
        }
    }

    fn subject(&self, q: &Query) -> String {
        match (q, q.inst(), q.record()) {
            (Query::Let(..) | Query::Require(..) | Query::Control(..), Some(i), Some(r)) => {
                let path = self.path_of(i);
                let dot = if path.is_empty() { "" } else { "." };
                format!("{path}{dot}{}", self.label(r))
            }
            (_, Some(i), _) => self.path_of(i),
            (_, None, Some(r)) => self.label(r),
            _ => String::new(),
        }
    }

    /// `Param(tower.cap.size)`: what a test compares.
    pub fn compact(&self, q: &Query) -> String {
        let of = self.subject(q);
        let arg = match q {
            Query::Field(_, k) | Query::Source(_, k) | Query::Param(_, k) | Query::Anchor(_, k) => format!(".{}", self.said_key(k)),
            Query::ParamPart(_, k, i) => format!(".{}.{i}", self.said_key(k)),
            Query::Output(_, g, _) => format!(".{g}"),
            Query::TopSeg(_, i) => format!(".{i}"),
            Query::Find(s) => {
                let kind = s.kind.as_ref().map(|k| match k {
                    KindRef::Builtin(k) => k.to_string(),
                    KindRef::Defined(r) => self.label(*r),
                });
                let word = |w: &Option<Sym>| w.as_ref().map(|w| w.to_string());
                [kind, word(&s.class), word(&s.flag)].into_iter().flatten().collect::<Vec<_>>().join(" ")
            }
            Query::Soffit(_, under) => format!(" over {}", self.path_of(*under)),
            Query::SoffitSeg(_, under, i) => format!(" over {}.{i}", self.path_of(*under)),
            _ => String::new(),
        };
        self.spell(&format!("{}({of}{arg})", q.name()))
    }

    /// The query as a value that an author wrote or can read, for the names on a cycle.
    pub fn value_name(&self, q: &Query) -> Option<String> {
        let member = |i: &InstId, name: &str| {
            // A parameter of a definition goes by its id, whichever way it was asked for.
            let own = || {
                let RecordKind::Block(KindRef::Defined(d)) = &self.doc.records.get(&self.own_record(*i)?)?.kind else {
                    return None;
                };
                let kind = self.known::<crate::kinds::defined::DefinedKind>(&Query::Definition(*d))?.ok()?;
                kind.param(name).map(|p| self.label(p.id))
            };
            let name = own().unwrap_or_else(|| self.said_key(name));
            Some(format!("{}.{name}", self.path_of(*i)))
        };
        match q {
            Query::Param(i, k) | Query::ParamPart(i, k, _) | Query::Anchor(i, k) => member(i, k),
            Query::Let(_, r) => Some(self.label(*r)),
            Query::Control(_, r) => Some(self.label(*r)),
            Query::Output(i, group, _) => {
                let schema = self.schema_said(*i)?;
                let first = schema.outputs.iter().find(|o| o.group.0 == *group)?;
                member(i, &first.name)
            }
            Query::PlanExtent(i) => member(i, "plan extent"),
            Query::Top(i) | Query::TopSeg(i, _) => member(i, "top"),
            Query::Layout(i) => member(i, "layout"),
            _ => None,
        }
    }

    /// The place or the height of a block, for a cycle that runs through nothing else.
    pub fn place_name(&self, q: &Query) -> Option<String> {
        match q {
            Query::Context(i) | Query::PlanLocal(i) | Query::PlanPlaced(i) | Query::Local(i) | Query::Placed(i) => {
                Some(format!("the place of `{}`", self.path_of(*i)))
            }
            Query::Vertical(i) => Some(format!("the height of `{}`", self.path_of(*i))),
            _ => None,
        }
    }

    /// The field that says where a block is placed.
    pub fn placing_field(&self, q: &Query) -> Option<Loc> {
        self.place_name(q)?;
        let record = self.own_record(q.inst()?)?;
        let fields = &self.doc.records.get(&record)?.fields;
        let key = ["on", "in", "against", "datum", "at"].into_iter().find(|k| fields.contains_key(*k))?;
        Some(Loc { record, field: Some(key.into()), tokens: None })
    }

    /// The field that holds the value of a query.
    pub fn place_of(&self, q: &Query) -> Option<Loc> {
        let (record, key) = match q {
            Query::Param(i, k) | Query::ParamPart(i, k, _) => (self.own_record(*i)?, k.clone()),
            Query::Let(_, r) => {
                let word = match self.doc.records.get(r)?.kind {
                    RecordKind::Param => keys::DEFAULT,
                    _ => keys::VALUE,
                };
                (*r, word.into())
            }
            Query::Control(_, r) => {
                let word = match self.doc.records.get(r)?.kind {
                    RecordKind::If => keys::COND,
                    _ => keys::IN,
                };
                (*r, word.into())
            }
            _ => return None,
        };
        let there = |r: RecordId, key: &str| self.doc.records.get(&r).is_some_and(|r| text_of(r, key).is_some());
        if there(record, &key) {
            return Some(Loc { record, field: Some(key), tokens: None });
        }
        // What the instance does not say, the definition does.
        let id = read_id(&key).filter(|id| there(*id, keys::DEFAULT))?;
        Some(Loc { record: id, field: Some(keys::DEFAULT.into()), tokens: None })
    }

    /// The checked fields of a record.
    pub fn checked(&self, r: RecordId) -> Eval<Arc<Checked>> {
        self.get::<Checked>(Query::Check(r))
    }
}
