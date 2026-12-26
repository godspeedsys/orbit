//! `extrude` and `solid` (8.3): their shapes, where they stand and hang, their anchors, and what they are in plan. All
//! numbers are worked out by hand.

mod engine_common;
use engine_common::house::house;
use engine_common::*;

use orbit_core::diag::{codes, Severity};
use orbit_core::eval::Model;
use orbit_core::kernel::check::{k1, k2, k3, k4};
use orbit_core::kinds::Catalog;
use std::sync::Arc;

type P = (f64, f64, f64);

fn read_in(cat: &Arc<Catalog>, text: &str) -> (Site, Arc<Model>) {
    let mut s = Site::with(cat, text);
    let m = s.model();
    (s, m)
}

fn read(text: &str) -> (Site, Arc<Model>) {
    read_in(house(), text)
}

/// Each row: the text, its two extreme corners and the volume of its cells.
fn solids(rows: &[(&str, P, P, f64)]) {
    for (text, low, high, volume) in rows {
        let (s, m) = read(text);
        println!("{text}");
        assert!(m.diags.iter().all(|d| d.severity == Severity::Note), "{text}\n{}", s.told(&m));
        assert_bounds(&m, "x", *low, *high);
        let b = body(&m, "x");
        let got: f64 = b.cells.iter().map(|c| c.volume()).sum();
        assert!((got - volume).abs() < 1e-4, "{text}: {got} m³, not {volume}");
        b.cells.iter().for_each(|c| k1(c).unwrap());
        k2(&b.cells).unwrap();
        k3(&b.skin).unwrap();
        k4(&b.cells, &b.skin).unwrap();
    }
}

fn wrong(text: &str) -> Vec<&'static str> {
    let (_, m) = read(text);
    m.diags.iter().filter(|d| d.severity == Severity::Error).map(|d| d.code).collect()
}

// ---- extrude ----

#[test]
fn extruded_upward() {
    solids(&[
        ("extrude x { profile: rect(3m, 2m), height: 1m }\n", (0., 0., 0.), (3., 2., 1.), 6.0),
        ("extrude x at (1m, 1m) { profile: rect(3m, 2m), top: 50cm }\n", (1., 1., 0.), (4., 3., 0.5), 3.0),
        ("extrude x { profile: rect(3m, 2m) }\n", (0., 0., 0.), (3., 2., 2.7), 16.2),
        // An L: 4 by 4 less 2 by 2.
        (
            "extrude x { profile: poly((0m, 0m), (4m, 0m), (4m, 2m), (2m, 2m), (2m, 4m), (0m, 4m)), height: 1m }\n",
            (0., 0., 0.),
            (4., 4., 1.),
            12.0,
        ),
        // Drawn clockwise it is the same.
        ("extrude x { profile: poly((0m, 0m), (0m, 2m), (3m, 2m), (3m, 0m)), height: 1m }\n", (0., 0., 0.), (3., 2., 1.), 6.0),
        // Its own axes turn: (x, y) becomes (−y, x).
        ("extrude x rotated 90deg { profile: rect(3m, 2m), height: 1m }\n", (-2., 0., 0.), (0., 3., 1.), 6.0),
        (
            "extrude x { profile: rect(3m, 2m).with_holes([rect(1m, 1m, at: (1m, 50cm))]), height: 1m }\n",
            (0., 0., 0.),
            (3., 2., 1.),
            5.0,
        ),
    ]);
}

/// "`across`: the profile is drawn in the block's y–z plane (first coordinate forward, second up) and extruded `length`
/// along x, centred."
#[test]
fn extruded_across() {
    // A triangle 2 m deep and 1 m high.
    let x = |clauses: &str| format!("extrude x {clauses} {{ axis: across, length: 80cm, profile: poly((0m, 0m), (2m, 0m), (0m, 1m)) }}\n");
    solids(&[
        (&x(""), (-0.4, 0., 0.), (0.4, 2., 1.), 0.8),
        (&x("at (5m, 5m) facing east"), (5., 4.6, 0.), (7., 5.4, 1.), 0.8),
        (
            &format!("box s at (10m, 10m) {{ size: (4m, 4m, 1m) }}\n{}", x("on s")),
            // Centred: 80 cm across and 2 m deep in 4 by 4.
            (11.6, 11., 1.),
            (12.4, 13., 2.),
            0.8,
        ),
    ]);
}

/// "`forward`: drawn in the x–z plane (across, up) and extruded `length` along y from the back."
#[test]
fn extruded_forward() {
    let x = |clauses: &str| format!("extrude x {clauses} {{ axis: forward, length: 3m, profile: poly((0m, 0m), (2m, 0m), (0m, 1m)) }}\n");
    solids(&[
        (&x(""), (0., 0., 0.), (2., 3., 1.), 3.0),
        // Against the south face of a box, which looks south: turned half round, its back on the face.
        (
            &format!("box s at (10m, 10m) {{ size: (4m, 4m, 1m) }}\n{}", x("against s.back")),
            (11., 7., 0.),
            (13., 10., 1.),
            3.0,
        ),
    ]);
}

/// "The vertical position comes from `on` (profile z = 0 at the support's top) or from `under` (the profile's highest point
/// at the underside above)."
#[test]
fn a_profile_stands_on_its_zero() {
    let x = |rest: &str| format!("extrude x {rest} axis: across, length: 1m, profile: poly((0m, -50cm), (1m, -50cm), (1m, 1m), (0m, 1m)) }}\n");
    solids(&[
        (&x("{"), (-0.5, 0., -0.5), (0.5, 1., 1.), 1.5),
        (&format!("level up at 3m\n{}", x("on up {")), (-0.5, 0., 2.5), (0.5, 1., 4.), 1.5),
        // A `base` is the bottom.
        (&x("{ base: 2m,"), (-0.5, 0., 2.), (0.5, 1., 3.5), 1.5),
    ]);
}

/// The bolsters of model C: "`extrude bolster against ledge.south … under tray1 { axis: across, … }`". Under a cover the shell
/// waits for stage 3; the block already knows its place.
#[test]
fn a_bolster_hangs() {
    let text = "level ground at 0\nlevel first at 3m\nfloor tray on first { outline: rect(10m, 8m) }\n\
                extrude x at (5m, 2m) under tray { axis: across, length: 80cm, \
                profile: poly((0m, 0m), (3.6m, 0m), (3.6m, -40cm), (0m, -80cm)) }\n\
                probe q at (90m, 90m) { elev: x.top, length: x.height }\n";
    let (s, m) = read(text);
    let row = &m.presentations[&inst(&m, "q")].row;
    let shown = |n: &str| format!("{:?}", row.iter().find(|(k, _)| &**k == n).unwrap().1);
    // The tray's underside is at 2.75 m, the profile 80 cm high.
    assert_eq!((shown("elev"), shown("length")), ("Elev(2.75)".into(), "Length(0.8)".into()), "{}", s.told(&m));
    // Under a slope there is no such height.
    let text = "level ground at 0\nroof r on ground { outline: rect(10m, 8m), shape: shed }\n\
                extrude x at (5m, 2m) under r { axis: across, length: 80cm, profile: rect(1m, 10cm) }\n";
    assert_eq!(wrong(text), [codes::E_UNDER_SLOPED]);
}

#[test]
fn an_extrusion_leans() {
    // Tilted by a right angle, forward becomes up and up becomes back.
    solids(&[
        ("extrude x { profile: rect(3m, 2m), height: 1m, tilt: 90deg }\n", (0., -1., 0.), (3., 0., 2.), 6.0),
        ("extrude x { profile: rect(3m, 2m), height: 1m, roll: 90deg }\n", (0., 0., -3.), (1., 2., 0.), 6.0),
    ]);
    // "A tilted or rolled solid has no edge-face anchors beyond `front`, `back`, `left`, `right`."
    let leaning = "extrude e { profile: rect(3m, 2m), height: 1m, tilt: 5deg }\n";
    let probe = |f: &str| format!("probe q at (9m, 9m) {{ face: e.{f} }}\n");
    assert_eq!(wrong(&format!("{leaning}{}", probe("south"))), [codes::E_ANCHOR]);
    assert_eq!(wrong(&format!("{leaning}{}", probe("back"))), [""; 0]);
}

#[test]
fn what_an_extrusion_refuses() {
    for (fields, code) in [
        ("profile: polyline((0m, 0m), (1m, 0m)), height: 1m", codes::E_PATH),
        ("profile: poly((0m, 0m), (2m, 2m), (2m, 0m), (0m, 2m)), height: 1m", codes::E_PATH),
        ("profile: rect(1m, 1m), axis: across", codes::E_TYPE),
        ("profile: rect(1m, 1m), axis: across, length: 1m, height: 2m", codes::E_PARAM_BOTH),
        ("height: 1m", codes::E_TYPE),
        ("profile: rect(1m, 1m), axis: across, length: 1m, top: 2m", codes::E_PARAM_BOTH),
        ("profile: rect(1m, 1m), length: 1m", codes::E_PARAM_BOTH),
        ("profile: rect(1m, 1m), height: 1m, top: 2m", codes::E_PARAM_BOTH),
    ] {
        assert_eq!(wrong(&format!("extrude x {{ {fields} }}\n")), [code], "{fields}");
    }
}

/// "It publishes a `PlanMember` from its footprint, floors fit round it."
#[test]
fn a_mass_in_plan() {
    let core = |plan: &str| {
        format!(
            "level ground at 0\nlevel first at 3m\nextrude core on ground at (2m, 1m) {{ profile: rect(3.4m, 2.8m){plan} }}\n\
             wall w on ground from (0m, 0m) to (2m, 0m)\nfloor x on first\n"
        )
    };
    // The toy floor is the rectangle round what encloses: with the mass that reaches from (0, 0) to (5.4, 3.8).
    solids(&[(&core(", plan: encloses"), (0., 0., 2.75), (5.4, 3.8, 3.), 5.4 * 3.8 * 0.25)]);
    solids(&[(&core(""), (0., 0., 2.75), (2., 0.2, 3.), 2.0 * 0.2 * 0.25)]);
    solids(&[(&core(", plan: divider"), (0., 0., 2.75), (2., 0.2, 3.), 2.0 * 0.2 * 0.25)]);
}

// ---- solid ----

#[test]
fn shapes() {
    solids(&[
        ("solid x { shape: box(2m, 1m, 1m) }\n", (0., 0., 0.), (2., 1., 1.), 2.0),
        ("solid x at (5m, 5m) rotated 90deg { shape: box(2m, 1m, 1m) }\n", (4., 5., 0.), (5., 7., 1.), 2.0),
        ("solid x { shape: box(2m, 1m, 1m) + box(1m, 1m, 1m, at: (0m, 0m, 1m)) }\n", (0., 0., 0.), (2., 1., 2.), 3.0),
        ("solid x { shape: box(2m, 1m, 1m) - box(1m, 1m, 1m, at: (50cm, 0m, 50cm)) }\n", (0., 0., 0.), (2., 1., 1.), 1.5),
        ("solid x { shape: box(2m, 1m, 1m) & box(2m, 1m, 1m, at: (1m, 0m, 0m)) }\n", (1., 0., 0.), (2., 1., 1.), 1.0),
        ("solid x { shape: prism(rect(3m, 2m), 1m) }\n", (0., 0., 0.), (3., 2., 1.), 6.0),
    ]);
}

/// Its own z = 0 stands on the support, like that of a profile.
#[test]
fn a_solid_stands_on_its_zero() {
    let below = "{ shape: box(1m, 1m, 2m, at: (0m, 0m, -50cm)) }\n";
    solids(&[
        (&format!("solid x {below}"), (0., 0., -0.5), (1., 1., 1.5), 2.0),
        (&format!("box s {{ size: (3m, 3m, 1m) }}\nsolid x on s {below}"), (1., 1., 0.5), (2., 2., 2.5), 2.0),
    ]);
    solids(&[("solid s { shape: box(3m, 3m, 1m) }\nbox x on s { size: (1m, 1m, 1m) }\n", (1., 1., 1.), (2., 2., 2.), 1.0)]);
}

#[test]
fn what_a_solid_refuses() {
    for (shape, code) in [
        ("box(1m, 1m, 1m) - box(3m, 3m, 3m, at: (-1m, -1m, -1m))", codes::E_PATH),
        ("box(1m, 1m, 1m) & box(1m, 1m, 1m, at: (5m, 0m, 0m))", codes::E_PATH),
        ("prism(poly((0m, 0m), (2m, 2m), (2m, 0m), (0m, 2m)), 1m)", codes::E_PATH),
    ] {
        assert_eq!(wrong(&format!("solid x {{ shape: {shape} }}\n")), [code], "{shape}");
    }
}

/// A solid under a mirror is the mirror image: "kinds build through their frame".
#[test]
fn mirrored_solids() {
    for x in [
        "solid x at (1m, 2m) rotated 30deg { shape: box(2m, 1m, 1m) - box(1m, 1m, 1m, at: (0m, 0m, 50cm)) }",
        "extrude x at (1m, 2m) rotated 30deg { profile: poly((0m, 0m), (3m, 0m), (0m, 1m)), height: 1m }",
        "extrude x at (1m, 2m) rotated 30deg { axis: across, length: 1m, profile: poly((0m, 0m), (3m, 0m), (0m, 1m)) }",
        "extrude x at (1m, 2m) rotated 30deg { axis: forward, length: 1m, profile: poly((0m, 0m), (3m, 0m), (0m, 1m)) }",
        "extrude x at (1m, 2m) { profile: poly((0m, 0m), (3m, 0m), (0m, 1m)), height: 1m, tilt: 20deg, roll: 10deg }",
    ] {
        let (_, plain) = read(&format!("group g {{\n{x}\n}}\n"));
        let (s, mirrored) = read(&format!("group g {{\nmirror: x\n{x}\n}}\n"));
        assert!(mirrored.diags.is_empty(), "{}", s.told(&mirrored));
        let points = |m: &Model| -> Vec<_> {
            body(m, "g.x").cells.iter().flat_map(|c| c.verts.iter().map(|v| v.to_v3())).collect()
        };
        let (a, b) = (points(&plain), points(&mirrored));
        let within = |x: f64, y: f64, z: f64| b.iter().any(|q| near(*q, (x, y, z)) || (q.x - x).abs() + (q.y - y).abs() + (q.z - z).abs() < 1e-5);
        assert!(a.iter().all(|p| within(-p.x, p.y, p.z)), "{x}");
        let b = body(&mirrored, "g.x");
        b.cells.iter().for_each(|c| k1(c).unwrap());
        k4(&b.cells, &b.skin).unwrap();
    }
}
