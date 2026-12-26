//! Doors that swing, from the prover to the checker: the zone of the leaf and the clear width (12.3 L1 and R1).

mod prove_kit;

use orbit_base::bundle::ObligationClass::{L1, R1};
use orbit_base::bundle::*;
use orbit_base::ids::InstId;
use orbit_base::num::{Frame, V3};
use orbit_core::kinds::Clearance;
use prove_kit::build::*;
use prove_kit::*;

/// The width of the frame's members and the thickness of the leaf.
const JAMB: f64 = 0.04;
const LEAF: f64 = 0.04;
const HIGH: f64 = 2.1;

#[derive(Clone)]
struct Door {
    /// the width of the void
    wide: f64,
    /// what the zone says it sweeps, and how much of that its wedges cover, in degrees
    states: f64,
    covers: f64,
    /// how far the hinge is from the edge of the leaf
    off: f64,
    egress: bool,
    zone: bool,
    /// the front of a chest that stands before the door
    chest: Option<f64>,
}

fn sound() -> Door {
    Door {
        wide: 1.0,
        states: 90.0,
        covers: 90.0,
        off: 0.0,
        egress: true,
        zone: true,
        chest: None,
    }
}

/// A wall 4 m long with a door 1 m from its end, hung on its left, whose leaf is flush with the front and opens outward.
fn hung(f: Frame, d: &Door) -> (Kit, InstId) {
    let mut k = Kit::new(f);
    let cells = cuboid(&f, [0., 4.], [0., THICK], [0., 2.7]);
    let wall = k.solid("shell", "wall", cells);
    let face = front_face(&k, wall, 0.0, 0.0, 4.0, HostForm::Slab { thickness: THICK });
    let (x0, x1) = (1.0, 1.0 + d.wide);
    let depth = [-0.1, 0.0];
    let bar = |x: Span, y: Span| cuboid(&face.frame, x, y, depth);
    let mut frame = bar([x0, x0 + JAMB], [0.0, HIGH]);
    frame.extend(bar([x1 - JAMB, x1], [0.0, HIGH]));
    frame.extend(bar([x0 + JAMB, x1 - JAMB], [HIGH - JAMB, HIGH]));
    let across = [x0 + JAMB, x1 - JAMB];
    let up = [0.0, HIGH - JAMB];
    let leaf = cuboid(&face.frame, across, up, [-LEAF, 0.0]);
    let door = k.block("front", "door");
    let of = |role, cells| Piece {
        role,
        ..piece(door, cells)
    };
    k.body(vec![of("frame", frame), of("leaf", leaf)]);
    k.state(door, &[("motion", "hinged")]);
    if d.egress {
        k.state(door, &[("tag", "egress")]);
    }
    let void = hole(&face, [x0, x1], [0.0, HIGH], THICK);
    k.host(door, &face, VoidRole::Opening, vec![void]);
    k.relate(RelationKind::In, door, wall, 0.0);

    if d.zone {
        // In plan before the door: x along the wall and y away from it.
        let plan = Frame {
            origin: face.frame.origin,
            x: face.frame.x,
            y: face.frame.z,
            z: face.frame.y,
        };
        let hinge = (across[0] + d.off, 0.0);
        let step = (d.covers / 3.0).to_radians();
        // A flat outer face is nearest in its middle, and no nearer than the far corner of the leaf comes.
        let reach = (across[1] - across[0]).hypot(LEAF) / (step / 2.0).cos() + 1e-5;
        let at = |i: usize| {
            let (sin, cos) = (step * i as f64).sin_cos();
            (hinge.0 + reach * cos, reach * sin)
        };
        let wedge = |i| prism(&plan, &path(&[hinge, at(i), at(i + 1)], &[]), up);
        let axis = plan.point(V3::new(hinge.0, 0.0, 0.0)).xy();
        let zone = Clearance {
            name: "swing".into(),
            kind: ClearanceKind::Swing {
                hinge: axis,
                angle: d.states.to_radians(),
            },
            cells: (0..3).flat_map(wedge).collect(),
            required: 0.0,
        };
        k.zones.insert(door, vec![zone]);
    }
    if let Some(y) = d.chest {
        let chest = cuboid(&f, [1.2, 1.7], [-y - 0.5, -y], [0.0, 1.0]);
        k.solid("chest", "box", chest);
    }
    (k, door)
}

/// The door is 1.0 m wide: less two jambs of 40 mm the leaf is 920 mm, and less the leaf's own 40 mm the way through is
/// 880 mm, where 32 in (813 mm) is asked of a way out.
#[test]
fn a_door_that_swings_free_is_accepted() {
    for (name, f) in upright() {
        for (how, f) in [("", f), (", mirrored", mirrored(f))] {
            let (k, door) = hung(f, &sound());
            let b = k.prove();
            accepted(&format!("{name}{how}"), &b);
            assert_eq!((b.clearances.len(), b.clearances[0].cells.len()), (1, 3));
            for class in [L1, R1] {
                let own = |o: &&Obligation| o.class == class && o.subjects == [door];
                assert_eq!(b.evidence.iter().filter(own).count(), 1, "{class:?}");
            }
        }
    }
}

/// The corner of the leaf comes hypot(920, 40) = 921 mm out from the wall, and the wedges to 953 mm.
#[test]
fn a_chest_in_the_way_of_a_door_is_named() {
    for (name, f) in upright() {
        let before = |y| Door {
            chest: Some(y),
            ..sound()
        };
        accepted(name, &hung(f, &before(0.96)).0.prove());
        let b = hung(f, &before(0.6)).0.prove();
        assert_eq!(failing(&b), [L1], "{name}");
        refused(
            name,
            &b,
            L1,
            Verdict::Refuted,
            &["the zone `swing` meets `chest`"],
        );
        let ball = b.evidence.iter().filter(|o| o.class == L1).any(|o| {
            let ball = |c: &Counterexample| matches!(c, Counterexample::Ball { .. });
            matches!(&o.evidence, Evidence::Counterexample(c) if ball(c))
        });
        assert!(ball, "{name}");
    }
}

/// 12.7: "narrow a door swing to 60 degrees (L1 validity)", and a hinge that is not at the edge of the leaf.
#[test]
fn a_zone_that_is_not_the_leafs_is_refuted() {
    let cases = [
        (
            Door {
                states: 60.0,
                covers: 60.0,
                ..sound()
            },
            "a door opens at least 90",
        ),
        (
            Door {
                covers: 60.0,
                ..sound()
            },
            "covers 60.0 degrees of the 90.0 it states",
        ),
        (
            Door {
                off: 0.05,
                ..sound()
            },
            "does not turn about a vertical edge of the leaf",
        ),
    ];
    for (name, f) in upright() {
        for (d, words) in &cases {
            let b = hung(f, d).0.prove();
            refused(name, &b, L1, Verdict::Refuted, &[words]);
        }
    }
}

/// 12.7: a hinged door without a swing.
#[test]
fn a_door_that_hides_its_swing_is_refused() {
    let d = Door {
        zone: false,
        ..sound()
    };
    let b = hung(turned(30.0), &d).0.prove();
    assert!(failing(&b).contains(&L1), "{:?}", faults(&b));
}

/// `door.clear.min` is owed by a way out: 32 in, where a void of 900 mm leaves 780 mm.
#[test]
fn a_narrow_way_out_is_refuted() {
    for (egress, holds) in [(true, false), (false, true)] {
        let d = Door {
            wide: 0.9,
            egress,
            ..sound()
        };
        let b = hung(turned(30.0), &d).0.prove();
        if holds {
            accepted("a cupboard", &b);
        } else {
            let words = ["door.clear.min", "780.0 mm", "812.8 mm is required"];
            refused("a way out", &b, R1, Verdict::Refuted, &words);
        }
    }
}
