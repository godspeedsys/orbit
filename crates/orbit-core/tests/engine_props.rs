//! The property of section 14: an engine that follows edits says what a new engine says of the same document, diagnostics
//! included, after random edits and after `Engine::reset` to a randomly edited document.

mod engine_common;
use engine_common::toys::cat;
use engine_common::*;

use orbit_core::doc::{Document, Op, RecordKind};
use orbit_core::eval::Engine;
use orbit_core::expr::ExprSrc;
use orbit_core::ids::{KindRef, RecordId, Sym};
use proptest::prelude::*;

const BASE: &str = "document { module: metric, catalog: 1 }\nlevel ground at 0\nlevel upper at ground + 3m\nlet w = 2m\nlet n = 2\n\
    defaults gauge { extra: 50cm }\n\
    box a on ground at (1m, 1m) { size: (4m, 3m, 1m) }\nbox b on a { size: (a.size.x / 2, 1m, 1m) }\n\
    group g at (10m, 0m) rotated 90deg {\n  box c at (1m, 0m) { size: (w, w, 1m) }\n  gauge d on c { width: w }\n}\n\
    for i in 0..n {\n  gauge e at (i * 3m, 20m) { like: g.d }\n}\nif n < 3 {\n  box f on upper { size: (1m, 1m, 1m) }\n}\n\
    gauge h at (0m, 30m) { like: g.d, width: w }\ncutter k at (0m, 40m) { into: a, from: 2m, to: 3m }\n\
    probe p at b.sw { length: w, point: a.ne, bool: n == 2 }\nrequire a.size.x > w, \"too narrow: \" + text(w)\ncensus z at (0m, 50m)\n\
    define post {\n  param tall: Length | auto = auto\n  param wide: Length = w / 4\n  let sole = wide / 2\n\
    box m { size: (wide, wide), height: 1m }\n  box o on m { size: (sole, sole, 20cm), material: glass }\n\
    for i in 0..n {\n  cutter q at (i * 1m, 5m) { into: m, from: 10cm, to: 20cm }\n}\n}\n\
    define pair { post r\n  post s at (2m, 0m) { wide: 1m } }\npost t on a at (0m, 0m)\npair u at (0m, 60m)\n";

const NAMES: [&str; 24] = [
    "ground", "upper", "w", "n", "a", "b", "g", "c", "d", "e", "f", "h", "k", "p", "post", "m", "o", "q", "pair", "r", "s", "t", "u", "sole",
];

/// A field with a value: sound ones, ones that change nothing, and every kind of mistake, cycles among them.
const FIELDS: [(&str, &str); 59] = [
    ("size", "(3m, 3m, 2m)"),
    ("size", "(4m, 3m, 1m)"),
    ("size", "({w}, {w} / 2, 1m)"),
    ("size", "({b}.size.x + 1m, 2m, 1m)"),
    ("size", "(1m, 2, 1m)"),
    ("size", "(0m, 1m, 1m)"),
    ("size", "(1m, 1m)"),
    ("size", "(1m / ({n} - 2), 1m, 1m)"),
    ("at", "(2m, 2m)"),
    ("at", "(1000mm, 100cm)"),
    ("at", "{a}.ne + (1m, 0)"),
    ("at", "{g}.center"),
    ("at", "world(5m, 5m)"),
    ("at", "0"),
    ("at", "4m"),
    ("on", "{a}"),
    ("on", "{c}"),
    ("on", "{g}"),
    ("on", "{upper}"),
    ("rotated", "30deg"),
    ("facing", "north"),
    ("mirror", "x"),
    ("width", "{w} * 2"),
    ("width", "{h}.span"),
    ("like", "{h}"),
    ("like", "{d}"),
    ("extra", "{w}"),
    ("from", "10cm"),
    ("to", "9m"),
    ("into", "{b}"),
    ("into", "{c}"),
    ("tags", "[\"egress\", \"x\"]"),
    ("hidden", "true"),
    ("material", "steel"),
    ("height", "3m"),
    ("top", "{upper}"),
    ("base", "50cm"),
    ("tilt", "3deg"),
    ("nonsense", "1"),
    ("value", "3"),
    ("through", "{a}"),
    ("through", "[{b}, {g}]"),
    ("cut_by", "{b}"),
    ("fuse", "{a}"),
    ("under", "{f}"),
    ("under", "{a}"),
    ("clear", "10cm"),
    ("wide", "2m"),
    ("wide", "{w} * 1m"),
    ("at", "{t}.o.ne"),
    ("at", "{u}.s.m.center"),
    ("size", "({sole}, {sole}, 1m)"),
    ("into", "{t}"),
    ("through", "{t}"),
    ("through", "{u}"),
    ("fuse", "{m}"),
    ("materials", "{ m: steel }"),
    ("on", "{t}"),
    ("height", "{sole} * 4"),
];

#[derive(Clone, Debug)]
enum Step {
    Set(usize, usize),
    Clear(usize, usize),
    Value(usize, usize),
    Rename(usize, usize),
    Delete(usize),
    Restore(usize),
    Move(usize, Option<usize>),
    Insert(usize, u8),
    /// A block of a definition: it may close a ring.
    Place(usize, u8),
}

fn step() -> impl Strategy<Value = Step> {
    let who = || 0..NAMES.len();
    prop_oneof![
        8 => (who(), 0..FIELDS.len()).prop_map(|(a, b)| Step::Set(a, b)),
        2 => (who(), 0..FIELDS.len()).prop_map(|(a, b)| Step::Clear(a, b)),
        3 => (2..4usize, 0..6usize).prop_map(|(a, b)| Step::Value(a, b)),
        1 => (who(), 0..4usize).prop_map(|(a, b)| Step::Rename(a, b)),
        2 => who().prop_map(Step::Delete),
        2 => who().prop_map(Step::Restore),
        1 => (who(), prop_oneof![Just(None), Just(Some(6usize)), Just(Some(14usize)), Just(Some(18usize))]).prop_map(|(a, b)| Step::Move(a, b)),
        1 => (who(), any::<u8>()).prop_map(|(a, b)| Step::Insert(a, b)),
        2 => (who(), any::<u8>()).prop_map(|(a, b)| Step::Place(a, b)),
    ]
}

/// The records of the names above in the first document: they keep their ids whatever they are called later.
fn ids(doc: &Document) -> Vec<RecordId> {
    NAMES.iter().map(|n| id_of(doc, n)).collect()
}

fn op(step: &Step, ids: &[RecordId]) -> Op {
    let text = |t: &str| {
        let mut t = t.to_string();
        for (name, id) in NAMES.iter().zip(ids) {
            t = t.replace(&format!("{{{name}}}"), &id.spelled());
        }
        Some(ExprSrc(t.as_str().into()))
    };
    let set = |who: usize, field: &str, value| Op::SetField { id: ids[who], field: field.into(), value };
    match step {
        Step::Set(who, f) => set(*who, FIELDS[*f].0, text(FIELDS[*f].1)),
        Step::Clear(who, f) => set(*who, FIELDS[*f].0, None),
        // `w` is a length and `n` a count; the last two make a ring and a mistake.
        Step::Value(2, i) => set(2, "value", text(["2m", "200cm", "3m", "50cm", "{h}.span", "true"][*i])),
        Step::Value(who, i) => set(*who, "value", text(["2", "3", "0", "1 + 1", "5", "{n} + 1"][*i])),
        Step::Rename(who, i) => Op::SetName { id: ids[*who], name: Some(["a", "b", "zeta", "new"][*i].into()) },
        Step::Delete(who) => Op::Delete { id: ids[*who] },
        Step::Restore(who) => Op::Restore { id: ids[*who] },
        Step::Move(who, parent) => Op::Move { id: ids[*who], parent: parent.map(|p| ids[p]), after: None },
        Step::Insert(after, n) => Op::Insert {
            id: RecordId(0xF000 + u128::from(*n)),
            parent: None,
            after: Some(ids[*after]),
            kind: RecordKind::Block(KindRef::Builtin("box".into())),
            name: Some(Sym::from(format!("new{n}").as_str())),
            fields: [(Sym::from("size"), text("({w}, 1m, 1m)").unwrap())].into(),
            note: None,
        },
        Step::Place(parent, n) => Op::Insert {
            id: RecordId(0xE000 + u128::from(*n)),
            parent: Some(ids[[6, 14, 18][parent % 3]]),
            after: None,
            kind: RecordKind::Block(KindRef::Defined(ids[[14, 18][usize::from(n % 2)]])),
            name: Some(Sym::from(format!("made{n}").as_str())),
            fields: Default::default(),
            note: None,
        },
    }
}

/// Applies the steps one after another and compares after each; then goes to the document of `other` in one step.
fn follow(steps: &[Step], other: &[Step]) {
    let mut s = Site::with(cat(), BASE);
    let first = s.model();
    assert!(first.diags.is_empty(), "{}", s.told(&first));
    let ids = ids(&s.doc);
    for step in steps {
        // An edit may be refused or adjusted; both sides have the document that comes of it.
        let change = s.change(vec![op(step, &ids)]);
        s.engine.apply(&change);
        s.check_scratch();
    }
    let mut t = Site::with(cat(), BASE);
    let ops: Vec<Op> = other.iter().map(|s| op(s, &ids)).collect();
    let change = t.change(ops);
    t.doc.apply(&change);
    s.engine.reset(&t.doc);
    s.check_scratch();
    // And back, over everything the engine still remembers.
    let base = Site::with(cat(), BASE).doc;
    s.engine.reset(&base);
    let m = s.check_scratch();
    assert_eq!(m.hash(), first.hash());
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn following_edits_is_starting_again(
        steps in prop::collection::vec(step(), 1..8),
        other in prop::collection::vec(step(), 1..5),
    ) {
        follow(&steps, &other);
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 5000, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    #[ignore = "a long sweep"]
    fn following_edits_is_starting_again_at_length(
        steps in prop::collection::vec(step(), 1..25),
        other in prop::collection::vec(step(), 1..12),
    ) {
        follow(&steps, &other);
    }
}

/// Every field of the table on every block, one at a time, and back: a sweep that no random choice leaves out. `part` of
/// `of` takes some of them.
fn alone_and_undone(part: usize, of: usize) {
    let mut s = Site::with(cat(), BASE);
    let whole = s.model();
    let ids = ids(&s.doc);
    for (who, id) in ids.iter().enumerate() {
        for f in (0..FIELDS.len()).filter(|f| (who + f) % of == part) {
            let key = Sym::from(FIELDS[f].0);
            let old = s.doc.records[id].fields.get(&key).and_then(|f| f.value.clone());
            let change = s.change(vec![op(&Step::Set(who, f), &ids)]);
            s.engine.apply(&change);
            s.model();
            if (who + f) % 3 == 0 {
                s.check_scratch();
            }
            let back = s.change(vec![Op::SetField { id: *id, field: key, value: old }]);
            s.engine.apply(&back);
            assert_eq!(s.model().hash(), whole.hash(), "{} {:?}", NAMES[who], FIELDS[f]);
        }
    }
    assert_eq!(s.engine.model().diags, whole.diags);
}

#[test]
fn each_edit_alone_and_undone() {
    alone_and_undone(0, 5);
}

#[test]
#[ignore = "the rest of the sweep"]
fn each_edit_alone_and_undone_at_length() {
    for part in 1..5 {
        alone_and_undone(part, 5);
    }
}

/// The hash of a model is that of what it holds, not of how it came about (10.7).
#[test]
fn equal_documents_have_equal_hashes() {
    let one = Site::with(cat(), BASE).model();
    let two = Site::with(cat(), BASE).model();
    assert_eq!(one.hash(), two.hash());
    // Another order of the same edits, the same model.
    let run = |steps: &[Step]| {
        let mut s = Site::with(cat(), BASE);
        let ids = ids(&s.doc);
        s.model();
        for step in steps {
            let change = s.change(vec![op(step, &ids)]);
            s.engine.apply(&change);
            s.model();
        }
        s.engine.model().hash()
    };
    let (a, b, c) = (Step::Set(4, 0), Step::Set(7, 2), Step::Value(2, 2));
    assert_eq!(run(&[a.clone(), b.clone(), c.clone()]), run(&[c, a.clone(), b]));
    assert_ne!(run(&[a]), one.hash());
    let mut e = Engine::new(cat().clone());
    let empty = e.model().hash();
    assert_ne!(empty, one.hash());
}

/// A document of 5000 blocks: prints how long it takes from scratch and after one edit. Run with `--nocapture`.
#[test]
#[ignore = "a measurement"]
fn a_large_document() {
    let mut text = String::from("level ground at 0\nlet w = 1m\n");
    for i in 0..2500 {
        let (x, y) = (i % 50 * 3, i / 50 * 3);
        text += &format!("box a{i} on ground at ({x}m, {y}m) {{ size: (w, 1m, 1m) }}\nbox b{i} on a{i} {{ size: (a{i}.size.x / 2, 50cm, 1m) }}\n");
    }
    let clock = std::time::Instant::now();
    let mut s = Site::new(&text);
    println!("read: {:?}", clock.elapsed());
    let clock = std::time::Instant::now();
    let m = s.model();
    println!("from scratch: {:?}, {} queries", clock.elapsed(), s.ran().len());
    assert_eq!(m.bodies.len(), 5000);
    let clock = std::time::Instant::now();
    s.set("a7", "size", Some("(2m, 1m, 1m)"));
    let m = s.model();
    println!("one edit: {:?}, {} queries", clock.elapsed(), s.ran().len());
    assert_bounds(&m, "b7", (21.5, 0.25, 1.0), (22.5, 0.75, 2.0));
    if std::env::var("AGAIN").is_ok() {
        for i in 0..20 {
            s.set("a7", "size", Some(if i % 2 == 0 { "(3m, 1m, 1m)" } else { "(2m, 1m, 1m)" }));
            s.model();
        }
    }
    let clock = std::time::Instant::now();
    s.set("w", "value", Some("1.5m"));
    s.model();
    println!("an edit that reaches all: {:?}, {} queries", clock.elapsed(), s.ran().len());
}

/// What the sweep found: a field that is set on a definition after it was deleted is no matter of anybody's.
#[test]
fn a_deleted_definition() {
    let mut s = Site::with(cat(), BASE);
    let whole = s.model();
    let ids = ids(&s.doc);
    let pair = NAMES.iter().position(|n| *n == "pair").unwrap();
    let change = s.change(vec![op(&Step::Delete(pair), &ids)]);
    s.engine.apply(&change);
    let m = s.check_scratch();
    let codes: Vec<_> = m.diags.iter().map(|d| d.code).collect();
    assert_eq!(codes, ["E-REF-DANGLING"], "{}", s.told(&m));
    // Its instance is there, and has no blocks to speak of.
    assert!(m.find("u").is_some() && !paths(&m).iter().any(|p| p.starts_with("u.")), "{:?}", paths(&m));
    let change = s.change(vec![op(&Step::Set(pair, 0), &ids)]);
    s.engine.apply(&change);
    assert_eq!(s.check_scratch().diags, m.diags);
    let change = s.change(vec![op(&Step::Clear(pair, 0), &ids), op(&Step::Restore(pair), &ids)]);
    s.engine.apply(&change);
    assert_eq!(s.check_scratch().hash(), whole.hash());
}
