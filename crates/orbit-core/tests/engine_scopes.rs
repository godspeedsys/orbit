//! Bodies, loops and arms: which instances a document has, what they are called, and what a name in each of them means
//! (3.1, 2.7, 9.2).

mod engine_common;
use engine_common::show::show;
use engine_common::toys::cat;
use engine_common::*;

use orbit_core::diag::codes;
use orbit_core::eval::Model;

fn cell(m: &Model, path: &str, name: &str) -> String {
    let row = &m.presentations[&inst(m, path)].row;
    let v = row.iter().find(|(n, _)| &**n == name);
    v.map_or("not set".into(), |(_, v)| show(v, &|i| m.insts[&i].path.clone()))
}

fn good(text: &str) -> (Site, std::sync::Arc<Model>) {
    let mut s = Site::with(cat(), text);
    let m = s.model();
    assert_eq!(s.told(&m), "", "{text}");
    (s, m)
}

fn names(text: &str) -> Vec<String> {
    paths(&good(text).1)
}

// ---- for ----

/// "Numbered by ordinal from 0 whatever the range's first value or the list's contents."
#[test]
fn iterations_are_numbered_from_nought() {
    let (_, m) = good("for i in 3..6 {\n  probe p { int: i, number: index(i) }\n}\nfor x in [2m, 5m] {\n  probe q { length: x, int: index(x) }\n}\n");
    assert_eq!(paths(&m), ["p[0]", "p[1]", "p[2]", "q[0]", "q[1]"]);
    assert_eq!(["p[0]", "p[1]", "p[2]"].map(|p| cell(&m, p, "int")), ["int 3", "int 4", "int 5"]);
    assert_eq!(["p[0]", "p[2]"].map(|p| cell(&m, p, "number")), ["0", "2"]);
    assert_eq!(["q[0]", "q[1]"].map(|p| cell(&m, p, "length")), ["2 m", "5 m"]);
}

#[test]
fn loops_in_loops_and_groups() {
    let (_, m) = good(
        "for i in 0..2 {\n  let a = i * 10\n  for j in 0..3 {\n    probe p { int: a + j }\n  }\n  group g {\n    for k in 0..2 {\n      probe q { int: a + k }\n    }\n  }\n}\n",
    );
    let p: Vec<_> = (0..2).flat_map(|i| (0..3).map(move |j| (format!("p[{i}][{j}]"), i * 10 + j))).collect();
    let q: Vec<_> = (0..2).flat_map(|i| (0..2).map(move |k| (format!("g[{i}].q[{k}]"), i * 10 + k))).collect();
    for (path, want) in p.iter().chain(&q) {
        assert_eq!(cell(&m, path, "int"), format!("int {want}"), "{path}");
    }
    assert_eq!(paths(&m).len(), 6 + 2 + 4);
}

#[test]
fn a_loop_that_runs_no_times_and_one_over_a_filter() {
    assert!(names("for i in 0..0 {\n  probe p\n}\nfor i in 3..1 {\n  probe q\n}\n").is_empty());
    assert_eq!(names("let odd = [i for i in 0..6 if mod(i, 2) == 1]\nfor i in odd {\n  probe p { int: i }\n}\n"), ["p[0]", "p[1]", "p[2]"]);
}

/// "Instance ids are stable under every edit that does not change the path": a loop that grows keeps those it had.
#[test]
fn a_loop_that_grows_keeps_its_first_iterations() {
    let (mut s, before) = good("let n = 2\nfor i in 0..n {\n  gauge p at (i * 2m, 0m)\n}\n");
    s.set("n", "value", Some("4"));
    let after = s.check_scratch();
    assert_eq!(paths(&after), ["p[0]", "p[1]", "p[2]", "p[3]"]);
    for p in ["p[0]", "p[1]"] {
        assert_eq!(inst(&before, p), inst(&after, p));
    }
    let ran = s.ran();
    // `at` names the variable of the loop and is read again; it comes to what it was, and nothing follows from it.
    let old: Vec<_> = ran.iter().filter(|q| q.contains("(p[0]") || q.contains("(p[1]")).collect();
    assert_eq!(old, ["Param(p[0].at)", "Param(p[1].at)"]);
    s.set("n", "value", Some("1"));
    assert_eq!(paths(&s.check_scratch()), ["p[0]"]);
}

// ---- if ----

#[test]
fn the_first_arm_that_holds_is_taken() {
    let text = |n: i32| {
        format!("let n = {n}\nif n == 0 {{\n  probe a\n}} else if n == 1 {{\n  probe b\n}} else {{\n  probe c\n}}\n")
    };
    assert_eq!(names(&text(0)), ["a"]);
    assert_eq!(names(&text(1)), ["b"]);
    assert_eq!(names(&text(2)), ["c"]);
    assert!(names("if false {\n  probe a\n}\n").is_empty());
    let (mut s, _) = good(&text(0));
    for (n, path) in [("1", "b"), ("7", "c"), ("0", "a")] {
        s.set("n", "value", Some(n));
        assert_eq!(paths(&s.check_scratch()), [path]);
    }
}

#[test]
fn an_arm_in_a_loop_is_chosen_for_each_iteration() {
    let (_, m) = good("for i in 0..4 {\n  if mod(i, 2) == 0 {\n    probe even { int: i }\n  } else {\n    probe odd { int: i }\n  }\n}\n");
    // An index counts the iterations of the loop, not the blocks that came of them.
    assert_eq!(paths(&m), ["even[0]", "even[2]", "odd[1]", "odd[3]"]);
    assert_eq!(cell(&m, "odd[3]", "int"), "int 3");
}

#[test]
fn a_condition_that_cannot_be_evaluated_takes_its_body_away() {
    let text = "let n = 0\nif 1 / n > 2 {\n  probe a\n} else {\n  probe b\n}\nprobe c\n";
    let mut s = Site::with(cat(), text);
    let m = s.model();
    assert_eq!(m.diags.len(), 1, "{}", s.told(&m));
    assert_eq!(m.diags[0].code, codes::E_RANGE);
    assert_eq!(paths(&m), ["c"]);
    s.set("n", "value", Some("1"));
    assert_eq!(paths(&s.check_scratch()), ["b", "c"]);
}

// ---- What a name means ----

#[test]
fn members_are_reached_from_outside() {
    let (_, m) = good(
        "group g at (10m, 0m) {\n  box w at (1m, 0m) { size: (2m, 1m, 1m) }\n  for i in 0..2 {\n    box q at (i * 2m, 5m) { size: (1m + i * 1m, 1m, 1m) }\n  }\n  group h {\n    box z { size: (7m, 1m, 1m) }\n  }\n}\n\
         probe p { length: g.w.size.x, point: g.w.sw, number: g.q[1].size.x / 1m, area: g.h.z.size.x * 1m }\n",
    );
    assert_eq!(cell(&m, "p", "length"), "2 m");
    assert_eq!(cell(&m, "p", "point"), "@(11, 0, 0)");
    assert_eq!(cell(&m, "p", "number"), "2");
    assert_eq!(cell(&m, "p", "area"), "7 m2");
}

#[test]
fn the_nearest_declaration_wins_and_order_does_not_matter() {
    let (_, m) = good(
        "probe first { length: a }\nlet a = 1m\ngroup g {\n  probe p { length: a }\n  let a = b * 2\n  let b = 3m\n  group h {\n    probe q { length: a + b }\n  }\n}\n",
    );
    assert_eq!(cell(&m, "first", "length"), "1 m");
    assert_eq!(cell(&m, "g.p", "length"), "6 m");
    assert_eq!(cell(&m, "g.h.q", "length"), "9 m");
}

/// "A bare name never means the block's own parameter. Own values are `self.x`."
#[test]
fn own_values_are_written_with_self() {
    let (_, m) = good("let length = 9m\nprobe a { length: 2m, area: length * 1m }\nprobe b { length: 2m, area: self.length * 1m }\n");
    assert_eq!(cell(&m, "a", "area"), "9 m2");
    assert_eq!(cell(&m, "b", "area"), "2 m2");
}

#[test]
fn let_functions_see_the_names_of_their_place() {
    let (_, m) = good("let k = 2\nlet twice(x) = x * k\nlet area(w, d) = twice(w) * d\ngroup g {\n  let k = 100\n  probe p { area: area(3m, 1m), length: twice(1m) }\n}\n");
    assert_eq!(cell(&m, "g.p", "area"), "6 m2");
    assert_eq!(cell(&m, "g.p", "length"), "2 m");
}

/// Blocks without a name are found by their place in the document, and evaluated like others.
#[test]
fn blocks_without_a_name() {
    let (_, m) = good("box at (0m, 0m) { size: (1m, 1m, 1m) }\nbox at (2m, 0m) { size: (1m, 1m, 1m) }\nfor i in 0..2 {\n  box at (0m, 5m + i * 2m) { size: (1m, 1m, 1m) }\n}\n");
    assert_eq!(m.bodies.len(), 4);
    let mut all = paths(&m);
    all.dedup();
    assert_eq!(all.len(), 4, "each has a path of its own: {all:?}");
}

/// A mistake in one iteration is told once, and the others stand.
#[test]
fn a_mistake_in_one_iteration() {
    let mut s = Site::with(cat(), "for i in 0..4 {\n  box b at (i * 2m, 0m) { size: (1m / (i - 2), 1m, 1m) }\n}\n");
    let m = s.model();
    // i = 0 and 1 give a negative width, which the range refuses; i = 2 divides by nought; i = 3 is sound.
    assert!(m.diags.iter().all(|d| d.code == codes::E_RANGE), "{}", s.told(&m));
    assert_eq!(m.diags.len(), 3, "{}", s.told(&m));
    assert_eq!(m.bodies.len(), 1);
    assert_bounds(&m, "b[3]", (6., 0., 0.), (7., 1., 1.));
}

/// What a renamed block is called in messages and paths changes with it; no geometry is made again.
#[test]
fn messages_use_the_names_of_now() {
    let mut s = Site::with(cat(), "gauge a { width: 3 }\ngauge b at (0m, 5m) { like: a }\n");
    let m = s.model();
    assert_eq!(m.diags.len(), 1);
    assert!(s.told(&m).contains("`b` cannot be evaluated because of this"), "{}", s.told(&m));
    let id = s.named("b").id;
    s.edit(vec![orbit_core::doc::Op::SetName { id, name: Some("second".into()) }]);
    let m = s.check_scratch();
    assert!(s.told(&m).contains("`second` cannot be evaluated because of this"), "{}", s.told(&m));
}
