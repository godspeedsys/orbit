//! Random documents (14): whatever a document says, its evaluation comes to an end without a panic, gives bodies that hold
//! the invariants of 5.1, is the same when it is done again, in another process too, and is what an engine arrives at that
//! held another document before.
//!
//! A document is made from a list of numbers, each of which chooses one of a few things to write, so that a shorter list is
//! a shorter document. Most of what is written is sound; one choice in some eight is a mistake.

mod engine_common;
use engine_common::house::house;
use engine_common::toys::cat;
use engine_common::*;

use std::sync::Arc;

use orbit_core::diag::{codes, Diag};
use orbit_core::eval::{Engine, Fingerprint, InstState, Limits, Model};
use orbit_core::ids::KindRef;
use orbit_core::kinds::Catalog;
use proptest::prelude::*;

const HOUSE: [&str; 6] = ["wall", "column", "floor", "roof", "fence", "window"];

/// Writes a document from numbers.
struct Writer<'n> {
    numbers: std::slice::Iter<'n, u16>,
    out: String,
    /// what may be named where the writer stands: blocks, lengths and counts
    blocks: Vec<String>,
    lengths: Vec<String>,
    counts: Vec<String>,
    kinds: Vec<String>,
    house: bool,
    made: usize,
}

impl Writer<'_> {
    fn next(&mut self, n: usize) -> usize {
        self.numbers.next().map_or(0, |x| usize::from(*x) % n)
    }

    fn one<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.next(of.len())]
    }

    fn named(&mut self, from: fn(&Self) -> &Vec<String>) -> Option<String> {
        let n = from(self).len();
        let i = if n == 0 { return None } else { self.next(n) };
        Some(from(self)[i].clone())
    }

    fn fresh(&mut self) -> String {
        self.made += 1;
        // Now and then a name that is taken already.
        if self.next(40) == 39 { "x1".into() } else { format!("x{}", self.made) }
    }

    /// Whether something wrong is written here.
    fn wrong(&mut self) -> bool {
        self.next(60) == 59
    }

    fn length(&mut self, deep: usize) -> String {
        if self.wrong() {
            return self.wrong_length();
        }
        match self.next(if deep > 2 { 8 } else { 17 }) {
            0..=5 => self.one(&["1m", "50cm", "2.5m", "10cm", "3m", "80cm", "0.123m", "4ft"]).into(),
            6 | 7 => self.named(|w| &w.lengths).unwrap_or("70cm".into()),
            8 | 9 => format!("({} + {})", self.length(deep + 1), self.length(deep + 1)),
            10 => format!("abs({} - {})", self.length(deep + 1), self.length(deep + 1)),
            11 => format!("({} * {})", self.length(deep + 1), self.count(deep + 1)),
            12 => format!("({} / {})", self.length(deep + 1), self.count(deep + 1)),
            13 => format!("max({}, {})", self.length(deep + 1), self.length(deep + 1)),
            14 => format!("(if {} > {} then {} else {})", self.count(9), self.count(9), self.length(deep + 1), self.length(deep + 1)),
            15 | 16 => match self.named(|w| &w.blocks) {
                Some(b) => format!("{b}.height"),
                None => "60cm".into(),
            },
            _ => "1.2m".into(),
        }
    }

    fn wrong_length(&mut self) -> String {
        match self.next(3) {
            0 => format!("{}.{}", self.block(), self.one(&["size.x", "size.z", "width", "wide", "span", "nothing"])),
            1 => self.one(&["-1m", "0m", "3", "true", "\"text\"", "1m * 1m", "(1m, 1m)", "none", "auto", "90deg"]).into(),
            _ => self.one(&["self.height", "self.size.x", "host.thickness", "parent.width", "unknown_name", "1e300 * 1m", "1m / 0"]).into(),
        }
    }

    fn count(&mut self, deep: usize) -> String {
        if self.wrong() {
            return self.one(&["-1", "1.5", "2m", "len(x1)", "0"]).into();
        }
        match self.next(if deep > 2 { 6 } else { 8 }) {
            0..=3 => self.one(&["1", "2", "3", "4", "5"]).into(),
            4 | 5 => self.named(|w| &w.counts).unwrap_or("2".into()),
            6 => format!("({} + {})", self.count(deep + 1), self.count(deep + 1)),
            _ => format!("(1 + floor({} / {}))", self.length(deep + 1), self.length(deep + 1)),
        }
    }

    fn point(&mut self) -> String {
        if self.wrong() {
            return self.one(&["(1m, 2m, 3m)", "4", "center", "left(1m)", "x1.front", "x1.nowhere"]).into();
        }
        match self.next(10) {
            0..=6 => format!("({}, {})", self.length(1), self.length(1)),
            7 | 8 => match self.named(|w| &w.blocks) {
                Some(b) => format!("{b}.{}", self.one(&["center", "ne", "sw + (1m, 0m)"])),
                None => "(0, 0)".into(),
            },
            _ => format!("world({}, {})", self.length(2), self.length(2)),
        }
    }

    fn block(&mut self) -> String {
        self.named(|w| &w.blocks).unwrap_or("x1".into())
    }

    /// The fields that every kind takes.
    fn more(&mut self, out: &mut Vec<String>) {
        for _ in 0..self.next(3) {
            if self.wrong() {
                let bad = ["material: nothing", "rotated: 1m", "facing: up", "clear: -1cm", "mirror: x", "tilt: 2", "nonsense: 1", "through: 1"];
                out.push(self.one(&bad).into());
                continue;
            }
            let field = match self.next(if self.blocks.is_empty() { 4 } else { 11 }) {
                0 => format!("material: {}", self.one(&["glass", "steel", "timber", "brick"])),
                1 => format!("rotated: {}", self.one(&["30deg", "90deg", "-45deg"])),
                2 => format!("base: {}", self.length(1)),
                3 => format!("clear: {}", self.one(&["1cm", "5cm"])),
                4 => format!("through: {}", self.block()),
                5 => format!("through: [{}, {}]", self.block(), self.block()),
                6 => format!("cut_by: {}", self.block()),
                7 => format!("fuse: {}", self.block()),
                8 => format!("under: {}", self.block()),
                9 => format!("automatic: {}", self.one(&["none", "under", "through"])),
                _ => format!("tilt: {}", self.one(&["10deg", "-20deg"])),
            };
            out.push(field);
        }
    }

    fn statement(&mut self, deep: usize) {
        let pad = "  ".repeat(deep);
        let simple = if deep > 3 { 11 } else { 19 };
        let name = self.fresh();
        let place = match self.next(8) {
            0..=3 => format!(" at {}", self.point()),
            4 if !self.blocks.is_empty() => format!(" on {} at {}", self.block(), self.point()),
            5 if !self.blocks.is_empty() => format!(" on {}", self.block()),
            6 if !self.blocks.is_empty() => {
                let face = match self.next(20) {
                    19 => self.one(&["top_face", "south", "e0", "inside"]),
                    _ => self.one(&["left", "right", "front", "back"]),
                };
                format!(" against {}.{face}", self.block())
            }
            _ => String::new(),
        };
        let mut fields = Vec::new();
        let kind: String = match self.next(simple) {
            0 | 1 => {
                let first = self.wrong();
                if first {
                    self.lengths.push(name.clone());
                }
                let v = self.length(0);
                if !first {
                    self.lengths.push(name.clone());
                }
                self.out += &format!("{pad}let {name} = {v}\n");
                return;
            }
            2 => {
                let v = self.count(0);
                self.counts.push(name.clone());
                self.out += &format!("{pad}let {name} = {v}\n");
                return;
            }
            3..=6 => {
                fields.push(match self.next(5) {
                    0 => format!("size: ({}, {})", self.length(0), self.length(0)),
                    _ => format!("size: ({}, {}, {})", self.length(0), self.length(0), self.length(0)),
                });
                "box".into()
            }
            7 => {
                let profile = match self.next(24) {
                    0..=9 => format!("rect({}, {})", self.length(1), self.length(1)),
                    10..=13 => format!("circle({})", self.length(1)),
                    14..=20 => "poly((0m, 0m), (3m, 0m), (3m, 1m), (1m, 1m), (1m, 3m), (0m, 3m))".into(),
                    21 | 22 => format!("poly({}, {}, {})", self.point(), self.point(), self.point()),
                    _ => "poly((0m, 0m), (1m, 1m), (1m, 0m), (0m, 1m))".into(),
                };
                fields.push(format!("profile: {profile}"));
                if self.next(3) > 0 {
                    fields.push(format!("height: {}", self.length(1)));
                }
                "extrude".into()
            }
            8 => {
                let mut shape = format!("box({}, {}, {})", self.length(1), self.length(1), self.length(1));
                for _ in 0..self.next(3) {
                    let part = match self.next(3) {
                        0 => format!("cylinder({}, {})", self.length(2), self.length(2)),
                        1 => format!("sphere({})", self.length(2)),
                        _ => format!("box({}, {}, {}, at: (20cm, 10cm, 10cm))", self.length(2), self.length(2), self.length(2)),
                    };
                    shape += &format!(" {} {part}", self.one(&["-", "+", "&"]));
                }
                fields.push(format!("shape: {shape}"));
                "solid".into()
            }
            9 | 10 | 17 | 18 if !self.kinds.is_empty() => {
                if self.next(2) == 0 {
                    fields.push(format!("wide: {}", self.length(1)));
                }
                if self.next(3) == 0 {
                    fields.push(format!("height: {}", self.length(1)));
                }
                self.named(|w| &w.kinds).unwrap_or_default()
            }
            9 | 10 if self.house => {
                let kind = self.one(&["wall", "column", "floor", "roof", "level", "fence", "window"]);
                match kind {
                    "level" => {
                        let at = self.length(1);
                        self.blocks.push(name.clone());
                        self.out += &format!("{pad}level {name} at {at}\n");
                        return;
                    }
                    "window" => {
                        let face = self.one(&["left", "right", "south", "inside"]);
                        let (host, at) = (self.block(), self.one(&["center", "left(1m)", "start(50cm)", "right(9m)"]));
                        self.out += &format!("{pad}window {name} in {host}.{face} at {at} {{ width: 60cm }}\n");
                        self.blocks.push(name);
                        return;
                    }
                    "wall" | "fence" => fields.push(format!("along: rect({}, {})", self.length(1), self.length(1))),
                    "floor" if self.next(3) > 0 => fields.push(format!("outline: rect({}, {})", self.length(1), self.length(1))),
                    _ => {}
                }
                kind.into()
            }
            11 | 12 | 13 => {
                let head = match self.next(5) {
                    0 | 1 => {
                        let v = format!("i{}", self.made);
                        self.counts.push(v.clone());
                        format!("for {v} in 0..{}", self.count(1))
                    }
                    2 => format!("if {} > {}", self.count(1), self.count(1)),
                    3 => format!("if {} < {}", self.length(1), self.length(1)),
                    _ => format!("group {name}{place}"),
                };
                let before = (self.blocks.len(), self.lengths.len(), self.counts.len());
                self.out += &format!("{pad}{head} {{\n");
                for _ in 0..1 + self.next(4) {
                    self.statement(deep + 1);
                }
                self.out += &format!("{pad}}}\n");
                if head.starts_with("group") {
                    let inside: Vec<String> = self.blocks.drain(before.0..).map(|b| format!("{name}.{b}")).collect();
                    self.blocks.extend(inside);
                    self.blocks.push(name);
                }
                // Values of a control scope are not seen outside it; now and then one is asked for all the same.
                if self.next(8) > 0 {
                    self.lengths.truncate(before.1);
                    self.counts.truncate(before.2);
                }
                return;
            }
            14 | 17 | 18 if deep == 0 => {
                let outside = (self.blocks.clone(), self.lengths.clone(), self.counts.clone());
                let class = self.one(&["", "", " as object", " as divider", " as fixture", " as window"]);
                let wide = self.length(1);
                self.out += &format!("define {name}{class} {{\n  param wide: Length = {wide}\n");
                self.lengths.push("wide".into());
                if self.next(2) == 0 {
                    self.out += "  param height: Length | auto = auto\n";
                    self.lengths.push("height".into());
                }
                for _ in 0..1 + self.next(4) {
                    self.statement(1);
                }
                self.out += "}\n";
                (self.blocks, self.lengths, self.counts) = outside;
                self.kinds.push(name);
                return;
            }
            15 => {
                let (a, b) = (self.length(1), self.length(1));
                self.out += &format!("{pad}require {a} < {b}, \"no\"\n");
                return;
            }
            16 => {
                let field = self.one(&["material: steel", "height: 2m", "clear: 1cm", "nonsense: 1"]);
                let kind = self.one(&["box", "extrude", "group"]);
                self.out += &format!("{pad}defaults {kind} {{ {field} }}\n");
                return;
            }
            _ => {
                fields.push("size: (1m, 1m, 1m)".into());
                "box".into()
            }
        };
        self.more(&mut fields);
        self.out += &format!("{pad}{kind} {name}{place} {{ {} }}\n", fields.join(", "));
        self.blocks.push(name);
    }
}

fn write(numbers: &[u16], house: bool) -> String {
    let empty = Vec::new;
    let mut w = Writer {
        numbers: numbers.iter(),
        out: String::new(),
        blocks: empty(),
        lengths: empty(),
        counts: empty(),
        kinds: empty(),
        house,
        made: 0,
    };
    while w.numbers.len() > 0 {
        w.statement(0);
    }
    w.out
}

/// The canonical encodings of a model and its scene, by their fingerprints, and the scene as text.
fn encoded(m: &Model) -> (u128, u128, Vec<u8>) {
    let scene = m.scene();
    (m.hash(), scene.fingerprint(), serde_json::to_vec(&scene).unwrap())
}

/// Few enough that a loop in a loop in a loop does not make a test slow.
fn few() -> Limits {
    Limits { instances: 400, ..Limits::default() }
}

fn catalog(house_too: bool) -> &'static Arc<Catalog> {
    if house_too { house() } else { cat() }
}

/// What holds of every document.
fn holds(numbers: &[u16], other: &[u16], house_too: bool) {
    let cat = catalog(house_too);
    let text = write(numbers, house_too);
    let mut s = Site::limited(cat, &text, few());
    let m = s.model();
    // The kinds of the test house are not as careful as real ones have to be; what fails in one of them is caught.
    let toy = |d: &&Diag| HOUSE.iter().any(|k| d.message.contains(&format!("of the kind `{k}`")));
    for d in m.diags.iter().filter(|d| d.code == codes::E_INTERNAL && !toy(d)) {
        panic!("{text}\n{}", s.place(d) + " " + &d.message);
    }
    // A block that is blocked says why.
    if m.insts.values().any(|i| i.state == InstState::Blocked) {
        assert!(m.diags.iter().any(|d| d.code.starts_with("E-")), "{text}");
    }
    for d in &m.diags {
        assert!(!d.message.contains(['\u{1}', '@']), "{text}\n{}", d.message);
    }
    let fine = std::panic::catch_unwind(|| sound_but_overlaps(&m));
    assert!(fine.is_ok(), "{text}");

    let mut again = Engine::with_limits(cat.clone(), few());
    again.reset(&s.doc);
    let second = again.model();
    same(&m, &second);
    assert!(encoded(&m) == encoded(&second), "{text}");

    // An engine that held something else.
    let from = Site::limited(cat, &write(other, house_too), few());
    let mut kept = from.engine;
    kept.model();
    kept.reset(&s.doc);
    assert!(kept.model().hash() == m.hash(), "{text}\nafter\n{}", write(other, house_too));
}

/// K1 and K3 to K6 for every body. Two blocks of one body that run through each other are the author's mistake (4.5), which
/// the verifier refutes and the engine leaves as it is, so K2 is no property of every document, nor is K4 of a body that
/// overlaps itself.
fn sound_but_overlaps(m: &Model) {
    use orbit_core::kernel::check::{k1, k2, k3, k4};
    for b in &m.bodies {
        b.cells.iter().for_each(|c| k1(c).unwrap());
        k3(&b.skin).unwrap();
        // A ring that is narrower than its thickness overlaps itself, and the test house does not refuse one.
        let toy = b.members.iter().any(|i| matches!(&m.insts[i].kind, KindRef::Builtin(k) if HOUSE.contains(&&**k)));
        if b.members.len() == 1 && !toy {
            k2(&b.cells).unwrap();
        }
        if k2(&b.cells).is_ok() {
            k4(&b.cells, &b.skin).unwrap();
        }
    }
}

fn numbers(most: usize) -> impl Strategy<Value = Vec<u16>> {
    prop::collection::vec(any::<u16>(), 1..most)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 200, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn random_documents_of_solids(a in numbers(160), b in numbers(60)) {
        holds(&a, &b, false);
    }

    #[test]
    fn random_documents_of_a_house(a in numbers(160), b in numbers(60)) {
        holds(&a, &b, true);
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 20_000, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    #[ignore = "a long sweep"]
    fn random_documents_at_length(a in numbers(400), b in numbers(200), house in any::<bool>()) {
        holds(&a, &b, house);
    }
}

/// The writer does write what the tests are about: most of its documents have bodies, and many have no mistake.
#[test]
fn the_random_documents_say_something() {
    let (mut bodies, mut whole, mut wrong, mut defined) = (0, 0, 0, 0);
    let mut seed = 1u32;
    for _ in 0..100 {
        let numbers: Vec<u16> = (0..240)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 16) as u16
            })
            .collect();
        let mut s = Site::limited(house(), &write(&numbers, true), few());
        let m = s.model();
        bodies += usize::from(!m.bodies.is_empty());
        whole += usize::from(m.diags.iter().all(|d| !d.code.starts_with("E-")));
        wrong += usize::from(m.diags.iter().any(|d| d.code.starts_with("E-")));
        defined += usize::from(m.insts.values().any(|i| matches!(i.kind, KindRef::Defined(_))));
    }
    println!("{bodies} with bodies, {whole} whole, {wrong} with mistakes, {defined} with definitions");
    assert!(bodies > 60 && whole > 3 && wrong > 30 && defined > 10, "{bodies} {whole} {wrong} {defined}");
}

// ---- Another process ----

const TWICE: &str = "let w = 70cm
define pair { param height: Length | auto = auto
  box a { size: (w, 1m, height), material: timber }
  box b at (w, 0) { size: (w, 1m, 30cm), material: glass } }
group g at (3m, 1m) { rotated: 20deg
  for i in 0..5 { pair p at (i * 2m, 0m) } }
solid s at (0m, 9m) { shape: cylinder(1m, 2m) - sphere(50cm) }
box bar at (0m, 2m) rotated 21deg { size: (12m, 20cm, 40cm), base: 1m, through: g }
box lost at (0m, nowhere) { size: (1m, 1m, 1m) }
";

fn stamp() -> String {
    let (a, b, _) = encoded(&Site::new(TWICE).model());
    format!("stamp {a:032x} {b:032x}")
}

/// Says what this process makes of the text; asked for by the test below.
#[test]
#[ignore = "a part of another test"]
fn say_the_stamp() {
    println!("{}", stamp());
}

/// "The same document and catalogue version produce byte-identical models, scenes …" (3.3), also in another process, where
/// every address and every seed is another.
#[test]
fn another_process_gives_the_same_bytes() {
    let me = std::env::current_exe().unwrap();
    let run = std::process::Command::new(me)
        .args(["--ignored", "--exact", "say_the_stamp", "--nocapture"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&run.stdout).into_owned();
    assert!(said.contains(&stamp()), "{said}\n{}", stamp());
}

/// Looks for documents that take long: `SLOW=milliseconds`, with `--nocapture`.
#[test]
#[ignore = "a measurement"]
fn slow_documents() {
    let slow: u128 = std::env::var("SLOW").ok().and_then(|s| s.parse().ok()).unwrap_or(1000);
    for start in 0..2000u32 {
        let mut seed = start.wrapping_mul(7919);
        let numbers: Vec<u16> = (0..40 + start % 120)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 16) as u16
            })
            .collect();
        let text = write(&numbers, start % 2 == 0);
        println!("doc {start}");
        let clock = std::time::Instant::now();
        let mut s = Site::limited(catalog(start % 2 == 0), &text, few());
        let read = clock.elapsed().as_millis();
        s.model();
        let all = clock.elapsed().as_millis();
        if all > slow {
            println!("{start}: {read} ms to read, {all} ms in all\n{text}");
        }
    }
}

/// What the random documents found: the values that a place is made of are each looked at once. Three mentions of each value
/// in the next were 3 to the 16th power of steps.
#[test]
fn values_that_name_each_other_many_times() {
    let mut text = String::from("let v0 = 1m\n");
    for i in 1..40 {
        let b = i - 1;
        text += &format!("let v{i} = max(v{b}, v{b}, v{b}, v{b})\n");
    }
    text += "let x = max(x * 3, x + x)\nbox a at (v39, 0m) { size: (1m, 1m, 1m) }\nbox b at (x, x) { size: (1m, 1m, 1m) }\n";
    let clock = std::time::Instant::now();
    let (s, m) = {
        let mut s = Site::new(&text);
        let m = s.model();
        (s, m)
    };
    assert_eq!(m.diags.iter().map(|d| d.code).collect::<Vec<_>>(), [codes::E_CYCLE], "{}", s.told(&m));
    assert_bounds(&m, "a", (1.0, 0.0, 0.0), (2.0, 1.0, 1.0));
    assert!(clock.elapsed().as_secs() < 5, "{:?}", clock.elapsed());
}
