//! Bundles changed after the prover wrote them (12.7, "tampered certificates and bundles"): each change must be refused,
//! and for its own reason.

mod prove_kit;

use orbit_base::bundle::*;
use orbit_base::ids::InstId;
use orbit_base::num::{Frame, P3i, V3};
use prove_kit::*;
use ObligationClass::*;
use Verdict::{Refuted, Undecided};

const SLAB: InstId = InstId(1000);
const COLUMN: InstId = InstId(999);

/// An L-shaped slab with a column through it and a box on top, all of it sound.
fn sound(f: Frame) -> ProofBundle {
    let mut k = Kit::new(f);
    let ell = [
        (0.0, 0.0),
        (6.0, 0.0),
        (6.0, 2.5),
        (2.5, 2.5),
        (2.5, 5.0),
        (0.0, 5.0),
    ];
    let slab = k.solid("slab", "extrude", prism(&f, &path(&ell, &[]), [2.0, 2.25]));
    let (x, y, z) = ([1.0, 1.3], [0.8, 1.1], [0.0, 3.0]);
    let column = k.solid("column", "column", cuboid(&f, x, y, z));
    let chest = cuboid(&f, [4.0, 5.0], [0.5, 1.0], [2.25, 2.75]);
    let chest = k.solid("chest", "box", chest);
    k.claim(column, slab, VoidRole::Passage, vec![region(&f, x, y, z)]);
    k.relate(RelationKind::Through, column, slab, 0.0);
    k.relate(RelationKind::On, chest, slab, 0.0);
    assert_eq!((slab, column), (SLAB, COLUMN));
    k.prove()
}

/// The separations stated for an obligation.
fn planes<'a>(
    b: &'a mut ProofBundle,
    class: ObligationClass,
    subjects: &[InstId],
) -> &'a mut Vec<(CellAddr, CellAddr, orbit_base::num::Plane)> {
    let found = b.evidence.iter_mut().find_map(|o| match &mut o.evidence {
        Evidence::Certificates(list) if o.class == class && o.subjects == subjects => {
            list.iter_mut().find_map(|c| match c {
                Certificate::Planes(rows) if !rows.is_empty() => Some(rows),
                _ => None,
            })
        }
        _ => None,
    });
    found.expect("planes")
}

type Change = fn(&mut ProofBundle);
type Case = (&'static str, ObligationClass, Verdict, &'static str, Change);

fn cases() -> Vec<Case> {
    vec![
        // Certificates.
        (
            "a plane 1 mm along its normal",
            C1,
            Undecided,
            "does not lie between",
            |b| planes(b, C1, &[SLAB, COLUMN])[0].2.d += 0.001,
        ),
        ("a plane turned over", C1, Undecided, "overlap by", |b| {
            let p = &mut planes(b, C1, &[SLAB, COLUMN])[0].2;
            *p = p.flipped();
        }),
        ("the two cells swapped", C1, Undecided, "overlap by", |b| {
            let r = &mut planes(b, C1, &[SLAB, COLUMN])[0];
            (r.0, r.1) = (r.1, r.0);
        }),
        (
            "a certificate left out",
            C1,
            Undecided,
            "no certificate for",
            |b| {
                planes(b, C1, &[SLAB, COLUMN]).clear();
            },
        ),
        (
            "a separation of two pieces of the slab left out",
            G2,
            Undecided,
            "no certificate for",
            |b| planes(b, G2, &[SLAB]).clear(),
        ),
        (
            "a separation of what is gone and what is left",
            G5,
            Undecided,
            "no certificate for",
            |b| planes(b, G5, &[SLAB]).clear(),
        ),
        ("a normal half as long", E1, Refuted, "unit normal", |b| {
            let p = &mut planes(b, C1, &[SLAB, COLUMN])[0].2;
            (p.n, p.d) = (p.n * 0.5, p.d * 0.5);
        }),
        ("a normal twice as long", E1, Refuted, "unit normal", |b| {
            let p = &mut planes(b, G2, &[SLAB])[0].2;
            (p.n, p.d) = (p.n * 2.0, p.d * 2.0);
        }),
        ("not a number", E1, Refuted, "unit normal", |b| {
            planes(b, G5, &[SLAB])[0].2.d = f64::NAN
        }),
        (
            "a witness of nothing",
            C1,
            Undecided,
            "witness rejected",
            |b| {
                let (x, y, _) = planes(b, C1, &[SLAB, COLUMN])[0];
                let mut rows = b.evidence.iter_mut();
                let row = rows.find(|o| o.class == C1 && o.subjects == [SLAB, COLUMN]);
                row.expect("a row").evidence = Evidence::Counterexample(Counterexample::Ball {
                    centre: V3::new(0.0, 0.0, 2.1),
                    radius: 0.05,
                    a: x,
                    b: y,
                });
            },
        ),
        // Obligations. "Remove an obligation from the bundle (E1)".
        (
            "no word of a collision",
            E1,
            Refuted,
            "missing obligation: C1",
            |b| b.evidence.retain(|o| o.class != C1),
        ),
        (
            "no word of a void",
            E1,
            Refuted,
            "missing obligation: G5",
            |b| {
                b.evidence
                    .retain(|o| o.class != G5 || o.subjects.len() == 1);
            },
        ),
        (
            "no word of what holds the slab",
            E1,
            Refuted,
            "missing obligation: S1",
            |b| b.evidence.retain(|o| o.class != S1),
        ),
        // Contacts.
        (
            "a contact beside its faces",
            C2,
            Undecided,
            "rejected",
            |b| {
                for c in &mut b.contacts {
                    c.polygon.iter_mut().for_each(|p| p.0[2] += 1 << 18);
                }
            },
        ),
        (
            "a contact run the other way round",
            C2,
            Undecided,
            "rejected",
            |b| b.contacts.iter_mut().for_each(|c| c.polygon.reverse()),
        ),
        (
            "a contact nobody shows",
            C2,
            Undecided,
            "no certificate shows the contact",
            |b| {
                for o in b.evidence.iter_mut().filter(|o| o.class == C2) {
                    o.evidence = Evidence::Certificates(vec![Certificate::Data]);
                }
            },
        ),
        (
            "no contacts",
            S1,
            Undecided,
            "no row of the contact table",
            |b| {
                b.contacts.clear();
                // Nor may anything name one.
                let shown = |o: &&mut Obligation| [C2, S1].contains(&o.class);
                for o in b.evidence.iter_mut().filter(shown) {
                    o.evidence = Evidence::Certificates(vec![Certificate::Data]);
                }
            },
        ),
        // Cells.
        ("a vertex moved by 20 steps", G1, Refuted, "plane", |b| {
            b.bodies[0].cells[0].verts[0].0[2] += 20;
        }),
        (
            "a shell cell that nothing fills",
            G5,
            Refuted,
            "its pieces have",
            |b| {
                let mut again = b.bodies[0].shell[0].clone();
                again.parent = b.bodies[0].shell.len() as u32;
                b.bodies[0].shell.push(again);
            },
        ),
        (
            "a cell both kept and dropped",
            G5,
            Refuted,
            "its pieces have",
            |b| {
                let c = b.bodies[0].cells[0].clone();
                b.bodies[0].dropped.push(c);
            },
        ),
        (
            "a removed cell of another parent",
            G5,
            Refuted,
            "shell cell",
            |b| {
                let n = b.bodies[0].shell.len() as u32;
                assert!(n > 1);
                let c = &mut b.claims[0].removed[0];
                c.parent = (c.parent + 1) % n;
            },
        ),
        (
            "a removed cell under another claim",
            G5,
            Refuted,
            "is not a piece of a shell cell of",
            |b| b.claims[0].target = InstId(998),
        ),
        (
            "no word of what was removed",
            G5,
            Refuted,
            "its pieces have",
            |b| {
                planes(b, G5, &[SLAB]).clear();
                b.claims[0].removed.clear();
            },
        ),
        (
            "a region that is not where the hole is",
            G5,
            Refuted,
            "outside the region of its claim",
            |b| b.claims[0].region[0].iter_mut().for_each(|p| p.d -= 0.01),
        ),
        // Skin.
        ("a piece missing", G3, Refuted, "", |b| {
            b.bodies[0].skin.pop();
        }),
        ("a piece turned over", G3, Refuted, "", |b| {
            b.bodies[0].skin[0].ring.reverse();
        }),
        ("the skin inside out", G4, Refuted, "", |b| {
            b.bodies[0].skin.iter_mut().for_each(|p| p.ring.reverse());
        }),
        ("a skin vertex 1 mm off", G4, Refuted, "", |b| {
            let v = &mut b.bodies[0].skin_verts[0];
            *v = P3i::snap(v.to_v3() + V3::new(0.001, 0.001, 0.001));
        }),
        // The members and the class.
        (
            "a cell of a block the body does not name",
            E1,
            Refuted,
            "of none of its members",
            |b| b.bodies[0].cells[0].inst = COLUMN,
        ),
        (
            "a kind said to have no cells",
            E1,
            Refuted,
            "stated not physical",
            |b| b.kinds[0].physical = false,
        ),
    ]
}

#[test]
fn every_change_is_refused_for_its_own_reason() {
    for (frame, f) in upright() {
        let good = sound(f);
        accepted(frame, &good);
        for (what, class, verdict, words, change) in cases() {
            let mut b = good.clone();
            change(&mut b);
            refused(&format!("{what}, {frame}"), &b, class, verdict, &[words]);
        }
    }
}

/// The certificate of blocks that touch does not serve for blocks that do not.
#[test]
fn a_certificate_does_not_outlive_the_geometry_it_was_made_for() {
    for (frame, f) in upright() {
        let two = |at: f64| {
            let mut k = Kit::new(f);
            let unit = [0.0, 1.0];
            k.solid("left", "box", cuboid(&f, unit, unit, unit));
            k.solid("right", "box", cuboid(&f, [at, at + 1.0], unit, unit));
            k.prove()
        };
        let mut b = two(1.0);
        accepted(frame, &b);
        b.bodies[1] = two(0.9).bodies.remove(1);
        let words = ["the cells overlap by", "mm across the plane"];
        refused(frame, &b, C1, Undecided, &words);
    }
}

/// No obligation the prover files can be left out: for each, the checker misses it.
#[test]
fn every_obligation_filed_is_one_the_checker_expects() {
    let good = sound(turned(30.0));
    let mut left_out = 0;
    for i in 0..good.evidence.len() {
        let mut b = good.clone();
        let o = b.evidence.remove(i);
        // Bodies whose boxes only come near need no C1, and the prover files one all the same.
        let missing = format!("missing obligation: {:?}", o.class);
        if o.class == C1 && failing(&b).is_empty() {
            continue;
        }
        refused(&missing, &b, E1, Refuted, &[&missing]);
        left_out += 1;
    }
    // Three bodies with G1 to G5 and S1; the void; the two relations; two touching pairs of bodies.
    assert_eq!(left_out, 3 * 6 + 1 + 2 + 2);
}
