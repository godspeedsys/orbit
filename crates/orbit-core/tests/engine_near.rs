//! `W-NEAR-ALIGNED` (5.3): who is told of a step that is too small to build, what it says, and that its fix ends it. An
//! eighth of a millimetre (0.125 mm) is the difference between 1 m and 3 ft 3 3/8 in.

mod engine_common;
use engine_common::house::house;
use engine_common::*;

use orbit_core::diag::{codes, Diag, Severity};
use orbit_core::eval::Model;
use std::sync::Arc;

fn read(text: &str) -> (Site, Arc<Model>) {
    let mut s = Site::with(house(), text);
    let m = s.model();
    assert!(m.diags.iter().all(|d| d.severity != Severity::Error), "{text}\n{}", s.told(&m));
    (s, m)
}

fn near_ones(m: &Model) -> Vec<&Diag> {
    m.diags.iter().filter(|d| d.code == codes::W_NEAR_ALIGNED).collect()
}

const WALL: &str = "wall w on ground from (0m, 0m) to (6m, 0m) { height: 3m }\n";
const GROUND: &str = "level ground at 0\n";

/// Each row: a door, a window, the parameters that the warning at the second names, and what its fix writes. After the fix the
/// warning is gone and the wall has lost what it had before, to a few cubic millimetres.
#[test]
fn a_door_and_a_window() {
    let rows: &[(&str, &str, &[&str], &[(&str, &str)])] = &[
        ("at left(1m) { width: 1m, height: 2m, sill: 0m }", "at left(1.000125m) { width: 1m, height: 50cm, sill: 2.2m }", &["at"], &[("at", "left(1m)")]),
        ("at left(1m) { width: 1m, height: 2m, sill: 0m }", "at left(3ft 3 3/8in) { width: 80cm, height: 50cm, sill: 2.2m }", &["at"], &[("at", "left(1m)")]),
        ("at left(2.7m) { width: 1m, height: 2m, sill: 0m }", "at center + 20.0125cm { width: 1m, height: 50cm, sill: 2.2m }", &["at"], &[("at", "center + 0.2m")]),
        // From the other end of the wall, 6 m long.
        ("at left(1m) { width: 1m, height: 2m, sill: 0m }", "at right(3.999875m) { width: 1m, height: 50cm, sill: 2.2m }", &["at"], &[("at", "right(4m)")]),
        ("at left(1m) { width: 1m, height: 2m, sill: 0m }", "at 1.500125m { width: 1m, height: 50cm, sill: 2.2m }", &["at"], &[("at", "1.5m")]),
        ("at left(2.5m) { width: 1m, height: 2m, sill: 0m }", "at center + 0.125mm { width: 1m, height: 50cm, sill: 2.2m }", &["at"], &[("at", "center")]),
        ("at left(2.5m) { width: 1m, height: 2m, sill: 0m }", "at (3.000125m, 2.5m) { width: 1m, height: 50cm }", &["at"], &[("at", "(3m, 2.5m)")]),
        // The left jambs are in line, and the right ones are not.
        ("at left(1m) { width: 1m, height: 2m, sill: 0m }", "at left(1m) { width: 1.000125m, height: 50cm, sill: 2.2m }", &["width"], &[("width", "1m")]),
        ("at left(1m) { width: 1m, height: 2m, sill: 0m }", "at right(4m) { width: 0.999875m, height: 50cm, sill: 2.2m }", &["width"], &[("width", "1m")]),
        // One that has its middle given is not brought into line by its width alone.
        ("at left(1m) { width: 1m, height: 2m, sill: 0m }", "at 1.5000625m { width: 1.000125m, height: 50cm, sill: 2.2m }", &["width"], &[]),
        // Heads and sills: the door is 2 m high, or has its head at 2 m.
        ("at left(1m) { width: 1m, height: 2m, sill: 0m }", "at left(3m) { width: 1m, height: 1.100125m, sill: 90cm }", &["height"], &[("height", "1.1m")]),
        ("at left(1m) { width: 1m, height: 1m, sill: 90cm }", "at left(3m) { width: 1m, height: 1m, sill: 0.900125m }", &["sill"], &[("sill", "0.9m")]),
        // The heads are in line and stay so.
        (
            "at left(1m) { width: 1m, height: 1m, sill: 90cm }",
            "at left(3m) { width: 1m, height: 0.999875m, sill: 0.900125m }",
            &["sill"],
            &[("sill", "0.9m"), ("height", "1m")],
        ),
        // Off in both directions, and by different lengths.
        (
            "at left(1m) { width: 1m, height: 1m, sill: 90cm }",
            "at left(1.0002m) { width: 1m, height: 80cm, sill: 0.900125m }",
            &["at", "sill"],
            &[("at", "left(1m)"), ("sill", "0.9m")],
        ),
    ];
    for (door, window, keys, fields) in rows {
        let text = format!("{GROUND}{WALL}window d in w.right {door}\nwindow v in w.right {window}\n");
        let (mut s, m) = read(&text);
        let found = near_ones(&m);
        assert_eq!(found.len(), 1, "{text}{}", s.told(&m));
        let d = found[0];
        assert!(s.place(d).starts_with("4:") && d.subject == Some(inst(&m, "v")), "{}", s.place(d));
        assert!(d.message.contains("`v`") && d.message.contains("`d`") && d.message.contains("`w`"), "{}", d.message);
        for key in *keys {
            assert!(d.message.contains(&format!("its `{key}` is 0.000")), "{key}: {}", d.message);
        }
        if fields.is_empty() {
            assert!(d.fixes.is_empty(), "{:?}", d.fixes);
            continue;
        }
        let before = volume(&m, "w");
        let ops = d.fixes[0].ops.clone();
        s.edit(ops);
        for (key, want) in *fields {
            let now = s.named("v").fields[*key].value.as_ref().unwrap().0.to_string();
            assert_eq!(now, *want, "{text}");
        }
        let m = s.check_scratch();
        assert!(near_ones(&m).is_empty(), "{text}{}", s.told(&m));
        sound(&m);
        assert!((volume(&m, "w") - before).abs() < 1e-4);
    }
}

/// What is in line, what is off by a thousandth of a millimetre, and what is off by a millimetre is as it should be.
#[test]
fn what_is_not_near() {
    for off in ["1m", "1.000001m", "1.001m", "1.05m"] {
        let (s, m) = read(&format!(
            "{GROUND}{WALL}window d in w.right at left(1m) {{ width: 1m, height: 1m, sill: 0m }}\n\
             window v in w.right at left({off}) {{ width: 1m, height: 50cm, sill: 2.2m }}\n"
        ));
        assert!(near_ones(&m).is_empty(), "{off}: {}", s.told(&m));
    }
    // Two walls: they share no cell.
    let (s, m) = read(&format!(
        "{GROUND}{WALL}wall u on ground from (0m, 3m) to (6m, 3m) {{ height: 3m }}\n\
         window d in w.right at left(1m) {{ width: 1m, height: 1m, sill: 1m }}\n\
         window v in u.right at left(1.000125m) {{ width: 1m, height: 1m, sill: 1m }}\n"
    ));
    assert!(near_ones(&m).is_empty(), "{}", s.told(&m));
}

/// The fix holds in a group that is turned, and in a mirror, where the left end of the face is the image of the left end.
#[test]
fn in_turned_and_mirrored_groups() {
    for group in ["at (3m, 1m) rotated 30deg {", "at (3m, 1m) {\nmirror: x", "at (3m, 1m) rotated 200deg {\nmirror: y"] {
        for at in ["left(1.000125m)", "right(3.999875m)", "start(1.000125m)", "1.500125m"] {
            for face in ["right", "left"] {
                // On the face that is seen from the other side, the same place is 4 m from its left end.
                let door = if face == "right" { "left(1m)" } else { "left(4m)" };
                let at = if face == "right" { at.to_string() } else { at.replace("start", "right").replace("left(1.0", "left(4.0") };
                if face == "left" && !at.starts_with("left") {
                    continue;
                }
                let text = format!(
                    "{GROUND}group g {group}\n{WALL}window d in w.{face} at {door} {{ width: 1m, height: 1m, sill: 0m }}\n\
                     window v in w.{face} at {at} {{ width: 1m, height: 50cm, sill: 2.2m }}\n}}\n"
                );
                let (mut s, m) = read(&text);
                let found = near_ones(&m);
                assert_eq!(found.len(), 1, "{text}{}", s.told(&m));
                let ops = found[0].fixes[0].ops.clone();
                s.edit(ops);
                let m = s.check_scratch();
                assert!(near_ones(&m).is_empty(), "{text}{}", s.told(&m));
            }
        }
    }
}

/// Columns through one tray, off along and across: the fix moves the later one both ways.
#[test]
fn columns_through_a_tray() {
    let tray = "level first at 3m\nfloor f on first { outline: rect(8m, 6m) }\n";
    for (group, end) in [("", ""), ("group g at (1m, 1m) rotated 20deg {\n", "}\n")] {
        let text = format!(
            "{GROUND}{tray}{group}column a on ground at (2m, 2m) {{ height: 5m }}\ncolumn b on ground at (4.5m, 2.0002m) {{ height: 5m }}\n{end}"
        );
        let (mut s, m) = read(&text);
        let found = near_ones(&m);
        assert_eq!(found.len(), 1, "{text}{}", s.told(&m));
        assert!(found[0].message.contains("its `at` is 0.000"), "{}", found[0].message);
        let ops = found[0].fixes[0].ops.clone();
        s.edit(ops);
        assert_eq!(&*s.named("b").fields["at"].value.as_ref().unwrap().0, "(4.5m, 2m)");
        let m = s.check_scratch();
        assert!(near_ones(&m).is_empty(), "{}", s.told(&m));
    }
    // In line with one along x and with another along y.
    let three = format!(
        "{GROUND}{tray}column a on ground at (2m, 2m) {{ height: 5m }}\ncolumn b on ground at (5m, 4m) {{ height: 5m }}\n\
         column c on ground at (2.0002m, 4.0002m) {{ height: 5m }}\n"
    );
    let (mut s, m) = read(&three);
    let found = near_ones(&m);
    assert_eq!(found.len(), 1, "{}", s.told(&m));
    let ops = found[0].fixes[0].ops.clone();
    s.edit(ops);
    assert_eq!(&*s.named("c").fields["at"].value.as_ref().unwrap().0, "(2m, 4m)");
    assert!(near_ones(&s.check_scratch()).is_empty());
}

/// The faces of what stands in a turned group are rounded to the lattice: columns that are in line are not told of it.
#[test]
fn rounding_is_no_step() {
    for turn in 1..60 {
        let columns: String = (0..12)
            .map(|i| format!("column c{i} on ground at ({}m, {}m) {{ height: 5m }}\n", 1 + i % 4 * 2, 1 + i / 4 * 2))
            .collect();
        // Not `read`: the kernel cannot make the skin of a slab with some of these holes, which is not what is asked here.
        let mut s = Site::with(house(), &format!(
            "{GROUND}level first at 3m\nfloor f on first {{ outline: rect(40m, 40m, at: (-20m, -20m)) }}\n\
             group g at (1.23m, 2.34m) rotated {}deg {{\n{columns}}}\n",
            turn * 6 + 1
        ));
        let m = s.model();
        assert!(near_ones(&m).is_empty(), "{turn}: {}", s.told(&m));
    }
}

/// One warning for each later block, however many it is off from; and none of its fixes writes into a loop.
#[test]
fn rows_of_windows() {
    let text = format!(
        "{GROUND}{WALL}for i in 0..4 {{\n  window a in w.right at left(0.5m + i * 1m) {{ width: 50cm, height: 50cm, sill: 1m }}\n}}\n\
         window v in w.right at left(5m) {{ width: 50cm, height: 50cm, sill: 1.0002m }}\n"
    );
    let (mut s, m) = read(&text);
    let found = near_ones(&m);
    assert_eq!(found.len(), 1, "{}", s.told(&m));
    assert!(found[0].message.contains("3 more blocks"), "{}", found[0].message);
    let ops = found[0].fixes[0].ops.clone();
    s.edit(ops);
    assert!(near_ones(&s.check_scratch()).is_empty());
    // The windows of the loop come later here.
    let text = format!(
        "{GROUND}{WALL}window v in w.right at left(5m) {{ width: 50cm, height: 50cm, sill: 1.0002m }}\n\
         for i in 0..4 {{\n  window a in w.right at left(0.5m + i * 1m) {{ width: 50cm, height: 50cm, sill: 1m }}\n}}\n"
    );
    let (s, m) = read(&text);
    let found = near_ones(&m);
    assert_eq!(found.len(), 4, "{}", s.told(&m));
    assert!(found.iter().all(|d| d.fixes.is_empty()));
}

/// An edit of either block brings the warning and takes it away, as from scratch.
#[test]
fn the_warning_follows_edits() {
    let (mut s, m) = read(&format!(
        "{GROUND}{WALL}window d in w.right at left(1m) {{ width: 1m, height: 2m, sill: 0m }}\n\
         window v in w.right at left(1m) {{ width: 1m, height: 50cm, sill: 2.2m }}\n"
    ));
    assert!(near_ones(&m).is_empty());
    for (name, at, want) in [
        ("d", "left(1.0002m)", 1),
        ("v", "left(1.0002m)", 0),
        ("d", "left(2.5m)", 0),
        // Its left jamb beside the right one of `d`.
        ("v", "left(3.5002m)", 1),
        ("d", "left(1m)", 0),
    ] {
        s.set(name, "at", Some(at));
        let m = s.check_scratch();
        assert_eq!(near_ones(&m).len(), want, "{name} {at}: {}", s.told(&m));
    }
}
