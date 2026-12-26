//! What the queries of stages 1 and 2 read (3.2): each row of its table, the cases that must work, and the cycles that are
//! the author's. A set is all that a query reads, directly or through others, so a read that is forbidden shows wherever it
//! is made. On the kinds of `house.rs`.

mod engine_common;
use engine_common::house::{house, unroofed};
use engine_common::*;

use std::collections::BTreeSet;

use orbit_core::diag::{codes, Severity};
use orbit_core::eval::Model;

fn read(text: &str) -> (Site, std::sync::Arc<Model>) {
    let mut s = Site::with(house(), text);
    let m = s.model();
    (s, m)
}

/// A document without an error or a warning.
fn good(text: &str) -> (Site, std::sync::Arc<Model>) {
    let (s, m) = read(text);
    assert!(m.diags.iter().all(|d| d.severity == Severity::Note), "{text}\n{}", s.told(&m));
    (s, m)
}

fn reads(s: &mut Site, q: &str) -> BTreeSet<String> {
    s.engine.reads_of(q).unwrap_or_else(|| panic!("nothing asked for {q}"))
}

/// Those of the names that begin with one of the words.
fn among(all: &BTreeSet<String>, words: &[&str]) -> Vec<String> {
    all.iter().filter(|q| words.iter().any(|w| q.starts_with(w))).cloned().collect()
}

const HEIGHTS: &[&str] = &["Vertical(", "Top(", "TopSeg(", "Soffit(", "Local(", "Placed("];
const LAYOUTS: &[&str] = &["LevelPlan(", "Rooms(", "RoofLayout(", "Joints("];
const PLACES: &[&str] = &["PlanLocal(", "PlanPlaced(", "Local(", "Placed(", "PlanExtent(", "Footprint(", "Context("];

/// Two storeys with nothing but levels to give the heights, an automatic floor on each level, partitions, a roof on a list, a
/// column, a mass, and a wall with a stated top.
const HOUSE: &str = "level ground at 0\nlevel first at ground + 3m\n\
    wall lower on ground along rect(10m, 8m)\n\
    wall upper on first along rect(10m, 8m)\n\
    floor deck on ground\nfloor loft on first\nroof r on [upper]\n\
    wall p0 on ground from (3m, 1m) to (3m, 7m)\n\
    wall p1 on first from (3m, 1m) to (3m, 7m)\n\
    column c on ground at (6m, 4m)\n\
    extrude core on ground at (7m, 1m) { profile: rect(1m, 1m), plan: encloses, top: first + 1m }\n\
    wall rim on r from (1m, 1m) to (5m, 1m) { height: 90cm }\n\
    window w in p0.right at 3m { width: 1m, height: 1m, sill: 1m }\n\
    group g at (20m, 0m) rotated 30deg {\n  box a on ground at (1m, 1m) { size: (1m, 1m, 1m) }\n\
    box b on a { size: (50cm, 50cm, 50cm) }\n}\n\
    survey ask at (50m, 50m) { of: [lower, upper, deck, loft, r, p0, p1, c, core, rim, w, g.a, g.b], levels: [ground, first] }\n";

const BLOCKS: &[&str] =
    &["lower", "upper", "deck", "loft", "r", "p0", "p1", "c", "core", "rim", "w", "g.a", "g.b"];

// ---- The table of 3.2 ----

/// "`PlanLocal(inst)` … never an elevation."
#[test]
fn plan_places_read_no_height() {
    let (mut s, _) = good(HOUSE);
    // What the toy roof lies over comes from its layout, so it is not of the table's row here.
    for b in BLOCKS.iter().filter(|b| !["rim", "r", "deck", "loft"].contains(b)) {
        for q in ["PlanLocal", "PlanPlaced", "Context", "PlanExtent"] {
            let all = reads(&mut s, &format!("{q}({b})"));
            assert_eq!(among(&all, HEIGHTS), [""; 0], "{q}({b})");
            assert_eq!(among(&all, LAYOUTS), [""; 0], "{q}({b})");
        }
    }
}

/// Own parameters; `PlanLocal` of itself and of the groups and instances above it. Never any `Top` or `Vertical`, any
/// layout.
#[test]
fn footprints() {
    let (mut s, _) = good(HOUSE);
    for b in ["lower", "upper", "p0", "p1", "c", "core", "w", "g.a", "g.b"] {
        let all = reads(&mut s, &format!("Footprint({b})"));
        assert_eq!(among(&all, HEIGHTS), [""; 0], "{b}");
        assert_eq!(among(&all, LAYOUTS), [""; 0], "{b}");
    }
}

/// Own parameters, own `Footprint`, own `Vertical`. Never other members.
#[test]
fn members() {
    let (mut s, _) = good(HOUSE);
    for b in ["lower", "upper", "p0", "p1", "core"] {
        let all = reads(&mut s, &format!("Member({b})"));
        assert_eq!(among(&all, &["Member("]), [""; 0], "{b}");
        let others: Vec<_> = among(&all, &["Footprint(", "Vertical("]);
        let own = [format!("Footprint({b})"), format!("Vertical({b})")];
        assert!(others.iter().all(|q| own.contains(q)), "{b}: {others:?}");
        assert_eq!(among(&all, LAYOUTS), [""; 0], "{b}");
    }
}

/// The resolved `Top` of any member whose top is `auto` (never), nor `Rooms`.
#[test]
fn level_plans() {
    // The parapet encloses here, and it stands on the roof: what it reads of its support is its own affair.
    let house = HOUSE.replace("wall rim on r", "beam rim on r").replace("to (5m, 1m) { height: 90cm }", "to (5m, 1m)");
    let (mut s, _) = good(&house);
    for level in ["ground", "first"] {
        let all = reads(&mut s, &format!("LevelPlan({level})"));
        for w in ["lower", "upper", "p0", "p1"] {
            assert_eq!(among(&all, &[&format!("Top({w})"), &format!("TopSeg({w}")]), [""; 0], "{level}");
        }
        assert_eq!(among(&all, &["Rooms(", "RoofLayout(", "Soffit("]), [""; 0], "{level}");
    }
    // The mass encloses, so its footprint is part of it; the column's is not.
    let all = reads(&mut s, "LevelPlan(first)");
    assert!(all.contains("Footprint(lower)") && all.contains("Footprint(core)"), "{all:?}");
    assert!(!all.contains("Footprint(c)"), "{all:?}");
}

/// "`Footprint` and `Top` of the members named by `on` … Never `LevelPlan` … anything placed on or in the roof."
#[test]
fn roof_layouts() {
    let (mut s, _) = good(HOUSE);
    let all = reads(&mut s, "RoofLayout(r)");
    assert!(all.contains("Footprint(upper)") && all.contains("Top(upper)"), "{all:?}");
    assert_eq!(among(&all, &["LevelPlan(", "Rooms("]), [""; 0]);
    let mentions: Vec<_> = among(&all, &["Vertical(", "Top(", "Footprint("]);
    assert!(mentions.iter().all(|q| !q.contains("(rim)")), "{mentions:?}");
}

/// "Own parameters; the level table; `Top` of the block named by `on` … Never own `Local`, `Placed` and `Footprint`, unless
/// it stands `on` a sloped face."
#[test]
fn verticals() {
    let (mut s, _) = good(HOUSE);
    for b in BLOCKS {
        let all = reads(&mut s, &format!("Vertical({b})"));
        let own: Vec<_> = among(&all, PLACES).into_iter().filter(|q| q.contains(&format!("({b})"))).collect();
        assert_eq!(own, [""; 0], "{b}");
    }
    let slope = "box h { size: (4m, 4m, 1m), tilt: 90deg }\nbox x on h.front at (1m, 50cm) { size: (1m, 20cm, 20cm) }\n";
    let (mut s, _) = good(slope);
    assert!(reads(&mut s, "Vertical(x)").contains("PlanPlaced(x)"), "the one exception");
}

/// "Own `Footprint` and `Vertical`; the level table; `Soffit` of the roofs and of the floors with a written outline … Never
/// `LevelPlan`; any floor whose outline is `auto`; anything of a cover that stands on it." For other kinds also the floors
/// with an automatic outline, "which reads `LevelPlan`".
#[test]
fn automatic_tops() {
    let (mut s, _) = good(HOUSE);
    for w in ["lower", "upper", "p0", "p1"] {
        let all = reads(&mut s, &format!("Top({w})"));
        assert!(all.contains(&format!("Vertical({w})")) && all.contains(&format!("PlanPlaced({w})")), "{all:?}");
        assert_eq!(among(&all, &["LevelPlan(", "Rooms("]), [""; 0], "{w}");
        let floors = |q: &String| q.contains("(deck") || q.contains("(loft");
        let read = among(&all, &["Soffit(", "Footprint(", "Vertical(", "Top("]);
        assert!(!read.iter().any(floors), "{w}: {read:?}");
    }
    let all = reads(&mut s, "Top(upper)");
    let of_roof = among(&all, &["RoofLayout(", "Soffit(r", "Footprint(r)", "Vertical(r)", "Top(r)"]);
    assert_eq!(of_roof, [""; 0], "it stands on it");
    assert!(reads(&mut s, "Top(p1)").contains("RoofLayout(r)"), "and over the partition it counts");
    let all = reads(&mut s, "Top(c)");
    assert!(all.contains("LevelPlan(first)") && all.contains("Soffit(loft over c)"), "{all:?}");
}

/// A row of the table is worth something only when a kind that breaks it is caught: this one's extent reads its own top.
#[test]
fn a_forbidden_read_shows() {
    let toys = engine_common::toys::cat();
    let mut s = Site::with(toys, "peek p { of: b, by: extent, what: top }\nbox b at (0m, 5m) { size: (1m, 1m, 1m) }\n");
    s.model();
    let all = s.engine.reads_of("PlanExtent(p)").unwrap_or_default();
    assert_eq!(among(&all, HEIGHTS), ["Top(b)", "Vertical(b)"]);
}

// ---- The cases that must work ----

/// "A two-storey shell with stated tops, floors with `outline: auto`, and partitions with no stated top on both storeys." And
/// the numbers of all of it.
#[test]
fn a_two_storey_house() {
    let (_, m) = good(HOUSE);
    assert_bounds(&m, "loft", (0., 0., 2.75), (10., 8., 3.));
    // "A partition with no top under an automatic floor has the level as its nominal top and the floor's underside as its
    // built one" (4.5 rule 3).
    assert_bounds(&m, "p0", (2.8, 1., 0.), (3., 7., 2.75));
    assert_bounds(&m, "p1", (2.8, 1., 3.), (3., 7., 5.7));
    assert_bounds(&m, "r", (0., 0., 5.7), (10., 8., 6.));
    assert_bounds(&m, "rim", (1., 1., 6.), (5., 1.2, 6.9));
    assert_bounds(&m, "c", (5.85, 3.85, 0.), (6.15, 4.15, 2.75));
}

/// "`Vertical(plinth)` reads `Top(bed)` and its own size; the stair's rise reads `Top(plinth)`; `Local(plinth)` reads the
/// anchor `plunge.foot`, which reads the stair's `Local`. Nothing returns."
#[test]
fn a_hung_stair_and_its_plinth() {
    let text = "level low at -3m\nlevel living at 1.5m\nbox bed on low at (-20m, -20m) { size: (40m, 40m, 1m) }\n\
                stair plunge from plinth.top to living at (2m, 10m) { pin: top }\n\
                box plinth on bed at plunge.foot - (80cm, 1.2m) { size: (1.6m, 1.5m, 50cm) }\n";
    let (mut s, m) = good(text);
    // The plinth ends at −1.5, so the stair rises 3 m and runs 4.5 back from its end.
    assert_bounds(&m, "plunge", (1.5, 5.5, -1.5), (2.5, 10., 1.5));
    assert_bounds(&m, "plinth", (1.2, 4.3, -2.), (2.8, 5.8, -1.5));
    s.check_scratch();
}

/// "A dormer on a roof that is `on [a, b]`"; here a partition under it and a parapet on it.
#[test]
fn a_roof_on_a_list_of_walls() {
    let text = "level ground at 0\nwall a on ground from (0m, 0m) to (10m, 0m)\n\
                wall b on ground from (10m, 8m) to (0m, 8m)\nroof r on [a, b]\n\
                wall rim on r from (1m, 1m) to (5m, 1m) { height: 90cm }\nwall p on ground from (3m, 1m) to (3m, 7m)\n";
    let (_, m) = good(text);
    assert_bounds(&m, "r", (0., 0., 2.7), (10., 8., 3.));
    assert_bounds(&m, "rim", (1., 1., 3.), (5., 1.2, 3.9));
    assert_bounds(&m, "p", (2.8, 1., 0.), (3., 7., 2.7));
}

/// "`column c on ground at lobby.outline.center`": placed by what the walls make, and read by none of it.
#[test]
fn a_column_in_the_middle_of_an_automatic_floor() {
    let text = "level ground at 0\nlevel first at ground + 3m\nwall w on ground along rect(10m, 8m)\nfloor f on first\n\
                column c on ground at f.plan.center\n";
    let (_, m) = good(text);
    assert_bounds(&m, "c", (4.85, 3.85, 0.), (5.15, 4.15, 2.75));
}

/// "A loop that makes only tiles is therefore never run by a query for walls, however its range is computed."
#[test]
fn a_loop_of_tiles_is_not_run_for_the_walls() {
    let text = |kind: &str| {
        format!(
            "level ground at 0\nlevel first at ground + 3m\nwall w on ground along rect(10m, 8m)\nfloor f on first\n\
             for i in 0..round(f.plan.area / (40m * 1m)) {{\n  {kind} at (i * 2m + 20m, 0m) {}\n}}\n",
            if kind.starts_with("box") { "{ size: (1m, 1m, 1m) }" } else { "{ profile: rect(1m, 1m), height: 1m }" }
        )
    };
    // The range reads the floor, whose outline reads all that encloses.
    let (_, m) = good(&text("box tile"));
    assert_eq!(paths(&m).iter().filter(|p| p.starts_with("tile")).count(), 2);
    // An extrusion may enclose, so to find the walls the loop has to run, and that depends on them.
    let (s, m) = read(&text("extrude tile"));
    assert!(m.diags.iter().any(|d| d.code == codes::E_CYCLE), "{}", s.told(&m));
}

/// "A defined fixture placed `against` a face, and a group centred `on` a block": the extent of the group is known before
/// its place.
#[test]
fn a_group_against_and_on() {
    let group = "box a at (1m, 1m) { size: (2m, 1m, 1m) }\nbox b against a.front { size: (1m, 50cm, 40cm) }\n";
    // Its extent is 2 m by 1.5 m from (1, 1), so its middle is at (2, 1.75).
    let (_, m) = good(&format!("box s at (10m, 10m) {{ size: (6m, 5m, 1m) }}\ngroup g on s {{\n{group}}}\n"));
    assert_bounds(&m, "g.a", (12., 11.75, 0.), (14., 12.75, 1.));
    assert_bounds(&m, "g.b", (12.5, 12.75, 0.), (13.5, 13.25, 0.4));
    // Its back on the south face, which looks south: it is turned half round, with its middle at x = 13.
    let (_, m) = good(&format!("box s at (10m, 10m) {{ size: (6m, 5m, 1m) }}\ngroup g against s.back {{\n{group}}}\n"));
    assert_bounds(&m, "g.a", (12., 9., 0.), (14., 10., 1.));
    assert_bounds(&m, "g.b", (12.5, 8.5, 0.), (13.5, 9., 0.4));
}

/// After each edit of the house the model is the one that a new engine makes of it: nothing that the vertical rule, the
/// layouts or a position on a face reads is missing from what it is remembered to have read.
#[test]
fn edits_of_a_house() {
    let mut s = Site::with(house(), HOUSE);
    s.check_scratch();
    for (block, field, value) in [
        ("first", "at", Some("{ground} + 3.2m")),
        ("lower", "height", Some("2.5m")),
        ("upper", "along", Some("rect(12m, 8m)")),
        ("loft", "outline", Some("rect(5m, 5m)")),
        ("c", "at", Some("(2m, 2m)")),
        ("lower", "height", None),
        ("r", "shape", Some("shed")),
        ("w", "at", Some("left(50cm)")),
        ("p0", "to", Some("{lower}.north.inside")),
        ("core", "plan", Some("none")),
        ("g", "mirror", Some("x")),
        ("r", "shape", Some("flat")),
        ("loft", "outline", None),
        ("p1", "automatic", Some("none")),
        ("r", "outline", Some("rect(3m, 3m)")),
        ("a", "size", Some("(2m, 1m, 30cm)")),
        ("upper", "on", Some("{lower}")),
        ("w", "in", Some("{lower}.south")),
    ] {
        println!("{block}.{field} = {value:?}");
        s.set(block, field, value);
        s.check_scratch();
    }
    // An edit of one box does not work out the tops of the walls again.
    s.set("a", "size", Some("(2m, 1m, 50cm)"));
    s.model();
    let ran = s.ran();
    assert!(ran.iter().any(|q| q == "Top(g.a)"), "{ran:?}");
    let again: Vec<_> = ran.iter().filter(|q| q.starts_with("Top") && !q.contains("(g")).collect();
    assert!(again.is_empty(), "{again:?}");
}

/// The solver of the catalogue is for one rectangle (15.2): a roof that joins another has to wait for the real one.
#[test]
fn a_joined_roof_waits_for_its_solver() {
    let text = "level ground at 0\nwall a on ground along rect(10m, 8m)\nroof r on [a]\nroof s on [a] { joins: r }\n";
    let mut s = Site::with(unroofed(), text);
    let m = s.model();
    let said: Vec<_> = m.diags.iter().filter(|d| d.severity == Severity::Error).collect();
    assert_eq!(said.len(), 1, "{}", s.told(&m));
    assert!(said[0].message.contains("no roof solver"), "{}", said[0].message);
    let state = |b: &str| info(&m, b).state == orbit_core::eval::InstState::Evaluated;
    assert!(!state("s") && state("a"), "{}", s.told(&m));
}

// ---- The cycles that are real ----

fn cycle(text: &str, says: &[&str]) -> Site {
    let (mut s, m) = read(text);
    let found: Vec<_> = m.diags.iter().filter(|d| d.severity == Severity::Error).collect();
    assert_eq!(found.len(), 1, "{text}\n{}", s.told(&m));
    assert_eq!(found[0].code, codes::E_CYCLE);
    for part in says {
        assert!(found[0].message.contains(part), "{} does not say {part}", found[0].message);
    }
    let fix = found[0].fixes.first().map(|f| f.ops.clone());
    s.check_scratch();
    if let Some(ops) = fix {
        s.edit(ops);
    }
    s
}

/// "A wall `along deck.outline` with `deck` automatic: `E-CYCLE`, naming `deck.outline` and the wall's path, with the fix."
/// The output of the toy floor is called `plan`.
#[test]
fn a_wall_along_an_automatic_outline() {
    cycle(
        "level ground at 0\nlevel first at ground + 3m\nwall w on ground along deck.plan { height: 3m }\nfloor deck on first\n",
        &["deck.plan", "w.along", "state its `outline`"],
    );
}

/// "So is a block whose top is `auto` and whose own height is read by something that places it … the fix is to state the
/// top."
#[test]
fn a_width_from_an_automatic_height() {
    let mut s = cycle(
        "level ground at 0\nwall w on ground from (0m, 0m) to (w.height, 0m)\n",
        &["w.top", "w.to", "state its `top`"],
    );
    let m = s.check_scratch();
    assert!(m.diags.is_empty(), "{}", s.told(&m));
    assert_bounds(&m, "w", (0., 0., 0.), (2.7, 0.2, 2.7));
}

/// Neither its place nor its height comes to an end. Both are one mistake, at the `on` that closes the ring.
#[test]
fn two_blocks_on_each_other() {
    cycle(
        "box a on b { size: (1m, 1m, 1m) }\nbox b on a { size: (1m, 1m, 1m) }\n",
        &["the place of `a`", "the place of `b`"],
    );
}

// ---- Targets and bodies ----

/// The blocks that name this one in their `Targets`: the solid reads the `Claims` of those and of no other.
fn claimants(s: &mut Site, target: &str) -> BTreeSet<String> {
    let all = reads(s, &format!("Solid({target})"));
    among(&all, &["Claims("]).iter().map(|q| q["Claims(".len()..q.len() - 1].to_string()).collect()
}

/// "`Targets` is deliberately a superset, computed from parameters, footprints and elevations": "a block with a stated top
/// names every floor and roof whose footprint its own overlaps below that top".
#[test]
fn blocks_that_may_cut_a_floor() {
    let text = "level ground at 0\nlevel first at ground + 3m\nfloor f on first { outline: rect(10m, 8m) }\n\
                wall tower on ground from (1m, 1m) to (5m, 1m) { top: first + 2m }\n\
                wall short on ground from (1m, 2m) to (5m, 2m) { height: 2m }\n\
                wall aside on ground from (1m, 20m) to (5m, 20m) { top: first + 2m }\n\
                wall not on ground from (1m, 3m) to (5m, 3m) { top: first + 2m, automatic: under }\n\
                box pile on ground at (7m, 1m) { size: (1m, 1m, 5m) }\n";
    let (mut s, _) = read(&text.replace("wall not", "wall opted"));
    // A box has a product size: it "has no automatic top" and takes no part.
    assert_eq!(claimants(&mut s, "f"), BTreeSet::from(["tower".to_string()]));
}

/// "`BodyOf`: itself, its fuse group, its roof assembly … reads those parameters only."
#[test]
fn bodies_are_known_from_parameters() {
    let (mut s, _) = good(HOUSE);
    for b in BLOCKS {
        let all = reads(&mut s, &format!("BodyOf({b})"));
        assert_eq!(among(&all, HEIGHTS), [""; 0], "{b}");
        assert_eq!(among(&all, PLACES), [""; 0], "{b}");
        assert_eq!(among(&all, LAYOUTS), [""; 0], "{b}");
    }
    // The two are one, and the third is untouched.
    let (s, m) = read("box a { size: (1m, 1m, 1m) }\nbox b { size: (2m, 1m, 1m), fuse: a }\nbox c at (5m, 0m) { size: (1m, 1m, 1m) }\n");
    assert_eq!(body(&m, "a").members, [inst(&m, "a"), inst(&m, "b")], "{}", s.told(&m));
    assert_eq!(body(&m, "b").id, body(&m, "a").id);
    assert!(m.body(inst(&m, "c")).is_some());
}
