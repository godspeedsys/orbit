//! The cases of 3.2 and 3.1 that need definitions and loops at once: "Why coarse stages do not manufacture cycles", what a
//! search for blocks expands, and which iteration a name means.

mod engine_common;
use engine_common::house::house;
use engine_common::*;

use std::sync::Arc;

use orbit_core::eval::Model;

fn read(text: &str) -> (Site, Arc<Model>) {
    let mut s = Site::with(house(), text);
    let m = s.model();
    (s, m)
}

/// Without an error or a warning; notes of the vertical rule are none.
fn good(text: &str) -> (Site, Arc<Model>) {
    let (s, m) = read(text);
    assert!(m.diags.iter().all(|d| d.code.starts_with("N-")), "{text}\n{}", s.told(&m));
    sound(&m);
    (s, m)
}

/// The bounds of a block's own cells.
fn own(m: &Model, path: &str) -> [f64; 6] {
    let i = inst(m, path);
    let cells = body(m, path).cells.iter().filter(|c| c.tag.inst == i);
    let b = orbit_core::num::Aabb::from_points(cells.flat_map(|c| &c.verts).map(|v| v.to_v3()));
    [b.min.x, b.max.x, b.min.y, b.max.y, b.min.z, b.max.z].map(|x| (x * 1e4).round() / 1e4 + 0.0)
}

const PIER: &str = "define pier {
  param height: Length | auto = auto
  box shaft { size: (SIZE, 60cm), height: height - 12cm }
  box capstone on shaft { size: (70cm, 70cm, 12cm) }
}
level ground at 0
level first at ground + 3m
floor slab on first { outline: rect(8m, 8m) }
wall w on ground from (0m, 0m) to (6m, 0m) { height: 2m }
";

/// "Its plan extent reads the plan halves of its members' placements and the plan components of their sizes, its `auto`
/// height resolves under the slab above, and the shaft's `height: height - cap_t` reads the resolved value."
#[test]
fn a_pier_against_a_face_with_no_stated_height() {
    let (_, m) = good(&format!("{}pier p on ground against w.left at start(2m)\n", PIER.replace("SIZE", "60cm")));
    let cap = own(&m, "p.capstone");
    // The slab's underside is at 2.75 m; the wall is 20 cm thick on the left of its line.
    assert_eq!([cap[2], cap[4], cap[5]], [0.2, 2.63, 2.75]);
}

/// A plan size computed from an automatic height is `E-CYCLE`, naming `height` and the plan extent, with the fix that
/// states the height.
#[test]
fn a_plan_size_from_an_automatic_height() {
    let text = format!("{}pier p on ground at (2m, 2m)\n", PIER.replace("SIZE", "height / 4"));
    let (mut s, m) = read(&text);
    let told = said(&m, "E-CYCLE");
    assert_eq!(told.len(), 1, "{}", s.told(&m));
    assert!(told[0].contains("height") && told[0].contains("extent"), "{told:?}");
    let d = m.diags.iter().find(|d| d.code == "E-CYCLE").unwrap();
    assert_eq!(d.fixes.len(), 1, "{d:?}");
    // The fix makes it whole.
    let ops = d.fixes[0].ops.clone();
    s.edit(ops);
    let m = s.check_scratch();
    assert!(said(&m, "E-CYCLE").is_empty(), "{}", s.told(&m));
    assert!(m.body(inst(&m, "p.shaft")).is_some());
    // And so does a number that the author writes.
    let (_, m) = good(&text.replace("(2m, 2m)", "(2m, 2m) { height: 2m }"));
    assert_eq!(own(&m, "p.shaft"), [2.0, 2.5, 2.0, 2.6, 0.0, 1.88]);
}

/// "Two sibling loops that both use `i`, each with a `let` of the same name."
#[test]
fn sibling_loops_with_the_same_names() {
    let loops = "for i in 0..2 {
  let x = i * 1m
  box a at (x, 0) { size: (50cm, 50cm, 50cm) }
}
for i in 5..8 {
  let x = i * 2m
  box b at (x, index(i) * 1m) { size: (50cm, 50cm, 50cm) }
}
";
    let (_, m) = good(loops);
    assert_eq!(paths(&m), ["a[0]", "a[1]", "b[0]", "b[1]", "b[2]"]);
    assert_eq!(own(&m, "a[1]")[0], 1.0);
    // Indices are ordinals from 0, whatever the range starts at: the loop variable has the value of the range.
    assert_eq!(own(&m, "b[2]")[..3], [14.0, 14.5, 2.0]);
    // The same in the body of a definition, twice.
    let (_, m) = good(&format!("define d {{\n{loops}}}\nd one\nd two at (100m, 0)\n"));
    assert_eq!(own(&m, "one.a[1]")[0], 1.0);
    assert_eq!(own(&m, "two.b[0]")[0], 110.0);
}

/// 3.1 rule 1 for two nested loops, from each place that a name can stand in: `q[i][j]` in full from outside both, `q[j]` in
/// the outer one, `q[j - 1]` and `q[i - 1][j]` in the inner one.
#[test]
fn an_index_counts_the_innermost_loops() {
    let grid = |inner: &str, outer: &str, after: &str| {
        format!(
            "for i in 0..3 {{\n  for j in 0..3 {{\n    box q at (i * 10m, j * 2m) {{ size: (1m, 1m, 1m + i * 10cm + j * 1cm) }}\n\
             {inner}  }}\n{outer}}}\n{after}"
        )
    };
    let p = |on: &str| format!("box p on {on} {{ size: (10cm, 10cm, 10cm) }}\n");
    // Where p stands, on whose top: 1 + i/10 + j/100.
    for (text, path, want) in [
        (grid(&p("q"), "", ""), "p[2][1]", 1.21),
        (grid(&p("q[2 - j]"), "", ""), "p[1][0]", 1.12),
        (grid(&p("q[2 - i][j]"), "", ""), "p[0][1]", 1.21),
        (grid("", &p("q[2]"), ""), "p[1]", 1.12),
        (grid("", &p("q[0][1]"), ""), "p[2]", 1.01),
        (grid("", "", &p("q[2][1]")), "p", 1.21),
    ] {
        let (_, m) = good(&text);
        assert_eq!(own(&m, path)[4], want, "{text}");
    }
    // One index from outside both loops, and none from the outer one.
    for text in [grid("", "", &p("q[1]")), grid("", "", &p("q")), grid("", &p("q"), "")] {
        let (s, m) = read(&text);
        assert_eq!(said(&m, "E-REF-INDEX").len(), 1, "{text}{}", s.told(&m));
    }
    for text in [grid("", "", &p("q[3][0]")), grid("", "", &p("q[0][-1]"))] {
        let (s, m) = read(&text);
        assert_eq!(said(&m, "E-REF-ABSENT").len(), 1, "{text}{}", s.told(&m));
    }
}

/// "Chained repeats": each box stands on the one before it.
#[test]
fn a_chain_of_repeats() {
    let text = "for i in 0..5 {
  if i == 0 {
    box foot_ at (0m, 0m) { size: (1m, 1m, 1m) }
  } else {
    box up at (0m, 0m) { base: if i == 1 then foot_[0].top else up[i - 1].top, size: (1m, 1m, i * 1m) }
  }
}
";
    let (_, m) = good(text);
    // 1 + 1 + 2 + 3 below the last, which is 4 m high.
    assert_eq!(own(&m, "up[4]")[4..], [7.0, 11.0]);
}

/// "`for i in 0..hatch.count`: the name `hatch` resolves statically to a record."
#[test]
fn a_range_from_another_block() {
    let text = "define ladder {
  param rise: Length = 3m
  let count = floor(rise / 1m)
  box pole { size: (10cm, 10cm, rise) }
}
ladder hatch
for i in 0..hatch.count { box step_ at (1m, i * 1m) { size: (50cm, 50cm, 10cm) } }
";
    let (mut s, m) = good(text);
    assert_eq!(paths(&m).iter().filter(|p| p.starts_with("step_")).count(), 3);
    s.set("hatch", "rise", Some("5m"));
    let m = s.check_scratch();
    assert_eq!(paths(&m).iter().filter(|p| p.starts_with("step_")).count(), 5);
}

/// "A loop that makes only tiles is therefore never run by a query for walls", also where the tiles are blocks of a
/// definition; "or of a definition that can produce one" is run.
#[test]
fn what_a_question_for_walls_expands() {
    // The range of the loop reads the floor's plan, which asks for the walls: run by that question it would be a cycle.
    let text = |body: &str| {
        format!(
            "define thing {{ {body} }}\nlevel ground at 0\nlevel first at ground + 3m\nwall w on ground along rect(10m, 8m)\n\
             floor f on first\nfor i in 0..floor(f.plan.area / (40m * 1m)) {{ thing t on ground at (i * 50cm + 1m, 1m) }}\n"
        )
    };
    let (_, m) = good(&text("box b { size: (10cm, 10cm, 10cm) }"));
    assert!(m.find("t[1].b").is_some());
    let (s, m) = read(&text("wall b from (0m, 0m) to (1m, 0m)"));
    assert_eq!(said(&m, "E-CYCLE").len(), 1, "{}", s.told(&m));
}

/// "A defined fixture placed `against` a face, and a group centred `on` a block (4.3)"; "a wing in a rotated group, and the
/// same wing mirrored (4.2)".
#[test]
fn fixtures_and_groups_in_their_places() {
    let cooker = "define cooker as fixture { param width: Length = 90cm\n box b { size: (width, 60cm, 90cm) }\n box tap on b at (0, 0) { size: (10cm, 10cm, 1m) } }\n";
    let wall = "level ground at 0\nwall w on ground from (0m, 0m) to (6m, 0m) { height: 2m }\n";
    // The wall's left is at y = 0.2, and its path starts at x = 0.
    let (_, m) = good(&format!("{cooker}{wall}cooker c on ground against w.left at start(1m)\n"));
    assert_eq!(own(&m, "c.b"), [1.0, 1.9, 0.2, 0.8, 0.0, 0.9]);
    let (_, m) = good("box t { size: (4m, 3m, 1m) }\ngroup g on t { box a { size: (1m, 1m, 1m) }\n box b at (1m, 0) { size: (1m, 1m, 50cm) } }\n");
    assert_eq!((own(&m, "g.a")[..3].to_vec(), own(&m, "g.b")[4]), (vec![1.0, 2.0, 1.0], 0.0), "`on B` supplies the frame of a group only (4.2)");

    // The whole house wing turned by a quarter about (10, 0) and in its mirror: the images of the plain one.
    let wing = |head: &str| {
        let wall = wall.replace("level ground at 0\n", "").replace(" on ground", "");
        format!("{cooker}level ground at 0\ngroup g at (10m, 0m) {{ {head}\n{wall}cooker c against w.left at start(1m) }}\n")
    };
    let (_, m) = good(&wing("rotated: 90deg"));
    // (x, y) goes to (10 - y, x).
    assert_eq!(own(&m, "g.c.b"), [9.2, 9.8, 1.0, 1.9, 0.0, 0.9]);
    let (_, m) = good(&wing("mirror: x"));
    // (x, y) goes to (10 - x, y).
    assert_eq!(own(&m, "g.c.b"), [8.1, 9.0, 0.2, 0.8, 0.0, 0.9]);
    let tap = own(&m, "g.c.tap");
    assert_eq!(tap[2..4], [0.2, 0.3]);
}

/// The answers do not depend on where a block stands in the file.
#[test]
fn the_order_of_statements_does_not_matter() {
    let parts = [
        "define post { param height: Length | auto = auto\n box b { size: (20cm, 20cm, height) } }",
        "level ground at 0",
        "level first at ground + h",
        "let h = 3m",
        "floor f on first { outline: rect(5m, 5m) }",
        "for i in 0..n { post p on ground at (i * 1m + 1m, 1m) }",
        "let n = 2 + 1",
    ];
    let mut all = parts.to_vec();
    let mut tops = Vec::new();
    for _ in 0..parts.len() {
        all.rotate_left(1);
        let (_, m) = good(&(all.join("\n") + "\n"));
        tops.push(["p[0].b", "p[2].b"].map(|p| own(&m, p)));
    }
    assert_eq!(tops[0], [[1.0, 1.2, 1.0, 1.2, 0.0, 2.75], [3.0, 3.2, 1.0, 1.2, 0.0, 2.75]]);
    assert!(tops.iter().all(|t| *t == tops[0]));
}
