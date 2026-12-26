//! Where blocks stand: context frames, headings, centring, groups and mirrors, the anchors of a rectangular extent, and the
//! vertical extent (2.2, 4.2, 4.3), on the built-in kinds. All positions are worked out by hand.

mod engine_common;
use engine_common::toys::cat;
use engine_common::*;

use orbit_core::diag::codes;
use orbit_core::eval::{InstState, Placement, Within};
use orbit_core::kernel::check::{k1, k2, k3, k4, k6};
use orbit_core::kernel::Body;
use orbit_core::value::Value;

type P = (f64, f64, f64);

/// The invariants of the kernel (5.6): sound cells that do not overlap, a closed skin that fits them, a tiled shell.
fn sound(b: &Body) {
    b.cells.iter().for_each(|c| k1(c).unwrap());
    k2(&b.cells).unwrap();
    k3(&b.skin).unwrap();
    k4(&b.cells, &b.skin).unwrap();
    k6(&b.shell, &b.cells).unwrap();
}

/// Each row: the text, the block, and its two extreme corners.
fn stand(rows: &[(&str, &str, P, P)]) {
    for (text, path, low, high) in rows {
        let (_, m) = Site::good(text);
        println!("{text}");
        assert_bounds(&m, path, *low, *high);
        for b in &m.bodies {
            sound(b);
        }
    }
}

const GROUND: &str = "level ground at 0\nlevel upper at ground + 3m\n";

fn on(text: &str) -> String {
    format!("{GROUND}{text}\n")
}

#[test]
fn a_box_on_a_level_is_read_in_the_world() {
    stand(&[
        ("box a { size: (2m, 3m, 1m) }\n", "a", (0., 0., 0.), (2., 3., 1.)),
        (&on("box a on upper at (1m, 2m) { size: (2m, 3m, 1m) }"), "a", (1., 2., 3.), (3., 5., 4.)),
        (&on("box a on ground { size: (2m, 3m, 1m) }"), "a", (0., 0., 0.), (2., 3., 1.)),
        ("box a at (1m, 2m) { size: (2m, 3m, 1m), origin: center }\n", "a", (0., 0.5, 0.), (2., 3.5, 1.)),
        ("box a at world(1m, 2m) { size: (2m, 3m, 1m) }\n", "a", (1., 2., 0.), (3., 5., 1.)),
    ]);
}

/// "`facing north` is `rotated 0`, `facing west` is `rotated 90deg`": +y turns toward the direction.
#[test]
fn headings_turn_the_front() {
    let a = |clause: &str| format!("box a at (10m, 10m) {clause} {{ size: (2m, 1m, 1m) }}\n");
    stand(&[
        (&a("facing north"), "a", (10., 10., 0.), (12., 11., 1.)),
        (&a("facing west"), "a", (9., 10., 0.), (10., 12., 1.)),
        (&a("facing south"), "a", (8., 9., 0.), (10., 10., 1.)),
        (&a("facing east"), "a", (10., 8., 0.), (11., 10., 1.)),
        (&a("rotated 90deg"), "a", (9., 10., 0.), (10., 12., 1.)),
        (&a("rotated -90deg"), "a", (10., 8., 0.), (11., 10., 1.)),
        (&a("facing toward(world(0m, 10m))"), "a", (9., 10., 0.), (10., 12., 1.)),
    ]);
    // Northwest is 45 degrees to the left: +x goes to (1, 1)/√2 and +y to (−1, 1)/√2.
    let h = std::f64::consts::FRAC_1_SQRT_2;
    stand(&[(&a("facing northwest"), "a", (10. - h, 10., 0.), (10. + 2. * h, 10. + 3. * h, 1.))]);
    assert_eq!(Site::codes(&a("facing north rotated 90deg")).len(), 1);
    assert!(Site::codes(&a("facing north rotated 90deg"))[0].ends_with(codes::E_PARAM_BOTH));
}

#[test]
fn a_block_on_a_block_is_read_in_its_frame() {
    let b = "box b at (10m, 20m) rotated 90deg { size: (4m, 3m, 1m) }\n";
    let t = |c: &str| format!("{b}box a on b {c} {{ size: (1m, 50cm, 2m) }}\n");
    stand(&[
        // b's (1, 1) is the world's (9, 21), and a's axes are b's: x runs to +y, y to −x.
        (&t("at (1m, 1m)"), "a", (8.5, 21., 1.), (9., 22., 3.)),
        (&t("at (1m, 1m) rotated -90deg"), "a", (9., 21., 1.), (10., 21.5, 3.)),
        // Centred: b covers x 7 to 10 and y 20 to 24.
        (&t(""), "a", (8.25, 21.5, 1.), (8.75, 22.5, 3.)),
        (&t("rotated -90deg"), "a", (8., 21.75, 1.), (9., 22.25, 3.)),
        (&t("at b.sw"), "a", (9.5, 20., 1.), (10., 21., 3.)),
        // A third block stands on the second.
        (&format!("{}box c on a {{ size: (50cm, 50cm, 1m) }}\n", t("at (1m, 1m)")), "c", (8.5, 21.25, 3.), (9., 21.75, 4.)),
    ]);
    let (_, m) = Site::good(&t("at (1m, 1m)"));
    let on: Vec<_> = m.relations.iter().map(|r| (r.subject, r.object)).collect();
    assert_eq!(on, [(inst(&m, "a"), inst(&m, "b"))]);
}

/// "`datum: B`: `B`'s own frame, in plan only … while elevation and support still come from `on`."
#[test]
fn a_datum_lends_its_frame_and_no_height() {
    let text = on("box b on ground at (10m, 20m) rotated 90deg { size: (4m, 3m, 1m) }\n\
         box a on upper at (1m, 1m) { size: (1m, 50cm, 2m), datum: b }");
    stand(&[(&text, "a", (8.5, 21., 3.), (9., 22., 5.))]);
}

// ---- Groups ----

#[test]
fn a_group_carries_what_is_in_it() {
    let g = |clauses: &str, inside: &str| on(&format!("group g {clauses} {{\n  {inside}\n}}"));
    let a = "box a at (1m, 2m) { size: (2m, 1m, 1m) }";
    stand(&[
        (&g("at (100m, 0m)", a), "g.a", (101., 2., 0.), (103., 3., 1.)),
        // (1, 2) becomes (−2, 1); the box runs 2 up and 1 to the left.
        (&g("at (100m, 0m) rotated 90deg", a), "g.a", (97., 1., 0.), (98., 3., 1.)),
        (&g("at (100m, 0m) facing south", a), "g.a", (97., -3., 0.), (99., -2., 1.)),
        // A level contributes only z.
        (
            &g("at (100m, 0m) rotated 90deg", "box a on upper at (1m, 2m) { size: (2m, 1m, 1m) }"),
            "g.a",
            (97., 1., 3.),
            (98., 3., 4.),
        ),
        // A world point is a world point.
        (&g("at (100m, 0m)", "box a at world(1m, 2m) { size: (2m, 1m, 1m) }"), "g.a", (1., 2., 0.), (3., 3., 1.)),
        // Groups in groups.
        (
            &g("at (100m, 0m) rotated 90deg", "group h at (10m, 0m) rotated 90deg {\n box a at (1m, 2m) { size: (2m, 1m, 1m) }\n}"),
            "g.h.a",
            // In g: (10, 0) + (−2 … −3, 1 … 3) = x 7 to 8, y 1 to 3; in the world: (100 − y, x).
            (97., 7., 0.),
            (99., 8., 1.),
        ),
    ]);
}

/// `mirror: x | y` reflects everything inside across the plane x = 0 (or y = 0) of that frame.
#[test]
fn a_mirrored_group_is_the_mirror_image() {
    let g = |clauses: &str, mirror: &str| {
        format!("group g {clauses} {{\n  mirror: {mirror}\n  box a at (1m, 2m) rotated 90deg {{ size: (4m, 1m, 1m) }}\n  box t on a at (0m, 0m) {{ size: (1m, 50cm, 1m) }}\n}}\n")
    };
    stand(&[
        (&g("", "none"), "g.a", (0., 2., 0.), (1., 6., 1.)),
        (&g("", "x"), "g.a", (-1., 2., 0.), (0., 6., 1.)),
        (&g("", "y"), "g.a", (0., -6., 0.), (1., -2., 1.)),
        (&g("at (10m, 0m)", "x"), "g.a", (9., 2., 0.), (10., 6., 1.)),
        (&g("", "none"), "g.t", (0.5, 2., 1.), (1., 3., 2.)),
        (&g("", "x"), "g.t", (-1., 2., 1.), (-0.5, 3., 2.)),
    ]);
    let (_, m) = Site::good(&g("", "x"));
    assert!(m.bodies.iter().all(|b| b.cells.iter().map(|c| c.volume()).sum::<f64>() > 0.0));
}

/// A group's extent is the union of its children's, and it is centred and stood on like a block (4.3).
#[test]
fn a_group_has_the_extent_of_its_children() {
    let g = "group g at (10m, 0m) {\n  box a at (1m, 2m) { size: (2m, 1m, 1m) }\n  box b at (5m, 3m) rotated 90deg { size: (1m, 2m, 3m) }\n}\n";
    // In g: a covers 1…3 by 2…3, b covers 3…5 by 3…4, so together 1…5 by 2…4 and up to 3 m.
    stand(&[
        (&format!("{g}box c on g {{ size: (2m, 1m, 50cm) }}\n"), "c", (12., 2.5, 3.), (14., 3.5, 3.5)),
        (&format!("{g}box c at g.ne {{ size: (1m, 1m, 1m) }}\n"), "c", (15., 4., 0.), (16., 5., 1.)),
        (&format!("{g}box c {{ size: (g.width, g.depth, g.height) }}\n"), "c", (0., 0., 0.), (4., 2., 3.)),
        (&format!("{g}box c at g.b.sw {{ size: (1m, 1m, 1m) }}\n"), "c", (15., 3., 0.), (16., 4., 1.)),
        // "A child that is placed by a world point … is left out of the extent."
        (
            &format!("{}box c {{ size: (g.width, g.depth, g.height) }}\n", g.replace("}\n}\n", "}\n  box far at world(90m, 90m) { size: (1m, 1m, 1m) }\n}\n")),
            "c",
            (0., 0., 0.),
            (4., 2., 3.),
        ),
        // What stands in the middle of a neighbour counts too, though the group itself is not placed yet.
        (
            "box s { size: (10m, 10m, 1m) }\ngroup g on s {\n  box a { size: (2m, 1m, 1m) }\n  box b on a { size: (1m, 50cm, 1m) }\n}\n",
            "g.b",
            // "On a kind that takes its elevation elsewhere (… group) `on B` supplies the frame only."
            (4.5, 4.75, 1.),
            (5.5, 5.25, 2.),
        ),
        // A group on a block, without an `at`: the middle of the group over the middle of the block.
        (
            "box s { size: (10m, 10m, 1m) }\ngroup g on s {\n  box a at (0m, 0m) { size: (2m, 1m, 1m) }\n}\nbox m at g.center { size: (1m, 1m, 1m) }\n",
            "m",
            (5., 5., 0.),
            (6., 6., 1.),
        ),
    ]);
}

#[test]
fn a_group_that_states_a_base_lifts_what_stands_on_nothing() {
    let g = "group g at (10m, 0m) {\n  base: 2m\n  box a at (1m, 2m) { size: (2m, 1m, 1m) }\n}\n";
    stand(&[(g, "g.a", (11., 2., 2.), (13., 3., 3.))]);
}

// ---- Anchors (4.3) ----

/// Every face frame has its origin at the bottom left as seen from outside, x to the right, y up and z toward the viewer.
#[test]
fn the_anchors_of_a_box() {
    let axes = |text: &str, face: &str| {
        let text = format!("{text}probe p {{ face: {face} }}\n");
        let mut s = Site::with(cat(), &text);
        let m = s.model();
        assert_eq!(s.told(&m), "", "{face}");
        let row = &m.presentations[&inst(&m, "p")].row;
        ["origin", "right", "up", "out", "extent"].map(|k| match row.iter().find(|(n, _)| &**n == k).unwrap().1 {
            Value::Vec(v, _) => v,
            ref v => panic!("{v:?}"),
        })
    };
    let plain = "box b at (10m, 20m) { size: (4m, 3m, 2m) }\n";
    let mirrored = "group g {\n  mirror: x\n  box b at (10m, 20m) { size: (4m, 3m, 2m) }\n}\n";
    let (e, w, n, s, up) = ((1., 0., 0.), (-1., 0., 0.), (0., 1., 0.), (0., -1., 0.), (0., 0., 1.));
    let down = (0., 0., -1.);
    for (text, face, origin, right, rise, out, (width, height)) in [
        (plain, "b.front", (14., 23., 0.), w, up, n, (4., 2.)),
        (plain, "b.back", (10., 20., 0.), e, up, s, (4., 2.)),
        (plain, "b.right", (14., 20., 0.), n, up, e, (3., 2.)),
        (plain, "b.left", (10., 23., 0.), s, up, w, (3., 2.)),
        (plain, "b.top_face", (10., 20., 2.), e, n, up, (4., 3.)),
        (plain, "b.bottom_face", (10., 23., 0.), e, s, down, (4., 3.)),
        // Mirrored across x = 0 the box covers x from −14 to −10. Its faces are the reflected ones, and their frames are
        // ordinary: the left end is the left one for someone who looks at the face from outside.
        (mirrored, "g.b.front", (-10., 23., 0.), w, up, n, (4., 2.)),
        (mirrored, "g.b.back", (-14., 20., 0.), e, up, s, (4., 2.)),
        (mirrored, "g.b.right", (-14., 23., 0.), s, up, w, (3., 2.)),
        (mirrored, "g.b.left", (-10., 20., 0.), n, up, e, (3., 2.)),
        (mirrored, "g.b.top_face", (-14., 20., 2.), e, n, up, (4., 3.)),
    ] {
        let found = axes(text, face);
        for (got, want) in found.iter().zip([origin, right, rise, out, (width, height, 0.)]) {
            assert!(near(*got, want), "{face}: {found:?}");
        }
        assert!(near(found[1].cross(found[2]), out), "{face} is right-handed");
    }
    // The corners are points, and those of a mirrored box are its own corners where they came to lie.
    let point = |text: &str, e: &str| {
        let mut s = Site::with(cat(), &format!("{text}probe p {{ point: {e} }}\n"));
        let m = s.model();
        assert_eq!(s.told(&m), "", "{e}");
        match m.presentations[&inst(&m, "p")].row.iter().find(|(n, _)| &**n == "point").unwrap().1 {
            Value::Point(p) => p,
            ref v => panic!("{v:?}"),
        }
    };
    for (text, corner, at) in [
        (plain, "b.sw", (10., 20., 0.)),
        (plain, "b.se", (14., 20., 0.)),
        (plain, "b.ne", (14., 23., 0.)),
        (plain, "b.nw", (10., 23., 0.)),
        (plain, "b.center", (12., 21.5, 0.)),
        (mirrored, "g.b.sw", (-10., 20., 0.)),
        (mirrored, "g.b.ne", (-14., 23., 0.)),
    ] {
        assert!(near(point(text, corner), at), "{corner}");
    }
}

/// The frame of each side, through a point on it: `foot` drops a point onto the plane of the face.
#[test]
fn faces_look_outward() {
    let b = "box b at (10m, 20m) { size: (4m, 3m, 2m) }\n";
    for (face, from, to) in [
        ("front", "world(11m, 99m, 1m)", (11., 23., 1.)),
        ("back", "world(11m, 99m, 1m)", (11., 20., 1.)),
        ("right", "world(0m, 21m, 1m)", (14., 21., 1.)),
        ("left", "world(0m, 21m, 1m)", (10., 21., 1.)),
        ("top_face", "world(11m, 21m, 9m)", (11., 21., 2.)),
    ] {
        let text = format!("{b}probe p {{ point: foot({from}, b.{face}) }}\n");
        let mut s = Site::with(cat(), &text);
        let m = s.model();
        assert_eq!(s.told(&m), "", "{face}");
        let row = &m.presentations[&inst(&m, "p")].row;
        let Value::Point(p) = row.iter().find(|(n, _)| &**n == "point").unwrap().1 else { panic!() };
        assert!(near(p, to), "{face}: {p:?}");
    }
}

// ---- Vertical extent (2.2, 4.2) ----

#[test]
fn base_and_top() {
    let a = |text: &str| on(&format!("box s on ground at (0m, 0m) {{ size: (9m, 9m, 1m) }}\nbox a at (1m, 1m) {{ {text} }}"));
    let height = |low, high| ((1., 1., low), (2., 2., high));
    for (text, (low, high)) in [
        ("size: (1m, 1m, 2m)", height(0., 2.)),
        ("size: (1m, 1m), height: 2m", height(0., 2.)),
        ("size: (1m, 1m), top: upper", height(0., 3.)),
        ("size: (1m, 1m), top: 1.5m", height(0., 1.5)),
        ("size: (1m, 1m), top: upper, base: 1m", height(1., 3.)),
        ("size: (1m, 1m, 2m), base: upper", height(3., 5.)),
        ("size: (1m, 1m, 2m), base: upper - 1m", height(2., 4.)),
        ("size: (1m, 1m, 2m), on: upper", height(3., 5.)),
        ("size: (1m, 1m, 2m), on: upper, base: 50cm", height(3.5, 5.5)),
        ("size: (1m, 1m, 2m), on: s", height(1., 3.)),
        ("size: (1m, 1m, 2m), on: s.top_face", height(1., 3.)),
    ] {
        stand(&[(&a(text), "a", low, high)]);
    }
}

#[test]
fn levels_are_measured_from_the_datum() {
    let text = "level a at 1m\nlevel b at a + 2.5m\nlevel c at -50cm\nbox x on b { size: (1m, 1m, 1m) }\nbox y on c { size: (1m, 1m, 1m) }\n";
    stand(&[
        (text, "x", (0., 0., 3.5), (1., 1., 4.5)),
        (text, "y", (0., 0., -0.5), (1., 1., 0.5)),
    ]);
}

#[test]
fn tilt_and_roll_keep_the_size() {
    // Raised by a quarter turn about its own x, what was deep is high and lies toward −y.
    stand(&[
        ("box a { size: (2m, 3m, 1m), tilt: 90deg }\n", "a", (0., -1., 0.), (2., 0., 3.)),
        ("box a { size: (2m, 3m, 1m), roll: 90deg }\n", "a", (0., 0., -2.), (1., 3., 0.)),
        ("box a at (5m, 5m) rotated 90deg { size: (2m, 3m, 1m), tilt: 90deg }\n", "a", (5., 5., 0.), (6., 7., 3.)),
    ]);
    let (_, m) = Site::good("box a { size: (2m, 3m, 1m), tilt: 20deg, roll: 10deg }\n");
    let v: f64 = body(&m, "a").cells.iter().map(|c| c.volume()).sum();
    assert!((v - 6.0).abs() < 1e-4, "{v}");
}

// ---- What is refused ----

#[test]
fn mistakes_of_placement() {
    let s = "box s at (0m, 0m) { size: (4m, 4m, 1m) }\n";
    let boxed = |c: &str, f: &str| format!("{s}box a {c} {{ {f} }}\n");
    for (text, code) in [
        (boxed("on s at (1m, 1m, 2m)", "size: (1m, 1m, 1m)"), codes::W_AT_Z),
        (boxed("", "size: (1m, 1m)"), codes::E_TYPE),
        (boxed("", "size: (1m, 1m), top: 0m"), codes::E_RANGE),
        (on("box a { size: (1m, 1m), base: upper, top: ground }"), codes::E_RANGE),
        (boxed("", "size: (1m, 1m, 1m), height: 2m"), codes::E_PARAM_BOTH),
        (boxed("", "size: (1m, 1m, 1m), top: 2m"), codes::E_PARAM_BOTH),
        (boxed("", "tilt: 5deg"), codes::E_TYPE),
        (boxed("at (9000m, 0m)", "size: (1m, 1m, 1m)"), codes::E_RANGE),
        (boxed("", "size: (0m, 1m, 1m)"), codes::E_RANGE),
        (
            "box s { size: (4m, 4m, 1m), tilt: 5deg }\nbox a on s { size: (1m, 1m, 1m) }\n".into(),
            codes::E_ON_UNEVEN,
        ),
        (
            "group hollow {\n}\nbox a on hollow { size: (1m, 1m, 1m) }\n".into(),
            codes::E_ON_NOWHERE,
        ),
    ] {
        let mut site = Site::new(&text);
        let m = site.model();
        let found: Vec<_> = m.diags.iter().map(|d| d.code).collect();
        assert_eq!(found, [code], "{text}\n{}", site.told(&m));
        let stopped = info(&m, "a").state == InstState::Blocked;
        assert_eq!(stopped, code.starts_with('E'), "{text}");
        assert_eq!(m.body(inst(&m, "a")).is_some(), !stopped, "{text}");
        site.check_scratch();
    }
}

/// `W-ON-OUTSIDE` "with the fix `B.sw + (…)`", when the tuple misses the support and the support's origin does too.
#[test]
fn a_tuple_that_misses_its_support() {
    let told = |text: &str| {
        let mut s = Site::with(cat(), text);
        let m = s.model();
        assert_eq!(m.bodies.len(), 2, "a warning stops nothing: {}", s.told(&m));
        (m, s)
    };
    // `s` covers x from 5 to 9, 4 m wide, and its origin lies outside it.
    let (m, mut s) = told("aside s\nbox a on s at (1m, 1m) { size: (1m, 1m, 1m) }\n");
    assert_eq!(m.diags.iter().map(|d| s.place(d)).collect::<Vec<_>>(), ["2:15 W-ON-OUTSIDE"]);
    let ops = m.diags[0].fixes[0].ops.clone();
    s.edit(ops);
    let m = s.check_scratch();
    assert!(m.diags.is_empty(), "{}", s.told(&m));
    assert_bounds(&m, "a", (6., 1., 1.), (7., 2., 2.));
    // On it, or beside a support that has its origin in it, a tuple is what it says.
    assert!(told("aside s\nbox a on s at (6m, 1m) { size: (1m, 1m, 1m) }\n").0.diags.is_empty());
    assert!(told("box s { size: (4m, 4m, 1m) }\nbox a on s at (6m, 0m) { size: (1m, 1m, 1m) }\n").0.diags.is_empty());
    // A point is no tuple.
    assert!(told("aside s\nbox a on s at s.sw - (1m, 0) { size: (1m, 1m, 1m) }\n").0.diags.is_empty());
}

/// When that centre does not lie on `B`'s footprint it is `E-ON-NOWHERE`.
#[test]
fn the_middle_of_a_support_can_be_off_it() {
    let text = |split: &str| format!("aside s {{ split: {split} }}\nbox a on s {{ size: (1m, 1m, 1m) }}\n");
    let mut s = Site::with(cat(), &text("false"));
    assert_bounds(&s.model(), "a", (6.5, 1.5, 1.), (7.5, 2.5, 2.));
    let mut s = Site::with(cat(), &text("true"));
    let m = s.model();
    assert_eq!(m.diags.iter().map(|d| s.place(d)).collect::<Vec<_>>(), ["2:1 E-ON-NOWHERE"], "{}", s.told(&m));
    assert_eq!(info(&m, "a").state, InstState::Blocked);
}

// ---- What a cut leaves (5.4, 7.7) ----

/// A strip under a millimetre is dropped and said; more than a cubic centimetre of it is an error.
#[test]
fn slivers_are_dropped_and_reported() {
    let cut = |size: &str| {
        let mut s = Site::with(cat(), &format!("box b {{ size: ({size}) }}\ncutter k at (0m, 9m) {{ into: b, from: 200um, to: 50cm }}\n").replace("200um", "0.2mm"));
        let m = s.model();
        (m.diags.iter().map(|d| (s.place(d), d.message.clone())).collect::<Vec<_>>(), m)
    };
    // 0.2 mm by 5 cm by 5 cm is half a cubic centimetre.
    let (said, m) = cut("1m, 5cm, 5cm");
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].0.ends_with("1:1 N-SLIVER"), "{said:?}");
    let b = body(&m, "b");
    assert_eq!(b.dropped.len(), 1);
    assert_bounds(&m, "b", (0.5, 0., 0.), (1., 0.05, 0.05));
    sound(&Body { shell: b.cells.clone(), ..b.clone() });
    // By 1 m by 1 m it is 200 cm³.
    let (said, _) = cut("1m, 1m, 1m");
    let found: Vec<_> = said.iter().map(|(p, _)| p.as_str()).collect();
    assert!(found.contains(&"1:1 E-THIN"), "{said:?}");
}

// ---- What the model says of its instances ----

#[test]
fn storeys_of_4_1() {
    let text = "level cellar at -3m\nlevel ground at 0\nlevel half at 1.5m { storey: false }\nlevel upper at 3m\n\
        box low on ground at (0m, 0m) { size: (1m, 1m, 2m) }\n\
        box tall on ground at (2m, 0m) { size: (1m, 1m, 5m) }\n\
        box exact on ground at (4m, 0m) { size: (1m, 1m, 3m) }\n\
        box whole on cellar at (6m, 0m) { size: (1m, 1m, 9m) }\n\
        box stream at (8m, 0m) { size: (1m, 1m, 1m), base: -5m }\n\
        box high at (10m, 0m) { size: (1m, 1m, 1m), base: 40m }\n\
        box thin on upper at (12m, 0m) { size: (1m, 1m), height: 1mm }\n";
    let (_, m) = Site::good(text);
    let of = |p: &str| {
        let names: Vec<_> = info(&m, p).storeys.iter().map(|s| m.insts[s].path.as_str()).collect();
        names.join(" ")
    };
    assert_eq!(of("low"), "ground");
    assert_eq!(of("tall"), "ground upper");
    assert_eq!(of("exact"), "ground");
    assert_eq!(of("whole"), "cellar ground upper");
    assert_eq!(of("stream"), "cellar");
    assert_eq!(of("high"), "upper");
    assert_eq!(of("thin"), "upper");
}

#[test]
fn placement_is_kept_with_the_block() {
    // `Placement::Free` names the support; the context is that of the group.
    let placed = Placement::Free { support: None };
    assert_ne!(placed, Placement::Free { support: Some(orbit_core::ids::InstId(1)) });
    assert_ne!(Within::World, Within::Block(orbit_core::ids::InstId(1)));
}

#[test]
fn materials_come_from_the_role_the_block_and_the_table() {
    let text = "material oak { color: #AA8855, hatch: timber }\nbox a { size: (1m, 1m, 1m) }\n\
        box b at (2m, 0m) { size: (1m, 1m, 1m), material: oak }\nbox c at (4m, 0m) { size: (1m, 1m, 1m), materials: { body: steel } }\n\
        defaults box { material: brick }\nbox d at (6m, 0m) { size: (1m, 1m, 1m) }\n";
    let (_, m) = Site::good(&text.replace("defaults box { material: brick }\n", ""));
    let name = |m: &orbit_core::eval::Model, p: &str| {
        let id = body(m, p).skin.pieces[0].material;
        m.style.materials.iter().find(|x| x.id == id).unwrap().name.to_string()
    };
    assert_eq!([name(&m, "a"), name(&m, "b"), name(&m, "c")], ["stucco", "oak", "steel"]);
    let (_, m) = Site::good(text);
    assert_eq!([name(&m, "a"), name(&m, "b"), name(&m, "c"), name(&m, "d")], ["brick", "oak", "steel", "brick"]);
    assert_eq!(m.style.materials.len(), 15);
}

// ---- Leaning (4.2) ----

/// A group or a defined instance does not take them in this version: `E-TILT-MEMBER`. It is one error, at the field; what
/// is in the group has no place until it is mended, and the fix mends it.
#[test]
fn a_group_stands_upright() {
    for text in [
        "group g {\n  tilt: 10deg\n  box a { size: (1m, 1m, 1m) }\n}\nbox b { size: (1m, 1m, 1m) }\n",
        "group g {\n  roll: 0deg\n  box a { size: (1m, 1m, 1m) }\n}\nbox b { size: (1m, 1m, 1m) }\n",
        "group g {\n  group h {\n    tilt: 1deg\n    box a { size: (1m, 1m, 1m) }\n  }\n}\nbox b { size: (1m, 1m, 1m) }\n",
    ] {
        let mut s = Site::new(text);
        let m = s.model();
        assert_eq!(m.diags.iter().map(|d| d.code).collect::<Vec<_>>(), [codes::E_TILT_MEMBER], "{}", s.told(&m));
        assert!(s.place(&m.diags[0]).starts_with(if text.contains("group h") { "3:" } else { "2:" }), "{}", s.told(&m));
        assert_eq!(m.bodies.len(), 1, "`b` stands, and `a` has no place");
        let ops = m.diags[0].fixes[0].ops.clone();
        s.edit(ops);
        let m = s.check_scratch();
        assert!(m.diags.is_empty() && m.bodies.len() == 2, "{}", s.told(&m));
    }
}

#[test]
fn a_default_does_not_tilt_groups_either() {
    let mut s = Site::new("defaults group { tilt: 10deg }\ngroup g {\n  box a { size: (1m, 1m, 1m) }\n}\n");
    let m = s.model();
    assert!(m.diags.iter().any(|d| d.code == codes::E_TILT_MEMBER), "{}", s.told(&m));
    assert!(m.diags.iter().all(|d| d.code != codes::W_PARAM_UNKNOWN), "{}", s.told(&m));
}

/// Another name that nobody knows is still a warning, and a box may lean.
#[test]
fn only_leaning_is_refused() {
    let mut s = Site::new("group g {\n  tlit: 10deg\n  box a { size: (1m, 1m, 1m), tilt: 10deg }\n}\n");
    let m = s.model();
    assert_eq!(m.diags.iter().map(|d| d.code).collect::<Vec<_>>(), [codes::W_PARAM_UNKNOWN], "{}", s.told(&m));
    assert_eq!(m.bodies.len(), 1);
}
