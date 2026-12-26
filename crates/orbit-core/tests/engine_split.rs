//! "A partial cover lower than the resolved head is `E-UNDER-PARTIAL`, with the fixes `head:` and splitting the run" (4.5
//! rule 2): what the second fix makes of the run, and when there is none. And what a cover covers.

mod engine_common;
use engine_common::house::house;
use engine_common::*;

use std::sync::Arc;

use orbit_core::diag::{codes, Diag, Severity};
use orbit_core::eval::Model;

fn read(text: &str) -> (Site, Arc<Model>) {
    let mut s = Site::with(house(), text);
    let m = s.model();
    (s, m)
}

fn partial(m: &Model) -> Vec<&Diag> {
    m.diags.iter().filter(|d| d.code == codes::E_UNDER_PARTIAL).collect()
}

/// A level tray 25 cm thick with its underside at 2.25 m; without it a glazing on the ground goes up to 3 m.
fn site(outline: &str, glazing: &str) -> String {
    format!(
        "level ground at 0\nlevel first at ground + 3m\nlevel tray at 2.5m {{ storey: false }}\n\
         floor f on tray {{ outline: {outline} }}\n{glazing}\n"
    )
}

/// Takes the second fix, and returns the model after it, which has no error.
fn split(text: &str) -> (Site, Arc<Model>) {
    let (mut s, m) = read(text);
    let found = partial(&m);
    assert_eq!(found.len(), 1, "{text}{}", s.told(&m));
    assert_eq!(found[0].fixes.len(), 2, "{text}{:?}", found[0].fixes);
    assert!(found[0].fixes[1].title.contains("split"), "{:?}", found[0].fixes);
    let ops = found[0].fixes[1].ops.clone();
    s.edit(ops);
    let m = s.check_scratch();
    assert!(m.diags.iter().all(|d| d.severity != Severity::Error), "{text}{}", s.told(&m));
    (s, m)
}

#[test]
fn a_span_in_two() {
    // The body of the glazing is 20 cm to the left of its line.
    let run = "glazing w on ground from (0m, 0m) to (6m, 0m) { thickness: 10cm }";
    let (s, m) = split(&site("rect(4m, 2m, at: (-1m, -1m))", run));
    assert_bounds(&m, "w", (0., 0., 0.), (3., 0.1, 2.25));
    assert_bounds(&m, "w_2", (3., 0., 0.), (6., 0.1, 3.));
    // The new one comes after the old one, with the same fields.
    let (a, b) = (s.named("w"), s.named("w_2"));
    assert_eq!(a.parent, b.parent);
    assert_eq!(a.fields["thickness"].value, b.fields["thickness"].value);
}

#[test]
fn a_span_that_is_covered_at_its_end_or_in_its_middle() {
    let run = "glazing w on ground from (0m, 0m) to (6m, 0m)";
    let (_, m) = split(&site("rect(4m, 2m, at: (5m, -1m))", run));
    assert_bounds(&m, "w", (0., 0., 0.), (5., 0.2, 3.));
    assert_bounds(&m, "w_2", (5., 0., 0.), (6., 0.2, 2.25));
    let (_, m) = split(&site("rect(2m, 2m, at: (2m, -1m))", run));
    assert_bounds(&m, "w", (0., 0., 0.), (2., 0.2, 3.));
    assert_bounds(&m, "w_2", (2., 0., 0.), (4., 0.2, 2.25));
    assert_bounds(&m, "w_3", (4., 0., 0.), (6., 0.2, 3.));
}

/// The cut is written as its neighbours are: in the frame of the group, or in the world.
#[test]
fn a_span_in_a_turned_and_mirrored_group() {
    // Turned by a quarter, x of the group is y of the world; the tray ends at y = 13 m.
    let run = "group g at (20m, 10m) rotated 90deg {\n  glazing w on ground from (0m, 0m) to (6m, 0m)\n}";
    let (_, m) = split(&site("rect(4m, 4m, at: (18m, 9m))", run));
    let (low, high) = bounds(&m, "g.w");
    assert!((low.y - 10.0).abs() < 1e-5 && (high.y - 13.0).abs() < 1e-5 && (high.z - 2.25).abs() < 1e-5, "{low:?} {high:?}");
    let (low, high) = bounds(&m, "g.w_2");
    assert!((low.y - 13.0).abs() < 1e-5 && (high.y - 16.0).abs() < 1e-5 && (high.z - 3.0).abs() < 1e-5, "{low:?} {high:?}");
    // The mirror turns the run round: it goes from x = 20 m to 14 m, and the tray lies over the first 3 m.
    let run = "group g at (20m, 10m) {\n  mirror: x\n  glazing w on ground from (0m, 0m) to (6m, 0m)\n}";
    let (_, m) = split(&site("rect(4m, 4m, at: (17m, 9m))", run));
    let (low, high) = bounds(&m, "g.w");
    assert!((low.x - 17.0).abs() < 1e-5 && (high.x - 20.0).abs() < 1e-5 && (high.z - 2.25).abs() < 1e-5, "{low:?} {high:?}");
    let run = "glazing w on ground from world(0m, 0m) to world(6m, 0m)";
    let (s, m) = split(&site("rect(4m, 2m, at: (-1m, -1m))", run));
    assert_bounds(&m, "w_2", (3., 0., 0.), (6., 0.2, 3.));
    let written = s.named("w_2").fields["from"].value.clone().unwrap();
    assert!(written.0.starts_with("world("), "{written:?}");
}

/// A path that is written vertex by vertex gets a vertex, with a label of its own.
#[test]
fn a_path_gets_a_vertex() {
    let run = "glazing w on ground along polyline(quay: (0m, 0m), yard: (6m, 0m), (6m, 6m))";
    let (s, _) = split(&site("rect(4m, 1m, at: (-1m, -50cm))", run));
    let text = s.named("w").fields["along"].value.clone().unwrap().0.to_string();
    assert!(text.contains("quay_2: (3m, 0m)"), "{text}");
    assert_eq!(s.doc.records.values().filter(|r| r.name.as_deref() == Some("w_2")).count(), 0);
    // The last side of a closed one, which goes back to its first vertex: the tray covers y from 2 m to 4 m.
    let run = "glazing w on ground along poly((0m, 0m), (6m, 0m), (6m, 6m), (0m, 6m))";
    let (s, _) = split(&site("rect(1m, 2m, at: (-50cm, 2m))", run));
    let text = s.named("w").fields["along"].value.clone().unwrap().0.to_string();
    assert!(text.ends_with("(0m, 6m), (0m, 4m), (0m, 2m))"), "{text}");
}

/// Where a cut would not help, or cannot be written, there is the head alone.
#[test]
fn runs_that_are_not_split() {
    for (outline, run) in [
        // A side of a `rect` is not written as a segment.
        ("rect(4m, 1m, at: (-1m, -50cm))", "glazing w on ground along rect(6m, 6m)"),
        // The tray ends askew: whatever is cut square leaves a corner of it over the rest.
        (
            "poly((-1m, -1m), (2m, -1m), (4m, 1m), (-1m, 1m))",
            "glazing w on ground from (0m, 0m) to (6m, 0m)",
        ),
        // One number for all turns of a loop.
        (
            "rect(4m, 2m, at: (-1m, -1m))",
            "for i in 0..1 {\n  glazing w on ground from (0m, 0m) to (6m, 0m)\n}",
        ),
    ] {
        let (s, m) = read(&site(outline, run));
        let found = partial(&m);
        assert_eq!(found.len(), 1, "{run}\n{}", s.told(&m));
        assert_eq!(found[0].fixes.len(), 1, "{run}\n{:?}", found[0].fixes);
        assert!(!found[0].fixes[0].title.contains("split"));
    }
}

// ---- How much of a line a cover covers ----

/// An ell and a tee are two rectangles that meet along a seam. A run on the seam that goes out from under them is covered in
/// part, although the lengths in the two pieces add up to its own.
#[test]
fn a_seam_is_not_counted_twice() {
    let tee = "poly((0m, 0m), (6m, 0m), (6m, 2m), (4m, 2m), (4m, 4m), (2m, 4m), (2m, 2m), (0m, 2m))";
    for run in [
        "from (3m, 2m) to (8m, 2m) { justify: center }",
        "from (2m, 1m) to (2m, 6m) { justify: center }",
        "from (4m, 1m) to (4m, 6m) { justify: center }",
    ] {
        let (s, m) = read(&site(tee, &format!("glazing w on ground {run}")));
        assert_eq!(partial(&m).len(), 1, "{run}\n{}", s.told(&m));
        // A wall is not refused: it is not under the tray, and stops at the level.
        let (_, m) = read(&site(tee, &format!("wall w on ground {run}")));
        assert!((bounds(&m, "w").1.z - 3.0).abs() < 1e-5, "{run}");
    }
}

/// Which covers a block looks at: with a tray over each wall, far from the others, each asks its own.
#[test]
fn a_wall_asks_the_covers_near_it() {
    let mut text = String::from("level ground at 0\nlevel first at 3m\n");
    for i in 0..12 {
        text += &format!("wall w{i} on ground from ({}m, 0m) to ({}m, 4m)\n", 3 * i, 3 * i);
        text += &format!("floor f{i} on first {{ outline: rect(2m, 6m, at: ({}m, -1m)) }}\n", 3 * i - 1);
    }
    let (s, _) = read(&text);
    let asked = s.ran().iter().filter(|q| q.starts_with("SoffitSeg(")).count();
    assert_eq!(asked, 12, "one tray for each wall");
}
