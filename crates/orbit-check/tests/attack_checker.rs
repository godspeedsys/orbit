//! Adversarial tests for the checker of section 12, written against the public surface only (`orbit_check::check`).
//!
//! The inputs are the JSON fixtures of `tests/fixtures`, read from disk and changed here: every expectation is what
//! docs/ARCHITECTURE.md states for that input, never what the checker printed.

use std::path::PathBuf;

use orbit_base::bundle::*;
use orbit_base::num::{from_lattice, P3i, Plane, V2, V3};
use orbit_check::check;

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn load(name: &str) -> ProofBundle {
    let text = std::fs::read_to_string(fixture_path(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn failures(r: &Report) -> Vec<String> {
    r.verdicts
        .iter()
        .filter(|(_, _, v, _)| *v != Verdict::Proven)
        .map(|(c, _, v, m)| format!("{c:?} {v:?}: {m}"))
        .collect()
}

/// The whole-building fixtures say in their names what they are; `check`, the only entry the crate has, must agree.
#[test]
fn the_public_check_decides_the_full_fixtures_as_they_are_named() {
    let mut names: Vec<String> = std::fs::read_dir(fixture_path(""))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.starts_with("full-") && n.ends_with(".json"))
        .collect();
    names.sort();
    assert!(names.len() >= 20, "{} full fixtures", names.len());
    let mut wrong = Vec::new();
    for name in names {
        let r = check(&load(&name));
        if r.accepted != name.ends_with(".ok.json") {
            wrong.push(format!("{name}: accepted {} {:?}", r.accepted, failures(&r).first()));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// ---------------------------------------------------------------------------------------------------------------------
// A plan isometry of a whole bundle: a signed permutation of x and y (exact on the lattice) and a lattice translation.
// 12.7: "Translating a whole model by a lattice vector, rotating it ... in plan ... changes no verdict."
// ---------------------------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct Iso {
    /// plan matrix rows: x' = m[0]·(x, y), y' = m[1]·(x, y). Orthogonal; not always a lattice map: then vertices are
    /// snapped to the nearest lattice point, as the kernel snaps them (5.2).
    m: [[f64; 2]; 2],
    /// lattice translation
    t: [i64; 3],
}

impl Iso {
    fn mirrored(&self) -> bool {
        self.m[0][0] * self.m[1][1] - self.m[0][1] * self.m[1][0] < 0.0
    }
    fn tv(&self) -> V3 {
        V3::new(from_lattice(self.t[0]), from_lattice(self.t[1]), from_lattice(self.t[2]))
    }
    fn p3i(&self, p: P3i) -> P3i {
        let [x, y, z] = p.0;
        let (x, y) = (x as f64, y as f64);
        P3i([
            (self.m[0][0] * x + self.m[0][1] * y).round() as i64 + self.t[0],
            (self.m[1][0] * x + self.m[1][1] * y).round() as i64 + self.t[1],
            z + self.t[2],
        ])
    }
    fn dir2(&self, v: V2) -> V2 {
        V2::new(self.m[0][0] * v.x + self.m[0][1] * v.y, self.m[1][0] * v.x + self.m[1][1] * v.y)
    }
    fn pt2(&self, v: V2) -> V2 {
        let d = self.dir2(v);
        V2::new(d.x + self.tv().x, d.y + self.tv().y)
    }
    fn dir3(&self, v: V3) -> V3 {
        let d = self.dir2(V2::new(v.x, v.y));
        V3::new(d.x, d.y, v.z)
    }
    fn pt3(&self, v: V3) -> V3 {
        self.dir3(v) + self.tv()
    }
    fn plane(&self, p: &Plane) -> Plane {
        let n = self.dir3(p.n);
        Plane { n, d: p.d + n.dot(self.tv()) }
    }
    fn cell(&self, c: &mut CellRow) {
        for p in &mut c.planes {
            *p = self.plane(p);
        }
        for v in &mut c.verts {
            *v = self.p3i(*v);
        }
        if self.mirrored() {
            for (_, ring) in &mut c.faces {
                ring.reverse();
            }
        }
    }
    fn ring(&self, pts: &mut Vec<P3i>) {
        for v in pts.iter_mut() {
            *v = self.p3i(*v);
        }
        if self.mirrored() {
            pts.reverse();
        }
    }
    fn apply(&self, b: &ProofBundle) -> ProofBundle {
        let mut b = b.clone();
        assert!(b.issued.is_empty(), "sheets are not transformed here");
        let tz = self.tv().z;
        b.ground += tz;
        for body in &mut b.bodies {
            for c in body.shell.iter_mut().chain(&mut body.cells).chain(&mut body.dropped) {
                self.cell(c);
            }
            for v in &mut body.skin_verts {
                *v = self.p3i(*v);
            }
            for s in &mut body.skin {
                s.normal = self.dir3(s.normal);
                if self.mirrored() {
                    s.ring.reverse();
                }
            }
        }
        for c in &mut b.claims {
            if let Some(f) = &mut c.face {
                f.frame.origin = self.pt3(f.frame.origin);
                f.frame.x = self.dir3(f.frame.x);
                f.frame.y = self.dir3(f.frame.y);
                f.frame.z = self.dir3(f.frame.z);
            }
            for p in c.region.iter_mut().flatten() {
                *p = self.plane(p);
            }
            for r in &mut c.removed {
                self.cell(r);
            }
        }
        for c in &mut b.contacts {
            c.plane = self.plane(&c.plane);
            self.ring(&mut c.polygon);
        }
        for r in &mut b.roofs {
            let rings = r.footprints.iter_mut().chain(r.extended.iter_mut().flatten()).chain(r.attic.iter_mut());
            for ring in rings {
                for p in ring.iter_mut() {
                    *p = self.pt2(*p);
                }
            }
            for e in &mut r.edges {
                e.a = self.pt2(e.a);
                e.b = self.pt2(e.b);
                e.plate += tz;
                if let Some((u, t)) = &mut e.planes {
                    *u = self.plane(u);
                    *t = self.plane(t);
                }
            }
        }
        for s in &mut b.stairs {
            for f in &mut s.flights {
                f.dir = self.dir2(f.dir);
                f.arrival = (self.pt2(f.arrival.0), self.pt2(f.arrival.1));
            }
            if let Some((centre, _, turn)) = &mut s.axis {
                *centre = self.pt2(*centre);
                if self.mirrored() {
                    *turn = -*turn;
                }
            }
        }
        for c in &mut b.clearances {
            if let ClearanceKind::Swing { hinge, .. } = &mut c.kind {
                *hinge = self.pt2(*hinge);
            }
            for z in &mut c.cells {
                self.cell(z);
            }
        }
        for l in &mut b.lines {
            l.z += tz;
            for p in &mut l.points {
                *p = self.pt2(*p);
            }
        }
        for o in &mut b.evidence {
            match &mut o.evidence {
                Evidence::Certificates(list) => {
                    for c in list {
                        match c {
                            Certificate::Planes(rows) => {
                                for (_, _, p) in rows {
                                    *p = self.plane(p);
                                }
                            }
                            Certificate::Cover(rows) => {
                                for (_, pieces) in rows {
                                    for piece in pieces {
                                        self.ring(piece);
                                    }
                                }
                            }
                            Certificate::Data | Certificate::Contact(_) | Certificate::Path(_) => {}
                        }
                    }
                }
                Evidence::Counterexample(Counterexample::Ball { centre, .. }) => *centre = self.pt3(*centre),
                Evidence::Counterexample(Counterexample::Point(p)) => *p = self.pt3(*p),
                Evidence::Counterexample(_) | Evidence::Nothing => {}
            }
        }
        b
    }
}

const M: i64 = 1 << 20; // lattice steps in a metre

fn isometries() -> Vec<(&'static str, Iso)> {
    let id = [[1., 0.], [0., 1.]];
    vec![
        ("mirror x", Iso { m: [[-1., 0.], [0., 1.]], t: [0, 0, 0] }),
        ("mirror y", Iso { m: [[1., 0.], [0., -1.]], t: [0, 0, 0] }),
        ("quarter turn", Iso { m: [[0., -1.], [1., 0.]], t: [0, 0, 0] }),
        ("half turn", Iso { m: [[-1., 0.], [0., -1.]], t: [0, 0, 0] }),
        ("three quarter turn", Iso { m: [[0., 1.], [-1., 0.]], t: [0, 0, 0] }),
        ("mirror in the diagonal", Iso { m: [[0., 1.], [1., 0.]], t: [0, 0, 0] }),
        ("one lattice step", Iso { m: id, t: [1, -1, 1] }),
        ("3 km east, 2 km south, 500 m up", Iso { m: id, t: [3000 * M, -2000 * M, 500 * M] }),
        ("near the edge of the world", Iso { m: id, t: [8100 * M, -8100 * M, 8000 * M] }),
        ("mirrored and far", Iso { m: [[-1., 0.], [0., 1.]], t: [-7000 * M, 7000 * M, -3000 * M] }),
    ]
}

/// A turn in plan by an angle in degrees about the origin, then a lattice translation.
fn turn(degrees: f64, t: [i64; 3]) -> Iso {
    let (s, c) = degrees.to_radians().sin_cos();
    Iso { m: [[c, -s], [s, c]], t }
}

fn turns() -> Vec<(&'static str, Iso)> {
    let (s, c) = 30f64.to_radians().sin_cos();
    vec![
        ("30 degrees", turn(30.0, [0, 0, 0])),
        ("-30 degrees", turn(-30.0, [0, 0, 0])),
        ("45 degrees", turn(45.0, [0, 0, 0])),
        ("17.3 degrees", turn(17.3, [0, 0, 0])),
        ("120 degrees", turn(120.0, [0, 0, 0])),
        ("211 degrees and far", turn(211.0, [4000 * M + 7, -3000 * M - 3, 100 * M])),
        ("30 degrees, mirrored", Iso { m: [[-c, s], [s, c]], t: [0, 0, 0] }),
        // nearly square to the axes: the snapped vertices stand a few steps off every axis plane
        ("a thousandth of a degree", turn(0.001, [0, 0, 0])),
        ("a third of a degree", turn(0.3, [0, 0, 0])),
        ("89.99 degrees", turn(89.99, [0, 0, 0])),
        ("30 degrees, near the edge of the world", turn(30.0, [8000 * M, -8000 * M, 8000 * M])),
    ]
}

fn full_fixtures(suffix: &str) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(fixture_path(""))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.starts_with("full-") && n.ends_with(suffix))
        .collect();
    names.sort();
    names
}

fn failed_classes(r: &Report) -> Vec<(ObligationClass, Verdict)> {
    let mut out: Vec<_> = r
        .verdicts
        .iter()
        .filter(|(_, _, v, _)| *v != Verdict::Proven)
        .map(|(c, _, v, _)| (*c, *v))
        .collect();
    out.sort_by_key(|(c, v)| (*c, *v == Verdict::Refuted));
    out.dedup();
    out
}

/// 12.7 Metamorphic: a plan isometry of an accepted model is an accepted model.
#[test]
fn metamorphic_isometries_keep_accepted_models_accepted() {
    let mut wrong = Vec::new();
    for name in full_fixtures(".ok.json") {
        let b = load(&name);
        assert!(check(&b).accepted, "{name} is not accepted as it stands");
        for (what, iso) in isometries() {
            let r = check(&iso.apply(&b));
            if !r.accepted {
                wrong.push(format!("{name} [{what}]: {:?}", failures(&r).first()));
            }
        }
    }
    assert!(wrong.is_empty(), "{} cases rejected:\n{}", wrong.len(), wrong.join("\n"));
}

/// 12.7 Metamorphic: a plan isometry of a refuted model is refuted, for the same classes.
#[test]
fn metamorphic_isometries_keep_refuted_models_refuted() {
    let mut wrong = Vec::new();
    for name in full_fixtures(".bad.json") {
        let b = load(&name);
        let before = check(&b);
        assert!(!before.accepted, "{name} is accepted as it stands");
        for (what, iso) in isometries() {
            let r = check(&iso.apply(&b));
            if failed_classes(&r) != failed_classes(&before) {
                wrong.push(format!(
                    "{name} [{what}]: {:?} became {:?} {:?}",
                    failed_classes(&before),
                    failed_classes(&r),
                    failures(&r).first()
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{} cases changed:\n{}", wrong.len(), wrong.join("\n"));
}

// ---------------------------------------------------------------------------------------------------------------------
// Damaged bundles. 12.1: "The checker validates before it reasons"; 5.3: an operation "never panics". Whatever a bundle
// that still parses holds, `check` must return a report.
// ---------------------------------------------------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn count_nodes(v: &serde_json::Value) -> usize {
    match v {
        serde_json::Value::Array(a) => 1 + a.iter().map(count_nodes).sum::<usize>(),
        serde_json::Value::Object(o) => 1 + o.values().map(count_nodes).sum::<usize>(),
        _ => 1,
    }
}

/// Damages the `target`-th node of the tree in one of several ways. Returns the nodes left to skip.
fn damage(v: &mut serde_json::Value, target: &mut usize, rng: &mut Rng) -> bool {
    use serde_json::Value;
    if *target == 0 {
        match v {
            Value::Number(n) => {
                let x = n.as_f64().unwrap_or(0.0);
                let ints: [i64; 12] = [
                    0, 1, -1, 2, 65535, 65536, 4294967295, 8589934592, 8589934593, -8589934592, i64::MAX, i64::MIN,
                ];
                let floats = [0.5, -0.5, 1.0e-300, 1.0e300, -1.0e300, x + 1.0, x - 1.0, -x, x * 0.5, x * 2.0, x + 1.0e-6, 1.0e-7];
                *v = if n.is_f64() {
                    match rng.below(3) {
                        0 => serde_json::json!(ints[rng.below(ints.len())] as f64),
                        _ => serde_json::json!(floats[rng.below(floats.len())]),
                    }
                } else {
                    match rng.below(4) {
                        0 => serde_json::json!(n.as_i64().unwrap_or(0).wrapping_add(1)),
                        1 => serde_json::json!(n.as_i64().unwrap_or(0).wrapping_sub(1)),
                        _ => serde_json::json!(ints[rng.below(ints.len())]),
                    }
                };
            }
            Value::Array(a) => {
                let n = a.len();
                match rng.below(7) {
                    0 if n > 0 => {
                        a.remove(rng.below(n));
                    }
                    1 if n > 0 => {
                        let e = a[rng.below(n)].clone();
                        a.insert(rng.below(n + 1), e);
                    }
                    2 => a.clear(),
                    3 if n > 1 => {
                        let (i, j) = (rng.below(n), rng.below(n));
                        a.swap(i, j);
                    }
                    4 => a.reverse(),
                    5 if n > 0 => a.truncate(rng.below(n)),
                    _ if n > 0 => {
                        let e = a[0].clone();
                        for _ in 0..3 {
                            a.push(e.clone());
                        }
                    }
                    _ => {}
                }
            }
            Value::String(s) => {
                let words = ["", "none", "wall", "tread", "level", "water", "spiral", "site", "symbol", "ibc", "rail", "landing", "u", "l", "leaf", "frame"];
                *s = words[rng.below(words.len())].to_string();
            }
            Value::Bool(b) => *b = !*b,
            Value::Null | Value::Object(_) => {}
        }
        return true;
    }
    *target -= 1;
    match v {
        Value::Array(a) => a.iter_mut().any(|e| damage(e, target, rng)),
        Value::Object(o) => o.values_mut().any(|e| damage(e, target, rng)),
        _ => false,
    }
}

fn all_fixtures() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(fixture_path(""))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.ends_with(".json"))
        .collect();
    names.sort();
    names
}

fn rounds() -> usize {
    std::env::var("ATTACK_ROUNDS").ok().and_then(|s| s.parse().ok()).unwrap_or(40)
}

/// No bundle that parses makes `check` panic, and none that was damaged in a way validation refuses is accepted.
#[test]
fn damaged_bundles_never_panic() {
    let mut panics = Vec::new();
    let mut checked = 0usize;
    for name in all_fixtures() {
        let text = std::fs::read_to_string(fixture_path(&name)).unwrap();
        let Ok(tree) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let nodes = count_nodes(&tree);
        let mut rng = Rng(0xA77A_C4ED ^ name.len() as u64 ^ (nodes as u64) << 16);
        for round in 0..rounds() {
            let mut t = tree.clone();
            for _ in 0..1 + rng.below(3) {
                let mut target = rng.below(nodes);
                damage(&mut t, &mut target, &mut rng);
            }
            let Ok(bundle) = serde_json::from_value::<ProofBundle>(t.clone()) else {
                continue;
            };
            checked += 1;
            let outcome = std::panic::catch_unwind(|| {
                let r = check(&bundle);
                // the printers are part of the public surface too
                let heading = orbit_check::Heading { model: "m.oil", place: &|_| None, only: &[] };
                let _ = orbit_check::text(&bundle, &r, &heading);
                let _ = orbit_check::json(&bundle, &r, &heading);
            });
            if outcome.is_err() {
                let dump = std::env::temp_dir().join(format!("attack-panic-{}-{round}.json", name.trim_end_matches(".json")));
                let _ = std::fs::write(&dump, serde_json::to_string(&t).unwrap());
                panics.push(format!("{name} round {round} -> {}", dump.display()));
            }
        }
    }
    assert!(checked > 100, "only {checked} damaged bundles parsed");
    assert!(panics.is_empty(), "{} panics in {checked} bundles:\n{}", panics.len(), panics.join("\n"));
}

// ---- exploration: which single leaves can change without the verdict changing ----
fn leaves(v: &serde_json::Value, path: &mut Vec<String>, out: &mut Vec<(Vec<String>, serde_json::Value)>) {
    use serde_json::Value;
    match v {
        Value::Array(a) => {
            for (i, e) in a.iter().enumerate() {
                path.push(i.to_string());
                leaves(e, path, out);
                path.pop();
            }
        }
        Value::Object(o) => {
            for (k, e) in o {
                path.push(k.clone());
                leaves(e, path, out);
                path.pop();
            }
        }
        other => out.push((path.clone(), other.clone())),
    }
}

fn set_at(v: &mut serde_json::Value, path: &[String], new: serde_json::Value) {
    let mut at = v;
    for key in path {
        at = match at {
            serde_json::Value::Array(a) => &mut a[key.parse::<usize>().unwrap()],
            serde_json::Value::Object(o) => o.get_mut(key).unwrap(),
            _ => unreachable!(),
        };
    }
    *at = new;
}

#[test]
#[ignore = "exploration"]
fn explore_surviving_mutants() {
    use std::collections::BTreeMap;
    let only = std::env::var("ATTACK_ONLY").ok();
    let df: f64 = std::env::var("ATTACK_DF").ok().and_then(|s| s.parse().ok()).unwrap_or(0.37);
    let di: i64 = std::env::var("ATTACK_DI").ok().and_then(|s| s.parse().ok()).unwrap_or(400_000);
    let mut survivors: BTreeMap<String, (usize, usize, String)> = BTreeMap::new();
    for name in full_fixtures(".ok.json") {
        if only.as_ref().is_some_and(|o| !name.contains(o.as_str())) {
            continue;
        }
        let text = std::fs::read_to_string(fixture_path(&name)).unwrap();
        let tree: serde_json::Value = serde_json::from_str(&text).unwrap();
        let mut list = Vec::new();
        leaves(&tree, &mut Vec::new(), &mut list);
        for (path, old) in list {
            let new = match &old {
                serde_json::Value::Number(n) if n.is_f64() => serde_json::json!(n.as_f64().unwrap() + df),
                serde_json::Value::Number(n) => serde_json::json!(n.as_i64().unwrap() + di),
                serde_json::Value::Bool(b) => serde_json::json!(!b),
                _ => continue,
            };
            let mut t = tree.clone();
            set_at(&mut t, &path, new);
            let pattern: String = path
                .iter()
                .map(|k| if k.parse::<usize>().is_ok() { "*".to_string() } else { k.clone() })
                .collect::<Vec<_>>()
                .join("/");
            let entry = survivors.entry(pattern).or_insert((0, 0, String::new()));
            entry.1 += 1;
            let Ok(bundle) = serde_json::from_value::<ProofBundle>(t) else {
                continue;
            };
            if check(&bundle).accepted {
                if std::env::var("ATTACK_SHOW").is_ok_and(|w| path.join("/").contains(w.as_str())) {
                    println!("SURVIVOR {name}:{} was {old}", path.join("/"));
                }
                entry.0 += 1;
                if entry.2.is_empty() {
                    entry.2 = format!("{name}:{}", path.join("/"));
                }
            }
        }
    }
    for (pattern, (alive, total, first)) in survivors {
        if alive > 0 || std::env::var("ATTACK_ALL").is_ok() {
            println!("{alive:>6}/{total:<6} {pattern}   e.g. {first}");
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Bundles of axis-aligned boxes, written out by hand in the bundle's JSON: every number below is a lattice coordinate
// chosen here, and every expected verdict follows from the tolerances of 5.2 and the rules of 12.2 to 12.5.
// ---------------------------------------------------------------------------------------------------------------------

const RES: f64 = 1.0 / (1u64 << 20) as f64;

#[derive(Clone, Debug)]
struct Bx {
    name: &'static str,
    kind: &'static str,
    /// the shell cell
    shell: ([i64; 3], [i64; 3]),
    /// the final cells, which tile the shell
    cells: Vec<([i64; 3], [i64; 3])>,
}

fn bx(name: &'static str, kind: &'static str, lo: [i64; 3], hi: [i64; 3]) -> Bx {
    Bx { name, kind, shell: (lo, hi), cells: vec![(lo, hi)] }
}

fn id(i: usize) -> String {
    format!("{:032x}", i + 1)
}

fn m(steps: i64) -> f64 {
    steps as f64 * RES
}

fn box_verts(lo: [i64; 3], hi: [i64; 3]) -> Vec<[i64; 3]> {
    (0..8)
        .map(|k| {
            [
                if k & 1 == 0 { lo[0] } else { hi[0] },
                if k & 2 == 0 { lo[1] } else { hi[1] },
                if k & 4 == 0 { lo[2] } else { hi[2] },
            ]
        })
        .collect()
}

const BOX_FACES: [[u16; 4]; 6] = [[0, 4, 6, 2], [1, 3, 7, 5], [0, 1, 5, 4], [2, 6, 7, 3], [0, 2, 3, 1], [4, 5, 7, 6]];
const BOX_NORMALS: [[f64; 3]; 6] = [[-1., 0., 0.], [1., 0., 0.], [0., -1., 0.], [0., 1., 0.], [0., 0., -1.], [0., 0., 1.]];

fn plane_json(n: [f64; 3], d: f64) -> serde_json::Value {
    serde_json::json!({"n": {"x": n[0], "y": n[1], "z": n[2]}, "d": d})
}

fn box_cell(inst: usize, parent: usize, lo: [i64; 3], hi: [i64; 3]) -> serde_json::Value {
    let d = [-m(lo[0]), m(hi[0]), -m(lo[1]), m(hi[1]), -m(lo[2]), m(hi[2])];
    let planes: Vec<_> = (0..6).map(|f| plane_json(BOX_NORMALS[f], d[f])).collect();
    let faces: Vec<_> = (0..6).map(|f| serde_json::json!([f, BOX_FACES[f]])).collect();
    serde_json::json!({
        "faces": faces, "index": 0, "inst": id(inst), "material": 0, "parent": parent, "part": 0,
        "planes": planes, "role": "body", "verts": box_verts(lo, hi),
    })
}

/// Whether face `f` of cell `k` is wholly shared with the opposite face of another cell of the body.
fn is_inner(cells: &[([i64; 3], [i64; 3])], k: usize, f: usize) -> bool {
    let (axis, up) = (f / 2, f % 2 == 1);
    let (lo, hi) = cells[k];
    let at = if up { hi[axis] } else { lo[axis] };
    cells.iter().enumerate().any(|(j, (l, h))| {
        j != k
            && (if up { l[axis] } else { h[axis] }) == at
            && (0..3).filter(|a| *a != axis).all(|a| l[a] <= lo[a] && h[a] >= hi[a])
    })
}

struct Model {
    boxes: Vec<Bx>,
    ground: f64,
    /// (lower body, upper body, cell of each, z of the plane in steps, rectangle lo, hi in steps)
    contacts: Vec<(usize, usize, (usize, usize), i64, [i64; 2], [i64; 2])>,
    /// C1 planes: (body a, body b, cell of each, normal, d in metres), a below the plane
    planes: Vec<(usize, usize, (usize, usize), [f64; 3], f64)>,
    /// C1 witness balls: (body a, body b, centre, radius)
    balls: Vec<(usize, usize, [f64; 3], f64)>,
}

impl Model {
    fn new(boxes: Vec<Bx>) -> Model {
        Model { boxes, ground: 0.0, contacts: Vec::new(), planes: Vec::new(), balls: Vec::new() }
    }

    /// `upper` stands on `lower`: a horizontal separating plane at `z`, and the contact over `lo..hi`.
    fn rests(mut self, lower: usize, upper: usize, z: i64, lo: [i64; 2], hi: [i64; 2]) -> Model {
        self.contacts.push((lower, upper, (0, 0), z, lo, hi));
        self.planes.push((lower, upper, (0, 0), [0., 0., 1.], m(z)));
        self
    }

    fn json(&self) -> serde_json::Value {
        use serde_json::json;
        let mut kinds: Vec<&str> = Vec::new();
        for b in &self.boxes {
            if !kinds.contains(&b.kind) {
                kinds.push(b.kind);
            }
        }
        let class = |k: &str| match k {
            "site" | "terrain" | "water" => "site",
            _ => "object",
        };
        let kind_rows: Vec<_> = kinds
            .iter()
            .map(|k| json!({"class": class(k), "expects": [], "may_be_empty": false, "name": k, "physical": true, "roles": []}))
            .collect();
        let mut instances = Vec::new();
        let mut bodies = Vec::new();
        let mut evidence = Vec::new();
        for (i, b) in self.boxes.iter().enumerate() {
            instances.push(json!({
                "at": null, "bodies": [i], "facts": {"facts": [], "rules": "irc"}, "inst": id(i),
                "kind": kinds.iter().position(|k| *k == b.kind).unwrap(), "parent": null, "path": b.name,
                "state": "Evaluated", "storeys": [],
            }));
            let mut skin_verts: Vec<[i64; 3]> = Vec::new();
            let mut skin = Vec::new();
            let mut within = Vec::new();
            for (k, (lo, hi)) in b.cells.iter().enumerate() {
                let verts = box_verts(*lo, *hi);
                for f in 0..6 {
                    if is_inner(&b.cells, k, f) {
                        continue;
                    }
                    let ring: Vec<usize> = BOX_FACES[f]
                        .iter()
                        .map(|v| {
                            let p = verts[*v as usize];
                            skin_verts.iter().position(|q| *q == p).unwrap_or_else(|| {
                                skin_verts.push(p);
                                skin_verts.len() - 1
                            })
                        })
                        .collect();
                    let n = BOX_NORMALS[f];
                    skin.push(json!({"normal": {"x": n[0], "y": n[1], "z": n[2]}, "ring": ring, "source": [k, f]}));
                }
                // G2: the cells of one body that touch are separated by the plane they share.
                for (j, (l, h)) in b.cells.iter().enumerate().skip(k + 1) {
                    for axis in 0..3 {
                        let mut n = [0.0; 3];
                        if hi[axis] == l[axis] {
                            n[axis] = 1.0;
                            within.push(json!([{"Body": [i, k]}, {"Body": [i, j]}, plane_json(n, m(hi[axis]))]));
                        } else if h[axis] == lo[axis] {
                            n[axis] = -1.0;
                            within.push(json!([{"Body": [i, k]}, {"Body": [i, j]}, plane_json(n, -m(lo[axis]))]));
                        }
                    }
                }
            }
            bodies.push(json!({
                "id": id(i), "members": [id(i)], "dropped": [],
                "shell": [box_cell(i, 0, b.shell.0, b.shell.1)],
                "cells": b.cells.iter().map(|(lo, hi)| box_cell(i, 0, *lo, *hi)).collect::<Vec<_>>(),
                "skin_verts": skin_verts, "skin": skin,
            }));
            for class in ["G1", "G3", "G4"] {
                evidence.push(json!({"class": class, "evidence": {"Certificates": ["Data"]}, "subjects": [id(i)]}));
            }
            evidence.push(json!({"class": "G2", "evidence": {"Certificates": [{"Planes": within}]}, "subjects": [id(i)]}));
            evidence.push(json!({"class": "G5", "evidence": {"Certificates": [{"Planes": []}]}, "subjects": [id(i)]}));
            if class(b.kind) != "site" {
                evidence.push(json!({"class": "S1", "evidence": {"Certificates": ["Data"]}, "subjects": [id(i)]}));
            }
        }
        let contacts: Vec<_> = self
            .contacts
            .iter()
            .map(|(a, b, (ka, kb), z, lo, hi)| {
                json!({
                    "a": {"Body": [a, ka]}, "b": {"Body": [b, kb]}, "plane": plane_json([0., 0., 1.], m(*z)),
                    "polygon": [[lo[0], lo[1], z], [hi[0], lo[1], z], [hi[0], hi[1], z], [lo[0], hi[1], z]],
                })
            })
            .collect();
        let mut pairs: Vec<(usize, usize)> = self.planes.iter().map(|p| (p.0, p.1)).collect();
        pairs.sort_unstable();
        pairs.dedup();
        for (a, b) in pairs {
            let rows: Vec<_> = self
                .planes
                .iter()
                .filter(|p| (p.0, p.1) == (a, b))
                .map(|(_, _, (ka, kb), n, d)| json!([{"Body": [a, ka]}, {"Body": [b, kb]}, plane_json(*n, *d)]))
                .collect();
            evidence.push(json!({"class": "C1", "evidence": {"Certificates": [{"Planes": rows}]}, "subjects": [id(a), id(b)]}));
        }
        for (a, b, c, r) in &self.balls {
            evidence.push(json!({
                "class": "C1", "subjects": [id(*a), id(*b)],
                "evidence": {"Counterexample": {"Ball": {
                    "centre": {"x": c[0], "y": c[1], "z": c[2]}, "radius": r, "a": {"Body": [a, 0]}, "b": {"Body": [b, 0]},
                }}},
            }));
        }
        json!({
            "attested": [], "bodies": bodies, "catalog": 1, "claims": [], "clearances": [], "contacts": contacts,
            "evidence": evidence, "format": 1, "ground": self.ground, "instances": instances, "issued": [],
            "kinds": kind_rows, "lines": [], "materials": ["stone"], "narrowed": [], "relations": [], "roofs": [],
            "rules": "irc", "stairs": [],
        })
    }

    fn bundle(&self) -> ProofBundle {
        serde_json::from_value(self.json()).expect("the model is a bundle")
    }

    fn report(&self) -> Report {
        check(&self.bundle())
    }
}

/// The verdicts of one class whose subjects are exactly these bodies, in any order.
fn verdicts_of(r: &Report, class: ObligationClass, bodies: &[usize]) -> Vec<(Verdict, String)> {
    let mut want: Vec<String> = bodies.iter().map(|i| id(*i)).collect();
    want.sort();
    r.verdicts
        .iter()
        .filter(|(c, s, _, _)| {
            let mut have: Vec<String> = s.iter().map(|i| format!("{:032x}", i.0)).collect();
            have.sort();
            *c == class && have == want
        })
        .map(|(_, _, v, msg)| (*v, msg.clone()))
        .collect()
}

fn one_verdict(r: &Report, class: ObligationClass, bodies: &[usize]) -> Verdict {
    let all = verdicts_of(r, class, bodies);
    assert!(!all.is_empty(), "no {class:?} verdict for {bodies:?}: {:?}", failures(r));
    if all.iter().any(|(v, _)| *v == Verdict::Refuted) {
        Verdict::Refuted
    } else if all.iter().any(|(v, _)| *v == Verdict::Undecided) {
        Verdict::Undecided
    } else {
        Verdict::Proven
    }
}

const SLAB: ([i64; 3], [i64; 3]) = ([-9 * M, -9 * M, -M], [13 * M, 13 * M, 0]);

/// A site slab with its top at 0, a unit cube `a` on it, and a unit cube `b` on that, sunk `sink` steps into `a`.
fn stack(sink: i64) -> Model {
    Model::new(vec![
        bx("ground", "site", SLAB.0, SLAB.1),
        bx("a", "object", [0, 0, 0], [M, M, M]),
        bx("b", "object", [0, 0, M - sink], [M, M, 2 * M - sink]),
    ])
    .rests(0, 1, 0, [0, 0], [M, M])
    .rests(1, 2, M, [0, 0], [M, M])
}

#[test]
fn the_box_models_are_accepted_as_built() {
    let r = stack(0).report();
    assert!(r.accepted, "{:?}", failures(&r));
}

/// 12.2: "A and B do not collide" means an overlap of at most `TOL` (64 steps) along some direction; 12.4: a ball of
/// radius `T_SEP / 2` (128 steps) inside both refutes; anything between is undecided and fails.
#[test]
fn c1_holds_its_tolerance_band_exactly() {
    for sink in [1, 16, 32, 63] {
        let r = stack(sink).report();
        assert!(r.accepted, "an overlap of {sink} steps is within TOL: {:?}", failures(&r));
    }
    for sink in [65, 100, 200, 255] {
        let r = stack(sink).report();
        assert!(!r.accepted, "an overlap of {sink} steps is beyond TOL");
        assert_eq!(one_verdict(&r, ObligationClass::C1, &[1, 2]), Verdict::Undecided, "{sink}: {:?}", failures(&r));
    }
    // Deep enough for a ball of 140 steps: stated, it refutes; the false plane beside it changes nothing.
    let mut deep = stack(300);
    deep.balls.push((1, 2, [0.5, 0.5, m(M - 150)], m(140)));
    let r = deep.report();
    assert_eq!(one_verdict(&r, ObligationClass::C1, &[1, 2]), Verdict::Refuted, "{:?}", failures(&r));
    // The same collision with no witness is still not accepted.
    let r = stack(300).report();
    assert!(!r.accepted);
    assert_ne!(one_verdict(&r, ObligationClass::C1, &[1, 2]), Verdict::Proven);
    // A ball that is too small, or that pokes out of one cell, refutes nothing: the pair of boxes in contact is proven.
    let mut fine = stack(0);
    fine.balls.push((1, 2, [0.5, 0.5, 1.0], m(140)));
    assert_ne!(one_verdict(&fine.report(), ObligationClass::C1, &[1, 2]), Verdict::Refuted);
}

/// 12.4: "Every overlapping pair must carry a certificate or a witness." Two bodies whose boxes only touch owe one too.
#[test]
fn c1_wants_a_certificate_for_boxes_that_touch() {
    let mut model = stack(0);
    model.planes.retain(|p| (p.0, p.1) != (1, 2));
    let r = model.report();
    assert!(!r.accepted, "the pair a, b has no certificate");
}

/// 12.2: the certificate's direction must separate. A plane that is turned over, tilted, or elsewhere proves nothing.
#[test]
fn c1_rejects_planes_that_do_not_separate() {
    let cases: [(&str, [f64; 3], f64); 4] = [
        ("turned over", [0., 0., -1.], -1.0),
        ("an axis along which they overlap", [1., 0., 0.], 1.0),
        ("the right direction, a metre away", [0., 0., 1.], 2.0),
        ("the right direction, 100 steps away", [0., 0., 1.], 1.0 + 100.0 * RES),
    ];
    for (what, n, d) in cases {
        let mut model = stack(0);
        for p in model.planes.iter_mut().filter(|p| (p.0, p.1) == (1, 2)) {
            (p.3, p.4) = (n, d);
        }
        let r = model.report();
        assert!(!r.accepted, "{what}");
        assert_ne!(one_verdict(&r, ObligationClass::C1, &[1, 2]), Verdict::Proven, "{what}");
    }
}

/// 12.5: a component that no contact joins to a root floats; a contact must be at least `A_MIN` (0.25 cm²).
#[test]
fn s1_floating_and_small_contacts() {
    // b hangs one millimetre over a: no contact, no certificate needed between them (their boxes are apart).
    let lift = 1049;
    let mut model = Model::new(vec![
        bx("ground", "site", SLAB.0, SLAB.1),
        bx("a", "object", [0, 0, 0], [M, M, M]),
        bx("b", "object", [0, 0, M + lift], [M, M, 2 * M + lift]),
    ])
    .rests(0, 1, 0, [0, 0], [M, M]);
    let r = model.report();
    assert_eq!(one_verdict(&r, ObligationClass::S1, &[2]), Verdict::Refuted, "{:?}", failures(&r));
    assert_eq!(one_verdict(&r, ObligationClass::S1, &[1]), Verdict::Proven);
    // The prover states a contact all the same: the polygon is in no face of b.
    model.contacts.push((1, 2, (0, 0), M, [0, 0], [M, M]));
    let r = model.report();
    assert_eq!(one_verdict(&r, ObligationClass::S1, &[2]), Verdict::Refuted, "{:?}", failures(&r));

    // A post of side `w` steps on a: 4 mm square is 0.16 cm² and floats; 6 mm square is 0.36 cm² and stands.
    let post = |w: i64| {
        Model::new(vec![
            bx("ground", "site", SLAB.0, SLAB.1),
            bx("a", "object", [0, 0, 0], [M, M, M]),
            bx("post", "object", [1000, 1000, M], [1000 + w, 1000 + w, 2 * M]),
        ])
        .rests(0, 1, 0, [0, 0], [M, M])
        .rests(1, 2, M, [1000, 1000], [1000 + w, 1000 + w])
    };
    let thin = post(4194).report(); // 4.0 mm
    assert_eq!(one_verdict(&thin, ObligationClass::S1, &[2]), Verdict::Refuted, "{:?}", failures(&thin));
    let stout = post(6291).report(); // 6.0 mm
    assert!(stout.accepted, "{:?}", failures(&stout));
}

/// 12.5: a contact counts by the part of its polygon that lies in both faces. One stated larger than the faces it joins
/// is no contact (12.7: "a contact polygon outside its face" must be rejected).
#[test]
fn s1_does_not_take_a_contact_larger_than_its_faces() {
    let mut model = Model::new(vec![
        bx("ground", "site", SLAB.0, SLAB.1),
        bx("a", "object", [0, 0, 0], [M, M, M]),
        bx("post", "object", [1000, 1000, M], [1000 + 4194, 1000 + 4194, 2 * M]),
    ])
    .rests(0, 1, 0, [0, 0], [M, M]);
    // the true contact is 4 mm square; the row states the whole top of a
    model.contacts.push((1, 2, (0, 0), M, [0, 0], [M, M]));
    model.planes.push((1, 2, (0, 0), [0., 0., 1.], 1.0));
    let r = model.report();
    assert!(!r.accepted, "a 0.16 cm² contact was taken for a square metre");
    assert_ne!(one_verdict(&r, ObligationClass::S1, &[2]), Verdict::Proven);
}

/// 12.5: "Roots are the components of site blocks; in a model with none, any component with a vertex at or below
/// `document.ground`."
#[test]
fn s1_without_a_site_roots_at_the_ground_height() {
    let build = |ground: f64, base: i64| {
        let mut model = Model::new(vec![
            bx("a", "object", [0, 0, base], [M, M, base + M]),
            bx("b", "object", [0, 0, base + M], [M, M, base + 2 * M]),
        ])
        .rests(0, 1, base + M, [0, 0], [M, M]);
        model.ground = ground;
        model.report()
    };
    let r = build(0.0, 0);
    assert!(r.accepted, "a stands at the ground: {:?}", failures(&r));
    let r = build(5.0, 5 * M);
    assert!(r.accepted, "the ground is at 5 m and a stands on it: {:?}", failures(&r));
    let r = build(0.75, 0);
    assert!(r.accepted, "a reaches below the ground: {:?}", failures(&r));
    // One millimetre above the ground nothing is rooted.
    let r = build(0.0, 1049);
    assert_eq!(one_verdict(&r, ObligationClass::S1, &[0]), Verdict::Refuted, "{:?}", failures(&r));
    assert_eq!(one_verdict(&r, ObligationClass::S1, &[1]), Verdict::Refuted, "{:?}", failures(&r));
    // The ground far below: the same.
    let r = build(-3.0, 0);
    assert!(!r.accepted, "nothing reaches down to -3 m");
}

/// 12.5: "`water` is neither a root nor a support."
#[test]
fn s1_water_bears_nothing() {
    let build = |reach: i64| {
        Model::new(vec![
            bx("land", "terrain", [10 * M, 0, -M], [14 * M, 4 * M, 0]),
            bx("pond", "water", [0, 0, -M], [10 * M, 4 * M, 0]),
            bx("raft", "object", [8 * M, M, 0], [reach, 2 * M, M / 4]),
        ])
    };
    // The raft lies on the pond alone.
    let afloat = build(9 * M)
        .rests(1, 2, 0, [8 * M, M], [9 * M, 2 * M]);
    let mut afloat = afloat;
    afloat.planes.push((0, 1, (0, 0), [-1., 0., 0.], -10.0));
    let r = afloat.report();
    assert_eq!(one_verdict(&r, ObligationClass::S1, &[2]), Verdict::Refuted, "{:?}", failures(&r));
    // The same raft reaching a metre onto the land stands.
    let mut ashore = build(11 * M)
        .rests(1, 2, 0, [8 * M, M], [10 * M, 2 * M])
        .rests(0, 2, 0, [10 * M, M], [11 * M, 2 * M]);
    ashore.planes.push((0, 1, (0, 0), [-1., 0., 0.], -10.0));
    let r = ashore.report();
    assert!(r.accepted, "{:?}", failures(&r));
}

/// 12.7: "splitting one cell in two changes no verdict".
#[test]
fn splitting_a_cell_changes_no_verdict() {
    // The middle cube of a stack of three, split by a horizontal plane and then by a vertical one.
    let three = |cells: Vec<([i64; 3], [i64; 3])>| {
        let mut b = bx("b", "object", [0, 0, M], [M, M, 2 * M]);
        b.cells = cells;
        Model::new(vec![
            bx("ground", "site", SLAB.0, SLAB.1),
            bx("a", "object", [0, 0, 0], [M, M, M]),
            b,
            bx("c", "object", [0, 0, 2 * M], [M, M, 3 * M]),
        ])
        .rests(0, 1, 0, [0, 0], [M, M])
    };
    let whole = three(vec![([0, 0, M], [M, M, 2 * M])])
        .rests(1, 2, M, [0, 0], [M, M])
        .rests(2, 3, 2 * M, [0, 0], [M, M]);
    assert!(whole.report().accepted);

    let h = M + M / 2;
    let mut level = three(vec![([0, 0, M], [M, M, h]), ([0, 0, h], [M, M, 2 * M])]).rests(1, 2, M, [0, 0], [M, M]);
    level.contacts.push((2, 3, (1, 0), 2 * M, [0, 0], [M, M]));
    level.planes.push((2, 3, (1, 0), [0., 0., 1.], 2.0));
    let r = level.report();
    assert!(r.accepted, "split level: {:?}", failures(&r));

    let x = M / 2;
    let mut upright = three(vec![([0, 0, M], [x, M, 2 * M]), ([x, 0, M], [M, M, 2 * M])]);
    for (k, (x0, x1)) in [(0usize, (0, x)), (1, (x, M))] {
        upright.contacts.push((1, 2, (0, k), M, [x0, 0], [x1, M]));
        upright.planes.push((1, 2, (0, k), [0., 0., 1.], 1.0));
        upright.contacts.push((2, 3, (k, 0), 2 * M, [x0, 0], [x1, M]));
        upright.planes.push((2, 3, (k, 0), [0., 0., 1.], 2.0));
    }
    let r = upright.report();
    assert!(r.accepted, "split upright: {:?}", failures(&r));
}

/// 12.1: "every lattice coordinate within `WORLD_MAX`". A model that reaches the limit exactly is inside it.
#[test]
fn the_edge_of_the_world_is_inside_it() {
    let edge = 8192 * M;
    let at = |hi: i64| {
        Model::new(vec![
            bx("ground", "site", [hi - 4 * M, 0, -M], [hi, 4 * M, 0]),
            bx("a", "object", [hi - 2 * M, M, 0], [hi - M, 2 * M, M]),
        ])
        .rests(0, 1, 0, [hi - 2 * M, M], [hi - M, 2 * M])
        .report()
    };
    let r = at(edge);
    assert!(r.accepted, "{:?}", failures(&r));
    assert!(!at(edge + 1).accepted, "one step beyond WORLD_MAX");
}

/// G1 (12.3): "a final cell at least `MIN_FEATURE` wide" (1024 steps), compared in the design's favour by the margins of
/// 12.2, which are `T_VTX` a side.
#[test]
fn g1_minimum_feature() {
    let plate = |t: i64| {
        Model::new(vec![
            bx("ground", "site", SLAB.0, SLAB.1),
            bx("plate", "object", [0, 0, 0], [M, M, t]),
        ])
        .rests(0, 1, 0, [0, 0], [M, M])
        .report()
    };
    let r = plate(1024);
    assert!(r.accepted, "{:?}", failures(&r));
    let r = plate(900);
    assert_eq!(one_verdict(&r, ObligationClass::G1, &[1]), Verdict::Refuted, "{:?}", failures(&r));
}

/// G1 (12.3): "every vertex within `T_VTX` of each plane it is on", 16 steps.
#[test]
fn g1_vertices_against_their_planes() {
    let shifted = |steps: f64| {
        let mut v = stack(0).json();
        let d = &mut v["bodies"][1]["cells"][0]["planes"][5]["d"];
        *d = serde_json::json!(d.as_f64().unwrap() + steps * RES);
        check(&serde_json::from_value::<ProofBundle>(v).unwrap())
    };
    for steps in [15.0, -15.0] {
        let r = shifted(steps);
        assert_eq!(one_verdict(&r, ObligationClass::G1, &[1]), Verdict::Proven, "{steps}: {:?}", failures(&r));
    }
    for steps in [17.0, -17.0, 1000.0] {
        let r = shifted(steps);
        assert_eq!(one_verdict(&r, ObligationClass::G1, &[1]), Verdict::Refuted, "{steps}: {:?}", failures(&r));
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// What the bundle says about itself is not what decides what is owed (12.3: "The checker decides what must be proved").
// ---------------------------------------------------------------------------------------------------------------------

/// 12.3: S1 is owed by "every connected component of a body that is not a site block". What a body is made of is in its
/// cells' tags, which are trusted (12.2); the `id` a body row states for itself is not on that list. A cube that hangs in
/// the air does not stop floating because its body row carries the id of the terrain.
#[test]
fn s1_is_owed_by_what_the_cells_are_not_by_the_id_the_body_states() {
    let lift = M / 2;
    let model = Model::new(vec![
        bx("ground", "site", SLAB.0, SLAB.1),
        bx("a", "object", [0, 0, 0], [M, M, M]),
        bx("kite", "object", [0, 0, M + lift], [M, M, 2 * M + lift]),
    ])
    .rests(0, 1, 0, [0, 0], [M, M]);
    let honest = model.report();
    assert_eq!(one_verdict(&honest, ObligationClass::S1, &[2]), Verdict::Refuted);

    let mut v = model.json();
    v["bodies"][2]["id"] = serde_json::json!(id(0));
    v["bodies"][2]["members"] = serde_json::json!([id(0)]);
    // its G rows are filed under the id it now states; the S1 row it owed is dropped with it
    let rows = v["evidence"].as_array_mut().unwrap();
    rows.retain(|e| !(e["class"] == "S1" && e["subjects"][0] == id(2)));
    for e in rows.iter_mut() {
        if e["subjects"].as_array().unwrap().len() == 1 && e["subjects"][0] == id(2) {
            e["subjects"][0] = serde_json::json!(id(0));
        }
    }
    let r = check(&serde_json::from_value::<ProofBundle>(v).unwrap());
    assert!(
        !r.accepted,
        "a cube of an `object` instance hangs half a metre over everything and the model is accepted: {:?}",
        r.verdicts.iter().filter(|(c, ..)| *c == ObligationClass::S1).collect::<Vec<_>>()
    );
}

/// The same, with a body row that names both blocks as its members, which no rule of the bundle's form forbids: the cube
/// is still a component that is no site block, and it floats whether or not the row it owes is there.
#[test]
fn s1_is_owed_for_a_cube_in_a_body_that_goes_by_the_terrain() {
    let lift = M / 2;
    let model = Model::new(vec![
        bx("ground", "site", SLAB.0, SLAB.1),
        bx("kite", "object", [0, 0, lift], [M, M, M + lift]),
    ]);
    for drops_its_row in [false, true] {
        let mut v = model.json();
        v["bodies"][1]["id"] = serde_json::json!(id(0));
        v["bodies"][1]["members"] = serde_json::json!([id(0), id(1)]);
        let rows = v["evidence"].as_array_mut().unwrap();
        rows.retain(|e| !(drops_its_row && e["class"] == "S1"));
        for e in rows.iter_mut() {
            if e["subjects"].as_array().unwrap().len() == 1 {
                e["subjects"][0] = serde_json::json!(id(0));
            }
        }
        let r = check(&serde_json::from_value::<ProofBundle>(v).unwrap());
        assert_eq!(one_verdict(&r, ObligationClass::S1, &[0]), Verdict::Refuted, "{:?}", failures(&r));
        assert!(failures(&r).iter().any(|f| f.contains("floating: `kite`")), "{:?}", failures(&r));
        let missing = failures(&r).iter().any(|f| f.contains("missing obligation: S1"));
        assert_eq!(missing, drops_its_row, "{:?}", failures(&r));
    }
}

fn edit(name: &str, change: impl FnOnce(&mut serde_json::Value)) -> Report {
    let text = std::fs::read_to_string(fixture_path(name)).unwrap();
    let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
    change(&mut v);
    check(&serde_json::from_value::<ProofBundle>(v).expect("still a bundle"))
}

/// 12.3: a stair owes L1 "for one flight zone per flight, one zone per landing and two approach zones"; a hinged door
/// owes L1 for its swing. A bundle from which one of those zones is gone, or in which it has no cells, proves less.
#[test]
fn l1_wants_every_zone_a_stair_or_a_door_owes() {
    let mut wrong = Vec::new();
    for name in full_fixtures(".ok.json") {
        let b = load(&name);
        for (i, c) in b.clearances.iter().enumerate() {
            if matches!(c.kind, ClearanceKind::Declared) {
                continue;
            }
            let gone = edit(&name, |v| {
                v["clearances"].as_array_mut().unwrap().remove(i);
                // the addresses of the zones after it move down by one
                let text = serde_json::to_string(v).unwrap();
                let mut t = text;
                for j in i + 1..b.clearances.len() {
                    t = t.replace(&format!("{{\"Zone\":[{j},"), &format!("{{\"Zone\":[{},", j - 1));
                }
                *v = serde_json::from_str(&t).unwrap();
            });
            if gone.accepted {
                wrong.push(format!("{name}: accepted without its zone {i} ({:?})", c.kind));
            }
            let hollow = edit(&name, |v| v["clearances"][i]["cells"] = serde_json::json!([]));
            if hollow.accepted {
                wrong.push(format!("{name}: accepted with zone {i} ({:?}) empty", c.kind));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// 12.3: a stair whose fact `railing` is not `none` owes "at least one `rail` cell per flight".
#[test]
fn r1_wants_a_rail_on_every_flight() {
    for name in ["full-stair-well.ok.json", "full-stair-foot.ok.json", "full-stair-headroom.ok.json"] {
        let r = edit(name, |v| {
            for f in v["stairs"][0]["flights"].as_array_mut().unwrap() {
                f["rails"] = serde_json::json!([]);
            }
        });
        assert!(!r.accepted, "{name}: no flight names a railing and the stair is accepted");
    }
}

/// 12.3 E1: "every obligation the checker expects is present". Each class a fixture files is owed: without its rows the
/// bundle is refused, and the refusal is E1's.
#[test]
fn e1_misses_every_class_that_is_dropped() {
    let mut wrong = Vec::new();
    for name in full_fixtures(".ok.json") {
        let b = load(&name);
        let mut classes: Vec<ObligationClass> = b.evidence.iter().map(|e| e.class).collect();
        classes.sort();
        classes.dedup();
        for class in classes {
            let mut c = b.clone();
            c.evidence.retain(|e| e.class != class);
            let r = check(&c);
            let e1 = r.verdicts.iter().any(|(k, _, v, _)| *k == ObligationClass::E1 && *v == Verdict::Refuted);
            if r.accepted || !e1 {
                wrong.push(format!("{name}: without its {class:?} rows: accepted={} E1 refuted={e1}", r.accepted));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// 12.3 E1: "no instance is `Blocked`".
#[test]
fn e1_refuses_a_blocked_instance() {
    for name in full_fixtures(".ok.json") {
        let b = load(&name);
        for i in 0..b.instances.len() {
            let r = edit(&name, |v| v["instances"][i]["state"] = serde_json::json!("Blocked"));
            assert!(!r.accepted, "{name}: instance {i} is blocked");
        }
    }
}

/// The checker is a function of the bundle: the same bundle twice, and the bundle through its JSON, give one report.
#[test]
fn the_report_is_deterministic() {
    for name in full_fixtures(".json") {
        let b = load(&name);
        let (first, second) = (check(&b), check(&b));
        assert_eq!(serde_json::to_string(&first).unwrap(), serde_json::to_string(&second).unwrap(), "{name}");
        let again: ProofBundle = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
        assert_eq!(serde_json::to_string(&first).unwrap(), serde_json::to_string(&check(&again)).unwrap(), "{name}");
    }
}

/// The order of the evidence rows, and of the subjects in each, is the prover's and means nothing (12.3: the checker
/// derives what is owed itself).
#[test]
fn the_order_of_the_evidence_changes_no_verdict() {
    for name in full_fixtures(".json") {
        let b = load(&name);
        let before = check(&b);
        let mut c = b.clone();
        c.evidence.reverse();
        for e in &mut c.evidence {
            e.subjects.reverse();
        }
        let after = check(&c);
        assert_eq!(before.accepted, after.accepted, "{name}");
        assert_eq!(failed_classes(&before), failed_classes(&after), "{name}");
    }
}

/// The rows of the contact table are named by index: listed in the opposite order, with every index that names one
/// turned to match, they are the same table.
#[test]
fn the_order_of_the_contact_table_changes_no_verdict() {
    for name in full_fixtures(".json") {
        let b = load(&name);
        let before = check(&b);
        let mut c = b.clone();
        let n = c.contacts.len() as u32;
        c.contacts.reverse();
        for e in &mut c.evidence {
            if let Evidence::Certificates(list) = &mut e.evidence {
                for cert in list {
                    match cert {
                        Certificate::Contact(rows) => rows.iter_mut().for_each(|r| *r = n - 1 - *r),
                        Certificate::Path(steps) => steps.iter_mut().for_each(|s| s.2 = n - 1 - s.2),
                        _ => {}
                    }
                }
            }
        }
        // each contact also stated from its other side: a, b swapped and the polygon turned over
        for row in &mut c.contacts {
            std::mem::swap(&mut row.a, &mut row.b);
            row.plane = Plane { n: -row.plane.n, d: -row.plane.d };
            row.polygon.reverse();
        }
        let after = check(&c);
        assert_eq!(before.accepted, after.accepted, "{name}: {:?}", failures(&after).first());
        assert_eq!(failed_classes(&before), failed_classes(&after), "{name}");
    }
}

/// 12.3 E1: "every instance of a physical kind has cells unless its kind may be empty"; "a defined kind gets the row of
/// its class". `object` is a class of cut solids (8.6): a block of a defined kind of that class that was cut away entirely
/// (12.7, seeded faults: "cut a block away entirely (E1)") is not excused because the bundle's row of the kind says
/// `physical: false`.
#[test]
fn e1_takes_whether_a_kind_is_physical_from_its_class() {
    let with_shelf = |physical: bool, may_be_empty: bool| {
        let mut v = stack(0).json();
        let kinds = v["kinds"].as_array_mut().unwrap();
        kinds.push(serde_json::json!({
            "class": "object", "expects": [], "may_be_empty": may_be_empty, "name": "bookcase", "physical": physical,
            "roles": [],
        }));
        let kind = kinds.len() - 1;
        v["instances"].as_array_mut().unwrap().push(serde_json::json!({
            "at": null, "bodies": [], "facts": {"facts": [], "rules": "irc"}, "inst": id(40), "kind": kind,
            "parent": null, "path": "shelf", "state": "Evaluated", "storeys": [],
        }));
        check(&serde_json::from_value::<ProofBundle>(v).unwrap())
    };
    // As the class has it: the block has no cells, and that is refused.
    assert!(!with_shelf(true, false).accepted);
    // Nor may the row of an `object` kind say that it may be empty: the checker holds that to the class already.
    assert!(!with_shelf(true, true).accepted);
    // The same block, its kind's row saying it is not physical: with or without the other excuse, it has no cells.
    for may_be_empty in [false, true] {
        let r = with_shelf(false, may_be_empty);
        assert!(!r.accepted, "a block of class `object` has no cells and the model is accepted");
    }
}

/// The lattice box of a cell.
fn bounds(c: &CellRow) -> ([i64; 3], [i64; 3]) {
    let mut lo = [i64::MAX; 3];
    let mut hi = [i64::MIN; 3];
    for v in &c.verts {
        for k in 0..3 {
            lo[k] = lo[k].min(v.0[k]);
            hi[k] = hi[k].max(v.0[k]);
        }
    }
    (lo, hi)
}

/// The axis plane between two cells whose lattice boxes are apart, the first below it: half way across the gap.
fn axis_plane(a: &CellRow, b: &CellRow) -> Option<Plane> {
    plane_between(a, b, 1)
}

/// The same, for boxes at least `gap` steps apart along an axis; with 0, boxes that touch have the plane they share.
fn plane_between(a: &CellRow, b: &CellRow, gap: i64) -> Option<Plane> {
    let ((alo, ahi), (blo, bhi)) = (bounds(a), bounds(b));
    for k in 0..3 {
        let mut n = [0.0; 3];
        if blo[k] >= ahi[k] + gap {
            n[k] = 1.0;
            return Some(Plane { n: V3::new(n[0], n[1], n[2]), d: 0.5 * (from_lattice(ahi[k]) + from_lattice(blo[k])) });
        }
        if alo[k] >= bhi[k] + gap {
            n[k] = -1.0;
            return Some(Plane { n: V3::new(n[0], n[1], n[2]), d: -0.5 * (from_lattice(bhi[k]) + from_lattice(alo[k])) });
        }
    }
    None
}

/// What a prover would add before a model is turned: once its boxes are no longer square to the axes, pairs of cells that
/// the sweep used to tell apart by itself need a plane (12.4). The plane is the axis plane that lies between them now.
fn with_axis_certificates(b: &ProofBundle) -> ProofBundle {
    let mut out = b.clone();
    let mut state = |class: ObligationClass, subjects: Vec<orbit_base::ids::InstId>, rows: Vec<(CellAddr, CellAddr, Plane)>| {
        if !rows.is_empty() {
            out.evidence.push(Obligation { class, subjects, evidence: Evidence::Certificates(vec![Certificate::Planes(rows)]) });
        }
    };
    let removed: Vec<(CellAddr, &CellRow)> = b
        .claims
        .iter()
        .enumerate()
        .flat_map(|(i, c)| c.removed.iter().enumerate().map(move |(k, r)| (CellAddr::Removed(i as u32, k as u32), r)))
        .collect();
    for (i, body) in b.bodies.iter().enumerate() {
        let cells: Vec<(CellAddr, &CellRow)> =
            body.cells.iter().enumerate().map(|(k, c)| (CellAddr::Body(i as u32, k as u32), c)).collect();
        // G2: the cells of the body among themselves.
        let mut rows = Vec::new();
        for (x, (a, ca)) in cells.iter().enumerate() {
            for (c, cb) in cells.iter().skip(x + 1) {
                rows.extend(axis_plane(ca, cb).map(|p| (*a, *c, p)));
            }
        }
        state(ObligationClass::G2, vec![body.id], rows);
        // G5: the pieces of its shell cells that are not both final.
        let others: Vec<(CellAddr, &CellRow)> = body
            .dropped
            .iter()
            .enumerate()
            .map(|(k, c)| (CellAddr::Dropped(i as u32, k as u32), c))
            .chain(removed.iter().copied())
            .collect();
        let mut rows = Vec::new();
        for (x, (a, ca)) in others.iter().enumerate() {
            for (c, cb) in cells.iter().chain(others.iter().skip(x + 1)) {
                rows.extend(axis_plane(ca, cb).map(|p| (*a, *c, p)));
            }
        }
        state(ObligationClass::G5, vec![body.id], rows);
        // C1: against every later body.
        for (j, other) in b.bodies.iter().enumerate().skip(i + 1) {
            let mut rows = Vec::new();
            for (a, ca) in &cells {
                for (k, cb) in other.cells.iter().enumerate() {
                    rows.extend(axis_plane(ca, cb).map(|p| (*a, CellAddr::Body(j as u32, k as u32), p)));
                }
            }
            state(ObligationClass::C1, vec![body.id, other.id], rows);
        }
        // L1: against every zone.
        for (z, zone) in b.clearances.iter().enumerate() {
            let mut rows = Vec::new();
            for (a, ca) in &cells {
                for (k, cb) in zone.cells.iter().enumerate() {
                    rows.extend(axis_plane(ca, cb).map(|p| (*a, CellAddr::Zone(z as u32, k as u32), p)));
                }
            }
            state(ObligationClass::L1, vec![zone.owner], rows);
        }
    }
    out
}

/// The planes added change nothing by themselves.
#[test]
fn stated_axis_planes_change_no_verdict() {
    for name in full_fixtures(".json") {
        let b = load(&name);
        let (before, after) = (check(&b), check(&with_axis_certificates(&b)));
        assert_eq!(before.accepted, after.accepted, "{name}: {:?}", failures(&after).first());
        assert_eq!(failed_classes(&before), failed_classes(&after), "{name}");
    }
}

/// 12.7 Metamorphic: "rotating it by 30 degrees in plan ... changes no verdict". The turned vertices are snapped to the
/// lattice, so nothing in the turned model is exactly collinear or coplanar, which 12.2 says no statement relies on.
#[test]
fn metamorphic_turns_keep_accepted_models_accepted() {
    let mut wrong = Vec::new();
    for name in full_fixtures(".ok.json") {
        let b = with_axis_certificates(&load(&name));
        for (what, iso) in turns() {
            let r = check(&iso.apply(&b));
            if !r.accepted {
                wrong.push(format!("{name} [{what}]: {:?}", failures(&r).first()));
            }
        }
    }
    assert!(wrong.is_empty(), "{} cases rejected:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn metamorphic_turns_keep_refuted_models_refuted() {
    let mut wrong = Vec::new();
    for name in full_fixtures(".bad.json") {
        let b = with_axis_certificates(&load(&name));
        let before = check(&b);
        for (what, iso) in turns() {
            let r = check(&iso.apply(&b));
            if failed_classes(&r) != failed_classes(&before) {
                wrong.push(format!(
                    "{name} [{what}]: {:?} became {:?} {:?}",
                    failed_classes(&before),
                    failed_classes(&r),
                    failures(&r).first()
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{} cases changed:\n{}", wrong.len(), wrong.join("\n"));
}

// ---------------------------------------------------------------------------------------------------------------------
// The stair of `full-stair-well.ok.json`, changed by hand. It runs along +x from a floor at 0 to a deck at 2.7 m:
// 14 treads, 15 risers of 180 mm, going 270 mm, first nosing at x = -0.025, arrival edge at x = 3.78, treads from
// y = -0.46 to 0.46 between two stringers; `irc`, so headroom 6 ft 8 in = 2.032 m and landing depth 36 in = 0.9144 m.
// Its zones: 0 the flight (y within 0.44 of the centre line), 1 the approach at the foot (x from -1.025 to -0.025,
// z from 0 to 2.032), 2 the approach at the arrival (x from 3.78 to 4.78, z from 2.7 to 4.732).
// ---------------------------------------------------------------------------------------------------------------------

const STAIR: &str = "full-stair-well.ok.json";

fn v3_of(v: &serde_json::Value) -> [f64; 3] {
    [v["x"].as_f64().unwrap(), v["y"].as_f64().unwrap(), v["z"].as_f64().unwrap()]
}

/// Slides the face of a cell that lies on the plane with this normal by a vector parallel to its neighbours: its
/// vertices move, and its plane with them.
fn slide_face(cell: &mut serde_json::Value, normal: [f64; 3], by: [f64; 3]) {
    let planes = cell["planes"].as_array().unwrap();
    let index = planes
        .iter()
        .position(|p| {
            let n = v3_of(&p["n"]);
            (0..3).all(|k| (n[k] - normal[k]).abs() < 1.0e-3)
        })
        .unwrap_or_else(|| panic!("no plane {normal:?} in {:?}", planes.iter().map(|p| v3_of(&p["n"])).collect::<Vec<_>>()));
    let n = v3_of(&planes[index]["n"]);
    let ring: Vec<usize> = cell["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f[0].as_u64() == Some(index as u64))
        .expect("a face on the plane")[1]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_u64().unwrap() as usize)
        .collect();
    for i in ring {
        for k in 0..3 {
            let old = cell["verts"][i][k].as_i64().unwrap();
            cell["verts"][i][k] = serde_json::json!(old + (by[k] / RES).round() as i64);
        }
    }
    let d = cell["planes"][index]["d"].as_f64().unwrap();
    cell["planes"][index]["d"] = serde_json::json!(d + n[0] * by[0] + n[1] * by[1] + n[2] * by[2]);
}

/// The classes that are not proven, each once.
fn failing(r: &Report) -> Vec<ObligationClass> {
    let mut out: Vec<ObligationClass> = failed_classes(r).into_iter().map(|(c, _)| c).collect();
    out.dedup();
    out
}

/// 12.3, zone validity. Each zone of the stair is changed in one way that the text rules out; the stair must then fail
/// L1, and nothing else changes.
#[test]
fn l1_validates_every_zone_of_a_stair() {
    // the slope of the pitch plane is 180 / 270: its normal is (-2, 0, 3) / sqrt(13)
    let s = 13f64.sqrt();
    let (up, down) = ([-2.0 / s, 0.0, 3.0 / s], [2.0 / s, 0.0, -3.0 / s]);
    type Change = (&'static str, usize, Vec<([f64; 3], [f64; 3])>);
    let cases: Vec<Change> = vec![
        ("the flight zone is 20 mm short of the headroom", 0, vec![(up, [0., 0., -0.020])]),
        ("the flight zone hangs 1 mm over the nosing lines", 0, vec![(up, [0., 0., 0.001]), (down, [0., 0., 0.001])]),
        ("the flight zone hangs 20 mm over the nosing lines", 0, vec![(up, [0., 0., 0.02]), (down, [0., 0., 0.02])]),
        ("the flight zone leaves 150 mm of the treads' width out", 0, vec![([0., 1., 0.], [0., -0.15, 0.])]),
        ("the flight zone stops 300 mm before the arrival edge", 0, vec![([1., 0., 0.], [-0.3, 0., -0.2])]),
        ("the approach at the foot is 0.8 m long, less than 36 in", 1, vec![([-1., 0., 0.], [0.2, 0., 0.])]),
        // 7.5: "The landing depth is the stair's width, at least the profile's minimum": 1.0 m here, over 36 in
        ("the approach at the foot is 0.95 m long, less than the stair's width", 1, vec![([-1., 0., 0.], [0.05, 0., 0.])]),
        ("the approach at the foot starts 10 mm above the floor", 1, vec![([0., 0., -1.], [0., 0., 0.010])]),
        ("the approach at the foot is 10 mm short of the headroom", 1, vec![([0., 0., 1.], [0., 0., -0.010])]),
        ("the approach at the foot is 100 mm narrower than the flight zone", 1, vec![([0., 1., 0.], [0., -0.1, 0.])]),
        (
            "the approach at the arrival stands 50 mm off the flight zone",
            2,
            vec![([-1., 0., 0.], [0.05, 0., 0.]), ([1., 0., 0.], [0.05, 0., 0.])],
        ),
        (
            "the approach at the arrival floats 10 mm over the deck",
            2,
            vec![([0., 0., -1.], [0., 0., 0.010]), ([0., 0., 1.], [0., 0., 0.010])],
        ),
    ];
    let mut wrong = Vec::new();
    for (what, zone, moves) in cases {
        let r = edit(STAIR, |v| {
            for (normal, by) in &moves {
                slide_face(&mut v["clearances"][zone]["cells"][0], *normal, *by);
            }
        });
        // The well's bound is built from the zones (12.3, role `Well`), so a zone that shrinks may take G5 with it.
        let classes = failing(&r);
        let only = classes.iter().all(|c| matches!(c, ObligationClass::L1 | ObligationClass::G5));
        if !classes.contains(&ObligationClass::L1) || !only {
            wrong.push(format!("{what}: {classes:?} {:?}", failures(&r).first()));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// 12.3, R1: `HandrailHeight` is "the vertical distance from the plane through the first and last nosing lines to each
/// vertex of its top face"; 7.2: "to the top of each `rail` cell". The fixture's rails are cut plumb at both ends. Here
/// they are cut square to their own axis at the upper end, as a bar laid along the pitch is: the top face is where it
/// was, 900 mm over the pitch plane (34 in to 38 in is 863.6 to 965.2), and the stair is as lawful as before.
#[test]
fn r1_measures_a_handrail_on_its_top_face_whatever_the_cut_of_its_ends() {
    let r = edit(STAIR, |v| {
        // the rail runs up the slope of 180 in 270: its axis is (3, 0, 2) / sqrt(13)
        let s = 13f64.sqrt();
        let axis = [3.0 / s, 0.0, 2.0 / s];
        let rails = v["stairs"][0]["flights"][0]["rails"].as_array().unwrap().clone();
        for body in v["bodies"].as_array_mut().unwrap() {
            if body["cells"][0]["role"] != "rail" || !rails.contains(&body["id"]) {
                continue;
            }
            // the two lower corners of the upper end, 40 mm under the top: carried along the axis to the foot of the
            // perpendicular from the corner above, which is 40 mm * sin * cos = 18.46 mm further on
            let along = 0.040 * axis[2];
            let step = [(along * axis[0] / RES).round() as i64, 0, (along * axis[2] / RES).round() as i64];
            let top = (3.78 / RES).round() as i64;
            let low = |p: &serde_json::Value| {
                p[0].as_i64() == Some(top) && p[2].as_i64().unwrap() < (3.6 / RES) as i64
            };
            let mut corner = [0.0; 3];
            for list in ["shell", "cells"] {
                let cell = &mut body[list][0];
                for p in cell["verts"].as_array_mut().unwrap() {
                    if low(p) {
                        *p = serde_json::json!([p[0].as_i64().unwrap() + step[0], p[1], p[2].as_i64().unwrap() + step[2]]);
                    } else if p[0].as_i64() == Some(top) {
                        corner = [3.78, p[1].as_i64().unwrap() as f64 * RES, p[2].as_i64().unwrap() as f64 * RES];
                    }
                }
                for p in cell["planes"].as_array_mut().unwrap() {
                    if (p["n"]["x"].as_f64().unwrap() - 1.0).abs() < 1.0e-9 {
                        *p = plane_json(axis, axis[0] * corner[0] + axis[2] * corner[2]);
                    }
                }
            }
            for p in body["skin_verts"].as_array_mut().unwrap() {
                if low(p) {
                    *p = serde_json::json!([p[0].as_i64().unwrap() + step[0], p[1], p[2].as_i64().unwrap() + step[2]]);
                }
            }
            for piece in body["skin"].as_array_mut().unwrap() {
                if (piece["normal"]["x"].as_f64().unwrap() - 1.0).abs() < 1.0e-9 {
                    piece["normal"] = serde_json::json!({"x": axis[0], "y": axis[1], "z": axis[2]});
                }
            }
        }
        // the rails' boxes are 18 mm longer: state the axis planes the sweep may now ask for
        let b: ProofBundle = serde_json::from_value(v.clone()).unwrap();
        *v = serde_json::to_value(with_axis_certificates(&b)).unwrap();
    });
    assert!(r.accepted, "{:?}", failures(&r));
}

/// 12.3, zone validity, a door swing: wedge cells that "share the axis, lie wholly on the swing side of that face plane,
/// turn from it through the angle the row states (at least 90 degrees) with no gap, are as high as the leaf, and each
/// have their outer face at least `hypot(w, t)` from the axis".
///
/// `full-swing-angle.ok.json` has a door that opens 90 degrees in three wedges of 30. Here it folds back flat against
/// the wall: the same three wedges once more, mirrored in the plane through the hinge axis square to the wall, which
/// carries 0..90 degrees to 180..90. Nothing stands where they are.
fn door_that_opens(wedges: usize, angle: f64) -> Report {
    door_hinged(wedges, angle, 0.0)
}

/// The same door, its hinge axis stated `off` metres further out from the wall's face than the fixture states it.
fn door_hinged(wedges: usize, angle: f64, off: f64) -> Report {
    edit("full-swing-angle.ok.json", |v| {
        let y = v["clearances"][0]["kind"]["Swing"]["hinge"]["y"].as_f64().unwrap();
        v["clearances"][0]["kind"]["Swing"]["hinge"]["y"] = serde_json::json!(y + off);
        // the hinge edge of the leaf, a lattice line
        let hinge = v["clearances"][0]["cells"][0]["verts"][0][0].as_i64().unwrap();
        let cells = v["clearances"][0]["cells"].as_array().unwrap().clone();
        assert_eq!(cells.len(), 3);
        // from the one nearest the 90 degree line outward, so the list runs on in order of angle
        for cell in cells.iter().rev().take(wedges - 3) {
            let mut c = cell.clone();
            for p in c["verts"].as_array_mut().unwrap() {
                p[0] = serde_json::json!(2 * hinge - p[0].as_i64().unwrap());
            }
            for p in c["planes"].as_array_mut().unwrap() {
                let nx = p["n"]["x"].as_f64().unwrap();
                p["d"] = serde_json::json!(p["d"].as_f64().unwrap() - 2.0 * nx * (hinge as f64 * RES));
                p["n"]["x"] = serde_json::json!(-nx);
            }
            for f in c["faces"].as_array_mut().unwrap() {
                f[1].as_array_mut().unwrap().reverse();
            }
            v["clearances"][0]["cells"].as_array_mut().unwrap().push(c);
        }
        v["clearances"][0]["kind"]["Swing"]["angle"] = serde_json::json!(angle);
        // every solid cell is at or beyond an axis plane from the new wedges: the wall, frame and leaf behind the
        // face they swing from, the ground under them
        let b: ProofBundle = serde_json::from_value(v.clone()).unwrap();
        let mut rows = Vec::new();
        for (i, body) in b.bodies.iter().enumerate() {
            for (k, solid) in body.cells.iter().enumerate() {
                for (z, wedge) in b.clearances[0].cells.iter().enumerate().skip(3) {
                    let plane = plane_between(solid, wedge, 0).expect("an axis plane between a solid and a new wedge");
                    rows.push(serde_json::json!([{"Body": [i, k]}, {"Zone": [0, z]}, serde_json::to_value(plane).unwrap()]));
                }
            }
        }
        let owner = v["clearances"][0]["owner"].clone();
        v["evidence"].as_array_mut().unwrap().push(serde_json::json!({
            "class": "L1", "subjects": [owner], "evidence": {"Certificates": [{"Planes": rows}]},
        }));
    })
}

#[test]
fn l1_takes_a_door_that_opens_150_degrees() {
    let r = door_that_opens(5, 150f64.to_radians());
    assert!(r.accepted, "{:?}", failures(&r));
}

/// The door folded back flat on the wall. The row's hinge is a statement in metres beside lattice cells, so it is
/// tried as the fixture states it (0.2, which is 0.19 um off the lattice line the leaf's edge and the wedges' corners
/// are on) and a micrometre to either side; `TOL` is 61 um, and the verdict may not turn on which it is.
#[test]
fn l1_takes_a_door_that_folds_back_180_degrees() {
    let mut wrong = Vec::new();
    for off in [-1.0e-6, 0.0, 1.0e-6] {
        let r = door_hinged(6, std::f64::consts::PI, off);
        if !r.accepted {
            wrong.push(format!("hinge stated {off:e} m out: {:?}", failures(&r)));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The wedges of the 180 degree door, stated for 180 but with the last one left out, cover 150: refused.
#[test]
fn l1_refuses_a_swing_that_stops_short_of_its_angle() {
    let r = door_that_opens(5, std::f64::consts::PI);
    assert_eq!(failing(&r), [ObligationClass::L1], "{:?}", failures(&r));
}

/// 7.2: the limits are the profile's. The stair of the fixture has risers of 180 mm, goings of 270 mm and is 1.0 m
/// wide: lawful under `irc` (7 3/4 in = 196.85 mm, 10 in = 254 mm, 36 in = 914.4 mm) and not under `ibc`
/// (7 in = 177.8 mm, 11 in = 279.4 mm, 44 in = 1117.6 mm). Under `none` it owes no rule at all, and its headroom still
/// stands at the `irc` height, which the zones have.
#[test]
fn r1_holds_a_stair_to_the_profile_it_states() {
    let under = |profile: &str| {
        edit(STAIR, |v| {
            for inst in v["instances"].as_array_mut().unwrap() {
                inst["facts"]["rules"] = serde_json::json!(profile);
            }
        })
    };
    let ibc = under("ibc");
    assert!(failing(&ibc).contains(&ObligationClass::R1), "{:?}", failures(&ibc));
    let said: String = failures(&ibc).join("\n");
    // one verdict per block: it names a limit that is broken, not necessarily each of them
    let named = ["stair.riser.max", "stair.going.min", "stair.width.min"].iter().any(|rule| said.contains(rule));
    assert!(named, "none of the three limits is named in\n{said}");
    let none = under("none");
    assert!(!failing(&none).contains(&ObligationClass::R1), "{:?}", failures(&none));
    assert!(!failing(&none).contains(&ObligationClass::L1), "{:?}", failures(&none));
}
