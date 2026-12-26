//! Labels of edges (4.3): what cannot be one, what a label that several edges carry says, and what the fixes write.

mod engine_common;
use engine_common::house::house;
use engine_common::*;

use orbit_core::diag::{codes, Diag, Severity};
use orbit_core::eval::Model;
use std::sync::Arc;

fn read(text: &str) -> (Site, Arc<Model>) {
    let mut s = Site::with(house(), text);
    let m = s.model();
    (s, m)
}

fn errors(m: &Model) -> Vec<&Diag> {
    m.diags.iter().filter(|d| d.severity == Severity::Error).collect()
}

const ALL: [&str; 12] = ["sw", "se", "ne", "nw", "center", "start", "end", "inside", "front", "back", "left", "right"];

/// One error for each, at the label itself, whose fix gives a model without a mistake.
#[test]
fn a_name_of_an_anchor_is_no_label() {
    for name in ALL {
        let before = "wall w along poly(a: (0m, 0m), b: (6m, 0m), ";
        let text = format!("{before}{name}: (6m, 4m), d: (0m, 4m)) {{ height: 3m }}\n");
        let (mut s, m) = read(&text);
        let found = errors(&m);
        assert_eq!(found.len(), 1, "{}", s.told(&m));
        assert_eq!(s.place(found[0]), format!("1:{} E-ANCHOR", before.len() + 1), "{name}");
        assert!(found[0].message.contains(&format!("`{name}`")), "{}", found[0].message);
        let ops = found[0].fixes[0].ops.clone();
        s.edit(ops);
        s.edit(vec![]);
        let m = s.check_scratch();
        assert!(errors(&m).is_empty(), "{}", s.told(&m));
        assert_bounds(&m, "w", (0., 0., 0.), (6., 4., 3.));
        let field = s.named("w").fields["along"].value.as_ref().unwrap().0.to_string();
        assert!(field.contains(&format!("{name}_edge:")), "{field}");
    }
}

/// Inside another expression, and in an outline; and the words that are near to those of the list are labels.
#[test]
fn where_a_label_can_stand() {
    let (mut s, m) = read("floor f { outline: poly((0m, 0m), left: (6m, 0m), (6m, 4m), (0m, 4m)).inset(1m) }\n");
    let found = errors(&m);
    assert_eq!(found.len(), 1, "{}", s.told(&m));
    let ops = found[0].fixes[0].ops.clone();
    s.edit(ops);
    let m = s.check_scratch();
    assert!(errors(&m).is_empty(), "{}", s.told(&m));
    let (low, high) = bounds(&m, "f");
    assert!((low.x, low.y, high.x, high.y) == (1., 1., 5., 3.), "{low:?} {high:?}");
    for name in ["south", "outer", "near", "left_side", "startled", "e", "top"] {
        let (s, m) = read(&format!("wall w along poly(a: (0m, 0m), {name}: (6m, 0m), (6m, 4m)) {{ height: 3m }}\n"));
        assert!(errors(&m).is_empty(), "{name}: {}", s.told(&m));
    }
}

/// `a` runs along the south, the east and the north side. "`E-ANCHOR`, listing the candidates with their labels" (3.5).
#[test]
fn a_label_of_three_edges() {
    let wall = "wall w along poly(a: (0m, 0m), a: (6m, 0m), a: (6m, 4m), quay: (0m, 4m)) { height: 3m }\n";
    for face in ["a", "a.inside"] {
        let (s, m) = read(&format!("{wall}box k against w.{face} {{ size: (1m, 60cm, 90cm) }}\n"));
        let found = errors(&m);
        assert_eq!(found.len(), 1, "{}", s.told(&m));
        assert!(found[0].code == codes::E_ANCHOR && s.place(found[0]).starts_with("2:"), "{}", s.told(&m));
        for e in ["`e0`", "`e1`", "`e2`"] {
            assert!(found[0].message.contains(e), "{}", found[0].message);
        }
        assert!(!found[0].message.contains("`e3`"), "{}", found[0].message);
    }
    // The edge with a label of its own has it, and the others can be meant by their numbers, with a warning.
    let on = |face: &str| read(&format!("{wall}box k against w.{face} {{ size: (1m, 60cm, 90cm) }}\n"));
    let (_, m) = on("quay");
    assert!(m.diags.is_empty());
    assert_bounds(&m, "k", (-0.6, 1.5, 0.), (0., 2.5, 0.9));
    let (_, m) = on("e1");
    assert_eq!(said(&m, codes::W_EDGE_INDEX).len(), 1);
    assert_bounds(&m, "k", (6., 1.5, 0.), (6.6, 2.5, 0.9));
    // The fix tells them apart, and leaves the one that has a label of its own.
    let (mut s, m) = on("a");
    let ops = errors(&m)[0].fixes[0].ops.clone();
    s.edit(ops);
    s.set("k", "against", Some("{w}.a_c"));
    let m = s.check_scratch();
    assert!(m.diags.is_empty(), "{}", s.told(&m));
    assert_bounds(&m, "k", (2.5, 4., 0.), (3.5, 4.6, 0.9));
    s.set("k", "against", Some("{w}.quay"));
    assert_bounds(&s.model(), "k", (-0.6, 1.5, 0.), (0., 2.5, 0.9));
}

/// The fix writes each label at the point where its edge starts as the path is written, whichever way the path is walked: a ring
/// that is written clockwise is turned round, and so is one that passed through a mirror.
#[test]
fn the_fix_labels_the_edge_it_means() {
    let ring = ["(0m, 0m)", "(6m, 0m)", "(6m, 4m)", "(0m, 4m)"];
    let world = ["world(0m, 0m)", "world(6m, 0m)", "world(6m, 4m)", "world(0m, 4m)"];
    let mirrored = ["(0m, 0m)", "(-6m, 0m)", "(-6m, 4m)", "(0m, 4m)"];
    for (points, group) in [(ring, ""), (world, ""), (world, "mirror: x"), (mirrored, "mirror: x")] {
        for back in [false, true] {
            let mut p = points.to_vec();
            if back {
                p.reverse();
            }
            // Two edges that share a label, and two that have none.
            let text = format!(
                "group g {{\n{group}\nwall w along poly(a: {}, a: {}, {}, {}) {{ height: 3m }}\nbox k against w.a {{ size: (1m, 60cm, 90cm) }}\n}}\n",
                p[0], p[1], p[2], p[3]
            );
            let (mut s, m) = read(&text);
            let found = errors(&m);
            assert!(found.len() == 1 && found[0].code == codes::E_ANCHOR, "{text}{}", s.told(&m));
            let ops = found[0].fixes[0].ops.clone();
            s.edit(ops);
            // The first edge as written: along y = 0 to the south, or, written from the other end, along y = 4.
            s.set("k", "against", Some("{w}.a_a"));
            let m = s.check_scratch();
            assert!(errors(&m).is_empty(), "{text}{}", s.told(&m));
            let (low, high) = bounds(&m, "g.k");
            let (y0, y1) = if back { (4., 4.6) } else { (-0.6, 0.) };
            assert!((low.y - y0).abs() < 1e-5 && (high.y - y1).abs() < 1e-5, "{text}{low:?} {high:?}");
        }
    }
}
