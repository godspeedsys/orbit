//! Adversarial tests of the engine track (sections 3 and 4 of the design, 9.3): inputs the engineer's own tests do not
//! try, with expected values worked out by hand from the specification.

mod engine_common;
use engine_common::house::house;
use engine_common::show::show;
use engine_common::toys::cat;
use engine_common::*;

use orbit_core::diag::{codes, Diag, Severity};
use orbit_core::doc::Op;
use orbit_core::eval::{InstState, Model};
use orbit_core::ids::InstId;
use orbit_core::value::Value;

fn read(text: &str) -> (Site, std::sync::Arc<Model>) {
    let mut s = Site::with(house(), text);
    let m = s.model();
    (s, m)
}

/// The top of `of`, as another block reads it, and all that was said.
fn top(text: &str, of: &str) -> (f64, Vec<Diag>) {
    let text = format!("{text}probe q at (90m, 90m) {{ elev: {of}.top }}\n");
    let (s, m) = read(&text);
    let row = m.presentations.get(&inst(&m, "q")).unwrap_or_else(|| panic!("{text}\n{}", s.told(&m)));
    match row.row.iter().find(|(n, _)| &**n == "elev") {
        Some((_, Value::Elev(z))) => (*z, m.diags.clone()),
        other => panic!("{text}\n{other:?}\n{}", s.told(&m)),
    }
}

fn errors(m: &Model) -> Vec<&'static str> {
    m.diags.iter().filter(|d| d.severity == Severity::Error).map(|d| d.code).collect()
}

/// What a field of a `probe` comes to, or the code and the message of the mistakes.
fn field(place: &str, name: &str, e: &str) -> Result<String, String> {
    let set = if name == "data" { format!("data: {{ v: {e} }}") } else { format!("{name}: {e}") };
    let text = format!("{place}probe p {{ {set} }}\n");
    let mut s = Site::with(cat(), &text);
    let m = s.model();
    let mistakes: Vec<String> = m.diags.iter().map(|d| format!("{} {}", d.code, d.message)).collect();
    if !mistakes.is_empty() {
        return Err(mistakes.join("; "));
    }
    let name_of = |i: InstId| m.insts.get(&i).map_or("?".into(), |i| i.path.clone());
    let row = &m.presentations[&inst(&m, "p")].row;
    match row.iter().find(|(k, _)| &**k == name) {
        Some((_, Value::Record(r))) => Ok(show(&r["v"], &name_of)),
        Some((_, v)) => Ok(show(v, &name_of)),
        None => Ok("not set".into()),
    }
}

// ---- 4.5 rule 2: "A cover that lies over only part of a segment sets no height" ----

/// An L-shaped tray 2 m up (underside 1.75 m). The wall's centre line runs along the line of the notch: half of it is under
/// the tray, half is in the open. No storey level is above, so the top is the default: base + 2.7 m.
const ELL: &str = "level ground at 0\nlevel tray at 2m { storey: false }\n\
    floor f on tray { outline: poly((0m, 0m), (4m, 0m), (4m, 2m), (2m, 2m), (2m, 4m), (0m, 4m)) }\n";

#[test]
fn half_under_an_ell_along_the_line_of_its_notch_upright() {
    // x = 2: under the tray for y in 0..2 only.
    let text = format!("{ELL}wall w on ground from (2m, -2m) to (2m, 2m) {{ justify: center }}\n");
    let (z, said) = top(&text, "w");
    assert!(said.iter().all(|d| d.code != codes::N_AUTO_UNDER), "a partial cover set the height: {said:?}");
    assert!((z - 2.7).abs() < 1e-9, "w.top is {z}, not 2.7");
}

#[test]
fn half_under_an_ell_along_the_line_of_its_notch_level() {
    // y = 2: under the tray for x in 0..2 only.
    let text = format!("{ELL}wall w on ground from (-2m, 2m) to (2m, 2m) {{ justify: center }}\n");
    let (z, said) = top(&text, "w");
    assert!(said.iter().all(|d| d.code != codes::N_AUTO_UNDER), "a partial cover set the height: {said:?}");
    assert!((z - 2.7).abs() < 1e-9, "w.top is {z}, not 2.7");
}

/// The same with a notch cut from the middle of a side (a U): whatever way the region is cut into convex pieces, one of
/// these three lines is a seam.
#[test]
fn half_under_a_u_along_the_lines_of_its_notch() {
    let u = "level ground at 0\nlevel tray at 2m { storey: false }\n\
        floor f on tray { outline: poly((0m, 0m), (6m, 0m), (6m, 4m), (4m, 4m), (4m, 2m), (2m, 2m), (2m, 4m), (0m, 4m)) }\n";
    for (from, to) in [("(2m, -2m)", "(2m, 2m)"), ("(4m, -2m)", "(4m, 2m)"), ("(-6m, 2m)", "(6m, 2m)")] {
        let text = format!("{u}wall w on ground from {from} to {to} {{ justify: center }}\n");
        let (z, said) = top(&text, "w");
        assert!((z - 2.7).abs() < 1e-9, "from {from} to {to}: w.top is {z}, not 2.7; {said:?}");
    }
}

/// A wall wholly under the tray, along the same line, does take its underside.
#[test]
fn wholly_under_an_ell_along_a_seam() {
    let text = format!("{ELL}wall w on ground from (2m, 0.5m) to (2m, 1.5m) {{ justify: center }}\n");
    let (z, _) = top(&text, "w");
    assert!((z - 1.75).abs() < 1e-9, "{z}");
    let text = format!("{ELL}wall w on ground from (0.5m, 2m) to (1.5m, 2m) {{ justify: center }}\n");
    let (z, _) = top(&text, "w");
    assert!((z - 1.75).abs() < 1e-9, "{z}");
}

/// An oblique wall that crosses the whole ell is under it from end to end.
#[test]
fn an_oblique_wall_across_the_pieces_of_a_cover() {
    let text = format!("{ELL}wall w on ground from (0.5m, 3.5m) to (1.9m, 0.5m) {{ justify: center }}\n");
    let (z, _) = top(&text, "w");
    assert!((z - 1.75).abs() < 1e-9, "{z}");
    // And one that leaves it through the notch is not: (3.5, 0.5) to (0.5, 3.5) passes (2, 2), the inner corner, and is
    // inside all the way; shifted by 20 cm toward the notch it crosses the open.
    let text = format!("{ELL}wall w on ground from (3.9m, 0.7m) to (0.7m, 3.9m) {{ justify: center }}\n");
    let (z, said) = top(&text, "w");
    assert!((z - 2.7).abs() < 1e-9, "{z} {said:?}");
}

// ---- 4.2: "A group or a defined instance does not take them in this version: E-TILT-MEMBER" ----

#[test]
fn a_group_does_not_tilt() {
    for lean in ["tilt", "roll"] {
        let text = format!("group g {{\n  {lean}: 10deg\n  box a {{ size: (1m, 1m, 1m) }}\n}}\n");
        let mut s = Site::new(&text);
        let m = s.model();
        let found: Vec<_> = m.diags.iter().map(|d| d.code).collect();
        assert_eq!(found, [codes::E_TILT_MEMBER], "{}", s.told(&m));
    }
}

// ---- 9.3: numbers at their edges ----

#[test]
fn numbers_at_their_edges() {
    let mut wrong = String::new();
    let rows: &[(&str, Result<&str, &str>)] = &[
        ("floor(-0.5)", Ok("int -1")),
        ("ceil(-0.5)", Ok("int 0")),
        // The tie rule of 2.2: e = 1e-9 * max(1, |x|).
        ("floor(2.9999999999)", Ok("int 3")),
        ("floor(2.99999999)", Ok("int 2")),
        ("ceil(3.0000000001)", Ok("int 3")),
        ("ceil(3.00000001)", Ok("int 4")),
        ("round(2.5)", Ok("int 3")),
        ("round(-2.5)", Ok("int -2")),
        ("round(2.4999999999)", Ok("int 3")),
        ("1 / 0", Err("E-RANGE")),
        ("1m / 0m", Err("E-RANGE")),
        ("mod(7, 0)", Err("E-RANGE")),
        ("mod(-1, 3)", Ok("int 2")),
        ("sqrt(-1)", Err("E-RANGE")),
        ("clamp(5, 3, 1)", Err("E-RANGE")),
        ("9223372036854775807 + 1", Err("E-RANGE")),
        ("-9223372036854775807 - 2", Err("E-RANGE")),
        ("3037000500 * 3037000500", Err("E-RANGE")),
        ("len([i for i in 5..2])", Ok("int 0")),
        ("len([i for i in 0..9223372036854775807])", Err("E-INSTANCE-LIMIT")),
        ("len([i for i in -9223372036854775807..9223372036854775807])", Err("E-INSTANCE-LIMIT")),
        ("sum([])", Ok("int 0")),
        ("atan2(0, 0)", Ok("0 deg")),
        ("round(100000000000000000000.0)", Err("E-RANGE")),
        ("floor(1m, 0m)", Err("E-RANGE")),
        ("round(7m, -1m)", Err("E-RANGE")),
        ("len([[i * j for j in 0..3000] for i in 0..3000])", Err("E-INSTANCE-LIMIT")),
    ];
    for (e, want) in rows {
        let got = field("", "data", e);
        let ok = match (want, &got) {
            (Ok(w), Ok(g)) => w == g,
            (Err(code), Err(g)) => g.starts_with(&format!("{code} ")) && !g.contains("; "),
            _ => false,
        };
        if !ok {
            wrong += &format!("{e}\n    gives {got:?}\n    not   {want:?}\n");
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

#[test]
fn paths_at_their_edges() {
    let mut wrong = String::new();
    let rows: &[(&str, &str, Result<&str, &str>)] = &[
        ("data", "regular(2, 1m)", Err("E-RANGE")),
        ("data", "circle(1m, facets: 2)", Err("E-RANGE")),
        ("data", "circle(0m)", Err("E-PATH")),
        ("data", "rect(0m, 1m)", Err("E-PATH")),
        ("data", "rect(-1m, 1m)", Err("E-PATH")),
        ("data", "arc((0m, 0m), 1m, from: 30deg, to: 30deg)", Err("E-RANGE")),
        ("data", "rect(1m, 1m).inset(1m)", Err("E-PATH")),
        ("data", "polyline((0m, 0m), (0m, 0m)).length", Ok("0 m")),
        ("data", "poly((0m, 0m), (1m, 0m), (2m, 0m)).area", Ok("0 m2")),
        ("data", "rect(4m, 3m).with_holes([rect(1m, 1m, at: (1m, 1m))]).area", Ok("11 m2")),
        ("data", "ell(4m, 3m, 4m, 1m)", Err("E-RANGE")),
        ("data", "polyline((0m, 0m), (4m, 0m)).edge(e0, from: 3m, to: 1m)", Err("E-RANGE")),
        ("data", "dist(point_on(polyline((0m, 0m), (3m, 0m), (3m, 4m)), 5m), world(0m, 0m))", Ok("3.605551275 m")),
    ];
    for (name, e, want) in rows {
        let got = field("", name, e);
        let ok = match (want, &got) {
            (Ok(w), Ok(g)) => w == g,
            (Err(code), Err(g)) => g.starts_with(&format!("{code} ")),
            _ => false,
        };
        if !ok {
            wrong += &format!("{e}\n    gives {got:?}\n    not   {want:?}\n");
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

// ---- Degenerate geometry must be an error and never a panic ----

#[test]
fn degenerate_blocks_are_refused_and_do_not_panic() {
    let mut wrong = String::new();
    for text in [
        "level ground at 0\nextrude e on ground { profile: poly((0m, 0m), (1m, 0m), (2m, 0m)), height: 1m }\n",
        "level ground at 0\nextrude e on ground { profile: poly((0m, 0m), (4m, 4m), (4m, 0m), (0m, 4m)), height: 1m }\n",
        "level ground at 0\nextrude e on ground { profile: poly((0m, 0m), (4m, 4m), (4m, 0m), (0m, 4m)) }\n",
        "level ground at 0\nextrude e on ground { profile: polyline((0m, 0m), (4m, 4m), (4m, 0m)), height: 1m }\n",
        "level ground at 0\nextrude e on ground { profile: rect(1m, 1m).with_holes([rect(3m, 3m, at: (-1m, -1m))]), height: 1m }\n",
        "level ground at 0\nextrude e on ground { profile: rect(1m, 1m), height: 1m, plan: encloses }\nbox b on e { size: (1m, 1m, 1m) }\n",
        "solid s { shape: box(1m, 1m, 1m) - box(2m, 2m, 2m, at: (-50cm, -50cm, -50cm)) }\n",
        "solid s { shape: box(1m, 1m, 1m) & box(1m, 1m, 1m, at: (5m, 5m, 5m)) }\n",
        "solid s { shape: cylinder(1m, 1m, facets: 3) - cylinder(1m, 1m, facets: 3) }\nbox b on s { size: (1m, 1m, 1m) }\n",
        "solid s { shape: union([]) }\n",
        "solid s { shape: inter([]) }\n",
        "solid s { shape: cut(box(1m, 1m, 1m), plane((0m, 0m, 2m), up)) }\n",
        "solid s { shape: prism(rect(1m, 1m), 0m) }\n",
        "solid s { shape: prism(rect(1m, 1m), -1m) }\n",
        "solid s { shape: box(1m, 1m, 1m, tilt: 45deg, roll: 45deg, rotated: 45deg) }\nbox b on s { size: (10cm, 10cm, 10cm) }\n",
        "box a { size: (1m, 1m, 1m), tilt: 90deg, roll: 90deg }\nbox b on a { size: (10cm, 10cm, 10cm) }\n",
        "box a at (8000m, 0m) { size: (500m, 1m, 1m) }\n",
        "box a { size: (8192m, 8192m, 8192m) }\n",
        "level sky at 9000m\nbox a on sky { size: (1m, 1m, 1m) }\n",
        "level sky at 8000m\nbox a on sky { size: (1m, 1m, 500m) }\n",
        "group g at (5000m, 0m) {\n  box a at (5000m, 0m) { size: (1m, 1m, 1m) }\n}\n",
        "box a at (1m, 1m) facing (1m, 1m) { size: (1m, 1m, 1m) }\n",
        "box a { size: (1mm, 1mm, 1mm) }\n",
        "box a { size: (1mm, 1mm, 1mm), tilt: 30deg, roll: 30deg }\n",
        "level ground at 0\nwall w on ground from (1m, 1m) to (1m, 1m)\n",
        "level ground at 0\nwall w on ground along polyline((0m, 0m), (4m, 0m), (4m, 1um), (0m, 1um))\n",
        "level ground at 0\ncolumn c on ground at (1e30m, 0m)\n",
        "level ground at 1e30m\ncolumn c on ground at (0m, 0m)\n",
        "level ground at 0\nextrude e on ground { profile: poly((0m, 0m), (1m, 0m), (1m, 0m)), height: 1m }\n",
        "level ground at 0\nextrude e on ground { profile: rect(1m, 1m), axis: across }\n",
        "level ground at 0\nextrude e on ground { profile: rect(1m, 1m), axis: across, length: 1m, tilt: 90deg, roll: 90deg }\n",
    ] {
        let mut s = Site::with(house(), text);
        let m = s.model();
        let panics: Vec<_> = m.diags.iter().filter(|d| d.code == codes::E_INTERNAL).collect();
        if !panics.is_empty() {
            wrong += &format!("{text}{}\n", s.told(&m));
        }
        println!("{text}{}", s.told(&m));
        s.check_scratch();
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

// ---- 4.2: placement worked out by hand ----

/// A group turned by 30 degrees and mirrored in x, with a turned box in it. `mirror: x` reflects across the plane x = 0 of
/// the group's frame; the group's frame is then turned and moved.
#[test]
fn an_oblique_mirrored_group() {
    let text = "group g at (10m, 5m) rotated 30deg {\n  mirror: x\n  box a at (1m, 2m) { size: (2m, 1m, 1m) }\n}\n";
    let (_, m) = Site::good(text);
    // In the group: the box covers x 1..3, y 2..3; mirrored: x −3..−1, y 2..3. Then turned by 30° about the origin and
    // moved by (10, 5).
    let (s, c) = (0.5f64, 3f64.sqrt() / 2.0);
    let corners = [(-3.0, 2.0), (-1.0, 2.0), (-1.0, 3.0), (-3.0, 3.0)].map(|(x, y): (f64, f64)| (10.0 + x * c - y * s, 5.0 + x * s + y * c));
    let lo = (corners.iter().map(|p| p.0).fold(f64::INFINITY, f64::min), corners.iter().map(|p| p.1).fold(f64::INFINITY, f64::min));
    let hi = (corners.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max), corners.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max));
    assert_bounds(&m, "g.a", (lo.0, lo.1, 0.0), (hi.0, hi.1, 1.0));
    let v: f64 = body(&m, "g.a").cells.iter().map(|c| c.volume()).sum();
    assert!((v - 2.0).abs() < 1e-4, "{v}");
}

/// Two mirrors, one in the other, are a turn by half a circle: no reflection is left.
#[test]
fn a_mirror_in_a_mirror() {
    let text = "group g {\n  mirror: x\n  group h {\n    mirror: y\n    box a at (1m, 2m) { size: (2m, 1m, 1m) }\n  }\n}\n";
    let (_, m) = Site::good(text);
    // In h: 1..3 by 2..3; mirrored in y: 1..3 by −3..−2; mirrored in x: −3..−1 by −3..−2.
    assert_bounds(&m, "g.h.a", (-3.0, -3.0, 0.0), (-1.0, -2.0, 1.0));
    assert_eq!(info(&m, "g.h.a").state, InstState::Evaluated);
}

// ---- 3.4, 3.5: the engine after hard edits is the engine from scratch ----

#[test]
fn a_level_that_is_deleted_and_restored_under_a_house() {
    let text = "level ground at 0\nlevel first at ground + 3m\nwall lower on ground along rect(10m, 8m)\n\
        wall upper on first along rect(10m, 8m)\nfloor deck on ground\nfloor loft on first\nroof r on [upper]\n\
        column c on ground at (6m, 4m)\n";
    let mut s = Site::with(house(), text);
    let whole = s.check_scratch();
    let first = s.named("first").id;
    s.edit(vec![Op::Delete { id: first }]);
    s.check_scratch();
    s.edit(vec![Op::Restore { id: first }]);
    let m = s.check_scratch();
    assert_eq!(m.hash(), whole.hash());
    // A ring of levels, made and broken.
    s.set("ground", "at", Some("{first} - 3m"));
    let m = s.check_scratch();
    assert!(errors(&m).contains(&codes::E_CYCLE), "{}", s.told(&m));
    s.set("first", "at", Some("3m"));
    let m = s.check_scratch();
    assert!(errors(&m).is_empty(), "{}", s.told(&m));
    s.set("ground", "at", Some("0"));
    s.set("first", "at", Some("{ground} + 3m"));
    let m = s.check_scratch();
    assert_eq!(m.hash(), whole.hash());
}

/// A cycle whose members change while it stays a cycle, and that is entered from a new place each time.
#[test]
fn a_cycle_that_moves() {
    let mut s = Site::with(cat(), "gauge a { like: b }\ngauge b { like: a }\ngauge c { width: 2m }\ngauge d { like: c }\n");
    s.check_scratch();
    for (block, to) in [("b", "{c}"), ("c", "{a}"), ("a", "{d}"), ("d", "{b}"), ("c", "{d}"), ("b", "{a}"), ("a", "{a}")] {
        s.set(block, "like", Some(to));
        s.check_scratch();
    }
    s.set("a", "like", None);
    s.set("d", "like", None);
    let m = s.check_scratch();
    assert!(m.diags.is_empty(), "{}", s.told(&m));
}

/// Many edits in no order, each checked against a fresh evaluation.
#[test]
fn a_storm_of_edits() {
    let text = "level ground at 0\nlevel first at ground + 3m\nlet n = 3\nlet w = 2m\n\
        box s on ground { size: (8m, 8m, 1m) }\n\
        group g at (20m, 0m) rotated 30deg {\n  mirror: none\n  box a on ground at (1m, 1m) { size: (w, 1m, 1m) }\n\
        box b on a { size: (50cm, 50cm, 50cm) }\n}\n\
        for i in 0..n {\n  box post on s at (i * 2m, 1m) { size: (20cm, 20cm, 1m + i * 10cm) }\n}\n\
        if n > 2 {\n  box big at (40m, 0m) { size: (1m, 1m, 1m) }\n} else {\n  box small at (40m, 0m) { size: (50cm, 50cm, 50cm) }\n}\n\
        gauge x at (60m, 0m) { width: w }\ngauge y at (60m, 5m) { like: x }\n\
        cutter k at (0m, 30m) { into: s, from: 1m, to: 2m }\ncensus all at (0m, 50m)\n";
    let mut s = Site::with(cat(), text);
    s.check_scratch();
    let edits: &[(&str, &str, Option<&str>)] = &[
        ("n", "value", Some("0")),
        ("n", "value", Some("5")),
        ("w", "value", Some("{n} * 1m")),
        ("n", "value", Some("2")),
        ("g", "mirror", Some("x")),
        ("s", "size", Some("(8m, 8m, {w})")),
        ("x", "like", Some("{y}")),
        ("n", "value", Some("{w} / 1m")),
        ("w", "value", Some("2m")),
        ("x", "like", None),
        ("k", "into", Some("{a}")),
        ("a", "size", Some("(0m, 1m, 1m)")),
        ("a", "size", Some("(3m, 1m, 1m)")),
        ("g", "rotated", Some("{n} * 45deg")),
        ("first", "at", Some("{b}.top + 1m")),
        ("a", "on", Some("{first}")),
        ("a", "on", Some("{ground}")),
        ("k", "into", Some("{s}")),
        ("n", "value", Some("200")),
        ("n", "value", Some("1")),
        ("s", "on", Some("{b}")),
        ("b", "on", Some("{s}")),
        ("s", "on", Some("{ground}")),
        ("b", "on", Some("{a}")),
    ];
    for (block, key, value) in edits {
        println!("{block}.{key} = {value:?}");
        s.set(block, key, *value);
        s.check_scratch();
    }
    // Delete and restore in an order that leaves references dangling for a while.
    let ids: Vec<_> = ["a", "s", "ground", "n", "g"].iter().map(|n| s.named(n).id).collect();
    for id in &ids {
        s.edit(vec![Op::Delete { id: *id }]);
        s.check_scratch();
    }
    for id in ids.iter().rev() {
        s.edit(vec![Op::Restore { id: *id }]);
        s.check_scratch();
    }
    let m = s.check_scratch();
    assert!(errors(&m).is_empty(), "{}", s.told(&m));
}

// ---- 4.1: storeys at the edges ----

#[test]
fn storeys_at_the_edges() {
    // Two storey levels at one elevation, and a block exactly between tolerances.
    let text = "level a at 0\nlevel b at 0\nlevel c at 3m\n\
        box x on a { size: (1m, 1m, 1m) }\nbox y at (3m, 0m) { size: (1m, 1m, 1m), base: 3m }\n\
        box z at (6m, 0m) { size: (1m, 1m, 1m), base: 2.5m }\n";
    let mut s = Site::new(text);
    let m = s.model();
    assert!(m.diags.iter().all(|d| d.severity != Severity::Error), "{}", s.told(&m));
    let of = |p: &str| {
        let names: Vec<_> = info(&m, p).storeys.iter().map(|s| m.insts[s].path.as_str()).collect();
        names.join(" ")
    };
    // "A block belongs to every storey whose range its vertical extent overlaps by more than MIN_FEATURE": y from 3 to 4 is
    // in c alone; z from 2.5 to 3.5 is in the storey below c and in c.
    assert_eq!(of("y"), "c");
    assert!(of("z").ends_with("c") && of("z").len() > 1, "{}", of("z"));
    // No level at all: no storeys, and no panic.
    let (_, m) = Site::good("box x { size: (1m, 1m, 1m) }\n");
    assert!(info(&m, "x").storeys.is_empty());
}

// ---- Determinism (3.4) ----

#[test]
fn the_same_document_gives_the_same_model() {
    let text = "level ground at 0\nlevel first at ground + 3m\nwall lower on ground along rect(10m, 8m)\n\
        wall upper on first along rect(10m, 8m)\nfloor deck on ground\nfloor loft on first\nroof r on [upper]\n\
        wall p0 on ground from (3m, 1m) to (3m, 7m)\ncolumn c on ground at (6m, 4m)\n\
        window w in p0.right at 3m { width: 1m, height: 1m, sill: 1m }\n\
        box bad on nothing { size: (1m, 1m, 1m) }\nbox worse { size: (1m, 1m) }\nlet p = q\nlet q = p\n";
    let hashes: Vec<_> = (0..4).map(|_| read(text).1.hash()).collect();
    assert!(hashes.windows(2).all(|w| w[0] == w[1]));
    let said: Vec<Vec<String>> = (0..4).map(|_| read(text).1.diags.iter().map(|d| format!("{} {}", d.code, d.message)).collect()).collect();
    assert!(said.windows(2).all(|w| w[0] == w[1]), "{said:?}");
}

/// A T-shaped tray. The line y = 2 is where its stem meets its bar. A wall on that line from (2, 2) to (8, 2) is under the
/// tray for 4 of its 6 metres at most (x from 2 to 6; from 4 to 6 it is on the rim of the bar), and in the open beyond.
/// "A cover that lies over only part of a segment … sets no height": the top is the default, base + 2.7 m.
#[test]
fn a_wall_that_runs_out_from_under_a_tee() {
    let tee = "level ground at 0\nlevel tray at 2m { storey: false }\n\
        floor f on tray { outline: poly((0m, 0m), (6m, 0m), (6m, 2m), (4m, 2m), (4m, 4m), (2m, 4m), (2m, 2m), (0m, 2m)) }\n";
    let text = format!("{tee}wall w on ground from (2m, 2m) to (8m, 2m) {{ justify: center }}\n");
    let (z, said) = top(&text, "w");
    assert!(said.iter().all(|d| d.code != codes::N_AUTO_UNDER), "a partial cover set the height: {:?}", said.iter().map(|d| &d.message).collect::<Vec<_>>());
    assert!((z - 2.7).abs() < 1e-9, "w.top is {z}, not 2.7");
}

/// The same line seen by a glazing, which is not sawn off: a partial cover lower than the resolved head is
/// `E-UNDER-PARTIAL` (4.5 rule 2), and not a head silently set by that cover.
#[test]
fn a_glazing_that_runs_out_from_under_a_tee() {
    let tee = "level ground at 0\nlevel tray at 2m { storey: false }\n\
        floor f on tray { outline: poly((0m, 0m), (6m, 0m), (6m, 2m), (4m, 2m), (4m, 4m), (2m, 4m), (2m, 2m), (0m, 2m)) }\n";
    let text = format!("{tee}glazing w on ground from (2m, 2m) to (8m, 2m) {{ justify: center }}\n");
    let (s, m) = read(&text);
    assert_eq!(errors(&m), [codes::E_UNDER_PARTIAL], "{}", s.told(&m));
}

/// An ell, whose pieces meet on the diagonal from its outer to its inner corner: a wall on that diagonal that goes on into
/// the notch is under the ell for half its length.
#[test]
fn a_wall_on_the_diagonal_of_an_ell() {
    let text = format!("{ELL}wall w on ground from (0m, 0m) to (4m, 4m) {{ justify: center }}\n");
    let (z, said) = top(&text, "w");
    assert!(said.iter().all(|d| d.code != codes::N_AUTO_UNDER), "a partial cover set the height: {:?}", said.iter().map(|d| &d.message).collect::<Vec<_>>());
    assert!((z - 2.7).abs() < 1e-9, "w.top is {z}, not 2.7");
}

// ---- K5: "no coordinate exceeds WORLD_MAX" (5.x), 4.2 ----

/// A block whose origin is within the world and whose far end is not must not come out as a body.
#[test]
fn nothing_reaches_beyond_the_world() {
    for text in [
        "box a at (8000m, 0m) { size: (500m, 1m, 1m) }\n",
        "level sky at 8000m\nbox a on sky { size: (1m, 1m, 500m) }\n",
        "group g at (5000m, 0m) {\n  box a at (5000m, 0m) { size: (1m, 1m, 1m) }\n}\n",
        "box a at (8000m, 8000m) rotated 45deg { size: (500m, 1m, 1m) }\n",
    ] {
        let mut s = Site::new(text);
        let m = s.model();
        for b in &m.bodies {
            for v in b.cells.iter().flat_map(|c| c.verts.iter().map(|v| v.to_v3())) {
                assert!(v.x.abs() <= 8192.0 && v.y.abs() <= 8192.0 && v.z.abs() <= 8192.0, "{text}{v:?}\n{}", s.told(&m));
            }
        }
    }
}

// ---- 4.5 rule 2: which covers count ----

#[test]
fn covers_that_do_and_do_not_count() {
    let two = "level ground at 0\nlevel first at ground + 3m\n";
    let rows: &[(String, f64)] = &[
        // The floor the wall stands on is over it in plan, with its underside below the wall's base: not counted.
        (format!("{two}floor f on first {{ outline: rect(10m, 8m) }}\nwall w on first from (1m, 1m) to (5m, 1m)\n"), 5.7),
        // Two trays over the whole wall: the lower one.
        (
            format!(
                "{two}level t1 at 2m {{ storey: false }}\nlevel t2 at 2.5m {{ storey: false }}\n\
                 floor hi on t2 {{ outline: rect(10m, 8m) }}\nfloor lo on t1 {{ outline: rect(10m, 8m) }}\n\
                 wall w on ground from (1m, 1m) to (5m, 1m)\n"
            ),
            1.75,
        ),
        // The lower one over half of it only: it sets no height, the higher one does.
        (
            format!(
                "{two}level t1 at 2m {{ storey: false }}\nlevel t2 at 2.5m {{ storey: false }}\n\
                 floor hi on t2 {{ outline: rect(10m, 8m) }}\nfloor lo on t1 {{ outline: rect(3m, 8m) }}\n\
                 wall w on ground from (1m, 1m) to (5m, 1m)\n"
            ),
            2.25,
        ),
        // A column half under a tray: no cover, no level rule, the default.
        (format!("{two}floor f on first {{ outline: rect(6m, 8m) }}\ncolumn w on ground at (6m, 4m)\n"), 2.7),
        // And wholly under it, though its side is on the rim.
        (format!("{two}floor f on first {{ outline: rect(6m, 8m) }}\ncolumn w on ground at (5.85m, 4m)\n"), 2.75),
        // A column that starts above the tray is not under it.
        (format!("{two}floor f on first {{ outline: rect(6m, 8m) }}\ncolumn w on first at (3m, 4m)\n"), 5.7),
    ];
    for (text, want) in rows {
        let (z, said) = top(text, "w");
        assert!((z - want).abs() < 1e-9, "{text}w.top is {z}, not {want}\n{:?}", said.iter().map(|d| &d.message).collect::<Vec<_>>());
    }
}

// ---- 3.6: one mistake, one error ----

#[test]
fn one_mistake_under_many_blocks_is_one_error() {
    let mut text = String::from("level ground at 0\nlet h = 1m / 0\n");
    for i in 0..40 {
        text += &format!("box b{i} on ground at ({i}m, 0m) {{ size: (50cm, 50cm, h) }}\n");
    }
    let mut s = Site::new(&text);
    let m = s.model();
    assert_eq!(errors(&m), [codes::E_RANGE], "{}", s.told(&m));
    assert_eq!(m.diags.len(), 1);
    assert_eq!(m.diags[0].notes.len(), 40);
    assert!(m.bodies.is_empty());
}

// ---- 3.5: "Blocking does not spread through cuts and caps … a blocked cap source leaves the block beneath it at its
// nominal top; in both cases the surviving block gets the note N-DEGRADED and is drawn, so one bad parameter does not empty
// the window while its author iterates." ----

/// One floor whose outline is a mistake. The walls and the column of the house are not that mistake.
#[test]
fn a_blocked_cover_does_not_take_the_walls_with_it() {
    let text = "level ground at 0\nlevel first at ground + 3m\n\
        wall w on ground from (1m, 1m) to (5m, 1m)\ncolumn c on ground at (3m, 3m)\n\
        wall far on ground from (100m, 100m) to (105m, 100m)\n\
        floor f on first { outline: rect(0m, 8m) }\n";
    let (s, m) = read(text);
    assert_eq!(errors(&m).len(), 1, "{}", s.told(&m));
    for b in ["w", "c", "far"] {
        assert_eq!(info(&m, b).state, InstState::Evaluated, "`{b}` is gone with the floor:\n{}", s.told(&m));
        assert!(m.body(inst(&m, b)).is_some(), "`{b}` is not drawn");
    }
    // The nominal top of the wall is the level above it.
    assert!((bounds(&m, "w").1.z - 3.0).abs() < 1e-5);
    assert!(m.diags.iter().any(|d| d.code == codes::N_DEGRADED), "{}", s.told(&m));
}

/// The same for a roof that cannot be made, over walls that do not carry it.
#[test]
fn a_blocked_roof_does_not_take_the_partitions_with_it() {
    let text = "level ground at 0\nlevel eave at 3m { storey: false }\n\
        wall p on ground from (1m, 1m) to (5m, 1m)\n\
        roof r on eave { outline: rect(0m, 8m) }\n";
    let (s, m) = read(text);
    assert_eq!(errors(&m).len(), 1, "{}", s.told(&m));
    assert_eq!(info(&m, "p").state, InstState::Evaluated, "{}", s.told(&m));
}

/// A claimant whose target cannot be read claims nothing, and stops no other block.
#[test]
fn a_claimant_with_a_bad_target_stops_nothing_else() {
    for bad in ["into: 1m / 0", "into: wall, from: 1m / 0", "into: gone"] {
        let text = format!(
            "box wall {{ size: (4m, 1m, 1m) }}\nbox other at (0m, 5m) {{ size: (4m, 1m, 1m) }}\n\
             cutter k at (0m, 20m) {{ {bad} }}\n"
        );
        let mut s = Site::with(cat(), &text);
        let m = s.model();
        assert_eq!(errors(&m).len(), 1, "{bad}\n{}", s.told(&m));
        for b in ["wall", "other"] {
            assert_eq!(info(&m, b).state, InstState::Evaluated, "{bad}: `{b}`\n{}", s.told(&m));
            assert!(m.body(inst(&m, b)).is_some(), "{bad}: `{b}` is not drawn");
        }
    }
}

// ---- 4.5 "Order of removal": "hosted voids (openings, bays, niches), then declared claims (…, and kind-defined wells and
// dormer openings), then automatic ones, each group in the document order of the claimants. A later claim is clipped by the
// earlier ones, so no volume is counted twice." ----

mod borer {
    use std::sync::{Arc, OnceLock};

    use super::engine_common::toys::{fresh, length, param, schema, word, words};
    use orbit_core::diag::codes;
    use orbit_core::eval::{Anchor, Cx, Eval};
    use orbit_core::ids::{InstId, Sym};
    use orbit_core::kernel::{ConvexRegion, Solid};
    use orbit_core::kinds::{BlockKind, Catalog, Claim, DefaultSpec, Envelope, KindSchema, OutputGroup, Part, VoidRole};
    use orbit_core::num::{Plane, Rect2, V2, V3};
    use orbit_core::types::Type;
    use orbit_core::value::{Path2, Value};

    /// Takes the slab of its target between two planes x = from and x = to, as a void of the role it names.
    struct Borer(KindSchema);

    impl BlockKind for Borer {
        fn schema(&self) -> &KindSchema {
            &self.0
        }
        fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
            Ok(vec![])
        }
        fn plan_extent(&self, _: &mut Cx) -> Eval<Rect2> {
            Ok(Rect2 { min: V2::ZERO, max: V2::new(1.0, 1.0) })
        }
        fn vertical(&self, _: &mut Cx) -> Eval<(f64, Option<f64>)> {
            Ok((0.0, Some(1.0)))
        }
        fn anchors(&self, cx: &mut Cx) -> Eval<Vec<Sym>> {
            cx.standard_anchors()
        }
        fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
            match cx.standard_anchor(name)? {
                Some(a) => Ok(a),
                None => Err(cx.block(codes::E_ANCHOR, format!("no {name}"))),
            }
        }
        fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> {
            let me = cx.inst();
            let frame = cx.placed_of(me)?.frame;
            let material = cx.material("body")?;
            let pts = vec![V2::ZERO, V2::new(1.0, 0.0), V2::new(1.0, 1.0), V2::new(0.0, 1.0)];
            let path = Path2 { pts, closed: true, ..Path2::default() };
            let solid = Solid::prism_in(&frame, &path, 0.0, 1.0, None).unwrap();
            Ok(Envelope { parts: vec![Part { solid, material, role: "body".into(), piece: 0 }] })
        }
        fn targets(&self, cx: &mut Cx) -> Eval<Vec<InstId>> {
            Ok(cx.param::<Option<InstId>>("into")?.into_iter().collect())
        }
        fn claims(&self, cx: &mut Cx) -> Eval<Vec<Claim>> {
            let Some(target) = cx.param::<Option<InstId>>("into")? else { return Ok(vec![]) };
            let (a, b) = (cx.param::<f64>("from")?, cx.param::<f64>("to")?);
            let low = Plane::through(V3::new(a, 0.0, 0.0), -V3::X);
            let high = Plane::through(V3::new(b, 0.0, 0.0), V3::X);
            // "A `Claim`'s regions must be bounded, and the engine rejects one that is not" (5.1).
            let ends = [V3::Y, -V3::Y, V3::Z, -V3::Z].map(|n| Plane { n, d: 1000.0 });
            let region = vec![ConvexRegion { planes: [low, high].into_iter().chain(ends).collect() }];
            let role = match &*cx.param::<Sym>("as")? {
                "opening" => VoidRole::Opening,
                _ => VoidRole::Well,
            };
            Ok(vec![Claim { target, region, role, face: None }])
        }
    }

    pub fn cat() -> &'static Arc<Catalog> {
        static CAT: OnceLock<Arc<Catalog>> = OnceLock::new();
        CAT.get_or_init(|| {
            let mut cat = fresh();
            let s = schema(
                "borer",
                vec![
                    param("into", Type::Block(None), DefaultSpec::Auto),
                    param("from", Type::Length, length(0.25)),
                    param("to", Type::Length, length(0.5)),
                    param("as", words(&["opening", "well"]), word("well")),
                ],
            );
            cat.kinds.insert("borer".into(), Arc::new(Borer(s)));
            Arc::new(cat)
        })
    }
}

/// A well written first and a hosted opening written after it overlap in a 4 m by 1 m by 1 m box: the well takes x from 1 to
/// 3, the opening x from 2 to 4. The opening is a hosted void and is applied first: it is credited 2 m³, and the well the
/// 1 m³ that the opening left.
#[test]
fn hosted_voids_are_removed_before_declared_ones() {
    let text = "box wall { size: (4m, 1m, 1m) }\n\
        borer well at (0m, 20m) { into: wall, from: 1m, to: 3m, as: well }\n\
        borer hole at (0m, 30m) { into: wall, from: 2m, to: 4m, as: opening }\n";
    let mut s = Site::with(borer::cat(), text);
    let m = s.model();
    assert!(errors(&m).is_empty(), "{}", s.told(&m));
    let credited = |name: &str| -> f64 {
        let id = inst(&m, name);
        m.claims.iter().filter(|c| c.claimant == id).flat_map(|c| &c.removed).map(|c| c.volume()).sum()
    };
    let left: f64 = body(&m, "wall").cells.iter().map(|c| c.volume()).sum();
    assert!((left - 1.0).abs() < 1e-5, "{left}");
    assert!((credited("hole") + credited("well") - 3.0).abs() < 1e-5, "no volume is counted twice");
    assert!(
        (credited("hole") - 2.0).abs() < 1e-5 && (credited("well") - 1.0).abs() < 1e-5,
        "the opening is credited {} m3 and the well {} m3, not 2 and 1",
        credited("hole"),
        credited("well")
    );
    // "applied, and credited in the report, in a fixed order": the opening comes first in the list of claims.
    let order: Vec<&str> = m.claims.iter().map(|c| m.insts[&c.claimant].path.as_str()).collect();
    assert_eq!(order, ["hole", "well"]);
}

// ---- 4.8: "Without `catalog` the current catalogue applies and `W-CATALOG-UNPINNED` offers the fix that writes it. Without
// `module` the metric set applies and `W-MODULE-UNPINNED` offers the fix that writes it: `module: metric`, or `module:
// imperial` when every length literal in the file is in feet and inches." ----

/// A file in feet with no `document` block is a document without `catalog` and without `module`: its walls come out with
/// metric defaults, and it is told so.
#[test]
fn a_file_without_a_document_block_is_not_pinned_either() {
    let mut s = Site::unpinned("box b { size: (1ft, 2ft, 3in) }\n");
    let m = s.model();
    let found: Vec<String> = m.diags.iter().map(|d| s.place(d)).collect();
    assert!(found.iter().any(|c| c.ends_with(codes::W_CATALOG_UNPINNED)), "{found:?}");
    assert!(found.iter().any(|c| c.ends_with(codes::W_MODULE_UNPINNED)), "{found:?}");
}

// ---- 4.1 ----

#[test]
fn levels_that_are_no_storeys() {
    // "A document with no `level` has one implicit storey": with levels that are all bare datums there is no storey level
    // to belong to, and nothing may fail.
    let mut s = Site::new("level a at 0 { storey: false }\nlevel b at 3m { storey: false }\nbox x on a { size: (1m, 1m, 1m) }\n");
    let m = s.model();
    assert!(m.diags.is_empty(), "{}", s.told(&m));
    assert!(info(&m, "x").storeys.is_empty());
}

/// A wall along the rim of a tray, with its body outside it: its centre line is not under the tray.
#[test]
fn a_wall_outside_the_rim_of_a_tray() {
    let tray = "level ground at 0\nlevel t at 2m { storey: false }\nfloor f on t { outline: rect(10m, 8m) }\n";
    // Travelling +x the body (left of travel) is inside; travelling −x it is outside.
    let (z, _) = top(&format!("{tray}wall w on ground from (0m, 0m) to (10m, 0m)\n"), "w");
    assert!((z - 1.75).abs() < 1e-9, "{z}");
    let (z, _) = top(&format!("{tray}wall w on ground from (10m, 0m) to (0m, 0m)\n"), "w");
    assert!((z - 2.7).abs() < 1e-9, "{z}");
}

// ---- 4.5 rule 2: "`E-UNDER-PARTIAL`, with the fixes `head:` and splitting the run" ----

#[test]
fn a_partial_cover_offers_both_fixes() {
    let text = "level ground at 0\nlevel first at ground + 3m\nlevel tray at 2.5m { storey: false }\n\
        floor f on tray { outline: rect(4m, 2m, at: (-1m, -1m)) }\nglazing w on ground from (0m, 0m) to (6m, 0m)\n";
    let (s, m) = read(text);
    let found: Vec<_> = m.diags.iter().filter(|d| d.code == codes::E_UNDER_PARTIAL).collect();
    assert_eq!(found.len(), 1, "{}", s.told(&m));
    let titles: Vec<_> = found[0].fixes.iter().map(|f| f.title.as_str()).collect();
    assert_eq!(titles.len(), 2, "one fix states the head, the other splits the run: {titles:?}");
}

// ---- Cost: every automatic top is tried against every cover of the document ----

/// Walls 3 m apart, each under a tray of its own. Four times the walls and trays should take about four times as long;
/// with every wall tried against every tray it takes about twelve times.
#[test]
fn tops_cost_grows_with_walls_times_covers() {
    use std::time::Instant;
    let time = |n: usize| {
        let mut text = String::from("level ground at 0\nlevel first at 3m\n");
        for i in 0..n {
            text += &format!("wall w{i} on ground from ({}m, 0m) to ({}m, 4m)\n", 3 * i, 3 * i);
            text += &format!("floor f{i} on first {{ outline: rect(2m, 6m, at: ({}m, -1m)) }}\n", 3 * i as i64 - 1);
        }
        let t = Instant::now();
        let mut s = Site::with(house(), &text);
        let m = s.model();
        assert!(errors(&m).is_empty(), "{}", s.told(&m));
        t.elapsed().as_secs_f64()
    };
    time(20);
    // The least of three, because other tests run beside this one.
    let least = |n: usize| (0..3).map(|_| time(n)).fold(f64::INFINITY, f64::min);
    let (small, large) = (least(100), least(400));
    assert!(large / small < 8.0, "100 walls and trays take {small:.2} s, 400 take {large:.2} s: {:.1} times as long", large / small);
}
