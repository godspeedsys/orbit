//! "Blocking does not spread through cuts and caps: a blocked claimant contributes no claim, and a blocked cap source leaves
//! the block beneath it at its nominal top; in both cases the surviving block gets the note `N-DEGRADED` and is drawn, so one
//! bad parameter does not empty the window while its author iterates" (3.5). And the order in which claims are applied (4.5).

mod engine_common;
use engine_common::house::house;
use engine_common::toys::{cat, CUTS};
use engine_common::*;

use std::sync::Arc;

use orbit_core::diag::{codes, Diag, Severity};
use orbit_core::eval::{InstState, Model};
use orbit_core::kinds::Catalog;

fn read(cat: &Arc<Catalog>, text: &str) -> (Site, Arc<Model>) {
    let mut s = Site::with(cat, text);
    let m = s.model();
    (s, m)
}

fn errors(m: &Model) -> Vec<&'static str> {
    m.diags.iter().filter(|d| d.severity == Severity::Error).map(|d| d.code).collect()
}

fn degraded(m: &Model) -> Vec<&Diag> {
    m.diags.iter().filter(|d| d.code == codes::N_DEGRADED).collect()
}

fn high(m: &Model, block: &str) -> f64 {
    bounds(m, block).1.z
}

const TWO: &str = "level ground at 0\nlevel first at ground + 3m\n";

// ---- Caps ----

/// Whatever is wrong with the floor above, the wall stops at the level and the column at its default height. Each case: the
/// field that is wrong, and what is right in its place. With it the floor, 25 cm thick, is over both.
#[test]
fn every_way_to_lose_a_cover() {
    for (bad, good) in [
        ("floor f on first { outline: rect(1m / 0, 8m) }", "floor f on first { outline: rect(10m, 8m) }"),
        ("floor f on first { outline: rect(10m, 8m), thickness: 1m / 0 }", "floor f on first { outline: rect(10m, 8m) }"),
        ("floor f on gone { outline: rect(10m, 8m) }", "floor f on first { outline: rect(10m, 8m) }"),
        ("floor f on first { outline: rect(10m, 8m), base: 1m / 0 }", "floor f on first { outline: rect(10m, 8m) }"),
    ] {
        let text = |f: &str| {
            format!("{TWO}wall w on ground from (1m, 1m) to (5m, 1m)\ncolumn c on ground at (3m, 3m)\n{f}\n")
        };
        let (s, m) = read(house(), &text(bad));
        assert_eq!(errors(&m).len(), 1, "{bad}\n{}", s.told(&m));
        assert!((high(&m, "w") - 3.0).abs() < 1e-5, "{bad}: the level");
        assert!((high(&m, "c") - 2.7).abs() < 1e-5, "{bad}: the height of a block with nothing over it");
        assert!(m.body(inst(&m, "f")).is_none());
        // One note for each of the two, at its own line, that names the floor.
        let notes = degraded(&m);
        let places: Vec<_> = notes.iter().map(|d| s.place(d)).collect();
        assert_eq!(places.len(), 2, "{bad}\n{}", s.told(&m));
        assert!(places[0].starts_with("3:") && places[1].starts_with("4:"), "{places:?}");
        assert!(notes.iter().all(|d| d.severity == Severity::Note && d.message.contains("`f`")), "{}", s.told(&m));

        let (s, m) = read(house(), &text(good));
        assert!(errors(&m).is_empty() && degraded(&m).is_empty(), "{}", s.told(&m));
        assert!((high(&m, "w") - 2.75).abs() < 1e-5 && (high(&m, "c") - 2.75).abs() < 1e-5);
    }
}

/// The author mends the floor, and breaks it again: the walls follow, as from scratch.
#[test]
fn a_cover_that_comes_and_goes() {
    let text = format!(
        "{TWO}wall w on ground from (1m, 1m) to (5m, 1m)\nfloor f on first {{ outline: rect(10m, 8m), thickness: 25cm }}\n"
    );
    let (mut s, m) = read(house(), &text);
    assert!((high(&m, "w") - 2.75).abs() < 1e-5);
    for (thickness, top) in [("1m / 0", 3.0), ("50cm", 2.5), ("1 / 0", 3.0), ("25cm", 2.75)] {
        s.set("f", "thickness", Some(thickness));
        let m = s.check_scratch();
        assert!((high(&m, "w") - top).abs() < 1e-5, "{thickness}: {}", high(&m, "w"));
        assert_eq!(degraded(&m).len(), usize::from(top == 3.0), "{thickness}\n{}", s.told(&m));
    }
}

/// A floor whose shape is known is no cover of a wall that it is not over, blocked or not.
#[test]
fn a_blocked_cover_that_is_elsewhere() {
    let text = format!(
        "{TWO}wall near on ground from (1m, 1m) to (5m, 1m)\nwall far on ground from (100m, 1m) to (105m, 1m)\n\
         floor f on first {{ outline: rect(10m, 8m), thickness: 1m / 0 }}\n"
    );
    let (s, m) = read(house(), &text);
    let places: Vec<_> = degraded(&m).iter().map(|d| s.place(d)).collect();
    assert!(places.len() == 1 && places[0].starts_with("3:"), "{}", s.told(&m));
    assert_eq!(info(&m, "far").state, InstState::Evaluated);
}

/// The other covers go on counting, and all that are lost are in one note.
#[test]
fn some_of_several_covers() {
    let text = format!(
        "{TWO}level a at 2.5m {{ storey: false }}\nlevel b at 2.2m {{ storey: false }}\n\
         column c on ground at (3m, 3m)\nfloor f on first {{ outline: rect(10m, 8m) }}\n\
         floor g on a {{ outline: rect(1m / 0, 8m) }}\nfloor h on b {{ outline: rect(10m, 8m), thickness: 1m / 0 }}\n"
    );
    let (s, m) = read(house(), &text);
    assert!((high(&m, "c") - 2.75).abs() < 1e-5, "{}", s.told(&m));
    let notes = degraded(&m);
    assert_eq!(notes.len(), 1, "{}", s.told(&m));
    assert!(notes[0].message.contains("`g`") && notes[0].message.contains("`h`"), "{}", notes[0].message);
    assert!(!notes[0].message.contains("`f`"));
}

/// Segments are capped one by one, and the note is one for the block.
#[test]
fn one_note_for_a_ring() {
    let text = format!("{TWO}wall w on ground along rect(10m, 8m)\nfloor f on first {{ outline: rect(1m / 0, 8m) }}\n");
    let (s, m) = read(house(), &text);
    assert_eq!(degraded(&m).len(), 1, "{}", s.told(&m));
    assert_eq!(info(&m, "w").state, InstState::Evaluated);
}

/// A cover that is named and blocked: the wall falls back to the rule. A clause that is itself wrong is the wall's mistake.
#[test]
fn a_declared_cover_that_is_blocked() {
    let text = |under: &str| {
        format!(
            "{TWO}level high at 5m {{ storey: false }}\nwall w on ground from (1m, 1m) to (5m, 1m) under {under}\n\
             floor f on high {{ outline: rect(10m, 8m), thickness: 1m / 0 }}\n"
        )
    };
    let (s, m) = read(house(), &text("f"));
    let at_level = m.diags.iter().any(|d| d.code == codes::N_AUTO_LEVEL && d.message.contains("3.000 m"));
    assert!(at_level && degraded(&m).len() == 1, "{}", s.told(&m));
    let mut s = Site::with(house(), &text("f"));
    s.set("f", "thickness", Some("25cm"));
    s.set("w", "under", Some("1m"));
    let m = s.check_scratch();
    assert!(!errors(&m).is_empty() && m.body(inst(&m, "w")).is_none(), "{}", s.told(&m));
    assert!(m.diags.iter().all(|d| d.code != codes::N_AUTO_LEVEL), "{}", s.told(&m));
}

/// An `auto` top of an enclosing member looks for the next level: one whose elevation is a mistake is passed over.
#[test]
fn a_blocked_level() {
    let text = "level ground at 0\nlevel first at 1m / 0\nlevel second at 6m\nwall w on ground from (1m, 1m) to (5m, 1m)\n\
                column c on ground at (3m, 3m)\n";
    let (s, m) = read(house(), text);
    assert_eq!(errors(&m).len(), 1, "{}", s.told(&m));
    assert!((high(&m, "w") - 6.0).abs() < 1e-5);
    let notes = degraded(&m);
    // No level caps a column.
    assert!(notes.len() == 1 && s.place(notes[0]).starts_with("4:"), "{}", s.told(&m));
    assert!(notes[0].message.contains("`first`"));
}

/// A block that hangs from a cover has no place without it.
#[test]
fn what_stands_on_a_blocked_block_is_blocked() {
    let text = format!("{TWO}floor f on first {{ outline: rect(10m, 8m), thickness: 1m / 0 }}\nbox b on f {{ size: (1m, 1m, 1m) }}\n");
    let (s, m) = read(house(), &text);
    assert_eq!(errors(&m).len(), 1, "{}", s.told(&m));
    assert!(m.body(inst(&m, "b")).is_none() && degraded(&m).is_empty());
}

/// A cover that takes its thickness from the column under it, and the column its top from the cover: that is the author's
/// cycle, and it is told once and not taken for a cover that is lost.
#[test]
fn a_cycle_through_a_cap_is_a_cycle() {
    let text = format!(
        "{TWO}column c on ground at (3m, 3m)\nfloor f on first {{ outline: rect(10m, 8m), thickness: c.top - ground - 2m }}\n\
         wall w on ground from (50m, 1m) to (55m, 1m)\n"
    );
    let (mut s, m) = read(house(), &text);
    assert_eq!(errors(&m), [codes::E_CYCLE], "{}", s.told(&m));
    assert_eq!(info(&m, "w").state, InstState::Evaluated);
    s.set("f", "thickness", Some("25cm"));
    let m = s.check_scratch();
    assert!(errors(&m).is_empty() && (high(&m, "c") - 2.75).abs() < 1e-5, "{}", s.told(&m));
}

// ---- Claims ----

#[test]
fn several_blocked_claimants_are_one_note() {
    let text = "box wall { size: (4m, 1m, 1m) }\ncutter a at (0m, 20m) { into: wall, from: 1m / 0 }\n\
                cutter b at (0m, 30m) { into: wall, from: 1m, to: 2m }\ncutter c at (0m, 40m) { into: wall, to: 1m / 0 }\n";
    let (s, m) = read(cat(), text);
    let notes = degraded(&m);
    assert_eq!(notes.len(), 1, "{}", s.told(&m));
    assert!(notes[0].message.contains("`a`") && notes[0].message.contains("`c`"), "{}", notes[0].message);
    assert!(!notes[0].message.contains("`b`"));
    let left: f64 = body(&m, "wall").cells.iter().map(|c| c.volume()).sum();
    assert!((left - 3.0).abs() < 1e-5, "the claim that is known is applied: {left}");
}

/// "A `Claim`'s regions must be bounded, and the engine rejects one that is not" (5.1). And a hole in a block that the kind does
/// not name among its targets would be missed by that block, so it is refused too. Both are defects of the kind, and the
/// block that would have lost something stands whole.
#[test]
fn claims_that_no_kind_may_make() {
    for (stray, said) in [("endless", "has no end"), ("secret", "does not name among its `targets`")] {
        let text = format!(
            "box wall {{ size: (4m, 1m, 1m) }}\nbox other at (0m, 9m) {{ size: (4m, 1m, 1m) }}\n\
             cutter k at (0m, 20m) {{ into: wall, from: 1m, to: 2m, stray: {stray} }}\n"
        );
        let (s, m) = read(cat(), &text);
        assert_eq!(errors(&m), [codes::E_INTERNAL], "{stray}\n{}", s.told(&m));
        let told = m.diags.iter().find(|d| d.code == codes::E_INTERNAL).unwrap();
        assert!(told.message.contains(said) && told.message.contains("`k`"), "{}", told.message);
        for whole in ["wall", "other"] {
            let left: f64 = body(&m, whole).cells.iter().map(|c| c.volume()).sum();
            assert!((left - 4.0).abs() < 1e-5, "{stray}, {whole}: {left}");
        }
    }
}

// ---- Order of removal (4.5) ----

/// The cutters claim the same slab, 1 m³, one role after another, so all of it is credited to the one applied first.
fn first_of(claims: &[(&str, &str)]) -> (String, Vec<(String, bool)>) {
    let mut text = String::from("box wall { size: (4m, 1m, 1m) }\n");
    for (i, (role, more)) in claims.iter().enumerate() {
        text += &format!("cutter k{i} at (0m, {}m) {{ into: wall, from: 1m, to: 2m, as: {role}{more} }}\n", 20 + 10 * i);
    }
    let (s, m) = read(cat(), &text);
    let mut order = vec![];
    let mut first = String::new();
    for c in &m.claims {
        let volume: f64 = c.removed.iter().map(|c| c.volume()).sum();
        let path = m.insts[&c.claimant].path.clone();
        if volume > 1e-6 {
            assert!((volume - 1.0).abs() < 1e-5 && first.is_empty(), "{text}{}", s.told(&m));
            first = path.clone();
        }
        order.push((path, c.auto));
    }
    (first, order)
}

/// "First hosted voids (openings, bays, niches), then declared claims …, then automatic ones."
#[test]
fn every_role_has_its_place() {
    let place = |role: &str| match role {
        "opening" | "bay" | "niche" => 0,
        "well" | "cut_by" | "fuse" | "room" | "yield" => 1,
        _ => 2,
    };
    for (a, _) in CUTS {
        for (b, _) in CUTS {
            let (first, order) = first_of(&[(a, ""), (b, "")]);
            let swapped = place(b) < place(a);
            let want = if swapped { ["k1", "k0"] } else { ["k0", "k1"] };
            assert_eq!(first, want[0], "{a} then {b}");
            let auto = |k: &str| place(if k == "k0" { a } else { b }) == 2;
            assert_eq!(order, want.map(|k| (k.to_string(), auto(k))), "{a} then {b}");
        }
    }
}

/// A passage is declared by `through`, for the block it names, and automatic in any other.
#[test]
fn a_declared_passage_comes_before_an_automatic_one() {
    let (first, order) = first_of(&[("passage", ""), ("passage", ", through: wall")]);
    assert_eq!(first, "k1");
    assert_eq!(order, [("k1".to_string(), false), ("k0".to_string(), true)]);
    let (first, _) = first_of(&[("passage", ", through: k1"), ("passage", ""), ("well", "")]);
    assert_eq!(first, "k2");
}
