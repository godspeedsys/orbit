//! Bodies and the claims on them (3.2, 4.4, 4.5, 6.5): a claim on any member of a body is a claim on the body. Which blocks
//! are one body, what a hole takes from which of them, holes in a slope, pockets, runs of thin members, and voids that miss.

mod engine_common;
use engine_common::house::house;
use engine_common::*;

use std::collections::BTreeSet;
use std::sync::Arc;

use orbit_core::diag::{codes, Severity};
use orbit_core::eval::{ClaimInfo, Model, RelationKind};
use orbit_core::kinds::VoidRole;
use proptest::prelude::*;

fn read(text: &str) -> (Site, Arc<Model>) {
    let mut s = Site::with(house(), text);
    let m = s.model();
    sound(&m);
    (s, m)
}

fn good(text: &str) -> (Site, Arc<Model>) {
    let (s, m) = read(text);
    assert!(m.diags.iter().all(|d| d.severity != Severity::Error), "{text}{}", s.told(&m));
    (s, m)
}

fn is(m: &Model, block: &str, want: f64) {
    let v = volume(m, block);
    assert!((v - want).abs() < 1e-4, "{block}: {v} m3, not {want}");
}

fn members(m: &Model, block: &str) -> Vec<String> {
    body(m, block).members.iter().map(|i| m.insts[i].path.clone()).collect()
}

fn claims<'a>(m: &'a Model, by: &str) -> Vec<&'a ClaimInfo> {
    let by = inst(m, by);
    m.claims.iter().filter(|c| c.claimant == by).collect()
}

fn taken(c: &ClaimInfo) -> f64 {
    c.removed.iter().map(|c| c.volume()).sum()
}

fn errors(m: &Model) -> Vec<&'static str> {
    m.diags.iter().filter(|d| d.severity == Severity::Error).map(|d| d.code).collect()
}

// ---- Fuse groups ----

/// Three boxes of 2 m that overlap by one metre each, in one body.
const CHAIN: &str = "box a at (0m, 0m) { size: (2m, 1m, 1m) }\nbox b at (1m, 0m) { size: (2m, 1m, 1m), fuse: a }\n\
    box c at (2m, 0m) { size: (2m, 1m, 1m), fuse: b }\n";

/// "Their cells are kept, the overlap is removed from the later block."
#[test]
fn three_blocks_that_are_one() {
    let (_, m) = good(CHAIN);
    assert_eq!(m.bodies.len(), 1);
    assert_eq!(members(&m, "c"), ["a", "b", "c"]);
    is(&m, "a", 2.0);
    is(&m, "b", 1.0);
    is(&m, "c", 1.0);
    // "The overlap is a recorded claim (role `Fuse`, the earlier block on the later)."
    let of = |c: &ClaimInfo| (m.insts[&c.claimant].path.clone(), m.insts[&c.claim.target].path.clone(), c.claim.role, taken(c));
    let all: BTreeSet<_> = m.claims.iter().map(|c| format!("{:?}", of(c))).collect();
    assert_eq!(all.len(), 3, "{all:?}");
    assert!(m.claims.iter().all(|c| c.claim.role == VoidRole::Fuse && !c.auto));
    let whole: f64 = m.claims.iter().map(taken).sum();
    assert!((whole - 2.0).abs() < 1e-5);
}

/// A post that is declared `through` the first of them stands where only the second has its cells.
#[test]
fn a_claim_on_one_member_is_on_the_body() {
    for named in ["a", "b", "c", "[a, c]"] {
        let (_, m) = good(&format!("{CHAIN}box p at (2.25m, 0m) {{ base: -1m, size: (25cm, 1m, 3m), through: {named} }}\n"));
        let left: f64 = ["a", "b", "c"].iter().map(|b| volume(&m, b)).sum();
        assert!((left - 3.75).abs() < 1e-5, "{named}: {left}");
        // Credited once, to the first that takes it, with the cells of the member that lost them.
        let all = claims(&m, "p");
        assert!((all.iter().map(|c| taken(c)).sum::<f64>() - 0.25).abs() < 1e-5, "{named}");
        assert!(all[0].removed.iter().all(|c| c.tag.inst == inst(&m, "b")), "{named}");
        assert!(m.insts[&all[0].claim.target].path == if named.len() == 1 { named } else { "a" });
    }
}

/// One that touches another member only is no claim on anything it misses, and the parents are those of the whole body even
/// when the members' own cells are cut.
#[test]
fn parents_are_of_the_whole_body() {
    let (_, m) = good(&format!("{CHAIN}box p at (3.25m, 25cm) {{ base: -1m, size: (25cm, 50cm, 3m), through: a }}\n"));
    let c = claims(&m, "p")[0];
    let shell = &body(&m, "a").shell;
    assert_eq!(shell.len(), 3);
    for cell in &c.removed {
        assert_eq!((cell.parent, &shell[2].tag), (2, &cell.tag));
    }
    is(&m, "c", 1.0 - 0.25 * 0.5);
}

// ---- Roof assemblies ----

const JOINED: &str = "level ground at 0\nlevel eave at 3m { storey: false }\n\
    roof one on eave { outline: rect(4m, 4m), shape: shed, rise: 0.5 }\n\
    roof two on eave { outline: rect(4m, 4m, at: (2m, 0m)), shape: shed, rise: 0.5, joins: one }\n";

/// "It is cut from every cell of the body, because near a valley or a hip the cells under one member's plane can belong to
/// another, and it is recorded once."
#[test]
fn a_flue_through_a_roof_of_two_members() {
    // Over x = 3.8 m to 4.2 m: half in the first member, half in the second, both 30 cm thick measured upright.
    let (_, m) = good(&format!("{JOINED}box flue on ground at (3.8m, 1m) {{ size: (40cm, 1m, 9m), through: one }}\n"));
    let all = claims(&m, "flue");
    assert_eq!(all.len(), 1);
    assert!((taken(all[0]) - 0.4 * 0.3).abs() < 1e-5, "{}", taken(all[0]));
    let tags: BTreeSet<_> = all[0].removed.iter().map(|c| m.insts[&c.tag.inst].path.clone()).collect();
    assert_eq!(tags, BTreeSet::from(["one".to_string(), "two".to_string()]));
    is(&m, "one", (16.0 - 0.2) * 0.3);
    is(&m, "two", (8.0 - 0.2) * 0.3);
    let joins: Vec<_> = m.relations.iter().filter(|r| r.kind == RelationKind::Joins).collect();
    assert_eq!(joins.len(), 1);
    assert_eq!((joins[0].subject, joins[0].object, joins[0].auto), (inst(&m, "two"), inst(&m, "one"), false));
}

/// A column passes the half of the assembly that it stands under, by itself.
#[test]
fn a_column_through_one_of_two_members() {
    let (s, m) = good(&format!("{JOINED}column c on ground at (5m, 2m) {{ top: 7m }}\n"));
    is(&m, "two", 2.4 - 0.09 * 0.3);
    is(&m, "one", 4.8);
    assert_eq!(said(&m, codes::N_AUTO_CUT).len(), 1, "{}", s.told(&m));
}

// ---- A hole in a slope (6.8) ----

/// "The void is that rectangle extruded along the plane's normal through the thickness `T` only."
#[test]
fn a_skylight() {
    // A slope of 3 in 4, 30 cm thick measured upright, is 24 cm thick.
    let roof = "level eave at 3m { storey: false }\nroof r on eave { outline: rect(10m, 8m), shape: shed, rise: 0.75, thickness: 30cm }\n";
    let (_, m) = good(&format!("{roof}window v in r.slope at (4m, 5m) {{ width: 1.2m, height: 80cm }}\n"));
    is(&m, "r", 80.0 * 0.3 - 1.2 * 0.8 * 0.24);
    let c = claims(&m, "v")[0];
    assert_eq!((c.claim.role, c.claim.face.as_deref(), c.auto), (VoidRole::Opening, Some("slope"), false));
    assert_eq!(c.claim.region.len(), 1);
    assert_eq!(c.claim.region[0].planes.len(), 6, "exactly six planes");
    // Its middle is 5 m up the slope, 4 m to the side of its left end, which is the north one: 12 cm along the normal below.
    let middle = c.removed.iter().fold(orbit_core::num::V3::ZERO, |s, c| s + c.centroid() * c.volume()) / taken(c);
    assert!(near(middle, (4.0 + 0.6 * 0.12, 4.0, 3.3 + 3.0 - 0.8 * 0.12)), "{middle:?}");
    // The guest is 10 cm deep, and stands in its hole.
    is(&m, "v", 1.2 * 0.8 * 0.1);
    let (_, m) = good(&format!("{roof}opening o in r.slope at (4m, 5m) {{ profile: poly((-1m, 0m), (1m, 0m), (0m, 1m)) }}\n"));
    is(&m, "r", 24.0 - 0.24);
}

// ---- A hole that misses its host ----

#[test]
fn a_claim_outside_its_host_is_reported() {
    let wall = "level ground at 0\nwall w on ground from (0m, 0m) to (6m, 0m) { height: 3m }\n";
    let (s, m) = read(&format!("{wall}window v in w.right at left(1m) {{ width: 1m, height: 1m, sill: 4m }}\n"));
    assert_eq!(errors(&m), [codes::E_RANGE]);
    let d = m.diags.iter().find(|d| d.code == codes::E_RANGE).unwrap();
    assert!(d.subject == Some(inst(&m, "v")) && s.place(d).starts_with("3:"), "{}", s.told(&m));
    assert!(d.message.contains("`w`"), "{}", d.message);
    is(&m, "w", 3.6);
    // The second of two in one place has nothing left to take.
    let twice = "window a in w.right at left(1m) { width: 1m, height: 1m }\nwindow b in w.right at left(1m) { width: 1m, height: 1m }\n";
    let (s, m) = read(&format!("{wall}{twice}"));
    assert_eq!(errors(&m), [codes::E_RANGE], "{}", s.told(&m));
}

// ---- Beams that bear (rule 5) ----

const PIERS: &str = "box a at (0m, 0m) { size: (1m, 4m, 2m) }\nbox b at (6m, 0m) { size: (1m, 4m, 2m) }\n";

/// "Claims its own pocket in the block that owns the face (role `Pocket`, `N-AUTO-CUT`)."
#[test]
fn a_beam_with_two_pockets() {
    let beam = |more: &str| format!("{PIERS}beam x from a.right to b.left at start(1m) {{ base: 1m, {more} }}\n");
    let (s, m) = good(&beam("bear: 20cm"));
    // It is 10 cm by 20 cm, and 5 m long between the faces.
    is(&m, "x", 5.4 * 0.02);
    for pier in ["a", "b"] {
        is(&m, pier, 8.0 - 0.2 * 0.02);
        let r = m.relations.iter().find(|r| r.object == inst(&m, pier) && r.kind == RelationKind::Bears).unwrap();
        assert!(r.auto && r.subject == inst(&m, "x"));
    }
    assert!(m.claims.iter().all(|c| c.claim.role == VoidRole::Pocket && c.auto) && m.claims.len() == 2);
    assert_eq!(said(&m, codes::N_AUTO_CUT).len(), 2, "{}", s.told(&m));
    // "`under` … switches off automatic passing (the passing half of rule 3, and rule 5)."
    for off in ["bear: 20cm, automatic: under", "bear: 20cm, automatic: none", "bear: 0m"] {
        let (_, m) = good(&beam(off));
        assert!(m.claims.is_empty(), "{off}");
    }
    // One that is written out is that alone.
    let (_, m) = good(&beam("bear: 20cm, through: a"));
    let roles: Vec<_> = m.claims.iter().map(|c| (c.claim.role, c.auto)).collect();
    assert_eq!(roles, [(VoidRole::Passage, false), (VoidRole::Pocket, true)]);
}

// ---- Thin members ----

/// "Passes as the convex hull of each run instead, so a window wall through a slab leaves a clean slot."
#[test]
fn a_run_of_posts_leaves_a_slot() {
    let text = |path: &str, clear: &str| {
        format!(
            "box slab at (-1m, -1m) {{ size: (6m, 6m, 20cm), base: 40cm }}\n\
             fence h along polyline({path}) {{ height: 1m, through: slab{clear} }}\n"
        )
    };
    let one = "(0m, 0m), (4m, 0m)";
    let (_, m) = good(&text(one, ""));
    is(&m, "h", 5.0 * 0.05 * 0.05);
    is(&m, "slab", 7.2 - 4.0 * 0.05 * 0.2);
    assert_eq!(claims(&m, "h")[0].claim.region.len(), 1);
    // "Grown by the relation's `clear`": 5 cm on every side.
    let (_, m) = good(&text(one, ", clear: 5cm"));
    is(&m, "slab", 7.2 - 4.1 * 0.15 * 0.2);
    // A run for each edge: one slot along x, and one along y from the second post on.
    let (_, m) = good(&text("(0m, 0m), (4m, 0m), (4m, 4m)", ""));
    assert_eq!(claims(&m, "h")[0].claim.region.len(), 2);
    is(&m, "slab", 7.2 - 0.2 * 0.05 * (4.0 + 3.0));
    // Turned with its group.
    let turned = "box slab at (-9m, -9m) { size: (18m, 18m, 20cm), base: 40cm }\ngroup g rotated 25deg {\n\
                  fence h along polyline((0m, 0m), (4m, 0m)) { height: 1m, through: slab }\n}\n";
    let (_, m) = good(turned);
    // Against the cells before the cut: over 324 m2 the rounding of the slab's own thickness is worth more than the slot.
    let before: f64 = body(&m, "slab").shell.iter().map(|c| c.volume()).sum();
    assert!((before - volume(&m, "slab") - 4.0 * 0.05 * 0.2).abs() < 1e-5);
}

// ---- Order ----

proptest! {
    #![proptest_config(ProptestConfig { cases: 40, failure_persistence: None, ..ProptestConfig::default() })]

    /// "A later claim is clipped by the earlier ones, so no volume is counted twice": in whatever order the claimants stand in
    /// the document, the slab that is left is the same, and what they took is what it lost.
    #[test]
    fn the_order_of_claims_changes_no_solid(
        boxes in prop::collection::vec((0.0..5.0f64, 0.0..5.0f64, 0.2..2.0f64, 0.2..2.0f64, 0..90i32), 2..7), by in 1..6usize,
    ) {
        let line = |(i, (x, y, w, d, turn)): (usize, &(f64, f64, f64, f64, i32))| {
            format!("box p{i} at ({x:.3}m, {y:.3}m) rotated {turn}deg {{ base: -1m, size: ({w:.3}m, {d:.3}m, 3m), through: slab }}\n")
        };
        let mut lines: Vec<String> = boxes.iter().enumerate().map(line).collect();
        let slab = "box slab { size: (6m, 6m, 1m) }\n";
        let left = |lines: &[String]| {
            let (_, m) = read(&format!("{slab}{}", lines.concat()));
            let left = m.body(inst(&m, "slab")).map_or(0.0, |b| b.cells.iter().map(|c| c.volume()).sum::<f64>());
            let gone: f64 = m.claims.iter().map(taken).sum();
            (left, gone)
        };
        let (first, gone) = left(&lines);
        prop_assert!((first + gone - 36.0).abs() < 1e-4);
        let by = by % lines.len();
        lines.rotate_left(by);
        let (second, _) = left(&lines);
        lines.reverse();
        let (third, _) = left(&lines);
        prop_assert!((first - second).abs() < 1e-4 && (first - third).abs() < 1e-4, "{} {} {}", first, second, third);
    }
}

/// In a fixed order: hosted voids, then declared claims, then automatic ones, over the members of a body too.
#[test]
fn the_order_of_removal_in_a_body() {
    let text = "level ground at 0\nlevel first at 3m\nfloor f on first { outline: rect(4m, 4m) }\n\
                floor g on first { outline: rect(4m, 4m, at: (4m, 0m)), fuse: f }\n\
                column c on ground at (6m, 2m) { top: 5m }\n\
                box p on ground at (5m, 1m) { size: (2m, 2m, 5m), through: f }\n";
    let (_, m) = read(text);
    let order: Vec<_> = m.claims.iter().filter(|c| c.claim.role != VoidRole::Fuse).map(|c| m.insts[&c.claimant].path.clone()).collect();
    assert_eq!(order, ["p", "c"], "what is declared goes first, wherever it stands");
    is(&m, "g", (16.0 - 4.0) * 0.25);
    assert_eq!(said(&m, codes::N_AUTO_CLEAR).len(), 1);
}
