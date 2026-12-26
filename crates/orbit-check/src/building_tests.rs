//! The fixture pairs of 12.7 for the obligations of a building (C2, H1, L1, S1, R1, F1 to F3), under the full check, and
//! the faults seeded in them.

use orbit_base::bundle::*;
use orbit_base::ids::InstId;
use orbit_base::num::{P3i, Plane, V2, V3};
use orbit_base::rules::Measure;
use proptest::prelude::*;

use crate::buildings::*;
use crate::clip::Convex;
use crate::contacts::{touch, Table};
use crate::fixture_tests::{ends, failures, mirrored, path, shifted, verdicts, Tap};
use crate::index::Index;
use crate::stairs::Stair;
use crate::testkit::fixtures::{Expect, OBLIQUE, STRAIGHT};
use crate::testkit::{box_cell, prism_cell, Kit, Pose};
use ObligationClass::*;
use Verdict::{Proven, Refuted, Undecided};

/// What is not as it should be with a report: nothing, for the report a fixture asks for.
fn complaint(r: &Report, expect: &Expect, also: &[ObligationClass]) -> Option<String> {
    let Expect::Refuted(class, words) = expect else {
        return (!r.accepted).then(|| format!("not accepted: {:#?}", failures(r)));
    };
    let said = |v: &&(ObligationClass, _, Verdict, String)| {
        v.0 == *class && v.2 == Verdict::Refuted && v.3.contains(words)
    };
    let stray = r
        .verdicts
        .iter()
        .any(|v| v.2 != Verdict::Proven && v.0 != *class && !also.contains(&v.0));
    (r.accepted || !r.verdicts.iter().any(|v| said(&v)) || stray)
        .then(|| format!("not {class:?} {words:?} alone: {:#?}", failures(r)))
}

#[test]
fn every_building_comes_to_its_verdict_and_fails_for_its_own_reason_only() {
    let mut wrong = Vec::new();
    for (name, bundle, expect, also) in all() {
        let bundle = if is_filed(&name) {
            let text = std::fs::read_to_string(path(&name)).unwrap();
            serde_json::from_str::<ProofBundle>(&text).unwrap()
        } else {
            bundle
        };
        if let Some(why) = complaint(&crate::check(&bundle), &expect, &also) {
            wrong.push(format!("{name}: {why}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The verdict of one class: the worst of its rows.
fn verdict(r: &Report, class: ObligationClass) -> Verdict {
    let mut of = r
        .verdicts
        .iter()
        .filter(|v| v.0 == class)
        .map(|v| v.2)
        .peekable();
    assert!(of.peek().is_some(), "no {class:?} was decided");
    of.max_by_key(|v| match v {
        Proven => 0,
        Undecided => 1,
        Refuted => 2,
    })
    .unwrap()
}

/// Changes a building, writes all its evidence again, and checks it.
fn again(b: ProofBundle, change: impl FnOnce(&mut ProofBundle)) -> Report {
    crate::check(&b.tap(change).tap(certify))
}

/// Changes a building and leaves its evidence as it was.
fn tampered(b: ProofBundle, change: impl FnOnce(&mut ProofBundle)) -> Report {
    crate::check(&b.tap(change))
}

fn named(b: &ProofBundle, name: &str) -> InstId {
    b.instances.iter().find(|r| &*r.path == name).unwrap().inst
}

fn move_cell(c: &mut CellRow, by: V3) {
    let snap = P3i::snap(by);
    let by = snap.to_v3();
    for v in &mut c.verts {
        (0..3).for_each(|k| v.0[k] += snap.0[k]);
    }
    c.planes.iter_mut().for_each(|p| p.d += p.n.dot(by));
}

const NONE: fn(&mut ProofBundle) = |_| {};

// --- Metamorphic ------------------------------------------------------------------------------------------------------

#[test]
fn moving_a_building_changes_no_verdict() {
    for (name, b, _, _) in all().into_iter().filter(|b| is_filed(&b.0)) {
        let want = verdicts(&crate::check(&b));
        for by in [[1 << 20, -(3 << 20), 5 << 20], [77_777, 1_234_567, -98_765]] {
            assert_eq!(verdicts(&crate::check(&shifted(&b, by))), want, "{name}");
        }
    }
}

#[test]
fn turning_a_building_by_30_degrees_changes_no_verdict() {
    let list = all();
    let of = |b: &ProofBundle| {
        let r = crate::check(b);
        let v = verdicts(&r).into_iter();
        // Which pairs have meeting boxes depends on the angle, so C1 is compared as a whole.
        let rest: Vec<_> = v.filter(|x| x.0 != C1 && !x.1.is_empty()).collect();
        (rest, verdict(&r, C1))
    };
    let mut pairs = 0;
    for (name, turned, _, _) in list.iter().filter(|b| b.0.contains("-30.")) {
        let twin = name.replace("-30.", ".");
        let straight = &list.iter().find(|b| b.0 == twin).unwrap().1;
        assert_eq!(of(turned), of(straight), "{name}");
        pairs += 1;
    }
    assert!(pairs >= 40);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn splitting_a_wall_under_a_slab_changes_no_verdict(at in 0.05..0.95f64, angle in 0.0..std::f64::consts::TAU) {
        let pose = Pose::angled(angle, 2., 1., 0.);
        let (whole, split) = (pieces(pose, &[0., 1.]), pieces(pose, &[0., at, 1.]));
        let (whole, split) = (crate::check(&whole), crate::check(&split));
        prop_assert!(whole.accepted, "{:?}", failures(&whole));
        prop_assert_eq!(verdicts(&whole), verdicts(&split));
    }
}

// --- Oracles (12.7) ---------------------------------------------------------------------------------------------------

/// Whether two convex polygons with integer corners have no interior point in common, in exact arithmetic: some edge of
/// one has the other wholly on its outside.
fn apart(a: &[(i64, i64)], b: &[(i64, i64)]) -> bool {
    let beyond = |p: &[(i64, i64)], q: &[(i64, i64)]| {
        (0..p.len()).any(|i| {
            let (s, t) = (p[i], p[(i + 1) % p.len()]);
            q.iter()
                .all(|c| (t.0 - s.0) * (c.1 - s.1) - (t.1 - s.1) * (c.0 - s.0) <= 0)
        })
    };
    beyond(a, b) || beyond(b, a)
}

fn polygon(points: &[(i64, i64)]) -> Option<Vec<(i64, i64)>> {
    let hull = Convex::hull(points.iter().map(|p| V2::new(p.0 as f64, p.1 as f64)));
    let corners: Vec<_> = hull
        .corners()
        .iter()
        .map(|p| (p.x as i64, p.y as i64))
        .collect();
    (corners.len() >= 3 && !hull.is_flat()).then_some(corners)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Two random prisms, decided exactly on their integer corners, and by the checker on the snapped cells, straight and
    /// turned through an arbitrary angle.
    #[test]
    fn c1_oracle_on_random_convex_pairs(
        p in prop::collection::vec((0i64..7, 0i64..7), 3..6),
        q in prop::collection::vec((0i64..7, 0i64..7), 3..6),
        (z0, h0, z1, h1) in (0i64..4, 1i64..4, 0i64..4, 1i64..4),
        angle in 0.0..std::f64::consts::TAU,
    ) {
        let (Some(p), Some(q)) = (polygon(&p), polygon(&q)) else { return Ok(()) };
        let free = z0 + h0 <= z1 || z1 + h1 <= z0 || apart(&p, &q);
        for pose in [STRAIGHT, Pose::angled(angle, 1.7, -2.3, 0.4)] {
            let real = |c: &[(i64, i64)]| -> Vec<(f64, f64)> {
                c.iter().map(|c| (c.0 as f64, c.1 as f64)).collect()
            };
            let mut k = Kit::new();
            k.solid("left", "object", prism_cell(pose, &real(&p), z0 as f64, (z0 + h0) as f64));
            k.solid("right", "object", prism_cell(pose, &real(&q), z1 as f64, (z1 + h1) as f64));
            let r = crate::check(&k.finish());
            let want = if free { Proven } else { Refuted };
            prop_assert_eq!(verdict(&r, C1), want, "{:?}", failures(&r));
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(60))]

    /// A window anywhere in a wall 4 m by 2.7 m, in whole centimetres: H1 holds where 50 mm of wall is left on each side.
    #[test]
    fn h1_oracle_on_random_windows(
        x0 in 0i64..12, x1 in 388i64..=400, z0 in 0i64..12, z1 in 258i64..=270,
        angle in 0.0..std::f64::consts::TAU,
    ) {
        let whole = x0 >= 5 && x1 <= 395 && z0 >= 5 && z1 <= 265;
        let void = [x0, x1, z0, z1].map(|c| c as f64 / 100.);
        for pose in [STRAIGHT, Pose::angled(angle, 3., 1., 0.)] {
            let r = crate::check(&hosted(pose, Hosted { void, guest: void, ..Hosted::default() }));
            prop_assert_eq!(verdict(&r, H1) == Proven, whole, "{:?}", failures(&r));
        }
    }

    /// 6.10 part 3: the wall bears where at least half of its 200 mm reaches the roof.
    #[test]
    fn f3_holds_from_half_the_top_on(e in 0.02..0.18f64, angle in 0.0..std::f64::consts::TAU) {
        prop_assume!((e - 0.1).abs() > 1.0e-3);
        let b = house(Pose::angled(angle, 0., 0., 0.), House { west: [e, e], ..House::default() });
        let r = crate::check(&b);
        prop_assert_eq!(verdict(&r, F3) == Proven, e > 0.1, "{:?}", failures(&r));
        prop_assert_eq!(verdict(&r, F2), Proven);
    }

    /// The ring of 100 mm on the underside, whose ridge is 2.3125 m up the slope, ends at 2.2125 m.
    #[test]
    fn h1_a_skylight_moves_up_to_100_mm_from_the_ridge(v in 0.95..1.5f64) {
        prop_assume!((v - 1.4125).abs() > 1.0e-3);
        let b = house(STRAIGHT, House { middle: Middle::Skylight(v), ..House::default() });
        let r = crate::check(&b);
        prop_assert_eq!(verdict(&r, H1) == Proven, v < 1.4125, "{:?}", failures(&r));
    }

    #[test]
    fn l1_a_beam_is_free_of_the_arrival_from_2_032_m_on(z in 4.6..4.9f64) {
        prop_assume!((z - 4.732).abs() > 2.0e-4);
        let r = crate::check(&climb(STRAIGHT, Climb { beam: Some(z), ..Climb::default() }));
        prop_assert_eq!(verdict(&r, L1) == Proven, z > 4.732, "{:?}", failures(&r));
    }
}

// --- C2 and the contact table -----------------------------------------------------------------------------------------

#[test]
fn a_contact_is_measured_where_two_faces_meet() {
    let two = |x: [f64; 2], y: [f64; 2], z: [f64; 2]| {
        let mut k = Kit::new();
        k.solid(
            "a",
            "object",
            box_cell(OBLIQUE, [0., 1.], [0., 1.], [0., 1.]),
        );
        k.solid("b", "object", box_cell(OBLIQUE, x, y, z));
        k.finish()
    };
    // Where the second box is, and the area of the contact; None where there is none.
    for (x, y, z, area) in [
        ([1., 2.], [0., 1.], [0., 1.], Some(1.)),
        ([1., 2.], [0.5, 2.], [0.25, 1.], Some(0.375)),
        ([0.2, 0.3], [0.2, 0.4], [1., 2.], Some(0.02)),
        ([1.001, 2.], [0., 1.], [0., 1.], None),
        ([2., 3.], [0., 1.], [0., 1.], None),
        ([0.5, 2.], [0., 1.], [0., 1.], None),
    ] {
        let b = two(x, y, z);
        let ix = Index::new(&b);
        let t = touch(&ix, CellAddr::Body(0, 0), CellAddr::Body(1, 0)).filter(|t| t.is_surface());
        match (area, t) {
            (None, None) => {}
            (Some(want), Some(t)) => {
                assert!((t.area - want).abs() < 1e-4, "{} for {want}", t.area);
                assert!(t.holds());
            }
            (want, t) => panic!("{want:?} and {t:?} for {x:?}"),
        }
    }
    // Two blocks that touch along an edge have a contact as wide as the tolerance, which is no surface.
    let b = two([1., 2.], [1., 2.], [0., 1.]);
    let t = touch(&Index::new(&b), CellAddr::Body(0, 0), CellAddr::Body(1, 0));
    assert!(t.is_none_or(|t| !t.is_surface() && !t.holds()));
    // 0.25 cm² is enough and a quarter of it is not.
    for (w, holds) in [(0.005, true), (0.0025, false)] {
        let b = two([0.5, 0.5 + w], [0.5, 0.5 + w], [1., 2.]);
        let t = touch(&Index::new(&b), CellAddr::Body(0, 0), CellAddr::Body(1, 0)).unwrap();
        assert_eq!(t.holds(), holds, "{}", t.area);
    }
}

/// Every way 12.7 names to spoil a row of the contact table, and some more.
#[test]
fn a_spoilt_contact_is_rejected_and_shows_nothing() {
    type Change = fn(&mut ContactRow);
    let spoil: [(&str, Change); 9] = [
        ("not in a face of each cell", |c| {
            c.polygon.iter_mut().for_each(|p| p.0[2] += 3 << 20)
        }),
        ("not in a face of each cell", |c| c.b = CellAddr::Body(0, 0)),
        ("not convex and counter-clockwise", |c| c.polygon.reverse()),
        ("not convex and counter-clockwise", |c| {
            c.polygon.iter_mut().for_each(|p| p.0[1] += 1000)
        }),
        ("not convex and counter-clockwise", |c| c.plane.d += 0.01),
        ("not a polygon", |c| c.polygon.truncate(2)),
        ("not a polygon", |c| c.b = c.a),
        ("does not exist", |c| c.b = CellAddr::Body(1, 7)),
        ("between two final cells", |c| c.b = CellAddr::Shell(1, 0)),
    ];
    let base = shelf(STRAIGHT, 0.);
    let (wall, stack) = (named(&base, "big"), named(&base, "stack"));
    let row = base
        .evidence
        .iter()
        .find(|o| o.class == C2 && o.subjects.contains(&wall) && o.subjects.contains(&stack))
        .and_then(|o| match &o.evidence {
            Evidence::Certificates(c) => match &c[0] {
                Certificate::Contact(rows) => Some(rows[0] as usize),
                _ => None,
            },
            _ => None,
        })
        .unwrap();
    for (words, change) in spoil {
        let mut b = base.clone();
        change(&mut b.contacts[row]);
        let table = Table::new(&Index::new(&b));
        let why = table.get(row as u32).unwrap().as_ref().unwrap_err().clone();
        assert!(why.contains(words), "{why}, not {words}");
        let r = crate::check(&b);
        assert!(!r.accepted);
        // It is evidence that is wrong and not the design: undecided, unless the row is malformed as such.
        if !r.verdicts.iter().all(|v| v.3.contains("malformed")) {
            assert_ne!(verdict(&r, C2), Proven, "{words}");
        }
    }
    // A normal that is not of length one is no plane, here as anywhere.
    for k in [0.5, 2., f64::NAN] {
        let r = tampered(base.clone(), |b| {
            b.contacts[row].plane.n = b.contacts[row].plane.n * k
        });
        assert!(!r.accepted, "{k}");
    }
}

#[test]
fn c2_a_contact_nobody_showed_is_undecided_and_an_absent_one_refuted() {
    let forget = |b: &mut ProofBundle| {
        for o in b.evidence.iter_mut().filter(|o| o.class == C2) {
            o.evidence = Evidence::Certificates(vec![Certificate::Contact(vec![])]);
        }
    };
    let r = tampered(shelf(STRAIGHT, 0.), forget);
    ends(&r, C2, Undecided, "no certificate shows the contact");
    ends(
        &tampered(shelf(STRAIGHT, 0.037), forget),
        C2,
        Refuted,
        "clear of it",
    );
    let r = tampered(shelf(STRAIGHT, 0.), |b| {
        for o in b.evidence.iter_mut().filter(|o| o.class == C2) {
            o.evidence = Evidence::Certificates(vec![Certificate::Contact(vec![999])]);
        }
    });
    ends(&r, E1, Refuted, "names contact 999 of 3");
    // One row named many times is one contact: 1.5 mm by 3 mm is not 0.25 cm² however often it is counted.
    let mut k = Kit::new();
    let a = k.solid(
        "a",
        "object",
        box_cell(STRAIGHT, [0., 1.], [0., 1.], [-1., 0.]),
    );
    let c = k.solid(
        "c",
        "object",
        box_cell(STRAIGHT, [0., 0.0015], [0., 0.003], [0., 1.]),
    );
    k.relate(RelationKind::On, c, a, 0.);
    let mut b = k.finish().tap(certify);
    for o in b.evidence.iter_mut().filter(|o| o.class == C2) {
        o.evidence = Evidence::Certificates(vec![Certificate::Contact(vec![0; 9])]);
    }
    ends(&crate::check(&b), C2, Refuted, "along less than 0.25 cm²");
}

/// A cover in the evidence of H1 decides nothing, but a false one is not let pass.
#[test]
fn a_stated_cover_must_be_true() {
    let base = hosted(STRAIGHT, Hosted::default());
    let with = |surface: Surface, piece: Vec<P3i>| {
        tampered(base.clone(), |b| {
            for o in b.evidence.iter_mut().filter(|o| o.class == H1) {
                o.evidence = Evidence::Certificates(vec![Certificate::Cover(vec![(
                    surface,
                    vec![piece.clone()],
                )])]);
            }
        })
    };
    let s = &base.bodies[1].skin[0];
    let ring: Vec<P3i> = s
        .ring
        .iter()
        .map(|i| base.bodies[1].skin_verts[*i as usize])
        .collect();
    let r = with(Surface::Skin(1, 0), ring.clone());
    assert!(r.accepted, "{:?}", failures(&r));
    let away = ring
        .iter()
        .map(|p| P3i([p.0[0] + (9 << 20), p.0[1], p.0[2]]))
        .collect();
    let back = ring.iter().rev().copied().collect();
    for piece in [away, back, vec![]] {
        ends(
            &with(Surface::Skin(1, 0), piece),
            H1,
            Undecided,
            "a stated cover",
        );
    }
    ends(
        &with(Surface::Skin(1, 9999), ring),
        E1,
        Refuted,
        "names skin piece 9999",
    );
}

// --- S1 ---------------------------------------------------------------------------------------------------------------

#[test]
fn s1_names_every_floating_component_and_takes_the_ground_where_there_is_no_terrain() {
    let r = crate::check(&stack(
        STRAIGHT,
        &[("a", 0., 1.), ("b", 1.5, 2.), ("c", 2., 3.)],
    ));
    for name in ["`b`", "`c`"] {
        ends(&r, S1, Refuted, &format!("floating: {name}"));
    }
    assert_eq!(
        r.verdicts
            .iter()
            .filter(|v| v.0 == S1 && v.2 == Refuted)
            .count(),
        2
    );
    let free = |low: f64, ground: f64| {
        let mut k = Kit::new();
        k.solid(
            "a",
            "object",
            box_cell(OBLIQUE, [0., 1.], [0., 1.], [low, low + 1.]),
        );
        k.solid(
            "b",
            "object",
            box_cell(OBLIQUE, [0., 1.], [0., 1.], [low + 1., low + 2.]),
        );
        let mut b = k.finish();
        b.ground = ground;
        certify(&mut b);
        crate::check(&b)
    };
    assert!(free(0., 0.).accepted);
    assert!(free(-0.5, 0.).accepted);
    assert!(free(2., 2.).accepted);
    ends(&free(0.001, 0.), S1, Refuted, "floating: `a`");
}

/// What owes S1 is told by the tags of the cells: a body of several blocks owes it for those of its components that are
/// no site block, whichever of its members it goes by.
#[test]
fn s1_a_body_shared_with_a_site_block_owes_it_for_the_rest() {
    let with = |site: &str, low: f64, first: usize| {
        let mut k = Kit::new();
        let block = |x: [f64; 2], z: [f64; 2]| box_cell(OBLIQUE, x, [0., 1.], z);
        let ground = k.block("ground", "site");
        let a = k.block("a", "object");
        let mut one = block([0., 1.], [-1., 0.]);
        let mut two = block([0., 1.], [low, low + 1.]);
        (one.inst, two.inst) = (ground, a);
        let mut body = loose(vec![one, two]);
        (body.id, body.members) = ([ground, a][first], vec![ground, a]);
        k.b.bodies.push(body);
        let mut b = k.finish();
        b.ground = -5.;
        for kind in b.kinds.iter_mut().filter(|k| &*k.class == "site") {
            kind.name = site.into();
        }
        certify(&mut b);
        let id = [b.bodies[0].id];
        if first == 0 {
            // `certify` files no S1 for a body that goes by the id of a site block, and here it is owed.
            ends(&crate::check(&b), E1, Refuted, "missing obligation: S1");
            b.evidence.push(Obligation {
                class: S1,
                subjects: id.to_vec(),
                evidence: Evidence::Certificates(vec![Certificate::Data]),
            });
        }
        crate::check(&b)
    };
    for first in [0, 1] {
        let r = with("terrain", 0., first);
        assert!(r.accepted, "{:?}", failures(&r));
        ends(&with("terrain", 0.5, first), S1, Refuted, "floating: `a`");
        let r = with("water", 0.5, first);
        ends(&r, S1, Refuted, "floating: `a`");
        assert!(!failures(&r).iter().any(|f| f.contains("`ground` body")));
        // Fused with water is not held up by it.
        ends(&with("water", 0., first), S1, Refuted, "floating:");
    }
}

/// "`water` is neither a root nor a support" (12.5).
#[test]
fn s1_water_carries_nothing() {
    let r = again(stack(STRAIGHT, &[("a", 0., 1.)]), |b| {
        let site = b.kinds.iter_mut().find(|k| &*k.class == "site").unwrap();
        site.name = "water".into();
        b.ground = -5.;
    });
    ends(&r, S1, Refuted, "floating: `a`");
}

#[test]
fn s1_a_stated_path_must_be_one() {
    let base = stack(STRAIGHT, &[("a", 0., 1.), ("b", 1., 2.)]);
    let b = named(&base, "b");
    let row = base
        .contacts
        .iter()
        .position(|c| (c.a, c.b) == (CellAddr::Body(1, 0), CellAddr::Body(2, 0)))
        .unwrap() as u32;
    let with = |steps: Vec<(CompRef, CompRef, u32)>| {
        tampered(base.clone(), |x| {
            let o = x
                .evidence
                .iter_mut()
                .find(|o| o.class == S1 && o.subjects == [b])
                .unwrap();
            o.evidence = Evidence::Certificates(vec![Certificate::Path(steps)]);
        })
    };
    let r = with(vec![(CompRef(2, 0), CompRef(1, 0), row)]);
    assert!(r.accepted, "{:?}", failures(&r));
    ends(
        &with(vec![(CompRef(2, 0), CompRef(0, 0), row)]),
        S1,
        Undecided,
        "does not join",
    );
    ends(
        &with(vec![(CompRef(2, 5), CompRef(1, 0), row)]),
        E1,
        Refuted,
        "a cell that does not exist",
    );
    ends(
        &with(vec![(CompRef(2, 0), CompRef(1, 0), 77)]),
        E1,
        Refuted,
        "names contact 77",
    );
    // A component goes by its lowest cell.
    let split = pieces(STRAIGHT, &[0., 0.5, 1.]);
    let r = tampered(split.clone(), |x| {
        let wall = named(x, "shell");
        let o = x
            .evidence
            .iter_mut()
            .find(|o| o.class == S1 && o.subjects == [wall])
            .unwrap();
        let step = (CompRef(1, 1), CompRef(0, 0), 0);
        o.evidence = Evidence::Certificates(vec![Certificate::Path(vec![step])]);
    });
    ends(&r, S1, Undecided, "not the lowest cell");
    let r = tampered(base.clone(), |b| b.contacts.clear());
    ends(
        &r,
        S1,
        Undecided,
        "no row of the contact table supports `b`",
    );
}

// --- H1 ---------------------------------------------------------------------------------------------------------------

#[test]
fn h1_framed_needs_its_rail_and_runs_from_mullion_to_mullion() {
    for pose in [STRAIGHT, OBLIQUE] {
        for (bay, words) in [
            (Bay::NoRail, "no rail crosses the bay above the void"),
            (Bay::Short, "does not run from mullion to mullion"),
        ] {
            ends(&crate::check(&framed(pose, bay)), H1, Refuted, words);
        }
    }
}

#[test]
fn h1_a_niche_ends_inside_its_wall() {
    let niche = Hosted {
        half: true,
        niche: true,
        ..Hosted::default()
    };
    for pose in [STRAIGHT, OBLIQUE] {
        assert_eq!(
            verdict(&crate::check(&hosted(pose, niche.clone())), H1),
            Proven
        );
        // It has a face like any other void, and is surrounded there.
        let void = [0.02, 2.2, 0.9, 2.1];
        let near = Hosted {
            void,
            guest: void,
            ..niche.clone()
        };
        ends(
            &crate::check(&hosted(pose, near)),
            H1,
            Refuted,
            "does not surround the void on the face",
        );
    }
}

#[test]
fn h1_a_shaft_never_lands_on_a_wall_head() {
    let b = house(
        STRAIGHT,
        House {
            middle: Middle::Skylight(0.1),
            ..House::default()
        },
    );
    ends(
        &crate::check(&b),
        H1,
        Refuted,
        "carried on 100 mm below the roof, meets `south`",
    );
}

#[test]
fn h1_a_skylight_clear_of_a_valley_is_whole() {
    assert_eq!(verdict(&crate::check(&valley(OBLIQUE, 0.2)), H1), Proven);
    assert_eq!(verdict(&crate::check(&valley(OBLIQUE, 0.05)), H1), Refuted);
}

// --- L1 ---------------------------------------------------------------------------------------------------------------

/// The seeded faults of 12.7 in the zones of a stair: a zone that is not where the stair is proves nothing, however free.
#[test]
fn l1_a_zone_must_stand_on_its_stair() {
    let base = climb(STRAIGHT, Climb::default());
    let tilted = {
        let end = 14. * GOING;
        let up = |s: f64| pitch(s) + 0.1 * (s + NOSE);
        let profile = [
            (-NOSE, up(-NOSE)),
            (end, up(end)),
            (end, up(end) + HEAD),
            (-NOSE, up(-NOSE) + HEAD),
        ];
        prism_cell(STRAIGHT.elevation(), &profile, -0.44, 0.44)
    };
    type Change = Box<dyn Fn(&mut ProofBundle)>;
    let mut faults: Vec<(&str, Change)> = vec![
        (
            "does not stand on the nosing line of tread 1",
            Box::new(|b| move_cell(&mut b.clearances[0].cells[0], V3::new(0., 0., 0.3))),
        ),
        (
            "does not stand on the nosing line of tread 14",
            Box::new(move |b| {
                let inst = b.clearances[0].owner;
                b.clearances[0].cells[0] = tilted.clone().tap(|c| c.inst = inst);
            }),
        ),
        (
            "does not cover the flight's treads",
            Box::new(|b| move_cell(&mut b.clearances[0].cells[0], V3::new(0., 0.2, 0.))),
        ),
        (
            "the zone `foot`",
            Box::new(|b| move_cell(&mut b.clearances[1].cells[0], V3::new(-0.3, 0., 0.))),
        ),
        (
            "the zone `arrival`",
            Box::new(|b| move_cell(&mut b.clearances[2].cells[0], V3::new(0., 0., 0.1))),
        ),
        ("has no cells", Box::new(|b| b.clearances[2].cells.clear())),
        (
            "0 landings and 1 landing zones",
            Box::new(|b| {
                let mut z = b.clearances[1].clone();
                z.kind = ClearanceKind::Landing;
                b.clearances.push(z);
            }),
        ),
    ];
    for k in 0..3 {
        faults.push((
            "owes one",
            Box::new(move |b| {
                b.clearances.remove(k);
            }),
        ));
    }
    for (words, change) in &faults {
        ends(&again(base.clone(), change), L1, Refuted, words);
    }
}

#[test]
fn l1_a_low_zone_is_not_headroom() {
    let r = again(climb(STRAIGHT, Climb::default()), |b| {
        let inst = b.clearances[1].owner;
        let low = box_cell(STRAIGHT, [-NOSE - 1., -NOSE], [-0.44, 0.44], [0., 2.]);
        b.clearances[1].cells[0] = low.tap(|c| c.inst = inst);
    });
    assert_eq!(verdict(&r, L1), Refuted, "{:?}", failures(&r));
}

#[test]
fn l1_a_u_stair_and_its_landing() {
    for pose in [STRAIGHT, OBLIQUE] {
        let r = crate::check(&u_stair(pose, 8, 1.));
        assert_eq!(
            (verdict(&r, L1), verdict(&r, R1)),
            (Proven, Proven),
            "{:?}",
            failures(&r)
        );
        let r = again(u_stair(pose, 8, 1.), |b| {
            b.clearances[2].cells.truncate(1);
        });
        ends(&r, L1, Refuted, "the zone `landing`");
        ends(
            &again(u_stair(pose, 8, 1.), |b| {
                b.clearances.remove(2);
            }),
            L1,
            Refuted,
            "",
        );
    }
}

#[test]
fn l1_an_l_stair_turns_on_its_landing() {
    for pose in [STRAIGHT, OBLIQUE] {
        let r = crate::check(&l_stair(pose, 7, 1.));
        assert_eq!(
            (verdict(&r, L1), verdict(&r, R1)),
            (Proven, Proven),
            "{:?}",
            failures(&r)
        );
        // The second flight is as wide as the landing is deep.
        let r = crate::check(&l_stair(pose, 7, 0.9));
        ends(
            &r,
            R1,
            Refuted,
            "stair.width.min: flight 2 measures 900.0 mm",
        );
        let r = again(l_stair(pose, 7, 1.), |b| {
            let by = pose.vector(V3::new(0., -0.1, 0.));
            move_cell(&mut b.clearances[2].cells[0], by);
        });
        ends(&r, L1, Refuted, "the zone `landing`");
    }
}

#[test]
fn l1_a_spiral_owes_a_zone_on_every_tread() {
    for pose in [STRAIGHT, OBLIQUE] {
        let r = crate::check(&spiral(pose, 12, 30., false));
        assert_eq!(
            (verdict(&r, L1), verdict(&r, R1)),
            (Proven, Proven),
            "{:?}",
            failures(&r)
        );
        for k in [0, 5, 11] {
            let r = again(spiral(pose, 12, 30., false), |b| {
                b.clearances.remove(k);
            });
            ends(
                &r,
                L1,
                Refuted,
                &format!("no headroom zone stands on step {}", k + 1),
            );
        }
        // 38 degrees a tread bring the ninth tread round over the foot.
        assert_eq!(
            verdict(&crate::check(&spiral(pose, 12, 38., false)), L1),
            Refuted
        );
    }
}

/// The approaches of a spiral are where 7.8 puts them: at the foot behind the first riser, against the heading of travel;
/// at the top along the radius through the middle of the platform; the clear width by the landing depth.
#[test]
fn l1_the_approaches_of_a_spiral_lie_at_its_ends() {
    let zone = |b: &ProofBundle, top: bool| {
        let kind = ClearanceKind::Approach { top };
        b.clearances.iter().position(|z| z.kind == kind).unwrap()
    };
    for base in [
        spiral(STRAIGHT, 12, 30., false),
        mirrored(&spiral(STRAIGHT, 12, 30., false)),
    ] {
        let side = f64::from(base.stairs[0].axis.unwrap().2);
        // The foot lies along x = 0.1 to 0.84 and y = -1 to 0; mirrored, x changes sign.
        for (by, words) in [
            (V3::new(0., -0.05, 0.), "at the foot"),
            (V3::new(0.05 * side, 0., 0.), "at the foot"),
            (V3::new(-0.05 * side, 0., 0.), "at the foot"),
            (V3::new(4. * side, -4., 0.), "at the foot"),
            (V3::new(0., 0., 0.01), "does not lie on the floor there"),
        ] {
            let r = again(base.clone(), |b| {
                let i = zone(b, false);
                move_cell(&mut b.clearances[i].cells[0], by);
            });
            ends(&r, L1, Refuted, words);
        }
        let out = {
            let c = &base.clearances[zone(&base, true)].cells[0];
            let n = c.planes[1].n;
            assert!(n.z.abs() < 1e-9);
            n
        };
        for by in [
            out * 0.05,
            V3::Z.cross(out) * 0.05,
            V3::Z.cross(out) * -0.05,
        ] {
            let r = again(base.clone(), |b| {
                let i = zone(b, true);
                move_cell(&mut b.clearances[i].cells[0], by);
            });
            ends(&r, L1, Refuted, "at the arrival");
        }
        for top in [false, true] {
            let r = again(base.clone(), |b| {
                let i = zone(b, top);
                b.clearances.remove(i);
            });
            ends(&r, L1, Refuted, "0 approach zones at one end");
        }
    }
}

/// `handed: cw` (7.8) is the mirror image: it measures the same and comes to the same verdicts.
#[test]
fn a_clockwise_spiral_is_the_mirror_of_the_other() {
    for pose in [STRAIGHT, OBLIQUE] {
        for (degrees, rail) in [(30., false), (30., true), (24., false), (38., false)] {
            let left = spiral(pose, 12, degrees, rail);
            let right = mirrored(&left);
            assert_eq!(right.stairs[0].axis.unwrap().2, -1);
            let measures = |b: &ProofBundle| -> Vec<f64> {
                let ix = Index::new(b);
                let stair = Stair::read(&ix, named(b, "coil")).unwrap();
                [
                    Measure::RiserMax,
                    Measure::WalkGoingMin,
                    Measure::StairWidth,
                    Measure::HandrailHeight,
                ]
                .into_iter()
                .flat_map(|m| {
                    let mut v: Vec<f64> = stair
                        .measure(&ix, m)
                        .unwrap()
                        .iter()
                        .map(|x| x.value)
                        .collect();
                    v.sort_by(f64::total_cmp);
                    v
                })
                .collect()
            };
            let (a, b) = (measures(&left), measures(&right));
            assert_eq!(a.len(), b.len());
            assert!(a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-5));
            let (l, r) = (again(left, NONE), again(right, NONE));
            for class in [L1, R1, C1, G4] {
                assert_eq!(
                    verdict(&l, class),
                    verdict(&r, class),
                    "{degrees} {class:?} {:?}",
                    failures(&r)
                );
            }
        }
    }
}

/// Two leaves, each with its swing: a leaf goes with the hinge nearest to it, and both stand in the clear width when open.
#[test]
fn l1_and_r1_a_double_door() {
    let double = |width: f64| Hinged {
        width,
        double: true,
        ..Hinged::default()
    };
    for pose in [STRAIGHT, OBLIQUE] {
        let r = crate::check(&hinged(pose, double(1.9)));
        assert!(r.accepted, "{:?}", failures(&r));
        // 816 - 100 of frame, less two leaves of 40: 636 mm.
        let r = crate::check(&hinged(pose, double(0.816)));
        ends(
            &r,
            R1,
            Refuted,
            "door.clear.min: the clear width measures 636.0 mm",
        );
        let r = again(hinged(pose, double(1.9)), |b| {
            b.clearances.remove(1);
        });
        assert_eq!(verdict(&r, L1), Refuted, "{:?}", failures(&r));
        let folded = Hinged {
            covers: 180.,
            states: 180.,
            ..double(1.9)
        };
        let r = crate::check(&hinged(pose, folded));
        assert!(r.accepted, "{:?}", failures(&r));
    }
}

#[test]
fn l1_a_door_swings_its_leaf_through_a_right_angle() {
    type Change = fn(&mut ProofBundle);
    let faults: [(&str, Change); 6] = [
        ("is hinged and has no swing", |b| b.clearances.clear()),
        ("does not turn about a vertical edge of the leaf", |b| {
            if let ClearanceKind::Swing { hinge, .. } = &mut b.clearances[0].kind {
                hinge.x += 0.01;
            }
        }),
        ("a door opens at least 90", |b| {
            if let ClearanceKind::Swing { angle, .. } = &mut b.clearances[0].kind {
                *angle = 1.2;
            }
        }),
        ("covers 30.0 degrees", |b| {
            b.clearances[0].cells.remove(1);
        }),
        ("not as high as the leaf", |b| {
            move_cell(&mut b.clearances[0].cells[0], V3::new(0., 0., 0.1))
        }),
        ("does not reach the hinge axis", |b| {
            move_cell(&mut b.clearances[0].cells[0], V3::new(0.1, 0., 0.))
        }),
    ];
    for (words, change) in faults {
        ends(
            &again(hinged(STRAIGHT, Hinged::default()), change),
            L1,
            Refuted,
            words,
        );
    }
    // A door that does not say how it moves is held to be hinged.
    let r = tampered(hosted(STRAIGHT, Hosted::default()), |b| {
        let front = named(b, "front");
        let row = b.instances.iter_mut().find(|r| r.inst == front).unwrap();
        let kind = row.kind;
        let kind = &mut b.kinds[kind as usize];
        (kind.name, kind.class) = ("door".into(), "door".into());
    });
    ends(&r, E1, Refuted, "");
}

// --- R1 ---------------------------------------------------------------------------------------------------------------

/// What a stair measures, against the numbers it was drawn from (7.10 case 1).
#[test]
fn r1_measures_what_was_drawn() {
    let all_near = |b: &ProofBundle, name: &str, m: Measure, n: usize, want: f64| {
        let ix = Index::new(b);
        let list = Stair::read(&ix, named(b, name))
            .unwrap()
            .measure(&ix, m)
            .unwrap();
        assert_eq!(list.len(), n, "{m:?}");
        for x in &list {
            assert!(
                (x.value - want).abs() < 1e-4,
                "{m:?}: {} is {}",
                x.what,
                x.value
            );
        }
    };
    for pose in [STRAIGHT, OBLIQUE] {
        let b = climb(pose, Climb::default());
        for (m, n, want) in [
            (Measure::RiserMax, 15, 0.18),
            (Measure::RiserMin, 15, 0.18),
            (Measure::RiserSpread, 1, 0.),
            (Measure::StairWidth, 1, 1.),
            (Measure::FlightRise, 1, 2.7),
            (Measure::LandingDepth, 0, 0.),
            (Measure::HandrailHeight, 8, 0.9),
            (Measure::GuardHeight, 1, 1.),
        ] {
            all_near(&b, "up", m, n, want);
        }
        // By the formula of 12.3 the last going ends at the arrival edge, where no nosing projects: 25 mm longer.
        let ix = Index::new(&b);
        let stair = Stair::read(&ix, named(&b, "up")).unwrap();
        let goings = stair.measure(&ix, Measure::GoingMin).unwrap();
        assert_eq!(goings.len(), 14);
        for (i, g) in goings.iter().enumerate() {
            let want = if i == 13 { 0.295 } else { 0.27 };
            assert!((g.value - want).abs() < 1e-4, "{} is {}", g.what, g.value);
        }
        let b = u_stair(pose, 8, 1.);
        for (m, n, want) in [
            (Measure::RiserMax, 16, 0.18),
            (Measure::FlightRise, 2, 1.44),
            (Measure::LandingDepth, 1, 1.),
        ] {
            all_near(&b, "up", m, n, want);
        }
        // The walk line is at 100 + 304.8 mm; the chord of two facets of 15 degrees there is 4 r sin 7.5°.
        let b = spiral(pose, 12, 30., false);
        for (m, n, want) in [
            (Measure::RiserMax, 12, 0.225),
            (
                Measure::WalkGoingMin,
                11,
                4. * 0.4048 * 7.5f64.to_radians().sin(),
            ),
            (Measure::StairWidth, 11, 0.74),
        ] {
            all_near(&b, "coil", m, n, want);
        }
    }
}

/// "To each vertex of its top face" (12.3): how a rail's ends are cut and its edges eased does not lower it, and no short
/// or level face at an end hides a top that is too low.
#[test]
fn r1_a_handrail_is_as_high_as_its_top_face() {
    let run = 14. * GOING;
    let slope: f64 = RISER / GOING;
    let depth = 0.04;
    // A rail of a stated outline in elevation, given as (position, height over the pitch line).
    let drawn = |outline: &[(f64, f64)]| {
        let points: Vec<(f64, f64)> = outline.iter().map(|(s, h)| (*s, pitch(*s) + h)).collect();
        prism_cell(STRAIGHT.elevation(), &points, -0.495, -0.465)
    };
    // Along the slope, cut square at both ends, of a section given from the middle of its top.
    let axis = V3::new(1., 0., slope).normalized().unwrap();
    let bar = |section: &[(f64, f64)]| {
        let along = Pose {
            origin: V3::new(0.1, 0.48, pitch(0.1) + 0.9),
            x: V3::Y,
            y: axis.cross(V3::Y),
            z: axis,
        };
        let turned = Pose {
            x: -along.x,
            y: -along.y,
            ..along
        };
        let up = if along.y.z > 0. { along } else { turned };
        assert!(up.y.z > 0. && (up.x.cross(up.y) - up.z).length() < 1e-9);
        prism_cell(up, section, 0., 3.)
    };
    // Where a level line from the top of a rail meets its underside.
    let level = depth / slope;
    let cases: Vec<(&str, CellRow, f64, f64)> = vec![
        (
            "cut plumb",
            drawn(&[(0., 0.86), (run, 0.86), (run, 0.9), (0., 0.9)]),
            0.9,
            0.9,
        ),
        (
            "cut level at the top",
            drawn(&[(0., 0.86), (run + level, 0.86), (run, 0.9), (0., 0.9)]),
            0.9,
            0.9,
        ),
        (
            "cut square",
            bar(&[(-0.015, -0.03), (0.015, -0.03), (0.015, 0.), (-0.015, 0.)]),
            0.9,
            0.9,
        ),
        (
            "cut square, its edges eased",
            bar(&[
                (-0.015, -0.03),
                (0.015, -0.03),
                (0.015, -0.01),
                (0.005, 0.),
                (-0.005, 0.),
                (-0.015, -0.01),
            ]),
            0.9,
            0.9,
        ),
        (
            "bent down over the upper half",
            drawn(&[
                (0., 0.7),
                (run, 0.7),
                (run, 0.8),
                (run / 2., 0.9),
                (0., 0.9),
            ]),
            0.8,
            0.9,
        ),
        (
            "too low at the foot, with a level end at the top",
            drawn(&[
                (0., 0.6),
                (run + 0.09, 0.6),
                (run + 0.09, 0.9 - 0.09 * slope),
                (run, 0.9),
                (0., 0.8),
            ]),
            0.8,
            0.9,
        ),
        (
            "a short piece whose end rises over its top",
            drawn(&[(0., 0.8), (0.29, 0.8), (0.29, 0.97), (0.2, 0.95), (0., 0.9)]),
            0.9,
            0.97,
        ),
    ];
    for (what, cell, low, high) in cases {
        let b = climb(STRAIGHT, Climb::default()).tap(|b| {
            let left = named(b, "up.rail_left");
            let body = b
                .bodies
                .iter_mut()
                .find(|x| x.id == left && &*x.cells[0].role == "rail")
                .unwrap();
            let old = body.cells[0].clone();
            let new = CellRow {
                inst: old.inst,
                role: old.role,
                part: old.part,
                index: old.index,
                ..cell
            };
            *body = loose(vec![new]);
            (body.id, body.members) = (left, vec![left]);
        });
        let ix = Index::new(&b);
        let stair = Stair::read(&ix, named(&b, "up")).unwrap();
        let of_left: Vec<f64> = stair
            .measure(&ix, Measure::HandrailHeight)
            .unwrap()
            .iter()
            .filter(|m| m.what.contains("rail_left"))
            .map(|m| m.value)
            .collect();
        let least = of_left.iter().copied().fold(f64::INFINITY, f64::min);
        let most = of_left.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        assert!(
            (least - low).abs() < 1e-4 && (most - high).abs() < 1e-4,
            "{what}: {least} to {most}, not {low} to {high}"
        );
        let r = again(b, NONE);
        assert_eq!(
            verdict(&r, R1),
            if low < 0.8636 || high > 0.9652 {
                Refuted
            } else {
                Proven
            },
            "{what}: {:?}",
            failures(&r)
        );
    }
}

/// Over a spiral the pitch line rises with the angle: 900 mm over the nosing are 112.5 mm less half a tread on.
#[test]
fn r1_a_spiral_handrail_is_measured_over_the_helix() {
    for pose in [STRAIGHT, OBLIQUE] {
        let b = spiral(pose, 12, 30., true);
        let ix = Index::new(&b);
        let stair = Stair::read(&ix, named(&b, "coil")).unwrap();
        let mut list: Vec<f64> = stair
            .measure(&ix, Measure::HandrailHeight)
            .unwrap()
            .iter()
            .map(|m| m.value)
            .collect();
        list.sort_by(f64::total_cmp);
        assert_eq!(list.len(), 4);
        for (x, want) in list.iter().zip([0.7875, 0.7875, 0.9, 0.9]) {
            assert!((x - want).abs() < 1e-4, "{list:?}");
        }
        ends(
            &crate::check(&b),
            R1,
            Refuted,
            "stair.handrail.min: `coil.rail` rail 0 over flight 1 measures 787.5 mm",
        );
    }
}

#[test]
fn r1_each_limit_of_a_stair_is_held() {
    let base = Climb::default;
    for pose in [STRAIGHT, OBLIQUE] {
        for (c, words) in [
            (
                Climb {
                    width: 0.9,
                    ..base()
                },
                "stair.width.min: flight 1 measures 900.0 mm",
            ),
            (
                Climb {
                    ground: None,
                    ..base()
                },
                "flight 1 starts from nothing",
            ),
            (
                Climb {
                    handrail: 0.85,
                    ..base()
                },
                "stair.handrail.min",
            ),
            (
                Climb {
                    handrail: 0.97,
                    ..base()
                },
                "stair.handrail.max",
            ),
            (
                Climb {
                    guard: 0.9,
                    ..base()
                },
                "stair.guard.min: `up.well_guard` rail 0 measures 900.0 mm",
            ),
        ] {
            ends(&crate::check(&climb(pose, c)), R1, Refuted, words);
        }
        let r = crate::check(&u_stair(pose, 8, 0.9));
        ends(
            &r,
            R1,
            Refuted,
            "stair.landing.min: landing 0 measures 900.0 mm",
        );
        let r = crate::check(&spiral(pose, 12, 24., false));
        ends(
            &r,
            R1,
            Refuted,
            "stair.walk.min: tread 1 at the walk line measures 169.3 mm",
        );
    }
}

#[test]
fn r1_rails_shapes_and_attested_rows() {
    let base = climb(STRAIGHT, Climb::default());
    let r = again(base.clone(), |b| {
        let rails = [named(b, "up.rail_left"), named(b, "up.rail_right")];
        for c in b
            .bodies
            .iter_mut()
            .flat_map(|x| x.shell.iter_mut().chain(&mut x.cells))
        {
            if rails.contains(&c.inst) && &*c.role == "rail" {
                c.role = "bar".into();
            }
        }
    });
    ends(&r, R1, Refuted, "flight 1 has no handrail");
    let fact = |b: &mut ProofBundle, value: &str| {
        let up = named(b, "up");
        let row = b.instances.iter_mut().find(|r| r.inst == up).unwrap();
        for f in row.facts.facts.iter_mut().filter(|f| &*f.0 == "shape") {
            f.1 = value.into();
        }
    };
    for shape in ["u", "l", "spiral", "round"] {
        let r = again(base.clone(), |b| fact(b, shape));
        ends(&r, R1, Refuted, &format!("states the shape `{shape}`"));
    }
    let r = again(base.clone(), |b| {
        b.attested.retain(|a| &*a.rule != "stair.gap.max")
    });
    ends(&r, R1, Undecided, "stair.gap.max");
    let r = again(base, |b| {
        b.attested.iter_mut().for_each(|a| a.holds = false)
    });
    assert!(!r.accepted);
    let r = again(spiral(STRAIGHT, 12, 30., false), |b| {
        let coil = named(b, "coil");
        b.instances
            .iter_mut()
            .find(|r| r.inst == coil)
            .unwrap()
            .facts
            .rules = "ibc".into();
    });
    ends(&r, R1, Refuted, "");
}

// --- F1 to F3 ---------------------------------------------------------------------------------------------------------

#[test]
fn f1_a_hole_without_its_claim() {
    let b = house(
        OBLIQUE,
        House {
            middle: Middle::Unclaimed,
            ..House::default()
        },
    );
    ends(
        &crate::check(&b),
        F1,
        Refuted,
        "a hole that no void claims is over",
    );
    ends(&crate::check(&b), G5, Refuted, "its pieces have 0.000000");
    let r = tampered(house(STRAIGHT, House::default()), |b| b.roofs.clear());
    ends(&r, F1, Refuted, "has no roof row");
}

#[test]
fn f2_a_rake_is_listed_from_end_to_end() {
    let b = house(
        STRAIGHT,
        House {
            unlisted: true,
            ..House::default()
        },
    );
    ends(
        &crate::check(&b),
        F2,
        Refuted,
        "nothing is listed under it from 0.200 m on",
    );
}

/// `enclosed: false` waives the rakes and the abutments, is listed as narrowed, and does not waive the cliffs (6.10).
#[test]
fn f2_an_open_roof_is_held_to_its_cliffs_only() {
    let r = crate::check(&tray(STRAIGHT, 2.5, 0., false));
    assert!(r.accepted, "{:?}", failures(&r));
    assert!(r.verdicts.iter().all(|v| v.0 != F2));
    ends(
        &crate::check(&tray(OBLIQUE, 3., 0.5, false)),
        F1,
        Refuted,
        "a cliff",
    );
    // The row cannot say of itself that it is open when its block is enclosed.
    let r = tampered(tray(STRAIGHT, 2.5, 0., true), |b| {
        b.roofs[0].enclosed = false
    });
    ends(&r, F2, Refuted, "");
}

#[test]
fn f3_a_mass_declared_under_a_roof_must_reach_it() {
    let with = |gap| {
        crate::check(&house(
            STRAIGHT,
            House {
                mass: Some(gap),
                ..House::default()
            },
        ))
    };
    ends(
        &with(0.05),
        C2,
        Refuted,
        "`flue` is declared `under` `attic`",
    );
}

#[test]
fn f3_a_contact_nobody_showed_is_undecided() {
    let r = tampered(house(STRAIGHT, House::default()), |b| {
        for o in b.evidence.iter_mut().filter(|o| o.class == F3) {
            o.evidence = Evidence::Certificates(vec![Certificate::Contact(vec![])]);
        }
    });
    ends(&r, F3, Undecided, "no certificate shows the contact");
}

// --- E1 ---------------------------------------------------------------------------------------------------------------

/// Whatever is owed and not filed is missed, class by class.
#[test]
fn e1_a_lost_obligation_of_every_class_is_missed() {
    let mut seen = std::collections::BTreeSet::new();
    let skylight = House {
        middle: Middle::Skylight(0.9),
        ..House::default()
    };
    for base in [
        shelf(STRAIGHT, 0.),
        hinged(STRAIGHT, Hinged::default()),
        climb(STRAIGHT, Climb::default()),
        house(STRAIGHT, skylight),
    ] {
        assert!(tampered(base.clone(), NONE).accepted);
        for class in [S1, C2, H1, L1, R1, F1, F2, F3] {
            for o in base.evidence.iter().filter(|o| o.class == class) {
                // A block of several bodies files S1 once for each, under the same name.
                let r = tampered(base.clone(), |b| {
                    b.evidence
                        .retain(|x| (x.class, &x.subjects) != (o.class, &o.subjects))
                });
                ends(
                    &r,
                    E1,
                    Refuted,
                    &format!("missing obligation: {:?}", o.class),
                );
                seen.insert(format!("{class:?}"));
            }
        }
    }
    assert_eq!(seen.len(), 8, "{seen:?}");
}

/// A plane, a ball or data of another kind in place of evidence never turns a refuted building into an accepted one.
#[test]
fn no_evidence_saves_a_refuted_building() {
    let junk = [
        Evidence::Nothing,
        Evidence::Certificates(vec![]),
        Evidence::Certificates(vec![Certificate::Data]),
        Evidence::Certificates(vec![Certificate::Planes(vec![(
            CellAddr::Body(0, 0),
            CellAddr::Body(1, 0),
            Plane {
                n: V3::new(0., 0., 1.),
                d: 0.,
            },
        )])]),
    ];
    for (name, b, _, _) in all()
        .into_iter()
        .filter(|b| b.0.ends_with(".bad") && is_filed(&b.0))
    {
        for e in &junk {
            let r = tampered(b.clone(), |b| {
                b.evidence.iter_mut().for_each(|o| o.evidence = e.clone())
            });
            assert!(!r.accepted, "{name}");
        }
    }
}

// --- Every other refusal ----------------------------------------------------------------------------------------------

type Fault = (&'static str, ObligationClass, fn(&mut ProofBundle));

/// Seeds each fault in the bundle, leaves the evidence alone, and asks for the refusal in its words.
fn refuses(base: &ProofBundle, faults: &[Fault]) {
    for (words, class, change) in faults {
        ends(&tampered(base.clone(), change), *class, Refuted, words);
    }
}

/// Puts a new shape in the place of a cell and keeps its tag.
fn reshape(c: &mut CellRow, to: CellRow) {
    (c.verts, c.planes, c.faces) = (to.verts, to.planes, to.faces);
}

fn move_body(b: &mut ProofBundle, name: &str, by: V3) {
    let inst = named(b, name);
    let snap = P3i::snap(by);
    for body in b.bodies.iter_mut().filter(|x| x.id == inst) {
        body.shell
            .iter_mut()
            .chain(&mut body.cells)
            .for_each(|c| move_cell(c, by));
        for v in &mut body.skin_verts {
            (0..3).for_each(|k| v.0[k] += snap.0[k]);
        }
    }
}

fn rename_role(b: &mut ProofBundle, name: &str, from: &str, to: &str) {
    let inst = named(b, name);
    for c in b
        .bodies
        .iter_mut()
        .flat_map(|x| x.shell.iter_mut().chain(&mut x.cells))
    {
        if c.inst == inst && &*c.role == from {
            c.role = to.into();
        }
    }
}

fn tread(b: &mut ProofBundle, index: u32) -> &mut CellRow {
    b.bodies
        .iter_mut()
        .flat_map(|x| &mut x.cells)
        .find(|c| &*c.role == "tread" && c.index == index)
        .unwrap()
}

#[test]
fn h1_the_region_is_the_prism_the_face_row_states() {
    // The planes of the region that face along the wall's thickness; the wall runs along x.
    fn deep(b: &mut ProofBundle, side: f64) -> &mut Plane {
        let list = &mut b.claims[0].region[0];
        list.iter_mut().find(|p| p.n.y * side > 0.9).unwrap()
    }
    fn thickness(b: &mut ProofBundle, to: f64) {
        b.claims[0].face.as_mut().unwrap().host = HostForm::Slab { thickness: to };
    }
    refuses(
        &hosted(STRAIGHT, Hosted::default()),
        &[
            ("the void is not bounded in depth", H1, |b| {
                b.claims[0].region[0].retain(|p| p.n.y < 0.9)
            }),
            ("the void starts", H1, |b| deep(b, -1.).d -= 0.05),
            ("deep in a host", H1, |b| thickness(b, 0.3)),
            ("has no material on the plane stated as the back", H1, |b| {
                thickness(b, 0.3);
                deep(b, 1.).d += 0.1;
            }),
            ("not a prism square to the face", H1, |b| {
                let p = deep(b, 1.);
                (p.n, p.d) = (V3::new(0.6, 0.8, 0.), 1.12);
            }),
        ],
    );
}

#[test]
fn h1_framed_is_as_deep_as_its_members_and_takes_from_its_bay_only() {
    refuses(
        &framed(STRAIGHT, Bay::Right),
        &[
            ("deep and the members are", H1, |b| {
                b.claims[0].face.as_mut().unwrap().host = HostForm::Framed {
                    bays: vec![0., 1., 2., 3.],
                    depth: 0.2,
                    mullion: 0.05,
                }
            }),
            ("from outside the bay", H1, |b| {
                let other = b.bodies[1].cells[0].clone();
                b.claims[0].removed.push(other);
            }),
            ("does not run from mullion to mullion", H1, |b| {
                b.claims[0].face.as_mut().unwrap().host = HostForm::Framed {
                    bays: vec![0., 1.5, 3.],
                    depth: 0.1,
                    mullion: 0.05,
                }
            }),
        ],
    );
}

#[test]
fn l1_the_shape_and_the_kind_of_a_stair_zone() {
    refuses(
        &climb(STRAIGHT, Climb::default()),
        &[
            ("is not one cell", L1, |b| {
                let more = b.clearances[0].cells[0].clone();
                b.clearances[0].cells.push(more);
            }),
            ("is a door's, and its owner a stair", L1, |b| {
                b.clearances[1].kind = ClearanceKind::Swing {
                    hinge: V2::new(0., 0.),
                    angle: 1.6,
                }
            }),
            (
                "does not share an end edge with the zone of its flight",
                L1,
                |b| move_cell(&mut b.clearances[1].cells[0], V3::new(-0.3, 0., 0.)),
            ),
            ("m long, and the landing depth is 1.000 m", L1, |b| {
                let short = box_cell(STRAIGHT, [-NOSE - 0.95, -NOSE], [-0.44, 0.44], [0., HEAD]);
                reshape(&mut b.clearances[1].cells[0], short);
            }),
            ("does not cover the approach over the width", L1, |b| {
                // Full width where it meets the flight, and half of it a metre away.
                let plan = [
                    (-NOSE - 1., -0.2),
                    (-NOSE, -0.44),
                    (-NOSE, 0.44),
                    (-NOSE - 1., 0.44),
                ];
                reshape(
                    &mut b.clearances[1].cells[0],
                    prism_cell(STRAIGHT, &plan, 0., HEAD),
                );
            }),
            ("high, and the headroom required is 2.032 m", L1, |b| {
                let low = box_cell(STRAIGHT, [-NOSE - 1., -NOSE], [-0.44, 0.44], [0., 2.03]);
                reshape(&mut b.clearances[1].cells[0], low);
            }),
        ],
    );
    refuses(
        &u_stair(STRAIGHT, 8, 1.),
        &[
            (
                "does not meet the end edge of the zone of a flight it joins",
                L1,
                |b| {
                    // Both cells start a nosing late: the end of flight 1 is left open.
                    let run = 7. * GOING;
                    let mid = 8. * RISER;
                    let late = box_cell(
                        STRAIGHT,
                        [run + NOSE, run + 1.],
                        [-0.44, 0.6],
                        [mid, mid + HEAD],
                    );
                    reshape(&mut b.clearances[2].cells[0], late);
                },
            ),
            ("2 headroom zones, and owes one", L1, |b| {
                b.clearances[1].kind = ClearanceKind::Headroom { flight: 0 }
            }),
        ],
    );
}

#[test]
fn l1_a_landing_zone_is_there_and_covers_its_landing() {
    let r = again(u_stair(STRAIGHT, 8, 1.), |b| {
        b.clearances.remove(2);
    });
    ends(&r, L1, Refuted, "landing 0 has no zone");
    let r = again(u_stair(STRAIGHT, 8, 1.), |b| {
        b.clearances[2].cells.truncate(1)
    });
    ends(
        &r,
        L1,
        Refuted,
        "does not cover landing 0 between its side margins",
    );
}

/// A flight of one tread has no two nosing lines: its zone passes through the one, and rises to the surface it leads to.
#[test]
fn l1_a_flight_of_one_tread() {
    let base = l_stair(OBLIQUE, 2, 1.);
    let r = crate::check(&base);
    assert_eq!(
        (verdict(&r, L1), verdict(&r, R1)),
        (Proven, Proven),
        "{:?}",
        failures(&r)
    );
    ends(
        &tampered(base, |b| {
            let level = [
                (-NOSE, RISER),
                (GOING, RISER),
                (GOING, RISER + HEAD),
                (-NOSE, RISER + HEAD),
            ];
            let flat = prism_cell(OBLIQUE.elevation(), &level, -0.44, 0.44);
            reshape(&mut b.clearances[0].cells[0], flat);
        }),
        L1,
        Refuted,
        "does not rise to the surface its one tread leads to",
    );
}

#[test]
fn l1_the_zones_of_doors_and_of_other_blocks() {
    refuses(
        &hinged(STRAIGHT, Hinged::default()),
        &[
            (
                "stands in no face, so its swing cannot be placed",
                L1,
                |b| b.claims[0].face = None,
            ),
            ("stands in no face, so it has no clear width", R1, |b| {
                b.claims[0].face = None
            }),
            ("swings no leaf", L1, |b| {
                rename_role(b, "front", "leaf", "panel")
            }),
            ("a hinged door has no `leaf` cell", R1, |b| {
                rename_role(b, "front", "leaf", "panel")
            }),
            ("no `frame` cell on one of its jambs", R1, |b| {
                rename_role(b, "front", "frame", "casing")
            }),
            ("reaches behind the face the door swings from", L1, |b| {
                let back = prism_cell(
                    STRAIGHT,
                    &[(1.05, 0.2), (1.4, -0.9), (2.1, -0.5)],
                    0.005,
                    2.045,
                );
                reshape(&mut b.clearances[0].cells[0], back);
            }),
            ("m from the hinge, and the leaf sweeps 0.901 m", L1, |b| {
                let near = prism_cell(
                    STRAIGHT,
                    &[(1.05, 0.2), (1.55, 0.2), (1.48, 0.45)],
                    0.005,
                    2.045,
                );
                reshape(&mut b.clearances[0].cells[0], near);
            }),
        ],
    );
}

#[test]
fn r1_the_walking_surfaces_must_be_there_and_level() {
    refuses(
        &climb(STRAIGHT, Climb::default()),
        &[
            (
                "stair.riser.even: between riser 5 and riser 6 measures 12.0 mm",
                R1,
                |b| move_cell(tread(b, 5), V3::new(0., 0., 0.006)),
            ),
            ("the top of tread 5 is not level", R1, |b| {
                let (s, z) = (4. * GOING, 5. * RISER);
                let sloped = [
                    (s - NOSE, z - 0.05),
                    (s + GOING, z - 0.05),
                    (s + GOING, z),
                    (s - NOSE, z - 0.005),
                ];
                let shape = prism_cell(STRAIGHT.elevation(), &sloped, -0.46, 0.46);
                reshape(tread(b, 5), shape);
            }),
            ("stair.going.min: tread 4 measures 250.0 mm", R1, |b| {
                move_cell(tread(b, 5), V3::new(-0.02, 0., 0.))
            }),
        ],
    );
    let r = again(climb(STRAIGHT, Climb::default()), |b| {
        b.stairs.clear();
        b.clearances.clear();
    });
    ends(&r, R1, Refuted, "has not one stair row");
    let r = tampered(l_stair(STRAIGHT, 7, 1.), |b| {
        move_body(b, "deck", V3::new(0., 0., -0.5))
    });
    ends(&r, R1, Refuted, "arrives at nothing");
    let r = tampered(spiral(STRAIGHT, 12, 30., false), |b| {
        move_body(b, "deck", V3::new(0., 0., -0.01))
    });
    ends(&r, R1, Refuted, "mm off the floor it arrives at");
    let r = tampered(spiral(STRAIGHT, 12, 30., false), |b| {
        let coil = named(b, "coil");
        b.instances
            .iter_mut()
            .find(|r| r.inst == coil)
            .unwrap()
            .facts
            .rules = "ibc".into();
    });
    ends(
        &r,
        R1,
        Refuted,
        "a spiral stair is not permitted under `ibc`",
    );
}

#[test]
fn r1_an_attested_row_is_compared() {
    let base = climb(STRAIGHT, Climb::default());
    let r = tampered(base.clone(), |b| {
        b.attested
            .iter_mut()
            .filter(|a| &*a.rule == "stair.gap.max")
            .for_each(|a| a.holds = false)
    });
    ends(&r, R1, Refuted, "does not hold");
    // A number that breaks the limit is refuted, whatever the row says of itself.
    let r = tampered(base, |b| {
        b.attested
            .iter_mut()
            .filter(|a| &*a.rule == "stair.gap.max")
            .for_each(|a| a.measured = Some(0.5))
    });
    assert_eq!(verdict(&r, R1), Refuted, "{:?}", failures(&r));
}

#[test]
fn f1_to_f3_hold_the_roof_row_to_the_roof() {
    let light = House {
        middle: Middle::Skylight(0.9),
        ..House::default()
    };
    let r = tampered(house(STRAIGHT, light), |b| {
        let light = named(b, "light");
        b.claims[0].face = None;
        b.relations.retain(|r| r.subject != light);
    });
    ends(&r, F1, Refuted, "owes neither hosting nor contact for it");
    refuses(
        &house(STRAIGHT, House::default()),
        &[
            // The wall opposite does not stand under this eave.
            ("has no top under", F3, |b| {
                let north = named(b, "north");
                b.roofs[0].edges[0].over[0].2 = north;
            }),
            // A footprint larger than the roof.
            ("no part of the roof was built over", F1, |b| {
                let ring = &mut b.roofs[0].footprints[0];
                ring[1].x += 1.;
                ring[2].x += 1.;
            }),
        ],
    );
    refuses(
        &tray(STRAIGHT, 3., 0., true),
        &[("does not end on the plane of", F2, |b| {
            let e = &mut b.roofs[0].edges[3];
            e.a.x -= 0.1;
            e.b.x -= 0.1;
            let ring = &mut b.roofs[0].footprints[0];
            ring[0].x -= 0.1;
            ring[3].x -= 0.1;
        })],
    );
}

#[test]
fn c2_levels_have_nothing_to_touch_and_a_clearance_needs_a_hole() {
    let mut k = Kit::new();
    let level = k.block("l1", "annotation");
    let a = k.solid(
        "a",
        "object",
        box_cell(STRAIGHT, [0., 1.], [0., 1.], [0., 1.]),
    );
    k.relate(RelationKind::On, a, level, 0.);
    let r = crate::check(&k.finish().tap(certify));
    assert!(r.accepted, "{:?}", failures(&r));
    let r = tampered(shelf(STRAIGHT, 0.037), |b| b.relations[0].clear = 0.03);
    ends(&r, C2, Refuted, "neither lost anything to the other");
}

/// "for members of one body (`fuse`, `joins`), a shared face polygon of that area" (12.3).
#[test]
fn c2_members_of_one_body_share_a_face() {
    let with = |gap: f64| {
        let mut k = Kit::new();
        let a = k.block("a", "object");
        let c = k.block("c", "object");
        let mut one = box_cell(OBLIQUE, [0., 1.], [0., 1.], [0., 1.]);
        let mut two = box_cell(OBLIQUE, [1. + gap, 2.], [0., 1.], [0., 1.]);
        (one.inst, two.inst) = (a, c);
        let mut body = loose(vec![one, two]);
        (body.id, body.members) = (a, vec![a, c]);
        k.b.bodies.push(body);
        k.relate(RelationKind::Fuse, c, a, 0.);
        crate::check(&k.finish().tap(certify))
    };
    let r = with(0.);
    assert_eq!(verdict(&r, C2), Proven, "{:?}", failures(&r));
    ends(
        &with(0.01),
        C2,
        Refuted,
        "`c` is declared `fuse` `a` but is",
    );
}

/// 6.10 on a shed roof (6.11): the high edge is a rake like a gable, and a glazing run may stand under it.
#[test]
fn f2_the_high_edge_of_a_shed_is_closed() {
    for pose in [STRAIGHT, OBLIQUE] {
        for glazed in [false, true] {
            let r = crate::check(&shed(pose, 0., glazed));
            assert!(r.accepted, "{:?}", failures(&r));
            for class in [F1, F2, F3] {
                assert_eq!(verdict(&r, class), Proven);
            }
            let r = crate::check(&shed(pose, 0.02, glazed));
            ends(&r, F2, Refuted, "is open between `north` and the roof");
            ends(&r, F3, Refuted, "less than half");
            assert_eq!(verdict(&r, F1), Proven);
        }
    }
}

/// "A window sill, the head of an opening and a rail below the head of a glazing run are not top": what is measured is
/// the head rail alone, 100 mm deep over 4 m on a slope of 1:2.
#[test]
fn f3_a_glazing_run_bears_on_its_head() {
    let b = shed(STRAIGHT, 0., true);
    let ix = Index::new(&b);
    let (run, roof) = (named(&b, "north"), named(&b, "lid"));
    let Ok(why) = crate::roofs::bears(&ix, &Table::new(&ix), run, roof) else {
        panic!("the run does not bear");
    };
    assert_eq!(why, "bears on at least 100% of its top");
}

/// An abutment is closed by the faces that cover the end of the roof (6.10), not by the sub-range the row states for them:
/// a core that covers a part of the edge leaves the rest open, and a range that says too little of one that covers it all
/// opens nothing.
#[test]
fn f2_an_abutment_is_covered_by_faces() {
    let r = tampered(tray(STRAIGHT, 3., 0., true), |b| {
        move_body(b, "core", V3::new(0., 1.5, 0.))
    });
    ends(&r, F2, Refuted, "is not covered by what it abuts");
    let r = tampered(tray(STRAIGHT, 3., 0., true), |b| {
        b.roofs[0].edges[3].abuts[0].1 = 1.5
    });
    assert_eq!(verdict(&r, F2), Proven);
    let r = tampered(tray(STRAIGHT, 3., 0., true), |b| {
        b.roofs[0].edges[3].abuts.clear()
    });
    ends(&r, F2, Refuted, "is not covered by what it abuts");
}

// --- Tampered evidence of L1, and what is printed ---------------------------------------------------------------------

/// The rows of separating planes that L1 of a block states.
fn planes_of<'a>(b: &'a mut ProofBundle, name: &str) -> &'a mut Vec<(CellAddr, CellAddr, Plane)> {
    let inst = named(b, name);
    let o = b
        .evidence
        .iter_mut()
        .find(|o| o.class == L1 && o.subjects == [inst])
        .unwrap();
    let Evidence::Certificates(list) = &mut o.evidence else {
        panic!("L1 of {name} is refuted");
    };
    let Certificate::Planes(rows) = &mut list[0] else {
        panic!("L1 of {name} states no planes");
    };
    rows
}

/// Every plane of a zone's evidence is needed, and none is believed: each is spoilt in turn, in each of the ways of 12.7.
#[test]
fn l1_spoilt_planes_prove_nothing() {
    type Spoil = (&'static str, fn(&mut (CellAddr, CellAddr, Plane)));
    let ways: [Spoil; 7] = [
        ("moved 10 mm to one side", |r| r.2.d += 0.01),
        ("moved 10 mm to the other", |r| r.2.d -= 0.01),
        ("turned round", |r| {
            r.2 = Plane {
                n: -r.2.n,
                d: -r.2.d,
            }
        }),
        ("half as long", |r| r.2.n = r.2.n * 0.5),
        ("twice as long", |r| r.2.n = r.2.n * 2.),
        ("not a number", |r| r.2.n.x = f64::NAN),
        ("the cells swapped", |r| std::mem::swap(&mut r.0, &mut r.1)),
    ];
    let base = hinged(OBLIQUE, Hinged::default());
    let n = planes_of(&mut base.clone(), "front").len();
    assert!(n > 3);
    for k in 0..n {
        for (what, spoil) in &ways {
            let r = tampered(base.clone(), |b| spoil(&mut planes_of(b, "front")[k]));
            // A plane that has room on both sides may be moved and still separate: then the proof holds as it stands.
            let held = r.accepted;
            assert!(!held || what.starts_with("moved"), "row {k} {what}");
        }
        let r = tampered(base.clone(), |b| {
            planes_of(b, "front").remove(k);
        });
        assert!(!r.accepted, "row {k} left out");
    }
    // A leaf that touches its own swing has no room on either side of the plane between them.
    let r = tampered(base, |b| {
        planes_of(b, "front").iter_mut().for_each(|r| r.2.d += 0.01)
    });
    ends(&r, L1, Undecided, "certificate rejected");
}

/// A witness ball is evidence like any other: one that is not in both cells refutes nothing, and proves nothing either.
#[test]
fn l1_a_false_witness_decides_nothing() {
    let free = Climb {
        beam: Some(2.7 + HEAD),
        ..Climb::default()
    };
    let base = climb(STRAIGHT, free);
    let up = named(&base, "up");
    let beam = base
        .bodies
        .iter()
        .position(|x| x.id == named(&base, "beam"))
        .unwrap() as u32;
    for (radius, z) in [(0.1, 4.7), (0.001, 4.7325), (f64::NAN, 4.7), (-1., 4.7)] {
        let r = tampered(base.clone(), |b| {
            let o = b
                .evidence
                .iter_mut()
                .find(|o| o.class == L1 && o.subjects == [up])
                .unwrap();
            o.evidence = Evidence::Counterexample(Counterexample::Ball {
                centre: V3::new(4.3, 0., z),
                radius,
                a: CellAddr::Body(beam, 0),
                b: CellAddr::Zone(2, 0),
            });
        });
        assert!(!r.accepted);
        assert_eq!(verdict(&r, L1), Undecided, "{:?}", failures(&r));
    }
}

/// The words of 12.6 for a stair without headroom: the zone, what meets it, the height left and the height asked for, the
/// witness and a hint; then the verdict with its count.
#[test]
fn the_printed_report_of_a_stair_without_headroom() {
    let low = Climb {
        beam: Some(4.3),
        ..Climb::default()
    };
    let heading = crate::Heading {
        model: "models/stair.oil",
        place: &|_| None,
        only: &[],
    };
    let b = climb(STRAIGHT, low);
    let r = crate::check(&b);
    let text = crate::text(&b, &r, &heading);
    for words in [
        "refuted  L1",
        "the zone `arrival` meets `beam`",
        "available 1.600 m, required 2.032 m",
        "witness (",
        "hint: move `beam` by",
        "REJECTED",
    ] {
        assert!(text.contains(words), "no {words:?} in\n{text}");
    }
    assert!(!text.contains("ACCEPTED"));
    // What is listed can be narrowed; the verdict cannot.
    let only = crate::Heading {
        only: &[R1],
        ..heading
    };
    let narrow = crate::text(&b, &r, &only);
    assert!(
        narrow.contains("REJECTED") && !narrow.contains("`beam`"),
        "{narrow}"
    );
    let b = climb(STRAIGHT, Climb::default());
    let r = crate::check(&b);
    let text = crate::text(&b, &r, &only);
    assert!(
        text.contains("ACCEPTED") && !text.contains("REJECTED"),
        "{text}"
    );
    assert!(text.contains("models/stair.oil"), "{text}");
    // The same verdicts go out as JSON, by instance path.
    let v = crate::json(&b, &r, &only).to_string();
    assert!(v.contains("\"up\""), "{v}");
}
