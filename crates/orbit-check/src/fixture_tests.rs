//! The fixture pairs of 12.7 for G1 to G5, C1 and E1, read from `tests/fixtures`, and the tamper and metamorphic suites
//! over them.
//!
//! The files are what is tested. They are written out by the builders of `testkit` when the tests run with
//! `ORBIT_WRITE_FIXTURES=1` (then run them once more without it); a test holds the two together, so a change to either
//! shows.

use std::path::PathBuf;

use orbit_base::bundle::*;
use orbit_base::ids::InstId;
use orbit_base::num::{P3i, V2, V3};
use proptest::prelude::*;
use serde_json::Value;

use crate::buildings;
use crate::report::{decide, Scope};
use crate::testkit::fixtures::{self, Expect, OBLIQUE, STRAIGHT};
use crate::testkit::{box_cell, grid_body, prove, Fate, Kit, Pose};

pub fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(format!("{name}.json"))
}

/// JSON with the outer levels one entry to a line and each cell, plane list and certificate on one line.
fn layout(v: &Value, depth: usize, out: &mut String) {
    let pad = "  ".repeat(depth + 1);
    let end = "  ".repeat(depth);
    match v {
        Value::Object(map) if depth < 4 && v.to_string().len() > 110 => {
            out.push_str("{\n");
            for (i, (k, x)) in map.iter().enumerate() {
                out.push_str(&format!(
                    "{}{pad}{}: ",
                    if i > 0 { ",\n" } else { "" },
                    Value::from(k.as_str())
                ));
                layout(x, depth + 1, out);
            }
            out.push_str(&format!("\n{end}}}"));
        }
        Value::Array(list) if depth < 6 && v.to_string().len() > 110 => {
            out.push_str("[\n");
            for (i, x) in list.iter().enumerate() {
                out.push_str(&format!("{}{pad}", if i > 0 { ",\n" } else { "" }));
                layout(x, depth + 1, out);
            }
            out.push_str(&format!("\n{end}]"));
        }
        _ => out.push_str(&v.to_string()),
    }
}

fn write(b: &ProofBundle, expect: &Expect) -> String {
    let mut v = serde_json::to_value(b).unwrap();
    if matches!(expect, Expect::Unreadable(_)) {
        let x = &mut v["bodies"][0]["cells"][0]["verts"][0][0];
        *x = Value::from(x.as_i64().unwrap() as f64 + 0.5);
    }
    let mut out = String::new();
    layout(&v, 0, &mut out);
    out.push('\n');
    out
}

fn geometry(b: &ProofBundle) -> Report {
    decide(b, Scope::Geometry)
}

pub fn failures(r: &Report) -> Vec<String> {
    r.verdicts
        .iter()
        .filter(|v| v.2 != Verdict::Proven)
        .map(|v| format!("{:?} {:?} {}", v.0, v.2, v.3))
        .collect()
}

pub fn ends(r: &Report, class: ObligationClass, verdict: Verdict, words: &str) {
    assert!(!r.accepted);
    assert!(
        r.verdicts
            .iter()
            .any(|v| v.0 == class && v.2 == verdict && v.3.contains(words)),
        "no {class:?} {verdict:?} with {words:?} in {:#?}",
        failures(r)
    );
}

#[test]
fn the_fixture_files_are_what_the_builders_make() {
    let mut all = fixtures::all();
    let buildings = buildings::all().into_iter();
    all.extend(
        buildings
            .filter(|b| buildings::is_filed(&b.0))
            .map(|(n, b, e, _)| (n, b, e)),
    );
    for (name, bundle, expect) in &all {
        let text = write(bundle, expect);
        if std::env::var_os("ORBIT_WRITE_FIXTURES").is_some() {
            std::fs::write(path(name), &text).unwrap();
        }
        let file = std::fs::read_to_string(path(name)).unwrap_or_default();
        assert!(
            file == text,
            "{name}.json is stale: run with ORBIT_WRITE_FIXTURES=1"
        );
    }
    let known: Vec<String> = all.iter().map(|(n, _, _)| format!("{n}.json")).collect();
    for f in std::fs::read_dir(path("x").parent().unwrap()).unwrap() {
        let name = f.unwrap().file_name().into_string().unwrap();
        assert!(
            name.starts_with('.') || known.contains(&name),
            "{name} belongs to no fixture"
        );
    }
}

#[test]
fn every_fixture_comes_to_its_verdict() {
    for (name, _, expect) in fixtures::all() {
        let text = std::fs::read_to_string(path(&name)).unwrap();
        let read = serde_json::from_str::<ProofBundle>(&text);
        println!("{name}");
        match (expect, read) {
            (Expect::Unreadable(words), read) => {
                let why = read.unwrap_err().to_string();
                assert!(why.contains(words), "{name}: {why}");
            }
            (Expect::Accepted, read) => {
                let r = geometry(&read.unwrap());
                assert!(r.accepted, "{name}: {:#?}", failures(&r));
            }
            (Expect::Refuted(c, words), read) => {
                ends(&geometry(&read.unwrap()), c, Verdict::Refuted, words)
            }
            (Expect::Undecided(c, words), read) => {
                ends(&geometry(&read.unwrap()), c, Verdict::Undecided, words)
            }
        }
    }
}

/// A twin differs from its bundle in one thing, so nothing else may fail with it.
#[test]
fn a_twin_fails_for_its_own_reason_only() {
    for (name, bundle, expect) in fixtures::all() {
        let (class, words) = match expect {
            Expect::Refuted(c, w) | Expect::Undecided(c, w) => (c, w),
            _ => continue,
        };
        if words == "malformed bundle" || words == "outside the world" {
            continue;
        }
        let r = geometry(&bundle);
        let other: Vec<_> = r
            .verdicts
            .iter()
            .filter(|v| v.2 != Verdict::Proven && v.0 != class)
            // What rests on the broken thing is undecided with it, and a missing row leaves its pairs undecided.
            .filter(|v| !v.3.contains("rests on G1") && !v.3.contains("no certificate"))
            // Two cells of one body that overlap have side faces that overlap in the skin.
            .filter(|v| !(name.starts_with("definition") && v.0 == ObligationClass::G4))
            .collect();
        assert!(other.is_empty(), "{name}: {other:#?}");
    }
}

#[test]
fn the_full_check_accepts_nothing_it_has_not_decided() {
    // D1 is the one class without a procedure: a bundle that issues a sheet is not accepted.
    let b = Kit::new().finish().tap(|b| {
        b.issued.push(orbit_base::draw::Sheet {
            name: "a101".into(),
            size: "A2".into(),
            size_mm: V2::new(594., 420.),
            placed: vec![],
            tables: vec![],
            title: Default::default(),
            index: vec![],
        })
    });
    ends(
        &crate::check(&b),
        ObligationClass::D1,
        Verdict::Undecided,
        "no procedure for D1",
    );
    // The geometry fixtures carry no evidence for a building, and the full check says what is missing.
    let r = crate::check(&fixtures::boxes(STRAIGHT, 0.));
    ends(
        &r,
        ObligationClass::E1,
        Verdict::Refuted,
        "missing obligation: S1 of `left`",
    );
}

// --- E1 -------------------------------------------------------------------------------------------------------------

#[test]
fn e1_a_blocked_an_empty_and_a_symbolic_block() {
    let good = || fixtures::boxes(STRAIGHT, 0.);
    let mut b = good();
    b.instances[1].state = InstState::Blocked;
    ends(
        &geometry(&b),
        ObligationClass::E1,
        Verdict::Refuted,
        "`right` is blocked",
    );

    // A block cut away entirely.
    let mut k = Kit::new();
    k.solid(
        "left",
        "object",
        box_cell(STRAIGHT, [0., 1.], [0., 1.], [0., 1.]),
    );
    k.block("gone", "object");
    let rail = k.block("rail", "railing");
    k.b.instances[rail.0 as usize - 1].state = InstState::Empty;
    let b = k.finish();
    let r = geometry(&b);
    assert_eq!(failures(&r), ["E1 Refuted `gone` has no cells"]);
    // A kind that may be empty is not refuted for it, but its state must say so.
    let mut c = b.clone();
    c.instances[2].state = InstState::Evaluated;
    ends(
        &geometry(&c),
        ObligationClass::E1,
        Verdict::Refuted,
        "`rail` is stated evaluated",
    );

    let mut b = good();
    b.instances[0].state = InstState::Empty;
    ends(
        &geometry(&b),
        ObligationClass::E1,
        Verdict::Refuted,
        "`left` is stated empty",
    );
    let mut b = good();
    b.kinds[0].physical = false;
    b.kinds[0].class = "group".into();
    ends(
        &geometry(&b),
        ObligationClass::E1,
        Verdict::Refuted,
        "not physical and has cells",
    );
    let mut b = good();
    b.kinds[0].physical = false;
    b.kinds[0].class = "symbol".into();
    ends(
        &geometry(&b),
        ObligationClass::E1,
        Verdict::Refuted,
        "is a symbol and has cells",
    );
}

#[test]
fn e1_every_kind_of_row_is_missed() {
    let good = fixtures::wall_window(true);
    for i in 0..good.evidence.len() {
        let mut b = good.clone();
        let gone = b.evidence.remove(i);
        let words = format!("missing obligation: {:?}", gone.class);
        ends(&geometry(&b), ObligationClass::E1, Verdict::Refuted, &words);
    }
}

#[test]
fn e1_expectations_follow_the_facts() {
    // An overhead door's facts changed to hinged, without a swing.
    let owes_swing = |motion: &str| {
        let mut b = fixtures::support(STRAIGHT, 2.);
        let door = b.instances.iter_mut().find(|r| r.path == "front").unwrap();
        door.facts.facts = vec![("motion".into(), motion.into())];
        let r = crate::check(&b);
        r.verdicts
            .iter()
            .any(|v| v.3 == "missing obligation: L1 of `front`")
    };
    assert!(owes_swing("hinged"));
    assert!(!owes_swing("none"));
}

#[test]
fn e1_a_group_has_cells_through_its_members_only() {
    let b = fixtures::boxes(STRAIGHT, 0.).tap(|b| {
        let mut group = b.instances[0].clone();
        group.inst = InstId(99);
        group.path = "g".into();
        group.kind = 1;
        b.instances[0].parent = Some(group.inst);
        b.instances.push(group);
        b.kinds.push(KindRow {
            name: "group".into(),
            class: "group".into(),
            physical: false,
            may_be_empty: false,
            roles: vec![],
            expects: vec![],
        });
    });
    assert_eq!(failures(&geometry(&b)), Vec::<String>::new());
}

/// A model of the size of Model C's budget (14), to keep every pass near linear.
#[test]
#[ignore = "timing; run with --release --ignored --nocapture"]
fn a_large_bundle_is_checked_in_seconds() {
    let steps: Vec<f64> = (0..=20).map(|i| f64::from(i) * 0.3).collect();
    let mut k = Kit::new();
    let base = grid_body(OBLIQUE, &steps, &steps, &steps[..=10], |_, _, _| Fate::Keep).0;
    let id = k.block("mass", "object");
    k.body(id, base);
    for i in 0..60u32 {
        for j in 0..60u32 {
            let (x, y) = (8. + f64::from(i) * 0.5, f64::from(j) * 0.5);
            k.solid(
                &format!("p{i}-{j}"),
                "object",
                box_cell(OBLIQUE, [x, x + 0.5], [y, y + 0.5], [0., 1.]),
            );
        }
    }
    let start = std::time::Instant::now();
    let r = decide(&k.b, Scope::Geometry);
    println!("{} verdicts in {:?}", r.verdicts.len(), start.elapsed());
}

// --- G5 and the claims ------------------------------------------------------------------------------------------------

/// The allowance of the tiling is a layer `T_VTX` deep on the cell's surface (12.3), whatever its size: a cube of 2 mm is
/// tiled by itself, and may lack 16 steps on each of its six sides, or 96 on one, and no more.
#[test]
fn g5_a_small_cell_has_the_same_allowance_as_a_large_one() {
    use crate::testkit::body_of;
    use orbit_base::num::RES;
    for steps in [1200., 2048., 4096., 1048576.] {
        let side = steps * RES;
        for (short, sound) in [(0., true), (95., true), (97., false), (160., false)] {
            let cube = |high: f64| box_cell(STRAIGHT, [0., side], [0., side], [0., high]);
            let mut k = Kit::new();
            let id = k.block("cube", "object");
            let left = cube(side - short * RES);
            k.body(id, body_of(vec![cube(side)], vec![left], vec![]));
            let found = failures(&geometry(&k.finish()));
            let gap = |m: &String| m.contains("its pieces have");
            let refused = found.iter().any(gap);
            assert_eq!(refused, !sound, "{steps} less {short}: {found:?}");
        }
    }
}

#[test]
fn g5_a_lost_a_doubled_and_a_misfiled_piece() {
    use ObligationClass::G5;
    let good = fixtures::wall_window(true);
    // A cell lost between shell and final body.
    let mut b = good.clone();
    b.claims[0].removed.clear();
    prove(&mut b);
    ends(&geometry(&b), G5, Verdict::Refuted, "its pieces have");
    // The same void counted twice.
    let mut b = good.clone();
    let again = b.claims[0].removed[0].clone();
    b.claims[0].removed.push(again);
    ends(&geometry(&b), G5, Verdict::Refuted, "its pieces have");
    // A removed cell attributed to the wrong claim: the window's own frame cannot have lost it.
    let mut b = good.clone();
    b.claims[0].removed[0].inst = b.claims[0].claimant;
    ends(
        &geometry(&b),
        G5,
        Verdict::Refuted,
        "is not a piece of a shell cell of `shell`",
    );
    // Attributed to the wrong parent.
    let mut b = fixtures::fused(STRAIGHT, 0.2);
    b.claims[0].removed[0].parent = 0;
    ends(
        &geometry(&b),
        G5,
        Verdict::Refuted,
        "is not a piece of a shell cell",
    );
    let mut b = fixtures::fused(STRAIGHT, 0.2);
    b.bodies[0].cells[0].parent = 1;
    ends(
        &geometry(&b),
        G5,
        Verdict::Refuted,
        "not a piece of the block that built shell cell 1",
    );
}

#[test]
fn g5_a_child_outside_its_parent() {
    let mut b = fixtures::boxes(STRAIGHT, 0.);
    let grown = box_cell(STRAIGHT, [0., 1.], [0., 1.], [0., 1.001]);
    b.bodies[0].cells[0].planes = grown.planes;
    b.bodies[0].cells[0].verts = grown.verts.clone();
    b.bodies[0].skin_verts.iter_mut().for_each(|v| {
        if v.0[2] == 1 << 20 {
            v.0[2] = grown.verts[7].0[2];
        }
    });
    let r = geometry(&b);
    assert_eq!(failures(&r).len(), 1);
    ends(
        &r,
        ObligationClass::G5,
        Verdict::Refuted,
        "outside plane 5 of its shell cell 0",
    );
}

#[test]
fn g5_siblings_owe_a_separation() {
    let mut b = fixtures::wall_window(true);
    for row in b
        .evidence
        .iter_mut()
        .filter(|r| r.class == ObligationClass::G5 && r.subjects.len() == 1)
    {
        row.evidence = Evidence::Nothing;
    }
    ends(
        &geometry(&b),
        ObligationClass::G5,
        Verdict::Undecided,
        "no certificate",
    );
}

fn with_sliver(width: f64) -> ProofBundle {
    let mut k = Kit::new();
    let wall = k.block("shell", "wall");
    let (body, _) = grid_body(
        OBLIQUE,
        &[0., 1., 1. + width],
        &[0., 0.2],
        &[0., 2.],
        |i, _, _| {
            if i == 1 {
                Fate::Dropped
            } else {
                Fate::Keep
            }
        },
    );
    k.body(wall, body);
    k.finish()
}

#[test]
fn g5_dropped_slivers_are_counted_and_bounded() {
    // 0.0002 m × 0.2 m × 2 m = 80 cm³ is too much; a sliver two lattice steps wide is 0.76 cm³.
    ends(
        &geometry(&with_sliver(0.0002)),
        ObligationClass::G5,
        Verdict::Refuted,
        "dropped as slivers",
    );
    let r = geometry(&with_sliver(1.9e-6));
    assert_eq!(failures(&r), Vec::<String>::new());
    let n = &r.narrowed[0];
    assert_eq!((&*n.what, n.reported), ("sliver", false));
    assert!(n.volume > 0.0 && n.volume <= 1e-6);
}

#[test]
fn g5_a_role_that_does_not_fit_is_malformed() {
    use VoidRole::*;
    let post =
        |role| fixtures::pierced(STRAIGHT, Passage, 0.3, 0.).tap(|b| b.claims[0].role = role);
    for (role, words) in [
        (Opening, "names no host face"),
        (Niche, "names no host face"),
        (Bay, "names no host face"),
        (Well, "a well is a stair's"),
        (Seat, "only a site block is a seat"),
        (Headspace, "a headspace is a floor's"),
        (Support, "not a hosted guest"),
        (Room, "a room is a dormer's"),
        (Yield, "only a roof's dormer yields"),
        (Fuse, "not members of one body"),
    ] {
        ends(
            &geometry(&post(role)),
            ObligationClass::G5,
            Verdict::Refuted,
            words,
        );
    }
}

pub trait Tap: Sized {
    fn tap(self, f: impl FnOnce(&mut Self)) -> Self;
}

impl<T> Tap for T {
    fn tap(mut self, f: impl FnOnce(&mut Self)) -> Self {
        f(&mut self);
        self
    }
}

#[test]
fn g5_headspace_ends_at_the_next_level_or_at_2_7_m() {
    let ok = |b: &ProofBundle| geometry(b).accepted;
    // The rock over the slab is 2 m high.
    assert!(ok(&fixtures::headspace(STRAIGHT, 3., 2.0)));
    let low = fixtures::headspace(STRAIGHT, 3., 1.5);
    ends(
        &geometry(&low),
        ObligationClass::G5,
        Verdict::Refuted,
        "role Headspace",
    );
    // Without a level above, 2.7 m.
    assert!(ok(&low.clone().tap(|b| b.lines.truncate(1))));
    // A level of the floor's own is not the one above it, though its line is above the dropped slab's top.
    assert!(ok(&low.tap(|b| {
        let own = b.lines[1].owner;
        b.instances[1].storeys = vec![own];
        b.lines[1].z = 0.1;
    })));
}

#[test]
fn g5_a_u_stair_may_take_the_strip_between_its_flights() {
    let bound = |b: &ProofBundle| {
        let ix = crate::index::Index::new(b);
        crate::bounds::bound(&ix, &b.claims[0])
    };
    // The straight stair, with a second flight beside it in the other direction, 100 mm away.
    let b = fixtures::stair_well(OBLIQUE, 0.).tap(|b| {
        let mut back = b.stairs[0].flights[0].clone();
        back.dir = -back.dir;
        back.arrival = (OBLIQUE.plan(0., 0.6), OBLIQUE.plan(0., 1.6));
        b.stairs[0].flights.push(back);
        let mut zone = b.clearances[0].clone();
        zone.kind = ClearanceKind::Headroom { flight: 1 };
        zone.cells = vec![box_cell(OBLIQUE, [0., 3.], [0.66, 1.54], [1., 3.])];
        b.clearances.push(zone);
    });
    let sets = bound(&b).unwrap().unwrap();
    let within = |x: [f64; 2], y: [f64; 2]| {
        let cell = crate::cells::Cell3::of(&box_cell(OBLIQUE, x, y, [2.45, 2.7]));
        sets.iter()
            .any(|s| crate::planes::inside(s, &cell.pts, orbit_base::num::T_IN))
    };
    assert!(within([0.4, 3.7], [-0.5, 0.5]));
    assert!(within([0., 3.], [0.6, 1.6]));
    assert!(within([0.4, 3.], [0.5, 0.6]));
    assert!(!within([0.4, 3.], [0.5, 0.65]));
    assert!(!within([0.4, 3.9], [-0.5, 0.5]));
    assert!(!within([0., 3.], [0.6, 1.62]));
    // A spiral without a tread shows no facets.
    let b = fixtures::spiral_well(OBLIQUE, 0.95).tap(|b| {
        for c in &mut b.bodies[1].cells {
            c.role = "platform".into();
        }
    });
    assert!(matches!(bound(&b), Err(crate::bounds::Fail::Undecided(_))));
}

#[test]
fn fill_is_owed_where_the_class_has_a_margin() {
    // The door of `support`, rebuilt as a grid of the given heights with or without its middle.
    let door = |zs: [f64; 3], cased: bool| {
        fixtures::support(OBLIQUE, 2.).tap(|b| {
            let made = b.bodies[2].id;
            let xs = [1., 1.05, 1.95, 2.];
            b.bodies[2] = grid_body(OBLIQUE, &xs, &[0.05, 0.15], &zs, |i, _, k| {
                if cased && (i, k) == (1, 0) {
                    Fate::Absent
                } else {
                    Fate::Keep
                }
            })
            .0;
            let body = &mut b.bodies[2];
            body.id = made;
            body.members = vec![made];
            for list in [&mut body.shell, &mut body.cells] {
                list.iter_mut().for_each(|c| c.inst = made);
            }
            prove(b);
        })
    };
    let g5 =
        |b: &ProofBundle, words| ends(&geometry(b), ObligationClass::G5, Verdict::Refuted, words);
    // `style: cased` is a frame and nothing else, open at the floor, where its class has no margin.
    assert_eq!(
        failures(&geometry(&door([0., 2.05, 2.1], true))),
        Vec::<String>::new()
    );
    g5(&door([0., 2.02, 2.07], true), "does not fill its void");
    // The jambs themselves must come down to within the fill.
    assert_eq!(
        failures(&geometry(&door([0.004, 2.05, 2.1], true))),
        Vec::<String>::new()
    );
    g5(&door([0.03, 2.05, 2.1], true), "along the right edge");
}

#[test]
fn fill_does_not_ask_for_a_bar_between_two_pieces_of_one_void() {
    // The window's region given as two convex pieces: the seam is no edge of the void.
    for pose in [STRAIGHT, OBLIQUE] {
        let b = fixtures::window_in_wall(pose, 2.2, 0.).tap(|b| {
            let whole = b.claims[0].removed[0].clone();
            let halves = [[1., 1.6], [1.6, 2.2]].map(|x| {
                let mut c = box_cell(pose, x, [0., 0.2], [0.9, 2.1]);
                c.inst = whole.inst;
                c
            });
            b.claims[0].region = halves.iter().map(|c| c.planes.clone()).collect();
            b.claims[0].removed = halves.to_vec();
            prove(b);
        });
        assert_eq!(failures(&geometry(&b)), Vec::<String>::new());
    }
}

// --- C1, G2 and their evidence ----------------------------------------------------------------------------------------

#[test]
fn c1_a_refutation_names_both_blocks_and_a_move() {
    let r = geometry(&fixtures::boxes(OBLIQUE, 0.05));
    let why = failures(&r).concat();
    for words in [
        "`left`",
        "`right`",
        "witness (",
        "move `right` by 50.0",
        "`through`",
    ] {
        assert!(why.contains(words), "{why}");
    }
}

#[test]
fn c1_the_band_between_contact_and_collision_is_undecided() {
    use orbit_base::num::RES;
    for (steps, verdict) in [
        (0, Verdict::Proven),
        (63, Verdict::Proven),
        (66, Verdict::Undecided),
        (240, Verdict::Undecided),
        (264, Verdict::Refuted),
    ] {
        for pose in [STRAIGHT, OBLIQUE] {
            // On oblique cells the snap itself moves a corner by up to a step.
            let steps = if steps == 63 && pose.x.y != 0. {
                60
            } else {
                steps
            };
            let r = geometry(&fixtures::boxes(pose, f64::from(steps) * RES));
            let c1 = r
                .verdicts
                .iter()
                .find(|v| v.0 == ObligationClass::C1)
                .unwrap();
            assert_eq!(c1.2, verdict, "{steps}: {}", c1.3);
        }
    }
    // 100 micrometres, the seeded fault of 12.7.
    ends(
        &geometry(&fixtures::boxes(STRAIGHT, 1e-4)),
        ObligationClass::C1,
        Verdict::Undecided,
        "measured overlap 0.100 mm",
    );
}

#[test]
fn c1_a_false_witness_refutes_nothing_and_proves_nothing() {
    let b = fixtures::boxes(STRAIGHT, 0.).tap(|b| {
        for row in b
            .evidence
            .iter_mut()
            .filter(|r| r.class == ObligationClass::C1)
        {
            row.evidence = Evidence::Counterexample(Counterexample::Ball {
                centre: V3::new(1., 0.5, 0.5),
                radius: 0.1,
                a: CellAddr::Body(0, 0),
                b: CellAddr::Body(1, 0),
            });
        }
    });
    ends(
        &geometry(&b),
        ObligationClass::C1,
        Verdict::Undecided,
        "witness rejected",
    );
}

#[test]
fn evidence_filed_under_other_blocks_does_not_count() {
    let mut k = Kit::new();
    for i in 0..3 {
        let x = f64::from(i);
        k.solid(
            &format!("b{i}"),
            "object",
            box_cell(STRAIGHT, [x, x + 1.], [0., 1.], [0., 1.]),
        );
    }
    let b = k.finish();
    assert!(geometry(&b).accepted);
    let b = b.tap(|b| {
        let rows: Vec<usize> = (0..b.evidence.len())
            .filter(|i| b.evidence[*i].class == ObligationClass::C1)
            .collect();
        let first = b.evidence[rows[0]].evidence.clone();
        b.evidence[rows[0]].evidence = b.evidence[rows[1]].evidence.clone();
        b.evidence[rows[1]].evidence = first;
    });
    ends(
        &geometry(&b),
        ObligationClass::C1,
        Verdict::Undecided,
        "no certificate",
    );
}

// --- The report -------------------------------------------------------------------------------------------------------

#[test]
fn the_report_lists_what_was_narrowed() {
    let b = fixtures::fused(STRAIGHT, 0.2).tap(|b| {
        b.instances[0].facts.rules = "none".into();
        b.instances[1].parent = Some(b.instances[0].inst);
        b.instances[1].facts.rules = "none".into();
        b.instances[1].facts.facts = vec![
            ("railing".into(), "none".into()),
            ("automatic".into(), "all".into()),
            ("enclosed".into(), "false".into()),
        ];
        b.narrowed.push(NarrowRow {
            what: "crossing".into(),
            subject: b.instances[0].inst,
            object: None,
            volume: 0.1,
            reported: false,
        });
        b.attested = [true, false]
            .map(|holds| AttestRow {
                rule: "require".into(),
                subject: b.instances[0].inst,
                measured: None,
                holds,
                message: "width is 2 m".into(),
            })
            .to_vec();
    });
    let r = geometry(&b);
    let rows: Vec<(&str, u128, bool)> = r
        .narrowed
        .iter()
        .map(|n| (&*n.what, n.subject.0, n.reported))
        .collect();
    assert_eq!(
        rows,
        [
            ("fuse", 1, false),
            ("rules: none", 1, false),
            ("railing: none", 2, false),
            ("enclosed: false", 2, false),
            ("crossing", 1, true),
        ]
    );
    assert!((r.narrowed[0].volume - 0.2 * 2. * 0.2).abs() < 1e-5);
    assert_eq!(r.attested, 1);
    ends(&r, ObligationClass::R1, Verdict::Refuted, "width is 2 m");
}

#[test]
fn a_malformed_bundle_fails_every_obligation() {
    let r = geometry(&fixtures::wall_window(true).tap(|b| b.ground = f64::NAN));
    assert!(!r.accepted);
    for class in [
        ObligationClass::G1,
        ObligationClass::C1,
        ObligationClass::F2,
        ObligationClass::E1,
    ] {
        assert!(r
            .verdicts
            .iter()
            .any(|v| v.0 == class && v.2 != Verdict::Proven));
    }
    ends(
        &r,
        ObligationClass::E1,
        Verdict::Refuted,
        "malformed bundle: the header",
    );
}

#[test]
fn an_empty_bundle_and_a_repeat_run() {
    assert!(crate::check(&Kit::new().finish()).accepted);
    let b = fixtures::wall_window(false);
    assert_eq!(crate::check(&b), crate::check(&b));
}

// --- Metamorphic and fuzz ---------------------------------------------------------------------------------------------

pub fn verdicts(r: &Report) -> Vec<(ObligationClass, Vec<InstId>, Verdict)> {
    r.verdicts.iter().map(|v| (v.0, v.1.clone(), v.2)).collect()
}

/// The mirror image in the plane x = 0, without its evidence: what turned one way turns the other.
pub fn mirrored(b: &ProofBundle) -> ProofBundle {
    let turn = |n: &mut V3| n.x = -n.x;
    let mirror_cell = |c: &mut CellRow| {
        c.verts.iter_mut().for_each(|p| p.0[0] = -p.0[0]);
        c.planes.iter_mut().for_each(|p| turn(&mut p.n));
        c.faces.iter_mut().for_each(|f| f.1.reverse());
    };
    b.clone().tap(|b| {
        assert!(
            b.roofs.is_empty() && b.lines.is_empty(),
            "not mirrored here"
        );
        for body in &mut b.bodies {
            for list in [&mut body.shell, &mut body.cells, &mut body.dropped] {
                list.iter_mut().for_each(mirror_cell);
            }
            body.skin_verts.iter_mut().for_each(|p| p.0[0] = -p.0[0]);
            for s in &mut body.skin {
                turn(&mut s.normal);
                s.ring.reverse();
            }
        }
        for c in &mut b.claims {
            c.removed.iter_mut().for_each(mirror_cell);
            c.region.iter_mut().flatten().for_each(|p| turn(&mut p.n));
            if let Some(f) = &mut c.face {
                let frame = &mut f.frame;
                [&mut frame.origin, &mut frame.x, &mut frame.y, &mut frame.z]
                    .into_iter()
                    .for_each(turn);
            }
        }
        for z in &mut b.clearances {
            z.cells.iter_mut().for_each(mirror_cell);
            if let ClearanceKind::Swing { hinge, .. } = &mut z.kind {
                hinge.x = -hinge.x;
            }
        }
        for r in &mut b.stairs {
            for f in &mut r.flights {
                for p in [&mut f.dir, &mut f.arrival.0, &mut f.arrival.1] {
                    p.x = -p.x;
                }
            }
            if let Some((centre, _, turn)) = &mut r.axis {
                centre.x = -centre.x;
                *turn = -*turn;
            }
        }
        b.contacts.clear();
        b.evidence.clear();
    })
}

/// Moves a whole bundle by a lattice vector.
pub fn shifted(b: &ProofBundle, by: [i64; 3]) -> ProofBundle {
    let v = P3i(by).to_v3();
    let move_cell = |c: &mut CellRow| {
        c.verts
            .iter_mut()
            .for_each(|p| (0..3).for_each(|k| p.0[k] += by[k]));
        c.planes.iter_mut().for_each(|p| p.d += p.n.dot(v));
    };
    b.clone().tap(|b| {
        for body in &mut b.bodies {
            for list in [&mut body.shell, &mut body.cells, &mut body.dropped] {
                list.iter_mut().for_each(move_cell);
            }
            body.skin_verts
                .iter_mut()
                .for_each(|p| (0..3).for_each(|k| p.0[k] += by[k]));
        }
        for c in &mut b.claims {
            c.removed.iter_mut().for_each(move_cell);
            c.region
                .iter_mut()
                .flatten()
                .for_each(|p| p.d += p.n.dot(v));
            if let Some(f) = &mut c.face {
                f.frame.origin += v;
            }
        }
        let plan = |p: &mut V2| *p += v.xy();
        for z in &mut b.clearances {
            z.cells.iter_mut().for_each(move_cell);
            if let ClearanceKind::Swing { hinge, .. } = &mut z.kind {
                plan(hinge);
            }
        }
        for c in &mut b.contacts {
            c.plane.d += c.plane.n.dot(v);
            for p in &mut c.polygon {
                (0..3).for_each(|k| p.0[k] += by[k]);
            }
        }
        b.ground += v.z;
        for r in &mut b.roofs {
            r.footprints.iter_mut().flatten().for_each(plan);
            r.extended.iter_mut().flatten().flatten().for_each(plan);
            r.attic.iter_mut().flatten().for_each(plan);
            for e in &mut r.edges {
                plan(&mut e.a);
                plan(&mut e.b);
                e.plate += v.z;
                if let Some((under, top)) = &mut e.planes {
                    under.d += under.n.dot(v);
                    top.d += top.n.dot(v);
                }
            }
        }
        for r in &mut b.stairs {
            for f in &mut r.flights {
                plan(&mut f.arrival.0);
                plan(&mut f.arrival.1);
            }
            if let Some((centre, _, _)) = &mut r.axis {
                plan(centre);
            }
        }
        for l in &mut b.lines {
            l.z += v.z;
            l.points.iter_mut().for_each(plan);
        }
        for row in &mut b.evidence {
            match &mut row.evidence {
                Evidence::Certificates(list) => {
                    for c in list {
                        match c {
                            Certificate::Planes(rows) => {
                                rows.iter_mut().for_each(|r| r.2.d += r.2.n.dot(v))
                            }
                            Certificate::Cover(rows) => rows
                                .iter_mut()
                                .flat_map(|r| r.1.iter_mut().flatten())
                                .for_each(|p| (0..3).for_each(|k| p.0[k] += by[k])),
                            _ => {}
                        }
                    }
                }
                Evidence::Counterexample(Counterexample::Ball { centre, .. }) => *centre += v,
                _ => {}
            }
        }
    })
}

/// Every number of a JSON tree, by position.
fn leaves(v: &mut Value, visit: &mut dyn FnMut(&mut Value)) {
    match v {
        Value::Array(a) => a.iter_mut().for_each(|x| leaves(x, visit)),
        Value::Object(o) => o.values_mut().for_each(|x| leaves(x, visit)),
        Value::Number(_) => visit(v),
        _ => {}
    }
}

/// Every fixture, moved across the world by a lattice vector: every bound is built from rows that moved with it.
#[test]
fn moving_a_fixture_changes_no_verdict() {
    let far = [3 << 30, -(5 << 29), 1 << 25];
    for (name, b, expect) in fixtures::all() {
        if matches!(expect, Expect::Refuted(ObligationClass::E1, _)) {
            continue;
        }
        let (here, there) = (geometry(&b), geometry(&shifted(&b, far)));
        assert_eq!(
            verdicts(&here),
            verdicts(&there),
            "{name}: {:#?}",
            failures(&there)
        );
    }
}

#[test]
fn g5_a_bound_needs_the_rows_it_is_built_from() {
    let refuted =
        |b: ProofBundle, words| ends(&geometry(&b), ObligationClass::G5, Verdict::Refuted, words);
    let well = || fixtures::stair_well(OBLIQUE, 0.);
    refuted(
        well()
            .tap(|b| b.stairs.clear())
            .tap(|b| b.clearances.clear()),
        "the stair has no row",
    );
    refuted(
        well().tap(|b| b.clearances.clear()),
        "nothing in the bundle bounds",
    );
    let broken = well().tap(|b| b.clearances[0].cells[0].faces[0].1.reverse());
    ends(
        &geometry(&broken),
        ObligationClass::G5,
        Verdict::Undecided,
        "zone `headroom` is not a cell",
    );
    let dormer = || fixtures::dormer(OBLIQUE, 3.8, 3.3);
    refuted(
        dormer().tap(|b| b.roofs[1].attic = None),
        "no attic polygon",
    );
    refuted(
        dormer().tap(|b| b.roofs[1].edges.clear()),
        "states no underside",
    );
    refuted(
        dormer().tap(|b| b.roofs[0].edges.clear()),
        "nothing in the bundle bounds",
    );
    let dented = dormer().tap(|b| {
        let ring = b.roofs[1].attic.as_mut().unwrap();
        let middle = (ring[0] + ring[2]) * 0.5;
        ring.insert(1, middle);
    });
    refuted(dented, "the attic polygon is not a convex polygon");
    // Either winding of a stated polygon is read.
    let turned = dormer().tap(|b| b.roofs[1].attic.as_mut().unwrap().reverse());
    assert_eq!(failures(&geometry(&turned)), Vec::<String>::new());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn a_shift_or_a_turn_changes_no_verdict(
        by in (-(1i64 << 30)..(1i64 << 30), -(1i64 << 30)..(1i64 << 30), -(1i64 << 30)..(1i64 << 30)),
        angle in 0.0..std::f64::consts::TAU,
        ok in any::<bool>(),
    ) {
        let cut = if ok { 2.2 } else { 2.4 };
        let base = fixtures::window_in_wall(STRAIGHT, cut, 0.);
        let want = verdicts(&geometry(&base));
        prop_assert_eq!(&verdicts(&geometry(&shifted(&base, [by.0, by.1, by.2]))), &want);
        let turned = fixtures::window_in_wall(Pose::angled(angle, 3., -8., 1.), cut, 0.);
        // Which pairs have meeting boxes depends on the angle; the verdicts with subjects do not.
        let named = |v: Vec<(ObligationClass, Vec<InstId>, Verdict)>| -> Vec<_> {
            v.into_iter().filter(|x| !x.1.is_empty()).collect()
        };
        prop_assert_eq!(named(verdicts(&geometry(&turned))), named(want));
    }

    #[test]
    fn splitting_a_cell_changes_no_verdict(at in 0.05..0.95f64, angle in 0.0..std::f64::consts::TAU) {
        let pose = Pose::angled(angle, 0., 0., 0.);
        let build = |cuts: &[f64]| {
            let mut k = Kit::new();
            let wall = k.block("shell", "wall");
            k.body(wall, grid_body(pose, cuts, &[0., 0.2], &[0., 2.], |_, _, _| Fate::Keep).0);
            k.solid("slab", "floor", box_cell(pose, [0., 1.], [0., 3.], [-0.2, 0.]));
            k.finish()
        };
        let (whole, split) = (geometry(&build(&[0., 1.])), geometry(&build(&[0., at, 1.])));
        prop_assert!(whole.accepted);
        prop_assert_eq!(verdicts(&whole), verdicts(&split));
    }

    /// One number anywhere in a bundle replaced by another: the checker answers, whatever it was.
    #[test]
    fn a_damaged_bundle_never_panics(
        which in any::<prop::sample::Index>(),
        with in prop_oneof![
            Just(Value::from(0)), Just(Value::from(-1)), Just(Value::from(1)), Just(Value::from(7)),
            Just(Value::from(65_535)), Just(Value::from(u32::MAX)), Just(Value::from(i64::MAX)), Just(Value::from(i64::MIN)),
            Just(Value::from(1.0e300)), Just(Value::from(0.5)), (-4.0..4.0f64).prop_map(Value::from),
        ],
        base in 0usize..12,
    ) {
        let b = match base {
            0 => fixtures::wall_window(true),
            1 => fixtures::stair_well(OBLIQUE, 0.),
            2 => fixtures::dormer(OBLIQUE, 3.8, 3.3),
            3 => fixtures::spiral_well(OBLIQUE, 0.95),
            4 => buildings::shelf(OBLIQUE, 0.),
            5 => buildings::sleeve(OBLIQUE, 0.05),
            6 => buildings::framed(OBLIQUE, buildings::Bay::Right),
            7 => buildings::hinged(OBLIQUE, Default::default()),
            8 => buildings::climb(OBLIQUE, Default::default()),
            9 => buildings::spiral(OBLIQUE, 4, 30., true),
            10 => buildings::house(OBLIQUE, buildings::House {
                middle: buildings::Middle::Skylight(0.9),
                ..Default::default()
            }),
            _ => fixtures::gross_passage(OBLIQUE, true),
        };
        let mut v = serde_json::to_value(&b).unwrap();
        let mut n = 0;
        leaves(&mut v, &mut |_| n += 1);
        let (at, mut i) = (which.index(n), 0);
        leaves(&mut v, &mut |x| {
            if i == at {
                *x = with.clone();
            }
            i += 1;
        });
        if let Ok(b) = serde_json::from_value::<ProofBundle>(v) {
            let _ = crate::check(&b);
        }
    }
}

/// Lattice coordinates and planes survive the trip through JSON bit for bit (12.1).
#[test]
fn a_bundle_reads_back_as_written() {
    let buildings = buildings::all().into_iter().map(|(n, b, e, _)| (n, b, e));
    for (name, b, expect) in fixtures::all().into_iter().chain(buildings) {
        if !matches!(expect, Expect::Unreadable(_)) {
            let back: ProofBundle = serde_json::from_str(&write(&b, &expect)).unwrap();
            assert!(back == b, "{name}");
        }
    }
}
