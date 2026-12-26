//! Stairs from the prover to the checker: the well, the zones and the measures (7.5, 12.3 L1, G5 and R1), on stairs laid
//! out by the real solver.

mod prove_kit;

use orbit_base::bundle::ObligationClass::{C1, G5, L1, R1, S1};
use orbit_base::bundle::*;
use orbit_base::num::{from_lattice, Frame, V3};
use orbit_core::kinds::stair::flight::Support;
use orbit_core::kinds::stair::solve::Shape;
use orbit_core::kinds::RuleFact;
use orbit_core::prove::stairs;
use prove_kit::build::*;
use prove_kit::*;

/// 6 ft 8 in, the headroom of `irc`.
const HEAD: f64 = 2.032;
const RISER: f64 = 0.18;
const GOING: f64 = 0.27;
const NOSING: f64 = 0.025;
const RUN: f64 = 14.0 * GOING;

fn built(f: Frame, p: &Plan) -> (Kit, Climb) {
    let mut k = Kit::new(f);
    let c = climb(&mut k, p);
    (k, c)
}

/// The pitch line of the straight stair (7.4): through the nosings.
fn pitch(s: f64) -> f64 {
    RISER + RISER / GOING * (s + NOSING)
}

/// Case 1 of 7.10: a rise of 2.7 m in 15 risers of 180 mm and goings of 270 mm, 1.0 m wide.
#[test]
fn a_straight_stair_with_its_well_and_zones_is_accepted() {
    for (name, f) in upright() {
        let (k, c) = built(f, &straight());
        let s = &c.layout.solution;
        assert_eq!(s.risers, 15);
        assert!((s.riser - RISER).abs() < 1e-9 && (s.going - GOING).abs() < 1e-9);
        assert!((s.run - RUN).abs() < 1e-9);
        let b = k.prove();
        accepted(name, &b);
        // The three zones, the rules and the support of the stair were owed, not skipped.
        for class in [L1, R1] {
            let filed = |o: &&Obligation| o.class == class && o.subjects == [c.stair];
            assert_eq!(b.evidence.iter().filter(filed).count(), 1, "{class:?}");
        }
        assert_eq!((b.stairs.len(), b.clearances.len()), (1, 3));
    }
}

/// The row and the zones say what 7.4 and 7.5 say of this stair, worked out here by hand.
#[test]
fn the_rows_of_a_straight_stair_are_those_of_the_spec() {
    for (name, f) in upright() {
        let (k, c) = built(f, &straight());
        let b = k.prove();
        let [flight] = b.stairs[0].flights.as_slice() else {
            panic!("one flight")
        };
        assert_eq!(flight.treads, (1, 14));
        assert_eq!((flight.from, flight.to), (None, None));
        assert_eq!(flight.rails.len(), 2);
        assert!((flight.dir - f.y.xy()).length() < 1e-9, "{name}");
        let edge = [flight.arrival.0, flight.arrival.1];
        for (p, x) in edge.iter().zip([-0.5, 0.5]) {
            let want = f.point(V3::new(x, RUN, 0.0)).xy();
            assert!((*p - want).length() < 1e-9, "{name}: {p:?} for {want:?}");
        }
        let names: Vec<&str> = b.clearances.iter().map(|c| &*c.name).collect();
        assert_eq!(names, ["foot", "headroom", "arrival"]);
        // Each zone in the frame of the stair: x, y and z, from and to. The clear width is 1.0 m less 60 mm on each side.
        // The headroom zone ends 4.749 m up at the arrival edge (7.10).
        let top = pitch(RUN) + HEAD;
        assert!((top - 4.749).abs() < 5e-4);
        let want = [
            [[-0.44, 0.44], [-NOSING - 1.0, -NOSING], [0.0, HEAD]],
            [[-0.44, 0.44], [-NOSING, RUN], [RISER, top]],
            [[-0.44, 0.44], [RUN, RUN + 1.0], [2.7, 2.7 + HEAD]],
        ];
        for (zone, want) in b.clearances.iter().zip(want) {
            assert_eq!(zone.owner, c.stair);
            assert!((zone.required - HEAD).abs() < 1e-9);
            let own = zone.cells.iter().flat_map(|c| &c.verts);
            let own: Vec<V3> = own.map(|v| f.local_point(v.to_v3())).collect();
            for (axis, [lo, hi]) in [V3::X, V3::Y, V3::Z].iter().zip(want) {
                let at = own.iter().map(|p| axis.dot(*p));
                let (a, b) = (at.clone().fold(9.0, f64::min), at.fold(-9.0, f64::max));
                let near = (a - lo).abs() < 2e-5 && (b - hi).abs() < 2e-5;
                assert!(near, "{name} {}: {a} to {b} for {lo} to {hi}", zone.name);
            }
        }
    }
}

/// The parts of a stair that hold it up, and its other shapes: solid, and with a landing.
#[test]
fn other_stairs_are_accepted() {
    let plans = [
        ("solid", Shape::Straight, Support::Solid),
        ("an L", Shape::L, Support::Stringers),
        ("a U", Shape::U, Support::Stringers),
    ];
    for (what, shape, support) in plans {
        for (name, f) in upright() {
            let p = Plan {
                shape,
                support,
                // The posts of a rail stand on stringers here.
                rails: support == Support::Stringers,
                ..straight()
            };
            let (k, _) = built(f, &p);
            let b = k.prove();
            accepted(&format!("{what}, {name}"), &b);
            let flights = if shape == Shape::Straight { 1 } else { 2 };
            assert_eq!(b.stairs[0].flights.len(), flights);
            // A zone for each flight, one for each landing and the two approaches.
            assert_eq!(b.clearances.len(), 2 * flights + 1);
        }
    }
}

/// A flight leaves the landing the one before it arrives on, which goes by the number of its walking surface.
#[test]
fn the_flights_of_a_u_meet_at_its_landing() {
    let p = Plan {
        shape: Shape::U,
        ..straight()
    };
    let (k, c) = built(turned(30.0), &p);
    let landing = c.layout.landing.as_ref().expect("a landing").surface;
    let b = k.prove();
    let [one, two] = b.stairs[0].flights.as_slice() else {
        panic!("two flights")
    };
    assert_eq!((one.from, one.to), (None, Some(landing)));
    assert_eq!((two.from, two.to), (Some(landing), None));
    // The landing takes the number between the last tread of one and the first of the other.
    assert_eq!(one.treads.0 + one.treads.1, landing);
    assert_eq!(two.treads.0, landing + 1);
    assert!(one.dir.dot(two.dir) < -1.0 + 1e-9);
    let names: Vec<&str> = b.clearances.iter().map(|c| &*c.name).collect();
    assert_eq!(
        names,
        ["foot", "headroom_1", "landing", "headroom_2", "arrival"]
    );
}

/// A beam over the stair, its underside `short` below the top of the zone over its lower edge.
fn beam_over(f: Frame, short: f64) -> ProofBundle {
    let (mut k, _) = built(f, &straight());
    // The zone rises, so what a level beam comes nearest to is the zone over its upper edge.
    let (s0, s1) = (3.0, 3.2);
    let z = pitch(s1) + HEAD - short;
    k.solid(
        "beam",
        "box",
        cuboid(&f, [-0.8, 0.8], [s0, s1], [z, z + 0.2]),
    );
    for (i, x) in [-0.8, 0.6].iter().enumerate() {
        let prop = cuboid(&f, [*x, x + 0.2], [s0, s1], [2.7, z]);
        k.solid(&format!("prop{i}"), "box", prop);
    }
    k.prove()
}

#[test]
fn headroom_a_millimetre_short_is_refuted() {
    for (name, f) in upright() {
        accepted(name, &beam_over(f, 0.0));
        let b = beam_over(f, 0.001);
        assert_eq!(failing(&b), [L1], "{name}");
        let words = [
            "the zone `headroom` meets `beam`",
            "available 2.031 m",
            "required 2.032 m",
        ];
        refused(name, &b, L1, Verdict::Refuted, &words);
        // The prover shows it by a ball inside the beam and the zone.
        let ball = b.evidence.iter().any(|o| {
            o.class == L1
                && matches!(
                    o.evidence,
                    Evidence::Counterexample(Counterexample::Ball { .. })
                )
        });
        assert!(ball, "{name}");
    }
}

/// The same for the zone itself: one a millimetre low is not the zone that is owed.
#[test]
fn a_zone_a_millimetre_low_is_refuted() {
    for (name, f) in upright() {
        let p = Plan {
            headroom: Some(HEAD - 0.001),
            ..straight()
        };
        let (k, _) = built(f, &p);
        let words = ["is 2.031 m high", "required is 2.032 m"];
        refused(name, &k.prove(), L1, Verdict::Refuted, &words);
    }
}

/// 12.7: a well 10 mm short leaves the slab in the headroom zone, and one 300 mm long is a hole that the stair does not
/// need.
#[test]
fn a_well_is_neither_short_nor_long() {
    for (name, f) in upright() {
        for (longer, class, words) in [
            (-0.010, L1, "the zone `headroom` meets `deck`"),
            (0.300, G5, "what a void of role Well may take"),
        ] {
            let p = Plan {
                longer,
                ..straight()
            };
            let (k, c) = built(f, &p);
            let b = k.prove();
            assert_eq!(failing(&b), [class], "{name} {longer}");
            refused(name, &b, class, Verdict::Refuted, &[words]);
            if class == G5 {
                let found = faults(&b);
                let mut both = vec![c.stair, c.deck];
                both.sort_unstable();
                assert_eq!(found[0].1, both);
            }
        }
    }
}

/// "Working per component is what catches a tread whose rods were cut": the message names the treads.
#[test]
fn treads_cut_loose_are_named() {
    for (name, f) in upright() {
        let p = Plan {
            loose: vec![8],
            ..straight()
        };
        let (k, c) = built(f, &p);
        let b = k.prove();
        // The board under tread 9 stands on tread 8, which it holds, so nothing is loose.
        accepted(name, &b);
        let p = Plan {
            loose: vec![8, 9],
            ..straight()
        };
        let (k, _) = built(f, &p);
        let b = k.prove();
        refused(
            name,
            &b,
            S1,
            Verdict::Refuted,
            &["floating", "`up` tread 8"],
        );
        let row = b
            .evidence
            .iter()
            .find(|o| o.class == S1 && o.subjects == [c.stair]);
        let missing = Evidence::Counterexample(Counterexample::Missing(vec![c.stair]));
        assert_eq!(row.expect("a row").evidence, missing);
    }
}

/// The floors a stair runs between are found by the checker: one that is not where the stair ends breaks its rules.
#[test]
fn a_stair_that_starts_from_nothing_or_too_high_is_refuted() {
    for (name, f) in upright() {
        let (k, c) = built(f, &straight());
        let mut m = k.model();
        // The ground is the first body; without it nothing is under the foot.
        m.bodies.remove(0);
        m.proof.cell_materials.remove(0);
        let b = m.prove(&[]);
        refused(name, &b, R1, Verdict::Refuted, &["starts from nothing"]);

        // The same stair 20 mm above the ground: its first riser is 200 mm, more than 7 3/4 in.
        let mut k = Kit::new(f);
        let mut low = f;
        low.origin.z = -0.02;
        climb(&mut k, &straight());
        let ground = k.model().bodies[0].id;
        let mut b = k.prove();
        let of_ground = b
            .bodies
            .iter_mut()
            .find(|b| b.id == ground)
            .expect("the ground");
        let new = cuboid(&low, [-9., 9.], [-9., 9.], [-1., 0.]);
        for (row, v) in [&mut of_ground.shell[0], &mut of_ground.cells[0]]
            .into_iter()
            .flat_map(|c| c.verts.iter_mut())
            .zip(new[0].verts.iter().chain(&new[0].verts))
        {
            *row = *v;
        }
        for v in &mut of_ground.skin_verts {
            v.0[2] -= (0.02 / from_lattice(1)).round() as i64;
        }
        refused(name, &b, R1, Verdict::Refuted, &["stair.riser.max"]);
        assert_eq!(c.layout.solution.risers, 15);
    }
}

/// "At least one `rail` cell per flight", unless the stair has opted out.
#[test]
fn a_stair_without_a_rail_says_so() {
    for (name, f) in upright() {
        let p = Plan {
            rails: false,
            ..straight()
        };
        let (mut k, c) = built(f, &p);
        let b = k.prove();
        accepted(name, &b);
        // An opt-out is a narrowing the checker lists itself (12.2).
        let listed = orbit_check::check(&b).narrowed;
        let row = listed
            .iter()
            .find(|n| &*n.what == "railing: none")
            .expect("a line");
        assert_eq!((row.subject, row.reported), (c.stair, false));
        k.inst(c.stair)
            .facts
            .facts
            .retain(|(k, _)| &**k != "railing");
        refused(name, &k.prove(), R1, Verdict::Refuted, &["no handrail"]);
    }
}

/// The two attested rows of 7.2: a stair's widest gap and a floor's guard, compared with 4 in and 36 in.
#[test]
fn attested_rules_are_compared_with_their_limits() {
    let f = turned(30.0);
    let inch = 0.0254;
    let cases = [
        (0.0, 1.0, vec![]),
        (4.0 * inch, 36.0 * inch, vec![]),
        (4.0 * inch + 0.001, 1.0, vec!["stair.gap.max"]),
        (0.0, 36.0 * inch - 0.001, vec!["floor.guard"]),
    ];
    for (gap, guard, broken) in cases {
        let (mut k, c) = built(f, &straight());
        k.rules.insert(c.stair, stairs::facts(&c.layout, Some(gap)));
        let fact = |rule: &str, measured| RuleFact {
            rule: rule.into(),
            measured,
        };
        // A fact without a number says that the checker measures the rule, and one of another kind is no row either.
        let of_deck = vec![
            fact("floor.guard", Some(guard)),
            fact("stair.gap.max", Some(9.0)),
            fact("stair.riser.max", None),
        ];
        k.rules.insert(c.deck, of_deck);
        let b = k.prove();
        let rows: Vec<(&str, bool)> = b.attested.iter().map(|a| (&*a.rule, a.holds)).collect();
        assert_eq!(rows.len(), 2, "{rows:?}");
        for (rule, holds) in rows {
            assert_eq!(
                holds,
                !broken.contains(&rule),
                "{rule} at {gap} and {guard}"
            );
        }
        if broken.is_empty() {
            accepted("attested", &b);
            assert_eq!(orbit_check::check(&b).attested, 2);
        }
        for rule in broken {
            refused(rule, &b, R1, Verdict::Refuted, &[rule, "is required"]);
        }
    }
    // Without the number there is no row, and the rule stays open.
    let (mut k, c) = built(f, &straight());
    k.rules.remove(&c.stair);
    refused(
        "no fact",
        &k.prove(),
        R1,
        Verdict::Undecided,
        &["stair.gap.max"],
    );
}

/// The widest gap is under an open tread or in the railing, whichever is wider.
#[test]
fn the_gap_of_a_stair_is_its_widest() {
    let mut l = solved(&straight());
    let gap = |l: &_, infill| stairs::facts(l, infill)[0].measured.expect("a number");
    assert_eq!(gap(&l, None), 0.0);
    assert_eq!(gap(&l, Some(0.09)), 0.09);
    l.open_risers = true;
    let open = RISER - l.tread_thickness;
    assert!((gap(&l, None) - open).abs() < 1e-6);
    assert_eq!(gap(&l, Some(0.5)), 0.5);
}

/// The model's own row for a stair goes before the one its presentation has, and is not written twice.
#[test]
fn a_stair_has_one_row() {
    let (k, c) = built(turned(30.0), &straight());
    let mut m = k.model();
    let mut own = m.presentations[&c.stair].stair.clone().expect("a row");
    own.flights[0].rails.clear();
    m.stairs.push(own.clone());
    assert_eq!(m.prove(&[]).stairs, [own]);
}

/// Something in the stair's way that is no part of its zones is a collision and nothing else.
#[test]
fn a_block_through_a_stringer_is_a_collision() {
    let f = turned(30.0);
    let (mut k, _) = built(f, &straight());
    let block = cuboid(&f, [0.45, 0.8], [1.0, 1.2], [0.0, 1.0]);
    k.solid("crate", "box", block);
    assert_eq!(failing(&k.prove()), [C1]);
}

/// "Guards that were left out" are lines of the report (12.2): one for each stretch, with the floor the well is in.
#[test]
fn guards_that_are_left_out_are_listed() {
    use orbit_core::kinds::stair::rail::{Heights, Omission, OmitReason, WellGuard};
    use orbit_core::kinds::stair::solve::Profile;
    use orbit_core::kinds::stair::zones::Slab;
    let (mut k, c) = built(turned(30.0), &straight());
    let slab = Slab {
        top: 2.7,
        underside: 2.45,
    };
    let well = c.layout.well(&slab).expect("a well");
    let registry = orbit_base::rules::rule_registry();
    let profile = Profile::from_rules(&registry, "irc", Shape::Straight).expect("a profile");
    let heights = Heights::new(None, &profile, orbit_core::units::UnitSystem::Metric);
    // Alone in its floor a well goes without a guard only where the stair arrives.
    let guard = c.layout.well_guard(&well, &heights, &[], &[]);
    k.facts.narrowed = stairs::omissions(c.stair, c.deck, &guard);
    let b = k.prove();
    accepted("a guard", &b);
    let listed = orbit_check::check(&b).narrowed;
    let lines: Vec<_> = listed
        .iter()
        .filter(|n| n.what.starts_with("guard omitted"))
        .collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(&*lines[0].what, "guard omitted: arrival");
    assert_eq!((lines[0].subject, lines[0].object), (c.stair, Some(c.deck)));
    assert!(lines[0].reported);
    // Each reason has words of its own.
    let every = [
        (OmitReason::Arrival, "arrival"),
        (OmitReason::Wall, "wall"),
        (OmitReason::Stair, "stair"),
        (OmitReason::Short, "too short"),
    ];
    for (why, words) in every {
        let (a, b) = (v2(0., 0.), v2(1., 0.));
        let guard = WellGuard {
            runs: vec![],
            omitted: vec![Omission { a, b, why }],
        };
        let rows = stairs::omissions(c.stair, c.deck, &guard);
        assert_eq!(rows.len(), 1);
        assert_eq!(*rows[0].what, *format!("guard omitted: {words}"));
    }
}

/// A stair in a mirrored group turns the other way and is as sound (4.2).
#[test]
fn mirroring_a_stair_changes_no_verdict() {
    for shape in [Shape::Straight, Shape::L, Shape::U] {
        for (name, f) in upright() {
            let p = Plan {
                shape,
                mirrored: true,
                ..straight()
            };
            let (k, c) = built(f, &p);
            assert!(c.frame.is_reflection());
            accepted(&format!("{shape:?}, {name}"), &k.prove());
        }
    }
}

/// Turning the whole model changes no verdict, sound or not (section 14).
#[test]
fn turning_a_stair_changes_no_verdict() {
    let mut dice = Dice(7);
    for _ in 0..12 {
        let f = turned(dice.within(0.0, 360.0));
        let shape = Shape::ALL[(dice.unit() * 3.0) as usize];
        let p = Plan {
            shape,
            width: dice.within(0.95, 1.3),
            ..straight()
        };
        let (k, _) = built(f, &p);
        accepted(&format!("{shape:?} {f:?}"), &k.prove());
        assert_eq!(failing(&beam_over(f, 0.001)), [L1], "{f:?}");
    }
}

/// A stair without stringers hangs by its rods, each tread by two (7.7). 12.7: "delete a hanger rod (S1 names the tread)".
#[test]
fn a_hung_stair_is_held_by_its_rods() {
    for (name, f) in upright() {
        for (missing, loose) in [
            (vec![], None),
            // One rod still holds the tread: support is connectivity, not statics.
            (vec![(8, true)], None),
            (vec![(8, true), (8, false)], Some("`up` tread 8")),
            // Under the deck, where the rods hang from its underside.
            (vec![(1, true), (1, false)], Some("`up` tread 1")),
        ] {
            let p = Plan {
                support: Support::Hung,
                rails: false,
                rods: Some(missing.clone()),
                ..straight()
            };
            let (k, _) = built(f, &p);
            let b = k.prove();
            let what = format!("{name}, without {missing:?}");
            let Some(words) = loose else {
                accepted(&what, &b);
                continue;
            };
            refused(&what, &b, S1, Verdict::Refuted, &["floating", words]);
            assert_eq!(failing(&b), [S1], "{what}");
        }
    }
}

/// The guards of a stair as blocks: a level rail along every run and posts beneath it, `lower` than the layout says. At a
/// corner one length runs on to the outer face and the next starts behind it.
fn guards(k: &mut Kit, c: &Climb, lower: f64) -> usize {
    use orbit_core::kinds::stair::rail::{Heights, Mount, RailPlace, RailRun, RailSide};
    use orbit_core::kinds::stair::solve::Profile;
    use orbit_core::kinds::stair::zones::Slab;
    let registry = orbit_base::rules::rule_registry();
    let shape = c.layout.solution.shape;
    let profile = Profile::from_rules(&registry, "irc", shape).expect("a profile");
    let heights = Heights::new(None, &profile, orbit_core::units::UnitSystem::Metric);
    let slab = Slab {
        top: 2.7,
        underside: 2.45,
    };
    let well = c.layout.well(&slab).expect("a well");
    let mut runs: Vec<RailRun> = c.layout.well_guard(&well, &heights, &[], &[]).runs;
    for side in [RailSide::Left, RailSide::Right] {
        let of = c.layout.stair_rail(side, Mount::Posts, &heights, &[]);
        let landing = |r: &RailRun| r.place == RailPlace::Landing;
        runs.extend(of.into_iter().filter(landing));
    }
    for (n, run) in runs.iter().enumerate() {
        assert!(!run.closed);
        let half = run.width / 2.0;
        let (mut rail, mut posts) = (Vec::new(), Vec::new());
        let count = run.path.len() - 1;
        for (i, ends) in run.path.windows(2).enumerate() {
            let (a, b) = (ends[0], ends[1]);
            let along = (b.at - a.at).normalized().expect("a length");
            let long = (b.at - a.at).length();
            let from = if i > 0 { half } else { 0.0 };
            let to = if i + 1 < count { long + half } else { long };
            let bar = |s: Span, z: Span| {
                let at = |s: f64, w: f64| a.at + along * s + along.perp() * w;
                let ring = [
                    at(s[0], -half),
                    at(s[1], -half),
                    at(s[1], half),
                    at(s[0], half),
                ];
                let ring = ring.map(|p| (p.x, p.y));
                prism(&c.frame, &path(&ring, &[]), z)
            };
            let top = a.top - lower;
            rail.extend(bar([from, to], [top - 0.04, top]));
            for s in [from, to - 0.04] {
                posts.extend(bar([s, s + 0.04], [a.base, top - 0.04]));
            }
        }
        let id = k.block(&format!("up.guard{n}"), "stair_rail");
        k.inst(id).parent = Some(c.stair);
        let of = |role, cells| Piece {
            role,
            ..piece(id, cells)
        };
        k.body(vec![of("rail", rail), of("post", posts)]);
    }
    runs.len()
}

/// The guards round the well and on a landing are 1.0 m high, and 36 in (914 mm) are asked (7.2, `GuardHeight`): the
/// checker measures each from the floor or the landing it stands on.
#[test]
fn guards_stand_on_their_floor_and_are_high_enough() {
    for shape in Shape::ALL.into_iter().take(3) {
        for (name, f) in upright() {
            for mirrored in [false, true] {
                for (lower, sound) in [(0.0, true), (0.085, true), (0.087, false)] {
                    let p = Plan {
                        shape,
                        mirrored,
                        ..straight()
                    };
                    let (mut k, c) = built(f, &p);
                    let count = guards(&mut k, &c, lower);
                    // A guard round the well, and one on the landing where there is one.
                    let landing = usize::from(shape != Shape::Straight);
                    assert!(count > landing, "{shape:?}: {count}");
                    let b = k.prove();
                    let what = format!("{shape:?}, {name}, mirrored {mirrored}, {lower}");
                    if sound {
                        accepted(&what, &b);
                    } else {
                        assert_eq!(failing(&b), [R1], "{what}: {:?}", faults(&b));
                        refused(&what, &b, R1, Verdict::Refuted, &["914.4 mm is required"]);
                    }
                }
            }
        }
    }
}
