//! A slice through every stage: OIL text goes through `lang::bare`, the engine, the model and the scene to a picture; then
//! one field is edited, and only what the edit reaches is evaluated again.
//!
//! The pictures need a GPU adapter; without one that part prints why and passes. They go to the test directory of the
//! target, or to `ENGINE_DUMP` when it is set.
#![allow(dead_code)]

#[path = "../src/render/camera.rs"]
mod camera;
#[path = "../src/render/fixtures.rs"]
mod fixtures;
#[path = "../src/render/gpu_scene.rs"]
mod gpu_scene;
#[path = "../src/render/headless.rs"]
mod headless;
#[path = "../src/render/passes.rs"]
mod passes;
#[path = "../src/render/pipeline.rs"]
mod pipeline;
#[path = "../src/render/views.rs"]
mod views;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use image::RgbaImage;
use orbit_core::doc::{Change, Document, Op, APPLY_REV, OP_FORMAT};
use orbit_core::eval::{Engine, InstState, Model};
use orbit_core::expr::ExprSrc;
use orbit_core::ids::{ChangeId, RecordId, ReplicaId};
use orbit_core::kinds::Catalog;
use orbit_core::lang::{bare, bare_with};
use orbit_core::num::{Aabb, V3};

use headless::{qa_set, Headless, NoAdapter};
use passes::FrameSettings;

/// The unit tests inside the included modules ask the crate for a scratch directory.
fn test_dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("engine_slice").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("cannot create a test directory");
    dir
}

/// A yard with a slab, a tower on it, a turned box on the tower whose size is taken from the tower's, a deck at the upper
/// level, and a turned group of two.
const YARD: &str = "document {
  units: metric
  module: metric
  catalog: 1
}

level ground at 0
level upper at ground + 3m

box slab on ground at (0m, 0m) {
  size: (10m, 8m, 20cm)
  material: concrete
}

box tower on slab at (1m, 1m) {
  size: (4m, 3m, 2.8m)
  material: brick
}

box crown on tower rotated 30deg {
  size: (tower.size.x / 2, 1.5m, 1m)
  material: timber
}

box deck on upper at (6m, 1m) {
  size: (3m, 3m, 15cm)
  material: steel
}

group yard at (12m, 1m) rotated 20deg {
  box bench on ground at (0m, 0m) {
    size: (2m, 60cm, 45cm)
    material: timber
  }
  box pot on bench {
    size: (40cm, 40cm, 50cm)
    material: slate
  }
}

require crown.top > upper, \"the crown has to stand above the upper level\"
";

fn id_of(doc: &Document, name: &str) -> RecordId {
    let mut named = doc.records.values().filter(|r| r.name.as_deref() == Some(name));
    named.next().unwrap_or_else(|| panic!("nothing is called {name}")).id
}

fn volume(m: &Model, path: &str) -> f64 {
    let b = m.body(m.find(path).unwrap()).unwrap();
    b.cells.iter().map(|c| c.volume()).sum()
}

fn bounds(m: &Model, path: &str) -> (V3, V3) {
    let b = m.body(m.find(path).unwrap()).unwrap();
    let b = Aabb::from_points(b.cells.iter().flat_map(|c| c.verts.iter().map(|v| v.to_v3())));
    (b.min, b.max)
}

fn assert_near(a: (V3, V3), b: [f64; 6]) {
    let a = [a.0.x, a.0.y, a.0.z, a.1.x, a.1.y, a.1.z];
    assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 5e-6), "{a:?}, not {b:?}");
}

/// The extreme corners of a rectangle of w by d about a centre, turned by an angle.
fn turned(c: (f64, f64), (w, d): (f64, f64), degrees: f64) -> (f64, f64, f64, f64) {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (x, y) = ((w * cos + d * sin) / 2.0, (w * sin + d * cos) / 2.0);
    (c.0 - x, c.1 - y, c.0 + x, c.1 + y)
}

fn pictures(m: &Model, name: &str) -> Option<Vec<(&'static str, RgbaImage)>> {
    let mut gpu = match Headless::new() {
        Ok(gpu) => gpu,
        Err(e) if e.is::<NoAdapter>() => {
            eprintln!("skipped: {NoAdapter}");
            return None;
        }
        Err(e) => panic!("{e:#}"),
    };
    let scene = m.scene();
    let set = qa_set(&mut gpu, &scene, &FrameSettings::default(), (960, 640)).expect("the pictures render");
    let dir = std::env::var("ENGINE_DUMP").map_or_else(|_| test_dir(name), PathBuf::from);
    std::fs::create_dir_all(&dir).expect("the directory for pictures");
    for (view, picture) in &set {
        let to = dir.join(format!("{name}_{view}.png"));
        picture.save(&to).expect("the picture is written");
        assert!(std::fs::metadata(&to).expect("the picture is there").len() > 1000);
    }
    Some(set)
}

#[test]
fn from_text_to_a_picture_and_an_edit() {
    let source = bare("yard.oil", YARD);
    let catalog = Catalog::builtin(1);
    let mut engine = Engine::new(catalog.clone());
    engine.reset(&source);
    let first = engine.model();
    assert!(first.diags.is_empty(), "{:#?}", first.diags);
    assert!(first.insts.values().all(|i| i.state == InstState::Evaluated));

    // Where everything stands, worked out by hand.
    assert_eq!(first.bodies.len(), 6);
    assert_near(bounds(&first, "slab"), [0.0, 0.0, 0.0, 10.0, 8.0, 0.2]);
    assert_near(bounds(&first, "tower"), [1.0, 1.0, 0.2, 5.0, 4.0, 3.0]);
    assert_near(bounds(&first, "deck"), [6.0, 1.0, 3.0, 9.0, 4.0, 3.15]);
    // The crown is centred on the tower, whose middle is (3, 2.5), and half as wide as it.
    let (a, b, c, d) = turned((3.0, 2.5), (2.0, 1.5), 30.0);
    assert_near(bounds(&first, "crown"), [a, b, 3.0, c, d, 4.0]);
    assert!((volume(&first, "crown") - 3.0).abs() < 1e-4);
    // The middle of the bench is (1, 0.3) in the yard, which stands at (12, 1) and is turned by 20 degrees.
    let (sin, cos) = 20f64.to_radians().sin_cos();
    let middle = (12.0 + cos - 0.3 * sin, 1.0 + sin + 0.3 * cos);
    let (a, b, c, d) = turned(middle, (2.0, 0.6), 20.0);
    assert_near(bounds(&first, "yard.bench"), [a, b, 0.0, c, d, 0.45]);
    let (a, b, c, d) = turned(middle, (0.4, 0.4), 20.0);
    assert_near(bounds(&first, "yard.pot"), [a, b, 0.45, c, d, 0.95]);

    let scene = first.scene();
    assert_eq!(scene.items.len(), 6);
    let before = pictures(&first, "slice");

    // Nothing has changed, so nothing runs.
    engine.model();
    assert!(engine.ran().is_empty(), "{:?}", engine.ran());

    // The tower gets a metre longer. The crown takes its width from it and stands in its middle; nothing else does.
    let tower = id_of(engine.document(), "tower");
    let edit = Change {
        id: ChangeId(1),
        replica: ReplicaId(1),
        prev: ChangeId(0),
        base_seq: engine.document().seq,
        base_hash: [0; 32],
        format: OP_FORMAT,
        apply_rev: APPLY_REV,
        label: "a longer tower".into(),
        ops: vec![Op::SetField { id: tower, field: "size".into(), value: Some(ExprSrc("(5m, 3m, 2.8m)".into())) }],
    };
    engine.apply(&edit);
    let second = engine.model();
    let mut runs: BTreeMap<&str, usize> = BTreeMap::new();
    for q in engine.ran() {
        *runs.entry(q).or_default() += 1;
    }
    assert!(runs.values().all(|n| *n == 1), "a query runs once in a revision: {runs:#?}");
    for q in [
        "Param(tower.size)",
        "PlanExtent(tower)",
        "Envelope(tower)",
        "Shell(tower)",
        "Solid(tower)",
        "Body(tower)",
        "Param(crown.size)",
        "PlanExtent(crown)",
        "PlanLocal(crown)",
        "Placed(crown)",
        "Envelope(crown)",
        "Body(crown)",
    ] {
        assert!(runs.contains_key(q), "{q} has to run: {runs:#?}");
    }
    let untouched = ["slab", "deck", "yard", "bench", "pot", "ground", "upper"];
    for q in runs.keys() {
        assert!(!untouched.iter().any(|n| q.contains(n)), "the edit does not reach {q}");
    }
    // The height of the tower is as it was, so what only asks for that is not run.
    for q in ["Top(tower)", "Placed(tower)", "Vertical(crown)", "Top(crown)"] {
        assert!(!runs.contains_key(q), "{q} did not have to run");
    }

    assert!(second.diags.is_empty(), "{:#?}", second.diags);
    assert_near(bounds(&second, "tower"), [1.0, 1.0, 0.2, 6.0, 4.0, 3.0]);
    let (a, b, c, d) = turned((3.5, 2.5), (2.5, 1.5), 30.0);
    assert_near(bounds(&second, "crown"), [a, b, 3.0, c, d, 4.0]);
    assert_near(bounds(&second, "yard.pot"), {
        let (a, b, c, d) = turned(middle, (0.4, 0.4), 20.0);
        [a, b, 0.45, c, d, 0.95]
    });

    // The same document in a new engine is the same model.
    let mut fresh = Engine::new(catalog);
    fresh.reset(engine.document());
    let scratch: Arc<Model> = fresh.model();
    assert!(*scratch == *second);
    assert_eq!(scratch.hash(), second.hash());
    assert_ne!(first.hash(), second.hash());

    if let (Some(before), Some(after)) = (before, pictures(&second, "slice_edited")) {
        for ((view, a), (_, b)) in before.iter().zip(&after) {
            let changed = a.pixels().zip(b.pixels()).filter(|(a, b)| a != b).count();
            assert!(changed > 500, "{view}: a tower that is a metre longer has to show, {changed} pixels do");
        }
    }
}

/// A mistake leaves the rest of the yard standing, and names its place in the text.
#[test]
fn a_mistake_in_the_text_stops_its_block_only() {
    let catalog = Catalog::builtin(1);
    let source = bare_with("yard.oil", &YARD.replace("(tower.size.x / 2, 1.5m, 1m)", "(tower.size.x / 2, 1.5, 1m)"), &catalog);
    let mut engine = Engine::new(catalog);
    engine.reset(&source.doc);
    let m = engine.model();
    assert_eq!(m.diags.len(), 1, "{:#?}", m.diags);
    assert_eq!(m.diags[0].code, "E-UNIT-MISSING");
    let at = source.map.locate(m.diags[0].at.as_ref().unwrap()).unwrap();
    assert_eq!((at.line, YARD.lines().nth(at.line as usize - 1).unwrap().trim_start().starts_with("size:")), (21, true));
    assert_eq!(m.bodies.len(), 5);
    assert!(m.body(m.find("crown").unwrap()).is_none());
}
