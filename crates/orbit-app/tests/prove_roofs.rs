//! Roofs from the prover to the checker: the roof row and F1 to F3 (6.10, 12.3), on roofs laid out by the real solver.

mod prove_kit;

use orbit_base::bundle::ObligationClass::{C1, F1, F2, F3, G5};
use orbit_base::bundle::*;
use orbit_base::num::{Frame, V3};
use orbit_core::kernel::{Cell, ConvexRegion, Solid};
use orbit_core::kinds::roof::assembly::{tiles, top_region, under_region};
use orbit_core::kinds::roof::dormer::{dormer_layout, DormerLayout, DormerSpec};
use orbit_core::kinds::roof::layout::RoofMember;
use orbit_core::kinds::roof::shapes::{Pitch, RoofShape, RoofSpec};
use orbit_core::prove::roofs;
use prove_kit::build::*;
use prove_kit::*;

const PLAN: [(f64, f64); 4] = [(0., 0.), (8., 0.), (8., 5.), (0., 5.)];
const PLATE: f64 = 2.7;
/// The default pitch of a gable, 9:12.
const PITCH: f64 = 0.75;

fn whole(_: usize, cells: Vec<Cell>) -> Vec<Cell> {
    cells
}

fn gable() -> RoofSpec {
    RoofSpec {
        ridge_dir: Some(v2(1.0, 0.0)),
        ..RoofSpec::new(RoofShape::Gable)
    }
}

/// Keeps what of the walls' cells is below a height.
fn below(f: Frame, z: f64) -> impl Fn(Vec<Cell>) -> Vec<Cell> {
    let half = ConvexRegion {
        planes: vec![plane_in(&f, V3::new(0.0, 0.0, z), V3::Z)],
    };
    move |cells| Solid { cells }.clip(&half).cells
}

/// Runs 0 and 2 of the rectangle are under the eaves, and 1 and 3 are the gable ends.
#[test]
fn a_gable_roof_on_four_walls_is_accepted() {
    for (name, f) in upright() {
        let mut k = Kit::new(f);
        let h = house(&mut k, &PLAN, PLATE, gable(), whole);
        assert!((h.layout.plate - PLATE).abs() < 1e-9);
        let b = k.prove();
        accepted(name, &b);
        for (class, subjects) in [
            (F1, vec![h.roof]),
            (F2, vec![h.roof]),
            (F3, vec![h.walls, h.roof]),
        ] {
            let row = |o: &&Obligation| o.class == class && o.subjects == subjects;
            assert_eq!(b.evidence.iter().filter(row).count(), 1, "{class:?}");
        }
    }
}

/// The row, worked out by hand: a span of 5 m, so the ridge of the underside is 2.5 m × 9/12 over the plate.
#[test]
fn the_row_of_a_gable_roof_is_what_the_spec_says() {
    let f = turned(30.0);
    let mut k = Kit::new(f);
    let h = house(&mut k, &PLAN, PLATE, gable(), whole);
    let b = k.prove();
    let [row] = b.roofs.as_slice() else {
        panic!("one row")
    };
    assert_eq!(
        (row.members.as_slice(), row.enclosed),
        (&[h.roof][..], true)
    );
    assert_eq!(b.bodies[row.body as usize].id, h.roof);
    assert_eq!((row.footprints.len(), row.extended.len()), (1, 1));
    assert_eq!(row.attic, None);
    let kinds: Vec<EdgeKind> = row.edges.iter().map(|e| e.kind).collect();
    use EdgeKind::{Eave, Gable};
    assert_eq!(kinds, [Eave, Gable, Eave, Gable]);
    let corner = |i: usize| f.point(V3::new(PLAN[i % 4].0, PLAN[i % 4].1, 0.0)).xy();
    let cos = 1.0 / (1.0 + PITCH * PITCH).sqrt();
    for (i, e) in row.edges.iter().enumerate() {
        assert!((e.a - corner(i)).length() < 1e-9 && (e.b - corner(i + 1)).length() < 1e-9);
        assert_eq!((e.member, e.plate), (0, PLATE));
        // The walls stand under the whole of every edge, and carry it.
        let length = (e.b - e.a).length();
        let [(from, to, under)] = e.over.as_slice() else {
            panic!("{:?}", e.over)
        };
        assert!(from.abs() < 1e-9 && (to - length).abs() < 1e-9 && *under == h.walls);
        assert_eq!(e.abuts, []);
        assert_eq!(e.planes.is_some(), e.kind == Eave);
        let Some((under, top)) = &e.planes else {
            continue;
        };
        // The underside passes through the plate line and climbs 9 in 12 inward; the top is 250 mm off it.
        let middle = f.point(V3::new(4.0, 2.5, 0.0)).xy();
        let ridge = middle.with_z(PLATE + 2.5 * PITCH);
        for p in [e.a.with_z(PLATE), e.b.with_z(PLATE), ridge] {
            assert!(under.distance(p).abs() < 1e-9);
            assert!((top.distance(p) + 0.25).abs() < 1e-9);
        }
        assert!((under.n.z - cos).abs() < 1e-9 && (top.n - under.n).length() < 1e-9);
    }
    // The extended footprint is 300 mm larger all round.
    let area = |ring: &[orbit_base::num::V2]| -> f64 {
        let next = ring.iter().cycle().skip(1);
        ring.iter().zip(next).map(|(a, b)| a.cross(*b)).sum::<f64>() / 2.0
    };
    let total: f64 = row.extended[0].iter().map(|r| area(r)).sum();
    assert!((total - 8.6 * 5.6).abs() < 1e-6, "{total}");
    assert!((area(&row.footprints[0]) - 40.0).abs() < 1e-6);
}

/// The fault of 12.7: a gable wall that ends at the plate, or a hand's breadth under the roof, leaves the rake open and
/// bears nothing.
#[test]
fn a_gable_wall_stopping_short_of_the_roof_is_refuted() {
    for (name, f) in upright() {
        for (what, cut) in [("at the plate", PLATE), ("under the ridge", PLATE + 1.5)] {
            let short = below(f, cut);
            let mut k = Kit::new(f);
            let h = house(&mut k, &PLAN, PLATE, gable(), |i, cells| {
                if i == 1 {
                    short(cells)
                } else {
                    cells
                }
            });
            let b = k.prove();
            let what = format!("{what}, {name}");
            refused(
                &what,
                &b,
                F2,
                Verdict::Refuted,
                &["gable edge", "is open", "`shell`"],
            );
            // The wall under the ridge keeps most of its bearing, and the one at the plate has none.
            let bears = !failing(&b).contains(&F3);
            assert_eq!(bears, cut > PLATE, "{what}");
            assert!(!failing(&b).contains(&F1));
            assert_eq!(k.place_of(h.walls), 0);
        }
    }
}

/// A few millimetres are enough: 2 mm of daylight all along one gable.
#[test]
fn a_slit_under_a_rake_is_refuted() {
    for (name, f) in upright() {
        let mut k = Kit::new(f);
        house(&mut k, &PLAN, PLATE, gable(), |i, cells| {
            if i != 3 {
                return cells;
            }
            // The same wall under planes 2 mm lower.
            let cos = 1.0 / (1.0 + PITCH * PITCH).sqrt();
            let slopes = [(0.0, -1.0), (5.0, 1.0)].map(|(y, side)| {
                let n = V3::new(0.0, side * PITCH * cos, cos);
                plane_in(&f, V3::new(0.0, y, PLATE - 0.002), n)
            });
            let under = ConvexRegion {
                planes: slopes.to_vec(),
            };
            Solid { cells }.clip(&under).cells
        });
        let b = k.prove();
        assert_eq!(failing(&b), [F2, F3], "{name}");
        refused(name, &b, F2, Verdict::Refuted, &["is open"]);
        refused(name, &b, F3, Verdict::Refuted, &["less than half"]);
    }
}

/// A hole in the roof that no void claims.
#[test]
fn a_hole_nobody_claims_is_refuted() {
    let f = turned(30.0);
    let mut k = Kit::new(f);
    let h = house(&mut k, &PLAN, PLATE, gable(), whole);
    // Something takes a square out of the roof, and the model forgets who.
    let box_ = k.block("ghost", "box");
    let hole = region(&f, [2., 3.], [1., 2.], [0., 9.]);
    k.claim(box_, h.roof, VoidRole::Passage, vec![hole]);
    let mut m = k.model();
    m.claims.clear();
    let b = m.prove(&[]);
    refused(
        "a hole",
        &b,
        F1,
        Verdict::Refuted,
        &["a hole that no void claims"],
    );
    refused("a hole", &b, G5, Verdict::Refuted, &["its pieces have"]);
}

/// The other shapes the solver knows, and outlines that are not one rectangle.
#[test]
fn other_roofs_are_accepted() {
    let ell = [
        (0., 0.),
        (12., 0.),
        (12., 5.),
        (4., 5.),
        (4., 10.),
        (0., 10.),
    ];
    let square = |shape| (PLAN.to_vec(), RoofSpec::new(shape));
    let shed = RoofSpec {
        low: Some("side0".into()),
        ..RoofSpec::new(RoofShape::Shed)
    };
    let mut cases = vec![
        ("hip", square(RoofShape::Hip)),
        ("flat", square(RoofShape::Flat)),
        ("gambrel", square(RoofShape::Gambrel)),
        ("mansard", square(RoofShape::Mansard)),
        (
            "hip over an L",
            (ell.to_vec(), RoofSpec::new(RoofShape::Hip)),
        ),
        (
            "gable over an L",
            (ell.to_vec(), RoofSpec::new(RoofShape::Gable)),
        ),
    ];
    cases.push(("shed", (PLAN.to_vec(), shed)));
    for (what, (outline, spec)) in cases {
        for (name, f) in upright() {
            let mut k = Kit::new(f);
            let h = house(&mut k, &outline, PLATE, spec.clone(), whole);
            let b = k.prove();
            accepted(&format!("{what}, {name}"), &b);
            // One entry for each part of the layout, all of them of the one roof.
            let row = &b.roofs[0];
            assert_eq!(row.members, vec![h.roof; h.layout.parts.len()], "{what}");
            assert_eq!(row.footprints.len(), row.members.len());
        }
    }
}

/// `enclosed: false` waives the rakes, and is listed; a fact that says the roof is enclosed is not waived by the row.
#[test]
fn an_open_roof_owes_no_rakes_and_is_listed() {
    let f = turned(30.0);
    let build = |enclosed: &str| {
        let short = below(f, PLATE);
        let mut k = Kit::new(f);
        let h = house(&mut k, &PLAN, PLATE, gable(), |i, cells| {
            if i % 2 == 1 {
                short(cells)
            } else {
                cells
            }
        });
        k.inst(h.roof).facts.facts = vec![("enclosed".into(), enclosed.into())];
        // The gable walls stop at the plate, so they are not said to stand under the rakes.
        let gables = [1, 3];
        let row = &mut k.roofs[0];
        row.enclosed = false;
        for i in gables {
            row.edges[i].over.clear();
        }
        (k.prove(), h.roof)
    };
    let (b, roof) = build("false");
    accepted("a canopy", &b);
    let listed = orbit_check::check(&b).narrowed;
    let lines = listed.iter().filter(|n| &*n.what == "enclosed: false");
    assert_eq!(lines.map(|n| n.subject).collect::<Vec<_>>(), [roof]);
    let (b, _) = build("true");
    refused("a waiver", &b, F2, Verdict::Refuted, &["is open"]);
}

/// "A mass whose cells reach the underside or pass it there" closes a rake and owes no bearing: it goes to `abuts`.
#[test]
fn a_mass_beneath_an_edge_owes_no_bearing() {
    let mut k = Kit::new(turned(30.0));
    let h = house(&mut k, &PLAN, PLATE, gable(), whole);
    let row = roofs::row(&h.layout, 1, true, |_| false);
    for e in &row.edges {
        assert_eq!((e.over.len(), e.abuts.len()), (0, 1));
    }
    k.roofs = vec![row];
    let b = k.prove();
    accepted("a mass", &b);
    assert!(b.evidence.iter().all(|o| o.class != F3));
}

/// What a wall shows for F3 are contacts of all its slopes: half of the gable's top is on each side of the ridge.
#[test]
fn a_gable_wall_shows_both_of_its_slopes() {
    let mut k = Kit::new(turned(30.0));
    house(&mut k, &PLAN, PLATE, gable(), whole);
    let b = k.prove();
    let row = b.evidence.iter().find(|o| o.class == F3).expect("a row");
    let Evidence::Certificates(list) = &row.evidence else {
        panic!("{row:?}")
    };
    let [Certificate::Contact(rows)] = list.as_slice() else {
        panic!("{list:?}")
    };
    // Dropping the contacts on one slope leaves the eave wall there with nothing, and that is noticed.
    let up = |r: &u32| b.contacts[*r as usize].plane.n;
    let one: Vec<u32> = rows.iter().copied().filter(|r| up(r).y > 0.0).collect();
    assert!(!one.is_empty() && one.len() < rows.len());
    let mut b = b.clone();
    let row = b
        .evidence
        .iter_mut()
        .find(|o| o.class == F3)
        .expect("a row");
    row.evidence = Evidence::Certificates(vec![Certificate::Contact(one)]);
    refused(
        "half",
        &b,
        F3,
        Verdict::Undecided,
        &["no certificate shows the contact"],
    );
}

/// Random houses: any size, pitch, thickness and heading.
#[test]
fn random_houses_are_accepted() {
    let shapes = [
        RoofShape::Gable,
        RoofShape::Hip,
        RoofShape::Shed,
        RoofShape::Flat,
    ];
    let mut dice = Dice(11);
    for i in 0..24 {
        let f = turned(dice.within(0.0, 360.0));
        let (w, d) = (dice.within(3.0, 12.0), dice.within(3.0, 12.0));
        let shape = shapes[i % 4];
        let spec = RoofSpec {
            thickness: dice.within(0.1, 0.4),
            overhang: Some(dice.within(0.0, 0.8)),
            low: (shape == RoofShape::Shed).then(|| "side0".into()),
            ..RoofSpec::new(shape)
        };
        let plan = [(0., 0.), (w, 0.), (w, d), (0., d)];
        let mut k = Kit::new(f);
        house(&mut k, &plan, dice.within(2.2, 4.0), spec, whole);
        accepted(&format!("house {i}: {shape:?} {w} by {d}"), &k.prove());
    }
}

/// A lean-to against a tower: the upper edge is an abutment, closed by the tower's face.
fn lean_to(f: Frame, gap: f64) -> (Kit, orbit_base::ids::InstId) {
    let mut k = Kit::new(f);
    let tower = cuboid(&f, [-1., 9.], [5. + gap, 8.], [0., 8.]);
    let tower = k.solid("tower", "box", tower);
    let shed = RoofSpec {
        low: Some("side0".into()),
        pitch: Some(Pitch::Slope(0.25)),
        ..RoofSpec::new(RoofShape::Shed)
    };
    let edit = |m: &mut RoofMember| {
        m.outline[2].set.kind = Some(EdgeKind::Abut);
        m.beneath[2].member = tower;
        m.beneath[2].top = 8.0;
    };
    house_with(&mut k, &PLAN, PLATE, shed, edit, whole);
    (k, tower)
}

#[test]
fn a_roof_that_ends_against_a_wall_is_closed_by_it() {
    for (name, f) in upright() {
        let (k, tower) = lean_to(f, 0.0);
        let b = k.prove();
        accepted(name, &b);
        let e = &b.roofs[0].edges[2];
        assert_eq!((e.kind, e.over.len()), (EdgeKind::Abut, 0));
        assert_eq!(e.abuts.iter().map(|a| a.2).collect::<Vec<_>>(), [tower]);
        // The tower carries nothing, so no bearing is asked of it.
        let f3 = b.evidence.iter().filter(|o| o.class == F3);
        assert!(f3.clone().count() == 1 && f3.flat_map(|o| &o.subjects).all(|s| *s != tower));
        // 5 mm of daylight between them.
        let b = lean_to(f, 0.005).0.prove();
        assert_eq!(failing(&b), [F2], "{name}: {:?}", faults(&b));
    }
}

/// A house in a mirrored group is as sound as its original, and its faults are the same (section 14).
#[test]
fn mirroring_a_house_changes_no_verdict() {
    for (name, f) in upright() {
        let f = mirrored(f);
        for shape in [RoofShape::Gable, RoofShape::Hip, RoofShape::Gambrel] {
            let mut k = Kit::new(f);
            house(&mut k, &PLAN, PLATE, RoofSpec::new(shape), whole);
            accepted(&format!("{shape:?}, {name}"), &k.prove());
        }
        let short = below(f, PLATE);
        let mut k = Kit::new(f);
        house(&mut k, &PLAN, PLATE, gable(), |i, cells| {
            if i == 1 {
                short(cells)
            } else {
                cells
            }
        });
        refused(
            name,
            &k.prove(),
            F2,
            Verdict::Refuted,
            &["gable edge", "is open"],
        );
    }
}

// ---- a dormer: `Room` and `Yield` (6.7) ----

/// A wall of a dormer, `thick` in from its outer face, which has the outside on its right.
fn strip(from: orbit_base::num::V2, to: orbit_base::num::V2, thick: f64) -> Vec<(f64, f64)> {
    let inward = (to - from).normalized().expect("a wall").perp() * thick;
    let ring = [from, to, to + inward, from + inward];
    ring.iter().map(|p| (p.x, p.y)).collect()
}

/// The region of a claim of role `Room`: over the attic polygon, below the dormer's underside.
fn attic(d: &DormerLayout) -> ConvexRegion {
    let part = &d.roof.parts[0];
    let polygon = d.roof.attic.as_ref().expect("an attic");
    under_region(part, polygon)
}

/// The house with a dormer in its first slope, at the middle of the eave.
fn dormered(f: Frame, change: impl Fn(&mut DormerSpec)) -> (Kit, DormerLayout) {
    let mut k = Kit::new(f);
    let plan = [(0., 0.), (8., 0.), (8., 7.), (0., 7.)];
    let h = house(&mut k, &plan, PLATE, gable(), whole);
    let slope = h
        .layout
        .faces
        .iter()
        .find(|r| r.edge == Some(0))
        .expect("a slope");
    let id = k.block("d1", "dormer_roof");
    let mut spec = DormerSpec::new(id, "d1", 4.0);
    change(&mut spec);
    let mut d = dormer_layout(&h.layout, slope, &spec).expect("a dormer");

    // The three walls, tall prisms from the root, capped by the dormer's own cover; the sides start behind the front.
    let thick = spec.wall_thickness;
    let back = |a: orbit_base::num::V2, b: orbit_base::num::V2| {
        a + (b - a).normalized().expect("a wall") * thick
    };
    let sides = [
        ("d1.front", d.front.0, d.front.1),
        ("d1.right", back(d.right.0, d.right.1), d.right.1),
        ("d1.left", d.left.0, back(d.left.1, d.left.0)),
    ];
    let mut walls = Vec::new();
    for (name, from, to) in sides {
        let ring = path(&strip(from, to, thick), &[]);
        let tall = prism(&Frame::WORLD, &ring, [d.root, d.roof.ridge + 1.0]);
        let wall = k.solid(name, "wall", capped(tall, &d.roof.parts));
        k.inst(wall).parent = Some(id);
        walls.push(wall);
    }
    let shell = roof_cells(&d.roof.parts).remove(0);
    k.body(vec![Piece {
        role: "shell",
        ..piece(id, shell)
    }]);
    k.state(id, &[("enclosed", "true")]);

    // The rules in their order: the attic from the host, and the host's top volume from the dormer and its walls.
    k.claim(id, h.roof, VoidRole::Room, vec![attic(&d)]);
    let part = &h.layout.parts[0];
    let tops: Vec<ConvexRegion> = tiles(part).iter().map(|t| top_region(part, t)).collect();
    for own in [id].iter().chain(&walls) {
        k.claim(h.roof, *own, VoidRole::Yield, tops.clone());
    }

    // What the dormer kind says stands under its edges.
    let along = |a: orbit_base::num::V2, b: orbit_base::num::V2| (b - a).length();
    for e in &mut d.roof.parts[0].edges {
        let length = along(e.a, e.b);
        match e.label.as_deref() {
            Some("front") => e.over = vec![(0.0, length, walls[0])],
            Some("right") => e.over = vec![(0.0, along(d.right.0, d.right.1), walls[1])],
            Some("left") => e.over = vec![(length - along(d.left.0, d.left.1), length, walls[2])],
            _ => {}
        }
    }
    let row = roofs::row(&d.roof, k.place_of(id), true, |m| walls.contains(&m));
    k.roofs.push(row);
    (k, d)
}

#[test]
fn a_dormer_is_accepted() {
    for (name, f) in upright() {
        let (k, d) = dormered(f, |_| ());
        let b = k.prove();
        accepted(name, &b);
        assert_eq!(b.roofs[1].attic, d.roof.attic);
        assert_eq!(b.roofs[0].attic, None);
        let kinds: Vec<EdgeKind> = b.roofs[1].edges.iter().map(|e| e.kind).collect();
        use EdgeKind::{Eave, Gable, Open};
        assert_eq!(kinds, [Gable, Eave, Open, Eave]);
    }
}

/// The bounds of 12.7: an attic 200 mm past its polygon, and a `Yield` 100 mm above the host's top.
#[test]
fn the_voids_of_a_dormer_keep_to_their_bounds() {
    for (name, f) in upright() {
        let (good, _) = dormered(f, |_| ());
        let mut k = good.clone();
        let sides = &mut k.claims[0].claim.region[0].planes;
        sides
            .iter_mut()
            .filter(|p| p.n.dot(f.x) > 0.99)
            .for_each(|p| p.d += 0.2);
        let words = ["what a void of role Room may take"];
        refused(name, &k.prove(), G5, Verdict::Refuted, &words);

        let mut k = good.clone();
        for r in &mut k.claims[1].claim.region {
            r.planes
                .iter_mut()
                .filter(|p| p.n.z > 0.1)
                .for_each(|p| p.d += 0.1);
        }
        let words = ["what a void of role Yield may take"];
        refused(name, &k.prove(), G5, Verdict::Refuted, &words);
    }
}

/// A dormer whose claims were dropped stands in its host's rafters.
#[test]
fn a_dormer_that_takes_nothing_collides() {
    let (mut k, _) = dormered(turned(30.0), |_| ());
    k.claims.clear();
    assert!(failing(&k.prove()).contains(&C1));
}

/// "For every setback the result is a valid dormer whose cheeks touch the host" (6.11 case 11), as far as the slope goes.
#[test]
fn dormers_along_a_slope_are_accepted() {
    for i in 0..8 {
        let set = 0.3 + 0.1 * f64::from(i);
        let (k, _) = dormered(turned(30.0), |d| {
            d.setback = set;
            d.face = 0.6;
        });
        accepted(&format!("setback {set}"), &k.prove());
    }
}

/// 12.7: "raise a joined wing's walls by 3 ft with the layout check off (F2, no cliffs)". The solver refuses that layout
/// (6.5), so it is changed after the solver has passed it.
#[test]
fn a_wing_with_raised_walls_leaves_a_cliff() {
    let ell = [
        (0., 0.),
        (12., 0.),
        (12., 5.),
        (4., 5.),
        (4., 10.),
        (0., 10.),
    ];
    for (name, f) in upright() {
        for (up, sound) in [(0.0, true), (0.9144, false)] {
            let mut k = Kit::new(f);
            let raise = |l: &mut orbit_core::kinds::RoofLayout| {
                assert_eq!(l.parts.len(), 2);
                l.parts[1].edges.iter_mut().for_each(|e| e.plate += up);
                l.ridge += up;
            };
            let spec = RoofSpec::new(RoofShape::Gable);
            house_built(&mut k, &ell, PLATE, spec, |_| (), raise, whole);
            let b = k.prove();
            if sound {
                accepted(name, &b);
            } else {
                refused(name, &b, F2, Verdict::Refuted, &["a cliff"]);
            }
        }
    }
}
