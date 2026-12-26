//! What the tests of the engine share: reading OIL into an engine, editing it, and describing what comes out.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use orbit_core::diag::Diag;
use orbit_core::doc::{Adjustment, Change, Document, Op, Record, RecordKind, APPLY_REV, OP_FORMAT};
use orbit_core::eval::{Engine, InstInfo, Limits, Model};
use orbit_core::expr::ExprSrc;
use orbit_core::ids::{ChangeId, InstId, KindRef, RecordId, ReplicaId};
use orbit_core::kernel::{Body, Cell};
use orbit_core::kinds::Catalog;
use orbit_core::lang::{bare_with, Bare};
use orbit_core::num::{Aabb, V3};

pub mod house;
pub mod show;
pub mod toys;

pub fn builtin() -> &'static Arc<Catalog> {
    static CAT: OnceLock<Arc<Catalog>> = OnceLock::new();
    CAT.get_or_init(|| Catalog::builtin(1))
}

/// A document under test: its engine, and its source for the places of diagnostics.
pub struct Site {
    pub cat: Arc<Catalog>,
    pub engine: Engine,
    pub bare: Bare,
    pub doc: Document,
    changes: u128,
}

impl Site {
    pub fn new(text: &str) -> Site {
        Site::with(builtin(), text)
    }

    pub fn with(cat: &Arc<Catalog>, text: &str) -> Site {
        Site::limited(cat, text, Limits::default())
    }

    /// A source that has no `document` block gets one at its end, so that a test does not have to say each time what its sizes
    /// come from: the lines and columns are those of the text.
    pub fn limited(cat: &Arc<Catalog>, text: &str, limits: Limits) -> Site {
        let site = Site::as_written(cat, text, limits.clone());
        let pinned = site.doc.records.values().any(|r| r.kind == RecordKind::Block(KindRef::Builtin("document".into())));
        if pinned || !cat.kinds.contains_key("document") {
            return site;
        }
        Site::as_written(cat, &format!("{text}\ndocument {{ catalog: 1, module: metric }}\n"), limits)
    }

    /// The source as it stands, without what `limited` adds to it.
    pub fn unpinned(text: &str) -> Site {
        Site::as_written(builtin(), text, Limits::default())
    }

    fn as_written(cat: &Arc<Catalog>, text: &str, limits: Limits) -> Site {
        let bare = bare_with("test.oil", text, cat);
        let doc = bare.doc.clone();
        let mut engine = Engine::with_limits(cat.clone(), limits);
        engine.reset(&doc);
        Site { cat: cat.clone(), engine, bare, doc, changes: 0 }
    }

    pub fn model(&mut self) -> Arc<Model> {
        self.engine.model()
    }

    /// The model of a source without a mistake.
    pub fn good(text: &str) -> (Site, Arc<Model>) {
        let mut s = Site::new(text);
        let m = s.model();
        assert!(m.diags.is_empty(), "{text}\n{}", s.told(&m));
        (s, m)
    }

    pub fn change(&mut self, ops: Vec<Op>) -> Change {
        self.changes += 1;
        Change {
            id: ChangeId(self.changes),
            replica: ReplicaId(1),
            prev: ChangeId(0),
            base_seq: self.doc.seq,
            base_hash: [0; 32],
            format: OP_FORMAT,
            apply_rev: APPLY_REV,
            label: "test".into(),
            ops,
        }
    }

    /// Edits the document that the engine holds, and the copy beside it.
    pub fn edit(&mut self, ops: Vec<Op>) {
        let change = self.change(ops);
        let applied = self.engine.apply(&change);
        // `Replaced` only says whose value was overwritten.
        let wrong = applied.adjusted.iter().find(|(_, a)| !matches!(a, Adjustment::Replaced(_)));
        assert!(wrong.is_none(), "{applied:?}");
        self.doc.apply(&change);
    }

    pub fn named(&self, name: &str) -> &Record {
        let mut found = self.doc.records.values().filter(|r| r.name.as_deref() == Some(name));
        let r = found.next().unwrap_or_else(|| panic!("nothing is called {name}"));
        assert!(found.next().is_none(), "two are called {name}");
        r
    }

    pub fn set(&mut self, name: &str, key: &str, value: Option<&str>) {
        let id = self.named(name).id;
        let value = value.map(|v| ExprSrc(self.stored(v).as_str().into()));
        self.edit(vec![Op::SetField { id, field: key.into(), value }]);
    }

    /// An expression with `{name}` in place of ids, as the document stores it.
    pub fn stored(&self, text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some((before, after)) = rest.split_once('{') {
            let (name, after) = after.split_once('}').unwrap();
            out.push_str(before);
            out.push_str(&self.named(name).id.spelled());
            rest = after;
        }
        out + rest
    }

    pub fn ran(&self) -> Vec<String> {
        self.engine.ran().to_vec()
    }

    /// `line:col CODE message` of each diagnostic, and its notes below it.
    pub fn told(&self, m: &Model) -> String {
        let mut out = String::new();
        for d in &m.diags {
            out += &format!("{} {}\n", self.place(d), d.message);
            for (_, n) in &d.notes {
                out += &format!("    {n}\n");
            }
        }
        out
    }

    pub fn place(&self, d: &Diag) -> String {
        let at = d.at.as_ref().and_then(|l| self.bare.map.locate(l));
        match at {
            Some(p) => format!("{}:{} {}", p.line, p.col, d.code),
            None => format!("? {}", d.code),
        }
    }

    /// `line:col CODE` of each diagnostic of a fresh evaluation.
    pub fn codes(text: &str) -> Vec<String> {
        let mut s = Site::new(text);
        let m = s.model();
        m.diags.iter().map(|d| s.place(d)).collect()
    }

    /// The model from scratch has to be the model of the engine, in every part.
    pub fn check_scratch(&mut self) -> Arc<Model> {
        let kept = self.engine.model();
        let mut fresh = Engine::new(self.cat.clone());
        fresh.reset(self.engine.document());
        let new = fresh.model();
        same(&kept, &new);
        kept
    }
}

pub fn same(a: &Model, b: &Model) {
    let codes = |m: &Model| m.diags.iter().map(|d| format!("{} {}", d.code, d.message)).collect::<Vec<_>>();
    assert_eq!(codes(a), codes(b));
    assert_eq!(a.diags, b.diags);
    assert_eq!(a.insts, b.insts);
    assert_eq!(a.bodies.len(), b.bodies.len());
    assert!(a == b, "the models differ in their geometry or style");
    assert_eq!(a.hash(), b.hash());
}

/// The invariants K1 to K6 of 5.1 for every body of a model: K6 with what each claim took, whose cells name their parents
/// among the shell cells of the whole body, and with the slivers.
pub fn sound(m: &Model) {
    use orbit_core::kernel::check::{k1, k2, k3, k4, k5, k6};
    let what = |b: &Body| b.members.iter().map(|i| m.insts[i].path.clone()).collect::<Vec<_>>();
    for b in &m.bodies {
        b.cells.iter().for_each(|c| k1(c).unwrap_or_else(|e| panic!("{:?}: {e:?}", what(b))));
        k2(&b.cells).unwrap_or_else(|e| panic!("{:?}: {e:?}", what(b)));
        k3(&b.skin).unwrap_or_else(|e| panic!("{:?}: {e:?}", what(b)));
        k4(&b.cells, &b.skin).unwrap_or_else(|e| panic!("{:?}: {e:?}", what(b)));
        k5(&b.cells).unwrap_or_else(|e| panic!("{:?}: {e:?}", what(b)));
        // A claim on an instance of a definition takes from each of its bodies: a cell is of the one that has its tag there.
        let of = |c: &Cell| b.shell.get(c.parent as usize).is_some_and(|s| s.tag == c.tag);
        let around = |i: InstId| std::iter::successors(Some(i), |i| m.insts[i].parent);
        let holds = |target: InstId| b.members.iter().any(|i| around(*i).skip(1).any(|p| p == target));
        let whole = |t: InstId| matches!(m.insts[&t].kind, KindRef::Defined(_)) && holds(t);
        let own = m.claims.iter().filter(|c| b.members.contains(&c.claim.target)).flat_map(|c| &c.removed);
        let shared = m.claims.iter().filter(|c| whole(c.claim.target)).flat_map(|c| &c.removed).filter(|c| of(c));
        let taken = own.chain(shared);
        let all: Vec<_> = b.cells.iter().chain(&b.dropped).chain(taken).cloned().collect();
        k6(&b.shell, &all).unwrap_or_else(|e| panic!("{:?}: {e:?}", what(b)));
        // "Each tagged per member": a piece keeps the tag of the cell it was cut from.
        for c in &all {
            assert_eq!(c.tag, b.shell[c.parent as usize].tag, "{:?}", what(b));
        }
    }
}

/// The volume of a block's own cells.
pub fn volume(m: &Model, path: &str) -> f64 {
    let id = inst(m, path);
    body(m, path).cells.iter().filter(|c| c.tag.inst == id).map(|c| c.volume()).sum()
}

/// What is said with a code.
pub fn said(m: &Model, code: &str) -> Vec<String> {
    m.diags.iter().filter(|d| d.code == code).map(|d| d.message.clone()).collect()
}

pub fn inst(m: &Model, path: &str) -> InstId {
    m.find(path).unwrap_or_else(|| panic!("no {path} among {:?}", paths(m)))
}

pub fn info<'a>(m: &'a Model, path: &str) -> &'a InstInfo {
    &m.insts[&inst(m, path)]
}

/// The paths of all blocks but `document`, which `Site::limited` may have added.
pub fn paths(m: &Model) -> Vec<String> {
    let document = KindRef::Builtin("document".into());
    let mut all: Vec<String> = m.insts.values().filter(|i| i.kind != document).map(|i| i.path.clone()).collect();
    all.sort();
    all
}

pub fn body<'a>(m: &'a Model, path: &str) -> &'a Body {
    m.body(inst(m, path)).unwrap_or_else(|| panic!("{path} has no body"))
}

/// The corners of a body's bounds, in metres.
pub fn bounds(m: &Model, path: &str) -> (V3, V3) {
    let points = body(m, path).cells.iter().flat_map(|c| c.verts.iter().map(|v| v.to_v3()));
    let b = Aabb::from_points(points);
    (b.min, b.max)
}

/// The lattice of the kernel is finer than a micrometre.
pub fn near(a: V3, b: (f64, f64, f64)) -> bool {
    (a.x - b.0).abs() < 2e-6 && (a.y - b.1).abs() < 2e-6 && (a.z - b.2).abs() < 2e-6
}

pub fn assert_bounds(m: &Model, path: &str, low: (f64, f64, f64), high: (f64, f64, f64)) {
    let (a, b) = bounds(m, path);
    assert!(near(a, low) && near(b, high), "{path}: {a:?} to {b:?}, not {low:?} to {high:?}");
}

pub fn set_of(ran: &[String]) -> BTreeMap<String, usize> {
    let mut all = BTreeMap::new();
    for q in ran {
        *all.entry(q.clone()).or_insert(0) += 1;
    }
    all
}

pub fn id_of(doc: &Document, name: &str) -> RecordId {
    doc.records.values().find(|r| r.name.as_deref() == Some(name)).unwrap().id
}
