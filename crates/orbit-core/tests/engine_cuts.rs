//! "An intended intersection is declared, and the declaration removes the shared volume from one side" (4.5): `through`,
//! `cut_by`, `clear`, `fuse`, and `under` as far as it trims. The volumes are worked out by hand.

mod engine_common;
use engine_common::house::house;
use engine_common::*;

use std::sync::Arc;

use orbit_core::diag::{codes, Severity};
use orbit_core::eval::{Model, RelationKind};
use orbit_core::kinds::VoidRole;

fn read(text: &str) -> (Site, Arc<Model>) {
    let mut s = Site::with(house(), text);
    let m = s.model();
    (s, m)
}

/// A document without an error, whose bodies are sound.
fn good(text: &str) -> (Site, Arc<Model>) {
    let (s, m) = read(text);
    assert!(m.diags.iter().all(|d| d.severity != Severity::Error), "{text}{}", s.told(&m));
    sound(&m);
    (s, m)
}

fn is(m: &Model, block: &str, want: f64) {
    let v = volume(m, block);
    assert!((v - want).abs() < 1e-4, "{block}: {v} m3, not {want}");
}

/// Claimant, target, role, whether it is automatic, and what it took.
fn claims(m: &Model) -> Vec<(String, String, VoidRole, bool, f64)> {
    let name = |i| m.insts[&i].path.clone();
    let taken = |c: &orbit_core::eval::ClaimInfo| {
        (c.removed.iter().map(|c| c.volume()).sum::<f64>() * 1e4).round() / 1e4
    };
    m.claims.iter().map(|c| (name(c.claimant), name(c.claim.target), c.claim.role, c.auto, taken(c))).collect()
}

/// A slab of 4 m by 4 m, 1 m thick, and a post of 1 m by 1 m by 3 m in the middle of it.
fn post(slab: &str, post: &str) -> String {
    format!(
        "box s {{ size: (4m, 4m, 1m){slab} }}\nbox p at (1.5m, 1.5m) {{ base: -1m, size: (1m, 1m, 3m){post} }}\n"
    )
}

// ---- through, cut_by, clear ----

#[test]
fn a_passage() {
    // Undeclared, nobody gives way.
    let (_, m) = good(&post("", ""));
    is(&m, "s", 16.0);
    assert!(m.claims.is_empty());
    let (_, m) = good(&post("", ", through: s"));
    is(&m, "s", 15.0);
    is(&m, "p", 3.0);
    assert_eq!(claims(&m), [("p".into(), "s".into(), VoidRole::Passage, false, 1.0)]);
    // "The same relation declared from the other side."
    let (_, m) = good(&post(", cut_by: p", ""));
    is(&m, "s", 15.0);
    assert_eq!(claims(&m), [("p".into(), "s".into(), VoidRole::CutBy, false, 1.0)]);
    // Said from both sides it is one hole.
    let (_, m) = good(&post(", cut_by: p", ", through: s"));
    is(&m, "s", 15.0);
    assert_eq!(m.claims.len(), 1);
}

/// "`clear: d` grows the passage by `d` on every side."
#[test]
fn a_passage_with_room() {
    let (_, m) = good(&post("", ", through: s, clear: 15cm"));
    is(&m, "s", 16.0 - 1.3 * 1.3);
    is(&m, "p", 3.0);
    // From the side of the slab it is still the post's room.
    let (_, m) = good(&post(", cut_by: p", ", clear: 15cm"));
    is(&m, "s", 16.0 - 1.3 * 1.3);
    // One that ends in the slab leaves room at its end too: 50 cm deep, and 10 cm more.
    let pocket = "box s { size: (4m, 4m, 1m) }\nbox p at (1.5m, 1.5m) { base: 50cm, size: (1m, 1m, 3m), through: s, clear: 10cm }\n";
    let (_, m) = good(pocket);
    is(&m, "s", 16.0 - 1.2 * 1.2 * 0.6);
}

#[test]
fn a_passage_through_several_and_through_a_group() {
    let text = "group g {\n  box a { size: (2m, 2m, 1m) }\n  box b { size: (2m, 2m, 1m), base: 2m }\n}\n\
                box c at (10m, 0m) { size: (2m, 2m, 1m) }\nbox p at (50cm, 50cm) { size: (1m, 1m, 5m), through: X }\n";
    let (_, m) = good(&text.replace('X', "g"));
    is(&m, "g.a", 3.0);
    is(&m, "g.b", 3.0);
    is(&m, "c", 4.0);
    // One that it does not meet takes nothing; that it does not touch is for the proof to say.
    let (_, m) = good(&text.replace('X', "[g.a, c]"));
    is(&m, "g.a", 3.0);
    is(&m, "g.b", 4.0);
    is(&m, "c", 4.0);
}

/// "The passage is the block's shell": what cuts the claimant itself does not make the hole smaller.
#[test]
fn a_passage_is_that_of_the_shell() {
    let text = post("", ", through: s, cut_by: q") + "box q at (1.5m, 1.5m) { size: (1m, 1m, 50cm) }\n";
    let (_, m) = good(&text);
    is(&m, "s", 15.0);
    is(&m, "p", 2.5);
}

/// An edit of the one that passes is an edit of the hole.
#[test]
fn a_hole_follows_its_post() {
    let (mut s, _) = good(&post("", ", through: s"));
    for (size, hole) in [("(2m, 1m, 3m)", 2.0), ("(50cm, 1m, 3m)", 0.5), ("(1m / 0, 1m, 3m)", 0.0), ("(1m, 1m, 3m)", 1.0)] {
        s.set("p", "size", Some(size));
        let m = s.check_scratch();
        is(&m, "s", 16.0 - hole);
    }
    s.set("p", "through", None);
    is(&s.check_scratch(), "s", 16.0);
}

/// "A removal above half of the target's shell is `W-CUT-LARGE`."
#[test]
fn a_large_cut() {
    for (length, large) in [("2m", false), ("210cm", true), ("4m", true)] {
        let text = format!(
            "box s {{ size: (4m, 1m, 1m) }}\nbox p {{ size: ({length}, 1m, 3m), base: -1m, through: s }}\n\
             box q at (0m, 9m) {{ size: (1m, 1m, 1m) }}\n"
        );
        let (s, m) = read(&text);
        let found: Vec<_> = m.diags.iter().filter(|d| d.code == codes::W_CUT_LARGE).collect();
        assert_eq!(found.len(), usize::from(large), "{length}: {}", s.told(&m));
        assert!(found.iter().all(|d| d.message.contains("`p`") && s.place(d).starts_with("1:")), "{}", s.told(&m));
    }
}

// ---- fuse ----

/// "Their cells are kept, the overlap is removed from the later block": 16 m³ and 3 m³ with 1 m³ in common.
#[test]
fn a_fused_pair() {
    for text in [post("", ", fuse: s"), post(", fuse: p", "")] {
        let (_, m) = good(&text);
        assert_eq!(m.bodies.len(), 1, "they are one body");
        is(&m, "s", 16.0);
        is(&m, "p", 2.0);
        assert_eq!(claims(&m), [("s".into(), "p".into(), VoidRole::Fuse, false, 1.0)], "the earlier on the later");
    }
}

#[test]
fn fused_blocks_are_of_one_material() {
    let text = |a: &str| format!("box a {{ size: (1m, 1m, 1m), material: {a} }}\nbox b at (1m, 0m) {{ size: (1m, 1m, 1m), material: concrete, fuse: a }}\n");
    let (s, m) = good(&text("steel"));
    let found: Vec<_> = m.diags.iter().map(|d| s.place(d)).collect();
    assert!(found.len() == 1 && found[0].starts_with("2:") && found[0].ends_with(codes::W_FUSE_MATERIAL), "{}", s.told(&m));
    let (s, m) = good(&text("concrete"));
    assert!(m.diags.is_empty(), "{}", s.told(&m));
}

// ---- under ----

/// A shed roof 3 m up at x = 0 that rises half a metre for each metre.
const SHED: &str = "level eave at 3m { storey: false }\nroof r on eave { outline: rect(10m, 8m), shape: shed }\n";

/// "The block is built tall and trimmed by X's cover, so a wall under a roof follows its slope", whatever top it states.
#[test]
fn a_stated_top_under_a_slope() {
    for height in ["1m", "4m", "5m", "9m"] {
        // From 4 m high to 5 m over 2 m, 1 m wide.
        let (_, m) = good(&format!("{SHED}box b at (2m, 1m) {{ size: (2m, 1m), height: {height}, under: r }}\n"));
        is(&m, "b", 4.5 * 2.0);
        assert!((bounds(&m, "b").1.z - 5.0).abs() < 1e-5, "{height}");
    }
}

/// "Where it runs out from under it, it keeps its own nominal top."
#[test]
fn a_block_that_runs_out_from_under_its_cover() {
    let floor = "level first at 3m\nfloor f on first { outline: rect(2m, 4m) }\n";
    // 3 m long, 2 m of it under a floor with its underside at 2.75 m.
    for (height, beyond) in [("1m", 1.0), ("5m", 5.0)] {
        let (_, m) = good(&format!("{floor}box b at (0m, 1m) {{ size: (3m, 1m), height: {height}, under: f }}\n"));
        is(&m, "b", 2.0 * 2.75 + beyond);
    }
}

/// A cover of two parts one above the other: the block stops under the lower where that is, and goes up to the other beside
/// it.
#[test]
fn a_cover_in_two_layers() {
    let two = "box low { size: (1m, 1m, 20cm), base: 2m }\nbox high { size: (2m, 1m, 20cm), base: 3m }\n";
    for under in ["[low, high]", "[high, low]"] {
        let (_, m) = good(&format!("{two}box b {{ size: (2m, 1m), height: 1m, under: {under} }}\n"));
        is(&m, "b", 2.0 + 3.0);
    }
}

#[test]
fn a_block_that_starts_above_its_cover() {
    let (s, m) = read("box low { size: (2m, 2m, 20cm), base: 1m }\nbox b { size: (1m, 1m, 1m), base: 2m, under: low }\n");
    let found: Vec<_> = m.diags.iter().map(|d| s.place(d)).collect();
    assert!(found.len() == 1 && found[0].starts_with("2:") && found[0].ends_with(codes::E_RANGE), "{}", s.told(&m));
}

/// A blocked cover leaves a block with a stated top as it is (3.5).
#[test]
fn a_blocked_cover_of_a_stated_top() {
    let (s, m) = read("box low { size: (2m, 2m, 1m / 0), base: 2m }\nbox b { size: (1m, 1m, 1m), under: low }\n");
    is(&m, "b", 1.0);
    let notes: Vec<_> = m.diags.iter().filter(|d| d.code == codes::N_DEGRADED).collect();
    assert!(notes.len() == 1 && notes[0].message.contains("`low`") && s.place(notes[0]).starts_with("2:"), "{}", s.told(&m));
}

/// The passage of a trimmed block is what is left of it.
#[test]
fn a_trimmed_block_that_passes() {
    let text = "box low { size: (2m, 2m, 20cm), base: 2m }\nbox slab { size: (4m, 4m, 50cm), base: 1m }\n\
                box b { size: (1m, 1m, 9m), under: low, through: slab }\n";
    let (_, m) = good(text);
    is(&m, "b", 2.0);
    is(&m, "slab", 8.0 - 0.5);
    is(&m, "low", 0.8);
}

// ---- "A top that crosses a cover it was not resolved to" (rule 3) ----

const STOREYS: &str = "level ground at 0\nlevel first at 3m\nlevel second at 6m\n";

/// A tower wall with `top: third + 2.3m` cuts through the trays it passes, a wall with `top: second` under a tray whose top
/// is at `second` ends at the tray's underside.
#[test]
fn a_stated_top_that_crosses_floors() {
    let text = |top: &str, more: &str| {
        format!(
            "{STOREYS}floor f on first {{ outline: rect(10m, 8m) }}\nfloor g on second {{ outline: rect(10m, 8m) }}\n\
             wall w on ground from (1m, 1m) to (5m, 1m) {{ top: {top}{more} }}\n"
        )
    };
    // A strip of 4 m by 20 cm; the floors are 25 cm thick.
    let hole = 4.0 * 0.2 * 0.25;
    let whole = 80.0 * 0.25;
    for (top, height, holes) in [
        ("2m", 2.0, [0.0, 0.0]),
        ("2.75m", 2.75, [0.0, 0.0]),
        ("2.9m", 2.75, [0.0, 0.0]),
        ("first", 2.75, [0.0, 0.0]),
        ("first + 10cm", 3.1, [hole, 0.0]),
        ("second", 5.75, [hole, 0.0]),
        ("second + 2.3m", 8.3, [hole, hole]),
    ] {
        let (_, m) = good(&text(top, ""));
        assert!((bounds(&m, "w").1.z - height).abs() < 1e-5, "{top}: {:?}", bounds(&m, "w"));
        is(&m, "f", whole - holes[0]);
        is(&m, "g", whole - holes[1]);
        assert_eq!(said(&m, codes::N_AUTO_CUT).len(), holes.iter().filter(|h| **h > 0.0).count(), "{top}");
        assert!(m.claims.iter().all(|c| c.auto && c.claim.role == VoidRole::Passage));
    }
    // "`under` keeps automatic capping and switches off automatic passing …; `through` keeps passing and switches off
    // capping; `none` switches off both."
    for (how, stops, passes) in [("all", true, true), ("under", true, false), ("through", false, true), ("none", false, false)] {
        let how = format!(", automatic: {how}");
        let (_, m) = good(&text("second", &how));
        assert!((bounds(&m, "w").1.z - if stops { 5.75 } else { 6.0 }).abs() < 1e-5, "{how}");
        is(&m, "f", whole - if passes { hole } else { 0.0 });
    }
}

/// "A partition with no top under an automatic floor has the level as its nominal top and the floor's underside as its
/// built one."
#[test]
fn a_partition_under_a_fitted_floor() {
    let text = "level ground at 0\nlevel first at 3m\nwall w on ground along rect(10m, 8m)\nfloor f on first\n\
                wall p on ground from (3m, 1m) to (3m, 7m)\nprobe q at (90m, 90m) { elev: p.top }\n";
    let (s, m) = good(text);
    for wall in ["w", "p"] {
        assert!((bounds(&m, wall).1.z - 2.75).abs() < 1e-5, "{wall}: {}", s.told(&m));
    }
    assert!(said(&m, codes::N_AUTO_LEVEL).iter().any(|t| t.contains("3.000 m")), "the level is its nominal top");
    assert!(m.claims.is_empty(), "{:?}", claims(&m));
}

/// "It still trims what rises into it": a tray over a part of the wall, and one that the wall goes past.
#[test]
fn a_partial_cover_trims() {
    let text = |z: &str| {
        format!(
            "level ground at 0\nlevel first at 3m\nlevel tray at {z} {{ storey: false }}\n\
             floor f on tray {{ outline: rect(3m, 2m, at: (-1m, -1m)) }}\nwall w on ground from (0m, 0m) to (6m, 0m)\n"
        )
    };
    // Underside at 2.85 m, top at 3.1 m: 2 m of the wall end under it.
    let (_, m) = good(&text("3.1m"));
    is(&m, "w", 0.2 * (2.0 * 2.85 + 4.0 * 3.0));
    is(&m, "f", 6.0 * 0.25);
    // Top at 2.5 m: the wall goes on to 3 m, and the tray has a slot of 2 m by 20 cm.
    let (_, m) = good(&text("2.5m"));
    is(&m, "w", 0.2 * 6.0 * 3.0);
    is(&m, "f", 6.0 * 0.25 - 2.0 * 0.2 * 0.25);
}

/// A column that rises through a hole already there creates no relation; it is listed as `N-AUTO-CLEAR`.
#[test]
fn a_passage_through_a_hole() {
    let text = "level ground at 0\nlevel first at 3m\nfloor f on first { outline: rect(10m, 8m) }\n\
                box shaft at (4m, 3m) { size: (2m, 2m, 50cm), base: 2.6m, through: f }\n\
                column c on ground at (5m, 4m) { height: 5m, automatic: through }\n";
    let (s, m) = read(text);
    is(&m, "f", 20.0 - 4.0 * 0.25);
    assert_eq!(said(&m, codes::N_AUTO_CLEAR).len(), 1, "{}", s.told(&m));
    assert!(said(&m, codes::N_AUTO_CUT).is_empty());
}

/// A box "has no automatic top" and takes no part, and a floor on a wall is not in its way.
#[test]
fn what_takes_no_part() {
    let text = "level ground at 0\nlevel first at 3m\nfloor f on first { outline: rect(10m, 8m) }\n\
                box b on ground at (1m, 1m) { size: (1m, 1m, 5m) }\n";
    let (_, m) = good(text);
    is(&m, "f", 20.0);
    is(&m, "b", 5.0);
    assert!(m.claims.is_empty());
}

/// One edit after another of a house, mistakes and cycles among them: after each the engine says what a new one says.
#[test]
fn a_house_that_is_edited() {
    let text = "level ground at 0\nlevel first at 3m\nlevel eave at 6m { storey: false }\n\
        wall w on ground along rect(10m, 8m)\nwall p on ground from (3m, 1m) to (3m, 7m)\nwall u on first along rect(10m, 8m)\n\
        floor f on first\nfloor t on first { outline: rect(4m, 4m, at: (12m, 0m)), thickness: 20cm }\n\
        roof r on [u]\nroof s on eave { outline: rect(6m, 6m, at: (11m, -1m)), shape: shed }\n\
        column c on ground at (13m, 1m)\nglazing g on ground from (12m, 3m) to (18m, 3m)\n\
        box b at (14m, 2m) { size: (1m, 1m, 7m) }\n";
    let edits: &[(&str, &str, Option<&str>)] = &[
        ("b", "through", Some("{t}")),
        ("b", "under", Some("{s}")),
        ("c", "top", Some("{eave}")),
        ("t", "thickness", Some("1m / 0")),
        ("t", "thickness", Some("40cm")),
        ("c", "top", None),
        ("c", "under", Some("{s}")),
        ("s", "rise", Some("0.2")),
        ("s", "outline", Some("rect(0m, 6m)")),
        ("p", "top", Some("{first} + 1m")),
        ("p", "automatic", Some("under")),
        ("first", "at", Some("1m / 0")),
        ("first", "at", Some("3.5m")),
        ("s", "outline", Some("rect(6m, 6m, at: (11m, -1m))")),
        ("f", "thickness", Some("{p}.height / 10")),
        ("p", "automatic", None),
        ("p", "top", None),
        ("t", "cut_by", Some("[{c}, {b}]")),
        ("t", "on", Some("{c}")),
        ("t", "on", Some("{first}")),
        ("w", "height", Some("5m")),
        ("b", "fuse", Some("{c}")),
        ("g", "head", Some("2m")),
        ("b", "through", Some("{b}")),
    ];
    let mut s = Site::with(house(), text);
    s.model();
    for (name, key, value) in edits {
        // Not every one is a parameter of its block here, which is a mistake like others.
        s.set(name, key, *value);
        s.check_scratch();
    }
    for (name, key, _) in edits {
        s.set(name, key, None);
        s.check_scratch();
    }
}

// ---- What the proof is told (2.7: "declared and automatic relations, for the verifier") ----

fn relations(m: &Model) -> Vec<String> {
    let name = |i| m.insts[&i].path.clone();
    let mut all: Vec<String> = m
        .relations
        .iter()
        .filter(|r| !matches!(r.kind, RelationKind::On | RelationKind::In))
        .map(|r| {
            let auto = if r.auto { " auto" } else { "" };
            format!("{} {:?} {} {:.2}{auto}", name(r.subject), r.kind, name(r.object), r.clear)
        })
        .collect();
    all.sort();
    all
}

#[test]
fn declared_relations_are_listed() {
    let (_, m) = good(&post("", ", through: s, clear: 15cm"));
    assert_eq!(relations(&m), ["p Through s 0.15"]);
    let (_, m) = good(&post(", cut_by: p", ", clear: 15cm"));
    assert_eq!(relations(&m), ["s CutBy p 0.15"]);
    let (_, m) = good(&post("", ", fuse: s"));
    assert_eq!(relations(&m), ["p Fuse s 0.00"]);
    let (_, m) = good("box low { size: (2m, 2m, 20cm), base: 2m }\nbox b { size: (1m, 1m, 1m), under: low }\n");
    assert_eq!(relations(&m), ["b Under low 0.00"]);
}

/// A tower passes through one floor and ends under the next; a column carries the floor over it; and one that goes through a
/// hole that is there "creates no relation and owes no contact".
#[test]
fn automatic_relations_are_listed() {
    let floors = format!(
        "{STOREYS}floor f on first {{ outline: rect(10m, 8m) }}\nfloor g on second {{ outline: rect(10m, 8m) }}\n"
    );
    let (_, m) = good(&format!(
        "{floors}wall w on ground from (1m, 1m) to (5m, 1m) {{ top: second }}\ncolumn c on ground at (5m, 4m)\n"
    ));
    assert_eq!(relations(&m), ["c Under f 0.00 auto", "w Through f 0.00 auto", "w Under g 0.00 auto"]);
    let (_, m) = good(&format!(
        "{floors}box shaft at (4m, 3m) {{ size: (2m, 2m, 50cm), base: 2.6m, through: f }}\n\
         column c on ground at (8m, 6m) {{ height: 5m, automatic: none }}\n"
    ));
    assert_eq!(relations(&m), ["shaft Through f 0.00"]);
}
