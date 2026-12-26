//! Second round of adversarial tests of the engine track (sections 2.3, 2.5, 2.7, 3, 4.1 to 4.5, 4.8, 8.3 and 9.3 of the
//! design): inputs the engineer's own tests and the first attack do not try, with expected values worked out by hand from
//! the specification.

mod engine_common;
use engine_common::house::house;
use engine_common::*;

use orbit_core::diag::{codes, Severity};
use orbit_core::eval::{InstState, Model};

fn read(text: &str) -> (Site, std::sync::Arc<Model>) {
    let mut s = Site::with(house(), text);
    let m = s.model();
    (s, m)
}

fn errors(m: &Model) -> Vec<&'static str> {
    m.diags.iter().filter(|d| d.severity == Severity::Error).map(|d| d.code).collect()
}

// ---- 3.4: following edits is starting again, on a house ----

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const HOUSE: &str = "level ground at 0\nlevel first at ground + 3m\nlevel top at first + 3m\nlet w = 6m\nlet d = 4m\n\
    wall shell on ground along rect(w, d) { }\n\
    wall inner on ground from (3m, 0m) to (3m, 4m) { }\n\
    floor slab on first { }\n\
    floor tray on first at (10m, 0m) { outline: rect(4m, 3m) }\n\
    column c on ground at (11m, 1m) { }\n\
    column far on ground at (50m, 1m) { }\n\
    wall up on first along rect(w, d) { }\n\
    roof cap on [up] { shape: shed, rise: 0.25 }\n\
    window v in shell.south at left(1m) { width: 1m, height: 1m, sill: 90cm }\n\
    door dr in shell.east at center { width: 90cm, height: 2.1m }\n\
    window u in up.north at right(1m) { width: 1m, height: 1m, sill: 90cm }\n\
    group g at (30m, 0m) rotated 30deg {\n  wall gw on ground from (0m, 0m) to (4m, 0m) { }\n  \
    floor gt on first { outline: rect(5m, 2m, at: (-50cm, -1m)) }\n  window gv in gw at center { width: 1m, height: 1m, sill: 1m }\n}\n\
    glazing gl on ground from (12m, 6m) to (18m, 6m) { }\n\
    box plinth on ground at (40m, 0m) { size: (2m, 2m, 50cm) }\n\
    column onp on plinth { }\n\
    terrain land { outline: rect(60m, 30m, at: (-5m, -10m)), base: ground - 1m, top: ground }\n\
    stair st from ground to first at (1m, 1m)\n";

const POOL: &[(&str, &str, &[Option<&str>])] = &[
    ("first", "at", &[Some("{ground} + 3m"), Some("{ground} + 2.5m"), Some("{ground} + 4m"), Some("{ground}"), Some("{top} - 1m"), Some("0")]),
    ("top", "at", &[Some("{first} + 3m"), Some("{first} + 1m"), Some("{ground} + 2m"), Some("{first}")]),
    ("top", "storey", &[Some("false"), Some("true"), None]),
    ("w", "value", &[Some("6m"), Some("8m"), Some("0m"), Some("3m")]),
    ("d", "value", &[Some("4m"), Some("2m"), Some("{w}")]),
    ("shell", "top", &[None, Some("2m"), Some("5m"), Some("auto"), Some("{first}")]),
    ("shell", "height", &[None, Some("2m"), Some("3.5m")]),
    ("shell", "thickness", &[Some("20cm"), Some("30cm"), Some("0m"), None]),
    ("shell", "along", &[Some("rect({w}, {d})"), Some("rect(5m, 5m)"), Some("poly((0m, 0m), (6m, 0m), (6m, 4m))"), Some("polyline((0m, 0m), (6m, 0m), (6m, 4m))")]),
    ("shell", "under", &[Some("{tray}"), Some("{slab}"), Some("{cap}"), None]),
    ("shell", "automatic", &[Some("all"), Some("none"), Some("under"), Some("through"), None]),
    ("shell", "on", &[Some("{ground}"), Some("{first}"), Some("{plinth}")]),
    ("inner", "to", &[Some("(3m, 4m)"), Some("(3m, 2m)"), Some("(12m, 2m)"), Some("(3m, 0m)")]),
    ("inner", "top", &[None, Some("auto"), Some("1m")]),
    ("slab", "outline", &[None, Some("rect(7m, 5m, at: (-50cm, -50cm))"), Some("rect(2m, 2m)"), Some("auto")]),
    ("slab", "thickness", &[Some("25cm"), Some("40cm"), None]),
    ("slab", "on", &[Some("{first}"), Some("{top}"), Some("{ground}")]),
    ("tray", "at", &[Some("(10m, 0m)"), Some("(2m, 1m)"), Some("(10.5m, 0m)"), None]),
    ("tray", "outline", &[Some("rect(4m, 3m)"), Some("rect(40cm, 3m)"), Some("rect(8m, 8m, at: (-6m, -1m))")]),
    ("tray", "on", &[Some("{first}"), Some("{top}")]),
    ("c", "at", &[Some("(11m, 1m)"), Some("(3m, 2m)"), Some("(1m, 1m)"), Some("(10m, 1m)"), Some("(13.9m, 2.9m)")]),
    ("c", "top", &[Some("auto"), Some("2m"), None]),
    ("c", "height", &[None, Some("2m")]),
    ("c", "on", &[Some("{ground}"), Some("{first}"), Some("{tray}"), Some("{slab}"), Some("{plinth}")]),
    ("c", "under", &[Some("{tray}"), Some("{cap}"), None]),
    ("c", "automatic", &[Some("all"), Some("none"), Some("under"), Some("through"), None]),
    ("up", "on", &[Some("{first}"), Some("{slab}"), Some("{ground}")]),
    ("up", "along", &[Some("rect({w}, {d})"), Some("rect(3m, {d})"), Some("rect({w}, {d}, at: (1m, 1m))")]),
    ("cap", "shape", &[Some("flat"), Some("shed")]),
    ("cap", "rise", &[Some("0.25"), Some("0.5"), Some("0"), Some("-0.25")]),
    ("cap", "on", &[Some("[{up}]"), Some("[{shell}]"), Some("{top}"), Some("[{up}, {shell}]"), Some("[{inner}]")]),
    ("cap", "outline", &[None, Some("rect(8m, 6m, at: (-1m, -1m))"), Some("rect(12m, 6m, at: (-1m, -1m))")]),
    ("v", "at", &[Some("left(1m)"), Some("center"), Some("right(50cm)"), Some("left(10m)"), Some("left(2.5m)"), Some("(left(1m), 2m)")]),
    ("v", "sill", &[Some("90cm"), Some("0m"), Some("2.5m"), Some("5m"), None]),
    ("v", "width", &[Some("1m"), Some("3m"), Some("0m")]),
    ("v", "in", &[Some("{shell}.south"), Some("{shell}.north"), Some("{inner}"), Some("{up}.south"), Some("{gw}"), Some("{gl}"), Some("{shell}.south.inside")]),
    ("dr", "at", &[Some("center"), Some("left(1m)"), Some("left(2.05m)")]),
    ("dr", "in", &[Some("{shell}.east"), Some("{shell}.south"), Some("{gl}")]),
    ("u", "sill", &[Some("90cm"), Some("2.2m"), Some("-50cm")]),
    ("g", "rotated", &[Some("30deg"), Some("0deg"), Some("90deg"), None]),
    ("g", "mirror", &[Some("x"), Some("y"), Some("none"), None]),
    ("g", "at", &[Some("(30m, 0m)"), Some("(2m, 1m)"), Some("(10m, 0m)")]),
    ("gw", "to", &[Some("(4m, 0m)"), Some("(0m, 4m)"), Some("(-4m, 1m)")]),
    ("gt", "outline", &[Some("rect(5m, 2m, at: (-50cm, -1m))"), Some("rect(5m, 2m, at: (2m, -1m))"), Some("rect(1m, 1m, at: (9m, 9m))")]),
    ("gt", "on", &[Some("{first}"), Some("{top}")]),
    ("gl", "head", &[None, Some("2m"), Some("auto"), Some("{first}")]),
    ("gl", "to", &[Some("(18m, 6m)"), Some("(12m, 2m)"), Some("(13m, 1.5m)")]),
    ("plinth", "size", &[Some("(2m, 2m, 50cm)"), Some("(2m, 2m, 4m)"), Some("(8m, 8m, 50cm)")]),
    ("plinth", "at", &[Some("(40m, 0m)"), Some("(9m, -1m)"), Some("(0m, 0m)")]),
    ("plinth", "tilt", &[None, Some("10deg"), Some("0deg")]),
    ("onp", "at", &[None, Some("(1m, 1m)"), Some("(50cm, 50cm)")]),
    ("onp", "on", &[Some("{plinth}"), Some("{tray}"), Some("{gt}")]),
    ("land", "top", &[Some("{ground}"), Some("{ground} + 1m"), Some("{ground} - 50cm")]),
    ("land", "outline", &[Some("rect(60m, 30m, at: (-5m, -10m))"), Some("rect(6m, 3m, at: (-1m, -1m))")]),
    ("st", "at", &[Some("(1m, 1m)"), Some("(10.5m, 0.5m)"), Some("(4m, 1m)")]),
    ("st", "to", &[Some("{first}"), Some("{top}"), Some("{ground} + 1m")]),
    ("st", "pin", &[Some("foot"), Some("top"), None]),
];

const NAMES: &[&str] = &[
    "ground", "first", "top", "w", "d", "shell", "inner", "slab", "tray", "c", "far", "up", "cap", "v", "dr", "u", "g", "gw", "gt",
    "gv", "gl", "plinth", "onp", "land", "st",
];

/// "The result after any sequence of edits equals evaluation from scratch" (3.4), on a house: walls whose tops are `auto`,
/// floors that are fitted, covers, hosted blocks, a mirror, the site. No step may end in a mistake of the program either.
/// An edit of the engine's document and of the copy beside it, whatever `apply` has to adjust in it.
fn apply(s: &mut Site, ops: Vec<orbit_core::doc::Op>) {
    let change = s.change(ops);
    s.engine.apply(&change);
    s.doc.apply(&change);
}

static PANICS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn watch_panics() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let on_eval = std::thread::current().name() == Some("orbit-eval");
            if let (true, Some(at)) = (on_eval, info.location()) {
                PANICS.lock().unwrap().push(format!("{}:{}", at.file(), at.line()));
            } else {
                before(info);
            }
        }));
    });
}

fn storm(seed: u64, steps: usize) {
    use orbit_core::doc::Op;
    watch_panics();
    let mut rng = Rng(seed);
    let mut s = Site::with(house(), HOUSE);
    let m = s.check_scratch();
    assert!(errors(&m).is_empty(), "{}", s.told(&m));
    let ids: Vec<_> = NAMES.iter().map(|n| s.named(n).id).collect();
    let id_of = |name: &str| ids[NAMES.iter().position(|n| *n == name).unwrap()];
    // An expression with `{name}` in place of ids, by the names that the records had at first.
    let stored = |text: &str| {
        let (mut out, mut rest) = (String::new(), text);
        while let Some((before, after)) = rest.split_once('{') {
            let (name, after) = after.split_once('}').unwrap();
            out.push_str(before);
            out.push_str(&id_of(name).spelled());
            rest = after;
        }
        out + rest
    };
    let group = id_of("g");
    let (mut gone, mut renamed, mut moved) = (vec![false; ids.len()], vec![false; ids.len()], vec![false; ids.len()]);
    let mut log: Vec<String> = Vec::new();
    for step in 0..steps {
        let i = rng.below(ids.len());
        match rng.below(14) {
            0 => {
                gone[i] = !gone[i];
                log.push(format!("{step}: {} {}", if gone[i] { "delete" } else { "restore" }, NAMES[i]));
                apply(&mut s, vec![if gone[i] { Op::Delete { id: ids[i] } } else { Op::Restore { id: ids[i] } }]);
            }
            1 => {
                renamed[i] = !renamed[i];
                let name = if renamed[i] { format!("{}_r", NAMES[i]) } else { NAMES[i].to_string() };
                log.push(format!("{step}: rename {} to {name}", NAMES[i]));
                apply(&mut s, vec![Op::SetName { id: ids[i], name: Some(name.as_str().into()) }]);
            }
            // Into the group and out of it again; what is in the group at first goes the other way.
            2 if ids[i] != group => {
                moved[i] = !moved[i];
                let inside = ["gw", "gt", "gv"].contains(&NAMES[i]) != moved[i];
                log.push(format!("{step}: move {} {}", NAMES[i], if inside { "into g" } else { "out of g" }));
                apply(&mut s, vec![Op::Move { id: ids[i], parent: inside.then_some(group), after: None }]);
            }
            _ => {
                let (block, key, values) = POOL[rng.below(POOL.len())];
                let value = values[rng.below(values.len())];
                log.push(format!("{step}: {block}.{key} = {value:?}"));
                // A field of a deleted record is set all the same: it is there again when the record is restored.
                let value = value.map(|v| orbit_core::expr::ExprSrc(stored(v).as_str().into()));
                apply(&mut s, vec![Op::SetField { id: id_of(block), field: key.into(), value }]);
            }
        }
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let m = s.check_scratch();
            // The toy kinds of the tests unwrap what a real kind would report; a panic in the engine's own code is another
            // matter, and so is a mistake that the engine finds in itself.
            let own: Vec<String> = PANICS.lock().unwrap().iter().filter(|at| !at.contains("engine_common")).cloned().collect();
            assert!(own.is_empty(), "the engine panicked at {own:?}");
            let inner: Vec<String> =
                said(&m, codes::E_INTERNAL).into_iter().filter(|t| !t.contains("the program failed in")).collect();
            assert!(inner.is_empty(), "{inner:?}");
        }));
        if let Err(e) = done {
            let from = log.len().saturating_sub(std::env::var("ATTACK_TAIL").ok().and_then(|t| t.parse().ok()).unwrap_or(15));
            println!("seed {seed}, the last steps:\n{}", log[from..].join("\n"));
            std::panic::resume_unwind(e);
        }
    }
}

#[test]
fn a_storm_of_edits_on_a_house() {
    for seed in 1..=3u64 {
        storm(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15), 120);
    }
}

/// The same for longer: `ATTACK_FROM` and `ATTACK_TO` give the seeds.
#[test]
#[ignore]
fn a_long_storm_of_edits_on_a_house() {
    let var = |name: &str, or: u64| std::env::var(name).ok().and_then(|t| t.parse().ok()).unwrap_or(or);
    for seed in var("ATTACK_FROM", 1)..=var("ATTACK_TO", 40) {
        println!("seed {seed}");
        storm(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15), 300);
    }
}

/// The bounds of `k` in each source, against those worked out by hand; every row that is wrong is told.
fn places(rows: &[(&str, (f64, f64, f64), (f64, f64, f64))]) {
    let mut wrong = String::new();
    for (text, low, high) in rows {
        let (s, m) = read(text);
        let k = m.insts.values().find(|i| i.path == "k" || i.path.ends_with(".k")).map(|i| i.path.clone());
        let got = k.as_ref().filter(|k| m.body(inst(&m, k)).is_some()).map(|k| bounds(&m, k));
        let fits = got.is_some_and(|(a, b)| near(a, *low) && near(b, *high)) && errors(&m).is_empty();
        if !fits {
            wrong += &format!("{text}  is {:?}\n  not {low:?} to {high:?}\n{}\n", got.map(|(a, b)| ((a.x, a.y, a.z), (b.x, b.y, b.z))), s.told(&m));
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

/// 4.3: the faces of a ring of walls and the positions on them. The ring is 6 m by 4 m, its walls 20 cm thick on the
/// inside of its line; `k` is 1 m along the face, 60 cm out of it and 90 cm high.
#[test]
fn positions_on_the_faces_of_a_ring() {
    let ring = "level ground at 0\nwall shell on ground along rect(6m, 4m) { height: 3m }\n";
    let k = "{ size: (1m, 60cm, 90cm) }\n";
    let row = |clause: &str| format!("{ring}box k on ground against {clause} {k}");
    places(&[
        // Seen from the room the left end of the south wall is its east end, at the inside corner x = 5.8.
        (&row("shell.south.inside at left(50cm)"), (4.3, 0.2, 0.0), (5.3, 0.8, 0.9)),
        (&row("shell.south.inside at right(50cm)"), (0.7, 0.2, 0.0), (1.7, 0.8, 0.9)),
        // The south edge starts at x = 0, whichever side it is seen from.
        (&row("shell.south.inside at start(50cm)"), (0.7, 0.2, 0.0), (1.7, 0.8, 0.9)),
        (&row("shell.south.inside at end(50cm)"), (4.3, 0.2, 0.0), (5.3, 0.8, 0.9)),
        (&row("shell.south.inside at 1m"), (4.3, 0.2, 0.0), (5.3, 0.8, 0.9)),
        (&row("shell.south.inside at spread(0, 4)"), (4.6, 0.2, 0.0), (5.6, 0.8, 0.9)),
        (&row("shell.south.inside at spread(3, 4)"), (0.4, 0.2, 0.0), (1.4, 0.8, 0.9)),
        (&row("shell.south.inside at from(world(1m, 3m), -50cm)"), (1.0, 0.2, 0.0), (2.0, 0.8, 0.9)),
        (&row("shell.south.inside at center + 1m"), (1.5, 0.2, 0.0), (2.5, 0.8, 0.9)),
        (&row("shell.south.inside at center - 1m"), (3.5, 0.2, 0.0), (4.5, 0.8, 0.9)),
        (&row("shell.south.inside at left(50cm) + 20cm"), (4.1, 0.2, 0.0), (5.1, 0.8, 0.9)),
        (&row("shell.south.inside"), (2.5, 0.2, 0.0), (3.5, 0.8, 0.9)),
        // From outside the left end of the south wall is its west end, and the face runs from corner to corner.
        (&row("shell.south at left(50cm)"), (0.5, -0.6, 0.0), (1.5, 0.0, 0.9)),
        (&row("shell.south at start(50cm)"), (0.5, -0.6, 0.0), (1.5, 0.0, 0.9)),
        (&row("shell.south at 1m"), (0.5, -0.6, 0.0), (1.5, 0.0, 0.9)),
        (&row("shell.south at spread(0, 4)"), (0.25, -0.6, 0.0), (1.25, 0.0, 0.9)),
        // The other three: east looks to +x and its left end is the south one, and so on round the ring.
        (&row("shell.east at left(50cm)"), (6.0, 0.5, 0.0), (6.6, 1.5, 0.9)),
        (&row("shell.north at left(50cm)"), (4.5, 4.0, 0.0), (5.5, 4.6, 0.9)),
        (&row("shell.west at left(50cm)"), (-0.6, 2.5, 0.0), (0.0, 3.5, 0.9)),
        (&row("shell.east.inside at left(50cm)"), (5.2, 2.3, 0.0), (5.8, 3.3, 0.9)),
        (&row("shell.north.inside at left(50cm)"), (0.7, 3.2, 0.0), (1.7, 3.8, 0.9)),
        (&row("shell.west.inside at left(50cm)"), (0.2, 0.7, 0.0), (0.8, 1.7, 0.9)),
        (&row("shell.east.inside at start(50cm)"), (5.2, 0.7, 0.0), (5.8, 1.7, 0.9)),
    ]);
}

/// "A compass word that is not a label resolves to the unique face whose outward normal lies within 22.5 degrees of that
/// direction … On an open path they are both faces of every segment" (4.3).
#[test]
fn compass_words_on_paths_without_labels() {
    let k = "{ size: (1m, 60cm, 90cm) }\n";
    let ring = "level ground at 0\nwall w on ground along poly((0m, 0m), (6m, 0m), (6m, 4m), (0m, 4m)) { height: 3m }\n";
    // Drawn from south to north: its body is on the left of travel, from x = -0.2 to 0.
    let run = "level ground at 0\nwall d on ground from (0m, 0m) to (0m, 5m) { height: 3m }\n";
    let back = "level ground at 0\nwall d on ground from (0m, 5m) to (0m, 0m) { height: 3m }\n";
    places(&[
        (&format!("{ring}box k on ground against w.east at left(50cm) {k}"), (6.0, 0.5, 0.0), (6.6, 1.5, 0.9)),
        (&format!("{ring}box k on ground against w.north at left(50cm) {k}"), (4.5, 4.0, 0.0), (5.5, 4.6, 0.9)),
        (&format!("{ring}box k on ground against w.south {k}"), (2.5, -0.6, 0.0), (3.5, 0.0, 0.9)),
        (&format!("{ring}box k on ground against w.west.inside at left(50cm) {k}"), (0.2, 0.7, 0.0), (0.8, 1.7, 0.9)),
        (&format!("{run}box k on ground against d.west {k}"), (-0.8, 2.0, 0.0), (-0.2, 3.0, 0.9)),
        (&format!("{run}box k on ground against d.east {k}"), (0.0, 2.0, 0.0), (0.6, 3.0, 0.9)),
        (&format!("{run}box k on ground against d.west.inside {k}"), (0.0, 2.0, 0.0), (0.6, 3.0, 0.9)),
        (&format!("{run}box k on ground against d.right {k}"), (0.0, 2.0, 0.0), (0.6, 3.0, 0.9)),
        (&format!("{run}box k on ground against d.left {k}"), (-0.8, 2.0, 0.0), (-0.2, 3.0, 0.9)),
        // Someone who looks at the west face looks east, and has north on the left.
        (&format!("{run}box k on ground against d.west at left(50cm) {k}"), (-0.8, 3.5, 0.0), (-0.2, 4.5, 0.9)),
        (&format!("{run}box k on ground against d.east at left(50cm) {k}"), (0.0, 0.5, 0.0), (0.6, 1.5, 0.9)),
        // Drawn the other way its body is on the other side, from x = 0 to 0.2; west is still the face that looks west.
        (&format!("{back}box k on ground against d.west at left(50cm) {k}"), (-0.6, 3.5, 0.0), (0.0, 4.5, 0.9)),
        (&format!("{back}box k on ground against d.east at left(50cm) {k}"), (0.2, 0.5, 0.0), (0.8, 1.5, 0.9)),
        (&format!("{back}box k on ground against d.east at start(50cm) {k}"), (0.2, 3.5, 0.0), (0.8, 4.5, 0.9)),
        (&format!("{back}box k on ground against d.west at start(50cm) {k}"), (-0.6, 3.5, 0.0), (0.0, 4.5, 0.9)),
    ]);
}

/// 4.2 rule 3: "a mirrored guest reads its position from the reflected end, when its host is mirrored with it … A guest
/// outside the mirror that is hosted in a mirrored block sees only ordinary anchors and needs no rule."
#[test]
fn guests_of_a_mirrored_wall() {
    // The wall runs from x = 1 to 5 with its body north of its line; `right` looks south, and its left end is at x = 1.
    let wall = "wall w on ground from (1m, 0m) to (5m, 0m) { height: 3m }\n";
    let v = "{ width: 1m, height: 1m, sill: 1m }\n";
    let k = "{ size: (1m, 60cm, 90cm) }\n";
    let inside = |mirror: &str, guest: &str| format!("level ground at 0\ngroup g {{\n  mirror: {mirror}\n  {wall}  {guest}}}\n");
    let outside = |mirror: &str, guest: &str| format!("level ground at 0\ngroup g {{\n  mirror: {mirror}\n  {wall}}}\n{guest}");
    places(&[
        (&inside("none", &format!("window k in w.right at left(1m) {v}")), (2.0, 0.0, 1.0), (3.0, 0.1, 2.0)),
        // The exact mirror image.
        (&inside("x", &format!("window k in w.right at left(1m) {v}")), (-3.0, 0.0, 1.0), (-2.0, 0.1, 2.0)),
        (&inside("x", &format!("window k in w.right at start(1m) {v}")), (-3.0, 0.0, 1.0), (-2.0, 0.1, 2.0)),
        (&inside("x", &format!("window k in w.right at 1.5m {v}")), (-3.0, 0.0, 1.0), (-2.0, 0.1, 2.0)),
        // Mirrored in y the wall lies south of its line and `right` looks north.
        (&inside("y", &format!("window k in w.right at left(1m) {v}")), (2.0, -0.1, 1.0), (3.0, 0.0, 2.0)),
        // From outside the group the mirrored wall is a wall like any other: it runs from x = -5 to -1, `right` looks south
        // and its left end is at x = -5.
        (&outside("x", &format!("window k in g.w.right at left(1m) {v}")), (-4.0, 0.0, 1.0), (-3.0, 0.1, 2.0)),
        // The back of a block against the north face, whose left end is at x = 5 for someone who looks at it.
        (&inside("none", &format!("box k on ground against w.left at left(50cm) {k}")), (3.5, 0.2, 0.0), (4.5, 0.8, 0.9)),
        (&inside("x", &format!("box k on ground against w.left at left(50cm) {k}")), (-4.5, 0.2, 0.0), (-3.5, 0.8, 0.9)),
        (&inside("y", &format!("box k on ground against w.left at left(50cm) {k}")), (3.5, -0.8, 0.0), (4.5, -0.2, 0.9)),
        (&outside("x", &format!("box k on ground against g.w.left at left(50cm) {k}")), (-2.5, 0.2, 0.0), (-1.5, 0.8, 0.9)),
        (&outside("y", &format!("box k on ground against g.w.left at left(50cm) {k}")), (1.5, -0.8, 0.0), (2.5, -0.2, 0.9)),
    ]);
    // Its own left side on the face: the block is 1 m out of the wall and 60 cm along it, and in a mirror the image of that.
    places(&[
        (&inside("none", &format!("box k on ground against w.left at left(50cm) {{ size: (1m, 60cm, 90cm), side: left }}\n")), (3.9, 0.2, 0.0), (4.5, 1.2, 0.9)),
        (&inside("x", &format!("box k on ground against w.left at left(50cm) {{ size: (1m, 60cm, 90cm), side: left }}\n")), (-4.5, 0.2, 0.0), (-3.9, 1.2, 0.9)),
    ]);
}

// ---- 5.3 and 12.7: steps that are almost none ----

/// "The case that matters in practice is a soft unit conversion: a door at `left(1m)` and, above it in the same wall, a
/// window at `left(3ft 3 3/8in)`, whose jamb passes 0.125 mm from the cell boundary the door's jamb left … Where two blocks
/// leave such a step (two parallel cut planes in one target between `T_ON` and `MIN_FEATURE` apart, with overlapping
/// extents), `W-NEAR-ALIGNED` names both blocks, both parameters and the offset, with a fix that aligns the later to the
/// earlier" (5.3); "is accepted with `W-NEAR-ALIGNED` and no dropped volume" (12.7). The kernel finds the planes
/// (`near_aligned`); "naming the blocks is the engine's job" (errata, 5.3).
#[test]
fn jambs_an_eighth_of_a_millimetre_apart_are_told() {
    let text = "level ground at 0\nwall w on ground from (0m, 0m) to (6m, 0m) { height: 3m }\n\
        door d in w.right at left(1m) { width: 1m, height: 2m }\n\
        window v in w.right at left(3ft 3 3/8in) { width: 1m, height: 50cm, sill: 2.2m }\n";
    let (s, m) = read(text);
    assert!(errors(&m).is_empty(), "{}", s.told(&m));
    sound(&m);
    // 3 ft 3 3/8 in is 39.375 in, which is 1.000125 m: the two jambs are an eighth of a millimetre apart.
    assert!((bounds(&m, "d").0.x - 1.0).abs() < 2e-6 && (bounds(&m, "v").0.x - 1.000125).abs() < 2e-6);
    assert!(m.bodies.iter().all(|b| b.dropped.is_empty()), "nothing is dropped");
    // The wall less the two holes: 6 × 0.2 × 3 − 1 × 0.2 × 2 − 1 × 0.2 × 0.5.
    assert!((volume(&m, "w") - 3.1).abs() < 1e-4, "{}", volume(&m, "w"));
    let told = said(&m, codes::W_NEAR_ALIGNED);
    assert_eq!(told.len(), 1, "W-NEAR-ALIGNED is not given:\n{}", s.told(&m));
    assert!(told[0].contains("`d`") && told[0].contains("`v`"), "{told:?}");
    let d = m.diags.iter().find(|d| d.code == codes::W_NEAR_ALIGNED).unwrap();
    assert!(!d.fixes.is_empty(), "\"with a fix that aligns the later to the earlier\"");
}

// ---- 4.5 rule 2: a cover that begins below the block ----

/// "The underside of the lowest counted cover that lies over the block … with its underside above the block's base" (4.5
/// rule 2); "a partition on the top storey follows the roof over it". The shed's plate is 3 m up at x = 0 and its
/// underside rises by half a metre for each metre, so over x = 8 it is 7 m up. `Vertical` of a roof cannot say how high its
/// slope goes: it "never reads the block's own plan position" nor a layout (3.2), and the shed here gives its plate and its
/// thickness, 3.0 to 3.3 m. A block whose base is above that is still under the roof.
#[test]
fn a_block_above_the_plate_of_a_shed_still_follows_it() {
    let shed = "level ground at 0\nlevel eave at ground + 3m { storey: false }\n\
        roof r on eave { outline: rect(10m, 8m), shape: shed, rise: 0.5 }\n";
    // The column is 30 cm square about (8, 4): the underside over it runs from 6.925 to 7.075 m, 7 m in the mean.
    let mut wrong = String::new();
    for base in [1.0, 3.2, 3.4, 5.0] {
        let (s, m) = read(&format!("{shed}column c at (8m, 4m) {{ base: {base}m }}\n"));
        let (low, high) = bounds(&m, "c");
        let v = volume(&m, "c");
        if !(near(low, (7.85, 3.85, base)) && near(high, (8.15, 4.15, 7.075)) && (v - 0.09 * (7.0 - base)).abs() < 1e-4) {
            wrong += &format!("base {base}: up to {} with {v} m³, not up to 7.075 with {} m³\n{}", high.z, 0.09 * (7.0 - base), s.told(&m));
        } else if said(&m, codes::N_AUTO_UNDER).len() != 1 {
            wrong += &format!("base {base}: no N-AUTO-UNDER\n");
        }
    }
    // A partition on a loft above the eaves, 20 cm thick from x = 7.8 to 8: the underside over it is 6.9 to 7 m.
    let (s, m) = read(&format!("{shed}level loft at ground + 3.5m\nwall p on loft from (8m, 1m) to (8m, 5m) {{ }}\n"));
    let (high, v) = (bounds(&m, "p").1, volume(&m, "p"));
    if !(near(high, (8.0, 5.0, 7.0)) && (v - 4.0 * 0.2 * (6.95 - 3.5)).abs() < 1e-4) {
        wrong += &format!("the partition: up to {} with {v} m³, not up to 7 with 2.76 m³\n{}", high.z, s.told(&m));
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

// ---- 3.3 and 3.5: one chain that is too long ----

/// "A chain of queries is at most 512 deep; each limit has its own diagnostic … naming the record that hit it" (3.3), and
/// "one mistake therefore produces one error and a list of what it stopped" (3.5). The engineer's own reading: "a blocked
/// value counts as depth 0, so one chain that is too long gives one error."
#[test]
fn one_chain_too_long_is_one_error() {
    // Each box stands on the one written after it.
    let mut text = String::new();
    for i in 0..300 {
        let on = if i + 1 < 300 { format!(" on b{}", i + 1) } else { String::new() };
        text += &format!("box b{i}{on} {{ size: (1m, 1m, 10cm) }}\n");
    }
    let mut s = Site::new(&text);
    let m = s.model();
    let deep: Vec<String> = m.diags.iter().filter(|d| d.code == codes::E_DEPTH).map(|d| format!("{} {}", s.place(d), d.message)).collect();
    assert!(m.diags.iter().all(|d| d.code == codes::E_DEPTH));
    // The boxes near the ground are built all the same.
    assert_eq!(info(&m, "b299").state, InstState::Evaluated);
    assert_eq!(info(&m, "b100").state, InstState::Evaluated);
    assert_eq!(deep.len(), 1, "one chain, and {} errors:\n{}", deep.len(), deep.join("\n"));
}

// ---- 3.2 and 14: the cost of the vertical rule ----

/// A tower: on each storey a ring of walls with no top, a tray, four columns and a window.
fn tower(n: usize) -> String {
    let mut text = String::from("level l0 at 0\n");
    for i in 1..=n {
        text += &format!("level l{i} at l{} + 3m\n", i - 1);
    }
    for i in 0..n {
        text += &format!("wall ring{i} on l{i} along rect(8m, 6m) {{ }}\nfloor deck{i} on l{i} {{ outline: rect(8m, 6m) }}\n");
        for (j, (x, y)) in [(2, 2), (6, 2), (6, 4), (2, 4)].iter().enumerate() {
            text += &format!("column c{i}_{j} on l{i} at ({x}m, {y}m) {{ }}\n");
        }
        text += &format!("window v{i} in ring{i}.south at left(1m) {{ width: 1m, height: 1m, sill: 1m }}\n");
    }
    text
}

/// How often the undersides of covers are asked for in a tower of `n` storeys.
fn soffits(n: usize) -> usize {
    let mut s = Site::with(house(), &tower(n));
    let m = s.model();
    assert!(errors(&m).is_empty(), "{}", s.told(&m));
    // Each column stands under the tray of the next level, and the last under nothing.
    assert_bounds(&m, "c0_0", (1.85, 1.85, 0.0), (2.15, 2.15, 2.75));
    s.ran().iter().filter(|q| q.starts_with("Soffit")).count()
}

/// Twice the storeys are twice the blocks, and each block has the same few covers near it as before: the work should
/// double. Here every block asks for the underside of every tray of the tower, those below it and those ten storeys above
/// it too, so the work is as the square of the height: 680 questions for 10 storeys, 2,760 for 20 and 11,120 for 40, and
/// 0.2 s, 0.7 s, 2.4 s and (80 storeys, 640 blocks) 9 s to evaluate, against "model C under 15 s and 60,000 cells" (14).
#[test]
fn a_tower_twice_as_high_is_twice_the_work() {
    let (ten, twenty) = (soffits(10), soffits(20));
    assert!(twenty <= ten * 3, "{ten} undersides were asked for in 10 storeys and {twenty} in 20");
}

// ---- 4.3: names that are no labels ----

/// "The corner names, `center`, `start`, `end`, `inside`, `front`, `back`, `left`, `right` cannot be used as labels" (4.3).
/// Taken as labels they hide the anchors of those names without a word.
#[test]
fn names_that_cannot_be_labels() {
    let k = "{ size: (1m, 60cm, 90cm) }\n";
    let mut wrong = String::new();
    for name in ["sw", "se", "ne", "nw", "center", "start", "end", "inside", "front", "back", "left", "right"] {
        let text = format!(
            "level ground at 0\nwall w on ground along poly(a: (0m, 0m), b: (6m, 0m), {name}: (6m, 4m), d: (0m, 4m)) {{ height: 3m }}\n"
        );
        let (_, m) = read(&text);
        if errors(&m).is_empty() {
            wrong += &format!("`{name}` is taken as a label\n");
        }
    }
    // What it leads to. A wall of one segment "has `right` and `left` (of travel)": this one runs north along x = 0 with its
    // body on its left, from x = -0.2 to 0. Its one edge is labelled `left`, and "the face named by the label is the one on
    // the right of travel", so `d.left` is now the right face.
    let run = "level ground at 0\nwall d on ground along polyline(left: (0m, 0m), (0m, 5m)) { height: 3m }\n";
    let (s, m) = read(&format!("{run}box k on ground against d.left {k}"));
    if errors(&m).is_empty() && !near(bounds(&m, "k").0, (-0.8, 2.0, 0.0)) {
        wrong += &format!("`d.left` is the right face of `d`: `k` is at {:?}\n{}", bounds(&m, "k").0, s.told(&m));
    }
    // And `sw`, a point of every block, is a face here.
    let ring = "level ground at 0\nwall w on ground along poly(a: (0m, 0m), b: (6m, 0m), c: (6m, 4m), sw: (0m, 4m)) { height: 3m }\n";
    let (s, m) = read(&format!("{ring}box k on ground at w.sw {k}"));
    let told: Vec<_> = m.diags.iter().filter(|d| d.severity == Severity::Error).map(|d| s.place(d)).collect();
    if told.iter().any(|t| t.starts_with("3:")) {
        wrong += &format!("`at w.sw` is refused, and the label is not: {told:?}\n");
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

/// "Ambiguous or unknown anchor: `E-ANCHOR`, listing the candidates with their labels" (3.5). Three edges with one label.
#[test]
fn a_label_given_to_three_edges_names_none_of_them() {
    let text = "level ground at 0\nwall w on ground along poly(a: (0m, 0m), a: (6m, 0m), a: (6m, 4m), (0m, 4m)) { height: 3m }\n\
        box k on ground against w.a { size: (1m, 60cm, 90cm) }\n";
    let (s, m) = read(text);
    assert!(!errors(&m).is_empty(), "`w.a` is one of three faces, and `k` is put at {:?} without a word\n{}", bounds(&m, "k").0, s.told(&m));
}

// ---- 4.5: the vertical rule by its numbers ----

/// Rules 2 and 3 and the opt-out for a column 30 cm square under a tray from 2.75 to 3 m and a second from 5.75 to 6 m.
#[test]
fn a_column_under_through_and_in_a_tray() {
    let two = "level ground at 0\nlevel first at ground + 3m\nlevel second at first + 3m\n\
        floor tray on first { outline: rect(6m, 4m) }\nfloor high on second { outline: rect(6m, 4m) }\n";
    let passage = 0.3 * 0.3 * 0.25;
    // (the column, its top, what the lower tray loses, what the upper one loses)
    let rows: &[(&str, f64, f64, f64)] = &[
        ("on ground at (2m, 2m) { }", 2.75, 0.0, 0.0),
        ("on tray at (2m, 2m) { }", 5.75, 0.0, 0.0),
        ("on ground at (2m, 2m) { top: 4m }", 4.0, passage, 0.0),
        // "At or below the top surface: the block stops under the cover, trimmed to its underside."
        ("on ground at (2m, 2m) { top: 2.9m }", 2.75, 0.0, 0.0),
        ("on ground at (2m, 2m) { top: first }", 2.75, 0.0, 0.0),
        ("on ground at (2m, 2m) { top: first + 0.001mm }", 2.75, 0.0, 0.0),
        ("on ground at (2m, 2m) { top: first + 1mm }", 3.001, passage, 0.0),
        ("on ground at (2m, 2m) { top: 7m }", 7.0, passage, passage),
        // `under` "switches off automatic passing"; `through` and `none` leave "the default height alone".
        ("on ground at (2m, 2m) { top: 7m, automatic: under }", 7.0, 0.0, 0.0),
        ("on ground at (2m, 2m) { automatic: through }", 2.7, 0.0, 0.0),
        ("on ground at (2m, 2m) { automatic: none }", 2.7, 0.0, 0.0),
        // Half under the edge of the tray: "a cover that lies over only part … sets no height".
        ("on ground at (6m, 2m) { }", 2.7, 0.0, 0.0),
        ("on ground at (6m, 2m) { top: 4m }", 4.0, passage / 2.0, 0.0),
    ];
    let mut wrong = String::new();
    for (column, top, lower, upper) in rows {
        let (s, m) = read(&format!("{two}column c {column}\n"));
        let got = (bounds(&m, "c").1.z, 6.0 - volume(&m, "tray"), 6.0 - volume(&m, "high"));
        if (got.0 - top).abs() > 2e-6 || (got.1 - lower).abs() > 1e-5 || (got.2 - upper).abs() > 1e-5 || !errors(&m).is_empty() {
            wrong += &format!("{column}: {got:?}, not {:?}\n{}", (top, lower, upper), s.told(&m));
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

/// Under a shed whose underside is 3 m up at x = 0 and rises by half a metre for each metre.
#[test]
fn walls_and_columns_under_a_slope() {
    let shed = "level ground at 0\nlevel eave at ground + 3m { storey: false }\n\
        roof r on eave { outline: rect(10m, 8m), shape: shed, rise: 0.5 }\n";
    // An oblique wall, 5 m long and 20 cm thick on the left of its line: its plan has the corners (1, 1), (5, 4),
    // (4.88, 4.16) and (0.88, 1.16), the area 1 m² and its middle at x = 2.94. It is sawn off by the slope, so its volume is
    // the area times the height of the underside over the middle, 3 + 2.94 / 2, and its highest point is over x = 5.
    let (s, m) = read(&format!("{shed}wall w on ground from (1m, 1m) to (5m, 4m) {{ }}\n"));
    assert!(errors(&m).is_empty(), "{}", s.told(&m));
    assert_bounds(&m, "w", (0.88, 1.0, 0.0), (5.0, 4.16, 5.5));
    assert!((volume(&m, "w") - 4.47).abs() < 1e-4, "{}", volume(&m, "w"));
    // A stated top of 4 m: the wall is under the slope where that is below 4 m, from x = 1 to 2, and 4 m high beyond.
    let (_, m) = read(&format!("{shed}wall w on ground from (1m, 2m) to (5m, 2m) {{ top: 4m }}\n"));
    assert!((volume(&m, "w") - 0.2 * (3.75 + 12.0)).abs() < 1e-4, "{}", volume(&m, "w"));
    assert!((volume(&m, "r") - 24.0).abs() < 1e-4);
    // A top above the roof everywhere: the wall passes, and the roof, 30 cm thick upright, loses 4 × 0.2 × 0.3.
    let (_, m) = read(&format!("{shed}wall w on ground from (1m, 2m) to (5m, 2m) {{ top: 7m }}\n"));
    assert!((volume(&m, "w") - 5.6).abs() < 1e-4 && (24.0 - volume(&m, "r") - 0.24).abs() < 1e-4);
    // A wall that begins outside the roof: "a cover that lies over only part of a segment sets no height".
    let (_, m) = read(&format!("{shed}wall w on ground from (-2m, 2m) to (5m, 2m) {{ }}\n"));
    assert_bounds(&m, "w", (-2.0, 2.0, 0.0), (5.0, 2.2, 2.7));
    // A glazing run is not sawn off: over x = 3.8 to 4 the underside runs from 4.9 to 5 m.
    let (_, m) = read(&format!("{shed}glazing g on ground from (4m, 1m) to (4m, 5m) {{ }}\n"));
    assert_eq!(errors(&m), [codes::E_UNDER_SLOPED]);
}

// ---- 4.1: storeys ----

#[test]
fn every_rule_of_the_storeys() {
    let text = "level ground at 0\nlevel first at ground + 3m\nlevel second at first + 3m\nlevel mezz at ground + 1.5m { storey: false }\n\
        level roofline at ground + 9m { storey: false }\n\
        wall tall on ground from (0m, 0m) to (6m, 0m) { top: second + 2m }\n\
        wall hair on ground from (0m, 2m) to (6m, 2m) { top: first + 0.5mm }\n\
        floor f1 on first { outline: rect(2m, 2m, at: (10m, 0m)) }\n\
        floor fm on mezz { outline: rect(2m, 2m, at: (14m, 0m)) }\n\
        window lo in tall.right at left(1m) { width: 1m, height: 1m, sill: 1m }\n\
        window on_level in tall.right at left(3m) { width: 1m, height: 1m, sill: first }\n\
        window below in tall.right at left(4.5m) { width: 50cm, height: 1m, sill: first - 10cm }\n\
        window hi in tall.right at left(5.2m) { width: 50cm, height: 1m, sill: second + 50cm }\n\
        box deep at (30m, 0m) { size: (1m, 1m, 2m), base: -5m }\n\
        box sky at (34m, 0m) { size: (1m, 1m, 1m), base: 20m }\n\
        box straddle at (38m, 0m) { size: (1m, 1m, 3.0005m), base: 2.9995m }\n";
    let (s, m) = read(text);
    assert!(errors(&m).is_empty(), "{}", s.told(&m));
    let of = |p: &str| info(&m, p).storeys.iter().map(|s| m.insts[s].path.clone()).collect::<Vec<_>>().join(" ");
    // "Every storey its vertical extent meets by more than MIN_FEATURE."
    assert_eq!(of("tall"), "ground first second");
    assert_eq!(of("hair"), "ground");
    assert_eq!(of("straddle"), "first");
    // "A floor belongs to the storey of the level it is on, although its slab hangs below"; on a bare datum, to "the storey
    // whose level is nearest above its top".
    assert_eq!(of("f1"), "first");
    assert_eq!(of("fm"), "first");
    // "The one storey that contains its sill or threshold, whatever its host spans."
    assert_eq!([of("lo"), of("on_level"), of("below"), of("hi")], ["ground", "first", "ground", "second"]);
    // "A block wholly below the lowest storey level belongs to the lowest storey."
    assert_eq!(of("deep"), "ground");
    assert_eq!(of("sky"), "second");
}

// ---- 4.8: defaults ----

/// "Searching the enclosing bodies innermost first (within one body the later `defaults` for a kind wins, parameter by
/// parameter)", in the body of a loop as in that of a group.
#[test]
fn defaults_in_the_body_of_a_loop() {
    let text = "defaults box { size: (1m, 1m, 1m) }\nfor i in 0..2 {\n  defaults box { size: (2m, 2m, 2m) }\n  \
        box a at (i * 5m, 0m) { }\n}\nbox b at (0m, 9m) { }\n";
    let (_, m) = Site::good(text);
    assert_bounds(&m, "a[1]", (5.0, 0.0, 0.0), (7.0, 2.0, 2.0));
    assert_bounds(&m, "b", (0.0, 9.0, 0.0), (1.0, 10.0, 1.0));
    let text = "defaults box { size: (1m, 1m, 1m) }\ndefaults box { origin: center }\ndefaults box { size: (3m, 1m, 1m) }\nbox b at (0m, 9m) { }\n";
    let (_, m) = Site::good(text);
    assert_bounds(&m, "b", (-1.5, 8.5, 0.0), (1.5, 9.5, 1.0));
}

// ---- 2.2: heights ----

/// "Every vertical parameter is a `Height`: it accepts an `Elev`, which is absolute, or a `Length`, measured up from the
/// block's datum. For a free-standing block the datum is its own base. For a hosted block it is the base line of the host
/// face … a bare `0` is a `Length` wherever a `Length` or a `Height` is expected (so `sill: 0` is zero above the datum)."
#[test]
fn heights_are_measured_from_the_datum_of_the_block() {
    let wall = "level ground at 0\nlevel first at ground + 3m\nwall w on first from (0m, 0m) to (6m, 0m) { height: 3m }\n";
    let v = |more: &str| format!("{wall}window k in w.right at left(1m) {{ width: 1m, {more} }}\n");
    places(&[
        (&v("height: 1m, sill: 90cm"), (1.0, 0.0, 3.9), (2.0, 0.1, 4.9)),
        (&v("height: 1m, sill: 0"), (1.0, 0.0, 3.0), (2.0, 0.1, 4.0)),
        (&v("height: 1m, sill: first + 90cm"), (1.0, 0.0, 3.9), (2.0, 0.1, 4.9)),
        (&v("sill: 90cm, head: 2.1m"), (1.0, 0.0, 3.9), (2.0, 0.1, 5.1)),
        (&v("sill: 90cm, head: first + 2.1m"), (1.0, 0.0, 3.9), (2.0, 0.1, 5.1)),
        // Half way up a face 3 m high, as a share of its height and as a length.
        (&format!("{wall}window k in w.right at (left(1m), 50%) {{ width: 1m, height: 1m }}\n"), (1.0, 0.0, 4.0), (2.0, 0.1, 5.0)),
        (&format!("{wall}window k in w.right at (left(1m), 1.5m) {{ width: 1m, height: 1m }}\n"), (1.0, 0.0, 4.0), (2.0, 0.1, 5.0)),
        (&format!("{wall}box k on first at (9m, 0m) {{ size: (1m, 1m), top: 2m }}\n"), (9.0, 0.0, 3.0), (10.0, 1.0, 5.0)),
        (&format!("{wall}box k on first at (9m, 0m) {{ size: (1m, 1m), top: first + 2m }}\n"), (9.0, 0.0, 3.0), (10.0, 1.0, 5.0)),
        (&format!("{wall}box k on first at (9m, 0m) {{ size: (1m, 1m, 1m), base: 0 }}\n"), (9.0, 0.0, 3.0), (10.0, 1.0, 4.0)),
        (&format!("{wall}box k on first at (9m, 0m) {{ size: (1m, 1m, 1m), base: 50cm }}\n"), (9.0, 0.0, 3.5), (10.0, 1.0, 4.5)),
        (&format!("{wall}box k on first at (9m, 0m) {{ size: (1m, 1m, 1m), base: ground + 50cm }}\n"), (9.0, 0.0, 0.5), (10.0, 1.0, 1.5)),
    ]);
    // "Openings also accept `head` in place of `height`", and not beside it.
    let (_, m) = read(&v("height: 1m, head: 2.1m"));
    assert_eq!(errors(&m), [codes::E_PARAM_BOTH]);
    // A top that is no higher than the base is no block.
    let (_, m) = read(&format!("{wall}box k on first at (9m, 0m) {{ size: (1m, 1m), top: 0 }}\n"));
    assert_eq!(errors(&m), [codes::E_RANGE]);
}
