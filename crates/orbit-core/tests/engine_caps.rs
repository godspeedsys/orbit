//! What a block does under the covers over it, as solids: the capping formula of 4.5 under slopes and assemblies, the walls
//! that follow the roof on them (rule 4, 6.6), and rule 3 where the cover slopes or the block is built in bands. Every volume
//! is worked out by hand.

mod engine_common;
use engine_common::house::{house, jointed};
use engine_common::*;

use std::sync::Arc;

use orbit_core::diag::{codes, Severity};
use orbit_core::eval::{Model, RelationKind};
use orbit_core::kinds::{Catalog, VoidRole};
use proptest::prelude::*;

fn with(cat: &Arc<Catalog>, text: &str) -> (Site, Arc<Model>) {
    let mut s = Site::with(cat, text);
    let m = s.model();
    assert!(m.diags.iter().all(|d| d.severity != Severity::Error), "{text}{}", s.told(&m));
    sound(&m);
    (s, m)
}

fn good(text: &str) -> (Site, Arc<Model>) {
    with(house(), text)
}

fn is(m: &Model, block: &str, want: f64) {
    let v = volume(m, block);
    assert!((v - want).abs() < 1e-4, "{block}: {v} m3, not {want}");
}

fn cells(m: &Model, block: &str) -> usize {
    let id = inst(m, block);
    body(m, block).cells.iter().filter(|c| c.tag.inst == id).count()
}

/// Whether an automatic relation of `kind` stands between two blocks.
fn auto(m: &Model, kind: RelationKind, a: &str, b: &str) -> bool {
    let (a, b) = (inst(m, a), inst(m, b));
    m.relations.iter().any(|r| r.auto && r.kind == kind && r.subject == a && r.object == b)
}

// ---- Rule 4: "a wall also follows any roof that is `on` it" ----

/// A ring 10 m by 8 m, 20 cm thick and 3 m high, under a shed that rises by half a metre for every metre.
const SHED: &str = "level ground at 0\nwall w on ground along rect(10m, 8m) { height: 3m }\nroof r on [w] { shape: shed, rise: 0.5 }\n";

/// "An eave wall's top is bevelled to the slope …; under a shed the low wall is bevelled, the high wall follows the plane, the
/// side walls are trapezoids", each a single convex cell.
#[test]
fn walls_follow_the_roof_on_them() {
    let (s, m) = good(&format!("{SHED}probe q at (90m, 90m) {{ elev: w.top }}\n"));
    // The ring has 80 − 9.6 · 7.6 = 7.04 m² of plan, evenly to both sides of x = 5 m, where the underside is at 5.5 m.
    is(&m, "w", 7.04 * 5.5);
    assert_eq!(cells(&m, "w"), 4);
    for c in &body(&m, "w").cells {
        let (low, high) = (c.aabb().min, c.aabb().max);
        // The highest point of each is where the underside is over its eastern side, the sill is level.
        assert!((high.z - (3.0 + 0.5 * high.x)).abs() < 1e-5 && low.z == 0.0, "{low:?} {high:?}");
    }
    // Its nominal top stays where it was stated.
    let row = &m.presentations[&inst(&m, "q")].row;
    assert!(row.iter().any(|(n, v)| &**n == "elev" && *v == orbit_core::value::Value::Elev(3.0)), "{row:?}");
    assert!(auto(&m, RelationKind::Under, "w", "r"), "{}", s.told(&m));
}

/// "`automatic: through` on a wall opts it out of capping."
#[test]
fn a_wall_that_opts_out_of_the_roof_on_it() {
    for how in ["through", "none"] {
        let (_, m) = good(&SHED.replace("height: 3m }", &format!("height: 3m, automatic: {how} }}")));
        is(&m, "w", 7.04 * 3.0);
        assert!(!auto(&m, RelationKind::Under, "w", "r"));
        let facts = &info(&m, "w").facts.facts;
        assert!(facts.contains(&("automatic".into(), how.into())), "the opt-out is for the report: {facts:?}");
    }
    let (_, m) = good(&SHED.replace("height: 3m }", "height: 3m, automatic: under }"));
    is(&m, "w", 7.04 * 5.5);
}

/// A roof on walls of two heights is on the higher; the lower rises to it.
#[test]
fn walls_of_two_heights() {
    let (_, m) = good(
        "level ground at 0\nwall a on ground from (0m, 0m) to (4m, 0m) { height: 3m }\n\
         wall b on ground from (4m, 4m) to (0m, 4m) { height: 2m }\nroof r on [a, b]\n",
    );
    is(&m, "a", 0.8 * 3.0);
    is(&m, "b", 0.8 * 3.0);
}

/// "A blocked cap source leaves the block beneath it at its nominal top … and the model still fails" (3.5).
#[test]
fn a_blocked_roof_leaves_its_walls() {
    let mut s = Site::with(house(), &SHED.replace("rise: 0.5", "thickness: 1m / 0"));
    let m = s.model();
    is(&m, "w", 7.04 * 3.0);
    let said = said(&m, codes::N_DEGRADED);
    assert!(said.len() == 1 && said[0].contains("`r`"), "{}", s.told(&m));
    assert!(m.diags.iter().any(|d| d.severity == Severity::Error));
    s.set("r", "thickness", Some("20cm"));
    is(&s.check_scratch(), "w", 7.04 * 3.0 + 7.04 * 2.5);
}

/// "The dormer's walls are … capped by the dormer's own cover" (6.7), whatever they say of the vertical rule, and no other
/// wall is.
#[test]
fn walls_that_are_generated_with_their_cover() {
    // A ring of 12 − 3.6 · 2.6 = 2.64 m², evenly about x = 2 m, where the underside is at 3.5 m.
    for (more, height) in [("", 3.5), ("automatic_walls: none", 3.5), ("rise: 0", 2.5), ("rise: 1", 4.5)] {
        let (s, m) = good(&format!("lantern l at (1m, 1m) {{ {more} }}\nwall w from (2m, 2.5m) to (4m, 2.5m) {{ height: 6m }}\n"));
        is(&m, "l.walls", 2.64 * height);
        is(&m, "l", 12.0 * 0.2);
        assert_eq!(cells(&m, "l.walls"), 4);
        assert!(auto(&m, RelationKind::Under, "l.walls", "l"), "{more}: {}", s.told(&m));
        // One that merely stands in it ends where it says, and nothing speaks of a cover.
        is(&m, "w", 0.2 * 2.0 * 6.0);
        assert_eq!(m.claims.len(), 0, "{more}");
    }
}

// ---- Assemblies: `Cover` is the region `z <= U` ----

/// Two sheds of one assembly from x = 0 and from x = 2 m, both 4 m long and 4 m deep, rising alike from 3 m: the underside is
/// that of the first up to x = 4 m, and that of the second from there.
const JOINED: &str = "level eave at 3m { storey: false }\n\
    roof one on eave { outline: rect(4m, 4m), shape: shed, rise: 0.5 }\n\
    roof two on eave { outline: rect(4m, 4m, at: (2m, 0m)), shape: shed, rise: 0.5, joins: one }\n";

#[test]
fn under_two_roofs_that_are_one() {
    // ∫ 3 + x/2 from 0.5 to 4 is 14.4375, ∫ 2 + x/2 from 4 to 5.5 is 6.5625.
    for named in ["one", "two", "[one, two]", "[two, one]"] {
        let (_, m) = good(&format!("{JOINED}wall w from (0.5m, 2m) to (5.5m, 2m) {{ height: 1m, under: {named} }}\n"));
        is(&m, "w", 0.2 * 21.0);
    }
    // The first is 0.3 m thick measured upright and keeps all of its 16 m²; of the second the half beyond is left.
    let (_, m) = good(JOINED);
    is(&m, "one", 16.0 * 0.3);
    is(&m, "two", 8.0 * 0.3);
    assert_eq!(m.bodies.len(), 1);
}

/// Two covers that are not one roof: "this block is built up to X" holds of each.
#[test]
fn under_two_roofs_that_are_two() {
    let text = JOINED.replace(", joins: one", "").replace("roof one", "box one2 at (90m, 0m) { size: (1m, 1m, 1m) }\nroof one");
    let mut s = Site::with(house(), &format!("{text}wall w from (0.5m, 2m) to (5.5m, 2m) {{ height: 1m, under: [one, two] }}\n"));
    // Where both lie over it the lower one counts: ∫ 3 + x/2 from 0.5 to 2 is 5.4375, ∫ 2 + x/2 from 2 to 5.5 is 13.5625.
    let m = s.model();
    is(&m, "w", 0.2 * 19.0);
}

// ---- Partial cover ----

/// "A stone wall with a stated top that is declared `under` a slab it runs out past is therefore capped under the slab and
/// keeps its own height beyond; `W-CAP-PARTIAL` reports it."
#[test]
fn a_partial_cover_is_reported() {
    let text = |h: &str| {
        format!("box slab at (0m, 0m) {{ size: (2m, 2m, 20cm), base: 2.5m }}\nbox b at (0m, 0m) {{ size: (3m, 1m), height: {h}, under: slab }}\n")
    };
    for (h, beyond, told) in [("2m", 2.0, true), ("4m", 4.0, true), ("2.5m", 2.5, false)] {
        let (s, m) = good(&text(h));
        is(&m, "b", 2.0 * 2.5 + beyond);
        let found = said(&m, codes::W_CAP_PARTIAL);
        assert_eq!(found.len(), usize::from(told), "{h}: {}", s.told(&m));
        assert!(!told || found[0].contains("at 2.500 m under `slab`"), "{found:?}");
    }
    // Wholly under it there is nothing to say.
    let (_, m) = good(&text("2m").replace("(3m, 1m)", "(2m, 1m)"));
    assert!(said(&m, codes::W_CAP_PARTIAL).is_empty());
}

/// "A garden wall that runs out from under the eaves keeps its own top beyond them."
#[test]
fn a_garden_wall() {
    let (_, m) = good(
        "level eave at 3m { storey: false }\nroof r on eave { outline: rect(4m, 4m), shape: shed, rise: 0.5 }\n\
         wall w from (2m, 2m) to (7m, 2m) { height: 2m, under: r }\n",
    );
    // Up to the slope over 2 m, 4.5 m high in the mean, and 3 m at 2 m.
    is(&m, "w", 0.2 * (2.0 * 4.5 + 3.0 * 2.0));
    assert_eq!(cells(&m, "w"), 2);
    let found = said(&m, codes::W_CAP_PARTIAL);
    assert!(found.len() == 1 && found[0].contains("between 4.000 m and 5.000 m under `r`"), "{found:?}");
}

// ---- Rule 3 under a slope ----

/// A shed over 10 m by 8 m from 3 m up, 30 cm thick measured upright, and a column 30 cm square round (4 m, 4 m): the underside
/// over it runs from 4.925 m to 5.075 m, and the top surface up to 5.375 m.
fn column(top: &str) -> String {
    format!(
        "level ground at 0\nlevel eave at 3m {{ storey: false }}\nroof r on eave {{ outline: rect(10m, 8m), shape: shed, rise: 0.5 }}\n\
         column c on ground at (4m, 4m) {{ top: {top} }}\n"
    )
}

#[test]
fn a_column_ends_in_a_slope_or_passes() {
    let (foot, roof) = (0.09, 80.0 * 0.3);
    for (top, height, passes) in [
        ("4m", 4.0, false),
        // It reaches the underside where that is lowest: 15 cm of it are cut, by 3.75 cm in the mean.
        ("5m", 5.0 - 0.0375 / 2.0, false),
        ("5.2m", 5.0, false),
        ("5.37m", 5.0, false),
        ("5.38m", 5.38, true),
        ("7m", 7.0, true),
    ] {
        let (s, m) = good(&column(top));
        is(&m, "c", foot * height);
        is(&m, "r", roof - if passes { foot * 0.3 } else { 0.0 });
        assert_eq!(said(&m, codes::N_AUTO_CUT).len(), usize::from(passes), "{top}: {}", s.told(&m));
        assert_eq!(said(&m, codes::N_AUTO_UNDER).len(), usize::from(!passes && top != "4m"), "{top}: {}", s.told(&m));
        assert_eq!(auto(&m, RelationKind::Under, "c", "r"), !passes && top != "4m", "{top}");
        assert_eq!(auto(&m, RelationKind::Through, "c", "r"), passes, "{top}");
    }
}

/// A mass that stands on the slope is over it, and one whose top follows the slope is cut to it once.
#[test]
fn what_does_not_cross_a_slope() {
    let (_, m) = good(&column("7m").replace(
        "column c on ground at (4m, 4m) { top: 7m }",
        "extrude c on r.slope at (4m, 4m) { profile: rect(1m, 1m), height: 2m }",
    ));
    is(&m, "r", 24.0);
    assert!(m.claims.is_empty());
    let (s, m) = good(&column("auto"));
    is(&m, "c", 0.09 * 5.0);
    assert_eq!(said(&m, codes::N_AUTO_UNDER).len(), 1, "{}", s.told(&m));
}

// ---- Walls in bands (4.6) ----

/// A wall 6 m long: up to 1 m with a gap of 50 cm, above that from x = 1 m on.
fn banded(more: &str) -> String {
    format!("level ground at 0\nwall w on ground from (0m, 0m) to (6m, 0m) {{ {more} }}\n")
}

#[test]
fn joints_cut_the_wall() {
    let (_, m) = with(jointed(), &banded("height: 3m"));
    is(&m, "w", 0.2 * (5.5 * 1.0 + 5.0 * 2.0));
    // The stub butts everything square.
    let (_, m) = good(&banded("height: 3m"));
    is(&m, "w", 0.2 * 6.0 * 3.0);
}

/// What grows is the uppermost band; under a cover that is lower than the first both are cut.
#[test]
fn a_banded_wall_under_a_cover() {
    let slab = |z: &str| format!("box s at (-1m, -1m) {{ size: (8m, 3m, 20cm), base: {z} }}\n");
    let (_, m) = with(jointed(), &format!("{}{}", banded("height: 3m, under: s"), slab("4m")));
    is(&m, "w", 0.2 * (5.5 * 1.0 + 5.0 * 3.0));
    let (_, m) = with(jointed(), &format!("{}{}", banded("height: 3m, under: s"), slab("60cm")));
    is(&m, "w", 0.2 * 5.5 * 0.6);
}

/// What ends in a floor is the wall and not the band that happens to end there (rule 3).
#[test]
fn a_banded_wall_in_a_floor() {
    let floor = "level tray at 1.5m { storey: false }\nfloor f on tray { outline: rect(8m, 3m, at: (-1m, -1m)), thickness: 1m }\n";
    let whole = 24.0;
    // Its bands meet inside the slab, which lies from 50 cm to 1.5 m.
    let (_, m) = with(jointed(), &format!("{}{floor}", banded("height: 1.4m")));
    is(&m, "w", 0.2 * 5.5 * 0.5);
    is(&m, "f", whole);
    let (_, m) = with(jointed(), &format!("{}{floor}", banded("height: 3m")));
    is(&m, "w", 0.2 * (5.5 * 1.0 + 5.0 * 2.0));
    is(&m, "f", whole - 0.2 * (5.5 * 0.5 + 5.0 * 0.5));
    assert_eq!(m.claims.len(), 1);
}

/// "Every physical kind offers a cover: by default the region below each cell of its envelope": below all of them, where they
/// lie over each other.
#[test]
fn under_a_block_of_two_layers() {
    let text = "wall lintel from (0m, 0m) to (6m, 0m) { height: 2m, base: 3m }\nbox b { size: (6m, 20cm), height: 1m, under: lintel }\n";
    let (_, m) = with(jointed(), text);
    // In the gap of the lower layer it goes on to the upper one, at 4 m.
    is(&m, "b", 0.2 * (5.5 * 3.0 + 0.5 * 4.0));
}

// ---- Any block under any shed ----

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, failure_persistence: None, ..ProptestConfig::default() })]

    /// A box that is declared under a shed, wherever it lies: over the part of its plan that the shed covers it is built to the
    /// slope, and beside that it keeps its height.
    #[test]
    fn a_box_under_a_shed(
        x in -3.0..11.0f64, w in 0.5..5.0f64, h in 0.5..6.0f64, rise in 0.05..1.5f64,
    ) {
        let text = format!(
            "level eave at 3m {{ storey: false }}\n\
             box b at ({x:.3}m, 1m) {{ size: ({w:.3}m, 2m), height: {h:.3}m, under: r }}\n\
             roof r on eave {{ outline: rect(10m, 8m), shape: shed, rise: {rise:.3} }}\n"
        );
        let mut s = Site::with(house(), &text);
        let m = s.model();
        sound(&m);
        let round = |v: f64| (v * 1000.0).round() / 1000.0;
        let (x, w, h, rise) = (round(x), round(w), round(h), round(rise));
        let (a, b) = (x.clamp(0.0, 10.0), (x + w).clamp(0.0, 10.0));
        let slope = |x: f64| 3.0 * x + rise * x * x / 2.0;
        let want = 2.0 * (slope(b) - slope(a) + (w - (b - a)) * h);
        prop_assert!((volume(&m, "b") - want).abs() < 2e-3, "{} {}", volume(&m, "b"), want);
    }

    /// A column of any height by the slope: it takes from the roof what it passes, or ends under it; the two never overlap.
    #[test]
    fn a_column_of_any_height(top in 2.0..8.0f64, x in 1.0..9.0f64) {
        let mut s = Site::with(house(), &column(&format!("{top:.3}m")).replace("(4m, 4m)", &format!("({x:.3}m, 4m)")));
        let m = s.model();
        sound(&m);
        let (top, x) = ((top * 1000.0).round() / 1000.0, (x * 1000.0).round() / 1000.0);
        let (low, high) = (3.0 + 0.5 * (x - 0.15), 3.0 + 0.5 * (x + 0.15));
        prop_assume!([low, high, high + 0.3].iter().all(|z| (top - z).abs() > 1e-3));
        let passes = top > high + 0.3;
        let height = if passes || top < low {
            top
        } else if top > high {
            (low + high) / 2.0
        } else {
            // Level where the slope is over it, and sloped where not.
            let share = (top - low) / (high - low);
            top - share * (top - low) / 2.0
        };
        prop_assert!((volume(&m, "c") - 0.09 * height).abs() < 1e-4);
        let lost = 24.0 - volume(&m, "r");
        let hole = if passes { 0.09 * 0.3 } else { 0.0 };
        prop_assert!((lost - hole).abs() < 1e-4);
        prop_assert!(m.claims.iter().all(|c| c.claim.role == VoidRole::Passage));
    }
}
