//! What comes out of an evaluation (2.7) and when: how little an edit of a hosted block runs, stage 5 and its readers, the
//! model that the prover, the drawings and the scene read, and what is left when something is blocked.

mod engine_common;
use engine_common::house::house;
use engine_common::*;

use std::collections::BTreeSet;
use std::sync::Arc;

use orbit_core::bundle::{EdgeKind, InstState};
use orbit_core::diag::{codes, Severity};
use orbit_core::doc::Op;
use orbit_core::draw::Prim2;
use orbit_core::eval::{Engine, Model};
use orbit_core::kinds::ViewCx;
use orbit_core::num::{V2, V3};
use proptest::prelude::*;

fn good(text: &str) -> (Site, Arc<Model>) {
    let mut s = Site::with(house(), text);
    let m = s.model();
    assert!(m.diags.iter().all(|d| d.severity != Severity::Error), "{text}{}", s.told(&m));
    sound(&m);
    (s, m)
}

fn errors(m: &Model) -> Vec<&'static str> {
    m.diags.iter().filter(|d| d.severity == Severity::Error).map(|d| d.code).collect()
}

/// Two storeys on the ground under a shed, with three windows, a column through the upper floor and a crate on it.
const HOUSE: &str = "level ground at 0\nlevel first at 3m\n\
    terrain t { outline: rect(40m, 30m, at: (-5m, -5m)), base: ground - 2m, top: ground }\n\
    floor base on ground { outline: rect(10m, 8m) }\nfloor f on first { outline: rect(10m, 8m) }\n\
    wall lower on ground along rect(10m, 8m)\nwall upper on first along rect(10m, 8m) { height: 2.5m }\n\
    roof r on [upper] { shape: shed, rise: 0.25 }\n\
    window a in lower.south at left(1m) { width: 1m, height: 1m, sill: 1m, tags: [\"front\"] }\n\
    window b in lower.south at left(4m) { width: 1m, height: 1m, sill: 1m }\n\
    window d in upper.north at left(1m) { width: 1m, height: 1m, sill: 1m }\n\
    column c on ground at (5m, 4m) { top: 6m }\nbox crate on f at (2m, 2m) { size: (1m, 1m, 1m) }\n";

// ---- Incremental over all stages (3.4) ----

/// The names of the queries that ran, but those of `block` itself.
fn beside(s: &Site, block: &str) -> BTreeSet<String> {
    let own = [format!("({block})"), format!("({block}.")];
    s.ran().into_iter().filter(|q| !own.iter().any(|o| q.contains(o))).collect()
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|n| n.to_string()).collect()
}

/// Moving one hosted box re-runs that block, its host's solid and the body, and nothing else.
#[test]
fn moving_a_window_runs_its_wall_and_nothing_else() {
    let (mut s, _) = good(HOUSE);
    let first = s.ran().len();
    for (key, value) in [("at", "left(2m)"), ("sill", "1.2m"), ("width", "1.5m"), ("height", "80cm"), ("at", "right(1m)")] {
        s.set("a", key, Some(value));
        s.model();
        assert_eq!(beside(&s, "a"), set(&["Solid(lower)", "Body(lower)"]), "{key}: {value}");
        // Each of them once.
        let ran = s.ran();
        assert!(set_of(&ran).values().all(|n| *n == 1) && ran.len() < 30 && first > 500, "{first} {ran:?}");
        sound(&s.check_scratch());
    }
}

/// The same edit from a whole document, as a file that is saved arrives.
#[test]
fn a_reset_runs_as_little_as_an_edit() {
    let (mut s, _) = good(HOUSE);
    let mut other = Site::with(house(), HOUSE);
    other.set("a", "at", Some("left(2m)"));
    s.engine.reset(&other.doc);
    s.model();
    assert_eq!(beside(&s, "a"), set(&["Solid(lower)", "Body(lower)"]));
}

/// A window that changes its wall changes both, and the wall it left is whole again.
#[test]
fn a_window_that_changes_its_wall() {
    let (mut s, before) = good(HOUSE);
    s.set("a", "in", Some("{upper}.south"));
    let m = s.check_scratch();
    let ran = beside(&s, "a");
    assert!(ran.contains("Solid(lower)") && ran.contains("Solid(upper)"), "{ran:?}");
    assert!(ran.iter().all(|q| !["Shell(", "Envelope(", "Joints("].iter().any(|n| q.starts_with(n))), "{ran:?}");
    let hole = 0.2;
    assert!((volume(&m, "lower") - volume(&before, "lower") - hole).abs() < 1e-5);
    assert!((volume(&before, "upper") - volume(&m, "upper") - hole).abs() < 1e-5);
}

/// A block that nothing cuts and that cuts nothing is alone.
#[test]
fn moving_a_crate_runs_the_crate() {
    let (mut s, _) = good(HOUSE);
    s.set("crate", "at", Some("(3m, 3m)"));
    s.model();
    assert_eq!(beside(&s, "crate"), set(&[]));
}

/// A column that passes a floor runs what it may touch: the solids, not their shapes.
#[test]
fn moving_a_column_runs_no_shell() {
    let (mut s, _) = good(HOUSE);
    s.set("c", "at", Some("(6m, 4m)"));
    let m = s.model();
    let ran = beside(&s, "c");
    let allowed = ["Solid(", "Body(", "Soffit("];
    assert!(ran.iter().all(|q| allowed.iter().any(|n| q.starts_with(n))), "{ran:?}");
    assert!(ran.contains("Body(f)") && !ran.contains("Body(r)"), "a body whose solid came out the same: {ran:?}");
    assert!((volume(&m, "f") - (20.0 - 0.09 * 0.25)).abs() < 1e-4);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 12, failure_persistence: None, ..ProptestConfig::default() })]

    /// Whatever the order of the edits, the model is the one of the document as it stands (10.7).
    #[test]
    fn edits_in_any_order(order in Just(vec![0usize, 1, 2, 3, 4, 5, 6]).prop_shuffle()) {
        let edits = [
            ("a", "at", "left(2m)"), ("c", "top", "8m"), ("f", "thickness", "30cm"), ("upper", "height", "3m"),
            ("r", "rise", "0.5"), ("t", "top", "{ground} + 50cm"), ("lower", "along", "rect(10m, 7m)"),
        ];
        let (mut s, _) = good(HOUSE);
        for i in order {
            let (block, key, value) = edits[i];
            s.set(block, key, Some(value));
            s.model();
        }
        let m = s.check_scratch();
        let mut all = Site::with(house(), HOUSE);
        for (block, key, value) in edits {
            all.set(block, key, Some(value));
        }
        prop_assert_eq!(m.hash(), {
            let mut fresh = Engine::new(house().clone());
            fresh.reset(&all.doc);
            // Not the number of the change, which both have.
            fresh.model().hash()
        });
    }
}

// ---- The hash of a model ----

/// Two copies that agree have models with one hash, and nothing that is seen is left out of it.
#[test]
fn everything_that_is_seen_is_hashed() {
    let (mut s, m) = good(HOUSE);
    let first = m.hash();
    for (block, key, value) in [
        ("a", "at", Some("left(2m)")),
        ("a", "tags", Some("[\"back\"]")),
        ("crate", "hidden", Some("true")),
        ("crate", "hidden", None),
        ("c", "automatic", Some("under")),
    ] {
        let before = s.model().hash();
        s.set(block, key, value);
        assert_ne!(s.model().hash(), before, "{block}.{key}");
    }
    for (block, key, value) in [("a", "at", Some("left(1m)")), ("a", "tags", Some("[\"front\"]")), ("c", "automatic", None)] {
        s.set(block, key, value);
    }
    let m = s.model();
    assert_eq!(m.hash(), first, "the number of changes is no part of it");
}

// ---- Stage 5 ----

/// A gauge 3 m long, 1 m wide and high, and a cutter that takes a metre of it.
const GAUGE: &str = "gauge g { width: 3m }\ncutter k at (0m, 20m) { into: g, from: 1m, to: 2m }\n";

/// `require` statements at the latest stage their expression reads.
#[test]
fn a_requirement_reads_the_finished_solid() {
    let text = format!("{GAUGE}require g.volume > 1.9 and g.volume < 2.1, \"cut\"\nrequire g.volume > 2.5, \"whole\"\n");
    let mut s = Site::with(house(), &text);
    let m = s.model();
    let all: Vec<_> = m.diags.iter().map(|d| (d.code, d.message.as_str())).collect();
    assert_eq!(all, [(codes::E_REQUIRE, "whole")]);
    let first = s.engine.document().records.values().find(|r| r.name.as_deref() == Some("g")).unwrap().id;
    s.set("k", "to", Some("1.25m"));
    let m = s.check_scratch();
    assert_eq!(errors(&m), [codes::E_REQUIRE], "and now the first: {}", s.told(&m));
    assert_eq!(m.diags[0].message, "cut");
    s.edit(vec![Op::SetField { id: first, field: "width".into(), value: None }]);
}

/// One that reads a parameter waits for no solid.
#[test]
fn a_requirement_reads_no_more_than_it_names() {
    let mut s = Site::with(house(), &format!("{GAUGE}require g.width > 2m, \"wide\"\nrequire g.volume > 1, \"big\"\n"));
    s.model();
    let names: Vec<String> = s.ran().into_iter().filter(|q| q.starts_with("Require")).collect();
    assert_eq!(names.len(), 2);
    let mut solid = vec![];
    for n in &names {
        let reads = s.engine.reads_of(n).unwrap();
        solid.push(reads.contains("Solid(g)"));
        assert!(reads.iter().any(|q| q.starts_with("Param(g.width")), "{reads:?}");
    }
    assert_eq!(solid, [false, true]);
}

fn view(state: &str, detail: &str) -> ViewCx {
    let scale = if detail == "fine" { 25.0 } else { 100.0 };
    ViewCx { kind: "plan".into(), scale, detail: detail.into(), state: state.into(), level: None, cut: Some(1.2) }
}

/// "Plan symbols", by view: the same block has another in a finer view, and none where the cut does not meet it.
#[test]
fn a_symbol_for_each_view() {
    let (mut s, m) = good(HOUSE);
    let a = inst(&m, "a");
    let mut prims = |state: &str, detail: &str| s.engine.symbol(a, &view(state, detail)).unwrap().map(|s| s.prims);
    let across = prims("cut", "medium").unwrap();
    assert!(matches!(across[..], [Prim2::Line { b, .. }] if b == V2::new(1.0, 0.0)), "{across:?}");
    assert_eq!(prims("cut", "fine").unwrap().len(), 2);
    assert_eq!(prims("above", "fine"), None);
    // It is remembered, and a kind without one is drawn as it is.
    s.engine.symbol(a, &view("cut", "fine")).unwrap();
    assert!(s.ran().is_empty(), "{:?}", s.ran());
    assert_eq!(s.engine.symbol(inst(&m, "crate"), &view("cut", "fine")).unwrap(), None);
    // It follows an edit, and asking for it is no part of the model.
    s.set("a", "width", Some("1.5m"));
    let now = s.engine.symbol(a, &view("cut", "medium")).unwrap().unwrap();
    assert!(matches!(now.prims[..], [Prim2::Line { b, .. }] if b == V2::new(1.5, 0.0)), "{now:?}");
    s.check_scratch();
    s.set("a", "width", Some("1m / 0"));
    assert!(s.engine.symbol(a, &view("cut", "medium")).is_err());
}

// ---- What is left when something is blocked (3.5) ----

/// "A blocked claimant contributes no claim": its wall is whole, a note says why, and the model fails.
#[test]
fn a_blocked_window_leaves_its_wall_whole() {
    let mut s = Site::with(house(), &HOUSE.replace("left(1m) { width: 1m, height: 1m, sill: 1m, tags", "left(1m) { width: 1m / 0, height: 1m, sill: 1m, tags"));
    let m = s.model();
    sound(&m);
    assert_eq!((info(&m, "a").state, info(&m, "lower").state), (InstState::Blocked, InstState::Evaluated));
    assert_eq!(errors(&m).len(), 1, "one mistake, one error: {}", s.told(&m));
    let notes = said(&m, codes::N_DEGRADED);
    assert!(notes.len() == 1 && notes[0].contains("`a`"), "{notes:?}");
    // 2.75 m high all round, less the other window.
    assert!((volume(&m, "lower") - (7.04 * 2.75 - 0.2)).abs() < 1e-4);
    assert!(m.bodies.iter().all(|b| !b.members.contains(&inst(&m, "a"))), "a blocked block contributes no geometry");
}

/// A floor that is blocked is no cover, no host and no target: what stood under it, on it and through it goes on or is
/// blocked, each by its own rule.
#[test]
fn a_blocked_floor() {
    let mut s = Site::with(house(), &HOUSE.replace("floor f on first { outline: rect(10m, 8m) }", "floor f on first { outline: rect(10m, 8m), thickness: 1m / 0 }"));
    let m = s.model();
    sound(&m);
    let state = |b: &str| info(&m, b).state;
    assert_eq!([state("f"), state("crate"), state("lower"), state("c")], {
        use InstState::*;
        [Blocked, Blocked, Evaluated, Evaluated]
    });
    assert_eq!(errors(&m).len(), 1, "{}", s.told(&m));
    // The wall goes on to the next level, and the column is as high as it says.
    assert!((volume(&m, "lower") - (7.04 * 3.0 - 0.4)).abs() < 1e-4, "{}", volume(&m, "lower"));
    assert!((volume(&m, "c") - 0.54).abs() < 1e-5);
    s.set("f", "thickness", None);
    let mended = s.check_scratch();
    assert!(errors(&mended).is_empty() && mended.hash() == good(HOUSE).1.hash());
}

// ---- What the others read ----

/// Scene items carry picking metadata: the record that a click selects, its path, kind, class, storey and tags.
#[test]
fn items_say_what_they_are_of() {
    let (s, m) = good(&format!("{HOUSE}group g at (20m, 0m) {{\nbox inside {{ size: (1m, 1m, 1m) }}\n}}\nbox ghost at (0m, 20m) {{ size: (1m, 1m, 1m), hidden: true }}\n"));
    let scene = m.scene();
    let item = |name: &str| scene.items.iter().find(|i| i.name == name);
    let a = item("a").unwrap();
    assert_eq!((&*a.kind, &*a.class, a.record), ("window", "window", Some(s.named("a").id)));
    assert_eq!((a.inst, a.storeys.clone()), (inst(&m, "a"), vec![inst(&m, "ground")]));
    assert_eq!(a.tags, ["front".into()]);
    assert_eq!(item("d").unwrap().storeys, [inst(&m, "first")]);
    assert!(item("g.inside").is_some() && item("ghost").is_none(), "what is hidden is not shown");
    assert!(m.body(inst(&m, "ghost")).is_some(), "and is there all the same");
    // A ray through the hole of the window meets the window, and one beside it the wall.
    let at = |x: f64| m.pick(V3::new(x, -9.0, 1.5), V3::Y).map(|h| m.insts[&h.inst].path.clone());
    assert_eq!((at(1.5).as_deref(), at(2.5).as_deref()), (Some("a"), Some("lower")));
    let (i, _) = scene.pick(V3::new(1.5, -9.0, 1.5), V3::Y).unwrap();
    assert_eq!(scene.items[i].inst, inst(&m, "a"));
}

/// The row that F1 to F3 are proved from (12.1).
#[test]
fn a_roof_has_a_row() {
    let (_, m) = good(HOUSE);
    let [row] = &m.roofs[..] else { panic!("{:?}", m.roofs) };
    let r = inst(&m, "r");
    assert_eq!(m.bodies[row.body as usize].members, [r]);
    assert_eq!((&row.members[..], row.enclosed, row.attic.is_none()), (&[r][..], true, true));
    assert_eq!((row.footprints.len(), row.extended.len(), row.edges.len()), (1, 1, 4));
    let low = &row.edges[0];
    assert_eq!((low.member, low.kind, low.plate), (0, EdgeKind::Eave, 5.5));
    // The wall under it is what it owes F3 to, over its 8 m.
    assert_eq!(low.over, [(0.0, 8.0, inst(&m, "upper"))]);
    assert!(low.abuts.is_empty());
    // Underside and top at the plate and at 3 m along: 5.5 and 6.25, and 30 cm more, measured upright.
    let (under, top) = low.planes.unwrap();
    for (x, z) in [(0.0, 5.5), (3.0, 6.25)] {
        let at = |z: f64| V3::new(x, 1.0, z);
        assert!((under.n.dot(at(z)) - under.d).abs() < 1e-9 && under.n.z < 0.0);
        assert!((top.n.dot(at(z + 0.3)) - top.d).abs() < 1e-9 && top.n.z > 0.0);
    }
    // On its own outline it encloses nothing, unless it says so; and what stands beneath is a mass it ends against.
    let shed = "level eave at 3m { storey: false }\nroof r on eave { outline: rect(4m, 4m), shape: shed, rise: 0.5 }\n";
    assert!(!good(shed).1.roofs[0].enclosed);
    let (_, m) = good("box b { size: (4m, 4m, 3m) }\nroof r on [b] { shape: shed, rise: 0.5 }\n");
    let edge = &m.roofs[0].edges[0];
    assert_eq!((edge.over.len(), &edge.abuts[..]), (0, &[(0.0, 4.0, inst(&m, "b"))][..]));
    // Two that are one have one row, with a part for each.
    let (_, m) = good(&format!("{shed}roof s on eave {{ outline: rect(4m, 4m, at: (2m, 0m)), shape: shed, rise: 0.5, joins: r }}\n"));
    assert_eq!(m.roofs.len(), 1);
    assert_eq!(m.roofs[0].members, [inst(&m, "r"), inst(&m, "s")]);
    assert_eq!(m.roofs[0].edges.iter().map(|e| e.member).collect::<Vec<_>>(), [0, 0, 0, 0, 1, 1, 1, 1]);
}

/// A view that somebody named (8.5): given by its eye, or by where it looks and from how far.
#[test]
fn cameras_are_views() {
    let (_, m) = good(
        "level ground at 0\nbox b { size: (4m, 2m, 6m) }\n\
         terrain t { outline: rect(90m, 90m), base: ground - 2m, top: ground }\n\
         camera porch { eye: (1m, -9m, 2m), target: (1m, 0m, 2m) }\ncamera far { facing: east, distance: 20m }\n\
         camera up { facing: north, distance: 5m, target: (0m, 0m, 1m) }\ncamera lost { target: (0m, 0m, 1m) }\n\
         group g at (10m, 0m) rotated 90deg {\ncamera nook { eye: (1m, 0m, 2m), target: (3m, 0m, 2m) }\n}\n",
    );
    let view = |name: &str| m.scene().views.iter().find(|v| &*v.name == name).cloned();
    let porch = view("porch").unwrap();
    assert_eq!((porch.eye, porch.target), (V3::new(1.0, -9.0, 2.0), V3::new(1.0, 0.0, 2.0)));
    // The middle of the building, without its ground.
    let far = view("far").unwrap();
    assert!(near(far.target, (2.0, 1.0, 3.0)) && near(far.eye, (-18.0, 1.0, 3.0)), "{far:?}");
    assert!(near(view("up").unwrap().eye, (0.0, -5.0, 1.0)));
    let turned = view("g.nook").unwrap();
    assert!(near(turned.eye, (10.0, 1.0, 2.0)) && near(turned.target, (10.0, 3.0, 2.0)), "{turned:?}");
    assert!(view("lost").is_none(), "it says where to look and not from where");
    assert!(!m.presentations.is_empty() && m.body(inst(&m, "porch")).is_none());
}

// ---- Any house ----

/// A house whose every part may cross another, by the numbers that say where they are.
fn any_house(n: &[f64; 12], turn: i32, how: &str) -> String {
    let [w, d, thick, rise, cx, cy, ctop, hill, px, py, wx, over] = n;
    format!(
        "level ground at 0\nlevel first at 2.8m\n\
         terrain t {{ outline: rect(30m, 30m, at: (-10m, -10m)), base: ground - 3m, top: ground + ({hill:.3}m) }}\n\
         floor base on ground {{ outline: rect({w:.3}m, {d:.3}m), thickness: {thick:.3}m }}\n\
         floor f on first {{ outline: rect({w:.3}m, {d:.3}m), thickness: {thick:.3}m }}\n\
         wall lower on ground along rect({w:.3}m, {d:.3}m)\nwall upper on first along rect({w:.3}m, {d:.3}m) {{ height: 2.2m }}\n\
         roof r on [upper] {{ shape: shed, rise: {rise:.3} }}\n\
         column c on ground at ({cx:.3}m, {cy:.3}m) {{ top: {ctop:.3}m }}\n\
         group g at ({px:.3}m, {py:.3}m) rotated {turn}deg {{\n\
         box post {{ size: (30cm, 20cm, 7m), base: -1m, automatic: {how} }}\n\
         fence h along polyline((1m, 0m), (3m, 0m), (3m, 2m)) {{ base: 2.4m, height: 1.5m, through: f }}\n}}\n\
         window v in lower.south at left({wx:.3}m) {{ width: 90cm, height: 1.2m, sill: 50cm }}\n\
         window u in r.slope at (1.5m, 1.5m) {{ width: 80cm, height: 60cm }}\n\
         wall out from ({over:.3}m, 1m) to ({over:.3}m, 12m) {{ height: 7m, under: r }}\n"
    )
}

fn check_house(n: &[f64; 12], turn: i32, how: &str) -> Result<(), TestCaseError> {
    let text = any_house(n, turn, how);
    let mut s = Site::with(house(), &text);
    let m = s.model();
    // A window may lie wholly in what something else has taken, and that is all that may be wrong.
    let wrong: Vec<_> = errors(&m).into_iter().filter(|c| *c != codes::E_RANGE).collect();
    prop_assert!(wrong.is_empty(), "{}{}", text, s.told(&m));
    let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sound(&m)));
    prop_assert!(checked.is_ok(), "{}", text);
    // What a body has lost is what the claims on it have taken, and nothing is counted twice.
    for b in &m.bodies {
        let of = |cells: &[orbit_core::kernel::Cell]| cells.iter().map(|c| c.volume()).sum::<f64>();
        let taken: f64 = m.claims.iter().filter(|c| b.members.contains(&c.claim.target)).map(|c| of(&c.removed)).sum();
        prop_assert!((of(&b.shell) - of(&b.cells) - of(&b.dropped) - taken).abs() < 1e-3, "{}", text);
    }
    Ok(())
}

fn numbers() -> impl Strategy<Value = [f64; 12]> {
    let a = (5.0..12.0f64, 5.0..12.0f64, 0.1..0.5f64, 0.05..1.0f64, 0.3..4.5f64, 0.3..4.5f64);
    let b = (2.0..11.0f64, -0.6..1.0f64, 0.5..4.0f64, 0.5..4.0f64, 0.3..3.5f64, 0.4..4.6f64);
    (a, b).prop_map(|((a, b, c, d, e, f), (g, h, i, j, k, l))| [a, b, c, d, e, f, g, h, i, j, k, l])
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn any_house_is_sound(n in numbers(), turn in 0..180i32, how in prop::sample::select(vec!["all", "under", "through", "none"])) {
        check_house(&n, turn, how)?;
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 3000, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    #[ignore = "a sweep"]
    fn any_house_is_sound_sweep(n in numbers(), turn in 0..180i32, how in prop::sample::select(vec!["all", "under", "through", "none"])) {
        check_house(&n, turn, how)?;
    }
}
