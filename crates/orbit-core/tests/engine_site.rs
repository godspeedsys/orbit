//! "Site blocks yield, and that is the only rule between a site block and a building block" (4.5 rule 6): seats, the room over
//! a floor that is set into the ground, the order among site blocks, and the pairs that are turned round.

mod engine_common;
use engine_common::house::house;
use engine_common::*;

use std::sync::Arc;

use orbit_core::diag::{codes, Severity};
use orbit_core::eval::{Model, RelationKind};
use orbit_core::kinds::VoidRole;

fn good(text: &str) -> (Site, Arc<Model>) {
    let mut s = Site::with(house(), text);
    let m = s.check_scratch();
    assert!(m.diags.iter().all(|d| d.severity != Severity::Error), "{text}{}", s.told(&m));
    sound(&m);
    (s, m)
}

fn is(m: &Model, block: &str, want: f64) {
    let v = volume(m, block);
    assert!((v - want).abs() < 1e-4, "{block}: {v} m3, not {want}");
}

/// Claimant, target, role and volume of every claim but the holes of what is hosted.
fn claims(m: &Model) -> Vec<(String, String, VoidRole, f64)> {
    let name = |i| m.insts[&i].path.clone();
    let taken = |c: &orbit_core::eval::ClaimInfo| (c.removed.iter().map(|c| c.volume()).sum::<f64>() * 1e3).round() / 1e3;
    let site = || m.claims.iter().filter(|c| c.claim.role != VoidRole::Opening);
    let mut all: Vec<_> = site().map(|c| (name(c.claimant), name(c.claim.target), c.claim.role, taken(c))).collect();
    all.sort_by(|a, b| (&a.0, &a.1, a.2 as u8).cmp(&(&b.0, &b.1, b.2 as u8)));
    assert!(site().all(|c| c.auto), "nobody declared them");
    all
}

/// Ground of 10 m by 8 m from 2 m below the datum up to `top`.
fn hill(top: &str) -> String {
    format!("level ground at 0\nlevel first at 3m\nterrain t {{ outline: rect(10m, 8m), base: ground - 2m, top: ground + {top} }}\n")
}

const FLOOR: &str = "floor f on ground { outline: rect(4m, 3m, at: (1m, 1m)) }\n";

/// "A floor set into a hillside is therefore not left with rock lying on it": 12 m² of floor, 25 cm thick.
#[test]
fn a_floor_in_a_hillside() {
    let row = |role, v| ("f".to_string(), "t".to_string(), role, v);
    let (s, m) = good(&format!("{}{FLOOR}", hill("1m")));
    assert_eq!(claims(&m), [row(VoidRole::Seat, 3.0), row(VoidRole::Headspace, 12.0)]);
    is(&m, "t", 240.0 - 15.0);
    let note = said(&m, codes::N_SEATED);
    assert!(note.len() == 1 && note[0].contains("3.000 m³") && note[0].contains("12.000 m³"), "{}", s.told(&m));
    let seated: Vec<_> = m.relations.iter().filter(|r| r.kind == RelationKind::Seated).collect();
    assert_eq!(seated.len(), 1);
    assert!(seated[0].auto && seated[0].clear == 0.0 && seated[0].object == inst(&m, "t"));
    // Up to the next storey level, and the rock over that stays.
    let (_, m) = good(&format!("{}{FLOOR}", hill("5m")));
    assert_eq!(claims(&m)[1], row(VoidRole::Headspace, 36.0));
    // "2.7 m where there is none."
    let (_, m) = good(&format!("{}{FLOOR}", hill("5m").replace("level first at 3m\n", "")));
    assert_eq!(claims(&m)[1], row(VoidRole::Headspace, 32.4));
    // A level that is not a storey does not end a room.
    let (_, m) = good(&format!("level eave at 2m {{ storey: false }}\n{}{FLOOR}", hill("5m")));
    assert_eq!(claims(&m)[1], row(VoidRole::Headspace, 36.0));
}

/// A step below its own level a floor still belongs to it, and its room goes on through it (12.3 as amended).
#[test]
fn a_floor_below_its_level() {
    let (_, m) = good(&format!("{}{}", hill("5m"), FLOOR.replace("{ outline", "{ base: -50cm, outline")));
    let room = claims(&m).iter().find(|c| c.2 == VoidRole::Headspace).unwrap().3;
    // From 50 cm below the datum up to `first`.
    assert_eq!(room, 12.0 * 3.5);
}

/// Where the ground is no higher than the floor there is no room to make, and none where the floor hangs clear of it.
#[test]
fn floors_that_lie_on_the_ground_or_over_it() {
    let (_, m) = good(&format!("{}{FLOOR}", hill("0m")));
    assert_eq!(claims(&m), [("f".into(), "t".into(), VoidRole::Seat, 3.0)]);
    let (_, m) = good(&format!("{}{FLOOR}", hill("(-25cm)")));
    assert!(claims(&m).is_empty());
    let crag = "level ground at 0\nlevel first at 3m\nterrain t { outline: rect(10m, 8m), base: ground + 1m, top: ground + 2m }\n";
    let (_, m) = good(&format!("{crag}{FLOOR}"));
    assert!(claims(&m).is_empty(), "a crag that hangs over a floor that touches no ground");
    // On one ledge, with another that starts at its top beside it.
    let two = "terrain low { outline: rect(10m, 8m), base: ground - 2m, top: ground - 25cm }\nterrain high { outline: rect(3m, 8m), base: ground + 0m, top: ground + 2m }\n";
    let (s, m) = good(&format!("level ground at 0\nlevel first at 3m\n{two}{FLOOR}"));
    assert_eq!(claims(&m), [("f".into(), "high".into(), VoidRole::Headspace, 2.0 * 3.0 * 2.0)]);
    assert!(said(&m, codes::N_SEATED)[0].contains("seated on"), "{}", s.told(&m));
}

/// "Loses the passage of every building block that enters it": its shell, so the ground does not fill a window below grade.
#[test]
fn everything_that_enters_is_seated() {
    let house = "wall w on ground along rect(6m, 5m) { base: -1m, height: 3m }\n\
                 window v in w.south at left(1m) { width: 1m, height: 80cm, sill: 10cm }\n\
                 column c at (8m, 4m) { base: -1m, height: 3m }\nbox b at (8m, 6m) { size: (1m, 1m, 1m), automatic: none }\n";
    let (_, m) = good(&format!("{}{house}", hill("0.5m")));
    let ring = 30.0 - 5.6 * 4.6;
    let of = |who: &str| claims(&m).iter().filter(|c| c.0 == who).map(|c| c.3).sum::<f64>();
    assert!((of("w") - ring * 1.5).abs() < 2e-3);
    assert!((of("c") - 0.09 * 1.5).abs() < 2e-3);
    // Rule 6 is no part of what `automatic` switches.
    assert!((of("b") - 0.5).abs() < 2e-3);
    // The window stands in what its wall took.
    assert_eq!(of("v"), 0.0);
    is(&m, "t", 200.0 - ring * 1.5 - 0.135 - 0.5);
    assert!(m.claims.iter().all(|c| c.claim.role != VoidRole::Headspace), "only a floor makes a room");
}

/// Thin members are seated as runs.
#[test]
fn a_fence_in_the_ground() {
    let (_, m) = good(&format!("{}fence h along polyline((1m, 1m), (5m, 1m)) {{ base: -50cm, height: 2m }}\n", hill("0m")));
    is(&m, "t", 160.0 - 4.0 * 0.05 * 0.5);
}

/// "Water yields to terrain, and otherwise the later yields to the earlier, terrain to terrain and water to water."
#[test]
fn site_blocks_among_themselves() {
    let t = |name: &str, x: f64| format!("terrain {name} {{ outline: rect(4m, 4m, at: ({x}m, 0m)), base: ground + 0m, top: ground + 1m }}\n");
    let w = |name: &str, x: f64| t(name, x).replace("terrain", "water");
    // Each overlaps the one before by one metre, so by 4 m³.
    for (text, whole, cut) in [
        (t("a", 0.) + &t("b", 3.), "a", "b"),
        (t("b", 3.) + &t("a", 0.), "b", "a"),
        (w("a", 0.) + &w("b", 3.), "a", "b"),
        (t("a", 0.) + &w("b", 3.), "a", "b"),
        (w("b", 3.) + &t("a", 0.), "a", "b"),
    ] {
        let (_, m) = good(&format!("level ground at 0\n{text}"));
        is(&m, whole, 16.0);
        is(&m, cut, 12.0);
        assert_eq!(claims(&m), [(whole.into(), cut.into(), VoidRole::Seat, 4.0)], "{text}");
    }
}

/// A site block that names a building block in `through` reverses the direction for that pair (a boulder through a floor).
#[test]
fn a_boulder_through_a_floor() {
    let boulder = "terrain b { outline: rect(1m, 1m, at: (2m, 2m)), base: ground - 1m, top: ground + 1m, through: f }\n";
    for text in [format!("{}{FLOOR}{boulder}", hill("(-1m)")), format!("{}{boulder}{FLOOR}", hill("(-1m)"))] {
        let mut s = Site::with(house(), &text);
        let m = s.model();
        sound(&m);
        is(&m, "f", 3.0 - 0.25);
        is(&m, "b", 2.0);
        assert_eq!(m.claims.len(), 1);
    }
    let turned = format!("{}{}{}", hill("(-1m)"), FLOOR.replace("))", ")), cut_by: b"), boulder.replace(", through: f", ""));
    let (_, m) = good_or_declared(&turned);
    is(&m, "f", 2.75);
    is(&m, "b", 2.0);
}

fn good_or_declared(text: &str) -> (Site, Arc<Model>) {
    let mut s = Site::with(house(), text);
    let m = s.model();
    assert!(m.diags.iter().all(|d| d.severity != Severity::Error), "{text}{}", s.told(&m));
    sound(&m);
    (s, m)
}

/// A seat that is written out is not claimed twice, and the floor still gets its room.
#[test]
fn a_declared_seat() {
    let (_, m) = good_or_declared(&format!("{}{}", hill("1m"), FLOOR.replace("))", ")), through: t")));
    let roles: Vec<_> = m.claims.iter().map(|c| (c.claim.role, c.auto)).collect();
    assert_eq!(roles, [(VoidRole::Passage, false), (VoidRole::Headspace, true)]);
    is(&m, "t", 225.0);
}

/// "Terrain is not a cover and is never stopped under one."
#[test]
fn the_ground_is_never_capped() {
    let (_, m) = good(
        "level ground at 0\nlevel first at 3m\nfloor f on first { outline: rect(4m, 4m) }\n\
         terrain t { outline: rect(2m, 2m, at: (3m, 1m)), base: ground + 0m, top: ground + 6m }\nwall w on ground from (1m, 1m) to (1m, 3m)\n",
    );
    // The floor is seated in the crag and makes its room, 2.7 m high; the ground is cut and not capped.
    is(&m, "t", 24.0 - 2.0 * 0.25 - 2.0 * 2.7);
    is(&m, "w", 0.4 * 2.75);
}

/// An edit of a block that enters the ground reaches the ground.
#[test]
fn a_seat_that_moves() {
    let (mut s, m) = good(&format!("{}box b on ground at (2m, 2m) {{ base: -1m, size: (1m, 1m, 2m) }}\n", hill("0m")));
    is(&m, "t", 160.0 - 1.0);
    s.set("b", "base", Some("-1.5m"));
    is(&s.check_scratch(), "t", 160.0 - 1.5);
    s.set("b", "at", Some("(20m, 2m)"));
    is(&s.check_scratch(), "t", 160.0);
    s.set("b", "at", Some("(9.5m, 2m)"));
    is(&s.check_scratch(), "t", 160.0 - 0.75);
}
