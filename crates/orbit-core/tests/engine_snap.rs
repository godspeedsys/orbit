//! Relations and positions (4.2, 4.3): where a block stands `on`, `in`, `against`, `along`, `from … to` and `at` something,
//! on the kinds of `house.rs`. The numbers of every row are worked out by hand in a plain context. The same text is then read
//! inside groups that are turned, nested and mirrored, where every corner has to be the image of the plain one.

mod engine_common;
use engine_common::house::house;
use engine_common::*;

use orbit_core::diag::codes;
use orbit_core::eval::{InstState, Model, RelationKind};
use orbit_core::num::V3;
use orbit_core::value::Value;

type P = (f64, f64, f64);

const LEVELS: &str = "level ground at 0\nlevel upper at ground + 3m\n";

/// Ten metres by eight, 20 cm thick inside its outline: the outside faces lie on x = 0, x = 10, y = 0 and y = 8, and the
/// corners of the room are (0.2, 0.2) and (9.8, 7.8).
const SHELL: &str = "wall shell on ground along rect(10m, 8m) { height: 3m }\n";

fn read(text: &str) -> (Site, std::sync::Arc<Model>) {
    let mut s = Site::with(house(), &format!("{LEVELS}{text}"));
    let m = s.model();
    (s, m)
}

fn good(text: &str) -> std::sync::Arc<Model> {
    let (s, m) = read(text);
    let wrong: Vec<_> = m.diags.iter().filter(|d| !d.code.starts_with("N-")).collect();
    assert!(wrong.is_empty(), "{text}\n{}", s.told(&m));
    m
}

fn corners(m: &Model, path: &str) -> Vec<V3> {
    body(m, path).cells.iter().flat_map(|c| c.verts.iter().map(|v| v.to_v3())).collect()
}

/// Every corner of `b` is the image of one of `a`, and the other way round.
fn image(a: &[V3], b: &[V3], map: impl Fn(V3) -> V3) -> bool {
    let a: Vec<V3> = a.iter().map(|p| map(*p)).collect();
    let within = |p: &V3, all: &[V3]| all.iter().any(|q| (*p - *q).length() < 1e-5);
    a.iter().all(|p| within(p, b)) && b.iter().all(|p| within(p, &a))
}

fn turned(p: V3, by: f64, dx: f64, dy: f64) -> V3 {
    let (s, c) = by.to_radians().sin_cos();
    V3::new(dx + c * p.x - s * p.y, dy + s * p.x + c * p.y, p.z)
}

/// Each row: what `x` is, and its two extreme corners in the plain context.
fn snap(host: &str, rows: &[(&str, P, P)]) {
    for (line, low, high) in rows {
        let text = format!("{host}{line}\n");
        let plain = good(&text);
        println!("{text}");
        assert_bounds(&plain, "x", *low, *high);
        let mine = corners(&plain, "x");
        let m = good(&format!("group g at (30m, 5m) rotated 30deg {{\n{text}}}\n"));
        assert!(image(&mine, &corners(&m, "g.x"), |p| turned(p, 30., 30., 5.)), "in a turned group: {text}");
        let m = good(&format!(
            "group o at (-7m, 2m) rotated 100deg {{\ngroup g at (3m, 1m) rotated -25deg {{\n{text}}}\n}}\n"
        ));
        let two = |p| turned(turned(p, -25., 3., 1.), 100., -7., 2.);
        assert!(image(&mine, &corners(&m, "o.g.x"), two), "two groups deep: {text}");
        let m = good(&format!("group g at (30m, 5m) {{\nmirror: x\n{text}}}\n"));
        let mirrored = |p: V3| V3::new(30. - p.x, 5. + p.y, p.z);
        assert!(image(&mine, &corners(&m, "g.x"), mirrored), "in a mirrored group: {text}");
    }
}

fn refused(text: &str, code: &str) -> String {
    let (s, m) = read(text);
    let found: Vec<_> = m.diags.iter().filter(|d| d.code == code).collect();
    assert_eq!(found.len(), 1, "{text}\n{}", s.told(&m));
    let notes: Vec<_> = found[0].notes.iter().map(|(_, n)| n.as_str()).collect();
    format!("{}\n{}", found[0].message, notes.join("\n"))
}

// ---- against ----

/// The inside face of the south wall is seen from the room, so its left end is the east one, at x = 9.8. The path runs from
/// west to east, so its start is the other end.
#[test]
fn against_a_face_at_every_kind_of_position() {
    let x = |at: &str| format!("box x against shell.south.inside {at} {{ size: (2m, 60cm, 90cm) }}");
    let over = |a: f64| ((a, 0.2, 0.), (a + 2., 0.8, 0.9));
    let host = format!("{SHELL}box mark at (3m, 5m) {{ size: (10cm, 10cm, 10cm) }}\n");
    for (at, from) in [
        ("", 4.0),
        ("at center", 4.0),
        ("at 1.5m", 7.3),
        ("at left(1m)", 6.8),
        ("at right(1m)", 1.2),
        ("at start(1m)", 1.2),
        ("at end(1m)", 6.8),
        ("at spread(0, 2)", 6.4),
        ("at spread(1, 2)", 1.6),
        ("at from(mark.sw, 50cm)", 1.5),
        ("at from(mark.sw, -50cm)", 2.5),
        ("at center + 50cm", 3.5),
        ("at center - 50cm", 4.5),
        ("at left(1m) + 1m", 5.8),
    ] {
        let (low, high) = over(from);
        snap(&host, &[(&x(at), low, high)]);
    }
}

#[test]
fn against_each_side_of_a_ring() {
    let x = |face: &str| format!("box x against shell.{face} at left(1m) {{ size: (2m, 60cm, 90cm) }}");
    snap(SHELL, &[
        (&x("south"), (1., -0.6, 0.), (3., 0., 0.9)),
        (&x("east"), (10., 1., 0.), (10.6, 3., 0.9)),
        (&x("north"), (7., 8., 0.), (9., 8.6, 0.9)),
        (&x("west"), (-0.6, 5., 0.), (0., 7., 0.9)),
        (&x("east.inside"), (9.2, 4.8, 0.), (9.8, 6.8, 0.9)),
        (&x("north.inside"), (1.2, 7.2, 0.), (3.2, 7.8, 0.9)),
        (&x("west.inside"), (0.2, 1.2, 0.), (0.8, 3.2, 0.9)),
    ]);
}

/// "`side: left | right` puts the block's own left or right side on the face instead": the small box stands at the low corner
/// of the other, which says which way that one is turned.
#[test]
fn against_with_a_side() {
    let x = |side: &str| {
        format!(
            "box b against shell.south.inside {{ size: (2m, 60cm, 90cm), side: {side} }}\n\
             box x on b at (0m, 0m) {{ size: (10cm, 20cm, 10cm) }}"
        )
    };
    snap(SHELL, &[
        // Left side on the face: across is out of the wall, forward is toward the right end, which is the west one.
        (&x("left"), (5.1, 0.2, 0.9), (5.3, 0.3, 1.0)),
        // Right side on the face: across is into the wall, forward toward the left end.
        (&x("right"), (4.7, 2.1, 0.9), (4.9, 2.2, 1.0)),
    ]);
}

#[test]
fn against_a_box() {
    let host = "box b on ground at (10m, 20m) { size: (4m, 3m, 1m) }\n";
    let x = |face: &str| format!("box x against b.{face} at left(50cm) {{ size: (1m, 20cm, 40cm) }}");
    snap(host, &[
        // The front is the +y side; seen from there its left end is the +x one.
        (&x("front"), (12.5, 23., 0.), (13.5, 23.2, 0.4)),
        (&x("back"), (10.5, 19.8, 0.), (11.5, 20., 0.4)),
        (&x("right"), (14., 20.5, 0.), (14.2, 21.5, 0.4)),
        (&x("left"), (9.8, 21.5, 0.), (10., 22.5, 0.4)),
    ]);
}

#[test]
fn against_keeps_the_elevation_of_on() {
    snap(SHELL, &[(
        "box x on upper against shell.south at start(1m) { size: (1m, 1m, 1m) }",
        (1., -1., 3.),
        (2., 0., 4.),
    )]);
}

// ---- in ----

#[test]
fn in_a_face() {
    let x = |rest: &str| format!("window x in shell.{rest}");
    let size = "width: 1.2m, height: 1m";
    snap(SHELL, &[
        (&x(&format!("south at left(1m) {{ {size}, sill: 90cm }}")), (1., 0., 0.9), (2.2, 0.1, 1.9)),
        (&x(&format!("south at right(1m) {{ {size}, sill: 90cm }}")), (7.8, 0., 0.9), (9., 0.1, 1.9)),
        (&x(&format!("east at left(1m) {{ {size}, sill: 90cm }}")), (9.9, 1., 0.9), (10., 2.2, 1.9)),
        (&x(&format!("north at left(1m) {{ {size}, sill: 90cm }}")), (7.8, 7.9, 0.9), (9., 8., 1.9)),
        (&x(&format!("west at left(1m) {{ {size}, sill: 90cm }}")), (0., 5.8, 0.9), (0.1, 7., 1.9)),
        (&x(&format!("south.inside at left(1m) {{ {size}, sill: 90cm }}")), (7.6, 0.1, 0.9), (8.8, 0.2, 1.9)),
        // The middle of the void, up the face: a length, or a share of its 3 m.
        (&x(&format!("south at (2m, 50%) {{ {size} }}")), (1.4, 0., 1.), (2.6, 0.1, 2.)),
        (&x(&format!("south at (left(1m), 2m) {{ {size} }}")), (1., 0., 1.5), (2.2, 0.1, 2.5)),
        // An elevation is absolute.
        (&x(&format!("south at left(1m) {{ {size}, sill: ground + 1.5m }}")), (1., 0., 1.5), (2.2, 0.1, 2.5)),
        (&x("south at left(1m) { width: 1.2m, sill: 50cm, head: 2m }"), (1., 0., 0.5), (2.2, 0.1, 2.)),
    ]);
}

/// "A `Length` given for `sill` or `head` is measured from the base line of the host face."
#[test]
fn a_sill_is_measured_from_the_host() {
    let host = "wall high on upper from (0m, 0m) to (5m, 0m) { height: 2m }\n";
    snap(host, &[(
        "window x in high.right at 2.5m { width: 1m, height: 50cm, sill: 1m }",
        (2., 0., 4.),
        (3., 0.1, 4.5),
    )]);
}

#[test]
fn a_bay_of_a_glazing_run() {
    let host = "glazing rib on ground from (0m, 0m) to (10m, 0m) { height: 2m }\n";
    snap(host, &[(
        "window x in rib.right at bay(2) { width: 90cm, height: 1m, sill: 0m }",
        (2.05, 0., 0.),
        (2.95, 0.1, 1.),
    )]);
    let said = refused(
        &format!("{host}window x in rib.right at bay(10) {{ width: 90cm, height: 1m, sill: 0m }}\n"),
        codes::E_RANGE,
    );
    assert!(said.contains("10"), "{said}");
}

#[test]
fn height_on_a_face_is_given_once() {
    let w = |f: &str| format!("{SHELL}window x in shell.south at (2m, 1.5m) {{ width: 1m, height: 1m, {f} }}\n");
    refused(&w("sill: 90cm"), codes::E_PARAM_BOTH);
    refused(
        &format!("{SHELL}window x in shell.south {{ width: 1m, height: 1m, sill: 0m, head: 2m }}\n"),
        codes::E_PARAM_BOTH,
    );
}

/// "A block may be named in place of a face only when it has a single segment … Otherwise `E-ANCHOR` lists the faces."
#[test]
fn a_block_for_its_face() {
    let one = "wall w on ground from (0m, 0m) to (5m, 0m) { height: 3m }\n";
    snap(one, &[(
        "window x in w at left(1m) { width: 1m, height: 1m, sill: 1m }",
        (1., 0., 1.),
        (2., 0.1, 2.),
    )]);
    let said = refused(
        &format!("{SHELL}window x in shell at left(1m) {{ width: 1m, height: 1m, sill: 1m }}\n"),
        codes::E_ANCHOR,
    );
    for face in ["south", "east", "north", "west"] {
        assert!(said.contains(face), "{said}");
    }
}

// ---- along and from … to ----

#[test]
fn along_a_path() {
    let x = |rest: &str| format!("wall x on ground {rest} {{ height: 1m }}");
    snap("", &[
        (&x("along polyline((1m, 1m), (5m, 1m))"), (1., 1., 0.), (5., 1.2, 1.)),
        // The other way round it lies on the other side.
        (&x("along polyline((5m, 1m), (1m, 1m))"), (1., 0.8, 0.), (5., 1., 1.)),
        (&x("from (1m, 1m) to (5m, 1m)"), (1., 1., 0.), (5., 1.2, 1.)),
    ]);
}

#[test]
fn from_and_to_faces() {
    let x = |rest: &str| format!("wall x on ground {rest} {{ height: 1m }}");
    snap(SHELL, &[
        // To the foot of the perpendicular; it runs north, so it lies to the west of its line.
        (&x("from (3m, 4m) to shell.north.inside"), (2.8, 4., 0.), (3., 7.8, 1.)),
        (&x("from shell.north.inside to (3m, 4m)"), (3., 4., 0.), (3.2, 7.8, 1.)),
        // "Starts there and runs along the first face's normal": the guest is its thickness, 20 cm.
        (&x("from shell.south.inside to shell.north.inside at start(3m)"), (3.2, 0.2, 0.), (3.4, 7.8, 1.)),
        (&x("from shell.south.inside to shell.north.inside at center"), (4.9, 0.2, 0.), (5.1, 7.8, 1.)),
        (&x("from shell.south.inside to shell.north.inside at end(3m)"), (6.6, 0.2, 0.), (6.8, 7.8, 1.)),
        (
            "wall x on ground from shell.south.inside to shell.north.inside at start(3m) { height: 1m, justify: right }",
            (3.2, 0.2, 0.),
            (3.4, 7.8, 1.),
        ),
        (
            "wall x on ground from shell.north.inside to shell.south.inside at center { height: 1m, justify: center }",
            (4.9, 0.2, 0.),
            (5.1, 7.8, 1.),
        ),
        (&x("along polyline(shell.south.inside, (3m, 4m), (6m, 4m))"), (2.8, 0.2, 0.), (6., 4.2, 1.)),
    ]);
    // A beam has its line in its middle.
    let two = "box a at (0m, 0m) { size: (1m, 4m, 2m) }\nbox b at (6m, 0m) { size: (1m, 4m, 2m) }\n";
    snap(two, &[(
        "beam x from a.right to b.left at start(1m)",
        (1., 1., 0.),
        (6., 1.1, 0.2),
    )]);
}

/// "A wing in a rotated group, and the same wing mirrored": it leaves the face 1.5 m to either side of the middle, and its
/// first edge, on the left seen from outside, runs away from the house with the body on the inside.
#[test]
fn along_a_wing() {
    let x = |face: &str| format!("wall x on ground along wing(shell.{face}, center, 3m, 2m) {{ height: 1m }}");
    snap(SHELL, &[
        (&x("south"), (3.5, -2., 0.), (6.5, 0., 1.)),
        (&x("east"), (10., 2.5, 0.), (12., 5.5, 1.)),
        (&x("north"), (3.5, 8., 0.), (6.5, 10., 1.)),
    ]);
}

/// "`floor tray1 on living at (-1m, -5m) { outline: rect(15m, 10m) }` … builds the same cells and the same `sw` anchor" as
/// the outline with its own `at:`; "the two differ only in where the block's origin is."
#[test]
fn a_shape_is_read_in_the_own_frame() {
    let one = "extrude x on ground at (-1m, -5m) { profile: rect(15m, 10m), height: 1m }\n";
    let two = "extrude x on ground { profile: rect(15m, 10m, at: (-1m, -5m)), height: 1m }\n";
    let on = |at: &str| format!("box y on x at {at} {{ size: (1m, 1m, 1m) }}\nbox z at x.sw {{ size: (1m, 1m, 3m) }}\n");
    let (a, b) = (good(&format!("{one}{}", on("(0m, 0m)"))), good(&format!("{two}{}", on("(0m, 0m)"))));
    assert_eq!(body(&a, "x").cells, body(&b, "x").cells);
    for m in [&a, &b] {
        assert_bounds(m, "x", (-1., -5., 0.), (14., 5., 1.));
        assert_bounds(m, "z", (-1., -5., 0.), (0., -4., 3.));
    }
    assert_bounds(&a, "y", (-1., -5., 1.), (0., -4., 2.));
    assert_bounds(&b, "y", (0., 0., 1.), (1., 1., 2.));
    // "Turning the floor turns its outline."
    let m = good("extrude x on ground at (1m, 0m) rotated 90deg { profile: rect(3m, 2m), height: 1m }\n");
    assert_bounds(&m, "x", (-1., 0., 0.), (1., 3., 1.));
}

/// Coordinates are measured from `B`'s origin and turn with `B`, while elevation and support still come from `on`; a path
/// is a position too.
#[test]
fn a_path_with_a_datum() {
    let host = "box b on ground at (10m, 0m) rotated 90deg { size: (4m, 4m, 1m) }\n";
    snap(host, &[
        // (1, 1) to (3, 1) of `b` is (9, 1) to (9, 3); its left is −x.
        ("wall x on upper along polyline((1m, 1m), (3m, 1m)) { height: 1m, datum: b }", (8.8, 1., 3.), (9., 3., 4.)),
        ("wall x on b along polyline((1m, 1m), (3m, 1m)) { height: 1m }", (8.8, 1., 1.), (9., 3., 2.)),
        // Points of a block are where they are.
        ("wall x on b from b.sw to b.se { height: 1m }", (9.8, 0., 1.), (10., 4., 2.)),
        ("wall x on b along b.bounds.edge(east) { height: 1m }", (6., 3.8, 1.), (10., 4., 2.)),
    ]);
}

#[test]
fn a_span_that_misses() {
    let x = |rest: &str| format!("{SHELL}wall x on ground {rest} {{ height: 1m }}\n");
    refused(&x("from shell.south.inside to shell.east.inside at center"), codes::E_SPAN_MISS);
    refused(&x("from shell.south.inside to shell.north.inside along rect(1m, 1m)"), codes::E_PARAM_BOTH);
}

#[test]
fn from_one_elevation_to_another() {
    snap("", &[
        // 3 m up, 30 cm forward for each 20 cm.
        ("stair x from ground to upper at (2m, 1m)", (1.5, 1., 0.), (2.5, 5.5, 3.)),
        ("stair x from ground to upper at (2m, 1m) facing east", (2., 0.5, 0.), (6.5, 1.5, 3.)),
        ("stair x from ground + 1m to upper at (2m, 1m) { pin: top }", (1.5, -2., 1.), (2.5, 1., 3.)),
    ]);
}

// ---- on ----

#[test]
fn on_a_sloped_face() {
    // It rises 3 in 4 toward +x; the upper plane starts 30 cm up. The face is seen from above with +x up, so its left end is
    // the north one. Up the slope is (0.8, 0, 0.6) and out of it (−0.6, 0, 0.8).
    let host = "roof r on ground { outline: rect(4m, 4m), shape: shed, rise: 0.75, thickness: 30cm }\n";
    let x = |rest: &str| format!("box x on r.slope at {rest} {{ size: (1m, 1m, 1m) }}");
    for (at, low, high) in [
        ("(1m, 2m)", (1., 2., 1.5), (2.4, 3., 2.9)),
        ("(1m, 50%)", (1.4, 2., 1.8), (2.8, 3., 3.2)),
        // Half way up when it does not say.
        ("1m", (1.4, 2., 1.8), (2.8, 3., 3.2)),
    ] {
        assert_bounds(&good(&format!("{host}{}\n", x(at))), "x", low, high);
    }
    // The front of a box that is tilted by a right angle looks up. For someone above it whose up is the box's own, which now
    // is −y, its left end is at x = 14.
    let host = "box b on ground at (10m, 20m) { size: (4m, 1m, 3m), tilt: 90deg }\n";
    snap(host, &[(
        "box x on b.front at (1m, 2m) { size: (1m, 50cm, 20cm) }",
        (12., 17.5, 1.),
        (13., 18., 1.2),
    )]);
}

#[test]
fn on_an_upright_face_is_refused() {
    let (s, m) = read(&format!("{SHELL}box x on shell.south {{ size: (1m, 1m, 1m) }}\n"));
    assert_eq!(m.diags.len(), 1, "{}", s.told(&m));
    assert_eq!(m.diags[0].code, codes::E_RELATION, "{}", s.told(&m));
    assert_eq!(info(&m, "x").state, InstState::Blocked);
    assert_eq!(info(&m, "shell").state, InstState::Evaluated);
}

#[test]
fn on_the_top_face_is_on_the_block() {
    let host = "box b on ground at (10m, 20m) { size: (4m, 3m, 1m) }\n";
    snap(host, &[
        ("box x on b.top_face { size: (1m, 1m, 1m) }", (11.5, 21., 1.), (12.5, 22., 2.)),
        ("box x on b at (0m, 0m) { size: (1m, 1m, 1m) }", (10., 20., 1.), (11., 21., 2.)),
    ]);
}

// ---- Anchors ----

/// The anchors of an outline that is not a rectangle, by label, by compass word and by number.
#[test]
fn faces_by_name() {
    let host = "extrude e on ground { profile: poly((0m, 0m), (4m, 0m), (4m, 3m), (2m, 5m), (0m, 3m)), height: 1m }\n";
    let x = |f: &str| format!("box x against e.{f} at left(1m) {{ size: (1m, 50cm, 20cm) }}");
    snap(host, &[
        (&x("south"), (1., -0.5, 0.), (2., 0., 0.2)),
        (&x("east"), (4., 1., 0.), (4.5, 2., 0.2)),
        (&x("west"), (-0.5, 1., 0.), (0., 2., 0.2)),
    ]);
    // Both sides of the gable are 45 degrees away from north, and nothing else looks there.
    let said = refused(&format!("{host}{}\n", x("north")), codes::E_ANCHOR);
    assert!(said.contains("south") || said.contains("e0"), "{said}");
    let (s, m) = read(&format!("{host}{}\n", x("e1")));
    let found: Vec<_> = m.diags.iter().map(|d| d.code).collect();
    assert_eq!(found, [codes::W_EDGE_INDEX], "{}", s.told(&m));
    assert_bounds(&m, "x", (4., 1., 0.), (4.5, 2., 0.2));
}

/// "`drive_wall.west` on a wall drawn from south to north is the face that looks west whichever way the path was drawn, and
/// its `.inside` is the other."
#[test]
fn compass_words_on_an_open_path() {
    let x = |f: &str| format!("box x against w.{f} {{ size: (1m, 50cm, 20cm) }}");
    let north = "wall w on ground from (0m, 0m) to (0m, 5m) { height: 1m }\n";
    snap(north, &[
        (&x("west"), (-0.7, 2., 0.), (-0.2, 3., 0.2)),
        (&x("east"), (0., 2., 0.), (0.5, 3., 0.2)),
        (&x("right"), (0., 2., 0.), (0.5, 3., 0.2)),
        (&x("left"), (-0.7, 2., 0.), (-0.2, 3., 0.2)),
        (&x("west.inside"), (0., 2., 0.), (0.5, 3., 0.2)),
    ]);
    // Drawn from north to south it lies on the other side of its line; the words still mean where the faces look.
    let south = "wall w on ground from (0m, 5m) to (0m, 0m) { height: 1m }\n";
    snap(south, &[
        (&x("west"), (-0.5, 2., 0.), (0., 3., 0.2)),
        (&x("east"), (0.2, 2., 0.), (0.7, 3., 0.2)),
    ]);
}

#[test]
fn labels_of_the_author() {
    let host = "wall w on ground along polyline(quay: (0m, 0m), (6m, 0m), yard: (6m, 4m)) { height: 1m }\n";
    let (s, m) = read(&format!("{host}box x against w.quay at left(1m) {{ size: (1m, 50cm, 20cm) }}\n"));
    if m.diags.is_empty() {
        assert_bounds(&m, "x", (1., -0.5, 0.), (2., 0., 0.2));
    } else {
        panic!("{}", s.told(&m));
    }
}

#[test]
fn points_of_an_outline() {
    let mark = |p: &str| format!("box x at {p} {{ size: (10cm, 10cm, 10cm) }}");
    let at = |x: f64, y: f64| ((x, y, 0.), (x + 0.1, y + 0.1, 0.1));
    let rows = [
        ("shell.sw", 0., 0.),
        ("shell.se", 10., 0.),
        ("shell.ne", 10., 8.),
        ("shell.nw", 0., 8.),
        ("shell.center", 5., 4.),
        ("shell.south.start", 0., 0.),
        ("shell.south.end", 10., 0.),
        ("shell.north.start", 10., 8.),
        ("shell.west.end", 0., 0.),
        ("shell.sw + (1m, 2m)", 1., 2.),
        ("shell.at(3m, 1m)", 3., 1.),
    ];
    // Of a block that is mirrored with its group: `mark` boxes grow the other way, so only the plain rows are of use here.
    for (p, x, y) in rows {
        let (low, high) = at(x, y);
        assert_bounds(&good(&format!("{SHELL}{}\n", mark(p))), "x", low, high);
    }
    let open = "wall w on ground along polyline((1m, 1m), (4m, 1m), (4m, 6m)) { height: 1m }\n";
    for (p, x, y) in [("w.start", 1., 1.), ("w.end", 4., 6.)] {
        let (low, high) = at(x, y);
        assert_bounds(&good(&format!("{open}{}\n", mark(p))), "x", low, high);
    }
}

/// "If the word fits no face or more than one, `E-ANCHOR` lists the candidates."
#[test]
fn a_name_that_is_no_face() {
    let said = refused(&format!("{SHELL}box x against shell.porch {{ size: (1m, 1m, 1m) }}\n"), codes::E_ANCHOR);
    for face in ["south", "east", "north", "west"] {
        assert!(said.contains(face), "{said}");
    }
    let bent = "wall w on ground along polyline((0m, 0m), (4m, 0m), (4m, 2m), (8m, 2m)) { height: 1m }\n";
    let said = refused(&format!("{bent}box x against w.south {{ size: (1m, 1m, 1m) }}\n"), codes::E_ANCHOR);
    assert!(said.contains("e0") && said.contains("e2"), "{said}");
}

// ---- Mirrors (4.2 rule 3) ----

/// "If the guest is under a mirror its host is not under, … `E-MIRROR-HOST`." The other way round "needs no rule".
#[test]
fn a_guest_and_its_host_under_different_mirrors() {
    let guest = "window x in shell.south at left(1m) { width: 1m, height: 1m, sill: 1m }";
    refused(&format!("{SHELL}group g {{\nmirror: x\n{guest}\n}}\n"), codes::E_MIRROR_HOST);
    // The shell now covers x from −10 to 0, and its south face is an ordinary one: its left end is the west one.
    let m = good(&format!(
        "group g {{\nmirror: x\n{SHELL}}}\nwindow w in g.shell.south at left(1m) {{ width: 1m, height: 1m, sill: 1m }}\n"
    ));
    assert_bounds(&m, "w", (-9., 0., 1.), (-8., 0.1, 2.));
}

// ---- What the model says ----

#[test]
fn relations_name_what_a_block_is_placed_by() {
    let m = good(&format!(
        "{SHELL}box a on ground against shell.south {{ size: (1m, 1m, 1m) }}\n\
         window b in shell.north {{ width: 1m, height: 1m, sill: 1m }}\nbox c on a {{ size: (50cm, 50cm, 50cm) }}\n"
    ));
    let of = |who: &str| -> Vec<_> {
        let found = m.relations.iter().filter(|r| r.subject == inst(&m, who));
        found.map(|r| (r.kind, r.object)).collect()
    };
    assert!(of("a").contains(&(RelationKind::Against, inst(&m, "shell"))));
    assert_eq!(of("b"), [(RelationKind::In, inst(&m, "shell"))]);
    assert_eq!(of("c"), [(RelationKind::On, inst(&m, "a"))]);
}

/// A path whose points are all of the world has its outside on the right of travel in the world too. In a mirrored group the
/// same words have to make the mirror image, whether the points are named one by one, come with a block, or make a wing.
#[test]
fn paths_of_the_world_in_a_mirror() {
    let host = "box b at (10m, 20m) { size: (4m, 3m, 1m) }\n";
    let x = |path: &str| format!("wall x on ground along {path} {{ height: 50cm }}");
    let rows: [(&str, P, P); 5] = [
        ("polyline(b.sw, b.se)", (10., 20., 0.), (14., 20.2, 0.5)),
        ("polyline(b.se, b.sw)", (10., 19.8, 0.), (14., 20., 0.5)),
        ("polyline(b.se, b.ne, b.nw)", (10., 20., 0.), (14., 23., 0.5)),
        ("b.bounds.edge(north)", (10., 22.8, 0.), (14., 23., 0.5)),
        ("wing(b.back, left(50cm), 2m, 1m)", (10.5, 19., 0.), (12.5, 20., 0.5)),
    ];
    for (path, low, high) in rows {
        snap(host, &[(&x(path), low, high)]);
    }
}

// ---- What the faces of a wall say of themselves ----

/// The cells of the row that `probe` makes of its parameters.
fn shown(text: &str, cells: &[&str]) -> Vec<Value> {
    let m = good(text);
    let row = &m.presentations[&inst(&m, "q")].row;
    let cell = |c: &&str| row.iter().find(|(n, _)| &**n == *c).unwrap_or_else(|| panic!("no {c} in {row:?}")).1.clone();
    cells.iter().map(cell).collect()
}

/// "Origin at the bottom-left corner as seen from outside, x running left to right, y up the face, z out toward the viewer."
/// "An inside face runs between the inside corners of the path's own vertices."
#[test]
fn the_faces_of_a_ring() {
    let (e, w, n, s) = ((1., 0., 0.), (-1., 0., 0.), (0., 1., 0.), (0., -1., 0.));
    for (face, origin, right, out, width) in [
        ("south", (0., 0., 3.), e, s, 10.),
        ("east", (10., 0., 3.), n, e, 8.),
        ("north", (10., 8., 3.), w, n, 10.),
        ("west", (0., 8., 3.), s, w, 8.),
        ("south.inside", (9.8, 0.2, 3.), w, n, 9.6),
        ("east.inside", (9.8, 7.8, 3.), s, w, 7.6),
        ("north.inside", (0.2, 7.8, 3.), e, s, 9.6),
        ("west.inside", (0.2, 0.2, 3.), n, e, 7.6),
    ] {
        let shell = SHELL.replace("on ground", "on upper").replace("height: 3m", "height: 2.5m");
        let text = format!("{shell}probe q at (50m, 50m) {{ face: shell.{face} }}\n");
        let found = shown(&text, &["origin", "right", "up", "out", "extent"]);
        for (got, want) in found.iter().zip([origin, right, (0., 0., 1.), out, (width, 2.5, 0.)]) {
            assert!(matches!(got, Value::Vec(v, _) if near(*v, want)), "{face}: {found:?}");
        }
    }
}

#[test]
fn members_of_a_face() {
    for (e, want) in [
        ("shell.south.width", 10.0),
        ("shell.south.inside.width", 9.6),
        ("shell.east.height", 3.0),
        ("shell.south.thickness", 0.2),
        ("shell.south.inside.thickness", 0.2),
        ("shell.height", 3.0),
    ] {
        let found = shown(&format!("{SHELL}probe q at (50m, 50m) {{ length: {e} }}\n"), &["length"]);
        assert!(matches!(found[0], Value::Length(x) if (x - want).abs() < 1e-9), "{e}: {found:?}");
    }
}

/// The two rows of a face of an outline: the depth behind it is that to the edge that runs back.
#[test]
fn an_extrusion_hosts_through_to_its_other_side() {
    let host = "extrude e on ground { profile: rect(4m, 50cm), height: 3m }\n";
    snap(host, &[(
        "window x in e.south at left(1m) { width: 1m, height: 1m, sill: 1m }",
        (1., 0., 1.),
        (2., 0.1, 2.),
    )]);
    let found = shown(&format!("{host}probe q at (50m, 50m) {{ length: e.south.thickness }}\n"), &["length"]);
    assert!(matches!(found[0], Value::Length(x) if (x - 0.5).abs() < 1e-9), "{found:?}");
}

/// "With `height: full` it runs from the floor through the whole … height of its host"; "`head`" in place of a height.
#[test]
fn heights_of_what_hangs_in_a_face() {
    let host = "wall high on upper from (0m, 0m) to (5m, 0m) { height: 2m }\n";
    snap(host, &[
        ("window x in high.right at 2.5m { width: 1m, sill: 50cm, head: upper + 1.5m }", (2., 0., 3.5), (3., 0.1, 4.5)),
        ("window x in high.right at (center, 25%) { width: 1m, height: 50cm }", (2., 0., 3.25), (3., 0.1, 3.75)),
        ("window x in high.right { width: 1m, height: 50cm, sill: 0m }", (2., 0., 3.), (3., 0.1, 3.5)),
    ]);
    let upside = format!("{host}window x in high.right {{ width: 1m, sill: 1.5m, head: 1m }}\n");
    refused(&upside, codes::E_RANGE);
}

// ---- What does not go together ----

#[test]
fn clauses_that_exclude_each_other() {
    let line = "from (0m, 0m) to (5m, 0m)";
    for (text, code) in [
        // A kind that follows a path has no heading and no `at` of its own.
        (format!("wall x on ground {line} facing east {{ height: 1m }}"), codes::E_PARAM_BOTH),
        (format!("wall x on ground {line} rotated 5deg {{ height: 1m }}"), codes::E_PARAM_BOTH),
        (format!("wall x on ground {line} at (1m, 1m) {{ height: 1m }}"), codes::E_RELATION),
        ("wall x on ground from (0m, 0m) { height: 1m }".into(), codes::E_TYPE),
        ("wall x on ground from shell.south.inside to (3m, 4m) at left(1m) { height: 1m }".into(), codes::E_PARAM_BOTH),
        ("window x in shell.south facing east { width: 1m, height: 1m, sill: 1m }".into(), codes::E_RELATION),
        ("box x against shell.south { size: (1m, 1m, 1m), datum: b }".into(), codes::E_RELATION),
        // The guest runs out of the bay lines, or the span starts beside its face.
        ("wall x from shell.south.inside to shell.north.inside at 20m { height: 1m }".into(), codes::E_SPAN_MISS),
    ] {
        let place = format!("{SHELL}box b at (20m, 0m) {{ size: (1m, 1m, 1m) }}\n");
        refused(&format!("{place}{text}\n"), code);
    }
}

/// "On an outline that carries no labels its fix writes labels into the path."
#[test]
fn the_fix_names_the_edges() {
    let text = "wall w on ground along polyline((0m, 0m), (4m, 0m), (4m, 2m), (8m, 2m)) { height: 1m }\n\
                box x against w.south { size: (1m, 50cm, 20cm) }\n";
    let (mut s, m) = read(text);
    let d = m.diags.iter().find(|d| d.code == codes::E_ANCHOR).unwrap();
    // Two of the edges look south and one looks east.
    for name in ["south_a", "east", "south_b"] {
        assert!(d.fixes[0].title.contains(name), "{}", d.fixes[0].title);
    }
    let ops = d.fixes[0].ops.clone();
    s.edit(ops);
    s.set("x", "against", Some("{w}.south_b"));
    let m = s.check_scratch();
    assert!(m.diags.iter().all(|d| d.code != codes::E_ANCHOR), "{}", s.told(&m));
    assert_bounds(&m, "x", (5.5, 1.5, 0.), (6.5, 2., 0.2));
}

/// Moving a host moves what hangs in it and stands against it, and what stands on that; nothing is left behind.
#[test]
fn guests_go_with_their_host() {
    let text = format!(
        "{LEVELS}group g at (0m, 0m) {{\n{SHELL}window w in shell.east at left(1m) {{ width: 1m, height: 1m, sill: 1m }}\n\
         box a against shell.east at left(3m) {{ size: (1m, 50cm, 1m) }}\nbox c on a {{ size: (20cm, 20cm, 20cm) }}\n}}\n"
    );
    let mut s = Site::with(house(), &text);
    s.model();
    for (key, value) in [("at", "(5m, 7m)"), ("rotated", "90deg"), ("mirror", "x"), ("base", "1m")] {
        s.set("g", key, Some(value));
        s.check_scratch();
    }
    s.set("g", "mirror", None);
    s.set("g", "base", None);
    let m = s.check_scratch();
    // (x, y) is (5 − y, 7 + x) now.
    assert_bounds(&m, "g.w", (3., 16.9, 1.), (4., 17., 2.));
    assert_bounds(&m, "g.a", (1., 17., 0.), (2., 17.5, 1.));
    assert_bounds(&m, "g.c", (1.4, 17.15, 1.), (1.6, 17.35, 1.2));
    s.set("shell", "along", Some("rect(4m, 8m)"));
    let m = s.check_scratch();
    assert_bounds(&m, "g.a", (1., 11., 0.), (2., 11.5, 1.));
}
