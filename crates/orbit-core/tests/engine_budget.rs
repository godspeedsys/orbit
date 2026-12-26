//! Limits and budgets (3.3, 14): what a document of ten thousand boxes takes, what an edit in it takes, and what happens at
//! the end of each limit where definitions are concerned. The times are for a release build; a debug build prints them, and
//! checks how many queries ran, which does not depend on the machine.

mod engine_common;
use engine_common::*;

use std::time::{Duration, Instant};

use orbit_core::eval::Limits;

/// `n` boxes in rows of a hundred, each written by itself, with a shared value and a level; every tenth stands on the one
/// before it.
fn boxes(n: usize) -> String {
    let mut text = String::from("level ground at 0\nlet w = 1m\ndefaults box { material: timber }\n");
    for i in 0..n {
        let (x, y) = (i % 100 * 3, i / 100 * 3);
        text += &match i % 10 {
            9 => format!("box b{i} on b{} at (0, 0) {{ size: (w / 2, 50cm, 1m) }}\n", i - 1),
            _ => format!("box b{i} on ground at ({x}m, {y}m) {{ size: (w, 1m, 1m) }}\n"),
        };
    }
    text
}

fn timed<T>(what: &str, f: impl FnOnce() -> T) -> (T, Duration) {
    let clock = Instant::now();
    let v = f();
    let t = clock.elapsed();
    println!("{what}: {t:?}");
    (v, t)
}

/// The shortest of some runs: what the work takes, and not what else the machine does.
fn shortest(times: &[Duration]) -> Duration {
    times.iter().min().copied().unwrap_or_default()
}

fn many(n: usize) {
    let text = boxes(n);
    let (mut s, _) = timed("read", || Site::new(&text));
    let (m, whole) = timed("evaluated from scratch", || s.model());
    println!("{} queries", s.ran().len());
    assert!(m.diags.is_empty(), "{}", s.told(&m));
    assert_eq!(m.bodies.len(), n);
    drop(m);

    // Moving a block that carries another, there and back.
    let mut times = Vec::new();
    let runs = std::env::var("REPEAT").ok().and_then(|n| n.parse().ok()).unwrap_or(6);
    for i in 0..runs {
        let at = if i % 2 == 0 { "(25m, 1m)" } else { "(24m, 0m)" };
        s.set("b8", "at", Some(at));
        let (m, t) = timed("moved one", || s.model());
        times.push(t);
        assert!(s.ran().len() < 100, "{} queries: {:?}", s.ran().len(), s.ran());
        assert_eq!(bounds(&m, "b9").0.x, if i % 2 == 0 { 25.0 } else { 24.0 });
    }
    // Asking again without an edit.
    let (_, same) = timed("asked again", || s.model());
    if !cfg!(debug_assertions) {
        assert!(shortest(&times) < Duration::from_millis(100), "{times:?}");
        assert!(same < Duration::from_millis(1));
        println!("from scratch: {whole:?}");
    }
}

/// "Moving one window re-evaluates in under 100 ms" (14), here one box of a thousand; the ten thousand are below.
#[test]
fn a_thousand_boxes() {
    many(1000);
}

/// Run in release: `cargo test --release -p orbit-core --test engine_budget -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn ten_thousand_boxes() {
    many(10_000);
}

/// The same number of blocks out of a loop and out of definitions.
#[test]
#[ignore = "a measurement"]
fn ten_thousand_blocks_of_definitions() {
    let text = "let w = 1m\ndefine pair { param wide: Length = 1m\n box a { size: (wide, w, 1m), material: timber }\n\
                box b on a at (0, 0) { size: (wide / 2, w, 1m), material: glass } }\n\
                for i in 0..100 { for j in 0..33 { pair p at (i * 3m, j * 3m) { wide: 1m + j * 1cm } } }\npair one at (0m, 200m)\n";
    let mut s = Site::new(text);
    let (m, _) = timed("evaluated from scratch", || s.model());
    println!("{} queries, {} instances", s.ran().len(), m.insts.len());
    assert!(m.diags.is_empty(), "{}", s.told(&m));
    let mut times = Vec::new();
    for i in 0..6 {
        s.set("one", "at", Some(if i % 2 == 0 { "(1m, 200m)" } else { "(0m, 200m)" }));
        let (_, t) = timed("moved one", || s.model());
        times.push(t);
    }
    if !cfg!(debug_assertions) {
        assert!(shortest(&times) < Duration::from_millis(100), "{times:?}");
    }
}

// ---- Limits (3.3) ----

/// "A document yields at most 200,000 instances … each limit has its own diagnostic naming the record that hit it", for a
/// definition that uses another ten times, and that one another.
#[test]
fn definitions_that_multiply() {
    let mut text = String::from("define d0 { box b { size: (1m, 1m, 1m) } }\n");
    for i in 1..8 {
        text += &format!("define d{i} {{ for i in 0..10 {{ d{} x at (i * 1m, 0m) }} }}\n", i - 1);
    }
    text += "d7 whole\n";
    let limits = Limits { instances: 5000, ..Limits::default() };
    let mut s = Site::limited(builtin(), &text, limits);
    let m = s.model();
    let told = said(&m, "E-INSTANCE-LIMIT");
    assert_eq!(told.len(), 1, "{}", s.told(&m));
    assert!(m.insts.len() <= 5000, "{}", m.insts.len());
}

/// "Instantiation nests at most 64 deep", through definitions as through groups.
#[test]
fn definitions_nest_at_most_64_deep() {
    let nested = |n: usize| {
        let mut text = String::from("define d0 { box b { size: (1m, 1m, 1m) } }\n");
        for i in 1..n {
            text += &format!("define d{i} {{ d{} x }}\n", i - 1);
        }
        text + &format!("d{} whole\n", n - 1)
    };
    // `whole` is the first, and its box the last of n + 1.
    let (_, m) = Site::good(&nested(63));
    assert_eq!(m.bodies.len(), 1);
    let mut s = Site::new(&nested(66));
    let m = s.model();
    assert_eq!(said(&m, "E-DEPTH").len(), 1, "{}", s.told(&m));
    assert!(m.bodies.is_empty());
}
