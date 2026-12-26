//! Work package: foundation. Implements the evaluated `Model` of 2.7. Its other methods stand beside the code they belong
//! to: `scene` in `scene.rs`, `pick` in `pick.rs`, `prove` in `prove/mod.rs`, `drawing` in `draw/view.rs`, `sheets` in
//! `draw/sheet.rs`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::Serialize;

pub use orbit_base::bundle::{EdgeKind, InstFacts, InstState, RelationKind, RoofEdgeRow, RoofRow, StairRow};
use orbit_base::bundle::{AttestRow, FaceRow, KindRow, LineRow, NarrowRow};

use crate::diag::{Diag, DiagId};
use crate::doc::{Document, Op, PathStep, RecordKind};
use crate::eval::body::Removed;
use crate::eval::memo::Id;
use crate::eval::targets::Bonds;
use crate::eval::funcs::{builtin_material, compass_turn};
use crate::eval::nodes::Control;
use crate::eval::param::{is_auto, printed};
use crate::eval::query::{BodyRef, QueryKey};
use crate::eval::run::{Link, Run};
use crate::eval::{Blocked, Engine, Eval, Fingerprint, Query};
use crate::ids::{InstId, KindRef, MaterialId, RecordId, Sym};
use crate::kernel::{Body, Cell};
use crate::kinds::{Catalog, Claim, Covers, DefaultSpec, KindSchema, Presentation, RoofLayout, RoofPart, VoidRole};
use crate::lang::expr::names::{is_function, text_of};
use crate::num::{Aabb, Plane, MIN_FEATURE, T_ON, V3};
use crate::scene::{Hatch, Material, NamedView, SceneStyle};
use crate::value::{TextPart, Value};

#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub seq: u64,
    pub insts: BTreeMap<InstId, InstInfo>,
    /// final geometry (5.1)
    pub bodies: Vec<Body>,
    /// every void applied: claimant, target, role, region, removed cells
    pub claims: Vec<ClaimInfo>,
    /// declared and automatic relations, for the verifier
    pub relations: Vec<Relation>,
    /// per assembly (12.1)
    pub roofs: Vec<RoofRow>,
    /// per stair (12.1)
    pub stairs: Vec<StairRow>,
    pub presentations: BTreeMap<InstId, Arc<Presentation>>,
    /// in a canonical order (3.4)
    pub diags: Vec<Diag>,
    /// what a scene shows beside the geometry: materials, `hidden` blocks, tags, the names of definitions (11.1)
    pub style: SceneStyle,
    /// what the proof bundle states and nothing above holds
    pub proof: ProofFacts,
}

/// The rows of the proof bundle (12.1) that only the evaluator can state, for `Model::prove`.
#[derive(Clone, Debug, PartialEq, Default, Serialize)]
pub struct ProofFacts {
    pub catalog: u32,
    /// the document's rule profile, or `none`
    pub rules: Sym,
    /// `document.ground`: by default the elevation of the lowest level (12.5)
    pub ground: f64,
    /// every instance in document order; `Model.insts` is ordered by id
    pub order: Vec<InstId>,
    /// every kind in use, as `prove::rows::kind_row` writes it from the schema
    pub kinds: BTreeMap<KindRef, KindRow>,
    pub materials: BTreeMap<MaterialId, Sym>,
    /// per body: the material of each of its shell cells
    pub cell_materials: Vec<Vec<MaterialId>>,
    /// the host faces that claims name (`Claim.face`), by the claim's target and the face's name
    pub faces: BTreeMap<(InstId, Sym), FaceRow>,
    /// levels (`what` is "level", owned by the level), lot and boundary lines, room outlines
    pub lines: Vec<LineRow>,
    /// `require` results and parameter ranges
    pub attested: Vec<AttestRow>,
    /// what only the evaluator knows was narrowed: wall crossings, omitted guard segments (12.2)
    pub narrowed: Vec<NarrowRow>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct InstInfo {
    pub kind: KindRef,
    pub class: Sym,
    pub record: Option<RecordId>,
    pub parent: Option<InstId>,
    pub path: String,
    pub state: InstState,
    /// one per material for a defined instance
    pub bodies: Vec<u32>,
    /// every storey its extent meets; a hosted guest: its one storey (4.1)
    pub storeys: Vec<InstId>,
    /// Section 12.1.
    pub facts: InstFacts,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ClaimInfo {
    pub claim: Claim,
    pub claimant: InstId,
    pub auto: bool,
    /// cells of the target's body; in a roof assembly they may belong to several members
    pub removed: Vec<Cell>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Relation {
    pub kind: RelationKind,
    pub subject: InstId,
    pub object: InstId,
    pub clear: f64,
    pub auto: bool,
}

impl Model {
    /// One-shot wrapper over `Engine`. Section 2.7.
    pub fn evaluate(doc: &Document, catalog: &Arc<Catalog>) -> Arc<Model> {
        let mut engine = Engine::new(catalog.clone());
        engine.reset(doc);
        engine.model()
    }
    /// A fingerprint of everything in the model but the number of the change it was made at. Two copies of a document that
    /// agree have models with one hash (10.7).
    pub fn hash(&self) -> u128 {
        let style = (
            &self.style.materials,
            &self.style.hidden,
            &self.style.definitions,
            &self.style.tags,
            &self.style.views,
        );
        let geometry = (&self.bodies, &self.claims, &self.relations, &self.roofs, &self.stairs);
        (&self.insts, geometry, &self.presentations, &self.diags, style, &self.proof).fingerprint()
    }

    /// The instance whose printed path is this (2.6).
    pub fn find(&self, path: &str) -> Option<InstId> {
        self.insts.iter().find(|(_, i)| i.path == path).map(|(id, _)| *id)
    }

    /// The body of an instance, when it has one; the first of those of an instance of a definition, which has one for each of
    /// its materials (`InstInfo::bodies`).
    pub fn body(&self, inst: InstId) -> Option<&Body> {
        let own = self.bodies.iter().find(|b| b.members.contains(&inst));
        own.or_else(|| self.bodies.get(*self.insts.get(&inst)?.bodies.first()? as usize))
    }
}

// ---- Assembly ----

/// An instance that the walk over the document found.
struct Site {
    inst: InstId,
    record: Option<RecordId>,
    parent: Option<InstId>,
    kind: KindRef,
    /// what its record says is written in it
    written: Vec<Sym>,
}

/// Walks the instances of a document and collects the queries that are the roots of its evaluation.
struct Walk<'r, 'e> {
    run: &'r Run<'e>,
    sites: Vec<Site>,
    /// `Let`, `Param` and `Require`, with the record each is of
    values: Vec<(Query, RecordId)>,
    roots: Vec<Id>,
    places: usize,
    /// the record that took the document over the limit on instances
    full: Option<RecordId>,
    /// the parameters to ask for, of a block of a kind in which these are written
    wanted: BTreeMap<(KindRef, Vec<Sym>), Arc<[Sym]>>,
}

impl Walk<'_, '_> {
    /// Demands a root.
    fn ask<T: std::any::Any + Send + Sync>(&mut self, q: Query) -> Eval<Arc<T>> {
        let (id, value) = self.run.root_of(&q);
        self.roots.push(id);
        value?.downcast::<T>().map_err(|_| self.run.internal(format!("`{}` holds a value of another type than was asked for", q.name())))
    }

    /// Demands a root whose value nobody needs here.
    fn root(&mut self, q: &Query) -> Eval<()> {
        let (id, value) = self.run.root_of(q);
        self.roots.push(id);
        value.map(drop)
    }

    /// The statements of a body at a place, in document order.
    fn place(&mut self, at: InstId, body: BodyRef, parent: Option<InstId>, depth: u32) {
        // Of a definition, its parameters are asked for as they are set: what nobody reads need not be resolved.
        let whose = parent.filter(|p| *p == at).and_then(|p| self.run.defined_by(p).ok().flatten());
        let Ok(statements) = self.run.get::<Vec<RecordId>>(Query::Children(body)) else { return };
        for r in statements.iter().copied() {
            if self.full.is_some() {
                return;
            }
            let Some(record) = self.run.doc.records.get(&r) else { continue };
            // `Instances` reports what stands too deep.
            let deeper = depth < self.run.limits.nesting;
            match &record.kind {
                RecordKind::Let if !is_function(record) => self.values.push((Query::Let(at, r), r)),
                RecordKind::Param if whose.is_some() => {
                    self.values.push((Query::Param(at, r.spelled().as_str().into()), r));
                }
                RecordKind::Param => self.values.push((Query::Let(at, r), r)),
                RecordKind::Require => self.values.push((Query::Require(at, r), r)),
                RecordKind::Block(_) | RecordKind::Group if deeper => {
                    let kind = match &record.kind {
                        RecordKind::Block(k) => k.clone(),
                        _ => KindRef::Builtin("group".into()),
                    };
                    let Ok(inst) = self.run.step_to(at, r) else { continue };
                    let fields = record.fields.keys().filter(|k| text_of(record, k).is_some());
                    let written = fields.cloned().collect();
                    let is_group = record.kind == RecordKind::Group;
                    self.count(r, 1);
                    self.sites.push(Site { inst, record: Some(r), parent, kind: kind.clone(), written });
                    if is_group {
                        self.place(inst, BodyRef::Of(r), Some(inst), depth + 1);
                    } else {
                        self.generated(inst, &kind, r, depth + 1);
                    }
                }
                RecordKind::For | RecordKind::If if deeper => {
                    let Ok(control) = self.ask::<Control>(Query::Control(at, r)) else { continue };
                    let steps = match &*control {
                        Control::Loop(items) => (0..items.len() as i64).map(|i| PathStep::Iter(r, i)).collect(),
                        Control::Arm(taken) => vec![PathStep::Arm(r, *taken)],
                    };
                    for step in steps {
                        let body = match step {
                            PathStep::Arm(r, false) => BodyRef::Else(r),
                            _ => BodyRef::Of(r),
                        };
                        self.count(r, 0);
                        let Ok(inside) = self.run.step_in(at, step) else { continue };
                        self.place(inside, body, parent, depth + 1);
                        if self.full.is_some() {
                            return;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// The blocks that a block generates.
    fn generated(&mut self, inst: InstId, kind: &KindRef, by: RecordId, depth: u32) {
        let name = match kind {
            KindRef::Builtin(name) => name,
            KindRef::Defined(def) => {
                // One that contains itself makes nothing.
                if depth < self.run.limits.nesting && self.run.expands(inst, *def).is_ok() {
                    self.place(inst, BodyRef::Of(*def), Some(inst), depth);
                }
                return;
            }
        };
        let known = self.run.cat.kinds.get(name);
        if depth >= self.run.limits.nesting || known.is_none_or(|k| k.schema().generates.is_empty()) {
            return;
        }
        let Ok(children) = self.ask::<Vec<crate::kinds::ChildSpec>>(Query::Expand(inst)) else { return };
        for c in children.iter() {
            let Ok(child) = self.run.step_in(inst, PathStep::Child(c.key.clone())) else { continue };
            self.count(by, 1);
            self.sites.push(Site {
                inst: child,
                record: None,
                parent: Some(inst),
                kind: c.kind.clone(),
                written: c.fields.keys().cloned().collect(),
            });
            self.generated(child, &c.kind, by, depth + 1);
        }
    }

    /// "A document yields at most 200,000 instances" (3.3). Turns of loops that make nothing are bounded too.
    fn count(&mut self, by: RecordId, instances: usize) {
        self.places += 1;
        let most = self.run.limits.instances;
        if self.sites.len() + instances > most || self.places > most.saturating_mul(8) {
            self.full = Some(by);
        }
    }
}

/// Evaluates the roots of 3.3 and puts what they give together.
pub(crate) fn assemble(run: &Run) -> Model {
    let doc = run.doc;
    let live = crate::lang::check::live(doc);
    let mut walk = Walk {
        run,
        sites: Vec::new(),
        values: Vec::new(),
        roots: Vec::new(),
        places: 0,
        full: None,
        wanted: BTreeMap::new(),
    };
    let mut stopped: Vec<(Stopped, DiagId)> = Vec::new();
    for r in &live {
        // A mistake in a record is told by its own diagnostics; `Check` has a value whatever it finds.
        let _ = walk.root(&Query::Check(*r));
    }
    walk.place(run.root, BodyRef::File, None, 0);
    let mut own: Vec<(QueryKey, Diag)> = Vec::new();
    let mut model = Model {
        seq: doc.seq,
        insts: BTreeMap::new(),
        bodies: Vec::new(),
        claims: Vec::new(),
        relations: Vec::new(),
        roofs: Vec::new(),
        stairs: Vec::new(),
        presentations: BTreeMap::new(),
        diags: Vec::new(),
        style: SceneStyle { materials: builtin_materials(), ..SceneStyle::default() },
        // Not filled yet: `Model::prove` of an evaluated model has only the defaults of these rows.
        proof: ProofFacts::default(),
    };
    if let Some(by) = walk.full {
        // Nothing of such a document is evaluated: which part of it to show is not the engine's to choose.
        own.push((Query::Instances(run.root).key(), run.limit_diag(by)));
        walk.sites.clear();
        walk.values.clear();
    } else {
        let _ = walk.ask::<Vec<InstId>>(Query::Instances(run.root));
    }
    let settings = walk.ask::<crate::eval::param::Settings>(Query::Settings);
    let settings = settings.map(|s| (*s).clone()).unwrap_or_default();
    for (q, r) in std::mem::take(&mut walk.values) {
        if let Err(b) = walk.root(&q) {
            stopped.push((Stopped::Value(r), b.cause));
        }
    }
    let sites = std::mem::take(&mut walk.sites);
    let mut extents: Vec<(InstId, Reach)> = Vec::new();
    let mut levels: Vec<(f64, InstId)> = Vec::new();
    for site in &sites {
        instance(&mut walk, site, &settings, &mut model, &mut stopped, &mut extents, &mut levels);
    }
    whole(&sites, &mut model);
    levels.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    for site in &sites {
        roof(&mut walk, site.inst, &mut model);
    }
    views(run, &sites, &mut model);
    for (inst, reach) in extents {
        if let Some(info) = model.insts.get_mut(&inst) {
            info.storeys = storeys(&levels, reach);
        }
    }
    for r in &live {
        let record = doc.records.get(r).filter(|r| r.kind == RecordKind::Define);
        if let Some(name) = record.and_then(|r| r.name.clone()) {
            model.style.definitions.insert(*r, name);
        }
    }
    let position: BTreeMap<RecordId, usize> = live.iter().enumerate().map(|(i, r)| (*r, i)).collect();
    let ordinal: BTreeMap<InstId, usize> = sites.iter().enumerate().map(|(i, s)| (s.inst, i)).collect();
    let mut found = own;
    let mut chains: Vec<(BTreeSet<DiagId>, BTreeSet<Link>)> = Vec::new();
    for r in run.reach(&walk.roots) {
        found.extend(r.diags.into_iter().map(|d| (r.home.key(), d)));
        if let Some((id, links)) = r.chain {
            // It joins the chains that it shares a link with, which are then one.
            let (one, apart) = chains.into_iter().partition(|(_, l): &(_, BTreeSet<Link>)| !l.is_disjoint(&links));
            chains = apart;
            let mut whole = (BTreeSet::from([id]), links);
            for (ids, links) in one {
                whole.0.extend(ids);
                whole.1.extend(links);
            }
            chains.push(whole);
        }
    }
    let chains = chains.into_iter().enumerate().flat_map(|(n, (ids, _))| ids.into_iter().map(move |id| (id, n))).collect();
    model.diags = arrange(run, found, &chains, &stopped, &position, &ordinal);
    model
}

/// Gives every instance of a definition the bodies that its blocks are in: "one per material".
fn whole(sites: &[Site], model: &mut Model) {
    // A block comes before those in it, so that what a block has goes outward one step at a time.
    let mut inside: BTreeMap<InstId, BTreeSet<u32>> = BTreeMap::new();
    for s in sites.iter().rev() {
        let mut all = inside.remove(&s.inst).unwrap_or_default();
        let Some(info) = model.insts.get_mut(&s.inst) else { continue };
        all.extend(&info.bodies);
        if matches!(s.kind, KindRef::Defined(_)) {
            info.bodies = all.iter().copied().collect();
            if all.is_empty() && info.state == InstState::Evaluated && &*info.class != "symbol" {
                info.state = InstState::Empty;
            }
        }
        if let Some(p) = s.parent {
            inside.entry(p).or_default().extend(all);
        }
    }
}

/// What a diagnostic stopped: an instance, or a value of a record.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stopped {
    Inst(InstId),
    Value(RecordId),
}

/// Asks for everything an instance has: its written and its required parameters, its place, its body, what it presents.
fn instance(
    walk: &mut Walk,
    site: &Site,
    settings: &crate::eval::param::Settings,
    model: &mut Model,
    stopped: &mut Vec<(Stopped, DiagId)>,
    extents: &mut Vec<(InstId, Reach)>,
    levels: &mut Vec<(f64, InstId)>,
) {
    let run = walk.run;
    let inst = site.inst;
    let mut state = InstState::Evaluated;
    let mut stop = |b: Blocked| {
        stopped.push((Stopped::Inst(inst), b.cause));
        InstState::Blocked
    };
    let defined = match &site.kind {
        KindRef::Builtin(_) => None,
        KindRef::Defined(def) => run.definition(*def).ok(),
    };
    let schema: Option<&KindSchema> = match &site.kind {
        KindRef::Builtin(k) => run.cat.kinds.get(k).map(|k| k.schema()),
        KindRef::Defined(_) => defined.as_ref().map(|k| &k.schema),
    };
    let composed = defined.is_some();
    let class: Sym = schema.map_or_else(|| "".into(), |s| s.class.clone());
    let physical = schema.is_some_and(|s| s.flags.physical);
    let is = |k: &str| matches!(&site.kind, KindRef::Builtin(x) if &**x == k);
    let mut info = InstInfo {
        kind: site.kind.clone(),
        class,
        record: site.record,
        parent: site.parent,
        path: run.spell(&run.path_of(inst)),
        state: InstState::Evaluated,
        bodies: Vec::new(),
        storeys: Vec::new(),
        facts: InstFacts { rules: settings.rules.clone(), facts: Vec::new() },
    };
    let mut values: BTreeMap<Sym, Value> = BTreeMap::new();
    let second = is("document") && settings.document != Some(inst);
    if let Some(schema) = schema.filter(|_| !second) {
        let class = run.cat.class_params.get(&schema.class).map(|c| &c.params);
        let of_kind = || schema.params.iter().chain(class.into_iter().flatten());
        let key = (site.kind.clone(), site.written.clone());
        let wanted = walk.wanted.entry(key).or_insert_with(|| {
            let mut wanted: BTreeSet<Sym> = site.written.iter().cloned().collect();
            wanted.extend(of_kind().filter(|p| p.fact || p.default == DefaultSpec::Required).map(|p| p.name.clone()));
            wanted.extend(["hidden", "tags", "rules", "automatic", "storey"].map(Sym::from));
            if is("material") || is("camera") {
                wanted.extend(schema.params.iter().map(|p| p.name.clone()));
            }
            wanted.retain(|name| {
                run.checker.param(&site.kind, name).is_some() && defined.as_ref().is_none_or(|k| k.param(name).is_none())
            });
            wanted.into_iter().collect()
        });
        for name in wanted.clone().iter().cloned() {
            match walk.ask::<Value>(Query::Param(inst, name.clone())) {
                Ok(v) => {
                    values.insert(name, (*v).clone());
                }
                // A physical block is blocked when its geometry is; a mistake in something else is reported all the same.
                Err(b) if physical => {
                    stop(b);
                }
                Err(b) => state = stop(b),
            }
        }
        for p in of_kind().filter(|p| p.fact) {
            if let Some(v) = values.get(&p.name) {
                info.facts.facts.push((p.name.clone(), printed(v, &settings.units).into()));
            }
        }
        // "Each opt-out is listed in the proof report" (4.5), which reads it here.
        if let Some(Value::Word(w)) = values.get("automatic").filter(|v| physical && !is_auto(v)) {
            info.facts.facts.push(("automatic".into(), w.clone()));
        }
    }
    if let Some(Value::Word(w)) = values.get("rules").filter(|v| physical && !is_auto(v)) {
        info.facts.rules = w.clone();
    }
    let tags = words(values.get("tags"));
    let named = |t: &Sym| {
        let mut when = run.cat.rules.iter().flat_map(|r| &r.when);
        when.any(|(k, v)| &**k == "tag" && v == t)
    };
    info.facts.facts.extend(tags.iter().filter(|t| named(t)).map(|t| (Sym::from("tag"), t.clone())));
    if !tags.is_empty() {
        model.style.tags.insert(inst, tags);
    }
    if values.get("hidden") == Some(&Value::Bool(true)) {
        model.style.hidden.insert(inst);
    }
    if is("level") && values.get("storey") != Some(&Value::Bool(false)) {
        match walk.ask::<f64>(Query::Top(inst)) {
            Ok(z) => levels.push((*z, inst)),
            Err(b) => state = stop(b),
        }
    }
    if is("material") {
        model.style.materials.push(described(inst, &info.path, &values));
    }
    if is("group") || physical || composed {
        let mut hosted = false;
        match walk.ask::<crate::eval::Placed>(Query::Placed(inst)) {
            Ok(placed) => {
                let on = match &placed.how {
                    crate::eval::Placement::Free { support } => *support,
                    _ => None,
                };
                let level = match values.get("on") {
                    Some(Value::Block(b)) => Some(*b),
                    _ => None,
                };
                let mut named: Vec<(RelationKind, InstId)> = Vec::new();
                named.extend(on.or(level).map(|object| (RelationKind::On, object)));
                if let Some(Value::List(all)) = values.get("on") {
                    named.extend(all.iter().filter_map(|v| match v {
                        Value::Block(b) => Some((RelationKind::On, *b)),
                        _ => None,
                    }));
                }
                match &placed.how {
                    crate::eval::Placement::Against { face, .. } => named.push((RelationKind::Against, face.owner)),
                    crate::eval::Placement::Hosted { face, .. } => {
                        hosted = true;
                        named.push((RelationKind::In, face.owner));
                    }
                    _ => {}
                }
                for (kind, object) in named.into_iter().filter(|_| physical) {
                    model.relations.push(Relation { kind, subject: inst, object, clear: 0.0, auto: false });
                }
            }
            Err(b) => state = stop(b),
        }
        let vertical = (
            walk.ask::<(f64, Option<f64>)>(Query::Vertical(inst)),
            walk.ask::<f64>(Query::Top(inst)),
        );
        match vertical {
            (Ok(v), Ok(top)) => {
                let reach = match &*info.class {
                    _ if hosted => Reach::Sill(v.0),
                    "floor" => Reach::Floor(*top),
                    _ => Reach::Between(v.0, *top),
                };
                extents.push((inst, reach));
            }
            (Err(b), _) | (_, Err(b)) => state = stop(b),
        }
    }
    let mut body = None;
    if physical {
        // An instance of a definition has no body of its own. Whether its blocks can be told is all there is to ask.
        if composed {
            if let Err(b) = walk.ask::<Vec<InstId>>(Query::Instances(inst)) {
                state = stop(b);
            }
        } else {
            // The blocks of one body share the query of the first of them.
            let first = walk.ask::<Vec<InstId>>(Query::BodyOf(inst)).map(|all| all.first().copied().unwrap_or(inst));
            match first.and_then(|first| walk.ask::<Body>(Query::Body(first))) {
                Ok(b) => body = Some(b),
                Err(b) => state = stop(b),
            }
        }
        // What it cuts from others is part of it.
        let claims = walk.ask::<Vec<InstId>>(Query::Targets(inst)).and_then(|targets| {
            if targets.is_empty() {
                Ok(())
            } else {
                walk.ask::<Vec<Claim>>(Query::Claims(inst)).map(drop)
            }
        });
        if let Err(b) = claims {
            state = stop(b);
        }
        let by = walk.ask::<Vec<InstId>>(Query::ClaimantsOf(inst));
        for claimant in by.iter().flat_map(|by| by.iter()) {
            let _ = walk.root(&Query::Claims(*claimant));
        }
        // The body of a block that lost something is there, whatever stopped the claimant.
        for r in lost_by(run, inst, composed) {
            let Ok(all) = run.get::<Vec<Claim>>(Query::Claims(r.by)) else { continue };
            let Some(claim) = all.get(r.index as usize).filter(|c| c.target == inst) else { continue };
            // An automatic passage that removes nothing after clipping creates no relation and owes no contact (4.5).
            let kind = match claim.role {
                VoidRole::Passage => Some(RelationKind::Through),
                VoidRole::Pocket => Some(RelationKind::Bears),
                VoidRole::Seat => Some(RelationKind::Seated),
                _ => None,
            };
            if let Some(kind) = kind.filter(|_| r.is_auto() && !r.cells.is_empty()) {
                let clear = match run.param_if(r.by, "clear") {
                    Ok(Some(Value::Length(d))) if kind == RelationKind::Through => d.max(0.0),
                    _ => 0.0,
                };
                model.relations.push(Relation { kind, subject: r.by, object: inst, clear, auto: true });
            }
            model.claims.push(ClaimInfo { claim: claim.clone(), claimant: r.by, auto: r.is_auto(), removed: r.cells });
        }
        for (_, host) in run.get::<Bonds>(Query::Bonds).iter().flat_map(|b| &b.joins).filter(|(r, _)| *r == inst) {
            let kind = RelationKind::Joins;
            model.relations.push(Relation { kind, subject: inst, object: *host, clear: 0.0, auto: false });
        }
    }
    if !second {
        match walk.ask::<Presentation>(Query::Present(inst)) {
            Ok(p) => {
                model.stairs.extend(p.stair.clone());
                model.presentations.insert(inst, p);
            }
            Err(b) => state = stop(b),
        }
    }
    if composed && physical && state != InstState::Blocked {
        model.relations.extend(walk.ask::<Vec<Relation>>(Query::Owed(inst)).iter().flat_map(|all| all.iter().copied()));
    }
    // "A blocked block contributes no geometry."
    if let Some(body) = body.filter(|_| state != InstState::Blocked) {
        if body.cells.is_empty() {
            state = InstState::Empty;
        } else if body.id != inst {
            match model.bodies.iter().position(|b| b.id == body.id) {
                Some(i) => info.bodies.push(i as u32),
                // The first member is blocked by something else than its shape, and the body goes with it.
                None => state = InstState::Blocked,
            }
        } else {
            info.bodies.push(model.bodies.len() as u32);
            model.bodies.push((*body).clone());
        }
        model.relations.extend(walk.ask::<Vec<Relation>>(Query::Owed(inst)).iter().flat_map(|all| all.iter().copied()));
    }
    info.state = state;
    model.insts.insert(inst, info);
}

/// What the claims took of the body of a block, and for an instance of a definition of each of its bodies.
fn lost_by(run: &Run, inst: InstId, composed: bool) -> Vec<Removed> {
    let parts = if composed { run.leaves(inst).unwrap_or_default() } else { vec![inst] };
    let mut all: Vec<Removed> = Vec::new();
    let mut seen: BTreeSet<InstId> = BTreeSet::new();
    for part in parts {
        if seen.contains(&part) {
            continue;
        }
        let members = run.get::<Vec<InstId>>(Query::BodyOf(part)).map(|all| all.to_vec()).unwrap_or_default();
        seen.extend(&members);
        for r in run.credited(&members).unwrap_or_default() {
            match all.iter_mut().find(|x| (x.by, x.index) == (r.by, r.index)) {
                Some(x) => x.cells.extend(r.cells),
                None => all.push(r),
            }
        }
    }
    all
}

/// The row of a roof assembly or of a dormer's roof, by the first of its members (12.1). It has one entry of `members`,
/// `footprints` and `extended` for each part: a roof may have several, and its edges name one.
fn roof(walk: &mut Walk, inst: InstId, model: &mut Model) {
    let run = walk.run;
    let Some(info) = model.insts.get(&inst).filter(|i| &*i.class == "roof" && i.state == InstState::Evaluated) else { return };
    let Some(body) = info.bodies.first().copied() else { return };
    // A roof that somebody defined from other blocks has no layout: its own cells say all there is.
    let laid_out = match &info.kind {
        KindRef::Builtin(k) => run.cat.kinds.get(k).map(|k| k.schema()).is_some_and(|s| {
            s.flags.covers == Covers::Children || s.params.iter().any(|p| &*p.name == "shape")
        }),
        KindRef::Defined(_) => false,
    };
    if !laid_out {
        return;
    }
    let Ok(layout) = walk.ask::<RoofLayout>(Query::RoofLayout(inst)) else { return };
    if layout.main != inst {
        return;
    }
    let stands = run.supports(inst).is_ok_and(|on| !on.is_empty()) || layout.attic.is_some();
    let enclosed = match run.param_if(inst, "enclosed") {
        Ok(Some(Value::Bool(b))) => b,
        _ => stands,
    };
    let mut edges = Vec::new();
    for (part, i) in layout.parts.iter().zip(0u32..) {
        for (e, j) in part.edges.iter().zip(0u32..) {
            let face = layout.faces.iter().find(|f| f.part == i && f.edge == Some(j));
            let planes = face.map(|f| {
                let top = f.plane;
                (Plane { n: -top.n, d: part.thickness - top.d }, top)
            });
            // "Sub-ranges and the wall or glazing that stands beneath: owes F3"; "the member or mass the roof ends against: no F3".
            let is_wall = |b: &InstId| run.schema(*b).is_ok_and(|s| matches!(&*s.class, "wall" | "glazing"));
            let (over, abuts) = e.over.iter().copied().partition(|(_, _, b)| e.kind != EdgeKind::Abut && is_wall(b));
            edges.push(RoofEdgeRow { member: i, kind: e.kind, a: e.a, b: e.b, plate: e.plate, planes, over, abuts });
        }
    }
    let pieces = |p: &RoofPart| std::iter::once(&p.footprint).chain(&p.ring).chain(&p.runout).cloned().collect();
    model.roofs.push(RoofRow {
        body,
        members: layout.parts.iter().map(|p| p.roof).collect(),
        enclosed,
        footprints: layout.parts.iter().map(|p| p.footprint.clone()).collect(),
        extended: layout.parts.iter().map(pieces).collect(),
        attic: layout.attic.clone(),
        edges,
    });
}

/// "`camera porch { eye: …, target: … }` or `facing` with `distance`": a view that somebody named (8.5). One that only faces a
/// way looks at the middle of the building from that distance.
fn views(run: &Run, sites: &[Site], model: &mut Model) {
    let site = |b: &Body| b.members.iter().any(|m| model.insts.get(m).is_some_and(|i| &*i.class == "site"));
    let cells = model.bodies.iter().filter(|b| !site(b)).flat_map(|b| &b.cells);
    let bounds = cells.fold(Aabb::EMPTY, |all, c| all.union(&c.aabb()));
    let middle = if bounds.is_empty() { V3::ZERO } else { (bounds.min + bounds.max) / 2.0 };
    let mut found = Vec::new();
    for s in sites.iter().filter(|s| matches!(&s.kind, KindRef::Builtin(k) if &**k == "camera")) {
        // A point is written in the frame of what the camera stands in.
        let value = |name: &str| run.param_if(s.inst, name).ok().flatten().and_then(|v| run.world_value(s.inst, name, v).ok());
        let point = |name: &str| match value(name) {
            Some(Value::Point(p)) => Some(p),
            _ => None,
        };
        let toward = match value("facing") {
            Some(Value::Word(w)) => compass_turn(&w),
            Some(Value::Angle(a)) => Some(a),
            _ => None,
        };
        let target = point("target").unwrap_or(middle);
        let eye = match (point("eye"), toward, value("distance")) {
            (Some(eye), _, _) => eye,
            // A block that is turned by `a` faces −sin a, cos a.
            (None, Some(a), Some(Value::Length(d))) => target - V3::new(-libm::sin(a), libm::cos(a), 0.0) * d,
            _ => continue,
        };
        let name = model.insts.get(&s.inst).map_or_else(|| "".into(), |i| Sym::from(i.path.as_str()));
        found.push(NamedView { name, eye, target, ortho_height: None });
    }
    model.style.views = found;
}

fn words(v: Option<&Value>) -> Vec<Sym> {
    match v {
        Some(Value::List(v) | Value::Tuple(v)) => v.iter().flat_map(|v| words(Some(v))).collect(),
        Some(Value::Word(w)) if &**w != "auto" => vec![w.clone()],
        Some(Value::Text(t)) => {
            let lit = |p: &TextPart| match p {
                TextPart::Lit(s) => s.clone(),
                _ => String::new(),
            };
            vec![t.iter().map(lit).collect::<String>().into()]
        }
        _ => Vec::new(),
    }
}

/// What of a block says to which storeys it belongs (4.1).
enum Reach {
    Between(f64, f64),
    /// "A hosted block belongs to the one storey that contains its sill or threshold."
    Sill(f64),
    /// "A floor belongs to the storey of the level it is `on`, although its slab hangs below that level"; on a bare datum, to
    /// that "whose level is nearest above its top".
    Floor(f64),
}

/// "A block belongs to every storey its vertical extent meets by more than `MIN_FEATURE`"; one that meets none belongs to
/// the storey its base is in, and one below them all to the lowest (4.1).
fn storeys(levels: &[(f64, InstId)], reach: Reach) -> Vec<InstId> {
    let (base, top) = match reach {
        Reach::Between(base, top) => (base, top),
        // A door on the level is in the storey above it, not in the one that ends there.
        Reach::Sill(z) => (z + T_ON, z + T_ON),
        Reach::Floor(z) => {
            let above = levels.iter().find(|(l, _)| *l >= z - T_ON).or(levels.last());
            return above.map(|(_, l)| *l).into_iter().collect();
        }
    };
    let ends = levels.iter().skip(1).map(|(z, _)| *z).chain([f64::INFINITY]);
    let ranges: Vec<(f64, f64, InstId)> = levels.iter().zip(ends).map(|((a, l), b)| (*a, b, *l)).collect();
    let met = ranges.iter().filter(|(a, b, _)| top.min(*b) - base.max(*a) > MIN_FEATURE);
    let mut all: Vec<InstId> = met.map(|(_, _, l)| *l).collect();
    if all.is_empty() {
        let within = ranges.iter().rev().find(|(a, _, _)| *a <= base).or(ranges.first());
        all.extend(within.map(|(_, _, l)| *l));
    }
    all
}

// ---- Materials (8.1) ----

fn hatch(word: &str) -> Hatch {
    match word {
        "concrete" => Hatch::Dots,
        "brick" | "steel" => Hatch::Lines { angle: std::f64::consts::FRAC_PI_4, gap_mm: if word == "steel" { 1.0 } else { 2.0 } },
        "stone" | "rubble" => Hatch::Cross { gap_mm: if word == "stone" { 3.0 } else { 4.0 } },
        "timber" => Hatch::Lines { angle: -std::f64::consts::FRAC_PI_4, gap_mm: 1.5 },
        "earth" => Hatch::Cross { gap_mm: 2.0 },
        "insulation" => Hatch::Lines { angle: 0.0, gap_mm: 1.5 },
        "water" => Hatch::Dashes { gap_mm: 2.0 },
        _ => Hatch::None,
    }
}

/// The table of 8.1: name, colour, opacity, hatch when cut.
const BUILTIN: [(&str, [u8; 3], f32, &str); 14] = [
    ("concrete", [0xB8, 0xB8, 0xB4], 1.0, "concrete"),
    ("stone", [0x9A, 0x94, 0x8A], 1.0, "stone"),
    ("brick", [0xA6, 0x5A, 0x44], 1.0, "brick"),
    ("timber", [0xB5, 0x8B, 0x5A], 1.0, "timber"),
    ("steel", [0x6E, 0x77, 0x80], 1.0, "steel"),
    ("glass", [0xA9, 0xC8, 0xD8], 0.35, "none"),
    ("stucco", [0xE6, 0xE0, 0xD2], 1.0, "none"),
    ("plaster", [0xF0, 0xED, 0xE6], 1.0, "none"),
    ("slate", [0x4E, 0x55, 0x60], 1.0, "none"),
    ("shingle", [0x6B, 0x5A, 0x4A], 1.0, "none"),
    ("metal", [0x8E, 0x96, 0x9C], 1.0, "steel"),
    ("earth", [0x7A, 0x6A, 0x55], 1.0, "earth"),
    ("grass", [0x7C, 0x9A, 0x5B], 1.0, "earth"),
    ("water", [0x7F, 0xA9, 0xC4], 0.6, "water"),
];

fn builtin_materials() -> Vec<Material> {
    let of = |(name, [r, g, b], a, h): (&str, [u8; 3], f32, &str)| {
        let part = |x: u8| f32::from(x) / 255.0;
        Material { hatch: hatch(h), ..Material::new(builtin_material(name), name, [part(r), part(g), part(b), a]) }
    };
    BUILTIN.into_iter().map(of).collect()
}

/// A `material` block. A value that is blocked has its default here; the mistake is reported with the block.
fn described(inst: InstId, name: &str, values: &BTreeMap<Sym, Value>) -> Material {
    let color = |key: &str| match values.get(key) {
        Some(Value::Color(c)) => Some(c.map(|x| f32::from(x) / 255.0)),
        _ => None,
    };
    let [r, g, b, a] = color("color").unwrap_or([0.75, 0.75, 0.75, 1.0]);
    let opacity = match values.get("opacity") {
        Some(Value::Number(x) | Value::Percent(x)) => *x as f32,
        Some(Value::Int(x)) => *x as f32,
        _ => 1.0,
    };
    let mut m = Material::new(MaterialId(inst.0), name, [r, g, b, a * opacity]);
    if let Some(cut) = color("cut_color") {
        m.cut_color = cut;
    }
    if let Some(Value::Word(w)) = values.get("hatch") {
        m.hatch = hatch(w);
    }
    m.edges = values.get("edges") != Some(&Value::Bool(false));
    m
}

// ---- Diagnostics ----

/// One diagnostic per mistake, with a note for each thing it stopped, "sorted by the subject's position in the document,
/// then query key, then code" (3.4), and the names put in.
fn arrange(
    run: &Run,
    mut found: Vec<(QueryKey, Diag)>,
    chains: &BTreeMap<DiagId, usize>,
    stopped: &[(Stopped, DiagId)],
    position: &BTreeMap<RecordId, usize>,
    ordinal: &BTreeMap<InstId, usize>,
) -> Vec<Diag> {
    let place = |d: &Diag| {
        let record = d.subject.and_then(|i| run.record_of(i)).or(d.at.as_ref().map(|l| l.record));
        let at = record.and_then(|r| position.get(&r)).copied().unwrap_or(usize::MAX);
        (at, d.subject.and_then(|i| ordinal.get(&i)).map_or(0, |i| i + 1))
    };
    found.sort_by(|(ka, a), (kb, b)| {
        let by_field = |d: &Diag| d.at.as_ref().map(|l| (l.field.clone(), l.tokens));
        place(a)
            .cmp(&place(b))
            .then_with(|| ka.cmp(kb))
            .then_with(|| a.code.cmp(b.code))
            .then_with(|| by_field(a).cmp(&by_field(b)))
            .then_with(|| a.message.cmp(&b.message))
    });
    let mut first: BTreeMap<DiagId, usize> = BTreeMap::new();
    // One `E-REF-DANGLING` per missing target, with every referrer as a note.
    let mut dangling: BTreeMap<RecordId, usize> = BTreeMap::new();
    // One `E-DEPTH` per chain, where the first block of the document hits the limit; the others are what it stopped.
    let mut deep: BTreeMap<usize, usize> = BTreeMap::new();
    let mut diags: Vec<Diag> = Vec::new();
    for (_, d) in found {
        let id = d.id();
        if first.contains_key(&id) {
            continue;
        }
        if let Some(chain) = chains.get(&id) {
            if let Some(known) = deep.get(chain) {
                first.insert(id, *known);
                continue;
            }
            deep.insert(*chain, diags.len());
        }
        let target = (d.code == crate::diag::codes::E_REF_DANGLING)
            .then(|| d.fixes.iter().flat_map(|f| &f.ops).find_map(|op| match op {
                Op::Restore { id } => Some(*id),
                _ => None,
            }))
            .flatten();
        if let Some(known) = target.and_then(|t| dangling.get(&t)).copied() {
            if let Some(d0) = diags.get_mut(known) {
                d0.notes.push((d.at.clone(), "it is named here too".into()));
            }
            first.insert(id, known);
            continue;
        }
        if let Some(t) = target {
            dangling.insert(t, diags.len());
        }
        first.insert(id, diags.len());
        diags.push(d);
    }
    let mut told: BTreeSet<(usize, Stopped)> = BTreeSet::new();
    for (what, cause) in stopped {
        let Some(i) = first.get(cause).copied() else { continue };
        let Some(d) = diags.get_mut(i) else { continue };
        let own = match what {
            Stopped::Inst(inst) => d.subject == Some(*inst) || d.at.as_ref().map(|l| l.record) == run.own_record(*inst),
            Stopped::Value(r) => d.at.as_ref().is_some_and(|l| l.record == *r),
        };
        if own || !told.insert((i, *what)) {
            continue;
        }
        let (name, record) = match what {
            Stopped::Inst(inst) => (run.path_of(*inst), run.record_of(*inst)),
            Stopped::Value(r) => (run.label(*r), Some(*r)),
        };
        let at = record.map(|record| crate::ids::Loc { record, field: None, tokens: None });
        d.notes.push((at, format!("`{name}` cannot be evaluated because of this")));
    }
    for d in &mut diags {
        d.message = run.spell(&d.message);
        d.notes.iter_mut().for_each(|(_, text)| *text = run.spell(text));
        d.fixes.iter_mut().for_each(|f| f.title = run.spell(&f.title));
    }
    diags
}
