//! Work package: foundation. Implements the `Engine` handle of 2.7: the staged query engine with incremental
//! re-evaluation (3.3, 3.4) and blocked values (3.5). The queries run in `run.rs`; what is here is what outlives one
//! evaluation.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::doc::{keys, Applied, Change, Document, Op, StateDigest};
use crate::eval::model::assemble;
use crate::eval::nodes::Node;
use crate::eval::memo::{Memo, Touched};
use crate::eval::query::ViewKey;
use crate::eval::run::Run;
use crate::eval::{Eval, Model, Query};
use crate::ids::{DocId, InstId, RecordId};
use crate::kinds::{Catalog, Symbol2, ViewCx};

/// The limits of 3.3. Each has its own diagnostic, which names the record that hit it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// "a `for` runs at most 100,000 iterations"
    pub iterations: usize,
    /// "instantiation nests at most 64 deep"
    pub nesting: u32,
    /// "a document yields at most 200,000 instances"
    pub instances: usize,
    /// "a chain of queries is at most 512 deep"
    pub chain: u32,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { iterations: 100_000, nesting: 64, instances: 200_000, chain: 512 }
    }
}

/// The stack of the thread an evaluation runs on. The queries nest as deep as the values of a document depend on each
/// other, and each takes several frames of the program.
const STACK: usize = 512 << 20;

/// The query engine. It holds its own copy of the document it evaluates, so that the memo table survives whatever the
/// owner of the authoritative document does (2.7).
pub struct Engine {
    doc: Document,
    catalog: Arc<Catalog>,
    limits: Limits,
    /// what the edits since the last model may have changed; `apply` and `reset` "mark the touched inputs" (3.4)
    touched: Touched,
    memo: Memo,
    nodes: BTreeMap<InstId, Arc<Node>>,
    model: Option<Arc<Model>>,
    ran: Vec<String>,
}

impl Engine {
    /// An engine that holds an empty document. Section 2.7.
    pub fn new(catalog: Arc<Catalog>) -> Engine {
        Engine::with_limits(catalog, Limits::default())
    }

    /// An engine with other limits than those of 3.3, which tests reach sooner.
    pub fn with_limits(catalog: Arc<Catalog>, limits: Limits) -> Engine {
        Engine {
            doc: Document::new(DocId(0)),
            catalog,
            limits,
            touched: Touched::default(),
            memo: Memo::default(),
            nodes: BTreeMap::new(),
            model: None,
            ran: Vec::new(),
        }
    }

    /// The document the engine holds. Section 2.7.
    pub fn document(&self) -> &Document {
        &self.doc
    }

    /// The queries that the last call of [`Engine::model`] ran, in order, such as `Param(tower.cap.size)`. Those that were
    /// only verified, and the inputs, are not among them.
    pub fn ran(&self) -> &[String] {
        &self.ran
    }

    /// Everything that a query of the last model has read, directly or through other queries, by the names that [`Engine::ran`]
    /// uses. None when the model has no such query. With this the read sets of 3.2 can be tested.
    pub fn reads_of(&mut self, query: &str) -> Option<BTreeSet<String>> {
        let memo = std::mem::take(&mut self.memo);
        let nodes = std::mem::take(&mut self.nodes);
        let run = Run::new(&self.doc, &self.catalog, &self.limits, memo, nodes);
        let found = run.reads_of(query);
        (self.memo, self.nodes) = run.finish();
        found
    }

    /// What a block draws in a view in place of its cut and its projection (13.5): `Symbol(inst, view)` of the query table,
    /// over the model as it is now. A `Model` cannot answer this alone, since a symbol depends on the scale and the cut of
    /// each view. It is remembered like any other query. None for a kind that is drawn as it is.
    pub fn symbol(&mut self, inst: InstId, view: &ViewCx) -> Eval<Option<Symbol2>> {
        self.model();
        let memo = std::mem::take(&mut self.memo);
        let nodes = std::mem::take(&mut self.nodes);
        let run = Run::new(&self.doc, &self.catalog, &self.limits, memo, nodes).with_small_stack();
        let found = run.get::<Option<Symbol2>>(Query::Symbol(inst, ViewKey::of(view)));
        self.ran = run.ran();
        (self.memo, self.nodes) = run.finish();
        found.map(|s| (*s).clone())
    }
}

impl Engine {
    /// Makes the held document equal `doc` by input diff: compares records and fields by fingerprint and marks only
    /// the inputs that differ (3.4). Section 2.7.
    ///
    /// The inputs of the records that differ are compared when a model is asked for, and only those that something has read.
    pub fn reset(&mut self, doc: &Document) {
        if self.doc == *doc {
            return;
        }
        self.model = None;
        // The places of the instances are named by the document's id.
        if self.doc.id != doc.id {
            self.memo = Memo::default();
            self.nodes.clear();
            self.touched = Touched::default();
        } else {
            let old = std::mem::replace(&mut self.doc, Document::new(doc.id));
            for (id, r) in &old.records {
                match doc.records.get(id) {
                    Some(new) if new == r => {}
                    Some(new) => {
                        let same = (r.parent, &r.kind, &r.name, r.deleted) == (new.parent, &new.kind, &new.name, new.deleted);
                        if !same || r.fields.get(keys::VAR) != new.fields.get(keys::VAR) {
                            self.touched.reshaped([*id], &old);
                            self.touched.reshaped([*id], doc);
                        }
                        self.touched.records.insert(*id);
                    }
                    None => {
                        self.touched.reshaped([*id], &old);
                        self.touched.records.insert(*id);
                    }
                }
            }
            for id in doc.records.keys().filter(|id| !old.records.contains_key(id)) {
                self.touched.reshaped([*id], doc);
                self.touched.records.insert(*id);
            }
            // The order of statements is kept beside the records.
            for (of, order) in old.order.iter().chain(&doc.order) {
                if old.order.get(of) != doc.order.get(of) && !order.is_empty() {
                    self.touched.reshaped(*of, &old);
                    self.touched.reshaped(*of, doc);
                }
            }
        }
        self.doc = doc.clone();
    }

    /// The same as `reset`, for one change on the held document. Section 2.7.
    pub fn apply(&mut self, change: &Change) -> Applied {
        let mut named: BTreeSet<RecordId> = BTreeSet::new();
        let mut shape = false;
        for op in &change.ops {
            shape |= shapes(op, &mut named);
        }
        // Where a record stood before, only the document from before can say.
        if shape {
            self.touched.reshaped(named.iter().copied(), &self.doc);
        }
        let tracked = self.doc.apply_tracked(change, &mut StateDigest::default());
        if shape {
            self.touched.reshaped(named.into_iter().chain(tracked.records.iter().copied()), &self.doc);
        }
        self.touched.records.extend(tracked.records);
        self.model = None;
        tracked.applied
    }

    /// The evaluated model. Incremental: only what the edits since the last call reach runs again (3.4). Section
    /// 2.7.
    pub fn model(&mut self) -> Arc<Model> {
        if let Some(m) = &self.model {
            self.ran.clear();
            return m.clone();
        }
        let memo = std::mem::take(&mut self.memo);
        let nodes = std::mem::take(&mut self.nodes);
        let (doc, cat, limits) = (&self.doc, &*self.catalog, &self.limits);
        let touched = std::mem::take(&mut self.touched);
        // The table is handed over through a slot, so that it is not lost with a thread that cannot start.
        let slot = std::sync::Mutex::new(Some((memo, nodes)));
        let take = || {
            let mut slot = slot.lock().unwrap_or_else(|e| e.into_inner());
            slot.take().unwrap_or_default()
        };
        let deep = || {
            let (memo, nodes) = take();
            evaluate(Run::new(doc, cat, limits, memo, nodes), &touched)
        };
        let done = std::thread::scope(|s| {
            let thread = std::thread::Builder::new().name("orbit-eval".into()).stack_size(STACK);
            thread.spawn_scoped(s, deep).ok().and_then(|t| t.join().ok())
        });
        // Without a thread the same evaluation runs here, a few queries deep at a time.
        let done = done.unwrap_or_else(|| {
            let (memo, nodes) = take();
            evaluate(Run::new(doc, cat, limits, memo, nodes).with_small_stack(), &touched)
        });
        let Evaluated { model, memo, nodes, ran } = done;
        self.memo = memo;
        self.nodes = nodes;
        self.ran = ran;
        let model = Arc::new(model);
        self.model = Some(model.clone());
        model
    }
}

struct Evaluated {
    model: Model,
    memo: Memo,
    nodes: BTreeMap<InstId, Arc<Node>>,
    ran: Vec<String>,
}

/// Adds the records that an op is about, and tells whether it may change which statements a body has, or their names.
fn shapes(op: &Op, named: &mut BTreeSet<RecordId>) -> bool {
    match op {
        Op::SetField { id, field, .. } => {
            named.insert(*id);
            // The variable of a `for` is a name in its body.
            &**field == keys::VAR
        }
        Op::SetNote { id, .. } => {
            named.insert(*id);
            false
        }
        Op::Guarded { op, .. } => shapes(op, named),
        Op::Insert { id, parent, .. } | Op::Move { id, parent, .. } => {
            named.insert(*id);
            named.extend(parent);
            true
        }
        Op::SetName { id, .. } | Op::Delete { id } | Op::Restore { id } => {
            named.insert(*id);
            true
        }
        Op::Undecodable(_) => false,
    }
}

fn evaluate(run: Run, touched: &Touched) -> Evaluated {
    run.advance(touched);
    let model = assemble(&run);
    let ran = run.ran();
    let (memo, nodes) = run.finish();
    Evaluated { model, memo, nodes, ran }
}
