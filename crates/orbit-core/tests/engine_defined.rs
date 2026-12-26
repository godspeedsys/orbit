//! The blocks of definitions (9.4): parameters and their resolved values (3.1 rule 2), the body as children, references
//! through instantiation paths (3.1 rule 1), one body per material, holes and cuts, nesting, and `E-DEFINE-RECURSIVE`.

mod engine_common;

use engine_common::house::house;
use engine_common::*;
use orbit_core::doc::{Op, RecordKind};
use orbit_core::eval::{InstState, Model, RelationKind};
use orbit_core::ids::RecordId;
use std::collections::BTreeSet;
use std::sync::Arc;

/// The example of 9.4.
const PIER: &str = "define pier as object {
  param width: Length = 60cm
  param depth: Length = 60cm
  param height: Length | auto = auto
  let cap_t = 12cm
  box shaft { size: (width, depth), height: height - cap_t, material: stone }
  box capstone on shaft at (-5cm, -5cm) { size: (width + 10cm, depth + 10cm, cap_t), material: concrete }
}
";

/// A window made of a frame and a pane, 10 cm deep, in the middle of its hole.
const CASEMENT: &str = "define casement in wall as window {
  param width: Length = 80cm
  param height: Length = 120cm
  let bar = 6cm
  let depth = min(host.thickness, 10cm)
  solid frame { shape: box(width, depth, height) - box(width - 2 * bar, depth, height - 2 * bar, at: (bar, 0, bar)), material: timber }
  box pane { size: (width - 2 * bar, 2cm, height - 2 * bar), at: (bar, depth / 2 - 1cm), base: bar, material: glass }
}
";

fn good(text: &str) -> (Site, Arc<Model>) {
    let (s, m) = Site::good(text);
    sound(&m);
    (s, m)
}

fn house_site(text: &str) -> Site {
    Site::with(house(), text)
}

fn mat(name: &str) -> orbit_core::ids::MaterialId {
    let m = Site::new("").model();
    m.style.materials.iter().find(|m| m.name.as_ref() == name).unwrap().id
}

/// The materials of a body's outside.
fn materials(m: &Model, path: &str) -> BTreeSet<orbit_core::ids::MaterialId> {
    body(m, path).skin.pieces.iter().map(|p| p.material).collect()
}

/// The notes of the vertical rule aside.
fn mistakes(s: &Site, m: &Model) -> Vec<String> {
    m.diags.iter().filter(|d| !d.code.starts_with("N-")).map(|d| s.place(d)).collect()
}

fn total(m: &Model, path: &str) -> f64 {
    info(m, path).bodies.iter().flat_map(|b| &m.bodies[*b as usize].cells).map(|c| c.volume()).sum()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-5
}

// ---- The body as children ----

/// 9.4: "`p1` rises to the slab above it, its capstone under the slab and its shaft 120 mm shorter, with no number on the
/// instance."
#[test]
fn a_pier_rises_to_the_slab_above_it() {
    let text = format!(
        "{PIER}level bed at -1m\nlevel ground at 0\nlevel first at ground + 3m\n\
         floor slab on first {{ outline: rect(6m, 6m) }}\nbox ledge on bed {{ size: (6m, 1m, 50cm) }}\n\
         pier p1 on bed against ledge.front at start(3m)\n"
    );
    let mut s = house_site(&text);
    let m = s.model();
    sound(&m);
    assert_eq!(mistakes(&s, &m), Vec::<String>::new(), "{}", s.told(&m));
    // The floor of the test house is 25 cm thick and has its top at its level: its underside is at 2.75 m. The front's left end,
    // seen from outside, is at x = 6: 3 m from there the capstone begins, and it goes on to the right, toward x = 0.
    assert_bounds(&m, "p1.capstone", (2.3, 1.0, 2.63), (3.0, 1.7, 2.75));
    assert_bounds(&m, "p1.shaft", (2.35, 1.05, -1.0), (2.95, 1.65, 2.63));
    assert_eq!(said(&m, "N-AUTO-UNDER"), ["the top of this is at 2.750 m, under `slab`"]);
    let under: Vec<_> = m.relations.iter().filter(|r| r.kind == RelationKind::Under).collect();
    assert_eq!(under.len(), 1);
    assert_eq!((under[0].subject, under[0].object, under[0].auto), (inst(&m, "p1"), inst(&m, "slab"), true));
    // It follows an edit of what is above it.
    s.set("first", "at", Some("{ground} + 4m"));
    let m = s.check_scratch();
    assert_bounds(&m, "p1.capstone", (2.3, 1.0, 3.63), (3.0, 1.7, 3.75));
}

/// With a height the pier is as high as it says, and the numbers of the body follow it.
#[test]
fn the_body_reads_the_parameters() {
    let (_, m) = good(&format!("{PIER}pier p at (1m, 2m) {{ height: 2m, width: 80cm }}\n"));
    assert_bounds(&m, "p.shaft", (1.0, 2.0, 0.0), (1.8, 2.6, 1.88));
    assert_bounds(&m, "p.capstone", (0.95, 1.95, 1.88), (1.85, 2.65, 2.0));
    assert_eq!(paths(&m), ["p", "p.capstone", "p.shaft"]);
    let p = info(&m, "p");
    assert_eq!((p.bodies.len(), p.state, &*p.class), (2, InstState::Evaluated, "object"));
    assert_eq!(info(&m, "p.shaft").parent, Some(inst(&m, "p")));
    // Nothing is above it: the default height of 4.5 rule 2, and the paths of two instances.
    let (_, m) = good(&format!("{PIER}pier a\npier b at (3m, 0)\n"));
    assert_bounds(&m, "a.capstone", (-0.05, -0.05, 2.58), (0.65, 0.65, 2.7));
    assert_bounds(&m, "b.shaft", (3.0, 0.0, 0.0), (3.6, 0.6, 2.58));
}

/// 9.4: the extent of a free-standing block is that of its blocks, and so are the values that it does not declare.
#[test]
fn the_extent_is_that_of_the_blocks() {
    let text = "define bench {
  box seat { size: (2m, 40cm, 5cm), base: 40cm }
  box leg at (10cm, 5cm) { size: (10cm, 30cm, 40cm) }
}
bench b at (1m, 1m)
box beside against b.right { size: (50cm, 50cm, b.height) }
box above on b { size: (b.width, b.depth, 10cm) }
";
    let (_, m) = good(text);
    // `against` centres the back, 50 cm wide, on a face that is 40 cm wide.
    assert_bounds(&m, "beside", (3.0, 0.95, 0.0), (3.5, 1.45, 0.45));
    assert_bounds(&m, "above", (1.0, 1.0, 0.45), (3.0, 1.4, 0.55));
}

/// `on`, `base`, `facing` and `mirror` move a block with all that is in it.
#[test]
fn an_instance_is_placed_like_any_block() {
    let winged = "define winged { box a { size: (3m, 1m, 1m) }\n  box b on a at (0, 0) { size: (1m, 1m, 1m) } }\n";
    for (say, a, b) in [
        ("winged w at (1m, 2m)", ((1., 2., 0.), (4., 3., 1.)), ((1., 2., 1.), (2., 3., 2.))),
        ("box t { size: (5m, 5m, 50cm) }\nwinged w on t at (1m, 2m)", ((1., 2., 0.5), (4., 3., 1.5)), ((1., 2., 1.5), (2., 3., 2.5))),
        ("winged w at (1m, 2m) { base: 3m }", ((1., 2., 3.), (4., 3., 4.)), ((1., 2., 4.), (2., 3., 5.))),
        // East looks along +x: its x runs to -y.
        ("winged w at (1m, 2m) { facing: east }", ((1., -1., 0.), (2., 2., 1.)), ((1., 1., 1.), (2., 2., 2.))),
        ("winged w at (1m, 2m) { mirror: x }", ((-2., 2., 0.), (1., 3., 1.)), ((0., 2., 1.), (1., 3., 2.))),
        // Turned by a quarter, then the reflected group round it.
        (
            "group g at (10m, 0) { mirror: x\n winged w at (1m, 2m) { rotated: 90deg } }",
            ((9., 2., 0.), (10., 5., 1.)),
            ((9., 2., 1.), (10., 3., 2.)),
        ),
    ] {
        let (_, m) = good(&format!("{winged}{say}\n"));
        let at = if say.starts_with("group") { "g.w" } else { "w" };
        let (low, high) = bounds(&m, &format!("{at}.a"));
        let all = body(&m, &format!("{at}.a"));
        // One material, one body.
        assert_eq!(all.members.len(), 2, "{say}");
        let of = |n: &str| {
            let i = inst(&m, &format!("{at}.{n}"));
            let v = all.cells.iter().filter(|c| c.tag.inst == i).flat_map(|c| &c.verts).map(|v| v.to_v3());
            let r = orbit_core::num::Aabb::from_points(v);
            (r.min, r.max)
        };
        for (n, (l, h)) in [("a", a), ("b", b)] {
            let r = of(n);
            assert!(near(r.0, l) && near(r.1, h), "{say} {n}: {r:?}");
        }
        assert!(low.z <= a.0 .2 + 1e-6 && high.z >= b.1 .2 - 1e-6);
    }
}

/// 9.4: "a param, let … readable from outside as `w1.depth`", "named blocks are members", and `self`.
#[test]
fn values_and_members_from_outside() {
    let text = "define rack {
  param width: Length = 1m
  param at_post: Point = (20cm, 30cm)
  let gap = width / 4
  let tenth = self.width / 10
  for i in 0..3 { box post at (i * gap, 0) { size: (10cm, 10cm, 1m + i * 10cm) } }
  group upper { box lid { size: (width, 10cm, 5cm), base: 2m } }
  box base_plate at at_post { size: (tenth, 10cm, 10cm) }
}
rack r at (5m, 5m) { width: 2m }
box one at r.post[2].center { size: (r.gap, 10cm, r.post[2].height) }
box two on r.upper.lid at (0, 0) { size: (10cm, 10cm, 10cm) }
box three at r.at_post { size: (r.width, 10cm, 10cm) }
";
    let (_, m) = good(text);
    assert_bounds(&m, "one", (6.05, 5.05, 0.0), (6.55, 5.15, 1.2));
    assert_bounds(&m, "two", (5.0, 5.0, 2.05), (5.1, 5.1, 2.15));
    // The default is written in the frame of the rack: seen from outside it is there.
    assert_bounds(&m, "three", (5.2, 5.3, 0.0), (7.2, 5.4, 0.1));
    let foot = inst(&m, "r.base_plate");
    let foot = body(&m, "r.base_plate").cells.iter().find(|c| c.tag.inst == foot).unwrap().aabb();
    assert!(near(foot.min, (5.2, 5.3, 0.0)) && near(foot.max, (5.4, 5.4, 0.1)), "{foot:?}");
}

/// A point that the instance gives is in the frame round the instance (4.2), whatever way the instance is turned.
#[test]
fn a_point_of_the_instance_is_read_round_it() {
    let text = "define mark { param to: Point\n  param pts: Path = rect(1m, 1m)\n  box b at to { size: (10cm, 10cm, 10cm) }\n  \
                extrude e { profile: pts, height: 1m, base: 1m } }\n\
                mark m at (5m, 5m) { to: (1m, 2m), rotated: 90deg }\n\
                group g at (10m, 0) { mark n at (5m, 5m) { to: (1m, 2m) } }\n";
    let (_, m) = good(text);
    let at = |p: &str| {
        let i = inst(&m, p);
        let r = body(&m, p).cells.iter().find(|c| c.tag.inst == i).unwrap().aabb();
        (r.min, r.max)
    };
    // The box stands with its corner there, turned with the instance: 10 cm to -x.
    let (low, high) = at("m.b");
    assert!(near(low, (0.9, 2.0, 0.0)) && near(high, (1.0, 2.1, 0.1)), "{low:?} {high:?}");
    let (low, _) = at("g.n.b");
    assert!(near(low, (11.0, 2.0, 0.0)), "{low:?}");
    // The outline that is the default lies in the frame of the instance.
    let (low, high) = at("m.e");
    assert!(near(low, (4.0, 5.0, 1.0)) && near(high, (5.0, 6.0, 2.0)), "{low:?} {high:?}");
}

// ---- Which instance a name means ----

/// 3.1 rule 1: "the instance that shares the longest instantiation-path prefix with the referrer": a name in the body means
/// the block of this instance, in a loop of this turn, in a nested definition of the inner one; and a value of the file is
/// seen from everywhere.
#[test]
fn names_in_a_body_mean_this_instance() {
    let text = "let h = 50cm
define inner {
  param size: Length = 1m
  box a { size: (size, 1m, h) }
  box b on a at (0, 0) { size: (a.size.x / 2, 1m, h) }
}
define outer {
  box a { size: (9m, 1m, h) }
  for i in 0..2 {
    inner n on a at (i * 4m, 0) { size: 1m + i * 1m }
    box c on n.b at (0, 0) { size: (10cm, 10cm, a.height) }
  }
  box last on n[1].b at (1m, 0) { size: (10cm, 10cm, 10cm) }
}
outer one
outer two at (0, 5m)
box third on two.n[1].a at (2m - 10cm, 0) { size: (10cm, 10cm, 10cm) }
";
    let (_, m) = good(text);
    let at = |p: &str| {
        let i = inst(&m, p);
        let r = body(&m, p).cells.iter().find(|c| c.tag.inst == i).unwrap().aabb();
        (r.min, r.max)
    };
    for (path, low, high) in [
        ("one.a", (0., 0., 0.), (9., 1., 0.5)),
        ("one.n[0].b", (0., 0., 1.0), (0.5, 1., 1.5)),
        ("one.n[1].a", (4., 0., 0.5), (6., 1., 1.0)),
        ("one.n[1].b", (4., 0., 1.0), (5., 1., 1.5)),
        ("one.c[1]", (4., 0., 1.5), (4.1, 0.1, 2.0)),
        ("two.c[0]", (0., 5., 1.5), (0.1, 5.1, 2.0)),
        ("two.last", (5., 5., 1.5), (5.1, 5.1, 1.6)),
        ("third", (5.9, 5., 1.0), (6., 5.1, 1.1)),
    ] {
        let (a, b) = at(path);
        assert!(near(a, low) && near(b, high), "{path}: {a:?} {b:?}");
    }
    // All of one definition and material is one body, whatever is nested in it.
    assert_eq!(info(&m, "one").bodies.len(), 1);
    assert_eq!(info(&m, "one.n[1]").bodies, info(&m, "one").bodies);
    assert_eq!(m.bodies.len(), 3);
}

/// The index cases of rule 1 through a definition: `q[i][j]`, `q[j]`, `q[j - 1]`, `q[i - 1][j]`.
#[test]
fn indices_in_a_body() {
    let grid = "define grid {
  param n: Int = 3
  for i in 0..n {
    for j in 0..2 {
      box q at (i * 2m, j * 2m) { size: (1m, 1m, 1m + i * 10cm + j * 1cm) }
      SAY
    }
  }
}
grid g
";
    let row = |say: &str| {
        let mut s = Site::new(&grid.replace("SAY", say));
        let m = s.model();
        (s, m)
    };
    for (say, want) in [
        ("box p on q { size: (10cm, 10cm, 10cm) }", 1.0 + 0.2 + 0.01),
        ("box p on q[i][j] { size: (10cm, 10cm, 10cm) }", 1.21),
        ("box p on q[1 - j] { size: (10cm, 10cm, 10cm) }", 1.20),
        ("if i > 0 { box p on q[i - 1][j] { size: (10cm, 10cm, 10cm) } }", 1.11),
    ] {
        let (s, m) = row(say);
        assert!(m.diags.is_empty(), "{say}\n{}", s.told(&m));
        // The last of them is in the turn i = 2, j = 1.
        let path = if say.starts_with("if") { "g.p[2][1]" } else { "g.p[2][1]" };
        let low = body(&m, path).cells.iter().find(|c| c.tag.inst == inst(&m, path)).unwrap().aabb().min;
        assert!((low.z - want).abs() < 1e-5, "{say}: {}", low.z);
    }
    let (s, m) = row("box p on q[j - 1] { size: (10cm, 10cm, 10cm) }");
    assert_eq!(said(&m, "E-REF-ABSENT").len(), 3, "{}", s.told(&m));
    // From outside it is a list of lists: too few indices are a mistake of the text.
    let codes = Site::codes(&format!("{}box o on g.q[1] {{ size: (1m, 1m, 1m) }}\n", grid.replace("SAY", "")));
    assert_eq!(codes, ["11:10 E-REF-INDEX"]);
    let codes = Site::codes(&format!("{}box o on g.q[7][0] {{ size: (1m, 1m, 1m) }}\n", grid.replace("SAY", "")));
    assert_eq!(codes, ["11:10 E-REF-ABSENT"]);
}

/// 9.4: "the nearest block outward": `self`, `parent` and the values of the instance from a nested place.
#[test]
fn self_and_parent_in_a_body() {
    let text = "define shelf {
  param width: Length = 2m
  let half = self.width / 2
  box board { size: (parent.width, 30cm, 3cm), base: 1m }
  group feet at (half, 0) { box f { size: (parent.parent.width / 20, 10cm, 10cm) } }
}
shelf s { width: 4m }
";
    let (_, m) = good(text);
    let i = inst(&m, "s.feet.f");
    let f = body(&m, "s.feet.f").cells.iter().find(|c| c.tag.inst == i).unwrap().aabb();
    assert!(near(f.min, (2., 0., 0.)) && near(f.max, (2.2, 0.1, 0.1)), "{f:?}");
}

// ---- Parameters ----

/// The value is the instance's field, else the nearest `defaults`, else the default, each within the limits that the
/// definition states (4.8, 9.2).
#[test]
fn where_a_parameter_comes_from() {
    let block = "define post {
  param w: Length(5cm..50cm) = 10cm
  defaults box { height: 3m }
  box a { size: (w, w) }
}
";
    let width = |rest: &str| {
        let (_, m) = good(&format!("{block}{rest}"));
        let (low, high) = bounds(&m, if rest.contains("group") { "g.p.a" } else { "p.a" });
        ((high.x - low.x) * 1000.0).round() + high.z / 100.0
    };
    // What the body says of its own boxes holds, and what the file says of boxes does not reach in.
    assert_eq!(width("post p\n"), 100.03);
    assert_eq!(width("post p { w: 20cm }\n"), 200.03);
    assert_eq!(width("defaults post { w: 30cm }\npost p\n"), 300.03);
    assert_eq!(width("defaults post { w: 30cm }\ngroup g { defaults post { w: 40cm }\n post p }\n"), 400.03);
    assert_eq!(width("defaults post { w: 30cm }\ngroup g { post p { w: 20cm } }\n"), 200.03);
}

#[test]
fn limits_are_those_of_the_definition() {
    let block = "define post {
  param w: Length(5cm..50cm) = 10cm
  param n: Int = 2 { choices: [1, 2, 4] }
  param need: Length
  box a { size: (w, need, n * 1m) }
}
";
    for (rest, want) in [
        ("post p { need: 1m }", vec![]),
        ("post p { need: 1m, w: 60cm }", vec!["7:20 E-RANGE"]),
        ("post p { need: 1m, n: 3 }", vec!["7:20 E-RANGE"]),
        ("post p", vec!["7:1 E-TYPE"]),
        ("defaults post { w: 1cm }\npost p { need: 1m }", vec!["7:17 E-RANGE"]),
    ] {
        let mut s = Site::new(&format!("{block}{rest}\n"));
        let m = s.model();
        let found: Vec<_> = m.diags.iter().map(|d| s.place(d)).collect();
        assert_eq!(found, want, "{rest}\n{}", s.told(&m));
        if let Some(d) = m.diags.first().filter(|d| d.code == "E-RANGE" && rest.contains("60cm")) {
            assert_eq!(d.message, "`w` has to be from 0.050 m to 0.500 m, and is 0.600 m");
        }
    }
}

/// 4.8: "a `defaults` block that for that reason reaches no block at all draws the note `N-DEFAULTS-BOUNDARY`".
#[test]
fn defaults_stop_at_a_definition() {
    let def = "define post { box a { size: (1m, 1m, 1m) } }\n";
    for (text, want) in [
        (format!("{def}defaults box {{ material: brick }}\npost p\n"), vec!["2:1 N-DEFAULTS-BOUNDARY"]),
        // It reaches one.
        (format!("{def}defaults box {{ material: brick }}\npost p\ngroup g {{ box b {{ size: (1m, 1m, 1m) }} }}\n"), vec![]),
        // There is none at all, and that is no matter of the boundary.
        (format!("{def}defaults extrude {{ material: brick }}\npost p\n"), vec![]),
        (format!("{def}defaults post {{ material: brick }}\npost p\n"), vec![]),
        (format!("define two {{ post q }}\n{def}defaults box {{ material: brick }}\ntwo p\n"), vec!["3:1 N-DEFAULTS-BOUNDARY"]),
    ] {
        assert_eq!(Site::codes(&text), want, "{text}");
    }
}

// ---- In a host ----

/// A wall 6 m long, 3 m high and 20 cm thick, on the left of its line along +x, seen from outside at its `right`.
const WALL: &str = "level ground at 0\nwall w on ground from (0m, 0m) to (6m, 0m) { height: 3m }\n";

fn hosted(text: &str) -> (Site, Arc<Model>) {
    let mut s = house_site(&format!("{CASEMENT}{WALL}{text}\n"));
    let m = s.model();
    assert_eq!(mistakes(&s, &m), Vec::<String>::new(), "{text}\n{}", s.told(&m));
    sound(&m);
    (s, m)
}

/// 9.4: "a hosted definition needs nothing else": the hole is `rect(width, height)` through the host, the unit sits at its
/// bottom-left corner with y into the wall, and each material is a body.
#[test]
fn a_defined_window_cuts_its_hole() {
    let (mut s, m) = hosted("casement c in w.right at left(1m)");
    // 80 by 120 cm out of 6 m by 3 m, 20 cm thick; the sill of a window is 900 mm (8.6).
    assert!(close(volume(&m, "w"), (6.0 * 3.0 - 0.8 * 1.2) * 0.2), "{}", volume(&m, "w"));
    assert_eq!(m.claims.len(), 1);
    assert_eq!(m.claims[0].claimant, inst(&m, "c"));
    assert_bounds(&m, "c.frame", (1.0, 0.0, 0.9), (1.8, 0.1, 2.1));
    assert_bounds(&m, "c.pane", (1.06, 0.04, 0.96), (1.74, 0.06, 2.04));
    assert_eq!(info(&m, "c").bodies.len(), 2);
    assert_eq!(&*info(&m, "c").class, "window");
    assert_eq!(materials(&m, "c.pane"), BTreeSet::from([mat("glass")]));
    // `host.thickness` is read: a thinner wall has a thinner frame.
    s.set("w", "thickness", Some("6cm"));
    let m = s.check_scratch();
    let (low, high) = bounds(&m, "c.frame");
    assert!(close(high.y - low.y, 0.06));
    s.set("c", "width", Some("1m"));
    let m = s.check_scratch();
    assert!(close(volume(&m, "w"), (18.0 - 1.2) * 0.06));
}

/// The sizes may come from the instance as a head or a sill (8.6): "the body reads lengths and never the word `auto`".
#[test]
fn the_contract_of_a_hosted_block() {
    for (say, z) in [
        ("sill: 1m", (1.0, 2.2)),
        ("head: 2.5m", (0.9, 2.5)),
        ("head: 2.5m, sill: 1m", (1.0, 2.5)),
    ] {
        let (s, m) = {
            let mut s = house_site(&format!("{CASEMENT}{WALL}casement c in w.right at left(1m) {{ {say} }}\n"));
            let m = s.model();
            (s, m)
        };
        if m.diags.iter().any(|d| d.code.starts_with("E-")) {
            panic!("{say}\n{}", s.told(&m));
        }
        let (low, high) = bounds(&m, "c.frame");
        assert!((low.z - z.0).abs() < 2e-6 && (high.z - z.1).abs() < 2e-6, "{say}: {} {}", low.z, high.z);
        let hole: f64 = m.claims.iter().flat_map(|c| &c.removed).map(|c| c.volume()).sum();
        assert!(close(hole, 0.8 * (z.1 - z.0) * 0.2), "{say}: {hole}");
    }
    let mut s = house_site(&format!("{CASEMENT}{WALL}casement c in w.right at left(1m) {{ height: 1m, head: 2.5m }}\n"));
    let m = s.model();
    assert_eq!(said(&m, "E-PARAM-BOTH"), ["`head` and `height` both give the top: keep one"]);
}

/// "`hinge: right` on an instance mirrors the unit within its void, and `swing: out` turns it to the host's other face" (8.6).
#[test]
fn a_defined_door_is_handed() {
    let door = "define flap in wall as door {
  param width: Length = 1m
  param height: Length = 2m
  motion: none
  box frame { size: (10cm, 5cm, height), material: timber }
  box leaf { size: (width - 10cm, 2cm, height), at: (10cm, 0, 0), material: glass }
}
";
    for (say, x, y) in [
        ("", (1.0, 1.1), (0.0, 0.05)),
        ("{ hinge: right }", (1.9, 2.0), (0.0, 0.05)),
        ("{ swing: out }", (1.0, 1.1), (0.15, 0.2)),
        ("{ hinge: right, swing: out }", (1.9, 2.0), (0.15, 0.2)),
    ] {
        let mut s = house_site(&format!("{door}{WALL}flap d in w.right at left(1m) {say}\n"));
        let m = s.model();
        assert_eq!(mistakes(&s, &m), Vec::<String>::new(), "{say}\n{}", s.told(&m));
        sound(&m);
        assert_bounds(&m, "d.frame", (x.0, y.0, 0.0), (x.1, y.1, 2.0));
        assert!(close(volume(&m, "w"), (18.0 - 2.0) * 0.2), "{say}");
    }
}

/// A section that this version does not read is said to be so, and the block is not shown without it.
#[test]
fn a_section_that_is_not_read_blocks_the_instance() {
    let text = CASEMENT.replace("  solid frame", "  void { profile: rect(width, height) }\n  solid frame");
    let mut s = house_site(&format!("{text}{WALL}casement c in w.right at left(1m)\n"));
    let m = s.model();
    assert_eq!(said(&m, "E-INTERNAL").len(), 1, "{}", s.told(&m));
    assert_eq!(info(&m, "c").state, InstState::Blocked);
    assert!(m.claims.is_empty());
}

// ---- Bodies ----

/// "Blocks of one instance that share a material form one body … concatenated, never subtracted": two that overlap keep all
/// their cells, and two instances do not touch each other's.
#[test]
fn one_body_for_each_material() {
    let text = "define cross {
  box a { size: (1m, 10cm, 10cm), material: timber }
  box b { size: (10cm, 1m, 10cm), material: timber }
  box c on a at (50cm, 0) { size: (10cm, 10cm, 10cm), material: brick }
  group g { box d at (0, 2m) { size: (10cm, 10cm, 10cm), material: brick } }
}
cross x
cross y at (3m, 0)
";
    let (_, m) = Site::good(text);
    assert_eq!(m.bodies.len(), 4);
    let bodies = &info(&m, "x").bodies;
    assert_eq!(bodies.len(), 2);
    let members = |b: u32| -> Vec<String> { m.bodies[b as usize].members.iter().map(|i| m.insts[i].path.clone()).collect() };
    let mut all: Vec<Vec<String>> = bodies.iter().map(|b| members(*b)).collect();
    all.iter_mut().for_each(|a| a.sort());
    all.sort();
    assert_eq!(all, [vec!["x.a", "x.b"], vec!["x.c", "x.g.d"]]);
    // The corner that both have counts twice.
    assert!(close(volume(&m, "x.a") + volume(&m, "x.b"), 0.02), "nothing is subtracted");
}

/// What a clause says of an instance holds for its blocks: `material:`, `materials:`, `cut_by`, `through`.
#[test]
fn clauses_of_the_instance_hold_for_its_blocks() {
    let pair = "define pair {
  box a { size: (1m, 1m, 1m), material: brick }
  box b on a at (0, 0) { size: (1m, 1m, 1m), material: glass }
}
";
    // "A role is primary, and so follows `material:`, unless the block's own material is transparent."
    let (_, m) = good(&format!("{pair}pair p {{ material: timber }}\n"));
    assert_eq!(materials(&m, "p.a"), BTreeSet::from([mat("timber")]));
    assert_eq!(materials(&m, "p.b"), BTreeSet::from([mat("glass")]));
    let (_, m) = good(&format!("{pair}pair p {{ materials: {{ b: timber }} }}\n"));
    assert_eq!(materials(&m, "p.a"), BTreeSet::from([mat("brick")]));
    assert_eq!(materials(&m, "p.b"), BTreeSet::from([mat("timber")]));

    // A bar along x, 20 cm square, through both of them, from z = 0.9 to 1.1.
    let bar = "box bar at (-1m, 40cm) { size: (3m, 20cm, 20cm), base: 90cm, THROUGH }\n";
    let (_, m) = good(&format!("{pair}pair p\n{}", bar.replace("THROUGH", "through: p")));
    assert!(close(total(&m, "p"), 2.0 - 0.04), "{}", total(&m, "p"));
    assert!(close(volume(&m, "p.a"), 1.0 - 0.02) && close(volume(&m, "p.b"), 1.0 - 0.02));
    let through: Vec<_> = m.relations.iter().filter(|r| r.kind == RelationKind::Through).map(|r| r.object).collect();
    assert_eq!(through, [inst(&m, "p")], "the touch is owed with the instance");
    let (_, m) = good(&format!("{pair}pair p {{ cut_by: bar }}\n{}", bar.replace(", THROUGH", "")));
    assert!(close(total(&m, "p"), 2.0 - 0.04), "{}", total(&m, "p"));
    // The other way round: each block of the instance cuts, and not the other block.
    let (_, m) = good(&format!("{pair}pair p {{ through: bar }}\n{}", bar.replace(", THROUGH", "")));
    assert!(close(volume(&m, "bar"), 0.12 - 0.04), "{}", volume(&m, "bar"));
    assert!(close(total(&m, "p"), 2.0));
}

// ---- Nesting ----

/// 9.4: Definitions can use other definitions; `E-DEFINE-RECURSIVE` names the ring, and each instance is blocked by it.
#[test]
fn a_definition_that_contains_itself() {
    let mut s = Site::new("define a { box x { size: (1m, 1m, 1m) }\n a again }\na one\nbox b { size: (1m, 1m, 1m) }\n");
    let m = s.model();
    assert_eq!(said(&m, "E-DEFINE-RECURSIVE"), ["a definition cannot contain itself: `a` → `a`"]);
    assert_eq!(m.diags.len(), 1, "{}", s.told(&m));
    assert_eq!(m.bodies.len(), 1, "the box beside it stands");
    assert_eq!(info(&m, "one").state, InstState::Blocked);

    let text = "define a { b inner }\ndefine b { group g { for i in 0..1 { a deep } } }\ndefine c { a c1 }\nc top_one\n";
    let mut s = Site::new(text);
    let m = s.model();
    let told = said(&m, "E-DEFINE-RECURSIVE");
    let either = ["`a` → `b` → `a`", "`b` → `a` → `b`"].map(|r| format!("a definition cannot contain itself: {r}"));
    assert!(told.len() == 1 && either.contains(&told[0]), "{}", s.told(&m));
    // Nobody has to use it.
    let codes = Site::codes("define a { a again }\n");
    assert_eq!(codes, ["1:1 E-DEFINE-RECURSIVE"]);
}

/// An edit makes the ring and another breaks it: the model follows both times.
#[test]
fn a_ring_that_an_edit_breaks() {
    let mut s = Site::new("define a { box x { size: (1m, 1m, 1m) }\n b y }\ndefine b { box z { size: (1m, 1m, 1m) } }\na one\n");
    let whole = s.model();
    assert!(whole.diags.is_empty(), "{}", s.told(&whole));
    let (a, b) = (s.named("a").id, s.named("b").id);
    let made = RecordId(77);
    s.edit(vec![Op::Insert {
        id: made,
        kind: RecordKind::Block(orbit_core::ids::KindRef::Defined(a)),
        name: Some("back".into()),
        parent: Some(b),
        after: None,
        note: None,
        fields: Default::default(),
    }]);
    let m = s.check_scratch();
    assert_eq!(said(&m, "E-DEFINE-RECURSIVE").len(), 1, "{}", s.told(&m));
    assert!(m.bodies.is_empty());
    s.edit(vec![Op::Delete { id: made }]);
    let m = s.check_scratch();
    assert!(m.insts == whole.insts && m.bodies == whole.bodies && m.diags == whole.diags);
}

/// Edits inside a definition reach every instance, and one of an instance only that.
#[test]
fn edits_of_a_definition() {
    let mut s = Site::new(&format!("{PIER}pier p {{ height: 2m }}\npier q at (3m, 0) {{ height: 1m }}\n"));
    s.model();
    s.set("shaft", "size", Some("({width}, {depth} / 2)"));
    let m = s.check_scratch();
    for (path, x) in [("p.shaft", 0.0), ("q.shaft", 3.0)] {
        let (low, high) = bounds(&m, path);
        assert!(close(low.x, x) && close(high.y, 0.3), "{path}");
    }
    s.set("cap_t", "value", Some("20cm"));
    let m = s.check_scratch();
    assert!(close(bounds(&m, "p.shaft").1.z, 1.8) && close(bounds(&m, "q.shaft").1.z, 0.8));
    let height = s.named("height").id.spelled();
    s.set("q", &height, Some("3m"));
    let m = s.check_scratch();
    let tops = ["p.shaft", "q.shaft"].map(|b| bounds(&m, b).1.z);
    assert!(close(tops[0], 1.8) && close(tops[1], 2.8), "{tops:?}");
    assert!(!s.ran().iter().any(|q| q.contains("Envelope") && q.contains("p.shaft")), "{:?}", s.ran());
}

/// A definition of the class `symbol` is only a mark on a drawing: it is not physical, and it is no mistake that it is empty.
#[test]
fn a_symbol_has_no_solids() {
    let (_, m) = good("define outlet as symbol { let r = 5cm }\noutlet o at (1m, 1m)\n");
    assert_eq!(info(&m, "o").state, InstState::Evaluated);
    assert!(m.bodies.is_empty());
}

/// A definition whose own `require` fails blocks nothing but says it for the instance that broke it.
#[test]
fn a_require_in_a_body() {
    let text = "define post {
  param w: Length = 1m
  require w <= 2m, \"too wide\"
  box a { size: (w, 1m, 1m) }
}
post p
post q at (5m, 0) { w: 3m }
";
    let mut s = Site::new(text);
    let m = s.model();
    let codes: Vec<_> = m.diags.iter().map(|d| s.place(d)).collect();
    assert_eq!(codes, ["3:11 E-REQUIRE"], "{}", s.told(&m));
    assert_eq!(m.diags[0].subject, Some(inst(&m, "q")));
}

/// "`void: none` hosts the unit without cutting (a wall light)."
#[test]
fn a_block_that_makes_no_hole() {
    let text = CASEMENT.replace("  let bar", "  void: none\n  let bar");
    let mut s = house_site(&format!("{text}{WALL}casement c in w.right at left(1m)\n"));
    let m = s.model();
    assert_eq!(mistakes(&s, &m), Vec::<String>::new(), "{}", s.told(&m));
    assert!(m.claims.is_empty() && close(volume(&m, "w"), 3.6));
    assert_bounds(&m, "c.frame", (1.0, 0.0, 0.9), (1.8, 0.1, 2.1));
}
